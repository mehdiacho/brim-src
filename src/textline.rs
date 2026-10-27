//! A one-line text field: typing (with surrogate pairs from `WM_CHAR`), caret moves and word
//! jumps, paste, and drawing with a placeholder, a blinking caret and sideways scroll. The to-do
//! form's title and a toast's reply box are both one of these.

use std::cell::Cell;
use std::time::Instant;

use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED;
use windows::Win32::Graphics::DirectWrite::IDWriteTextFormat;
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

use crate::app::App;
use crate::draw::WHITE;
use crate::util::{rect, with_alpha};

const BLINK_MS: u128 = 530;

pub struct TextLine {
    pub text: String,
    /// Caret in `text`, in characters.
    pub caret: usize,
    /// Longest text, in characters.
    max: usize,
    /// First half of a surrogate pair from `WM_CHAR`.
    high: Option<u16>,
    /// Last edit, so the caret stays solid while typing.
    since: Instant,
    /// How far the text is scrolled left to keep the caret in view, DIPs.
    shift: Cell<f32>,
}

impl TextLine {
    /// `text` with the caret at its end.
    pub fn new(text: String, max: usize) -> Self {
        Self { caret: text.chars().count(), text, max, high: None, since: Instant::now(), shift: Cell::new(0.0) }
    }

    /// Restart the caret's blink, so it shows solid after an edit or a click.
    pub fn touch(&mut self) {
        self.since = Instant::now();
    }

    /// The caret is in the visible half of its blink.
    pub fn blink_on(&self) -> bool {
        (self.since.elapsed().as_millis() / BLINK_MS) % 2 == 0
    }

    /// One UTF-16 unit from `WM_CHAR`. Control characters (Backspace, Enter, Esc, Tab, Ctrl+key)
    /// are left to `key`.
    pub fn char(&mut self, unit: u16) {
        let c = match unit {
            0xD800..=0xDBFF => {
                self.high = Some(unit);
                return;
            }
            0xDC00..=0xDFFF => self.high.take().and_then(|h| char::decode_utf16([h, unit]).next()?.ok()),
            _ => {
                self.high = None;
                char::from_u32(unit as u32)
            }
        };
        if let Some(c) = c.filter(|c| !c.is_control()) {
            self.insert(&c.to_string());
            self.touch();
        }
    }

    /// An editing key. True if it did something here.
    pub fn key(&mut self, vk: VIRTUAL_KEY, ctrl: bool) -> bool {
        let n = self.text.chars().count();
        match vk {
            VK_BACK => {
                let from = if ctrl { self.word_left() } else { self.caret.saturating_sub(1) };
                self.cut(from, self.caret);
            }
            VK_DELETE => {
                let to = if ctrl { self.word_right() } else { (self.caret + 1).min(n) };
                self.cut(self.caret, to);
            }
            VK_LEFT => self.caret = if ctrl { self.word_left() } else { self.caret.saturating_sub(1) },
            VK_RIGHT => self.caret = if ctrl { self.word_right() } else { (self.caret + 1).min(n) },
            VK_HOME => self.caret = 0,
            VK_END => self.caret = n,
            _ => return false,
        }
        self.touch();
        true
    }

    /// Paste the first line of `text` that isn't blank, trimmed.
    pub fn paste(&mut self, text: &str) {
        self.insert(first_line(text));
        self.touch();
    }

    fn insert(&mut self, s: &str) {
        let room = self.max.saturating_sub(self.text.chars().count());
        let s: String = s.chars().map(|c| if c == '\t' { ' ' } else { c }).filter(|c| !c.is_control()).take(room).collect();
        let at = self.byte_at(self.caret);
        self.text.insert_str(at, &s);
        self.caret += s.chars().count();
    }

    /// Remove the characters between two caret positions.
    fn cut(&mut self, from: usize, to: usize) {
        if from < to {
            let (a, b) = (self.byte_at(from), self.byte_at(to));
            self.text.replace_range(a..b, "");
            self.caret = from;
        }
    }

    fn byte_at(&self, caret: usize) -> usize {
        self.text.char_indices().nth(caret).map_or(self.text.len(), |(i, _)| i)
    }

    /// Start of the word before the caret.
    fn word_left(&self) -> usize {
        let chars: Vec<char> = self.text.chars().take(self.caret).collect();
        let mut i = chars.len();
        while i > 0 && chars[i - 1].is_whitespace() {
            i -= 1;
        }
        while i > 0 && !chars[i - 1].is_whitespace() {
            i -= 1;
        }
        i
    }

    /// Start of the next word after the caret.
    fn word_right(&self) -> usize {
        let chars: Vec<char> = self.text.chars().collect();
        let mut i = self.caret.min(chars.len());
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        i
    }

    fn before_caret(&self) -> String {
        self.text.chars().take(self.caret).collect()
    }
}

/// The first line of `text` that isn't blank, trimmed; a lone CR counts as a line break.
pub fn first_line(text: &str) -> &str {
    text.split(['\r', '\n']).map(str::trim).find(|l| !l.is_empty()).unwrap_or("")
}

/// Horizontal scroll for a one-line field that keeps the caret (`at` DIPs into text `full` wide)
/// inside `avail`, moving as little as it can.
fn keep_in_view(shift: f32, at: f32, full: f32, avail: f32) -> f32 {
    let mut s = shift;
    if at - s > avail {
        s = at - avail;
    }
    if at < s {
        s = at;
    }
    s.min((full - avail).max(0.0)).max(0.0)
}

