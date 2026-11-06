//! The Android companion: a paired phone's notifications, battery and now playing, over the LAN.
//!
//! Nothing here runs until a phone is paired. "Pair a phone…" makes Brim's long-term key (kept
//! under DPAPI in `companion.txt`), starts listening on TCP, advertises `_brim._tcp` over mDNS and
//! opens the pairing window with a QR code. The phone connects, and both sides run the handshake in
//! `docs/notes/android-companion.md`: P-256 key agreement bound to the QR's one-time secret (or,
//! later, to the pair key from that first time), then AES-256-GCM sealed JSON frames.
//!
//! A phone notification becomes an ordinary `Toast` with `Activation::Phone`, so it gets the
//! banner, the bubble, the notifications page and Do Not Disturb holding like any other. Clicking
//! it opens it on the phone and closing it dismisses it there. Notification text is never logged.
//!
//! Stage 2 adds replies from the notch's reply box, a shared clipboard (`clip.rs`, off unless
//! turned on) and files from the phone's share sheet onto the shelf (`files.rs`). Which of these a
//! phone takes is negotiated in `hello` and `welcome` (`wire.rs`), so stage-1 phones still work.
//!
//! Several phones can be paired and connected at once (#66). One of them is the primary: its
//! now playing is the one shown, its banners go ahead of the others', and it's the phone Brim
//! acts on (the shared clipboard goes to it). The first phone paired is the primary until another
//! is picked, in the settings window or from a phone that lists the `primary` cap.

pub mod clip;
pub mod crypto;
pub mod files;
pub mod pairing;
pub mod qr;
pub mod remote;
pub mod wire;

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Data::Json::JsonObject;
use windows::Win32::NetworkManagement::Dns::*;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{HSTRING, PCWSTR};

use crate::media::MediaInfo;
use crate::notifications::{self, Activation, Reply, Toast};
use crate::util::{json_string, log, post};
use crypto::{KeyPair, PublicKey, Seal, b64, unb64};

pub const WM_PHONE: u32 = crate::app::WM_PHONE;

const PORT: u16 = 47821;
const FILE: &str = "companion.txt";
/// A pairing code is good for this long.
const PAIR_FOR: Duration = Duration::from_secs(10 * 60);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// The phone pings every 30 s; after this long without a frame the link is dead.
const IDLE_TIMEOUT: Duration = Duration::from_secs(75);
const MAX_FRAME: usize = 1 << 20;
/// Battery warning threshold, as on Windows' own low-battery notice.
pub const LOW_BATTERY: u32 = 15;
/// Phone toast ids have the top bit set, so they never meet the Windows listener's.
const PHONE_ID: u32 = 0x8000_0000;
/// Phones remembered at once; pairing another forgets the oldest one that isn't the primary.
pub const MAX_PHONES: usize = 4;

/// A paired phone, as remembered in `companion.txt`.
#[derive(Clone)]
struct Phone {
    id: PublicKey,
    name: String,
    pair_key: [u8; 32],
}

/// A live connection to one phone.
struct Link {
    /// Which connection this is, so an old one closing doesn't clear a newer one.
    serial: u64,
    /// The phone's key, as in `State::phones`.
    phone: PublicKey,
    name: String,
    battery: Option<(u32, bool)>,
    /// The stage-2 features the phone said it takes in its `hello` (none for a stage-1 phone).
    caps: Vec<String>,
    /// The phone has Brim's settings open (`settings_get`), so it gets them again on each change.
    watching: bool,
    /// What this phone is playing.
    media: Option<MediaInfo>,
    /// Plain JSON for the writer thread to seal and send.
    tx: Sender<String>,
    stream: TcpStream,
}

struct State {
    me: Option<Arc<KeyPair>>,
    /// In the order they were paired.
    phones: Vec<Phone>,
    /// The phone picked as primary; the first paired when none is (or it was forgotten).
    primary: Option<PublicKey>,
    /// The QR's one-time secret, while the pairing window is open.
    pairing: Option<([u8; 16], Instant)>,
    listening: Option<(u16, Registration)>,
    /// One per connected phone.
    links: Vec<Link>,
    /// Toast id → the phone it came from and that phone's notification key.
    keys: BTreeMap<u32, (PublicKey, String)>,
    /// "Share clipboard" is on.
    clip: bool,
    /// `companion.txt` lines that couldn't be decrypted today. Saved back as they were: a phone
    /// isn't dropped for good because Windows wouldn't read its key once.
    unread: Vec<String>,
}

static STATE: Mutex<State> = Mutex::new(State {
    unread: Vec::new(),
    me: None,
    phones: Vec::new(),
    primary: None,
    pairing: None,
    listening: None,
    links: Vec::new(),
    keys: BTreeMap::new(),
    clip: false,
});
static SERIAL: AtomicU64 = AtomicU64::new(0);

impl State {
    /// The primary phone's key: the one picked, or the first paired.
    fn primary(&self) -> Option<PublicKey> {
        self.primary.filter(|p| self.phones.iter().any(|ph| ph.id == *p)).or_else(|| self.phones.first().map(|p| p.id))
    }

    fn link(&self, phone: &PublicKey) -> Option<&Link> {
        self.links.iter().find(|l| l.phone == *phone)
    }

    fn link_by_serial(&mut self, serial: u64) -> Option<&mut Link> {
        self.links.iter_mut().find(|l| l.serial == serial)
    }

    /// The phone whose now playing shows: the primary's if it has one, else one that's playing,
    /// else any.
    fn media_link(&self) -> Option<&Link> {
        let with = |l: &&Link| l.media.is_some();
        self.primary()
            .and_then(|p| self.link(&p))
            .filter(with)
            .or_else(|| self.links.iter().find(|l| l.media.as_ref().is_some_and(|m| m.playing)))
            .or_else(|| self.links.iter().find(with))
    }

