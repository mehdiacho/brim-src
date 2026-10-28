//! Windows' own banners, turned off app by app while Brim shows the notifications instead.
//!
//! No API lets one app stop another's banners. But the per-app "Show notification banners" switch
//! in Windows Settings is a registry value (`ShowBanner` under `Notifications\Settings\<AUMID>`),
//! and Windows reads it as each toast arrives. At 0 the toast skips the banner and goes straight
//! to the notification centre, where Brim's listener still finds it.
//!
//! Brim only touches apps whose notifications it has shown, so an app's first notification after
//! the switch is turned on still gets a Windows banner. What each app had before is kept in
//! `banners.txt`, and is put back when the switch is turned off, Brim is hidden, or Brim quits. If
//! Brim crashes or is killed instead, a watchdog (a second `brim.exe`, started the first time Brim
//! turns any banners off) puts them back as soon as Brim is gone. Should the watchdog die too,
//! Brim tidies up when it next starts.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW};
use windows::Win32::System::Threading::{INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
use windows::core::{HSTRING, w};

use crate::util::{data_dir, log, save_text};

const FILE: &str = "banners.txt";

/// `brim.exe --watch-banners <pid>` runs the watchdog for that Brim.
pub const WATCH_ARG: &str = "--watch-banners";

/// Brim should be showing notifications in place of Windows' banners: the switch is on and
/// Brim isn't hidden. The notifications thread applies changes when it's woken.
pub static WANTED: AtomicBool = AtomicBool::new(false);

/// Every app Brim has shown a notification for, and whether Brim has its banners off now.
static STATE: Mutex<Option<Apps>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq)]
enum App {
    /// Banners are as the user left them.
    Known,
    /// Brim turned them off; this is what `ShowBanner` was before (None: not set).
    Off(Option<u32>),
}

type Apps = BTreeMap<String, App>;

fn with_apps<T>(f: impl FnOnce(&mut Apps) -> T) -> T {
    let mut guard = STATE.lock().unwrap();
    let apps = guard.get_or_insert_with(|| std::fs::read_to_string(data_dir().join(FILE)).map(|t| parse(&t)).unwrap_or_default());
    let before = apps.clone();
    let out = f(apps);
    if *apps != before {
        save_text(FILE, &format(apps));
    }
    if apps.values().any(|a| matches!(a, App::Off(_))) {
        start_watchdog();
    }
    out
}

/// Start the watchdog, once per run. It costs nothing until Brim first turns banners off.
fn start_watchdog() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let started = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg(WATCH_ARG).arg(std::process::id().to_string()).spawn());
    if let Err(e) = started {
        log(format!("banners: no watchdog: {e}"));
    }
}

/// The watchdog: wait for Brim `pid` to end, then put back any banners it left off. A clean quit
/// has already put them back, so then there's nothing to do. A Brim that has taken over since (an
/// update's relaunch) owns them, so it's left alone.
pub fn watch(pid: u32) {
    unsafe {
        if let Ok(brim) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(brim, INFINITE);
            let _ = CloseHandle(brim);
        }
        if FindWindowW(w!("BrimWindow"), None).is_ok() {
            return;
        }
    }
    with_apps(|apps| {
        let left = apps.values().filter(|a| matches!(a, App::Off(_))).count();
        if left > 0 {
            log(format!("banners: Brim {pid} ended with {left} apps' banners off; putting them back"));
        }
        for (aumid, app) in apps.iter_mut() {
            *app = restore(aumid, *app);
        }
    });
}

/// Turn banners off for every app Brim knows, or put them all back, to match `on`.
pub fn apply(on: bool) {
    with_apps(|apps| {
        // Quitting may have put them back since the caller looked.
        let on = on && WANTED.load(Ordering::Relaxed);
        for (aumid, app) in apps.iter_mut() {
            *app = if on { hide(aumid, *app) } else { restore(aumid, *app) };
        }
    });
}

