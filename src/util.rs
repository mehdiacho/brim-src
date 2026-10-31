use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);

pub fn set_main_hwnd(hwnd: HWND) {
    MAIN_HWND.store(hwnd.0 as isize, Ordering::Release);
}

/// The notch window, once it exists.
pub fn main_hwnd() -> HWND {
    HWND(MAIN_HWND.load(Ordering::Acquire) as _)
}

/// How many parts of Brim want `WM_CLIPBOARDUPDATE` (the clipboard module, the phone's shared
/// clipboard). Windows keeps one listener per window, so the first adds it and the last removes it.
static CLIP_LISTENERS: Mutex<u32> = Mutex::new(0);

/// Ask for clipboard changes on the notch window (`on`), or stop asking. True while listening.
pub fn clipboard_listen(hwnd: HWND, on: bool) -> bool {
    use windows::Win32::System::DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener};
    let mut n = CLIP_LISTENERS.lock().unwrap();
    if on {
        if *n == 0 && unsafe { AddClipboardFormatListener(hwnd) }.is_err() {
            return false;
        }
        *n += 1;
        true
    } else {
        if *n == 1 {
            let _ = unsafe { RemoveClipboardFormatListener(hwnd) };
        }
        *n = n.saturating_sub(1);
        false
    }
}

/// Post a bare `WM_APP+n` notification to the notch window from any thread.
pub fn post(msg: u32) {
    post_with(msg, 0);
}

pub fn post_with(msg: u32, wparam: usize) {
    let h = MAIN_HWND.load(Ordering::Acquire);
    if h != 0 {
        let _ = unsafe { PostMessageW(Some(HWND(h as _)), msg, WPARAM(wparam), LPARAM(0)) };
    }
}

/// NUL-terminated UTF-16 for Win32 calls.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// UTF-16 without the terminator, for DirectWrite text runs.
pub fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a }
}

pub fn with_alpha(c: D2D1_COLOR_F, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { a: c.a * a.clamp(0.0, 1.0), ..c }
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

pub fn contains(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// `%LOCALAPPDATA%\Brim`, created on first use. Live tests point `BRIM_DATA` at a folder of
/// their own, so they never touch the real settings, history or shelf.
pub fn data_dir() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        if let Some(dir) = std::env::var_os("BRIM_DATA").map(PathBuf::from) {
            let _ = std::fs::create_dir_all(&dir);
            return dir;
        }
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let dir = base.join("Brim");
        let _ = std::fs::create_dir_all(&dir);
        dir
    })
    .clone()
}

fn log_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("BRIM_LOG").is_some())
}

/// Append a line to `%LOCALAPPDATA%\Brim\brim.log` when `BRIM_LOG` is set.
pub fn log(msg: impl AsRef<str>) {
    if !log_enabled() {
        return;
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(data_dir().join("brim.log")) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        // One write per line, so lines from different threads don't interleave.
        let line = format!("{}.{:03} {}\n", t.as_secs(), t.subsec_millis(), msg.as_ref());
        let _ = f.write_all(line.as_bytes());
    }
}

/// Log the calling thread's id under a name, so benchmark per-thread CPU can be attributed.
pub fn log_thread(name: &str) {
    log(format!("thread {name} tid={}", unsafe { windows::Win32::System::Threading::GetCurrentThreadId() }));
}

/// True when running from the MSIX package (it has package identity).
pub fn packaged() -> bool {
    use windows::Win32::Foundation::APPMODEL_ERROR_NO_PACKAGE;
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let mut len = 0u32;
        unsafe { GetCurrentPackageFullName(&mut len, None) != APPMODEL_ERROR_NO_PACKAGE }
    })
}

/// Format seconds as m:ss.
pub fn mmss(secs: f32) -> String {
    let s = secs.max(0.0) as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Minutes after midnight as hh:mm.
pub fn hhmm(minutes: u32) -> String {
    format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
}

/// Local (day as yyyymmdd, minutes after midnight).
pub fn local_now() -> (u32, u32) {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    (t.wYear as u32 * 10_000 + t.wMonth as u32 * 100 + t.wDay as u32, t.wHour as u32 * 60 + t.wMinute as u32)
}

/// The last minute of the day `local_now` can return (23:59).
pub const LAST_MINUTE: u32 = 24 * 60 - 1;

/// Write `text` to `name` in the data folder atomically: a temporary file, flushed, then renamed
/// over the old one, so a crash mid-save never leaves half a file.
pub fn save_text(name: &str, text: &str) {
    let path = data_dir().join(name);
    let tmp = path.with_extension("tmp");
    let ok = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    });
    if ok.is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    } else {
        log(format!("save {name} failed"));
    }
}

/// `key=value` lines from a file in the data folder (empty if it doesn't exist).
pub fn load_pairs(name: &str) -> Vec<(String, String)> {
    let Ok(text) = std::fs::read_to_string(data_dir().join(name)) else { return Vec::new() };
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

/// `s` as a JSON string literal, quotes included.
pub fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
