//! Moving the notch along the top edge of the screen.
//!
//! Triple-click an empty spot on the open panel and hold the third press for about two seconds,
//! or pick "Move the notch" in the tray menu. The notch closes and lights up; drag it left or
//! right and let go where it should stay. Near the middle it snaps to the middle. A click without
//! a drag, or a few seconds untouched, leaves it where it is.
//!
//! The spot is kept as a fraction of the screen's width from its middle, so it stays in the same
//! place across resolution and scale changes. The open panel always fits on the screen.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::App;
use crate::draw::CX;

/// How long the third press of the triple click is held before move mode starts.
const HOLD: Duration = Duration::from_millis(2000);
/// How far the pointer may wander between the clicks, and during the hold, DIPs.
const WANDER: f32 = 8.0;
/// Move mode ends by itself after this long untouched.
const IDLE: Duration = Duration::from_secs(8);
/// Within this many DIPs of the middle, the notch snaps to the middle.
const SNAP: f32 = 14.0;
/// Room kept between the open panel and the screen's side, DIPs.
const MARGIN: f32 = 8.0;
/// How often the hold and the idle time are checked, ms.
pub const CHECK_MS: u32 = 100;

#[derive(Default)]
pub struct Mover {
    /// Move mode is on: the notch is lit and a drag moves it.
    pub on: bool,
    /// While dragging: where the pointer holds the window, pixels from its left edge, and whether
    /// it has moved yet.
    grab: Option<(i32, bool)>,
    /// The last presses on empty spots, for the triple click: when, and where (DIPs).
    clicks: Vec<(Instant, f32, f32)>,
    /// The third press is being held: since when, and where.
    hold: Option<(Instant, f32, f32)>,
    /// When move mode was last touched.
    touched: Option<Instant>,
}

impl Mover {
    /// A drag is moving the notch, or the third press is being held: these take the pointer.
    pub fn busy(&self) -> bool {
        self.grab.is_some() || self.hold.is_some()
    }

    /// Whether the check timer is still needed.
    fn ticking(&self) -> bool {
        self.on || self.hold.is_some()
    }
}

/// The primary monitor's rectangle in pixels and its scale.
pub fn primary_monitor() -> (RECT, f32) {
    unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (mi.rcMonitor, dx as f32 / 96.0)
    }
}

/// The notch's centre in screen pixels for `frac` of the screen's width from its middle: kept
/// where the open panel (and a bubble `extra` DIPs to its right) fits, and snapped to the middle
/// when close to it.
pub fn centre(mon: &RECT, scale: f32, extra: f32, frac: f32) -> i32 {
    let mw = (mon.right - mon.left) as f32;
    let mid = mon.left as f32 + mw / 2.0;
    let half = ((crate::draw::panel_w() + crate::sheet::EXTRA) / 2.0 + MARGIN) * scale;
    let lo = mon.left as f32 + half;
    let hi = (mon.right as f32 - half - extra * scale).max(lo);
    let x = (mid + frac * mw).clamp(lo, hi);
    let x = if (x - mid).abs() < SNAP * scale && (lo..=hi).contains(&mid) { mid } else { x };
    x.round() as i32
}

/// The fraction of the screen's width from its middle for a notch centred at `x` pixels.
fn fraction(mon: &RECT, x: i32) -> f32 {
    let mw = (mon.right - mon.left).max(1) as f32;
    ((x - mon.left) as f32 - mw / 2.0) / mw
}

impl App {
    /// Start move mode: the panel closes and the notch lights up, waiting to be dragged.
    pub fn start_moving(&mut self) {
        let m = &mut self.mover;
        m.on = true;
        m.hold = None;
        m.clicks.clear();
        m.touched = Some(Instant::now());
        self.hover = false;
        self.hot = None;
        self.press = None;
        self.seek = None;
        self.retarget();
        self.check_moving();
        crate::util::log("move mode on");
    }

    /// Leave move mode, keeping the notch where it is.
    pub fn stop_moving(&mut self) {
        let m = &mut self.mover;
        let moved = m.grab.take().is_some_and(|g| g.1);
        if !m.on {
            return;
        }
        m.on = false;
        m.touched = None;
        if moved {
            self.settings.save();
        }
        crate::util::log(format!("move mode off, notch_x {:.4}", self.settings.notch_x));
        self.collapse_check();
    }