    /// The `primary` message for one phone: whether it's the primary, and how many are paired.
    fn primary_message(&self, phone: &PublicKey) -> String {
        format!("{{\"t\":\"primary\",\"on\":{},\"count\":{}}}", self.primary() == Some(*phone), self.phones.len())
    }

    /// Tell every phone that takes it which one is primary now.
    fn send_primary(&self) {
        for l in self.links.iter().filter(|l| l.caps.iter().any(|c| c == "primary")) {
            let _ = l.tx.send(self.primary_message(&l.phone));
        }
    }
}

/// What the UI thread hears about, through `WM_PHONE`.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Paired(String),
    Connected { name: String, battery: Option<(u32, bool)> },
    Disconnected(String),
    LowBattery { name: String, level: u32 },
    /// Text the phone sent for the clipboard. Never logged.
    Clip { name: String, text: String },
    /// The phone wants Brim's settings (again): build them from the app and `send_settings`.
    SettingsWanted,
    /// The phone changed one: checked against the rows by `remote::commands`.
    Set { id: u32, value: i64 },
}

/// A `SettingsWanted` is already waiting for the UI thread.
static SETTINGS_PENDING: AtomicBool = AtomicBool::new(false);

pub static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());

fn event(e: Event) {
    EVENTS.lock().unwrap().push(e);
    post(WM_PHONE);
}

/// At start-up: read the store, and listen if a phone is paired. With none, nothing runs.
pub fn start() {
    let stored = load();
    let mut s = STATE.lock().unwrap();
    s.me = stored.me.map(Arc::new);
    s.phones = stored.phones;
    s.primary = stored.primary;
    s.unread = stored.unread;
    if s.me.is_some() && !s.phones.is_empty() {
        listen(&mut s);
    }
    drop(s);
    // Live tests (bench/live/fake-phone.ps1) open the pairing window at once.
    if std::env::var_os("BRIM_COMPANION_TEST").is_some() {
        pairing::open();
    }
}

/// "Pair a phone…": make Brim's key if needed, start listening with a fresh one-time secret, and
/// return the link for the QR code (None if Brim can't listen).
pub fn begin_pairing() -> Option<String> {
    let mut s = STATE.lock().unwrap();
    if s.me.is_none() {
        // Ask again before making a new key: a new one would strand every phone already paired.
        let stored = load();
        if stored.me.is_some() {
            s.me = stored.me.map(Arc::new);
            s.phones = stored.phones;
            s.primary = stored.primary;
            s.unread = stored.unread;
        } else {
            keep_a_copy(&s);
            s.me = Some(Arc::new(KeyPair::generate().ok()?));
            save(&s);
        }
    }
    let mut secret = [0u8; 16];
    crypto::random(&mut secret);
    s.pairing = Some((secret, Instant::now() + PAIR_FOR));
    listen(&mut s);
    let port = s.listening.as_ref()?.0;
    let me = s.me.as_ref()?;
    let hosts: Vec<String> = addresses().iter().map(|a| a.to_string()).collect();
    let link = format!("brim://pair?v=1&h={}&p={port}&k={}&s={}&n={}", hosts.join(","), b64(&me.public), b64(&secret), percent(&pc_name()));
    // The fake phone reads the link here, as a real one reads the QR code.
    if let Some(path) = std::env::var_os("BRIM_COMPANION_TEST") {
        let _ = std::fs::write(path, &link);
    }
    Some(link)
}

/// The pairing window closed: the secret dies with it. Stop listening if nothing is paired.
pub fn end_pairing() {
    let mut s = STATE.lock().unwrap();
    s.pairing = None;
    if s.phones.is_empty() {
        stop(&mut s);
    }
}

/// "Forget phone": drop every pairing, the links and the listener.
pub fn forget() {
    let mut s = STATE.lock().unwrap();
    s.phones.clear();
    s.unread.clear();
    s.primary = None;
    s.pairing = None;
    save(&s);
    stop(&mut s);
    log("companion: phone forgotten");
}

/// A paired phone, for the settings window.
#[derive(Clone, Debug, PartialEq)]
pub struct Paired {
    pub name: String,
    /// "Pixel 8 · Connected · 82%".
    pub status: String,
    pub primary: bool,
}

/// Every paired phone, in the order they were paired.
pub fn paired() -> Vec<Paired> {
    let s = STATE.lock().unwrap();
    let primary = s.primary();
    s.phones.iter().map(|p| Paired { name: p.name.clone(), status: line(&s, p), primary: Some(p.id) == primary }).collect()
}

fn line(s: &State, p: &Phone) -> String {
    match s.link(&p.id) {
        Some(l) => match l.battery {
            Some((level, charging)) => format!("{} · Connected · {level}%{}", l.name, if charging { " ⚡" } else { "" }),
            None => format!("{} · Connected", l.name),
        },
        None => format!("{} · Not connected", p.name),
    }
}

/// Make the `index`th paired phone the primary, from the settings window or a phone's `set`.
pub fn set_primary(index: usize) {
    let mut s = STATE.lock().unwrap();
    let Some(id) = s.phones.get(index).map(|p| p.id) else { return };
    make_primary(&mut s, id);
}

fn make_primary(s: &mut State, id: PublicKey) {
    if s.primary == Some(id) {
        return;
    }
    s.primary = Some(id);
    save(s);
    s.send_primary();
    log(format!("companion: primary is now {}", fingerprint(&id)));
}

