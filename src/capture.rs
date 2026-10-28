//! Which apps are using the microphone, the camera or screen capture right now, from Windows'
//! privacy records (`CapabilityAccessManager\ConsentStore` in HKCU). Each app that has used one
//! has a key with `LastUsedTimeStart` and `LastUsedTimeStop`; a stop of 0 means it's in use now.
//! The thread sleeps on registry change events, so nothing runs while nothing changes, and reads
//! again a moment after a change so a screenshot's blink of capture doesn't show.
//!
//! An app that crashes mid-call never writes its stop, so a record only counts while the app's
//! process is still running, and while anything is in use the records are read again every few
//! seconds to notice one going that way.

use std::sync::Mutex;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Storage::Packaging::Appx::GetPackageFamilyName;
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, WaitForMultipleObjects};
use windows::core::{PCWSTR, PWSTR, w};

use crate::app::WM_CAPTURE;
use crate::util::{from_wide, log, post, wide};

const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";
/// The capabilities watched, in the order of `Capture`'s fields. Screen capture is recorded under
/// either key, depending on whether the app asked to hide the yellow border.
const KEYS: [&str; 4] = ["microphone", "webcam", "graphicsCaptureProgrammatic", "graphicsCaptureWithoutBorder"];
/// How long after a change it reads the records again.
const SETTLE: Duration = Duration::from_millis(1200);
/// While anything is in use, how often it reads again to catch an app that crashed.
const RECHECK_MS: u32 = 5000;

/// An app using a capability: its name and when it started, as a FILETIME.
#[derive(Clone, Debug, PartialEq)]
pub struct User {
    pub app: String,
    pub since: u64,
    /// Its key in the store: a package family name, or a desktop app's path with `#` for `\`.
    pub key: String,
}

/// A running process, as far as Brim may see it.
#[derive(Clone, Debug, Default)]
pub struct Proc {
    /// Its exe's file name.
    pub name: String,
    /// Its exe's full path, when Brim may open it.
    pub path: Option<String>,
    /// Its package family, when it's packaged.
    pub family: Option<String>,
}

/// Whether the app under store key `key` has a process running. A desktop app's exe must be
/// running from the same path, though one Brim isn't allowed to look into counts when its file
/// name matches; a packaged app must have a process in its package family.
pub fn running(key: &str, procs: &[Proc]) -> bool {
    if key.contains('#') {
        let path = key.replace('#', "\\");
        let name = path.rsplit('\\').next().unwrap_or(&path);
        procs.iter().any(|p| p.name.eq_ignore_ascii_case(name) && p.path.as_ref().is_none_or(|q| q.eq_ignore_ascii_case(&path)))
    } else {
        procs.iter().any(|p| p.family.as_ref().is_some_and(|f| f.eq_ignore_ascii_case(key)))
    }
}

/// Every running process: names from a snapshot, paths and package families where allowed.
fn processes() -> Vec<Proc> {
    let mut out = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            let mut p = Proc { name: from_wide(&e.szExeFile[..len]), ..Default::default() };
            if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID) {
                let mut buf = [0u16; 1024];
                let mut n = buf.len() as u32;
                if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok() {
                    p.path = Some(from_wide(&buf[..n as usize]));
                }
                let mut n = buf.len() as u32;
                if GetPackageFamilyName(h, &mut n, Some(PWSTR(buf.as_mut_ptr()))) == ERROR_SUCCESS {
                    p.family = Some(from_wide(&buf[..(n as usize).saturating_sub(1)]));
                }
                let _ = CloseHandle(h);
            }
            out.push(p);
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// Who is using what now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Capture {
    pub mic: Vec<User>,
    pub cam: Vec<User>,
    pub screen: Vec<User>,
}

impl Capture {
    /// On a call: the mic or the camera is in use. The camera's user first, since a video call
    /// names the app better than a mic that's often also open in the background.
    pub fn call(&self) -> Option<&User> {
        self.cam.first().or(self.mic.first())
    }

