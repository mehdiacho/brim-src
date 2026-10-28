//! The shared clipboard, PC side. Off unless "Share clipboard" is on in the tray's Phone section,
//! and text only.
//!
//! Brim listens for clipboard changes (`AddClipboardFormatListener`) only while the switch is on.
//! It never sends what Windows says to keep private: anything marked
//! `ExcludeClipboardContentFromMonitorProcessing` or `Clipboard Viewer Ignore`, or with
//! `CanIncludeInClipboardHistory` or `CanUploadToCloudClipboard` set to 0. Password managers set
//! these. Text from the phone goes on the clipboard marked as not for the cloud clipboard, since
//! nothing Brim carries is meant to leave the LAN.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
    OpenClipboard, RegisterClipboardFormatW, RemoveClipboardFormatListener, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::core::w;

use crate::util::log;

static ON: AtomicBool = AtomicBool::new(false);
/// The clipboard's sequence number right after Brim set it, so that change isn't sent back.
static OURS: AtomicU32 = AtomicU32::new(0);
/// A hash of the last text sent, so an app that sets the clipboard twice sends it once.
static LAST: Mutex<u64> = Mutex::new(0);

/// What Windows' privacy formats say about the clipboard now.
#[derive(Default, Debug, Clone, Copy)]
pub struct Marks {
    pub exclude_monitor: bool,
    pub viewer_ignore: bool,
    pub history: Option<u32>,
    pub cloud: Option<u32>,
}

/// Whether text with these marks may go to the phone.
pub fn allowed(m: Marks) -> bool {
    !m.exclude_monitor && !m.viewer_ignore && m.history != Some(0) && m.cloud != Some(0)
}

/// Turn listening on or off with the "Share clipboard" switch.
pub fn watch(hwnd: HWND, on: bool) {
    if ON.swap(on, Ordering::Relaxed) == on {
        return;
    }
    unsafe {
        if on {
            OURS.store(GetClipboardSequenceNumber(), Ordering::Relaxed);
            let _ = AddClipboardFormatListener(hwnd);
        } else {
            let _ = RemoveClipboardFormatListener(hwnd);
        }
    }
}

/// `WM_CLIPBOARDUPDATE`: send the new text to the phone, if it may go.
pub fn changed(hwnd: HWND) {
    if !ON.load(Ordering::Relaxed) || unsafe { GetClipboardSequenceNumber() } == OURS.load(Ordering::Relaxed) {
        return;
    }
    let Some(text) = read(hwnd) else { return };
    let Some(text) = super::wire::clip_text(&text) else { return };
    let hash = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(text, &mut h);
        std::hash::Hasher::finish(&h)
    };
    let mut last = LAST.lock().unwrap();
    if *last != hash && super::send_clip(text) {
        *last = hash;
    }
}

/// Text from the phone onto the clipboard. False if the clipboard stayed busy.
pub fn set(hwnd: HWND, text: &str) -> bool {
    let units: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    if !open(hwnd) {
        log("companion: clipboard busy");
        return false;
    }
    let done = unsafe {
        let _ = EmptyClipboard();
        let text_ok = global(bytemuck(&units)).is_some_and(|g| SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(g.0))).is_ok());
        // Not for Windows' cloud clipboard; history is fine.
        let cloud = RegisterClipboardFormatW(w!("CanUploadToCloudClipboard"));
        if let Some(g) = global(&0u32.to_ne_bytes()) {
            let _ = SetClipboardData(cloud, Some(HANDLE(g.0)));
        }
        let _ = CloseClipboard();
        text_ok
    };
    if done {
        OURS.store(unsafe { GetClipboardSequenceNumber() }, Ordering::Relaxed);
        *LAST.lock().unwrap() = {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(text, &mut h);
            std::hash::Hasher::finish(&h)
        };
    }
    done
}

/// Another app may hold the clipboard for a moment; try a few times.
fn open(hwnd: HWND) -> bool {
    for _ in 0..5 {
        if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

fn bytemuck(units: &[u16]) -> &[u8] {
    // u16 has no padding and any byte pattern is valid; the length is in bytes.
    unsafe { std::slice::from_raw_parts(units.as_ptr() as *const u8, units.len() * 2) }
}

/// A movable global copy of `bytes`, as `SetClipboardData` wants. The clipboard owns it after.
fn global(bytes: &[u8]) -> Option<HGLOBAL> {
    unsafe {
        let g = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).ok()?;
        let p = GlobalLock(g) as *mut u8;
        if p.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(g);
        Some(g)
    }
}

/// The clipboard's text, unless Windows marks it private.
fn read(hwnd: HWND) -> Option<String> {
    if !open(hwnd) {
        return None;
    }
    let text = unsafe {
        let present = |name| IsClipboardFormatAvailable(RegisterClipboardFormatW(name)).is_ok();
        let dword = |name| {
            let h = GetClipboardData(RegisterClipboardFormatW(name)).ok()?;
            let mem = HGLOBAL(h.0);
            let p = GlobalLock(mem) as *const u8;
            if p.is_null() {
                return None;
            }
            let v = (GlobalSize(mem) >= 4).then(|| u32::from_ne_bytes(std::slice::from_raw_parts(p, 4).try_into().unwrap()));
            let _ = GlobalUnlock(mem);
            v
        };
        let marks = Marks {
            exclude_monitor: present(w!("ExcludeClipboardContentFromMonitorProcessing")),
            viewer_ignore: present(w!("Clipboard Viewer Ignore")),
            history: dword(w!("CanIncludeInClipboardHistory")),
            cloud: dword(w!("CanUploadToCloudClipboard")),
        };
        if allowed(marks) { unicode_text() } else { None }
    };
    unsafe {
        let _ = CloseClipboard();
    }
    text
}

/// `CF_UNICODETEXT`, with the clipboard already open.
unsafe fn unicode_text() -> Option<String> {
    unsafe {
        let h = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
        let mem = HGLOBAL(h.0);
        let p = GlobalLock(mem) as *const u16;
        if p.is_null() {
            return None;
        }
        let units = std::slice::from_raw_parts(p, GlobalSize(mem) / 2);
        // Each UTF-16 unit is at least one UTF-8 byte, so this many is always enough to fill the limit.
        let units = &units[..units.len().min(super::wire::CLIP_MAX)];
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        let s = String::from_utf16_lossy(&units[..end]);
        let _ = GlobalUnlock(mem);
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_text_stays_on_the_pc() {
        assert!(allowed(Marks::default()));
        assert!(allowed(Marks { history: Some(1), cloud: Some(1), ..Default::default() }));
        assert!(!allowed(Marks { exclude_monitor: true, ..Default::default() }));
        assert!(!allowed(Marks { viewer_ignore: true, ..Default::default() }));
        assert!(!allowed(Marks { history: Some(0), ..Default::default() }));
        assert!(!allowed(Marks { cloud: Some(0), ..Default::default() }));
    }
}