/// Where a toast waits in line: Windows' own, the primary phone's and anything sticky are 0, other
/// phones' are 1, so they go after.
pub fn rank(t: &Toast) -> u8 {
    if !is_phone(t.id) || t.sticky {
        return 0;
    }
    let s = STATE.lock().unwrap();
    match s.keys.get(&t.id) {
        Some((phone, _)) if s.phones.len() > 1 && s.primary() != Some(*phone) => 1,
        _ => 0,
    }
}

/// "Share clipboard" switched on or off: tell the phone, which only sends `clip` while it's on.
pub fn set_clipboard(on: bool) {
    let mut s = STATE.lock().unwrap();
    if s.clip == on {
        return;
    }
    s.clip = on;
    for l in s.links.iter().filter(|l| !l.caps.is_empty()) {
        let _ = l.tx.send(format!("{{\"t\":\"caps\",\"caps\":{}}}", wire::caps(on)));
    }
}

/// Clipboard text for the primary phone, if sharing is on and it takes it. True if it was queued.
pub fn send_clip(text: &str) -> bool {
    let s = STATE.lock().unwrap();
    let Some(primary) = s.primary() else { return false };
    let sent = s.clip && s.link(&primary).is_some_and(|l| l.caps.iter().any(|c| c == "clip")) && send(&s, &primary, format!("{{\"t\":\"clip\",\"text\":{}}}", json_string(text)));
    if sent {
        // Never the text itself.
        log(format!("companion: clip sent, {} characters", text.chars().count()));
    }
    sent
}

/// A setting changed, from anywhere: if the phone has them open, have the UI thread send them again.
pub fn settings_changed() {
    let watching = STATE.lock().unwrap().links.iter().any(|l| l.watching);
    if watching && !SETTINGS_PENDING.swap(true, Ordering::Relaxed) {
        event(Event::SettingsWanted);
    }
}

/// The settings, built by the UI thread, for the phones that have them open.
pub fn send_settings(msg: String) {
    SETTINGS_PENDING.store(false, Ordering::Relaxed);
    let s = STATE.lock().unwrap();
    for l in s.links.iter().filter(|l| l.watching) {
        let _ = l.tx.send(msg.clone());
    }
}

/// A phone's now playing (the primary's first), for when the PC has none of its own.
pub fn media() -> Option<MediaInfo> {
    STATE.lock().unwrap().media_link().and_then(|l| l.media.clone())
}

/// Play/pause, next or previous on the phone. False if no phone is playing anything.
pub fn media_command(cmd: crate::media::Cmd) -> bool {
    let c = match cmd {
        crate::media::Cmd::PlayPause => "toggle",
        crate::media::Cmd::Next => "next",
        crate::media::Cmd::Prev => "prev",
        crate::media::Cmd::Seek(_) | crate::media::Cmd::Shuffle(_) | crate::media::Cmd::Repeat(_) => return false,
    };
    let s = STATE.lock().unwrap();
    // The phone whose music is showing.
    s.media_link().is_some_and(|l| l.tx.send(format!("{{\"t\":\"media_cmd\",\"c\":\"{c}\"}}")).is_ok())
}

/// A phone notification's toast id.
pub fn is_phone(id: u32) -> bool {
    id & PHONE_ID != 0
}

/// Clicked in Brim: open it, run one of its actions (with the typed reply), on the phone.
pub fn activate(t: &Toast, what: &str, input: &[(String, String)]) {
    let s = STATE.lock().unwrap();
    let Some((phone, key)) = s.keys.get(&t.id) else { return };
    let msg = match what.strip_prefix("action:").and_then(|i| i.parse::<u32>().ok()) {
        Some(i) => {
            let text = input.iter().find(|(id, _)| id == "reply").map(|(_, v)| v.as_str()).unwrap_or("");
            format!("{{\"t\":\"action\",\"key\":{},\"i\":{i},\"text\":{}}}", json_string(key), json_string(text))
        }
        None => format!("{{\"t\":\"open\",\"key\":{}}}", json_string(key)),
    };
    send(&s, phone, msg);
}

/// Put away in Brim: dismiss it on the phone too.
pub fn dismiss(id: u32) {
    let mut s = STATE.lock().unwrap();
    if let Some((phone, key)) = s.keys.remove(&id) {
        let msg = format!("{{\"t\":\"dismiss\",\"key\":{}}}", json_string(&key));
        send(&s, &phone, msg);
    }
}

fn send(s: &State, phone: &PublicKey, msg: String) -> bool {
    s.link(phone).is_some_and(|l| l.tx.send(msg).is_ok())
}

/// Start the listener thread and the mDNS record, if they aren't running.
fn listen(s: &mut State) {
    if s.listening.is_some() {
        return;
    }
    // Live tests bind to loopback, so they never raise the firewall prompt.
    let ip: Ipv4Addr = std::env::var("BRIM_COMPANION_BIND").ok().and_then(|v| v.parse().ok()).unwrap_or(Ipv4Addr::UNSPECIFIED);
    let listener = TcpListener::bind((ip, PORT)).or_else(|_| TcpListener::bind((ip, 0)));
    let Ok(listener) = listener else {
        log("companion: can't listen");
        return;
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(PORT);
    let fingerprint = s.me.as_ref().map(|k| fingerprint(&k.public)).unwrap_or_default();
    // A loopback listener can't be found on the LAN, and Windows' mDNS responder opens UDP 5353 in
    // this process, which is what raises the firewall prompt in live tests.
    let reg = if ip.is_loopback() { Registration { request: None } } else { Registration::new(port, &fingerprint) };
    s.listening = Some((port, reg));
    log(format!("companion: listening on {ip}:{port}"));
    let _ = std::thread::Builder::new().name("companion".into()).spawn(move || {
        crate::util::log_thread("companion");
        for stream in listener.incoming() {
            if STATE.lock().unwrap().listening.as_ref().map(|l| l.0) != Some(port) {
                break;
            }
            let Ok(stream) = stream else { continue };
            let _ = std::thread::Builder::new().name("companion-link".into()).spawn(move || {
                unsafe {
                    let _ = RoInitialize(RO_INIT_MULTITHREADED);
                }
                let peer = stream.peer_addr().ok();
                if let Err(e) = serve(stream) {
                    log(format!("companion: {peer:?} closed: {e}"));
                }
            });
        }
        log("companion: stopped listening");
    });
}

fn stop(s: &mut State) {
    for l in std::mem::take(&mut s.links) {
        let _ = l.stream.shutdown(Shutdown::Both);
        clear_phone_state(s, &l.phone);
    }
    if let Some((port, _reg)) = s.listening.take() {
        // Wake the accept loop so it sees it should end.
        let _ = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(200));
    }
}

