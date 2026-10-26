//! Keeping the notch out of the way of what's under it, and the shortcut that hides Brim.
//!
//! The resting notch (idle or live) is click-through: a click on it lands on the window beneath,
//! such as the close button of a window snapped to the left half. Instead of a hover delay, it
//! decides from what is under the pointer:
//! - **Nothing to click there** (the desktop, an empty title bar, a window that says the point is
//!   empty): it opens the moment the pointer arrives.
//! - **Something clickable** (a button, a window's content): it stays click-through, so a slow
//!   approach to that button never pops the notch open. Pushing the pointer against the top edge
//!   of the screen opens it at once, the same as pushing into a hot corner.
//! - **A window's close, maximise, minimise or help button**: the notch steps aside, shrinking to
//!   a thin line along the top so the button can be seen and clicked. It springs back once the
//!   pointer is off the button or away from the notch. This starts a little below the notch, so
//!   it has already stepped aside by the time the pointer reaches the button.
//!
//! With "Open on: Click" the cases are the same, but where the notch would open it lights up and
//! takes clicks instead, and only a click opens it.
//!
//! While the pointer rests on the notch and clicks pass through, the notch turns see-through, so
//! what's beneath shows, and its top edge stays solid with a coloured line: the place to push to.
//! Holding Ctrl by itself does the same to the notch in any state, the open panel included: it
//! turns see-through and lets clicks through until Ctrl is let go.
//!
//! A click that goes through counts as meant for the window beneath, so nothing but an edge push
//! opens the notch until the pointer leaves. A drag that arrives with the button already held
//! makes it solid at once, so files can still be dropped on the shelf.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::{App, Osd};
use crate::settings::OpenOn;
use crate::shape::Outline;
use crate::spring::{Spring, preset};
use crate::util::log;

pub const HOTKEY_ID: i32 = 1;
/// How often, at most, to ask what's under a moving pointer, and how far it must have moved.
const PROBE_EVERY: Duration = Duration::from_millis(50);
const PROBE_MOVE: f32 = 3.0;
/// How long a window gets to say what's under the pointer before it counts as something there.
const PROBE_TIMEOUT_MS: u32 = 40;
/// How far below the notch the pointer starts asking about window buttons under it, DIPs.
const NEAR: f32 = 14.0;
/// How long Ctrl has to be held by itself before the notch turns see-through, so a quick tap or
/// the start of a shortcut doesn't flicker it.
const PEEK_AFTER: Duration = Duration::from_millis(150);

pub struct Reach {
    /// Clicks currently pass through the window.
    through: bool,
    /// A click went through, or the notch was open or put away, during this visit: only an edge
    /// push opens it until the pointer leaves.
    blocked: bool,
    /// The pointer came in with the button held (a drag).
    drag_in: bool,
    was_over: bool,
    /// Open on click: the pointer is on the resting notch where a click opens it, so the window
    /// takes clicks.
    armed: bool,
    /// Last look at what's under the notch: when, where (DIPs), and what was there.
    probe: Option<(Instant, f32, f32, Beneath)>,
    /// When Ctrl went down by itself, and whether the notch was seen through last frame.
    ctrl: Option<Instant>,
    peeking: bool,
    /// 1 while the resting notch is lit up for a click, 1 while it has stepped aside for a window
    /// button, and 1 while its top edge shows the place to push to.
    pub lit: Spring,
    aside: Spring,
    pub cue: Spring,
    stats: ProbeStats,
}

impl Default for Reach {
    fn default() -> Self {
        Self {
            through: false,
            blocked: false,
            drag_in: false,
            was_over: false,
            armed: false,
            probe: None,
            ctrl: None,
            peeking: false,
            lit: Spring::new(0.0, preset::FAST),
            aside: Spring::new(0.0, preset::FAST),
            cue: Spring::new(0.0, preset::FAST),
            stats: ProbeStats::default(),
        }
    }
}

