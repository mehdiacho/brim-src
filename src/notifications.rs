//! Mirrored toast notifications, polled every 3 s on their own MTA thread like Nusa, and acted on
//! when clicked.
//!
//! `UserNotificationListener.NotificationChanged` only fires for packaged apps, so an unpackaged
//! build has to poll. The first poll only records what is already in Action Center; later polls
//! hand each new toast to the UI thread. Without notification access every poll fails quickly and
//! the thread keeps trying, which is what Nusa does too.
//!
//! The listener only gives the text. What a click does comes from the toast's own XML, which
//! Windows keeps in its notification database (`wpndatabase.db`, opened read-only through the
//! system's `winsqlite3.dll`): the launch argument, how it's delivered, and the buttons. A click is
//! then delivered the way Windows does it: a protocol launch opens the URI, and anything else goes
//! to the app's toast activator (`INotificationActivationCallback`), found in its package manifest
//! or under `AppUserModelId` in the registry. An app without one is just started.

use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::Data::Xml::Dom::{XmlDocument, XmlElement};
use windows::Foundation::Size;
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};
use windows::Win32::Foundation::{E_ACCESSDENIED, ERROR_SUCCESS, HMODULE};
use windows::Win32::Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily};
use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoAllowSetForegroundWindow, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::Notifications::INotificationActivationCallback;
use windows::Win32::UI::Shell::{AO_NONE, ApplicationActivationManager, IApplicationActivationManager, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, SW_SHOWNORMAL};
use windows::core::{Error, GUID, HSTRING, Interface, PCSTR, PCWSTR, PWSTR, Result, s, w};

use crate::app::WM_NOTIFICATION;
use crate::util::{log, post};

const POLL: Duration = Duration::from_secs(3);
/// App icons are decoded to this many pixels square (32 DIP at 200%).
pub const ICON_PX: u32 = 64;
/// Windows shows at most three buttons on a toast; so does Brim.
const MAX_BUTTONS: usize = 3;

#[derive(Clone, Debug)]
pub struct Toast {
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
}

#[derive(Clone, Debug, PartialEq)]
pub enum Activation {
    /// Open this URI (`activationType="protocol"`).
    Protocol(String),
    /// Hand these arguments to the app (`foreground` or `background`).
    App(String),
    /// A system button (Dismiss, Snooze): it only puts the toast away.
    Dismiss,
}

/// Toasts waiting for the UI thread, oldest first.
pub static QUEUE: Mutex<Vec<Toast>> = Mutex::new(Vec::new());

pub fn spawn() {
    let _ = std::thread::Builder::new().name("notifications".into()).spawn(|| {
        crate::util::log_thread("notifications");
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let mut seen: Option<HashSet<u32>> = None;
        let mut last_error = None;
        let mut asked = false;
        loop {
            match poll(&mut seen, &mut asked) {
                Ok(()) => last_error = None,
                Err(e) => {
                    let code = e.code();
                    if last_error != Some(code) {
                        log(format!("notifications: {e}"));
                        last_error = Some(code);
                    }
                }
            }
            std::thread::sleep(POLL);
        }
    });
}

fn poll(seen: &mut Option<HashSet<u32>>, asked: &mut bool) -> Result<()> {
    let listener = UserNotificationListener::Current()?;
    let mut status = listener.GetAccessStatus()?;
    if status == UserNotificationListenerAccessStatus::Unspecified && !*asked {
        *asked = true;
        status = listener.RequestAccessAsync()?.join()?;
    }
    if status != UserNotificationListenerAccessStatus::Allowed {
        return Err(Error::from(E_ACCESSDENIED));
    }
    let list = listener.GetNotificationsAsync(NotificationKinds::Toast)?.join()?;
    if seen.is_none() {
        log(format!("notifications: access allowed, {} in Action Center", list.Size()?));
    }
    let mut now = HashSet::new();
    let mut fresh = Vec::new();
    for i in 0..list.Size()? {
        let n = list.GetAt(i)?;
        let id = n.Id()?;
        now.insert(id);
        if seen.as_ref().is_some_and(|s| !s.contains(&id)) {
            match toast(&n) {
                Ok(t) if !t.app.to_ascii_lowercase().starts_with("brim") => fresh.push(t),
                Ok(_) => {}
                Err(e) => log(format!("notifications: reading {id}: {e}")),
            }
        }
    }
    *seen = Some(now);
    if !fresh.is_empty() {
        QUEUE.lock().unwrap().extend(fresh);
        post(WM_NOTIFICATION);
    }
    Ok(())
}