    pub fn recording(&self) -> Option<&User> {
        self.screen.first()
    }
}

/// The latest reading, for the UI thread.
pub static NOW: Mutex<Capture> = Mutex::new(Capture { mic: Vec::new(), cam: Vec::new(), screen: Vec::new() });

pub fn spawn() {
    let _ = std::thread::Builder::new().name("capture".into()).spawn(|| {
        crate::util::log_thread("capture");
        if let Err(e) = run() {
            log(format!("capture thread: {e}"));
        }
    });
}

fn run() -> windows::core::Result<()> {
    let mut keys = Vec::new();
    let mut events = Vec::new();
    for k in KEYS {
        let mut h = HKEY::default();
        let path = wide(&format!("{STORE}\\{k}"));
        // A capability nobody has used yet may have no key; it's simply not watched.
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(path.as_ptr()), None, KEY_READ, &mut h) } != ERROR_SUCCESS {
            continue;
        }
        keys.push((k, h));
        events.push(unsafe { CreateEventW(None, false, false, None)? });
    }
    let arm = |i: usize| unsafe {
        let _ = RegNotifyChangeKeyValue(keys[i].1, true, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET, Some(events[i]), true);
    };
    (0..keys.len()).for_each(arm);
    publish(read(&keys));
    loop {
        let busy = *NOW.lock().unwrap() != Capture::default();
        let r = unsafe { WaitForMultipleObjects(&events, false, if busy { RECHECK_MS } else { INFINITE }) };
        if r == WAIT_TIMEOUT {
            publish(read(&keys));
            continue;
        }
        let i = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        if i >= keys.len() {
            break;
        }
        std::thread::sleep(SETTLE);
        // Re-arm every key: others may have changed while this one settled.
        (0..keys.len()).for_each(arm);
        publish(read(&keys));
    }
    for (_, h) in keys {
        unsafe {
            let _ = RegCloseKey(h);
        }
    }
    events.into_iter().for_each(|e: HANDLE| unsafe {
        let _ = CloseHandle(e);
    });
    Ok(())
}

fn publish(now: Capture) {
    let mut cur = NOW.lock().unwrap();
    if *cur != now {
        log(format!("capture: mic {} cam {} screen {}", now.mic.len(), now.cam.len(), now.screen.len()));
        *cur = now;
        drop(cur);
        post(WM_CAPTURE);
    }
}

fn read(keys: &[(&str, HKEY)]) -> Capture {
    let mut c = Capture::default();
    // Listed only when some record is in use.
    let mut procs = None;
    for &(k, h) in keys {
        let mut users = in_use(h);
        if !users.is_empty() {
            let procs = procs.get_or_insert_with(processes);
            users.retain(|u| running(&u.key, procs));
        }
        match k {
            "microphone" => c.mic = users,
            "webcam" => c.cam = users,
            _ => c.screen.extend(users),
        }
    }
    c
}

/// Apps under the capability key `h` (packaged apps directly, desktop apps under `NonPackaged`)
/// whose last use hasn't stopped.
fn in_use(h: HKEY) -> Vec<User> {
    let mut out = Vec::new();
    for name in subkeys(h) {
        if name == "NonPackaged" {
            let mut np = HKEY::default();
            let p = wide(&name);
            if unsafe { RegOpenKeyExW(h, PCWSTR(p.as_ptr()), None, KEY_READ, &mut np) } == ERROR_SUCCESS {
                for app in subkeys(np) {
                    if let Some(since) = started(np, &app) {
                        out.push(User { app: app_name(&app), since, key: app });
                    }
                }
                unsafe {
                    let _ = RegCloseKey(np);
                }
            }
        } else if let Some(since) = started(h, &name) {
            out.push(User { app: app_name(&name), since, key: name });
        }
    }
    out.sort_by_key(|u| u.since);
    out
}

fn subkeys(h: HKEY) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = [0u16; 512];
    for i in 0.. {
        let mut len = buf.len() as u32;
        let r = unsafe { RegEnumKeyExW(h, i, Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None) };
        if r != ERROR_SUCCESS {
            break;
        }
        out.push(from_wide(&buf[..len as usize]));
    }
    out
}