/// What a window says is under a point.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Beneath {
    /// Nothing to click: the desktop, an empty title bar, a point the window says is empty.
    Clear,
    /// A window's close, maximise, minimise or help button.
    Button,
    /// Anything else that may take the click: other buttons, a window's content.
    Something,
    /// The window didn't answer in time, which counts as something there.
    Silent,
}

impl Beneath {
    /// What a `WM_NCHITTEST` answer means.
    pub fn from_hit(hit: i32) -> Self {
        let is = |codes: &[u32]| codes.iter().any(|&c| c as i32 == hit);
        if hit == -1 || hit == -2 || is(&[HTNOWHERE, HTCAPTION]) {
            // HTTRANSPARENT and HTERROR count as nothing there too.
            Beneath::Clear
        } else if is(&[HTMINBUTTON, HTMAXBUTTON, HTCLOSE, HTHELP]) {
            Beneath::Button
        } else {
            Beneath::Something
        }
    }
}

/// How the notch should look this frame.
#[derive(Default)]
struct Look {
    see: bool,
    lit: bool,
    aside: bool,
    peek: bool,
}

/// What the probes cost since the last report: how many, how many found it clear, total and
/// slowest time, and how many windows didn't answer in time.
#[derive(Default)]
struct ProbeStats {
    count: u32,
    clear: u32,
    total: Duration,
    slowest: Duration,
    timeouts: u32,
}

impl Reach {
    /// The probe costs since the last call, for the log (empty when there were none).
    pub fn take_stats(&mut self) -> String {
        let s = std::mem::take(&mut self.stats);
        if s.count == 0 {
            return String::new();
        }
        let avg = s.total.as_micros() / s.count as u128;
        format!(
            " · probes {} ({} clear, {} no answer) avg {avg} µs, slowest {} µs",
            s.count,
            s.clear,
            s.timeouts,
            s.slowest.as_micros()
        )
    }

    /// How far the notch has stepped aside, 0 to 1.
    pub fn aside(&self) -> f32 {
        self.aside.x.clamp(0.0, 1.0)
    }

    pub fn springs(&mut self) -> [&mut Spring; 3] {
        [&mut self.lit, &mut self.aside, &mut self.cue]
    }

    /// The resting notch is lit and waiting for a click to open it.
    pub fn armed(&self) -> bool {
        self.armed
    }
}

/// Whether (x, y) is on the notch at `o` or just below it, where a window button under the notch
/// is about to be reached.
pub fn near(o: &Outline, x: f32, y: f32) -> bool {
    o.contains(x, y) || (x >= o.x && x <= o.x + o.w && y >= 0.0 && y <= o.h + NEAR)
}

/// The point to ask about for a pointer at (x, y): the pointer itself on the notch, or the point
/// straight above it inside the notch when it's just below.
pub fn probe_point(o: &Outline, x: f32, y: f32) -> (f32, f32) {
    (x.clamp(o.x + 1.0, (o.x + o.w - 1.0).max(o.x + 1.0)), y.clamp(1.0, (o.h - 2.0).max(1.0)))
}

impl App {
    /// Called once a frame: decide whether the window takes clicks, how the notch looks, and
    /// whether the pointer has come to open it.
    pub fn reach_poll(&mut self) {
        let look = self.reach_step();
        self.see_through.set(look.see as u8 as f32);
        // In move mode the notch is lit, with the coloured line along its top edge.
        let moving = self.mover.on;
        let r = &mut self.reach;
        r.lit.set((look.lit || moving) as u8 as f32);
        r.aside.set(look.aside as u8 as f32);
        r.cue.set((moving || (look.see && !look.aside && !look.peek)) as u8 as f32);
    }

