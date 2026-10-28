//! Add-ons: small programs of their own that Brim starts only while they're switched on, and talks
//! to over a local named pipe (`docs/notes/addons-protocol.md`). Off, one costs nothing; if one
//! crashes, the notch carries on; removing one deletes its folder.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use brim_addon::pipe::{Lines, Pipe};
use brim_addon::{Value, kind, obj, parse};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::*;
use windows::core::{HSTRING, PWSTR};

use crate::app::WM_ADDON;
use crate::menu::Item;
use crate::store::{self, Installed, Listing};
use crate::trust::Held;
use crate::util::{self, data_dir, wide};

/// An add-on Brim knows about. Each is built in this workspace; a developer's build next to
/// brim.exe is used as it is, and everyone else downloads a signed one from the catalogue
/// (`store`). Add-ons the catalogue lists but this Brim doesn't are added as they're found.
pub struct Entry {
    pub id: &'static str,
    pub name: &'static str,
    pub exe: &'static str,
    pub icon: &'static str,
    /// What it costs, said before it's switched on.
    pub cost: &'static str,
}

pub const CATALOG: &[Entry] = &[
    Entry { id: "crosshair", name: "Crosshair", exe: "brim-crosshair.exe", icon: "\u{E710}", cost: "About 2 MB of memory while on, no CPU while still" },
    Entry {
        id: "clips",
        name: "Clips",
        exe: "brim-clips.exe",
        icon: "\u{E714}",
        cost: "About 150 MB of memory and a little GPU while on (the last 30 s, kept in memory)",
    },
];

/// How long an add-on has to open its pipe after it starts.
const CONNECT_MS: u32 = 10_000;
/// Crashes this close together and Brim stops restarting it.
const CRASHES: usize = 3;
const CRASH_WINDOW: Duration = Duration::from_secs(60);
/// Thumbnails are decoded to this many pixels square.
pub const THUMB_PX: u32 = 96;
/// Ids of the Add-ons page's rows: `PAGE + slot * 256 + n`, where n is 0 for the switch, 1 for
/// Remove, `ADD` for Add or Update, and 2 onwards for the add-on's own settings. Only used inside
/// the page's menu.
const PAGE: u32 = 0x10000;
const ADD: u32 = 250;
/// The catalogue is read again when the page opens this long after the last read.
const CATALOGUE_AGE: Duration = Duration::from_secs(3600);

/// One of an add-on's own settings, as it declared it.
pub struct Opt {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub icon: String,
    pub choices: Vec<String>,
    pub value: i32,
    pub min: i32,
    pub max: i32,
    pub step: i32,
}

impl Opt {
    fn parse(v: &Value) -> Option<Opt> {
        let num = |k, d| v.int(k).map_or(d, |n| n.clamp(-1_000_000, 1_000_000) as i32);
        let value = match v.get("value") {
            Some(Value::Bool(b)) => *b as i32,
            _ => num("value", 0),
        };
        let (min, max) = (num("min", 0), num("max", 100));
        Some(Opt {
            id: short(v.str("id")?, 40),
            kind: v.str("kind")?.to_string(),
            label: short(v.str("label").unwrap_or(""), 48),
            icon: v.str("icon").map(|s| short(s, 2)).unwrap_or_default(),
            choices: v.list("choices").iter().filter_map(Value::as_str).take(16).map(|c| short(c, 24)).collect(),
            value,
            min: min.min(max),
            max: max.max(min + 1),
            step: num("step", 1).max(1),
        })
    }
}

/// What a running add-on asked to show in the notch.
pub struct Show {
    pub slot: usize,
    pub icon: &'static str,
    pub color: Option<[u8; 3]>,
    pub text: String,
    pub detail: String,
    /// Up to two buttons: (label, action id).
    pub actions: Vec<(&'static str, &'static str)>,
    /// A decoded thumbnail, `THUMB_PX` square, premultiplied BGRA.
    pub thumb: Option<Vec<u8>>,
}

/// What the app should do after a message from an add-on.
pub enum Reaction {
    None,
    Show(Show),
    /// Something on the Add-ons page or the notch's dot changed.
    Redraw,
}

