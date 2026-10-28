//! The notifications page: recent notifications as a slim list that fades with age, newest first.
//! A click acts on one the way a click on the notification would, and takes it off the list.
//!
//! It holds what Brim has shown, plus what it didn't show: notifications already in the
//! notification centre when Brim started, and ones held back during Do Not Disturb. Ones that
//! leave the notification centre (opened or cleared elsewhere) leave the list too. Clearing the
//! list leaves Windows' notification centre alone.
//!
//! Unless "Keep notification history" is off, the list is kept across restarts in
//! `history.bin`, encrypted with DPAPI so only this Windows account can read it. Clearing the list
//! empties the file; turning the setting off deletes it.

use std::collections::VecDeque;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Graphics::Direct2D::{D2D1_ANTIALIAS_MODE_ALIASED, ID2D1BitmapBrush1};
use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
use windows::core::GUID;

use crate::app::{App, Hit, PAGES, Page};
use crate::draw::{Align, cl, cr, DIM, FAINT, GREY, Icon, Style, WHITE};
use crate::notifications::{self, Activation, Reply, Toast};
use crate::util::{data_dir, log, rect, rgba, with_alpha};

/// Notifications kept; older ones drop off the end.
const KEEP: usize = 40;
const ROW_H: f32 = 21.0;
/// Rows that fit in the list.
const ROWS: usize = 5;
const LIST_TOP: f32 = 38.0;
const LIST_BOTTOM: f32 = LIST_TOP + ROW_H * ROWS as f32;
const ICON: f32 = 16.0;
/// Seconds a scroll takes to glide to its row.
const GLIDE: f32 = 0.16;
const WHEEL_NOTCH: i32 = 120;
/// The oldest row on screen fades to this.
const OLDEST_ALPHA: f32 = 0.5;
pub const TITLE: &str = "Notifications";
/// The kept list, and the first bytes of its plain form (bump the digit when the layout changes).
const FILE: &str = "history.bin";
const MAGIC: &[u8; 4] = b"BRH1";

/// Clickable parts of the notifications page; wrapped in `Hit::History`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum HistoryHit {
    /// A notification, by its listener id: act on it.
    Row(u32),
    /// Take it off the list without opening it.
    Remove(u32),
    /// Bring it back up with its reply box open.
    Reply(u32),
    Clear,
}

pub struct Entry {
    pub toast: Toast,
    pub icon: Option<ID2D1BitmapBrush1>,
}

#[derive(Default)]
pub struct History {
    /// Newest first.
    pub entries: VecDeque<Entry>,
    scroll: usize,
    /// Where the list was when the last scroll began, and when, for the glide.
    glide: Option<(f32, Instant)>,
    wheel: i32,
    /// Changed since it was last kept.
    pub unsaved: bool,
    /// Something came in since the page was last looked at: a dot on its tab.
    pub unread: bool,
}

impl History {
    /// Add a notification in time order (ones read at start-up arrive out of order). A second
    /// copy of the same one replaces nothing.
    pub fn add(&mut self, mut toast: Toast, icon: Option<ID2D1BitmapBrush1>) {
        if self.entries.iter().any(|e| e.toast.id == toast.id) {
            return;
        }
        // Each row is one line.
        for s in [&mut toast.title, &mut toast.body] {
            if s.contains(['\r', '\n']) {
                *s = s.split(['\r', '\n']).filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join(" ");
            }
        }
        let at = self.entries.iter().position(|e| e.toast.when <= toast.when).unwrap_or(self.entries.len());
        self.entries.insert(at, Entry { toast, icon });
        self.entries.truncate(KEEP);
        self.unread = true;
        self.scroll_to(self.scroll);
        self.unsaved = true;
    }

    pub fn remove(&mut self, id: u32) -> Option<Entry> {
        let i = self.entries.iter().position(|e| e.toast.id == id)?;
        let e = self.entries.remove(i);
        self.unread &= !self.entries.is_empty();
        self.scroll_to(self.scroll);
        self.unsaved = true;
        e
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.unread = false;
        self.scroll_to(0);
        self.unsaved = true;
    }

    fn overflows(&self) -> bool {
        self.entries.len() > ROWS
    }