/// A phone's link went away: its notifications go with it (its now playing went with the link).
fn clear_phone_state(s: &mut State, phone: &PublicKey) {
    let ids: Vec<u32> = s.keys.iter().filter(|(_, (p, _))| p == phone).map(|(id, _)| *id).collect();
    for id in &ids {
        s.keys.remove(id);
    }
    if !ids.is_empty() {
        notifications::GONE.lock().unwrap().extend(ids);
        post(crate::app::WM_NOTIFICATION);
    }
}

fn read_frame(stream: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    stream.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(std::io::Error::other("frame too big"));
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf)?;
    Ok(buf)
}

fn write_frame(stream: &mut TcpStream, data: &[u8]) -> std::io::Result<()> {
    let mut buf = (data.len() as u32).to_be_bytes().to_vec();
    buf.extend_from_slice(data);
    stream.write_all(&buf)
}

fn parse(bytes: &[u8]) -> Option<JsonObject> {
    JsonObject::Parse(&HSTRING::from(std::str::from_utf8(bytes).ok()?)).ok()
}

fn text(o: &JsonObject, name: &str) -> String {
    o.GetNamedString(&HSTRING::from(name)).map(|s| s.to_string_lossy()).unwrap_or_default()
}

fn number(o: &JsonObject, name: &str) -> Option<f64> {
    o.GetNamedNumber(&HSTRING::from(name)).ok()
}

fn flag(o: &JsonObject, name: &str) -> bool {
    o.GetNamedBoolean(&HSTRING::from(name)).unwrap_or(false)
}

fn key64(o: &JsonObject, name: &str) -> Option<PublicKey> {
    unb64(&text(o, name))?.try_into().ok()
}

fn bad(why: &str) -> std::io::Error {
    std::io::Error::other(why.to_string())
}

