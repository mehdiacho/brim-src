//! Letting clicks reach what's under the notch, and the shortcut that hides Brim.
//!
//! The resting notch (idle or live) is click-through: a click on it lands on the window beneath,
//! such as the close button of a window snapped to the left half. Instead of a hover delay, it
//! decides from what is under the pointer:
//! - **Nothing to click there** (the desktop, an empty title bar, a window that says the point is
//!   empty): it opens the moment the pointer arrives.
//! - **Something clickable** (a button, a window's content): it stays click-through, so a slow
//!   approach to that button never pops the notch open. Pushing the pointer against the top edge
//!   of the screen opens it at once, the same as pushing into a hot corner.
//!
//! While the pointer rests on the notch and clicks pass through, the notch turns see-through, so
//! what's beneath shows, and its top edge stays solid with a coloured line: the place to push to.
//!
//! A click that goes through counts as meant for the window beneath, so nothing but an edge push
//! opens the notch until the pointer leaves. A drag that arrives with the button already held
//! makes it solid at once, so files can still be dropped on the shelf.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::{App, Osd};
use crate::util::log;

pub const HOTKEY_ID: i32 = 1;
/// How often, at most, to ask what's under a moving pointer, and how far it must have moved.
const PROBE_EVERY: Duration = Duration::from_millis(50);
const PROBE_MOVE: f32 = 3.0;
/// How long a window gets to say what's under the pointer before it counts as something there.
const PROBE_TIMEOUT_MS: u32 = 40;

#[derive(Default)]
pub struct Reach {
    /// Clicks currently pass through the window.
    through: bool,
    /// A click went through, or the notch was open or put away, during this visit: only an edge
    /// push opens it until the pointer leaves.
    blocked: bool,
    /// The pointer came in with the button held (a drag).
    drag_in: bool,
    was_over: bool,
    /// Last look at what's under the pointer: when, where (DIPs), and whether it was clear.
    probe: Option<(Instant, f32, f32, bool)>,
    stats: ProbeStats,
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
}

impl App {
    /// Called once a frame: decide whether the window takes clicks, and whether the pointer has
    /// come to open the notch.
    pub fn reach_poll(&mut self) {
        let solid = self.hover
            || self.drag_over
            || self.focused
            || self.seek.is_some()
            || self.press.is_some()
            || matches!(self.osd, Some(Osd::Toast | Osd::Prompt | Osd::Update));
        let Some((x, y, over)) = self.cursor() else { return self.set_through(true) };
        // The bell waits to be clicked.
        let solid = solid || (self.bubble.kind == Some(crate::bubble::Kind::Bell) && self.on_bubble(x, y));
        let button = left_button_down();
        let now = Instant::now();
        // See-through only while the pointer rests on the notch and clicks still pass through;
        // the branches that leave it that way say so.
        self.see_through.set(0.0);
        let r = &mut self.reach;
        let entering = over && !r.was_over;
        r.was_over = over;

        if solid {
            // Whatever ends this (the panel closing, a toast going) leaves the pointer resting
            // on the notch, which mustn't open it again by itself.
            (r.blocked, r.drag_in, r.probe) = (true, false, None);
            return self.set_through(false);
        }
        if !over {
            (r.blocked, r.drag_in, r.probe) = (false, false, None);
            return self.set_through(true);
        }
        if entering && button {
            r.drag_in = true;
        }
        if r.drag_in {
            if button {
                // Solid while the button is held, so an OLE drag can find the shelf.
                return self.set_through(false);
            }
            (r.drag_in, r.blocked) = (false, true);
        }
        if button {
            r.blocked = true;
        }
        // The pointer can't go past the top edge, so being there means it was pushed there.
        let edge = y < 0.5;
        if edge && !button {
            return self.open_by_reach();
        }
        if r.blocked {
            self.see_through.set(1.0);
            return self.set_through(true);
        }
        let stale = r.probe.is_none_or(|(t, px, py, _)| {
            now.saturating_duration_since(t) >= PROBE_EVERY && ((x - px).powi(2) + (y - py).powi(2)).sqrt() > PROBE_MOVE
        });
        if stale {
            let t0 = Instant::now();
            let answer = self.clear_beneath();
            let took = t0.elapsed();
            let s = &mut self.reach.stats;
            s.count += 1;
            s.clear += (answer == Some(true)) as u32;
            s.timeouts += answer.is_none() as u32;
            s.total += took;
            s.slowest = s.slowest.max(took);
            self.reach.probe = Some((now, x, y, answer == Some(true)));
        }
        if self.reach.probe.is_some_and(|p| p.3) {
            self.open_by_reach();
        } else {
            self.see_through.set(1.0);
            self.set_through(true);
        }
    }

    fn open_by_reach(&mut self) {
        self.reach.probe = None;
        self.set_through(false);
        self.open_from_rest();
    }

    /// Whether there's nothing to click under the pointer: the desktop, or a window that says the
    /// point is empty or plain title bar. Buttons and content count as something the click may be
    /// meant for. None when the window didn't answer in time, which counts the same.
    ///
    /// Cost: `WindowFromPoint`, `GetAncestor` and `GetClassNameW` are cheap lookups in the window
    /// manager. `WM_NCHITTEST` is a message to the window's own thread, so it takes as long as that
    /// app takes to answer (normally well under a millisecond), at most `PROBE_TIMEOUT_MS`.
    fn clear_beneath(&self) -> Option<bool> {
        unsafe {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_err() {
                return Some(false);
            }
            let at = WindowFromPoint(pt);
            if at.is_invalid() {
                return Some(true);
            }
            let root = GetAncestor(at, GA_ROOT);
            if root == self.hwnd {
                return Some(false);
            }
            let mut class = [0u16; 16];
            let n = GetClassNameW(root, &mut class).max(0) as usize;
            if matches!(String::from_utf16_lossy(&class[..n]).as_str(), "Progman" | "WorkerW") {
                return Some(true);
            }
            let lp = LPARAM((((pt.y as u16) as u32) << 16 | (pt.x as u16) as u32) as isize);
            let mut hit = 0usize;
            let sent = SendMessageTimeoutW(at, WM_NCHITTEST, WPARAM(0), lp, SMTO_ABORTIFHUNG | SMTO_NORMAL, PROBE_TIMEOUT_MS, Some(&mut hit));
            if sent.0 == 0 {
                return None;
            }
            Some(matches!(hit as isize as i32 as u32, HTNOWHERE | HTCAPTION) || matches!(hit as isize as i32, -1 | -2))
        }
    }

    fn set_through(&mut self, on: bool) {
        if self.reach.through == on {
            return;
        }
        self.reach.through = on;
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let t = WS_EX_TRANSPARENT.0 as isize;
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, if on { ex | t } else { ex & !t });
        }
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
}