    fn max_scroll(&self) -> usize {
        self.entries.len().saturating_sub(ROWS)
    }

    fn scroll_to(&mut self, row: usize) {
        let row = row.min(self.max_scroll());
        if row != self.scroll {
            self.glide = Some((self.offset(), Instant::now()));
            self.scroll = row;
        }
    }

    /// Mouse wheel over the list (+120 a notch up): one row per notch.
    fn scroll_wheel(&mut self, delta: i32) {
        self.wheel += delta;
        let notches = self.wheel / WHEEL_NOTCH;
        if notches != 0 {
            self.wheel -= notches * WHEEL_NOTCH;
            let row = (self.scroll as i64 - notches as i64).clamp(0, self.max_scroll() as i64);
            self.scroll_to(row as usize);
        }
    }

    /// How far the list is scrolled, DIPs, gliding towards the current row.
    fn offset(&self) -> f32 {
        let to = self.scroll as f32 * ROW_H;
        let Some((from, at)) = self.glide else { return to };
        let k = (at.elapsed().as_secs_f32() / GLIDE).min(1.0);
        from + (to - from) * (1.0 - (1.0 - k).powi(3))
    }

    /// Still gliding, so the page needs another frame.
    pub fn animating(&self) -> bool {
        self.glide.is_some_and(|(_, at)| at.elapsed().as_secs_f32() < GLIDE)
    }
}

/// Now, in the 100 ns ticks since 1601 that notification times use.
fn ticks_now() -> i64 {
    const UNIX_FROM_1601: i64 = 11_644_473_600;
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    (d.as_secs() as i64 + UNIX_FROM_1601) * 10_000_000 + d.subsec_nanos() as i64 / 100
}