enum Event {
    Line(Value, Option<Vec<u8>>),
    Gone,
}

/// A message from an add-on's reader thread, for the add-on started as `run_id`.
struct Note {
    slot: usize,
    run_id: u32,
    event: Event,
}

struct Run {
    run_id: u32,
    process: HANDLE,
    out: Sender<String>,
    pipe: Arc<Pipe>,
    /// It said hello and was welcomed.
    ready: bool,
}

pub struct Slot {
    pub entry: &'static Entry,
    run: Option<Run>,
    /// Switched on in the settings.
    pub wanted: bool,
    /// Its own words for the Add-ons page, or Brim's when it stopped.
    pub status: String,
    pub options: Vec<Opt>,
    crashes: Vec<Instant>,
    /// It crashed too often; it stays off until switched on again.
    given_up: bool,
    /// A dot in the resting notch while it's busy (recording, say).
    pub dot: Option<[u8; 3]>,
    last_show: Option<Instant>,
    /// What the catalogue says of it, once it's been read.
    pub listing: Option<Listing>,
    /// Installed from a download: what was checked when it was.
    pub record: Option<Installed>,
    /// A download is under way.
    adding: bool,
}

/// What came back from the catalogue's threads.
enum Fetched {
    Catalogue(Result<Vec<Listing>, String>),
    Added(usize, Result<Installed, String>),
}

enum Catalogue {
    Unread,
    Reading,
    Read(Instant),
    Failed(String),
}

pub struct Addons {
    pub slots: Vec<Slot>,
    /// Every add-on runs in this job, so they all end when Brim does, even if Brim crashes.
    job: HANDLE,
    tx: Sender<Note>,
    rx: Receiver<Note>,
    run_id: u32,
    catalogue: Catalogue,
    fetched_tx: Sender<Fetched>,
    fetched: Receiver<Fetched>,
}

fn new_slot(entry: &'static Entry) -> Slot {
    let record = store::installed(&addon_dir(entry)).filter(|r| r.id == entry.id);
    Slot { entry, run: None, wanted: false, status: String::new(), options: Vec::new(), crashes: Vec::new(), given_up: false, dot: None, last_show: None, listing: None, record, adding: false }
}

/// An `Entry` for an add-on only the catalogue (or an earlier download) knows. Made once per id.
fn entry_for(id: &str, name: &str, icon: &str, cost: &str) -> &'static Entry {
    let icon = if icon.is_empty() { "\u{E74C}" } else { intern(icon) };
    Box::leak(Box::new(Entry { id: intern(id), name: intern(name), exe: intern(&store::exe_name(id)), icon, cost: intern(cost) }))
}