/// One connection: the handshake, then frames until it drops.
fn serve(mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    stream.set_nodelay(true)?;
    let hello = parse(&read_frame(&mut stream)?).ok_or_else(|| bad("bad hello"))?;
    if number(&hello, "v") != Some(1.0) {
        return Err(bad("unknown version"));
    }
    let pairing = text(&hello, "mode") == "pair";
    let (Some(phone), Some(e)) = (key64(&hello, "id"), key64(&hello, "e")) else { return Err(bad("bad keys")) };

    // Pairing needs the window open; a resume needs a phone already paired.
    let (me, psk) = {
        let mut s = STATE.lock().unwrap();
        let me = s.me.clone().ok_or_else(|| bad("no identity"))?;
        let psk = if pairing {
            match s.pairing {
                Some((secret, until)) if Instant::now() < until => secret.to_vec(),
                _ => {
                    s.pairing = None;
                    return Err(bad("not pairing"));
                }
            }
        } else {
            s.phones.iter().find(|p| p.id == phone).map(|p| p.pair_key.to_vec()).ok_or_else(|| bad("unknown phone"))?
        };
        (me, psk)
    };

    let f = KeyPair::generate().map_err(|_| bad("keygen"))?;
    write_frame(&mut stream, format!("{{\"v\":1,\"e\":\"{}\"}}", b64(&f.public)).as_bytes())?;
    let dh = |a: &KeyPair, b: &PublicKey| a.agree(b).map_err(|_| bad("bad point"));
    let mut ikm = dh(&f, &e)?.to_vec();
    ikm.extend_from_slice(&dh(&me, &e)?);
    ikm.extend_from_slice(&dh(&f, &phone)?);
    let mut transcript = b"brim-companion/1".to_vec();
    for k in [&phone, &e, &me.public, &f.public] {
        transcript.extend_from_slice(k);
    }
    let okm = crypto::hkdf(&psk, &ikm, &crypto::sha256(&transcript), 96);
    let (mut up, mut down) = (Seal::new(&okm[..32]).map_err(|_| bad("key"))?, Seal::new(&okm[32..64]).map_err(|_| bad("key"))?);

    let first = up.open(&read_frame(&mut stream)?).map_err(|_| bad("handshake failed"))?;
    let first = parse(&first).ok_or_else(|| bad("bad first frame"))?;
    if text(&first, "t") != "hello" {
        return Err(bad("expected hello"));
    }
    let name = Some(text(&first, "name")).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "Phone".into());
    let name: String = name.chars().take(40).collect();
    // A stage-2 phone lists what it takes; a stage-1 phone lists nothing and gets stage-1 messages.
    let caps: Vec<String> = first
        .GetNamedArray(&HSTRING::from("caps"))
        .map(|a| (0..a.Size().unwrap_or(0).min(16)).filter_map(|i| a.GetStringAt(i).ok()).map(|s| s.to_string_lossy()).collect())
        .unwrap_or_default();

    let serial = SERIAL.fetch_add(1, Ordering::Relaxed) + 1;
    let (tx, rx) = mpsc::channel::<String>();
    {
        let mut s = STATE.lock().unwrap();
        if pairing {
            s.phones.retain(|p| p.id != phone);
            // Another phone joins the ones paired; past the limit the oldest that isn't primary goes.
            if s.phones.len() >= MAX_PHONES {
                let primary = s.primary();
                if let Some(i) = s.phones.iter().position(|p| Some(p.id) != primary) {
                    let gone = s.phones.remove(i).id;
                    if let Some(i) = s.links.iter().position(|l| l.phone == gone) {
                        let l = s.links.remove(i);
                        let _ = l.stream.shutdown(Shutdown::Both);
                        clear_phone_state(&mut s, &gone);
                    }
                }
            }
            s.phones.push(Phone { id: phone, name: name.clone(), pair_key: okm[64..96].try_into().unwrap() });
            s.pairing = None;
            save(&s);
        } else if let Some(p) = s.phones.iter_mut().find(|p| p.id == phone)
            && p.name != name
        {
            p.name = name.clone();
            save(&s);
        }
        // A newer connection from the same phone replaces its older one; other phones stay.
        if let Some(i) = s.links.iter().position(|l| l.phone == phone) {
            let old = s.links.remove(i);
            let _ = old.stream.shutdown(Shutdown::Both);
            clear_phone_state(&mut s, &phone);
        }
        s.links.push(Link { serial, phone, name: name.clone(), battery: None, caps: caps.clone(), watching: false, media: None, tx: tx.clone(), stream: stream.try_clone()? });
        let welcome = if caps.is_empty() {
            format!("{{\"t\":\"welcome\",\"name\":{}}}", json_string(&pc_name()))
        } else {
            format!("{{\"t\":\"welcome\",\"name\":{},\"v\":{},\"caps\":{}}}", json_string(&pc_name()), wire::VERSION, wire::caps(s.clip))
        };
        let _ = tx.send(welcome);
        // A new phone changes the count every phone sees; a phone back again learns where it stands.
        if pairing {
            s.send_primary();
        } else if caps.iter().any(|c| c == "primary") {
            let _ = tx.send(s.primary_message(&phone));
        }
    }
    log(format!("companion: {} ({})", if pairing { "paired" } else { "connected" }, fingerprint(&phone)));
    if pairing {
        event(Event::Paired(name.clone()));
    }

    // The writer seals and sends whatever the UI thread queues.
    let mut out = stream.try_clone()?;
    let _ = std::thread::Builder::new().name("companion-send".into()).spawn(move || {
        for msg in rx {
            let Ok(frame) = down.seal(msg.as_bytes()) else { break };
            if write_frame(&mut out, &frame).is_err() {
                break;
            }
        }
    });

    stream.set_read_timeout(Some(IDLE_TIMEOUT))?;
    let mut connected = false;
    // Files from the share sheet; whatever is unfinished is deleted when this goes.
    let mut transfers = files::Transfers::new(crate::shelf::shelf_dir());
    let result = loop {
        let frame = match read_frame(&mut stream) {
            Ok(f) => f,
            Err(e) => break Err(e),
        };
        let Ok(plain) = up.open(&frame) else { break Err(bad("frame failed to open")) };
        if plain.first() == Some(&wire::CHUNK) {
            if let Some((id, offset, data)) = wire::parse_chunk(&plain)
                && let Err(why) = transfers.chunk(id, offset, data)
            {
                refuse_file(&tx, id, why);
            }
            continue;
        }
        let Some(msg) = parse(&plain) else { continue };
        if file_message(&msg, &mut transfers, &tx) {
            continue;
        }
        if !handle(&msg, serial, &tx) {
            continue;
        }
        // The first battery report completes the "connected" pop-up.
        if !connected {
            connected = true;
            let battery = STATE.lock().unwrap().link_by_serial(serial).and_then(|l| l.battery);
            event(Event::Connected { name: name.clone(), battery });
        }
    };

    let mut s = STATE.lock().unwrap();
    if let Some(i) = s.links.iter().position(|l| l.serial == serial) {
        s.links.remove(i);
        clear_phone_state(&mut s, &phone);
        drop(s);
        event(Event::Disconnected(name));
    }
    result
}

/// Turn down transfer `id`, saying why.
fn refuse_file(tx: &Sender<String>, id: u32, why: &str) {
    log(format!("companion: file {id} refused: {why}"));
    let _ = tx.send(format!("{{\"t\":\"file_no\",\"id\":{id},\"why\":{}}}", json_string(why)));
}

/// `file`, `file_end` and `file_cancel`: a file from the phone's share sheet. True if it was one.
fn file_message(msg: &JsonObject, transfers: &mut files::Transfers, tx: &Sender<String>) -> bool {
    let t = text(msg, "t");
    if !matches!(t.as_str(), "file" | "file_end" | "file_cancel") {
        return false;
    }
    let Some(id) = number(msg, "id").filter(|n| *n >= 0.0 && *n <= u32::MAX as f64 && n.fract() == 0.0).map(|n| n as u32) else { return true };
    match t.as_str() {
        "file" => {
            let size = number(msg, "size").filter(|n| *n >= 0.0 && n.fract() == 0.0 && *n <= files::MAX_FILE as f64);
            let result = match size {
                Some(size) => transfers.begin(id, &text(msg, "name"), size as u64),
                None => Err("too big"),
            };
            match result {
                Ok(()) => {
                    log(format!("companion: file {id} coming, {} bytes", size.unwrap_or(0.0)));
                    let _ = tx.send(format!("{{\"t\":\"file_ok\",\"id\":{id}}}"));
                }
                Err(why) => refuse_file(tx, id, why),
            }
        }
        "file_end" => match transfers.finish(id) {
            Ok(path) => {
                log(format!("companion: file {id} on the shelf"));
                let _ = tx.send(format!("{{\"t\":\"file_done\",\"id\":{id}}}"));
                crate::shelf::received(path);
            }
            Err(why) => refuse_file(tx, id, why),
        },
        _ => transfers.cancel(id),
    }
    true
}

