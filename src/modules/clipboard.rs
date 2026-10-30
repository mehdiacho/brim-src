//! Clipboard history: the last few pieces of text copied, kept in memory only. Nothing is ever
//! written to disk or logged. Copies that a password manager marks as private
//! (`ExcludeClipboardContentFromMonitorProcessing`, or `CanIncludeInClipboardHistory` set to 0)
//! are skipped, the way Windows' own clipboard history skips them. The window listens for
//! clipboard changes only while the module is on; turning it off wipes the list.

use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::core::w;

use super::{Face, Module, bright, glyph};

/// How many copies it keeps.
pub const KEEP: usize = 20;

pub struct Clipboard {
    /// Newest first.
    entries: Vec<String>,
    shown: usize,
    listening: bool,
}

impl Clipboard {
    pub fn new() -> Self {
        let hwnd = crate::util::main_hwnd();
        let listening = !hwnd.is_invalid() && unsafe { AddClipboardFormatListener(hwnd) }.is_ok();
        Self { entries: Vec::new(), shown: 0, listening }
    }

    /// The clipboard changed (`WM_CLIPBOARDUPDATE`): keep its text unless it's marked private.
    pub fn copied(&mut self, hwnd: HWND) {
        if private(hwnd) {
            return;
        }
        if let Some(text) = crate::textline::clipboard_text(hwnd) {
            remember(&mut self.entries, text);
        }
    }

    /// Put entry `i` back on the clipboard; it moves to the top when the change comes back.
    pub fn restore(&mut self, i: usize, hwnd: HWND) -> bool {
        self.entries.get(i).is_some_and(|t| set_text(hwnd, t))
    }

    /// Put back the entry whose `key` is this, wherever it has moved to since it was listed.
    pub fn restore_key(&mut self, k: u32, hwnd: HWND) -> bool {
        self.entries.iter().find(|t| key(t) == k).is_some_and(|t| set_text(hwnd, t))
    }

    pub fn clear(&mut self) {
        self.entries.iter_mut().for_each(wipe);
        self.entries.clear();
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        if self.listening {
            unsafe {
                let _ = RemoveClipboardFormatListener(crate::util::main_hwnd());
            }
        }
        self.clear();
    }
}

/// An entry's key, the same for the same text however the list moves: lets a list shown elsewhere
/// (the settings window's) name an entry without holding on to its place.
pub fn key(s: &str) -> u32 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish() as u32
}

/// Zero a string's bytes before it's freed, so a copied password doesn't linger in freed memory.
pub fn wipe(s: &mut String) {
    // Zero bytes are valid UTF-8, so the string stays a string.
    unsafe { s.as_bytes_mut().fill(0) };
}

/// Add `text` at the top: blank copies are ignored, a repeat moves up, the oldest falls off.
pub fn remember(entries: &mut Vec<String>, text: String) {
    if text.trim().is_empty() {
        return;
    }
    if let Some(i) = entries.iter().position(|e| *e == text) {
        let mut old = entries.remove(i);
        wipe(&mut old);
    }
    entries.insert(0, text);
    while entries.len() > KEEP {
        let mut old = entries.pop().unwrap();
        wipe(&mut old);
    }
}

/// An entry as one line for the studio's list: runs of spaces and line breaks become one space.
pub fn one_line(s: &str) -> String {
    super::clip(&s.split_whitespace().collect::<Vec<_>>().join(" "), 60)
}

/// The copy carries one of the formats that ask clipboard tools to leave it alone.
fn private(hwnd: HWND) -> bool {
    unsafe {
        let exclude = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        let ignore = RegisterClipboardFormatW(w!("Clipboard Viewer Ignore"));
        if [exclude, ignore].into_iter().any(|f| f != 0 && IsClipboardFormatAvailable(f).is_ok()) {
            return true;
        }
        // A DWORD of 0 here means "keep this out of clipboard history".
        let history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if history == 0 || IsClipboardFormatAvailable(history).is_err() || OpenClipboard(Some(hwnd)).is_err() {
            return false;
        }
        let no = GetClipboardData(history).ok().is_some_and(|h| {
            let mem = HGLOBAL(h.0);
            let p = GlobalLock(mem) as *const u32;
            let no = !p.is_null() && GlobalSize(mem) >= 4 && p.read_unaligned() == 0;
            let _ = GlobalUnlock(mem);
            no
        });
        let _ = CloseClipboard();
        no
    }
}

fn set_text(hwnd: HWND, text: &str) -> bool {
    let units: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return false;
        }
        let done = (|| {
            EmptyClipboard().ok()?;
            let mem = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2).ok()?;
            let p = GlobalLock(mem) as *mut u16;
            if p.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(units.as_ptr(), p, units.len());
            let _ = GlobalUnlock(mem);
            // The clipboard owns the memory from here.
            SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(mem.0))).ok()
        })()
        .is_some();
        let _ = CloseClipboard();
        done
    }
}

impl Module for Clipboard {
    fn poll(&mut self) -> bool {
        let n = self.entries.len();
        std::mem::replace(&mut self.shown, n) != n
    }

    fn face(&self) -> Face {
        vec![glyph("\u{E77F}"), bright(self.entries.len().to_string())]
    }

    fn room(&self) -> Face {
        vec![glyph("\u{E77F}"), bright("88")]
    }

    fn note(&self) -> Option<String> {
        Some(match self.entries.len() {
            0 => "In memory only, never saved; skips passwords".into(),
            n => format!("{n} kept in memory only, never saved"),
        })
    }

    fn clipboard(&mut self) -> Option<&mut Clipboard> {
        Some(self)
    }

    fn clips(&self) -> Option<&[String]> {
        Some(&self.entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_keeps_the_newest_once() {
        let mut e = Vec::new();
        remember(&mut e, "one".into());
        remember(&mut e, "  \n".into());
        remember(&mut e, "two".into());
        remember(&mut e, "one".into());
        assert_eq!(e, ["one", "two"]);
        for i in 0..30 {
            remember(&mut e, format!("n{i}"));
        }
        assert_eq!(e.len(), KEEP);
        assert_eq!((e[0].as_str(), e[KEEP - 1].as_str()), ("n29", "n10"));
    }

    #[test]
    fn entries_read_on_one_line() {
        assert_eq!(one_line("  fn main() {\r\n    println!();\r\n}  "), "fn main() { println!(); }");
        assert_eq!(one_line(&"x".repeat(100)).chars().count(), 60);
    }

    #[test]
    fn keys_follow_the_text() {
        assert_eq!(key("one"), key(&String::from("one")));
        assert_ne!(key("one"), key("two"));
    }

    #[test]
    fn wiped_strings_are_zeros() {
        let mut s = String::from("hunter2");
        wipe(&mut s);
        assert!(s.bytes().all(|b| b == 0) && s.len() == 7);
    }
}