    /// A press on the window. True if move mode took it.
    pub fn move_press(&mut self, x: f32, y: f32, empty: bool) -> bool {
        let now = Instant::now();
        if self.mover.on {
            self.mover.grab = Some(((x * self.gfx.scale).round() as i32, false));
            self.mover.touched = Some(now);
            unsafe {
                SetCapture(self.hwnd);
            }
            return true;
        }
        let m = &mut self.mover;
        if !empty {
            m.clicks.clear();
            return false;
        }
        let gap = Duration::from_millis(unsafe { GetDoubleClickTime() } as u64);
        m.clicks.retain(|&(t, cx, cy)| now.saturating_duration_since(t) <= gap * 2 && (cx - x).abs() <= WANDER && (cy - y).abs() <= WANDER);
        m.clicks.push((now, x, y));
        if m.clicks.len() < 3 {
            return false;
        }
        m.clicks.clear();
        m.hold = Some((now, x, y));
        unsafe {
            SetCapture(self.hwnd);
        }
        self.check_moving();
        true
    }

    /// The pointer moved with the button held. True if move mode took it.
    pub fn move_drag(&mut self, x: f32, y: f32) -> bool {
        if let Some((_, hx, hy)) = self.mover.hold {
            if (x - hx).abs() > WANDER || (y - hy).abs() > WANDER {
                self.mover.hold = None;
            }
            return true;
        }
        let Some((grab, _)) = self.mover.grab else { return false };
        // The point under the pointer stays under it: the window's left edge follows.
        let s = self.gfx.scale;
        let screen = self.window_left() + (x * s).round() as i32;
        let (mon, scale) = primary_monitor();
        let want = screen - grab + (CX * s).round() as i32;
        let c = centre(&mon, scale, self.settings.extra_width(), fraction(&mon, want));
        self.settings.notch_x = fraction(&mon, c);
        self.mover.grab = Some((grab, true));
        self.mover.touched = Some(Instant::now());
        let left = c - (CX * s).round() as i32;
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, left, mon.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        true
    }

    /// The button came up. True if move mode took it.
    pub fn move_release(&mut self) -> bool {
        if self.mover.hold.take().is_some() {
            return true;
        }
        if self.mover.grab.is_none() {
            return false;
        }
        self.stop_moving();
        true
    }

    /// The press was taken away (capture lost): a held triple click is dropped, a drag ends.
    pub fn move_lost(&mut self) {
        self.mover.hold = None;
        if self.mover.grab.is_some() {
            self.stop_moving();
        }
    }

    /// Every `CHECK_MS`: start move mode once the third press has been held long enough, and
    /// leave it after a while untouched.
    pub fn move_tick(&mut self) {
        let now = Instant::now();
        if let Some((t, x, _)) = self.mover.hold
            && now.saturating_duration_since(t) >= HOLD
        {
            self.start_moving();
            // The press is still held, so the drag can start right away.
            self.mover.grab = Some(((x * self.gfx.scale).round() as i32, false));
        }
        let m = &self.mover;
        if m.on && m.grab.is_none() && m.touched.is_some_and(|t| now.saturating_duration_since(t) >= IDLE) {
            self.stop_moving();
        }
        self.check_moving();
    }

    /// Keep the check timer running while it's needed.
    fn check_moving(&mut self) {
        unsafe {
            if self.mover.ticking() {
                SetTimer(Some(self.hwnd), crate::app::T_MOVE, CHECK_MS, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), crate::app::T_MOVE);
            }
        }
    }

    fn window_left(&self) -> i32 {
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut wr);
        }
        wr.left
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centre_snaps_and_fits() {
        let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        // Close to the middle snaps to it; further out stays put.
        assert_eq!(centre(&mon, 1.0, 0.0, 0.005), 960);
        assert_eq!(centre(&mon, 1.0, 0.0, 0.1), 1152);
        // At the sides the open panel still fits, with the bubble's room on the right.
        let half = ((crate::draw::panel_w() + crate::sheet::EXTRA) / 2.0 + MARGIN).round() as i32;
        assert_eq!(centre(&mon, 1.0, 0.0, -0.5), half);
        assert_eq!(centre(&mon, 1.0, 110.0, 0.5), 1920 - half - 110);
        // A saved spot comes back where it was.
        assert!((fraction(&mon, centre(&mon, 1.0, 0.0, 0.2)) - 0.2).abs() < 0.001);
    }
}
