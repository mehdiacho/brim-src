//! Mirrored toast notifications, read on their own MTA thread and acted on when clicked.
//!
//! `UserNotificationListener.NotificationChanged` only fires for packaged apps. The packaged build
//! reads the list when it fires (and once a minute in case one is missed); an unpackaged build
//! can't subscribe, so it polls every 3 s like Nusa. The first read only records what is already in
//! Action Center; later ones hand each new toast to the UI thread. Without notification access
//! every read fails quickly and the thread keeps trying, which is what Nusa does too.
//!
//! The listener only gives the text. What a click does comes from the toast's own XML, which
//! Windows keeps in its notification database (`wpndatabase.db`, opened read-only through the
//! system's `winsqlite3.dll`): the launch argument, how it's delivered, and the buttons. A click is
//! then delivered the way Windows does it: a protocol launch opens the URI, and anything else goes
//! to the app's toast activator (`INotificationActivationCallback`), found in its package manifest
//! or under `AppUserModelId` in the registry. An app without one is just started.
//!
//! A toast with a reply box (an `<input>` and a button bound to it by `hint-inputId`) can be
//! answered from the notch: the typed text goes to the activator with the button's arguments, keyed
//! by the input's id, the same way Windows hands it over.
//!
//! Brim holds its notifications back when Windows would hold its banners (Do Not Disturb, a
//! presentation, a fullscreen game), letting only alarms, reminders and calls through, and leaves
//! out apps whose banners the user turned off. Alarms, reminders and calls stay up until they're
//! answered, as Windows keeps them.

use std::collections::{HashSet, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use windows::Data::Xml::Dom::{XmlDocument, XmlElement};
use windows::Foundation::{Size, TypedEventHandler};
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};
use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL, ERROR_SUCCESS, HMODULE};
use windows::Win32::Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily};
use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoAllowSetForegroundWindow, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::Notifications::{INotificationActivationCallback, NOTIFICATION_USER_INPUT_DATA};
use windows::Win32::UI::Shell::{
    AO_NONE, ApplicationActivationManager, IApplicationActivationManager, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, SW_SHOWNORMAL};
use windows::core::{Error, GUID, HSTRING, Interface, PCSTR, PCWSTR, PWSTR, Result, s, w};

use crate::app::WM_NOTIFICATION;
use crate::banners;
use crate::util::{log, post};

const POLL: Duration = Duration::from_secs(3);
/// With the change event, the list is still read this often in case an event goes missing.
const RESYNC: Duration = Duration::from_secs(60);
/// App icons are decoded to this many pixels square (32 DIP at 200%).
pub const ICON_PX: u32 = 64;
/// Windows shows at most three buttons on a toast; so does Brim.
const MAX_BUTTONS: usize = 3;

#[derive(Clone, Debug)]
pub struct Toast {
    /// The listener's id, to notice when it leaves the notification centre.
    pub id: u32,
    /// When it arrived, in 100 ns ticks since 1601.
    pub when: i64,
    pub app: String,
    pub aumid: String,
    pub title: String,
    pub body: String,
    /// What a click on the toast itself does.
    pub launch: Activation,
    /// Label and action of each button.
    pub buttons: Vec<(String, Activation)>,
    /// The app's toast activator, if it has one.
    pub activator: Option<GUID>,
    /// The toast's logo or the app's, premultiplied BGRA, `ICON_PX` square.
    pub icon: Option<Vec<u8>>,
    /// Each `<input>`'s id and its default value, sent along with every button.
    pub inputs: Vec<(String, String)>,
    /// A reply box, when the app has an activator to send the text to.
    pub reply: Option<Reply>,
    /// An alarm, reminder or call: it stays until it's acted on or put away.
    pub sticky: bool,
}

/// A sticky notification's turn is up and `waiting` are queued behind it: it goes to the back of
/// the line, so each of them gets its turn and it comes back after them, to stay until it's acted
/// on. With nothing waiting it stays, and is handed back.
pub fn give_way<T>(shown: T, waiting: &mut VecDeque<T>) -> Option<T> {
    if waiting.is_empty() {
        return Some(shown);
    }
    waiting.push_back(shown);
    None
}

/// A toast's text box and the button that sends what's typed in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    /// The `<input>`'s id; the app finds the text under it.
    pub input: String,
    pub placeholder: String,
    /// The send button's label.
    pub label: String,
    pub send: Activation,
}