/// "now", "5m", "3h", "2d": how long ago `when` was.
pub fn ago(when: i64, now: i64) -> String {
    let s = (now - when).max(0) / 10_000_000;
    match s {
        0..60 => "now".into(),
        60..3600 => format!("{}m", s / 60),
        3600..86_400 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

/// The list in its plain (unencrypted) form, newest first. Each app's icon is written once.
fn encode(toasts: &[&Toast]) -> Vec<u8> {
    let mut w = Writer(MAGIC.to_vec());
    let mut icons: Vec<(&str, &[u8])> = Vec::new();
    for t in toasts {
        if let Some(i) = &t.icon
            && !icons.iter().any(|(a, _)| *a == t.aumid)
        {
            icons.push((&t.aumid, i));
        }
    }
    w.u32(icons.len() as u32);
    for (aumid, icon) in &icons {
        w.str(aumid);
        w.bytes(icon);
    }
    w.u32(toasts.len() as u32);
    for t in toasts {
        w.u32(t.id);
        w.i64(t.when);
        for s in [&t.app, &t.aumid, &t.title, &t.body] {
            w.str(s);
        }
        w.act(&t.launch);
        w.u32(t.buttons.len() as u32);
        for (label, act) in &t.buttons {
            w.str(label);
            w.act(act);
        }
        w.bytes(&t.activator.map(|g| g.to_u128().to_le_bytes().to_vec()).unwrap_or_default());
        w.u32(t.inputs.len() as u32);
        for (id, v) in &t.inputs {
            w.str(id);
            w.str(v);
        }
        match &t.reply {
            Some(r) => {
                w.u32(1);
                for s in [&r.input, &r.placeholder, &r.label] {
                    w.str(s);
                }
                w.act(&r.send);
            }
            None => w.u32(0),
        }
        w.u32(t.sticky as u32);
    }
    w.0
}

/// The list back from `encode`; nothing if it's damaged or from another layout.
fn decode(b: &[u8]) -> Option<Vec<Toast>> {
    let mut r = Reader(b.strip_prefix(MAGIC.as_slice())?);
    let mut icons = Vec::new();
    for _ in 0..r.count()? {
        icons.push((r.str()?, r.bytes()?));
    }
    let mut out = Vec::new();
    for _ in 0..r.count()? {
        let (id, when) = (r.u32()?, r.i64()?);
        let (app, aumid, title, body) = (r.str()?, r.str()?, r.str()?, r.str()?);
        let launch = r.act()?;
        let mut buttons = Vec::new();
        for _ in 0..r.count()? {
            buttons.push((r.str()?, r.act()?));
        }
        let activator = r.bytes()?.try_into().ok().map(|b: [u8; 16]| GUID::from_u128(u128::from_le_bytes(b)));
        let mut inputs = Vec::new();
        for _ in 0..r.count()? {
            inputs.push((r.str()?, r.str()?));
        }
        let reply = match r.u32()? {
            0 => None,
            _ => Some(Reply { input: r.str()?, placeholder: r.str()?, label: r.str()?, send: r.act()? }),
        };
        let sticky = r.u32()? != 0;
        let icon = icons.iter().find(|(a, _)| *a == aumid).map(|(_, i)| i.clone()).filter(|i| i.len() == (notifications::ICON_PX * notifications::ICON_PX * 4) as usize);
        out.push(Toast { id, when, app, aumid, title, body, launch, buttons, activator, icon, inputs, reply, sticky });
    }
    Some(out)
}

struct Writer(Vec<u8>);

impl Writer {
    fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }
    fn i64(&mut self, v: i64) {
        self.0.extend(v.to_le_bytes());
    }
    fn bytes(&mut self, b: &[u8]) {
        self.u32(b.len() as u32);
        self.0.extend(b);
    }
    fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }
    fn act(&mut self, a: &Activation) {
        match a {
            Activation::Protocol(s) => {
                self.u32(0);
                self.str(s);
            }
            Activation::App(s) => {
                self.u32(1);
                self.str(s);
            }
            Activation::Dismiss => self.u32(2),
            Activation::Phone(s) => {
                self.u32(3);
                self.str(s);
            }
        }
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        if n > self.0.len() {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn i64(&mut self) -> Option<i64> {
        Some(i64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    /// A list's length, no longer than the list could be.
    fn count(&mut self) -> Option<usize> {
        self.u32().map(|n| n as usize).filter(|&n| n <= KEEP * 4)
    }
    fn bytes(&mut self) -> Option<Vec<u8>> {
        let n = self.u32()? as usize;
        self.take(n).map(<[u8]>::to_vec)
    }
    fn str(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?).ok()
    }
    fn act(&mut self) -> Option<Activation> {
        match self.u32()? {
            0 => Some(Activation::Protocol(self.str()?)),
            1 => Some(Activation::App(self.str()?)),
            2 => Some(Activation::Dismiss),
            3 => Some(Activation::Phone(self.str()?)),
            _ => None,
        }
    }
}

/// DPAPI for the signed-in Windows account: `protect` encrypts, otherwise it decrypts.
fn dpapi(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let done = if protect {
            CryptProtectData(&input, windows::core::w!("Brim notifications"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        done.ok()?;
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as _)));
        Some(bytes)
    }
}

impl App {
    /// Keep the list if it changed (or forget it, with the setting off). Called every second and
    /// on the way out.
    pub fn save_history(&mut self) {
        if !std::mem::take(&mut self.history.unsaved) {
            return;
        }
        let path = data_dir().join(FILE);
        if !self.settings.keep_history || self.history.entries.is_empty() {
            let _ = std::fs::remove_file(path);
            return;
        }
        let toasts: Vec<&Toast> = self.history.entries.iter().map(|e| &e.toast).collect();
        let Some(sealed) = dpapi(&encode(&toasts), true) else { return log("history: couldn't encrypt") };
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, sealed).and_then(|_| std::fs::rename(&tmp, &path)).is_err() {
            log("history: couldn't save");
        }
    }

    /// The list kept from last time, if there is one.
    pub fn load_history(&mut self) {
        if !self.settings.keep_history {
            return;
        }
        let Ok(sealed) = std::fs::read(data_dir().join(FILE)) else { return };
        match dpapi(&sealed, false).as_deref().and_then(decode) {
            Some(toasts) => {
                for t in toasts {
                    self.remember(t, None);
                }
            }
            None => log("history: kept list unreadable, starting afresh"),
        }
        // What was kept from last time isn't new.
        self.history.unread = false;
        self.history.unsaved = false;
    }

    /// Remember a notification for the list, with the icon brush when there is one.
    pub fn remember(&mut self, toast: Toast, icon: Option<ID2D1BitmapBrush1>) {
        let icon = icon.or_else(|| self.toast_brush(&toast));
        self.history.add(toast, icon);
        self.dirty |= self.on_history();
    }

    /// The page is open in front of the user, so what's on it has been seen.
    pub fn mark_read(&mut self) {
        if self.history.unread && self.hover && self.osd.is_none() && self.on_history() {
            self.history.unread = false;
        }
        self.unread_dot.set(self.history.unread as u8 as f32);
    }

    fn on_history(&self) -> bool {
        PAGES.get(self.page) == Some(&Page::History)
    }

    pub fn draw_history(&self) {
        let h = &self.history;
        let fonts = &self.gfx.fonts;
        let n = h.entries.len();
        // Beside the title, since the clock has the top right.
        let x = cl() + self.width(TITLE, &fonts.title) + 10.0;
        let style = if n == 0 { Style::Ghost } else { Style::Plain };
        self.pill_button(Hit::History(HistoryHit::Clear), rect(x, 9.0, 54.0, 22.0), None, "Clear", style);

        if n == 0 {
            let (cx, cy) = (cl() + 22.0, 92.0);
            self.ring(cx, cy, 17.0, 1.5, DIM);
            self.icon(Icon::Glyph("\u{EA8F}"), cx, cy, 12.0, GREY);
            self.text("No notifications", &fonts.title, rect(cl() + 52.0, cy - 21.0, 300.0, 22.0), WHITE);
            let hint = "They'll collect here, including any that arrive during Do Not Disturb.";
            self.text(hint, &fonts.small, rect(cl() + 52.0, cy + 2.0, cr() - cl() - 52.0, 16.0), GREY);
            return;
        }

        let right = if h.overflows() { cr() - 9.0 } else { cr() };
        let off = h.offset();
        let now = ticks_now();
        let list = rect(cl(), LIST_TOP, cr() - cl(), LIST_BOTTOM - LIST_TOP);
        unsafe { self.gfx.dc.PushAxisAlignedClip(&list, D2D1_ANTIALIAS_MODE_ALIASED) };
        for (i, e) in h.entries.iter().enumerate() {
            let y = LIST_TOP + i as f32 * ROW_H - off;
            if y + ROW_H <= LIST_TOP || y >= LIST_BOTTOM {
                continue;
            }
            // Rows cut by the clip mid-glide draw, but only whole rows take clicks.
            let whole = y >= LIST_TOP - 0.5 && y + ROW_H <= LIST_BOTTOM + 0.5;
            // Fades down the visible rows, so the newest stands out wherever the list is.
            let k = ((y - LIST_TOP) / (LIST_BOTTOM - LIST_TOP - ROW_H)).clamp(0.0, 1.0);
            self.draw_history_row(e, y, right, whole, 1.0 - (1.0 - OLDEST_ALPHA) * k, now);
        }
        unsafe { self.gfx.dc.PopAxisAlignedClip() };

        if h.overflows() {
            let span = LIST_BOTTOM - LIST_TOP;
            let thumb = (span * ROWS as f32 / n as f32).max(12.0);
            let along = (off / (h.max_scroll() as f32 * ROW_H)).clamp(0.0, 1.0);
            self.fill(rect(cr() - 3.0, LIST_TOP + 2.0, 3.0, span - 4.0), 1.5, FAINT);
            self.fill(rect(cr() - 3.0, LIST_TOP + 2.0 + (span - 4.0 - thumb) * along, 3.0, thumb), 1.5, DIM);
        }
    }

    fn draw_history_row(&self, e: &Entry, y: f32, right: f32, live: bool, fade: f32, now: i64) {
        let fonts = &self.gfx.fonts;
        let t = &e.toast;
        let row = Hit::History(HistoryHit::Row(t.id));
        let remove = Hit::History(HistoryHit::Remove(t.id));
        let reply = Hit::History(HistoryHit::Reply(t.id));
        let can_reply = t.reply.is_some();
        let hot = self.hot(row) || self.hot(remove) || self.hot(reply);
        let a = if hot { 1.0 } else { fade };
        let cy = y + ROW_H / 2.0;
        if hot {
            self.fill(rect(cl() - 4.0, y + 1.0, right - cl() + 4.0, ROW_H - 2.0), 6.0, FAINT);
        }

        let tile = rect(cl(), cy - ICON / 2.0, ICON, ICON);
        match &e.icon {
            Some(brush) => {
                let base = self.canvas.alpha.get();
                self.canvas.alpha.set(base * a);
                self.bitmap_tile(brush, tile, 4.0, notifications::ICON_PX);
                self.canvas.alpha.set(base);
            }
            None => {
                self.fill(tile, 4.5, with_alpha(DIM, a));
                self.icon(Icon::Glyph("\u{EA8F}"), cl() + ICON / 2.0, cy, 5.0, rgba(255, 255, 255, 0.8 * a));
            }
        }

        // Right side: how long ago, or the remove button while the row is under the pointer.
        let mut tr = right;
        if hot {
            let dx = right - 9.0;
            let bg = if self.hot(remove) { rgba(255, 255, 255, 0.16) } else { rgba(255, 255, 255, 0.08) };
            self.circle(dx, cy, 9.0, bg);
            self.icon(Icon::Glyph("\u{E711}"), dx, cy, 4.5, WHITE);
            tr = dx - 14.0;
            if can_reply {
                let rx = dx - 24.0;
                let bg = if self.hot(reply) { rgba(255, 255, 255, 0.16) } else { rgba(255, 255, 255, 0.08) };
                self.circle(rx, cy, 9.0, bg);
                self.icon(Icon::Glyph("\u{E97A}"), rx, cy, 4.5, WHITE);
                tr = rx - 14.0;
            }
        } else {
            let when = ago(t.when, now);
            let w = self.width(&when, &fonts.small);
            self.text_at(&when, &fonts.small, rect(tr - w - 2.0, y, w + 2.0, ROW_H), with_alpha(GREY, a * 0.8), Align::Right);
            tr -= w + 10.0;
        }

        // App, then the title, then as much of the body as fits, on one line.
        let mut x = cl() + ICON + 8.0;
        let app_w = self.width(&t.app, &fonts.small).min(110.0);
        self.text(&t.app, &fonts.small, rect(x, y, app_w, ROW_H), with_alpha(GREY, a * 0.85));
        x += app_w + 8.0;
        let title = if t.title.is_empty() { &t.body } else { &t.title };
        let title_w = self.width(title, &fonts.body).min((tr - x).max(0.0));
        self.text(title, &fonts.body, rect(x, y, title_w, ROW_H), with_alpha(WHITE, a));
        x += title_w + 8.0;
        if !t.title.is_empty() && !t.body.is_empty() && tr - x > 24.0 {
            self.text(&t.body, &fonts.small, rect(x, y, tr - x, ROW_H), with_alpha(GREY, a * 0.85));
        }

        if live {
            if hot {
                self.hit(remove, rect(right - 20.0, y, 20.0, ROW_H));
                let mut end = right - 20.0;
                if can_reply {
                    self.hit(reply, rect(right - 44.0, y, 24.0, ROW_H));
                    end -= 24.0;
                }
                self.hit(row, rect(cl() - 4.0, y, end - cl() + 4.0, ROW_H));
            } else {
                self.hit(row, rect(cl() - 4.0, y, right - cl() + 4.0, ROW_H));
            }
        }
    }

    pub fn history_click(&mut self, h: HistoryHit) {
        match h {
            HistoryHit::Row(id) => {
                if let Some(e) = self.history.remove(id) {
                    let t = &e.toast;
                    notifications::activate(t, t.launch.clone(), t.user_input(None));
                }
            }
            HistoryHit::Remove(id) => {
                self.history.remove(id);
            }
            HistoryHit::Reply(id) => self.reply_from_history(id),
            HistoryHit::Clear => self.history.clear(),
        }
        self.hot = None;
        self.dirty = true;
    }

    /// Mouse wheel over the page at (x, y) in DIPs. True if the list scrolled (so the page
    /// shouldn't change).
    pub fn history_scroll(&mut self, delta: i32, x: f32, y: f32) -> bool {
        let over = (cl()..cr()).contains(&x) && (LIST_TOP..LIST_BOTTOM).contains(&y);
        if !self.history.overflows() || !over {
            self.history.wheel = 0;
            return false;
        }
        self.history.scroll_wheel(delta);
        self.dirty = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::Activation;

    fn toast(id: u32, when: i64) -> Toast {
        Toast {
            id,
            when,
            app: "App".into(),
            aumid: "App".into(),
            title: format!("t{id}"),
            body: String::new(),
            launch: Activation::App(String::new()),
            buttons: Vec::new(),
            activator: None,
            icon: None,
            inputs: Vec::new(),
            reply: None,
            sticky: false,
        }
    }

    #[test]
    fn newest_first_without_repeats_and_capped() {
        let mut h = History::default();
        h.add(toast(1, 100), None);
        h.add(toast(3, 300), None);
        // Read at start-up, older than what's there: goes below.
        h.add(toast(2, 200), None);
        h.add(toast(3, 300), None);
        let ids: Vec<u32> = h.entries.iter().map(|e| e.toast.id).collect();
        assert_eq!(ids, [3, 2, 1]);
        for i in 10..10 + KEEP as u32 {
            h.add(toast(i, i as i64 * 1000), None);
        }
        assert_eq!(h.entries.len(), KEEP);
        assert_eq!(h.entries[0].toast.id, 9 + KEEP as u32);
    }

    #[test]
    fn scroll_stays_in_range_as_rows_go() {
        let mut h = History::default();
        for i in 0..8 {
            h.add(toast(i, i as i64), None);
        }
        h.scroll_wheel(-WHEEL_NOTCH * 10);
        assert_eq!(h.scroll, 8 - ROWS);
        for i in 0..6 {
            h.remove(i);
        }
        assert_eq!(h.scroll, 0);
    }

    #[test]
    fn kept_list_reads_back_as_written() {
        let mut a = toast(7, 70);
        a.icon = Some(vec![9; (notifications::ICON_PX * notifications::ICON_PX * 4) as usize]);
        a.buttons = vec![("Like".into(), Activation::App("like".into())), ("Web".into(), Activation::Protocol("https://x".into())), ("No".into(), Activation::Dismiss)];
        a.activator = Some(GUID::from_u128(0x6d1f3c2a_8b4e_4f7a_9c3d_2e5b7a9f1c40));
        a.inputs = vec![("tb".into(), String::new())];
        a.reply = Some(Reply { input: "tb".into(), placeholder: "Message Ann \u{1F642}".into(), label: "Send".into(), send: Activation::App("send".into()) });
        a.sticky = true;
        let mut b = toast(8, 80);
        // Same app: shares the icon that's written once.
        b.icon = a.icon.clone();
        let mut c = toast(9, 90);
        c.aumid = "Other".into();
        let back = decode(&encode(&[&a, &b, &c])).unwrap();
        assert_eq!(back.len(), 3);
        let x = &back[0];
        assert_eq!((x.id, x.when, x.title.as_str(), x.sticky), (7, 70, "t7", true));
        assert_eq!(x.buttons, a.buttons);
        assert_eq!(x.activator, a.activator);
        assert_eq!(x.reply, a.reply);
        assert_eq!(x.inputs, a.inputs);
        assert_eq!(back[1].icon, a.icon);
        assert_eq!(back[2].icon, None);
        // Damaged or foreign files are ignored, not half-read.
        let mut bad = encode(&[&a]);
        bad.truncate(bad.len() - 3);
        assert!(decode(&bad).is_none());
        assert!(decode(b"nope").is_none());
    }

    #[test]
    fn ago_reads_like_a_clock() {
        let s = 10_000_000;
        assert_eq!(ago(0, 30 * s), "now");
        assert_eq!(ago(0, 5 * 60 * s), "5m");
        assert_eq!(ago(0, 3 * 3600 * s), "3h");
        assert_eq!(ago(0, 2 * 86_400 * s), "2d");
        assert_eq!(ago(10 * s, 0), "now");
    }
}
