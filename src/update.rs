//! Self-update from the public release feed.
//!
//! A thread reads `latest.json` from the newest release of the public `mehdiacho/brim` repo 30 s
//! after start, then every 6 hours or when asked from the tray. A newer build is downloaded
//! straight away (unless automatic downloads are off), checked against the feed's SHA-256, and
//! only then announced as ready, so installing is just a swap and a relaunch. The portable exe
//! renames itself aside, copies the new one into place and starts it; the MSIX build hands the
//! package to App Installer.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

use windows::Data::Json::JsonObject;
use windows::Foundation::Uri;
use windows::Storage::Streams::DataReader;
use windows::Web::Http::Filters::{HttpBaseProtocolFilter, HttpCacheReadBehavior};
use windows::Web::Http::HttpClient;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{Error, HSTRING, PCWSTR, Result, h, w};

use crate::app::WM_UPDATE;
use crate::util::{self, log, post_with};

pub const FEED: &str = "https://github.com/mehdiacho/brim/releases/latest/download/latest.json";
pub const PAGE: &str = "https://mehdiacho.tech/brim/";
const USER_AGENT: &str = concat!("Brim/", env!("CARGO_PKG_VERSION"), " (updater)");
const FIRST_CHECK: Duration = Duration::from_secs(30);
const INTERVAL: Duration = Duration::from_secs(6 * 3600);

/// `WM_UPDATE` wParam values.
pub const UP_TO_DATE: usize = 0;
pub const AVAILABLE: usize = 1;
pub const READY: usize = 2;
pub const FAILED: usize = 3;

/// Mirrors the "Download updates automatically" setting for the update thread.
pub static AUTO_DOWNLOAD: AtomicBool = AtomicBool::new(true);

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    url: String,
    sha256: String,
}

#[derive(Clone, Debug, Default)]
pub enum Status {
    #[default]
    Idle,
    Available(Release),
    Downloading(Release),
    Ready(Release, PathBuf),
}

pub static STATUS: Mutex<Status> = Mutex::new(Status::Idle);

pub fn status() -> Status {
    STATUS.lock().unwrap().clone()
}

pub enum Req {
    /// Check now; the answer is announced even when there is nothing new.
    Check,
    /// Download the release found by an earlier check.
    Download,
}