impl Toast {
    /// What goes to the app with a button: every input's default, with `typed` in the reply box.
    pub fn user_input(&self, typed: Option<&str>) -> Vec<(String, String)> {
        let reply = self.reply.as_ref().map(|r| r.input.as_str());
        self.inputs
            .iter()
            .map(|(id, v)| match typed {
                Some(t) if reply == Some(id.as_str()) => (id.clone(), t.to_string()),
                _ => (id.clone(), v.clone()),
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Activation {
    /// Open this URI (`activationType="protocol"`).
    Protocol(String),
    /// Hand these arguments to the app (`foreground` or `background`).
    App(String),
    /// A system button (Dismiss, Snooze): it only puts the toast away.
    Dismiss,
    /// A phone notification: open it (`open`) or run its action (`action:N`) on the phone.
    Phone(String),
}

/// Toasts waiting for the UI thread, oldest first.
pub static QUEUE: Mutex<Vec<Toast>> = Mutex::new(Vec::new());
/// Toasts that left the notification centre (opened or cleared elsewhere, a call that ended).
pub static GONE: Mutex<Vec<u32>> = Mutex::new(Vec::new());
/// Toasts for the notifications page only: ones already there when Brim started, ones held back
/// while Windows is quiet, and ones from apps whose banners the user turned off.
pub static HELD: Mutex<Vec<Toast>> = Mutex::new(Vec::new());
/// Notifications already in the notification centre that the first poll reads for the page.
const SEED: usize = 40;

/// Set when the notifications thread should read the list now rather than at its next poll.
static WAKE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// Read the list now: something changed (a notification, or the banners switch).
pub fn wake() {
    *WAKE.0.lock().unwrap() = true;
    WAKE.1.notify_one();
}

/// Sleep until woken or for `most`.
fn wait(most: Duration) {
    let guard = WAKE.0.lock().unwrap();
    let (mut woken, _) = WAKE.1.wait_timeout_while(guard, most, |w| !*w).unwrap();
    *woken = false;
}

/// The change-event subscription, kept for as long as the thread runs.
enum Changes {
    /// Not tried yet: it needs notification access first.
    Untried,
    Subscribed { _listener: UserNotificationListener },
    /// Unpackaged, or it failed: poll.
    Unavailable,
}

fn subscribe(listener: &UserNotificationListener) -> Changes {
    let handler = TypedEventHandler::new(|_, _| {
        wake();
        Ok(())
    });
    match listener.NotificationChanged(&handler) {
        Ok(_) => {
            log("notifications: listening for changes");
            Changes::Subscribed { _listener: listener.clone() }
        }
        Err(e) => {
            log(format!("notifications: no change event ({e}), polling every {} s", POLL.as_secs()));
            Changes::Unavailable
        }
    }
}

pub fn spawn() {
    let _ = std::thread::Builder::new().name("notifications".into()).spawn(|| {
        crate::util::log_thread("notifications");
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let mut seen: Option<HashSet<u32>> = None;
        let mut last_error = None;
        let mut asked = false;
        // Whether Windows' banners were last turned off (true) or put back (false).
        let mut banners_off = None;
        let mut changes = Changes::Untried;
        loop {
            match poll(&mut seen, &mut asked, &mut banners_off, &mut changes) {
                Ok(()) => last_error = None,
                Err(e) => {
                    let code = e.code();
                    if last_error != Some(code) {
                        log(format!("notifications: {e}"));
                        last_error = Some(code);
                    }
                }
            }
            wait(if matches!(changes, Changes::Subscribed { .. }) { RESYNC } else { POLL });
        }
    });
}

fn poll(seen: &mut Option<HashSet<u32>>, asked: &mut bool, banners_off: &mut Option<bool>, changes: &mut Changes) -> Result<()> {
    let want = banners::WANTED.load(Ordering::Relaxed);
    if !want && *banners_off != Some(false) {
        banners::apply(false);
        *banners_off = Some(false);
    }
    let listener = UserNotificationListener::Current()?;
    let mut status = listener.GetAccessStatus()?;
    if status == UserNotificationListenerAccessStatus::Unspecified && !*asked {
        *asked = true;
        status = listener.RequestAccessAsync()?.join()?;
    }
    if status != UserNotificationListenerAccessStatus::Allowed {
        return Err(Error::from(E_ACCESSDENIED));
    }
    if matches!(changes, Changes::Untried) {
        *changes = subscribe(&listener);
    }
    // Only once Brim can read notifications, or they'd show nowhere.
    if want && *banners_off != Some(true) {
        banners::apply(true);
        *banners_off = Some(true);
    }
    let list = listener.GetNotificationsAsync(NotificationKinds::Toast)?.join()?;
    if seen.is_none() {
        log(format!("notifications: access allowed, {} in Action Center", list.Size()?));
    }
    let mut now = HashSet::new();
    let mut fresh = Vec::new();
    let mut held = Vec::new();
    // What's already there at the start only goes on the page: the newest few.
    let mut first = Vec::new();
    for i in 0..list.Size()? {
        let n = list.GetAt(i)?;
        let id = n.Id()?;
        now.insert(id);
        match seen {
            None => first.push((created(&n), n)),
            Some(s) if !s.contains(&id) => match toast(&n) {
                Ok(t) if own(&t) => {}
                Ok(t) if banners::muted(&t.aumid) => held.push(t),
                Ok(t) => {
                    banners::shown(&t.aumid);
                    fresh.push(t);
                }
                Err(e) => log(format!("notifications: reading {id}: {e}")),
            },
            Some(_) => {}
        }
    }
    first.sort_by_key(|(when, _)| std::cmp::Reverse(*when));
    for (_, n) in first.iter().take(SEED) {
        match toast(n) {
            Ok(t) if own(&t) => {}
            Ok(t) => held.push(t),
            Err(e) => log(format!("notifications: reading {}: {e}", n.Id().unwrap_or_default())),
        }
    }
    let gone: Vec<u32> = seen.as_ref().map(|s| s.difference(&now).copied().collect()).unwrap_or_default();
    *seen = Some(now);
    // Held ones are in the notification centre for later, as Windows' banners would be. Calls,
    // reminders and alarms still come through, as Do Not Disturb lets them by default.
    // With Do Not Disturb on "priority only", the apps the user set as priority come through too.
    let profile = if fresh.is_empty() { Profile::Off } else { quiet_profile() };
    if !fresh.is_empty() && (quiet() || profile != Profile::Off) {
        let before = fresh.len();
        let priority = if profile == Profile::Priority && !quiet() { priority_apps() } else { Vec::new() };
        let (keep, quiet): (Vec<_>, Vec<_>) = fresh.into_iter().partition(|t| t.sticky || is_priority(&priority, &t.aumid));
        fresh = keep;
        held.extend(quiet);
        log(format!("notifications: {} held back while Windows is quiet", before - fresh.len()));
    }
    if !fresh.is_empty() || !gone.is_empty() {
        log(format!("notifications: {} new, {} gone", fresh.len(), gone.len()));
    }
    if !gone.is_empty() {
        GONE.lock().unwrap().extend(gone);
    }
    if !fresh.is_empty() {
        QUEUE.lock().unwrap().extend(fresh);
    }
    if !held.is_empty() {
        HELD.lock().unwrap().extend(held);
    }
    if !QUEUE.lock().unwrap().is_empty() || !GONE.lock().unwrap().is_empty() || !HELD.lock().unwrap().is_empty() {
        post(WM_NOTIFICATION);
    }
    Ok(())
}

/// Brim's own notifications, which it never mirrors.
fn own(t: &Toast) -> bool {
    t.app.to_ascii_lowercase().starts_with("brim")
}

fn created(n: &UserNotification) -> i64 {
    n.CreationTime().map(|d| d.UniversalTime).unwrap_or_default()
}

/// Windows is holding its banners for a presentation or something fullscreen.
pub fn quiet() -> bool {
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| matches!(s, QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE | QUNS_QUIET_TIME))
}

/// Which Do Not Disturb profile is on.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Profile {
    Off,
    /// Priority only: the apps on the user's priority list come through.
    Priority,
    /// Alarms only.
    Alarms,
}

/// The Do Not Disturb profile in force. Windows 11 doesn't report it through
/// `SHQueryUserNotificationState`, but the shell publishes the active quiet-hours profile as a WNF
/// state (`WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED`): 0 when off, 1 for priority only, 2 for
/// alarms only.
fn quiet_profile() -> Profile {
    type Query = unsafe extern "system" fn(*const u64, *const c_void, *const c_void, *mut u32, *mut c_void, *mut u32) -> i32;
    const QUIET_HOURS_PROFILE: u64 = 0x0D83_063E_A3BF_1C75;
    unsafe {
        let Ok(ntdll) = GetModuleHandleW(w!("ntdll.dll")) else { return Profile::Off };
        let Some(f) = GetProcAddress(ntdll, s!("NtQueryWnfStateData")) else { return Profile::Off };
        let query: Query = std::mem::transmute(f);
        let (mut stamp, mut profile, mut size) = (0u32, 0u32, 4u32);
        let status = query(&QUIET_HOURS_PROFILE, std::ptr::null(), std::ptr::null(), &mut stamp, &mut profile as *mut u32 as _, &mut size);
        match (status == 0 && size == 4, profile) {
            (true, 1) => Profile::Priority,
            (true, 0) | (false, _) => Profile::Off,
            _ => Profile::Alarms,
        }
    }
}

/// The apps on Windows' priority list ("Set priority notifications"), read-only from where
/// Settings keeps them: the CloudStore's priority-only quiet-hours profile, one per account key.
fn priority_apps() -> Vec<String> {
    const STORE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CloudStore\\Store\\DefaultAccount\\Current";
    const LIST: &str = "$windows.data.donotdisturb.quiethoursprofile$quiethoursprofilelist";
    const PROFILE: &str = "windows.data.donotdisturb.quiethoursprofile$microsoft.quiethoursprofile.priorityonly";
    let mut apps = Vec::new();
    for key in subkeys(STORE).into_iter().filter(|k| k.to_ascii_lowercase().ends_with(LIST)) {
        if let Some(blob) = registry_binary(&format!("{STORE}\\{key}\\{PROFILE}"), w!("Data")) {
            apps.extend(profile_strings(&blob));
        }
    }
    apps
}

/// Whether `aumid` is on the priority list: by its AUMID, or by its package family.
fn is_priority(list: &[String], aumid: &str) -> bool {
    let family = aumid.split_once('!').map(|(f, _)| f);
    list.iter().any(|p| p.eq_ignore_ascii_case(aumid) || family.is_some_and(|f| p.eq_ignore_ascii_case(f)))
}

/// The strings in a quiet-hours profile blob, less the profile's own name. The blob is the
/// CloudStore's own serialisation (a `CB` header and tagged fields); the apps in it are UTF-16
/// strings, so this reads every run of printable UTF-16 rather than relying on the field layout,
/// which Windows has changed between versions.
fn profile_strings(blob: &[u8]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for start in 0..2 {
        let mut run = String::new();
        let mut i = start;
        loop {
            let unit = blob.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
            match unit {
                Some(u @ 0x20..=0x7E) => run.push(u as u8 as char),
                _ => {
                    let s = run.trim();
                    if s.len() >= 3 && !s.to_ascii_lowercase().starts_with("microsoft.quiethoursprofile") && !out.iter().any(|o| o == s) {
                        out.push(s.to_string());
                    }
                    run.clear();
                }
            }
            if unit.is_none() {
                break;
            }
            i += 2;
        }
    }
    out
}

/// The names of a key's subkeys under HKCU.
fn subkeys(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut key = HKEY::default();
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, KEY_READ, &mut key) != ERROR_SUCCESS {
            return out;
        }
        let mut i = 0;
        loop {
            let mut name = [0u16; 512];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None) != ERROR_SUCCESS {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..len as usize]));
            i += 1;
        }
        let _ = RegCloseKey(key);
    }
    out
}

