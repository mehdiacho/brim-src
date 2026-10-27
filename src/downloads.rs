//! Downloads in progress, from the partial files browsers write into the Downloads folder:
//! `.crdownload` (Chrome, Edge and other Chromium browsers), `.part` (Firefox) and `.partial`
//! (old Edge). Browsers don't say how big the file will be anywhere another app can read (a
//! window's taskbar progress can only be set, never read), so it shows how much has arrived and
//! how fast. The thread sleeps on the folder's change notification; only while a download runs
//! does it also look every 3 s to see the file grow. A finished one stays a few seconds as done.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::Storage::FileSystem::{FILE_NOTIFY_CHANGE_FILE_NAME, FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification};
use windows::Win32::System::Threading::{INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{FOLDERID_Downloads, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::PCWSTR;

use crate::app::WM_DOWNLOADS;
use crate::util::{log, post, wide};

const SUFFIXES: [&str; 3] = [".crdownload", ".part", ".partial"];
/// How often a running download is looked at.
const LOOK: Duration = Duration::from_secs(3);
/// How long a finished one stays.
const DONE_FOR: Duration = Duration::from_secs(6);
/// A partial file not written for this long was left behind by a crash or a cancel the browser
/// didn't clean up, so it doesn't count.
const STALE: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, PartialEq)]
pub struct Download {
    /// The file's name as it will be, or "Download" while the browser hasn't named it yet.
    pub name: String,
    pub bytes: u64,
    /// Bytes a second over the last look.
    pub rate: u64,
    pub done: bool,
}

/// The downloads now, oldest first.
pub static NOW: Mutex<Vec<Download>> = Mutex::new(Vec::new());

pub fn spawn() {
    let _ = std::thread::Builder::new().name("downloads".into()).spawn(|| {
        crate::util::log_thread("downloads");
        match folder() {
            Some(dir) => run(&dir),
            None => log("downloads: no Downloads folder"),
        }
    });
}

fn folder() -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

/// A file in the folder still being written: (path, its name as it will be).
fn partials(dir: &Path) -> Vec<(PathBuf, String)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let fresh = |e: &std::fs::DirEntry| e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().map_or(true, |a| a < STALE));
    let mut out: Vec<_> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let base = SUFFIXES.iter().find_map(|s| name.strip_suffix(s))?;
            if !fresh(&e) {
                return None;
            }
            Some((e.path(), shown_name(base)))
        })
        .collect();
    out.sort();
    out
}

/// Chromium starts a download as `Unconfirmed 123456.crdownload` until it knows the name.
pub fn shown_name(base: &str) -> String {
    if base.starts_with("Unconfirmed ") || base.is_empty() { "Download".into() } else { base.to_string() }
}

fn run(dir: &Path) {
    let path = wide(&dir.to_string_lossy());
    let Ok(change) = (unsafe { FindFirstChangeNotificationW(PCWSTR(path.as_ptr()), false, FILE_NOTIFY_CHANGE_FILE_NAME) }) else {
        log("downloads: can't watch the folder");
        return;
    };
    // Path -> (bytes at the last look, when).
    let mut seen: Vec<(PathBuf, String, u64, u64, Instant)> = Vec::new();
    let mut done: Vec<(String, Instant)> = Vec::new();
    loop {
        let now = Instant::now();
        let files = partials(dir);
        // Partial files that have gone: finished if the real file is there, otherwise cancelled.
        for (p, name, ..) in &seen {
            if !files.iter().any(|f| &f.0 == p) && name != "Download" && dir.join(name).exists() {
                done.push((name.clone(), now));
            }
        }
        done.retain(|d| now - d.1 < DONE_FOR);
        seen = files
            .into_iter()
            .map(|(p, name)| {
                let bytes = std::fs::metadata(&p).map_or(0, |m| m.len());
                let rate = match seen.iter().find(|s| s.0 == p) {
                    Some(s) if bytes >= s.2 => ((bytes - s.2) as f32 / (now - s.4).as_secs_f32().max(0.5)) as u64,
                    _ => 0,
                };
                (p, name, bytes, rate, now)
            })
            .collect();
        let list: Vec<Download> = seen
            .iter()
            .map(|(_, name, bytes, rate, _)| Download { name: name.clone(), bytes: *bytes, rate: *rate, done: false })
            .chain(done.iter().map(|(name, _)| Download { name: name.clone(), bytes: 0, rate: 0, done: true }))
            .collect();
        publish(list);
        let wait = if !seen.is_empty() || !done.is_empty() { LOOK.as_millis() as u32 } else { INFINITE };
        if unsafe { WaitForSingleObject(change, wait) } == WAIT_OBJECT_0 && unsafe { FindNextChangeNotification(change) }.is_err() {
            break;
        }
    }
    unsafe {
        let _ = FindCloseChangeNotification(change);
    }
}

fn publish(list: Vec<Download>) {
    let mut cur = NOW.lock().unwrap();
    if *cur != list {
        if cur.len() != list.len() {
            log(format!("downloads: {} now", list.len()));
        }
        *cur = list;
        drop(cur);
        post(WM_DOWNLOADS);
    }
}

/// "4.2 MB", "860 KB".
pub fn size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else {
        format!("{:.0} KB", (b / 1e3).max(if bytes > 0 { 1.0 } else { 0.0 }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_sizes() {
        assert_eq!(shown_name("Unconfirmed 512345"), "Download");
        assert_eq!(shown_name("setup.exe"), "setup.exe");
        assert_eq!(size(860_000), "860 KB");
        assert_eq!(size(4_210_000), "4.2 MB");
        assert_eq!(size(1_500_000_000), "1.5 GB");
        assert_eq!(size(10), "1 KB");
    }
}