pub fn spawn() -> Sender<Req> {
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new().name("update".into()).spawn(move || {
        crate::util::log_thread("update");
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        clean_up();
        let mut wait = FIRST_CHECK;
        loop {
            let manual = match rx.recv_timeout(wait) {
                Ok(Req::Check) => true,
                Ok(Req::Download) => {
                    if let Status::Available(r) = status() {
                        download(r, true);
                    }
                    continue;
                }
                Err(RecvTimeoutError::Timeout) => false,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            wait = INTERVAL;
            check(manual);
        }
    });
    tx
}

fn check(manual: bool) {
    let release = match latest() {
        Ok(r) => r,
        Err(e) => {
            log(format!("update: check failed: {e}"));
            if manual {
                post_with(WM_UPDATE, FAILED);
            }
            return;
        }
    };
    let Some(r) = release.filter(|r| newer(&r.version, env!("CARGO_PKG_VERSION"))) else {
        log(format!("update: up to date ({})", env!("CARGO_PKG_VERSION")));
        if manual {
            post_with(WM_UPDATE, UP_TO_DATE);
        }
        return;
    };
    match status() {
        Status::Ready(ready, _) if ready == r => {
            if manual {
                post_with(WM_UPDATE, READY);
            }
            return;
        }
        Status::Downloading(_) => return,
        _ => {}
    }
    log(format!("update: {} available", r.version));
    if AUTO_DOWNLOAD.load(Ordering::Relaxed) {
        download(r, manual);
    } else {
        *STATUS.lock().unwrap() = Status::Available(r);
        post_with(WM_UPDATE, AVAILABLE);
    }
}

fn download(r: Release, manual: bool) {
    *STATUS.lock().unwrap() = Status::Downloading(r.clone());
    match fetch_verified(&r) {
        Ok(path) => {
            log(format!("update: {} downloaded to {}", r.version, path.display()));
            *STATUS.lock().unwrap() = Status::Ready(r, path);
            post_with(WM_UPDATE, READY);
        }
        Err(e) => {
            log(format!("update: download failed: {e}"));
            *STATUS.lock().unwrap() = Status::Available(r);
            post_with(WM_UPDATE, if manual { FAILED } else { AVAILABLE });
        }
    }
}

fn client() -> Result<HttpClient> {
    // WinRT's HttpClient goes through the WinINet cache; the feed must always be fresh.
    let filter = HttpBaseProtocolFilter::new()?;
    filter.CacheControl()?.SetReadBehavior(HttpCacheReadBehavior::NoCache)?;
    let client = HttpClient::Create(&filter)?;
    client.DefaultRequestHeaders()?.UserAgent()?.TryParseAdd(&HSTRING::from(USER_AGENT))?;
    Ok(client)
}

/// `BRIM_UPDATE_FEED` points the updater at a test feed.
fn feed() -> String {
    std::env::var("BRIM_UPDATE_FEED").unwrap_or_else(|_| FEED.to_string())
}

/// The newest release for this kind of install (portable or MSIX), if the feed lists one.
fn latest() -> Result<Option<Release>> {
    let body = client()?.GetStringAsync(&Uri::CreateUri(&HSTRING::from(feed()))?)?.join()?;
    let feed = JsonObject::Parse(&body)?;
    let version = feed.GetNamedString(h!("version"))?.to_string_lossy();
    let kind = if util::packaged() { h!("msix") } else { h!("portable") };
    let Ok(asset) = feed.GetNamedObject(kind) else { return Ok(None) };
    Ok(Some(Release {
        version,
        url: asset.GetNamedString(h!("url"))?.to_string_lossy(),
        sha256: asset.GetNamedString(h!("sha256"))?.to_string_lossy().to_ascii_lowercase(),
    }))
}

fn fetch_verified(r: &Release) -> Result<PathBuf> {
    let buf = client()?.GetBufferAsync(&Uri::CreateUri(&HSTRING::from(r.url.as_str()))?)?.join()?;
    let mut bytes = vec![0u8; buf.Length()? as usize];
    DataReader::FromBuffer(&buf)?.ReadBytes(&mut bytes)?;
    let got = sha256(&bytes)?;
    if got != r.sha256 {
        return Err(Error::new(windows::Win32::Foundation::E_FAIL, format!("checksum mismatch: {got}")));
    }
    let ext = if util::packaged() { "msix" } else { "exe" };
    let path = updates_dir().join(format!("Brim-{}.{ext}", r.version));
    std::fs::write(&path, &bytes).map_err(|e| Error::new(windows::Win32::Foundation::E_FAIL, e.to_string()))?;
    Ok(path)
}

fn sha256(data: &[u8]) -> Result<String> {
    let mut out = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out).ok()? };
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

fn updates_dir() -> PathBuf {
    let dir = util::data_dir().join("updates");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn old_exe(exe: &Path) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(".old");
    exe.with_file_name(name)
}

/// Remove downloads from earlier runs and the exe an update left behind.
fn clean_up() {
    if let Ok(dir) = std::fs::read_dir(updates_dir()) {
        for e in dir.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(old_exe(&exe));
    }
}

/// Install a verified download. For the portable build this swaps the exe and starts the new one,
/// and the caller should then exit; for MSIX it opens App Installer, which closes and updates the
/// running app itself.
pub fn install(path: &Path) -> std::io::Result<()> {
    if util::packaged() {
        open(&path.to_string_lossy());
        return Ok(());
    }
    let exe = std::env::current_exe()?;
    let old = old_exe(&exe);
    let _ = std::fs::remove_file(&old);
    // A running exe can be renamed but not overwritten.
    std::fs::rename(&exe, &old)?;
    if let Err(e) = std::fs::copy(path, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(e);
    }
    std::process::Command::new(&exe).arg("--updated").spawn()?;
    Ok(())
}

/// Open a file or URL with its default handler.
pub fn open(target: &str) {
    let t = util::wide(target);
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(t.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

/// Dotted numeric comparison; anything unparsable counts as zero.
fn newer(candidate: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<u32> { v.trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let (a, b) = (parse(candidate), parse(current));
    let n = a.len().max(b.len());
    let pad = |v: &[u32], i: usize| v.get(i).copied().unwrap_or(0);
    for i in 0..n {
        match pad(&a, i).cmp(&pad(&b, i)) {
            std::cmp::Ordering::Equal => continue,
            o => return o.is_gt(),
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("0.1.1", "0.1.0"));
        assert!(newer("v0.2", "0.1.9"));
        assert!(newer("1.0.0", "0.99.99"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.1", "0.1.0"));
        assert!(!newer("0.0.9", "0.1.0"));
    }
}