/// Act on one message from the phone. True once the phone has said enough to call it connected
/// (its battery).
fn handle(msg: &JsonObject, serial: u64, tx: &Sender<String>) -> bool {
    let mut s = STATE.lock().unwrap();
    let Some(link) = s.link_by_serial(serial) else { return false };
    let phone = link.phone;
    let several = s.phones.len() > 1;
    match text(msg, "t").as_str() {
        "ping" => {
            let _ = tx.send("{\"t\":\"pong\"}".into());
            false
        }
        "battery" => {
            let level = number(msg, "level").unwrap_or(0.0).clamp(0.0, 100.0) as u32;
            let charging = flag(msg, "charging");
            let link = s.link_by_serial(serial).unwrap();
            let before = link.battery;
            link.battery = Some((level, charging));
            let name = link.name.clone();
            drop(s);
            let crossed = before.is_some_and(|(b, _)| b > LOW_BATTERY) && level <= LOW_BATTERY;
            if crossed && !charging {
                event(Event::LowBattery { name, level });
            }
            true
        }
        "notif" => {
            let key = text(msg, "key");
            if key.is_empty() {
                return false;
            }
            let id = toast_id(&phone, &key);
            // With several phones, each toast says which one it came from.
            let from = several.then(|| s.link_by_serial(serial).map(|l| l.name.clone()).unwrap_or_default());
            s.keys.insert(id, (phone, key.clone()));
            drop(s);
            let toast = to_toast(msg, id, from.as_deref());
            log(format!("companion: notification from {}", text(msg, "pkg")));
            let quiet = notifications::quiet() && !toast.sticky;
            if quiet {
                notifications::HELD.lock().unwrap().push(toast);
            } else {
                notifications::QUEUE.lock().unwrap().push(toast);
            }
            post(crate::app::WM_NOTIFICATION);
            false
        }
        "clip" => {
            let text = text(msg, "text");
            let clip = wire::clip_text(&text).map(str::to_string);
            let name = s.link_by_serial(serial).map(|l| l.name.clone()).unwrap_or_default();
            if s.clip
                && let Some(text) = clip
            {
                drop(s);
                log(format!("companion: clip from the phone, {} characters", text.chars().count()));
                event(Event::Clip { name, text });
            }
            false
        }
        // Brim's settings, for a phone that listed the cap.
        "settings_get" | "set" if s.link_by_serial(serial).is_some_and(|l| l.caps.iter().any(|c| c == "settings")) => {
            if text(msg, "t") == "settings_get" {
                s.link_by_serial(serial).unwrap().watching = true;
                drop(s);
                log("companion: settings asked for");
                if !SETTINGS_PENDING.swap(true, Ordering::Relaxed) {
                    event(Event::SettingsWanted);
                }
            } else if let (Some(id), Some(value)) = (number(msg, "id"), number(msg, "value"))
                && id >= 0.0
                && id <= u32::MAX as f64
            {
                drop(s);
                event(Event::Set { id: id as u32, value: value as i64 });
            }
            false
        }
        // "Make this phone the primary", from a phone that listed the cap.
        "make_primary" if s.link_by_serial(serial).is_some_and(|l| l.caps.iter().any(|c| c == "primary")) => {
            make_primary(&mut s, phone);
            drop(s);
            settings_changed();
            false
        }
        "removed" => {
            let id = toast_id(&phone, &text(msg, "key"));
            if s.keys.remove(&id).is_some() {
                notifications::GONE.lock().unwrap().push(id);
                post(crate::app::WM_NOTIFICATION);
            }
            false
        }
        "media" => {
            let title = text(msg, "title");
            s.link_by_serial(serial).unwrap().media = (!title.is_empty()).then(|| {
                let artist = text(msg, "artist");
                let mut h = std::collections::hash_map::DefaultHasher::new();
                std::hash::Hash::hash(&(&title, &artist, "phone"), &mut h);
                MediaInfo {
                    key: std::hash::Hasher::finish(&h),
                    album: text(msg, "album"),
                    playing: flag(msg, "playing"),
                    position: number(msg, "pos").unwrap_or(0.0).max(0.0) as f32,
                    duration: number(msg, "dur").unwrap_or(0.0).max(0.0) as f32,
                    sampled: Instant::now(),
                    // The phone doesn't report or take these.
                    shuffle: None,
                    repeat: None,
                    title,
                    artist,
                }
            });
            false
        }
        _ => false,
    }
}