/// Brim is about to show a notification from this app: from now on Windows shouldn't.
pub fn shown(aumid: &str) {
    with_apps(|apps| {
        let on = WANTED.load(Ordering::Relaxed);
        let app = apps.get(aumid).copied().unwrap_or(App::Known);
        apps.insert(aumid.to_string(), if on { hide(aumid, app) } else { app });
    });
}

/// The user turned this app's banners off themselves, so Brim shouldn't pop its notifications up
/// either.
pub fn muted(aumid: &str) -> bool {
    show_banner(aumid) == Some(0) && with_apps(|apps| !matches!(apps.get(aumid), Some(App::Off(_))))
}

fn hide(aumid: &str, app: App) -> App {
    match app {
        App::Off(_) => {
            // Settings may have turned it back on; Brim keeps it off while the switch is on.
            if show_banner(aumid) != Some(0) {
                set_show_banner(aumid, Some(0));
            }
            app
        }
        App::Known => match show_banner(aumid) {
            // Already off by the user's choice: nothing to undo later.
            Some(0) => App::Known,
            before => {
                if set_show_banner(aumid, Some(0)) { App::Off(before) } else { App::Known }
            }
        },
    }
}

fn restore(aumid: &str, app: App) -> App {
    if let App::Off(before) = app
        // Changed since in Settings: leave the user's choice.
        && show_banner(aumid) == Some(0)
    {
        set_show_banner(aumid, before);
    }
    App::Known
}

fn key(aumid: &str) -> HSTRING {
    HSTRING::from(format!("Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings\\{aumid}"))
}

fn show_banner(aumid: &str) -> Option<u32> {
    let mut v = 0u32;
    let mut len = 4u32;
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, &key(aumid), w!("ShowBanner"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as _), Some(&mut len)) };
    (ok == ERROR_SUCCESS).then_some(v)
}

/// Write `ShowBanner`, or remove it for None. An AUMID with a backslash would name a subkey, so
/// those are left alone.
fn set_show_banner(aumid: &str, v: Option<u32>) -> bool {
    if aumid.contains('\\') {
        return false;
    }
    let key = key(aumid);
    let ok = unsafe {
        match v {
            Some(v) => RegSetKeyValueW(HKEY_CURRENT_USER, &key, w!("ShowBanner"), REG_DWORD.0, Some(&v as *const u32 as _), 4),
            None => RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, w!("ShowBanner")),
        }
    };
    if ok != ERROR_SUCCESS {
        log(format!("banners: {aumid}: {ok:?}"));
    }
    ok == ERROR_SUCCESS
}

/// One app per line: its AUMID, a tab, then `known`, or `off` with the value it had before.
fn parse(text: &str) -> Apps {
    text.lines()
        .filter_map(|line| {
            let (aumid, state) = line.rsplit_once('\t')?;
            let app = match state {
                "known" => App::Known,
                "off" => App::Off(None),
                s => App::Off(Some(s.strip_prefix("off=")?.parse().ok()?)),
            };
            Some((aumid.to_string(), app))
        })
        .collect()
}

fn format(apps: &Apps) -> String {
    apps.iter()
        .map(|(aumid, app)| match app {
            App::Known => format!("{aumid}\tknown\n"),
            App::Off(None) => format!("{aumid}\toff\n"),
            App::Off(Some(v)) => format!("{aumid}\toff={v}\n"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_keeps_what_each_app_had() {
        let mut apps = Apps::new();
        apps.insert("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".into(), App::Off(None));
        apps.insert("com.squirrel.Discord.Discord".into(), App::Off(Some(1)));
        apps.insert("Chrome".into(), App::Known);
        let text = format(&apps);
        assert_eq!(parse(&text), apps);
        assert!(text.contains("Discord\toff=1\n"));
        // Junk lines are skipped rather than misread.
        assert_eq!(parse("no tab here\nApp\toff=x\nApp2\tknown\n").len(), 1);
    }
}