/// A binary value under HKCU.
fn registry_binary(path: &str, name: PCWSTR) -> Option<Vec<u8>> {
    let key = HSTRING::from(path);
    let mut len = 0u32;
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, &key, name, RRF_RT_REG_BINARY, None, None, Some(&mut len)) != ERROR_SUCCESS || len == 0 {
            return None;
        }
        let mut buf = vec![0u8; len as usize];
        if RegGetValueW(HKEY_CURRENT_USER, &key, name, RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr() as _), Some(&mut len)) != ERROR_SUCCESS {
            return None;
        }
        buf.truncate(len as usize);
        Some(buf)
    }
}

fn toast(n: &UserNotification) -> Result<Toast> {
    // Says which step failed, since the listener's errors don't.
    let at = |what: &'static str| move |e: Error| Error::new(e.code(), format!("{what}: {}", e.message()));
    let id = n.Id()?;
    let row = db::row(id);
    // The listener can't describe apps that registered only under `AppUserModelId` (it fails with
    // E_NOTIMPL), so the database's record of the sender stands in, with the registered name.
    let info = n.AppInfo().ok();
    let aumid = info
        .as_ref()
        .and_then(|i| i.AppUserModelId().ok())
        .map(|s| s.to_string_lossy())
        .or_else(|| row.as_ref().map(|r| r.aumid.clone()).filter(|a| !a.is_empty()))
        .ok_or_else(|| Error::new(E_FAIL, "no app id"))?;
    let app = info
        .as_ref()
        .and_then(|i| i.DisplayInfo().and_then(|d| d.DisplayName()).ok())
        .map(|s| s.to_string_lossy())
        .or_else(|| aumid_value(&aumid, w!("DisplayName")))
        .unwrap_or_else(|| aumid.clone());
    let visual = n.Notification().and_then(|t| t.Visual()).map_err(at("visual"))?;
    let binding = visual.GetBinding(&KnownNotificationBindings::ToastGeneric()?).map_err(at("binding"))?;
    let texts = binding.GetTextElements().map_err(at("texts"))?;
    let text = |i: u32| texts.GetAt(i).and_then(|t| t.Text()).map(|s| s.to_string_lossy()).unwrap_or_default();
    let count = texts.Size()?;
    let payload = match row.map(|r| r.xml) {
        Some(xml) => parse(&xml).unwrap_or_else(|e| {
            log(format!("notifications: toast {id} XML: {e}"));
            Payload::default()
        }),
        None => {
            log(format!("notifications: toast {id} not in the database"));
            Payload::default()
        }
    };
    // The toast's own logo, else the app's: packaged apps hand theirs out, unpackaged ones may
    // have registered one with their AUMID.
    let icon = payload
        .logo
        .as_deref()
        .and_then(file_url_bytes)
        .or_else(|| {
            let logo = info.as_ref()?.DisplayInfo().and_then(|d| d.GetLogo(Size { Width: 64.0, Height: 64.0 }));
            logo.and_then(|r| crate::media::read_all(&r.cast()?)).ok()
        })
        .or_else(|| std::fs::read(aumid_value(&aumid, w!("IconUri"))?).ok())
        .and_then(|bytes| crate::media::square_pixels(&bytes, ICON_PX).ok())
        // Else the shell's icon for its Start menu entry, from its shortcut or exe.
        .or_else(|| crate::apps::icon(&aumid, ICON_PX));
    let activator = activator(&aumid);
    Ok(Toast {
        id,
        when: created(n),
        sticky: matches!(payload.scenario.as_str(), "alarm" | "reminder" | "incomingCall" | "urgent"),
        activator,
        app,
        aumid,
        title: text(0),
        body: if count > 1 { text(1) } else { String::new() },
        launch: payload.launch,
        buttons: payload.buttons,
        icon,
        inputs: payload.inputs,
        // Without an activator the app would start without ever seeing the text.
        reply: payload.reply.filter(|_| activator.is_some()),
    })
}