fn toast(n: &UserNotification) -> Result<Toast> {
    let info = n.AppInfo()?;
    let app = info.DisplayInfo()?.DisplayName()?.to_string_lossy();
    let aumid = info.AppUserModelId()?.to_string_lossy();
    let binding = n.Notification()?.Visual()?.GetBinding(&KnownNotificationBindings::ToastGeneric()?)?;
    let texts = binding.GetTextElements()?;
    let text = |i: u32| texts.GetAt(i).and_then(|t| t.Text()).map(|s| s.to_string_lossy()).unwrap_or_default();
    let count = texts.Size()?;
    let id = n.Id()?;
    let payload = match db::payload(id) {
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
        .or_else(|| info.DisplayInfo().and_then(|d| d.GetLogo(Size { Width: 64.0, Height: 64.0 })).and_then(|r| crate::media::read_all(&r.cast()?)).ok())
        .or_else(|| std::fs::read(aumid_value(&aumid, w!("IconUri"))?).ok())
        .and_then(|bytes| crate::media::square_pixels(&bytes, ICON_PX).ok());
    Ok(Toast {
        activator: activator(&aumid),
        app,
        aumid,
        title: text(0),
        body: if count > 1 { text(1) } else { String::new() },
        launch: payload.launch,
        buttons: payload.buttons,
        icon,
    })
}

/// What the toast's XML says a click does.
struct Payload {
    launch: Activation,
    buttons: Vec<(String, Activation)>,
    /// `src` of an `appLogoOverride` image.
    logo: Option<String>,
}

impl Default for Payload {
    fn default() -> Self {
        Self { launch: Activation::App(String::new()), buttons: Vec::new(), logo: None }
    }
}

fn parse(xml: &str) -> Result<Payload> {
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml))?;
    let attr = |e: &XmlElement, name: &str| e.GetAttribute(&HSTRING::from(name)).map(|s| s.to_string_lossy()).unwrap_or_default();
    let root = doc.DocumentElement()?;
    let mut p = Payload { launch: activation(&attr(&root, "activationType"), attr(&root, "launch")), ..Default::default() };
    let actions = doc.GetElementsByTagName(&HSTRING::from("action"))?;
    for i in 0..actions.Length()? {
        let e: XmlElement = actions.Item(i)?.cast()?;
        // Context-menu entries live behind right-click in Windows; a button tied to a reply box
        // needs the text Brim can't take yet.
        if attr(&e, "placement") == "contextMenu" || !attr(&e, "hint-inputId").is_empty() {
            continue;
        }
        let label = attr(&e, "content");
        if !label.is_empty() && p.buttons.len() < MAX_BUTTONS {
            p.buttons.push((label, activation(&attr(&e, "activationType"), attr(&e, "arguments"))));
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

/// The CLSID Windows would call when one of this app's toasts is clicked.
fn activator(aumid: &str) -> Option<GUID> {
    registry_activator(aumid).or_else(|| {
        let (family, app) = aumid.split_once('!')?;
        let manifest = std::fs::read_to_string(package_path(family)? + "\\AppxManifest.xml").ok()?;
        manifest_activator(&manifest, app)
    })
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

/// Do what clicking the toast (or one of its buttons) in Windows would. Call on the UI thread
/// straight after the click, while Brim may still hand the foreground on.
pub fn activate(t: &Toast, act: Activation) {
    if act == Activation::Dismiss {
        return;
    }
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    let (aumid, activator) = (t.aumid.clone(), t.activator);
    let _ = std::thread::Builder::new().name("toast-click".into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let done = match &act {
            Activation::Protocol(uri) => open(uri),
            Activation::App(args) => match activator {
                Some(clsid) => call_activator(&clsid, &aumid, args),
                None => launch(&aumid),
            },
            Activation::Dismiss => Ok(()),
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
    });
}

fn open(uri: &str) -> Result<()> {
    let done = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(uri), None, None, SW_SHOWNORMAL) };
    if done.0 as usize > 32 { Ok(()) } else { Err(Error::from_thread()) }
}

fn call_activator(clsid: &GUID, aumid: &str, args: &str) -> Result<()> {
    unsafe {
        let cb: INotificationActivationCallback = CoCreateInstance(clsid, None, CLSCTX_LOCAL_SERVER)?;
        let _ = CoAllowSetForegroundWindow(&cb, None);
        cb.Activate(&HSTRING::from(aumid), &HSTRING::from(args), &[])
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

    /// The XML of the toast with this listener Id.
    pub fn payload(id: u32) -> Option<String> {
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
            if (api.prepare)(db, c"select Payload from Notification where Id = ?1".as_ptr().cast(), -1, &mut st, std::ptr::null_mut()) == 0 {
                (api.bind_int64)(st, 1, id as i64);
                if (api.step)(st) == SQLITE_ROW {
                    let (p, n) = ((api.column_blob)(st, 0) as *const u8, (api.column_bytes)(st, 0));
                    if !p.is_null() && n > 0 {
                        out = Some(String::from_utf8_lossy(std::slice::from_raw_parts(p, n as usize)).into_owned());
                    }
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
    fn activator_follows_the_application_id() {
        let m = r#"<Applications><Application Id="Other"><X ToastActivatorCLSID="11111111-1111-1111-1111-111111111111"/></Application>
            <Application Id="App"><X ToastActivatorCLSID="{bebd6a5e-1b14-4a57-a195-c772d28b6d15}"/></Application></Applications>"#;
        assert_eq!(manifest_activator(m, "App"), parse_guid("bebd6a5e-1b14-4a57-a195-c772d28b6d15"));
        assert_eq!(manifest_activator(m, "Other"), parse_guid("11111111-1111-1111-1111-111111111111"));
        assert!(manifest_activator("<Application Id=\"App\"></Application>", "App").is_none());
    }
}