    fn reach_step(&mut self) -> Look {
        // A gesture holding the button: never see through it.
        let gesture = self.drag_over || self.seek.is_some() || self.press.is_some() || self.mover.busy();
        let solid = self.hover || gesture || self.mover.on || self.focused || matches!(self.osd, Some(Osd::Toast | Osd::Prompt | Osd::Update));
        let (Some((cx, cy, over)), Some((wx, wy))) = (self.cursor(), self.cursor_window()) else {
            self.set_through(true);
            return Look::default();
        };
        // The hover area and the edge push are in the edge frame; the bubble is in the content.
        let (x, y) = self.edge().to_frame(wx, wy);
        let (pushed, island) = (self.pushed(x, y), self.settings.notch_edge.island());
        // The bell waits to be clicked.
        let solid = solid || (self.bubble.kind == Some(crate::bubble::Kind::Bell) && self.on_bubble(cx, cy));
        let button = left_button_down();
        let now = Instant::now();
        // A click while seeing through goes through too; a press that came first is a gesture.
        let peek = self.peek_held(now) && over && !gesture && !self.mover.on && (!button || self.reach.peeking);
        self.reach.peeking = peek;
        let click = self.settings.open_on == OpenOn::Click;
        let fp = self.footprint();
        let r = &mut self.reach;
        let entering = over && !r.was_over;
        r.was_over = over;
        let armed = std::mem::take(&mut r.armed);

        if peek {
            // Whatever the notch shows, look and click through it until Ctrl is let go. The
            // pointer resting on it afterwards mustn't open it by itself.
            (r.blocked, r.probe) = (true, None);
            self.set_through(true);
            return Look { see: true, peek: true, ..Look::default() };
        }
        if solid {
            // Whatever ends this (the panel closing, a toast going) leaves the pointer resting
            // on the notch, which mustn't open it again by itself.
            (r.blocked, r.drag_in, r.probe) = (true, false, None);
            self.set_through(false);
            return Look::default();
        }
        // An island's edge push is beside it, off the notch.
        if island && pushed && !button {
            return self.reached(click);
        }
        if !near(&fp, x, y) {
            (r.blocked, r.drag_in, r.probe) = (false, false, None);
            self.set_through(true);
            return Look::default();
        }
        if entering && button {
            r.drag_in = true;
        }
        if !over {
            r.drag_in = false;
        }
        if r.drag_in {
            if button {
                // Solid while the button is held, so an OLE drag can find the shelf.
                self.set_through(false);
                return Look::default();
            }
            (r.drag_in, r.blocked) = (false, true);
        }
        if armed && over && button {
            // The click is on its way to Brim, which opens the notch.
            r.armed = true;
            self.set_through(false);
            return Look { lit: true, ..Look::default() };
        }
        if button {
            r.blocked = true;
        }
        let (px, py) = probe_point(&fp, x, y);
        let stale = r.probe.is_none_or(|(t, qx, qy, _)| {
            now.saturating_duration_since(t) >= PROBE_EVERY && ((px - qx).powi(2) + (py - qy).powi(2)).sqrt() > PROBE_MOVE
        });
        if stale {
            let t0 = Instant::now();
            let answer = self.beneath(px, py);
            let took = t0.elapsed();
            let s = &mut self.reach.stats;
            s.count += 1;
            s.clear += (answer == Beneath::Clear) as u32;
            s.timeouts += (answer == Beneath::Silent) as u32;
            s.total += took;
            s.slowest = s.slowest.max(took);
            self.reach.probe = Some((now, px, py, answer));
        }
        let beneath = self.reach.probe.map_or(Beneath::Silent, |p| p.3);
        if beneath == Beneath::Button {
            // Out of the way of the window's button, edge push included: the button may well be
            // at the very top of the screen.
            self.set_through(true);
            return Look { aside: true, see: over, ..Look::default() };
        }
        if !over {
            self.set_through(true);
            return Look::default();
        }
        // The pointer can't go past the screen's edge, so being there (the last pixel, on the right
        // and bottom) means it was pushed there.
        if (pushed && !button) || (!self.reach.blocked && beneath == Beneath::Clear) {
            return self.reached(click);
        }
        self.set_through(true);
        Look { see: true, ..Look::default() }
    }