/// What the toast's XML says a click does.
struct Payload {
    launch: Activation,
    buttons: Vec<(String, Activation)>,
    /// `src` of an `appLogoOverride` image.
    logo: Option<String>,
    inputs: Vec<(String, String)>,
    reply: Option<Reply>,
    /// The toast's `scenario`: `alarm`, `reminder`, `incomingCall`, `urgent`, or empty.
    scenario: String,
}

impl Default for Payload {
    fn default() -> Self {
        Self { launch: Activation::App(String::new()), buttons: Vec::new(), logo: None, inputs: Vec::new(), reply: None, scenario: String::new() }
    }
}

fn parse(xml: &str) -> Result<Payload> {
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml))?;
    let attr = |e: &XmlElement, name: &str| e.GetAttribute(&HSTRING::from(name)).map(|s| s.to_string_lossy()).unwrap_or_default();
    let root = doc.DocumentElement()?;
    let mut p = Payload { launch: activation(&attr(&root, "activationType"), attr(&root, "launch")), scenario: attr(&root, "scenario"), ..Default::default() };
    // Text boxes by id, with their placeholder; a selection box only sends its default.
    let mut boxes = Vec::new();
    let inputs = doc.GetElementsByTagName(&HSTRING::from("input"))?;
    for i in 0..inputs.Length()? {
        let e: XmlElement = inputs.Item(i)?.cast()?;
        let id = attr(&e, "id");
        if id.is_empty() {
            continue;
        }
        if attr(&e, "type") == "text" {
            boxes.push((id.clone(), attr(&e, "placeHolderContent")));
        }
        p.inputs.push((id, attr(&e, "defaultInput")));
    }
    let actions = doc.GetElementsByTagName(&HSTRING::from("action"))?;
    for i in 0..actions.Length()? {
        let e: XmlElement = actions.Item(i)?.cast()?;
        // Context-menu entries live behind right-click in Windows.
        if attr(&e, "placement") == "contextMenu" {
            continue;
        }
        let label = attr(&e, "content");
        let act = activation(&attr(&e, "activationType"), attr(&e, "arguments"));
        let bound = attr(&e, "hint-inputId");
        if !bound.is_empty() {
            // The send button beside a text box. Only an app activation can carry the text.
            if let Some((input, hint)) = boxes.iter().find(|(id, _)| *id == bound)
                && matches!(act, Activation::App(_))
                && p.reply.is_none()
            {
                let or = |s: String, d: &str| if s.trim().is_empty() { d.to_string() } else { s };
                p.reply = Some(Reply { input: input.clone(), placeholder: or(hint.clone(), "Type a reply"), label: or(label, "Send"), send: act });
            }
            continue;
        }
        if !label.is_empty() && p.buttons.len() < MAX_BUTTONS {
            p.buttons.push((label, act));
        }
    }
    let images = doc.GetElementsByTagName(&HSTRING::from("image"))?;
    for i in 0..images.Length()? {
        let e: XmlElement = images.Item(i)?.cast()?;
        if attr(&e, "placement") == "appLogoOverride" {
            p.logo = Some(attr(&e, "src"));
        }
    }
    Ok(p)
}