/// Unicode text on the clipboard (the start of it, if it's huge).
pub fn clipboard_text(hwnd: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(Some(hwnd)).ok()?;
        let text = GetClipboardData(CF_UNICODETEXT.0 as u32).ok().and_then(|h| {
            let mem = HGLOBAL(h.0);
            let p = GlobalLock(mem) as *const u16;
            if p.is_null() {
                return None;
            }
            let units = std::slice::from_raw_parts(p, GlobalSize(mem) / 2);
            let units = &units[..units.len().min(1 << 16)];
            let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
            let s = String::from_utf16_lossy(&units[..end]);
            let _ = GlobalUnlock(mem);
            Some(s)
        });
        let _ = CloseClipboard();
        text
    }
}

impl App {
    /// `t` drawn in `r` (the space inside the field's padding): the placeholder while it's empty,
    /// and while `active` a blinking caret, with the text scrolled to keep the caret in view.
    pub fn draw_text_line(&self, t: &TextLine, r: D2D_RECT_F, font: &IDWriteTextFormat, placeholder: &str, active: bool) {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let blink = active && t.blink_on();
        if t.text.is_empty() {
            t.shift.set(0.0);
            self.text(placeholder, font, r, with_alpha(WHITE, 0.35));
            if blink {
                self.text_caret(r.left, r);
            }
        } else if active {
            // Drawn unclipped by DirectWrite (no ellipsis) and scrolled so the caret stays in view.
            let full = self.width(&t.text, font);
            let at = self.width(&t.before_caret(), font);
            // Keep room for the caret itself at the right edge.
            let shift = keep_in_view(t.shift.get(), at, full, w - 2.0);
            t.shift.set(shift);
            unsafe { self.gfx.dc.PushAxisAlignedClip(&rect(r.left - 1.0, r.top, w + 2.0, h), D2D1_ANTIALIAS_MODE_ALIASED) };
            self.typed_text(&t.text, font, rect(r.left - shift, r.top, full + 8.0, h), WHITE);
            if blink {
                self.text_caret(r.left + at - shift, r);
            }
            unsafe { self.gfx.dc.PopAxisAlignedClip() };
        } else {
            t.shift.set(0.0);
            self.typed_text(&t.text, font, r, WHITE);
        }
    }

    /// A caret at `x`, a little shorter than the line `r`.
    pub fn text_caret(&self, x: f32, r: D2D_RECT_F) {
        let h = r.bottom - r.top;
        self.fill(rect(x, r.top + h / 4.0, 1.5, h / 2.0), 0.0, WHITE);
    }

    /// The caret position in `t` nearest window x `x`, for text drawn from `left` as last drawn.
    pub fn text_caret_at(&self, t: &TextLine, left: f32, font: &IDWriteTextFormat, x: f32) -> usize {
        let target = x - left + t.shift.get();
        let mut prefix = String::new();
        let mut best = (0, (self.width(&prefix, font) - target).abs());
        for (i, c) in t.text.chars().enumerate() {
            prefix.push(c);
            let d = (self.width(&prefix, font) - target).abs();
            if d < best.1 {
                best = (i + 1, d);
            }
        }
        best.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(s: &str, max: usize) -> TextLine {
        let mut t = TextLine::new(String::new(), max);
        for u in s.encode_utf16() {
            t.char(u);
        }
        t
    }

    #[test]
    fn editing_ignores_control_chars_and_joins_surrogates() {
        // Backspace, Tab, Enter, Esc, Ctrl+V and DEL arrive as WM_CHAR too.
        let mut t = typed("Ca\u{8}\t\r\u{1B}\u{16}\u{7F}ll mum", 60);
        assert_eq!(t.text, "Call mum");
        assert_eq!(t.caret, 8);
        // A surrogate pair makes one character; a stray low surrogate is dropped.
        t.char(0xD83D);
        t.char(0xDE00);
        t.char(0xDE00);
        assert_eq!(t.text, "Call mum\u{1F600}");
        assert_eq!(t.caret, 9);

        t.key(VK_HOME, false);
        t.key(VK_RIGHT, true);
        assert_eq!(t.caret, 5);
        t.char('A' as u16);
        assert_eq!(t.text, "Call Amum\u{1F600}");
        t.key(VK_BACK, true);
        assert_eq!(t.text, "Call mum\u{1F600}");
        t.key(VK_END, false);
        t.key(VK_BACK, false);
        t.key(VK_LEFT, false);
        t.key(VK_DELETE, false);
        assert_eq!(t.text, "Call mu");
        assert!(!t.key(VK_F5, false));
        assert!(!t.key(VK_TAB, false));
    }

    #[test]
    fn paste_takes_the_first_line_and_stops_at_the_limit() {
        let mut t = TextLine::new("x".repeat(8), 10);
        t.caret = 0;
        t.paste("\r\n   \n  abcdef\rghi\n");
        assert_eq!(t.text, "abxxxxxxxx");
        assert_eq!(t.caret, 2);
        assert_eq!(first_line("  9.05\n"), "9.05");
        assert_eq!(first_line(" \r\n"), "");
    }

    #[test]
    fn caret_stays_in_view() {
        assert_eq!(keep_in_view(0.0, 50.0, 100.0, 200.0), 0.0);
        assert_eq!(keep_in_view(0.0, 250.0, 250.0, 200.0), 50.0);
        assert_eq!(keep_in_view(50.0, 220.0, 250.0, 200.0), 50.0);
        assert_eq!(keep_in_view(50.0, 30.0, 250.0, 200.0), 30.0);
        // Deleting from the end pulls the text back so it doesn't leave a gap.
        assert_eq!(keep_in_view(50.0, 210.0, 210.0, 200.0), 10.0);
    }
}