    /// The pointer has come to open the notch: it opens, or with open on click, it lights up and
    /// waits for the click.
    fn reached(&mut self, click: bool) -> Look {
        self.set_through(false);
        if click {
            self.reach.armed = true;
            return Look { lit: true, ..Look::default() };
        }
        self.reach.probe = None;
        self.open_from_rest();
        Look::default()
    }

    /// Ctrl has been held by itself for a moment, with seeing through turned on.
    fn peek_held(&mut self, now: Instant) -> bool {
        // The key-up can be lost (a secure desktop took the keyboard), so ask the key itself too.
        let held = self.settings.peek && crate::hooks::ctrl_alone() && unsafe { GetAsyncKeyState(VK_CONTROL.0 as i32) } < 0;
        if !held {
            self.reach.ctrl = None;
            return false;
        }
        now.saturating_duration_since(*self.reach.ctrl.get_or_insert(now)) >= PEEK_AFTER
    }

    /// What's under the edge-frame point (x, y), DIPs.
    ///
    /// Cost: `WindowFromPoint`, `GetAncestor` and `GetClassNameW` are cheap lookups in the window
    /// manager. `WM_NCHITTEST` is a message to the window's own thread, so it takes as long as that
    /// app takes to answer (normally well under a millisecond), at most `PROBE_TIMEOUT_MS`.
    fn beneath(&self, x: f32, y: f32) -> Beneath {
        let (wx, wy) = self.edge().from_frame(x, y);
        let pt = self.screen_point(wx, wy);
        unsafe {
            // Lit for a click, Brim takes clicks and would find itself: look past it for the
            // moment it takes to ask.
            let solid = !self.reach.through;
            if solid {
                style_through(self.hwnd, true);
            }
            let at = WindowFromPoint(pt);
            if solid {
                style_through(self.hwnd, false);
            }
            if at.is_invalid() {
                return Beneath::Clear;
            }
            let root = GetAncestor(at, GA_ROOT);
            if root == self.hwnd {
                return Beneath::Something;
            }
            let mut class = [0u16; 16];
            let n = GetClassNameW(root, &mut class).max(0) as usize;
            if matches!(String::from_utf16_lossy(&class[..n]).as_str(), "Progman" | "WorkerW") {
                return Beneath::Clear;
            }
            let lp = LPARAM((((pt.y as u16) as u32) << 16 | (pt.x as u16) as u32) as isize);
            let mut hit = 0usize;
            let sent = SendMessageTimeoutW(at, WM_NCHITTEST, WPARAM(0), lp, SMTO_ABORTIFHUNG | SMTO_NORMAL, PROBE_TIMEOUT_MS, Some(&mut hit));
            if sent.0 == 0 {
                return Beneath::Silent;
            }
            Beneath::from_hit(hit as isize as i32)
        }
    }

    fn set_through(&mut self, on: bool) {
        if self.reach.through == on {
            return;
        }
        self.reach.through = on;
        style_through(self.hwnd, on);
    }

    /// A dismissed toast or prompt shouldn't open the panel under the pointer that dismissed it.
    pub fn reach_block(&mut self) {
        self.reach.blocked = true;
    }

    /// Show or hide Brim (the shortcut and the tray menu item).
    pub fn toggle_hidden(&mut self) {
        self.user_hidden = !self.user_hidden;
        if self.user_hidden {
            self.hover = false;
            self.hot = None;
            self.retarget();
        }
        self.apply_visibility();
        self.sync_banners();
    }

    pub fn register_hotkey(&self) {
        let Some((mods, vk)) = parse_hotkey(&self.settings.hotkey) else {
            log(format!("hotkey: can't read {:?}", self.settings.hotkey));
            return;
        };
        if let Err(e) = unsafe { RegisterHotKey(Some(self.hwnd), HOTKEY_ID, mods | MOD_NOREPEAT, vk) } {
            log(format!("hotkey: {} is taken ({e})", self.settings.hotkey));
        }
    }
}