fn activation(kind: &str, args: String) -> Activation {
    match kind {
        "protocol" => Activation::Protocol(args),
        "system" => Activation::Dismiss,
        _ => Activation::App(args),
    }
}

/// The bytes of a local image named by a `file:///` URL (plain or percent-encoded).
fn file_url_bytes(url: &str) -> Option<Vec<u8>> {
    let rest = url.strip_prefix("file:///")?;
    std::fs::read(percent_decode(rest)).ok()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The CLSID Windows would call when one of this app's toasts is clicked: from the registry, the
/// package manifest, or the app's Start menu shortcut.
fn activator(aumid: &str) -> Option<GUID> {
    registry_activator(aumid)
        .or_else(|| {
            let (family, app) = aumid.split_once('!')?;
            let manifest = std::fs::read_to_string(package_path(family)? + "\\AppxManifest.xml").ok()?;
            manifest_activator(&manifest, app)
        })
        .or_else(|| if aumid.contains('!') { None } else { crate::apps::shortcut_activator(aumid) })
}

/// Unpackaged apps that take toast clicks register `CustomActivator` under their AUMID.
fn registry_activator(aumid: &str) -> Option<GUID> {
    parse_guid(&aumid_value(aumid, w!("CustomActivator"))?)
}

/// A value an unpackaged app registered under its AUMID (`CustomActivator`, `IconUri`).
fn aumid_value(aumid: &str, name: PCWSTR) -> Option<String> {
    let key = HSTRING::from(format!("Software\\Classes\\AppUserModelId\\{aumid}"));
    let mut buf = [0u16; 520];
    let mut len = (buf.len() * 2) as u32;
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut len)) };
    if ok != ERROR_SUCCESS {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

/// `ToastActivatorCLSID` from the `<Application>` with this Id, else the package's first one
/// (the activator is a package-wide COM server).
fn manifest_activator(manifest: &str, app: &str) -> Option<GUID> {
    const KEY: &str = "ToastActivatorCLSID=\"";
    let id = format!("Id=\"{app}\"");
    let section = manifest
        .match_indices("<Application ")
        .map(|(i, _)| {
            let rest = &manifest[i..];
            &rest[..rest.find("</Application>").unwrap_or(rest.len())]
        })
        .find(|s| s[..s.find('>').unwrap_or(s.len())].contains(&id));
    let text = section.filter(|s| s.contains(KEY)).unwrap_or(manifest);
    let at = text.find(KEY)? + KEY.len();
    parse_guid(&text[at..at + text[at..].find('"')?])
}

fn parse_guid(s: &str) -> Option<GUID> {
    GUID::try_from(s.trim().trim_start_matches('{').trim_end_matches('}')).ok()
}

/// Install folder of the current user's package in this family.
fn package_path(family: &str) -> Option<String> {
    let family = HSTRING::from(family);
    unsafe {
        let (mut count, mut len) = (0u32, 0u32);
        let _ = GetPackagesByPackageFamily(&family, &mut count, None, &mut len, None);
        if count == 0 || len == 0 {
            return None;
        }
        let mut names = vec![PWSTR::null(); count as usize];
        let mut buf = vec![0u16; len as usize];
        if GetPackagesByPackageFamily(&family, &mut count, Some(names.as_mut_ptr()), &mut len, Some(PWSTR(buf.as_mut_ptr()))) != ERROR_SUCCESS {
            return None;
        }
        let full = names[0];
        let mut plen = 0u32;
        let _ = GetPackagePathByFullName(full, &mut plen, None);
        let mut path = vec![0u16; plen as usize];
        if GetPackagePathByFullName(full, &mut plen, Some(PWSTR(path.as_mut_ptr()))) != ERROR_SUCCESS {
            return None;
        }
        Some(String::from_utf16_lossy(&path[..plen.saturating_sub(1) as usize]))
    }
}

/// Do what clicking the toast (or one of its buttons) in Windows would, handing the app `input`
/// (input id, value) as Windows does for buttons and replies. Call on the UI thread straight after
/// the click, while Brim may still hand the foreground on.
///
/// Like a clicked banner, it then leaves Windows' notification centre.
pub fn activate(t: &Toast, act: Activation, input: Vec<(String, String)>) {
    if let Activation::Phone(what) = &act {
        crate::companion::activate(t, what, &input);
        return;
    }
    // A phone's notification was never in Windows' notification centre.
    if act == Activation::Dismiss && crate::companion::is_phone(t.id) {
        return;
    }
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    let (id, aumid, activator) = (t.id, t.aumid.clone(), t.activator);
    let _ = std::thread::Builder::new().name("toast-click".into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        if act == Activation::Dismiss {
            return remove(id);
        }
        let done = match &act {
            Activation::Protocol(uri) => open(uri),
            Activation::App(args) => match activator {
                Some(clsid) => call_activator(&clsid, &aumid, args, &input),
                None => launch(&aumid),
            },
            Activation::Dismiss | Activation::Phone(_) => Ok(()),
        };
        let how = match (&act, activator) {
            (Activation::Protocol(_), _) => "opened its link",
            (_, Some(_)) => "through its activator",
            _ => "started the app",
        };
        match done {
            Ok(()) => log(format!("notification click: {aumid}: {how}")),
            Err(e) => log(format!("notification click: {aumid}: {how} failed: {e}")),
        }
        remove(id);
    });
}