impl Addons {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        let (fetched_tx, fetched) = channel();
        let mut a = Addons {
            slots: CATALOG.iter().map(new_slot).collect(),
            job: make_job().inspect_err(|e| util::log(format!("addons: no job object: {e}"))).unwrap_or_default(),
            tx,
            rx,
            run_id: 0,
            catalogue: Catalogue::Unread,
            fetched_tx,
            fetched,
        };
        // Downloads of add-ons this Brim doesn't list itself.
        for r in store::all_installed() {
            if a.find(&r.id).is_none() {
                a.slots.push(new_slot(entry_for(&r.id, &r.name, &r.icon, &r.cost)));
            }
        }
        a
    }

    pub fn find(&self, id: &str) -> Option<usize> {
        self.slots.iter().position(|s| s.entry.id == id)
    }

    /// Ids that are switched on, for the settings.
    pub fn wanted_ids(&self) -> Vec<String> {
        self.slots.iter().filter(|s| s.wanted).map(|s| s.entry.id.to_string()).collect()
    }

    /// The colour of the notch's dot, if an add-on wants one.
    pub fn dot(&self) -> Option<[u8; 3]> {
        self.slots.iter().filter(|s| s.run.is_some()).find_map(|s| s.dot)
    }

    /// Switches an add-on on (installing it from the local build if needed) or off.
    pub fn set_on(&mut self, i: usize, on: bool) {
        let s = &mut self.slots[i];
        s.wanted = on;
        if on {
            s.given_up = false;
            s.crashes.clear();
            if s.run.is_none() {
                self.launch(i);
            }
        } else {
            self.stop(i);
            self.slots[i].status.clear();
        }
    }

    fn launch(&mut self, i: usize) {
        let entry = self.slots[i].entry;
        let started = if local_build(entry).is_some() {
            install(entry).and_then(|exe| self.spawn(i, &exe, None))
        } else if let Some(r) = self.slots[i].record.clone() {
            // A download: checked again, and held so it can't change before it starts.
            match store::open_verified(&addon_dir(entry), &r) {
                Ok(held) => {
                    let exe = held.path.clone();
                    self.spawn(i, &exe, Some(held))
                }
                Err(e) => Err(format!("Refused to start it: {e}")),
            }
        } else {
            Err("Not installed".into())
        };
        if let Err(e) = started {
            util::log(format!("addon {}: {e}", entry.id));
            self.slots[i].status = e;
        }
    }

    /// Starts the add-on's exe. A download comes `held`, and must be the very file that starts.
    fn spawn(&mut self, i: usize, exe: &std::path::Path, held: Option<Held>) -> Result<(), String> {
        let entry = self.slots[i].entry;
        let name = format!(r"\\.\pipe\brim-addon-{}-{}-{:016x}", std::process::id(), entry.id, nonce());
        let pipe = Pipe::serve(&name).map_err(|e| format!("Couldn't open its pipe: {e}"))?;
        let mut cmd = wide(&format!("\"{}\" {} {}", exe.display(), brim_addon::PIPE_ARG, name));
        let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        let dir = HSTRING::from(exe.parent().unwrap_or(exe).as_os_str());
        unsafe {
            // Suspended until it's in the job, so it can't outlive Brim.
            CreateProcessW(&HSTRING::from(exe.as_os_str()), Some(PWSTR(cmd.as_mut_ptr())), None, None, false, CREATE_SUSPENDED, None, &dir, &si, &mut pi)
                .map_err(|e| format!("Couldn't start it: {}", e.message()))?;
            if held.as_ref().is_some_and(|h| !h.is_image_of(pi.hProcess)) {
                let _ = TerminateProcess(pi.hProcess, 1);
                let _ = CloseHandle(pi.hThread);
                let _ = CloseHandle(pi.hProcess);
                return Err("Refused to start it: it changed as it started".into());
            }
            if let Err(e) = AssignProcessToJobObject(self.job, pi.hProcess) {
                util::log(format!("addon {}: not in the job: {e}", entry.id));
            }
            ResumeThread(pi.hThread);
            let _ = CloseHandle(pi.hThread);
        }
        self.run_id += 1;
        let run_id = self.run_id;
        let (out, out_rx) = channel::<String>();
        let writer = pipe.clone();
        std::thread::spawn(move || {
            for line in out_rx {
                if writer.write_all(line.as_bytes()).is_err() {
                    break;
                }
            }
        });
        let (reader, tx, welcome, child) = (pipe.clone(), self.tx.clone(), out.clone(), pi.dwProcessId);
        let dir = addon_dir(entry);
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            serve(reader, child, entry, dir, welcome, |event| {
                let _ = tx.send(Note { slot: i, run_id, event });
                util::post(WM_ADDON);
            });
        });
        let s = &mut self.slots[i];
        s.run = Some(Run { run_id, process: pi.hProcess, out, pipe, ready: false });
        s.status = "Starting…".into();
        s.options.clear();
        s.dot = None;
        Ok(())
    }

    /// Asks it to quit, and ends it if it hasn't within a moment. Never blocks the caller.
    fn stop(&mut self, i: usize) {
        let Some(run) = self.slots[i].run.take() else { return };
        let _ = run.out.send(line(&obj(&[("type", "quit".into())])));
        let (process, pipe) = (SendHandle(run.process), run.pipe);
        drop(run.out);
        std::thread::spawn(move || {
            let process = process;
            unsafe {
                if WaitForSingleObject(process.0, 1500) != WAIT_OBJECT_0 {
                    let _ = TerminateProcess(process.0, 1);
                }
                let _ = CloseHandle(process.0);
            }
            pipe.cancel();
        });
        let s = &mut self.slots[i];
        s.options.clear();
        s.dot = None;
    }

    /// Stops it and deletes its folder (the exe and its settings).
    pub fn remove(&mut self, i: usize) {
        self.set_on(i, false);
        let dir = addon_dir(self.slots[i].entry);
        std::thread::spawn(move || {
            // Give the process a moment to go so its exe can be deleted.
            for _ in 0..20 {
                if std::fs::remove_dir_all(&dir).is_ok() || !dir.exists() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        self.slots[i].status = "Removed".into();
        self.slots[i].record = None;
    }

    /// Reads the catalogue on a thread of its own, unless it's being read already.
    pub fn read_catalogue(&mut self) {
        if matches!(self.catalogue, Catalogue::Reading) {
            return;
        }
        self.catalogue = Catalogue::Reading;
        let tx = self.fetched_tx.clone();
        let _ = std::thread::Builder::new().name("addons-catalogue".into()).spawn(move || {
            let _ = tx.send(Fetched::Catalogue(store::catalogue()));
            util::post(WM_ADDON);
        });
    }

    /// Downloads the catalogue's build of an add-on (Add, or Update) on a thread of its own.
    pub fn add(&mut self, i: usize) {
        let s = &mut self.slots[i];
        let Some(listing) = s.listing.clone().filter(|_| !s.adding) else { return };
        s.adding = true;
        s.status = if s.record.is_some() { "Updating…".into() } else { "Adding…".into() };
        let tx = self.fetched_tx.clone();
        let _ = std::thread::Builder::new().name("addons-add".into()).spawn(move || {
            let _ = tx.send(Fetched::Added(i, store::install(&listing)));
            util::post(WM_ADDON);
        });
    }

    fn on_fetched(&mut self, f: Fetched) -> Reaction {
        match f {
            Fetched::Catalogue(Ok(list)) => {
                for l in list {
                    let i = self.find(&l.id).unwrap_or_else(|| {
                        self.slots.push(new_slot(entry_for(&l.id, &l.name, &l.icon, &l.cost)));
                        self.slots.len() - 1
                    });
                    self.slots[i].listing = Some(l);
                }
                self.catalogue = Catalogue::Read(Instant::now());
                Reaction::Redraw
            }
            Fetched::Catalogue(Err(e)) => {
                util::log(format!("addons: catalogue: {e}"));
                self.catalogue = Catalogue::Failed(e);
                Reaction::Redraw
            }
            Fetched::Added(i, got) => {
                let s = &mut self.slots[i];
                s.adding = false;
                let entry = s.entry;
                let (text, detail) = match got {
                    Ok(r) => {
                        util::log(format!("addon {}: installed {}", r.id, r.version));
                        let wanted = s.wanted;
                        let detail = if wanted { format!("Now on version {}", r.version) } else { "Switch it on from the Add-ons page".into() };
                        s.record = Some(r);
                        s.status.clear();
                        if wanted {
                            // An update: the old one stops and the new one starts.
                            self.stop(i);
                            self.launch(i);
                        }
                        (format!("{} added", entry.name), detail)
                    }
                    Err(e) => {
                        util::log(format!("addon {}: not added: {e}", entry.id));
                        s.status = format!("Not added: {e}");
                        (format!("Couldn't add {}", entry.name), e)
                    }
                };
                Reaction::Show(Show { slot: i, icon: entry.icon, color: None, text: short(&text, 80), detail: short(&detail, 80), actions: Vec::new(), thumb: None })
            }
        }
    }

    pub fn stop_all(&mut self) {
        for i in 0..self.slots.len() {
            self.stop(i);
        }
    }

    /// Sends a message to a running add-on.
    pub fn send(&self, i: usize, msg: &Value) {
        if let Some(run) = self.slots[i].run.as_ref().filter(|r| r.ready) {
            let _ = run.out.send(line(msg));
        }
    }

    /// A button in a notice it showed, or one of its action settings.
    pub fn action(&self, i: usize, id: &str) {
        self.send(i, &obj(&[("type", "action".into()), ("id", id.into())]));
    }

    /// Runs the first action setting a running add-on declared (Clips' Save), as if clicked.
    pub fn first_action(&self, i: usize) {
        if let Some(o) = self.slots[i].options.iter().find(|o| o.kind == "action") {
            self.action(i, &o.id);
        }
    }

    /// Takes the next message from the add-ons' threads, if any.
    pub fn next(&mut self) -> Option<Reaction> {
        if let Ok(f) = self.fetched.try_recv() {
            return Some(self.on_fetched(f));
        }
        let note = self.rx.try_recv().ok()?;
        let s = &mut self.slots[note.slot];
        if s.run.as_ref().is_none_or(|r| r.run_id != note.run_id) {
            // From a run that was already stopped.
            return Some(Reaction::None);
        }
        let msg = match note.event {
            Event::Gone => return Some(self.gone(note.slot)),
            Event::Line(msg, thumb) => (msg, thumb),
        };
        Some(self.on_message(note.slot, msg.0, msg.1))
    }

    fn gone(&mut self, i: usize) -> Reaction {
        let s = &mut self.slots[i];
        let Some(run) = s.run.take() else { return Reaction::None };
        let mut code = 0u32;
        unsafe {
            let _ = WaitForSingleObject(run.process, 500);
            let _ = GetExitCodeProcess(run.process, &mut code);
            let _ = CloseHandle(run.process);
        }
        s.options.clear();
        s.dot = None;
        if !s.wanted {
            return Reaction::Redraw;
        }
        let now = Instant::now();
        s.crashes.retain(|t| now.duration_since(*t) < CRASH_WINDOW);
        s.crashes.push(now);
        util::log(format!("addon {} ended unexpectedly (exit code {code:#x})", s.entry.id));
        if s.crashes.len() >= CRASHES {
            s.given_up = true;
            s.status = format!("Stopped: it quit {CRASHES} times in a minute");
            return Reaction::Redraw;
        }
        self.launch(i);
        self.slots[i].status = "Restarted after it quit".into();
        Reaction::Redraw
    }

    fn on_message(&mut self, i: usize, msg: Value, thumb: Option<Vec<u8>>) -> Reaction {
        let s = &mut self.slots[i];
        match kind(&msg) {
            "ready" => {
                if let Some(run) = &mut s.run {
                    run.ready = true;
                }
                s.status = "On".into();
                Reaction::Redraw
            }
            "status" => {
                s.status = short(msg.str("text").unwrap_or(""), 60);
                Reaction::Redraw
            }
            "options" => {
                s.options = msg.list("items").iter().filter_map(Opt::parse).take(24).collect();
                Reaction::Redraw
            }
            "indicator" => {
                s.dot = if msg.bool("on") == Some(true) { Some(msg.str("color").and_then(parse_color).unwrap_or([255, 69, 58])) } else { None };
                Reaction::Redraw
            }
            "show" => {
                // A flood of notices is thinned out rather than queued.
                let now = Instant::now();
                if s.last_show.is_some_and(|t| now.duration_since(t) < Duration::from_millis(250)) {
                    return Reaction::None;
                }
                s.last_show = Some(now);
                let actions = msg
                    .list("actions")
                    .iter()
                    .filter_map(|a| Some((intern(&short(a.str("label")?, 14)), intern(&short(a.str("id")?, 40)))))
                    .take(2)
                    .collect();
                Reaction::Show(Show {
                    slot: i,
                    icon: intern(&short(msg.str("icon").unwrap_or(s.entry.icon), 2)),
                    color: msg.str("color").and_then(parse_color),
                    text: short(msg.str("text").unwrap_or(""), 80),
                    detail: short(msg.str("detail").unwrap_or(""), 80),
                    actions,
                    thumb,
                })
            }
            _ => Reaction::None,
        }
    }

    /// Memory the add-on's process is using, MB.
    fn memory_mb(&self, i: usize) -> Option<f32> {
        let run = self.slots[i].run.as_ref()?;
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
        let ok = unsafe { K32GetProcessMemoryInfo(run.process, &mut pmc as *mut _ as *mut PROCESS_MEMORY_COUNTERS, pmc.cb) };
        ok.as_bool().then(|| pmc.PrivateUsage as f32 / (1024.0 * 1024.0))
    }

    /// The Add-ons page: each add-on's switch, what it costs (or is using now), and, while it
    /// runs, its own settings. One not installed yet offers Add, with its cost and size. Opening
    /// the page reads the catalogue if it hasn't been read lately.
    pub fn page(&mut self) -> Vec<Item> {
        let stale = match self.catalogue {
            Catalogue::Unread | Catalogue::Failed(_) => true,
            Catalogue::Read(t) => t.elapsed() > CATALOGUE_AGE,
            Catalogue::Reading => false,
        };
        if stale {
            self.read_catalogue();
        }
        let mut items = vec![Item::Header { id: 0, title: "Add-ons".into(), detail: "Each runs on its own, only while it's on".into() }];
        for (i, s) in self.slots.iter().enumerate() {
            let base = PAGE + i as u32 * 256;
            let built = local_build(s.entry).is_some();
            let installed = built || s.record.is_some();
            items.push(Item::Separator);
            if !installed {
                match &s.listing {
                    Some(l) => {
                        let label = if s.adding { format!("Adding {}…", s.entry.name) } else { format!("Add {}", s.entry.name) };
                        items.push(Item::Action { id: base + ADD, icon: s.entry.icon, label, accent: true, enabled: !s.adding, stay: false });
                        let cost = if l.cost.is_empty() { s.entry.cost } else { l.cost.as_str() };
                        let size = if l.size > 0 { format!(" · {:.1} MB download", l.size as f32 / (1024.0 * 1024.0)) } else { String::new() };
                        let note = if s.status.is_empty() || s.adding { format!("{cost}{size}") } else { s.status.clone() };
                        items.push(Item::Note(note));
                    }
                    None => {
                        items.push(Item::Action { id: 0, icon: s.entry.icon, label: s.entry.name.into(), accent: false, enabled: false, stay: false });
                        let note = match self.catalogue {
                            Catalogue::Reading | Catalogue::Unread => "Looking in the catalogue…",
                            _ => "Not in the catalogue yet",
                        };
                        items.push(Item::Note(note.into()));
                    }
                }
                continue;
            }
            items.push(Item::Toggle { id: base, icon: s.entry.icon, label: s.entry.name.into(), on: s.wanted && !s.given_up });
            let note = match self.memory_mb(i) {
                Some(mb) if s.status.is_empty() || s.status == "On" => format!("Using {mb:.1} MB now"),
                Some(mb) => format!("{} · {mb:.1} MB", s.status),
                None if !s.status.is_empty() && s.wanted => s.status.clone(),
                None => s.entry.cost.into(),
            };
            items.push(Item::Note(note));
            for (n, o) in s.options.iter().enumerate() {
                let id = base + 2 + n as u32;
                let icon = if o.icon.is_empty() { "\u{E713}" } else { intern(&o.icon) };
                items.push(match o.kind.as_str() {
                    "toggle" => Item::Toggle { id, icon, label: o.label.clone(), on: o.value != 0 },
                    "choice" if !o.choices.is_empty() => Item::Choice { id, icon, label: o.label.clone(), options: o.choices.clone(), index: (o.value.max(0) as usize).min(o.choices.len() - 1) },
                    "slider" => Item::Slider { id, icon, label: o.label.clone(), min: o.min, max: o.max, step: o.step, value: o.value.clamp(o.min, o.max) },
                    _ => Item::Action { id, icon, label: o.label.clone(), accent: false, enabled: true, stay: true },
                });
            }
            let update = s.record.as_ref().zip(s.listing.as_ref()).filter(|(r, l)| !built && store::newer(&l.version, &r.version));
            if let Some((_, l)) = update {
                let label = if s.adding { "Updating…".into() } else { format!("Update to {}", l.version) };
                items.push(Item::Action { id: base + ADD, icon: "\u{E896}", label, accent: true, enabled: !s.adding, stay: false });
            }
            if installed_exe(s.entry).exists() && !s.wanted {
                items.push(Item::Action { id: base + 1, icon: "\u{E74D}", label: format!("Remove {}", s.entry.name), accent: false, enabled: true, stay: false });
            }
        }
        if let Catalogue::Failed(e) = &self.catalogue {
            items.push(Item::Separator);
            items.push(Item::Note(short(&format!("Couldn't read the catalogue: {e}"), 80)));
        }
        items
    }

    /// A row on the Add-ons page was used. Returns true when the add-on was switched on or off
    /// (so the settings need saving).
    pub fn page_command(&mut self, id: u32, value: i32) -> bool {
        let Some(rel) = id.checked_sub(PAGE) else { return false };
        let (i, n) = ((rel / 256) as usize, rel % 256);
        if i >= self.slots.len() {
            return false;
        }
        match n {
            0 => {
                let on = !(self.slots[i].wanted && !self.slots[i].given_up);
                self.set_on(i, on);
                true
            }
            1 => {
                self.remove(i);
                true
            }
            ADD => {
                self.add(i);
                false
            }
            n => {
                let Some(o) = self.slots[i].options.get_mut(n as usize - 2) else { return false };
                let sent = match o.kind.as_str() {
                    "toggle" => {
                        o.value = (o.value == 0) as i32;
                        Some(Value::Bool(o.value != 0))
                    }
                    "choice" => {
                        o.value = (o.value + 1) % o.choices.len().max(1) as i32;
                        Some(Value::from(o.value))
                    }
                    "slider" => {
                        o.value = value;
                        Some(Value::from(value))
                    }
                    _ => None,
                };
                let oid = o.id.clone();
                match sent {
                    Some(v) => self.send(i, &obj(&[("type", "set".into()), ("id", oid.into()), ("value", v)])),
                    None => self.action(i, &oid),
                }
                false
            }
        }
    }
}

/// The reader side of one run: waits for the add-on to connect, checks it's the process Brim
/// started and that it speaks this protocol, welcomes it, then hands each message on.
fn serve(pipe: Arc<Pipe>, child: u32, entry: &'static Entry, dir: PathBuf, out: Sender<String>, mut emit: impl FnMut(Event)) {
    let ok = (|| {
        let pid = pipe.accept(CONNECT_MS).ok()?;
        if pid != child {
            return None;
        }
        let mut lines = Lines::new(pipe.clone());
        let hello = parse(&lines.next_line()?)?;
        let fits = kind(&hello) == "hello" && hello.str("id") == Some(entry.id) && hello.int("v") == Some(brim_addon::VERSION);
        let welcome = obj(&[
            ("v", brim_addon::VERSION.into()),
            ("type", "welcome".into()),
            ("ok", fits.into()),
            ("brim", env!("CARGO_PKG_VERSION").into()),
            ("dir", dir.display().to_string().into()),
        ]);
        let _ = out.send(line(&welcome));
        if !fits {
            return None;
        }
        emit(Event::Line(obj(&[("type", "ready".into())]), None));
        drop(out);
        while let Some(text) = lines.next_line() {
            let Some(msg) = parse(&text) else { continue };
            let thumb = (kind(&msg) == "show")
                .then(|| msg.str("image"))
                .flatten()
                .and_then(brim_addon::base64::decode)
                .and_then(|bytes| crate::media::square_pixels(&bytes, THUMB_PX).ok());
            emit(Event::Line(msg, thumb));
        }
        Some(())
    })();
    if ok.is_none() {
        util::log(format!("addon {}: didn't connect or speak the protocol", entry.id));
    }
    emit(Event::Gone);
}

fn line(v: &Value) -> String {
    format!("{}\n", v.to_json())
}

struct SendHandle(HANDLE);
unsafe impl Send for SendHandle {}

fn make_job() -> windows::core::Result<HANDLE> {
    unsafe {
        let job = CreateJobObjectW(None, None)?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // Closing Brim's handle (it quit or crashed) ends every add-on; a crashing add-on ends at
        // once instead of waiting on an error report.
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const _, size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32)?;
        Ok(job)
    }
}

pub fn addon_dir(entry: &Entry) -> PathBuf {
    data_dir().join("addons").join(entry.id)
}

fn installed_exe(entry: &Entry) -> PathBuf {
    addon_dir(entry).join(entry.exe)
}

/// The add-on as built next to brim.exe, if it is.
fn local_build(entry: &Entry) -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?.parent()?.join(entry.exe);
    p.exists().then_some(p)
}