/// A phone notification's toast id. The phone's key goes in too, so the same notification on two
/// phones is two toasts.
fn toast_id(phone: &PublicKey, key: &str) -> u32 {
    // FNV-1a, folded into the phone's half of the id space.
    let h = phone.iter().chain(key.as_bytes()).fold(0x811C_9DC5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    h | PHONE_ID
}

/// The toast for a `notif`. `from` is the phone's name, put after the app's when several are paired.
fn to_toast(msg: &JsonObject, id: u32, from: Option<&str>) -> Toast {
    let when_ms = number(msg, "when").unwrap_or(0.0) as i64;
    let icon = unb64(&text(msg, "icon")).and_then(|png| crate::media::square_pixels(&png, notifications::ICON_PX).ok());
    let labels: Vec<String> = msg
        .GetNamedArray(&HSTRING::from("actions"))
        .map(|a| (0..a.Size().unwrap_or(0)).filter_map(|i| a.GetStringAt(i).ok()).map(|s| s.to_string_lossy()).collect())
        .unwrap_or_default();
    let reply_at = number(msg, "reply").map(|r| r as i64).filter(|&r| r >= 0 && (r as usize) < labels.len()).map(|r| r as usize);
    let buttons = labels
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != reply_at)
        .take(3)
        .map(|(i, l)| (l.clone(), Activation::Phone(format!("action:{i}"))))
        .collect();
    let reply = reply_at.map(|i| Reply { input: "reply".into(), placeholder: "Reply".into(), label: labels[i].clone(), send: Activation::Phone(format!("action:{i}")) });
    Toast {
        id,
        // Milliseconds since 1970 to 100 ns ticks since 1601.
        when: if when_ms > 0 { when_ms * 10_000 + 116_444_736_000_000_000 } else { 0 },
        app: {
            let app = Some(text(msg, "app")).filter(|a| !a.is_empty()).unwrap_or_else(|| "Phone".into());
            match from {
                Some(phone) if !phone.is_empty() => format!("{app} · {phone}"),
                _ => app,
            }
        },
        aumid: format!("phone:{}", text(msg, "pkg")),
        title: text(msg, "title"),
        body: text(msg, "text"),
        launch: Activation::Phone("open".into()),
        buttons,
        activator: None,
        icon,
        inputs: if reply.is_some() { vec![("reply".into(), String::new())] } else { Vec::new() },
        reply,
        sticky: flag(msg, "sticky"),
    }
}

/// Short hex fingerprint of a public key, for logs and the mDNS record.
fn fingerprint(key: &PublicKey) -> String {
    crypto::sha256(key)[..8].iter().map(|b| format!("{b:02x}")).collect()
}

fn pc_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into())
}

fn percent(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// The PC's LAN addresses, the one with the default route first.
pub fn addresses() -> Vec<Ipv4Addr> {
    if let Ok(ip) = std::env::var("BRIM_COMPANION_BIND")
        && let Ok(ip) = ip.parse::<Ipv4Addr>()
        && !ip.is_unspecified()
    {
        return vec![ip];
    }
    let mut out = Vec::new();
    // Connecting a UDP socket sends nothing; it only picks the outgoing interface.
    if let Ok(sock) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        && sock.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).is_ok()
        && let Ok(SocketAddr::V4(a)) = sock.local_addr()
    {
        out.push(*a.ip());
    }
    if let Ok(addrs) = std::net::ToSocketAddrs::to_socket_addrs(&(pc_name().as_str(), 0)) {
        for a in addrs {
            if let SocketAddr::V4(a) = a
                && (a.ip().is_private())
                && !out.contains(a.ip())
            {
                out.push(*a.ip());
            }
        }
    }
    out.retain(|ip| !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified());
    out.truncate(3);
    out
}

/// The `_brim._tcp.local` mDNS record, withdrawn when dropped.
pub struct Registration {
    request: Option<Box<(DNS_SERVICE_REGISTER_REQUEST, Vec<Vec<u16>>)>>,
}

// The request only points at its own boxed strings and Windows' instance.
unsafe impl Send for Registration {}

unsafe extern "system" fn registered(status: u32, _ctx: *const core::ffi::c_void, instance: *const DNS_SERVICE_INSTANCE) {
    if status != 0 {
        log(format!("companion: mDNS registration failed ({status})"));
    }
    if !instance.is_null() {
        unsafe { DnsServiceFreeInstance(instance) };
    }
}