/// Take a notification out of Windows' notification centre (the listener allows this for any
/// app's). The next read reports it gone, as when it's cleared there.
fn remove(id: u32) {
    let done = UserNotificationListener::Current().and_then(|l| l.RemoveNotification(id));
    if let Err(e) = done {
        log(format!("notifications: removing {id}: {e}"));
    }
    wake();
}

fn open(uri: &str) -> Result<()> {
    let done = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(uri), None, None, SW_SHOWNORMAL) };
    if done.0 as usize > 32 { Ok(()) } else { Err(Error::from_thread()) }
}

fn call_activator(clsid: &GUID, aumid: &str, args: &str, input: &[(String, String)]) -> Result<()> {
    // The wide strings live until the call returns.
    let wide: Vec<(HSTRING, HSTRING)> = input.iter().map(|(k, v)| (HSTRING::from(k), HSTRING::from(v))).collect();
    let data: Vec<NOTIFICATION_USER_INPUT_DATA> =
        wide.iter().map(|(k, v)| NOTIFICATION_USER_INPUT_DATA { Key: PCWSTR(k.as_ptr()), Value: PCWSTR(v.as_ptr()) }).collect();
    unsafe {
        let cb: INotificationActivationCallback = CoCreateInstance(clsid, None, CLSCTX_LOCAL_SERVER)?;
        let _ = CoAllowSetForegroundWindow(&cb, None);
        cb.Activate(&HSTRING::from(aumid), &HSTRING::from(args), &data)
    }
}

