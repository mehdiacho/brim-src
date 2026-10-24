//! Letting clicks reach what's under the notch, and the shortcut that hides Brim.
//!
//! The resting notch (idle or live) is click-through: a click on it lands on the window beneath,
//! such as the close button of a window snapped to the left half. It only turns solid and opens
//! once the pointer has rested on it for a moment, the same hover delay other notch apps offer.
//! A click during that wait counts as meant for the window beneath, so the notch stays out of the
//! way until the button comes up again. A drag that arrives with the button already held makes it
//! solid at once, so files can still be dropped on the shelf.

use std::time::{Duration, Instant};

use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::{App, Osd};
use crate::util::log;

/// Extra wait after a click-through before the notch will open, so it doesn't pop up the moment
/// the button comes up.
const AFTER_CLICK: Duration = Duration::from_millis(400);
pub const HOTKEY_ID: i32 = 1;

#[derive(Default)]
pub struct Reach {
    /// Clicks currently pass through the window.
    through: bool,
    /// When the pointer started resting on the notch, if it's still waiting to open.
    since: Option<Instant>,
    /// A click went through during this visit; nothing opens until the button is up.
    blocked: bool,
    /// The pointer came in with the button held (a drag).
    drag_in: bool,
    was_over: bool,
}

impl App {
    /// Called once a frame: decide whether the window takes clicks, and open the notch once the
    /// pointer has rested on it long enough.
    pub fn reach_poll(&mut self) {
        let solid = self.hover
            || self.drag_over
            || self.focused
            || self.seek.is_some()
            || self.press.is_some()
            || matches!(self.osd, Some(Osd::Toast | Osd::Prompt | Osd::Update));
        let over = self.cursor().is_some_and(|c| c.2);
        let button = left_button_down();
        let now = Instant::now();
        let delay = Duration::from_millis(self.settings.hover_delay as u64);
        let r = &mut self.reach;
        let entering = over && !r.was_over;
        r.was_over = over;

        if solid {
            (r.since, r.blocked, r.drag_in) = (None, false, false);
            return self.set_through(false);
        }
        if !over {
            (r.since, r.blocked, r.drag_in) = (None, false, false);
            return self.set_through(true);
        }
        if entering {
            if button {
                r.drag_in = true;
            } else {
                r.since = Some(now);
            }
        }
        if r.drag_in {
            if button {
                // Solid while the button is held, so an OLE drag can find the shelf.
                return self.set_through(false);
            }
            (r.drag_in, r.since) = (false, Some(now));
        }
        if button && !r.blocked {
            (r.blocked, r.since) = (true, None);
        }
        if r.blocked {
            if !button {
                (r.blocked, r.since) = (false, Some(now + AFTER_CLICK));
            }
            return self.set_through(true);
        }
        match r.since {
            Some(t) if now.saturating_duration_since(t) >= delay => {
                r.since = None;
                self.set_through(false);
                self.open_from_rest();
            }
            _ => self.set_through(true),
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