/// The primary button, which is the right one when the buttons are swapped.
fn left_button_down() -> bool {
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let vk = if swapped { VK_RBUTTON } else { VK_LBUTTON };
    unsafe { GetAsyncKeyState(vk.0 as i32) < 0 }
}

/// Make the window let clicks through, or take them again.
fn style_through(hwnd: HWND, on: bool) {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let t = WS_EX_TRANSPARENT.0 as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, if on { ex | t } else { ex & !t });
    }
}

/// "Ctrl+Alt+B", "Win+Shift+F9" and the like: at least one modifier and one key.
pub fn parse_hotkey(s: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut mods = HOT_KEY_MODIFIERS(0);
    let mut key = None;
    for part in s.split('+').map(|p| p.trim().to_ascii_lowercase()) {
        match part.as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            "win" => mods |= MOD_WIN,
            "space" => key = Some(VK_SPACE.0 as u32),
            p if p.len() == 1 && p.chars().all(|c| c.is_ascii_alphanumeric()) => {
                key = Some(p.to_ascii_uppercase().as_bytes()[0] as u32);
            }
            p if p.starts_with('f') => {
                let n: u32 = p[1..].parse().ok().filter(|n| (1..=24).contains(n))?;
                key = Some(VK_F1.0 as u32 + n - 1);
            }
            _ => return None,
        }
    }
    if mods.0 == 0 { None } else { key.map(|k| (mods, k)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys_parse() {
        assert_eq!(parse_hotkey("Ctrl+Alt+B"), Some((MOD_CONTROL | MOD_ALT, b'B' as u32)));
        assert_eq!(parse_hotkey(" win + shift + f9 "), Some((MOD_WIN | MOD_SHIFT, VK_F9.0 as u32)));
        assert_eq!(parse_hotkey("Ctrl+Space"), Some((MOD_CONTROL, VK_SPACE.0 as u32)));
        assert_eq!(parse_hotkey("B"), None);
        assert_eq!(parse_hotkey("Ctrl+F25"), None);
        assert_eq!(parse_hotkey("Ctrl+Alt"), None);
        assert_eq!(parse_hotkey("Hyper+B"), None);
    }

    #[test]
    fn hit_tests_sort_into_what_is_beneath() {
        let b = |h: u32| Beneath::from_hit(h as i32);
        assert_eq!([b(HTNOWHERE), b(HTCAPTION), Beneath::from_hit(-1), Beneath::from_hit(-2)], [Beneath::Clear; 4]);
        assert_eq!([b(HTCLOSE), b(HTMAXBUTTON), b(HTMINBUTTON), b(HTHELP)], [Beneath::Button; 4]);
        assert_eq!([b(HTCLIENT), b(HTSYSMENU), b(HTTOP), b(HTVSCROLL)], [Beneath::Something; 4]);
    }

    #[test]
    fn window_buttons_are_asked_about_from_just_below() {
        let o = Outline { x: 220.0, w: 200.0, h: 26.0, rx: 13.0, ry: 13.0, e: 0.0, y: 0.0, top: 0.0, sq: (0.0, 0.0) };
        // On it, and a little below it, but not beside it nor far below.
        assert!(near(&o, 320.0, 10.0) && near(&o, 230.0, 26.0 + NEAR));
        assert!(!near(&o, 219.0, 10.0) && !near(&o, 421.0, 10.0) && !near(&o, 320.0, 27.0 + NEAR));
        // Below it, the point asked about is straight above, inside the notch.
        assert_eq!(probe_point(&o, 300.0, 35.0), (300.0, 24.0));
        assert_eq!(probe_point(&o, 300.0, 10.0), (300.0, 10.0));
        assert_eq!(probe_point(&o, 300.0, 0.0), (300.0, 1.0));
    }
}