/// Start the app: through the activation manager when it's packaged, through its Start menu
/// entry otherwise.
fn launch(aumid: &str) -> Result<()> {
    if aumid.contains('!') {
        unsafe {
            let m: IApplicationActivationManager = CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)?;
            m.ActivateApplication(&HSTRING::from(aumid), &HSTRING::new(), AO_NONE).map(|_| ())
        }
    } else {
        open(&format!("shell:AppsFolder\\{aumid}"))
    }
}

/// Read-only lookups in Windows' notification database through the system's SQLite.
mod db {
    use super::*;

    type Open = unsafe extern "system" fn(*const u8, *mut *mut c_void, i32, *const u8) -> i32;
    type Prepare = unsafe extern "system" fn(*mut c_void, *const u8, i32, *mut *mut c_void, *mut *const u8) -> i32;
    type BindInt64 = unsafe extern "system" fn(*mut c_void, i32, i64) -> i32;
    type Step = unsafe extern "system" fn(*mut c_void) -> i32;
    type ColumnBlob = unsafe extern "system" fn(*mut c_void, i32) -> *const c_void;
    type ColumnBytes = unsafe extern "system" fn(*mut c_void, i32) -> i32;
    type Finish = unsafe extern "system" fn(*mut c_void) -> i32;
    type BusyTimeout = unsafe extern "system" fn(*mut c_void, i32) -> i32;

    struct Api {
        open: Open,
        prepare: Prepare,
        bind_int64: BindInt64,
        step: Step,
        column_blob: ColumnBlob,
        column_bytes: ColumnBytes,
        finalize: Finish,
        close: Finish,
        busy_timeout: BusyTimeout,
    }

    const SQLITE_OPEN_READONLY: i32 = 1;
    const SQLITE_ROW: i32 = 100;

    static API: OnceLock<Option<Api>> = OnceLock::new();