impl Registration {
    fn new(port: u16, fingerprint: &str) -> Self {
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let strings = vec![
            wide(&format!("Brim on {}._brim._tcp.local", pc_name())),
            wide(&format!("{}.local", pc_name())),
            wide("id"),
            wide(fingerprint),
            wide("v"),
            wide("1"),
        ];
        unsafe {
            let keys = [PCWSTR(strings[2].as_ptr()), PCWSTR(strings[4].as_ptr())];
            let values = [PCWSTR(strings[3].as_ptr()), PCWSTR(strings[5].as_ptr())];
            let instance = DnsServiceConstructInstance(PCWSTR(strings[0].as_ptr()), PCWSTR(strings[1].as_ptr()), None, None, port, 0, 0, 2, keys.as_ptr(), values.as_ptr());
            if instance.is_null() {
                return Self { request: None };
            }
            let request = DNS_SERVICE_REGISTER_REQUEST {
                Version: DNS_QUERY_REQUEST_VERSION1.0,
                InterfaceIndex: 0,
                pServiceInstance: instance,
                pRegisterCompletionCallback: Some(registered),
                ..Default::default()
            };
            let boxed = Box::new((request, strings));
            let status = DnsServiceRegister(&boxed.0, None);
            // DNS_REQUEST_PENDING: the callback says how it went.
            if status != 9506 {
                log(format!("companion: mDNS register returned {status}"));
                DnsServiceFreeInstance(boxed.0.pServiceInstance);
                return Self { request: None };
            }
            Self { request: Some(boxed) }
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(r) = self.request.take() {
            unsafe {
                let _ = DnsServiceDeRegister(&r.0, None);
            }
            // The deregistration finishes asynchronously and still reads the request.
            std::mem::forget(r);
        }
    }
}

/// `companion.txt`: Brim's private key (DPAPI-sealed) and the paired phones.
fn load() -> Stored {
    parse_store(&crate::util::load_pairs(FILE), &|sealed| crypto::unprotect(sealed).ok())
}

/// What `companion.txt` holds.
struct Stored {
    me: Option<KeyPair>,
    phones: Vec<Phone>,
    primary: Option<PublicKey>,
    /// Phone lines that couldn't be read, word for word, so saving doesn't lose them.
    unread: Vec<String>,
}

fn parse_store(pairs: &[(String, String)], unprotect: &dyn Fn(&[u8]) -> Option<Vec<u8>>) -> Stored {
    let me = pairs
        .iter()
        .find(|(k, _)| k == "key")
        .and_then(|(_, v)| unb64(v))
        .and_then(|sealed| unprotect(&sealed))
        .and_then(|bytes| KeyPair::from_private(&bytes).ok());
    let (mut phones, mut unread) = (Vec::new(), Vec::new());
    for (_, v) in pairs.iter().filter(|(k, _)| k == "phone") {
        let phone = (|| {
            let mut parts = v.splitn(3, ' ');
            let id: PublicKey = unb64(parts.next()?)?.try_into().ok()?;
            let sealed = unb64(parts.next()?)?;
            let pair_key: [u8; 32] = unprotect(&sealed)?.try_into().ok()?;
            Some(Phone { id, pair_key, name: parts.next().unwrap_or("Phone").to_string() })
        })();
        match phone {
            Some(p) => phones.push(p),
            None => {
                log("companion: a paired phone's key couldn't be read; keeping it");
                unread.push(v.clone());
            }
        }
    }
    let primary = pairs.iter().find(|(k, _)| k == "primary").and_then(|(_, v)| unb64(v)).and_then(|v| v.try_into().ok());
    Stored { me, phones, primary, unread }
}

/// Before Brim replaces a key it couldn't read: a copy of the file, in case Windows can read it later.
fn keep_a_copy(s: &State) {
    if s.unread.is_empty() && crate::util::load_pairs(FILE).iter().all(|(k, _)| k != "key") {
        return;
    }
    let dir = crate::util::data_dir();
    if let Err(e) = std::fs::copy(dir.join(FILE), dir.join("companion.unreadable.txt")) {
        log(format!("companion: couldn't keep a copy of the store: {e}"));
    }
}

/// Writes everything or nothing: a key that won't encrypt today mustn't cost a phone its pairing.
fn store_text(s: &State, protect: &dyn Fn(&[u8]) -> Option<Vec<u8>>) -> Option<String> {
    let mut text = String::from("# Brim companion. The keys are encrypted for this Windows user (DPAPI).\n");
    if let Some(me) = &s.me {
        let sealed = protect(&me.private_bytes().ok()?)?;
        text.push_str(&format!("key={}\n", b64(&sealed)));
    }
    for p in &s.phones {
        let sealed = protect(&p.pair_key)?;
        text.push_str(&format!("phone={} {} {}\n", b64(&p.id), b64(&sealed), p.name.replace(['\r', '\n'], " ")));
    }
    for line in &s.unread {
        text.push_str(&format!("phone={line}\n"));
    }
    if let Some(primary) = s.primary {
        text.push_str(&format!("primary={}\n", b64(&primary)));
    }
    Some(text)
}

fn save(s: &State) {
    match store_text(s, &|plain| crypto::protect(plain).ok()) {
        Some(text) => crate::util::save_text(FILE, &text),
        None => log("companion: couldn't encrypt the store; left the file as it was"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_ids_stay_in_their_half() {
        let (a, b) = ([1u8; 64], [2u8; 64]);
        for key in ["0|com.whatsapp|1|null|10123", "", "x"] {
            assert!(is_phone(toast_id(&a, key)));
            assert_ne!(toast_id(&a, key), toast_id(&b, key));
        }
        assert_ne!(toast_id(&a, "a"), toast_id(&a, "b"));
    }

    /// A stand-in for DPAPI that fails on demand.
    fn sealed(b: &[u8]) -> Vec<u8> {
        let mut v = b"ok".to_vec();
        v.extend_from_slice(b);
        v
    }

    fn opened(b: &[u8]) -> Option<Vec<u8>> {
        b.strip_prefix(b"ok").map(<[u8]>::to_vec)
    }

    #[test]
    fn a_phone_that_cannot_be_read_survives_a_save() {
        let id = [7u8; 64];
        let good = format!("{} {} Redmi", b64(&id), b64(&sealed(&[9u8; 32])));
        let bad = format!("{} {} Pixel", b64(&[8u8; 64]), b64(b"xxunreadable"));
        let pairs = vec![("phone".to_string(), good), ("phone".to_string(), bad.clone())];

        let stored = parse_store(&pairs, &opened);
        assert_eq!(stored.phones.len(), 1);
        assert_eq!(stored.phones[0].name, "Redmi");
        assert_eq!(stored.unread, vec![bad.clone()]);

        let state = State { phones: stored.phones, unread: stored.unread, ..empty_state() };
        let text = store_text(&state, &|p| Some(sealed(p))).unwrap();
        assert!(text.contains(&format!("phone={bad}\n")), "the unread line is saved word for word");
        assert_eq!(text.matches("phone=").count(), 2);
    }

    #[test]
    fn a_key_that_will_not_encrypt_leaves_the_file_alone() {
        let phone = Phone { id: [7u8; 64], name: "Redmi".into(), pair_key: [9u8; 32] };
        let state = State { phones: vec![phone], ..empty_state() };
        assert!(store_text(&state, &|_| None).is_none());
    }

    fn empty_state() -> State {
        State {
            unread: Vec::new(),
            me: None,
            phones: Vec::new(),
            primary: None,
            pairing: None,
            listening: None,
            links: Vec::new(),
            keys: BTreeMap::new(),
            clip: false,
        }
    }

    #[test]
    fn percent_encodes_names() {
        assert_eq!(percent("DESKTOP-1 é"), "DESKTOP-1%20%C3%A9");
    }
}