/// When the app under `sub` started using it, if it hasn't stopped.
fn started(h: HKEY, sub: &str) -> Option<u64> {
    let qword = |v: PCWSTR| {
        let mut x = 0u64;
        let mut size = 8u32;
        let p = wide(sub);
        let r = unsafe { RegGetValueW(h, PCWSTR(p.as_ptr()), v, RRF_RT_REG_QWORD, None, Some(&mut x as *mut u64 as _), Some(&mut size)) };
        (r == ERROR_SUCCESS).then_some(x)
    };
    let start = qword(w!("LastUsedTimeStart"))?;
    let stop = qword(w!("LastUsedTimeStop"))?;
    (start != 0 && stop == 0).then_some(start)
}

/// A readable name from a key: a package family name (`Publisher.App_hash`) or a desktop app's
/// path with `#` for its separators.
pub fn app_name(key: &str) -> String {
    let stem = if key.contains('#') {
        let file = key.rsplit('#').next().unwrap_or(key);
        file.rsplit_once('.').map_or(file, |(s, _)| s)
    } else {
        let family = key.split('_').next().unwrap_or(key);
        family.rsplit('.').next().unwrap_or(family)
    };
    let stem = stem.strip_suffix("Desktop").filter(|s| !s.is_empty()).unwrap_or(stem);
    let mut c = stem.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// Seconds since a FILETIME.
pub fn since_secs(filetime: u64) -> u64 {
    let now = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    let now = (now.dwHighDateTime as u64) << 32 | now.dwLowDateTime as u64;
    now.saturating_sub(filetime) / 10_000_000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_well() {
        assert_eq!(app_name("5319275A.WhatsAppDesktop_cv1g1gvanyjgm"), "WhatsApp");
        assert_eq!(app_name("MSTeams_8wekyb3d8bbwe"), "MSTeams");
        assert_eq!(app_name("Microsoft.WindowsSoundRecorder_8wekyb3d8bbwe"), "WindowsSoundRecorder");
        assert_eq!(app_name("C:#Program Files#Google#Chrome#Application#chrome.exe"), "Chrome");
        assert_eq!(app_name("C:#Tools#obs64.exe"), "Obs64");
    }

    #[test]
    fn a_record_counts_only_while_its_app_runs() {
        let proc = |name: &str, path: Option<&str>, family: Option<&str>| Proc { name: name.into(), path: path.map(Into::into), family: family.map(Into::into) };
        let procs = [
            proc("chrome.exe", Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe"), None),
            proc("Teams.exe", None, None),
            proc("WhatsApp.exe", Some(r"C:\Program Files\WindowsApps\x\WhatsApp.exe"), Some("5319275A.WhatsAppDesktop_cv1g1gvanyjgm")),
        ];
        // A desktop app, by its path, in any case.
        assert!(running("C:#Program Files#Google#Chrome#Application#chrome.exe", &procs));
        assert!(running("c:#program files#google#chrome#application#CHROME.EXE", &procs));
        // The same exe name from somewhere else isn't it.
        assert!(!running("D:#Portable#chrome.exe", &procs));
        // One Brim can't look into counts by its name.
        assert!(running("C:#Users#me#AppData#Local#Teams#Teams.exe", &procs));
        // Crashed: nothing by that name.
        assert!(!running("C:#Tools#obs64.exe", &procs));
        // A packaged app, by its family.
        assert!(running("5319275A.WhatsAppDesktop_cv1g1gvanyjgm", &procs));
        assert!(!running("MSTeams_8wekyb3d8bbwe", &procs));
    }

    #[test]
    fn call_prefers_the_camera() {
        let u = |a: &str| User { app: a.into(), since: 1, key: String::new() };
        let c = Capture { mic: vec![u("Discord")], cam: vec![u("Teams")], screen: vec![] };
        assert_eq!(c.call().unwrap().app, "Teams");
        assert!(c.recording().is_none());
    }
}