    fn load() -> Option<Api> {
        unsafe {
            let lib: HMODULE = LoadLibraryExW(w!("winsqlite3.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let f = |name: PCSTR| GetProcAddress(lib, name);
            Some(Api {
                open: std::mem::transmute(f(s!("sqlite3_open_v2"))?),
                prepare: std::mem::transmute(f(s!("sqlite3_prepare_v2"))?),
                bind_int64: std::mem::transmute(f(s!("sqlite3_bind_int64"))?),
                step: std::mem::transmute(f(s!("sqlite3_step"))?),
                column_blob: std::mem::transmute(f(s!("sqlite3_column_blob"))?),
                column_bytes: std::mem::transmute(f(s!("sqlite3_column_bytes"))?),
                finalize: std::mem::transmute(f(s!("sqlite3_finalize"))?),
                close: std::mem::transmute(f(s!("sqlite3_close"))?),
                busy_timeout: std::mem::transmute(f(s!("sqlite3_busy_timeout"))?),
            })
        }
    }

    pub struct Row {
        pub xml: String,
        /// The sending app's AUMID.
        pub aumid: String,
    }

    /// The XML and sender of the toast with this listener Id.
    pub fn row(id: u32) -> Option<Row> {
        let api = API.get_or_init(load).as_ref()?;
        let path = format!("{}\\Microsoft\\Windows\\Notifications\\wpndatabase.db\0", std::env::var("LOCALAPPDATA").ok()?);
        unsafe {
            let mut db = std::ptr::null_mut();
            let opened = (api.open)(path.as_ptr(), &mut db, SQLITE_OPEN_READONLY, std::ptr::null());
            if opened != 0 {
                (api.close)(db);
                return None;
            }
            (api.busy_timeout)(db, 250);
            let mut st = std::ptr::null_mut();
            let mut out = None;
            let sql = c"select n.Payload, h.PrimaryId from Notification n left join NotificationHandler h on h.RecordId = n.HandlerId where n.Id = ?1";
            if (api.prepare)(db, sql.as_ptr().cast(), -1, &mut st, std::ptr::null_mut()) == 0 {
                (api.bind_int64)(st, 1, id as i64);
                if (api.step)(st) == SQLITE_ROW {
                    let text = |col: i32| {
                        let (p, n) = ((api.column_blob)(st, col) as *const u8, (api.column_bytes)(st, col));
                        (!p.is_null() && n > 0).then(|| String::from_utf8_lossy(std::slice::from_raw_parts(p, n as usize)).into_owned())
                    };
                    out = text(0).map(|xml| Row { xml, aumid: text(1).unwrap_or_default() });
                }
                (api.finalize)(st);
            }
            (api.close)(db);
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_urls_decode() {
        assert_eq!(percent_decode("C%3A%5CUsers%5Cme%20x.png"), "C:\\Users\\me x.png");
        assert_eq!(percent_decode("C:\\plain.png"), "C:\\plain.png");
        assert_eq!(percent_decode("bad%2"), "bad%2");
    }

    #[test]
    fn a_sticky_toast_lets_the_others_through() {
        // Nothing behind it: the alarm stays up.
        let mut waiting = VecDeque::new();
        assert_eq!(give_way("alarm", &mut waiting), Some("alarm"));
        assert!(waiting.is_empty());
        // Two chats behind it: they go first, in order, and the alarm comes back after them.
        let mut waiting = VecDeque::from(["chat 1", "chat 2"]);
        assert_eq!(give_way("alarm", &mut waiting), None);
        assert_eq!(waiting, ["chat 1", "chat 2", "alarm"]);
        // Shown again with nothing else waiting, it stays.
        let back = waiting.pop_back().unwrap();
        waiting.clear();
        assert_eq!(give_way(back, &mut waiting), Some("alarm"));
    }

    #[test]
    fn reply_box_pairs_with_its_send_button() {
        let xml = r#"<toast launch="open"><visual><binding template="ToastGeneric"><text>Ann</text></binding></visual><actions>
            <input id="tb" type="text" placeHolderContent="Message Ann"/>
            <input id="snooze" type="selection" defaultInput="5"><selection id="5" content="5 min"/></input>
            <action content="" arguments="send=1" hint-inputId="tb" activationType="background"/>
            <action content="Like" arguments="like=1"/>
            <action content="Copy" arguments="copy" placement="contextMenu"/>
            </actions></toast>"#;
        let p = parse(xml).unwrap();
        let reply = p.reply.clone().unwrap();
        assert_eq!((reply.input.as_str(), reply.placeholder.as_str(), reply.label.as_str()), ("tb", "Message Ann", "Send"));
        assert_eq!(reply.send, Activation::App("send=1".into()));
        assert_eq!(p.buttons, vec![("Like".to_string(), Activation::App("like=1".into()))]);
        let t = Toast {
            app: String::new(),
            aumid: String::new(),
            title: String::new(),
            body: String::new(),
            launch: p.launch,
            buttons: p.buttons,
            activator: None,
            icon: None,
            inputs: p.inputs,
            reply: p.reply,
            id: 0,
            when: 0,
            sticky: false,
        };
        let pairs = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        assert_eq!(t.user_input(Some("On my way")), pairs(&[("tb", "On my way"), ("snooze", "5")]));
        assert_eq!(t.user_input(None), pairs(&[("tb", ""), ("snooze", "5")]));

        // A box bound to a protocol button can't carry the text, so there's no reply.
        let xml = r#"<toast><actions><input id="tb" type="text"/><action content="Go" arguments="https://x" activationType="protocol" hint-inputId="tb"/></actions></toast>"#;
        assert!(parse(xml).unwrap().reply.is_none());
    }

    #[test]
    fn scenario_is_read_from_the_root() {
        assert_eq!(parse(r#"<toast scenario="incomingCall"><visual/></toast>"#).unwrap().scenario, "incomingCall");
        assert_eq!(parse("<toast><visual/></toast>").unwrap().scenario, "");
    }

    #[test]
    fn priority_apps_come_out_of_the_profile_blob() {
        let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        // An empty profile, as on a PC with no priority apps.
        assert!(profile_strings(&[0x43, 0x42, 0x01, 0x00, 0x0A, 0x02, 0x01, 0x00, 0x2A, 0x2A, 0x00, 0x00, 0x00]).is_empty());
        let mut blob = vec![0x43, 0x42, 0x01, 0x00, 0x0A, 0x02, 0x01, 0x00, 0x2A, 0x06, 0xD6, 0xDA, 0xF3, 0xD6, 0x06, 0x2A, 0x2B, 0x0E, 0x5E, 0x43, 0x42, 0x01, 0x00, 0xC2, 0x0A, 0x01, 0xD2, 0x14, 0x28];
        blob.extend(utf16("Microsoft.QuietHoursProfile.PriorityOnly"));
        for app in ["5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", "Brim.PriorityTest", "Microsoft.WindowsAlarms_8wekyb3d8bbwe"] {
            blob.extend([0xD2, 0x1E, app.len() as u8]);
            blob.extend(utf16(app));
        }
        blob.extend([0xCA, 0x28, 0x00, 0x00, 0x00, 0x00]);
        // Strings at odd offsets come from the second pass, so the order isn't the blob's.
        let list = profile_strings(&blob);
        let mut sorted = list.clone();
        sorted.sort();
        assert_eq!(sorted, ["5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", "Brim.PriorityTest", "Microsoft.WindowsAlarms_8wekyb3d8bbwe"]);
        assert!(is_priority(&list, "brim.prioritytest"));
        assert!(is_priority(&list, "Microsoft.WindowsAlarms_8wekyb3d8bbwe!App"));
        assert!(!is_priority(&list, "Brim.BannerTest"));
    }

    #[test]
    fn activator_follows_the_application_id() {
        let m = r#"<Applications><Application Id="Other"><X ToastActivatorCLSID="11111111-1111-1111-1111-111111111111"/></Application>
            <Application Id="App"><X ToastActivatorCLSID="{bebd6a5e-1b14-4a57-a195-c772d28b6d15}"/></Application></Applications>"#;
        assert_eq!(manifest_activator(m, "App"), parse_guid("bebd6a5e-1b14-4a57-a195-c772d28b6d15"));
        assert_eq!(manifest_activator(m, "Other"), parse_guid("11111111-1111-1111-1111-111111111111"));
        assert!(manifest_activator("<Application Id=\"App\"></Application>", "App").is_none());
    }
}