/// Copies the local build into the add-on's folder when it's missing or older there, and returns
/// the installed exe.
fn install(entry: &Entry) -> Result<PathBuf, String> {
    let dest = installed_exe(entry);
    let modified = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if let Some(src) = local_build(entry)
        && (!dest.exists() || modified(&src) > modified(&dest))
    {
        std::fs::create_dir_all(addon_dir(entry)).map_err(|e| format!("Couldn't make its folder: {e}"))?;
        std::fs::copy(&src, &dest).map_err(|e| format!("Couldn't install it: {e}"))?;
    }
    if dest.exists() { Ok(dest) } else { Err("Not installed".into()) }
}

/// A random pipe-name suffix, so only the process Brim starts knows where to connect.
fn nonce() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(Instant::now().elapsed().as_nanos() ^ std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    h.finish()
}

/// At most `n` characters.
fn short(s: &str, n: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(n).collect()
}

/// "#rrggbb".
pub fn parse_color(s: &str) -> Option<[u8; 3]> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(h, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// A `&'static str` for the menu's and notch's glyphs and button labels, which add-ons send as
/// text. Each distinct string is kept once; past a few hundred, new ones show as nothing.
pub fn intern(s: &str) -> &'static str {
    use std::collections::HashSet;
    use std::sync::Mutex;
    static SEEN: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let Ok(mut seen) = SEEN.lock() else { return "" };
    let seen = seen.get_or_insert_with(HashSet::new);
    if let Some(&s) = seen.get(s) {
        return s;
    }
    if seen.len() >= 512 {
        return "";
    }
    let s: &'static str = Box::leak(s.to_string().into_boxed_str());
    seen.insert(s);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_declared_options() {
        let v = parse(r##"{"id":"shape","kind":"choice","label":"Shape","choices":["Cross","Dot"],"value":1}"##).unwrap();
        let o = Opt::parse(&v).unwrap();
        assert_eq!((o.kind.as_str(), o.choices.len(), o.value), ("choice", 2, 1));
        let t = Opt::parse(&parse(r#"{"id":"o","kind":"toggle","value":true}"#).unwrap()).unwrap();
        assert_eq!(t.value, 1);
        // A slider whose range is upside down still has a usable one.
        let s = Opt::parse(&parse(r#"{"id":"s","kind":"slider","min":10,"max":2,"step":0}"#).unwrap()).unwrap();
        assert!(s.min < s.max && s.step == 1);
        assert!(Opt::parse(&parse(r#"{"kind":"toggle"}"#).unwrap()).is_none());
    }

    #[test]
    fn colours_and_interning() {
        assert_eq!(parse_color("#ff453a"), Some([255, 69, 58]));
        assert_eq!(parse_color("red"), None);
        let a = intern("\u{E7C8}");
        assert!(std::ptr::eq(a, intern("\u{E7C8}")));
        assert_eq!(short("a\nbcdef", 3), "abc");
    }

    #[test]
    fn page_ids_round_trip() {
        let mut a = Addons::new();
        // Ids outside the page, or past the last add-on, do nothing.
        assert!(!a.page_command(5, 0));
        assert!(!a.page_command(PAGE + 256 * CATALOG.len() as u32, 0));
        // A setting row for an add-on that declared none does nothing either.
        assert!(!a.page_command(PAGE + 2, 0));
    }
}
