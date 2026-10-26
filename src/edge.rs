//! Moving the notch to anywhere along an edge of the screen.
//!
//! Triple-click an empty spot on the open panel and hold the third press for about two seconds,
//! or pick "Move the notch" in the tray menu. The notch closes and lights up; drag it along the
//! edge, or towards another edge, and let go where it should stay. Near the middle of an edge it
//! snaps to the middle. A click without a drag, or a few seconds untouched, leaves it where it is.
//!
//! The notch faces the edge it's on: its flat side lies on the edge and it hangs into the
//! screen. On the left and right edges the whole notch turns a quarter turn, what it shows
//! included, so it reads sideways like a book's spine. On the bottom edge only its outline turns
//! over, so what it shows stays the right way up.
//!
//! Everything is laid out as if on the top edge, and turned into place when drawn. Two frames
//! matter:
//! - The edge frame: x along the edge and y away from it, so the outline is the same on every
//!   edge. The window region, the hover area and the pointer's reach work in it.
//! - The content frame, where what the notch shows is drawn and its buttons are hit. It is the
//!   edge frame, except on the bottom edge, where y runs down from the notch's free side.
//!
//! Dragged into a corner, it comes off the edges and becomes a floating island: rounded all
//! round, a little way in from both sides, upright, and growing out of its corner when it opens.
//! Pushing the pointer against the screen's edge beside it opens it, as on an edge.
//!
//! The spot is kept as the edge and a fraction of that edge's length from its middle, so it stays
//! in the same place across resolution and scale changes. The open panel always fits on the
//! screen. Bubbles beside the notch only go with the top edge; elsewhere notifications and the
//! timer show in the notch.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Matrix3x2;

use crate::app::{App, WIN_H, WIN_W};
use crate::draw::CX;
use crate::shape::Outline;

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
/// How much nearer another edge must be before a drag moves the notch over to it, DIPs.
const SWITCH: f32 = 24.0;
/// How often the hold and the idle time are checked, ms.
pub const CHECK_MS: u32 = 100;
/// How far the island floats in from the screen's sides, DIPs.
pub const GAP: f32 = 10.0;
/// Within this many DIPs of both sides of a corner, a drag makes the notch an island there.
const CORNER: f32 = 96.0;

/// Where on the screen the notch is: on one of its edges, or floating in one of its corners.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Edge {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Edge {
    pub const ALL: [Edge; 8] = [Self::Top, Self::Bottom, Self::Left, Self::Right, Self::TopLeft, Self::TopRight, Self::BottomLeft, Self::BottomRight];

    pub fn parse(s: &str) -> Self {
        Self::ALL.into_iter().find(|e| e.key() == s).unwrap_or_default()
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::Left => "left",
            Self::Right => "right",
            Self::TopLeft => "top_left",
            Self::TopRight => "top_right",
            Self::BottomLeft => "bottom_left",
            Self::BottomRight => "bottom_right",
        }
    }

    /// The left and right edges, where the notch is turned a quarter turn.
    pub fn side(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// A corner, where the notch floats as an island.
    pub fn island(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopRight | Self::BottomLeft | Self::BottomRight)
    }

    /// The edge whose frame this uses: an island is laid out like the notch on the top or bottom
    /// edge it's nearest.
    pub fn base(self) -> Self {
        match self {
            Self::TopLeft | Self::TopRight => Self::Top,
            Self::BottomLeft | Self::BottomRight => Self::Bottom,
            e => e,
        }
    }

    /// Where the outline's left side sits in the window for width `w`, DIPs: in the middle, or
    /// against the corner's side for an island, so it grows out of the corner.
    pub fn outline_x(self, w: f32) -> f32 {
        match self {
            Self::TopLeft | Self::BottomLeft => 0.0,
            Self::TopRight | Self::BottomRight => WIN_W - w,
            _ => (WIN_W - w) / 2.0,
        }
    }

    /// From the edge frame to the window, DIPs.
    pub fn matrix(self) -> Matrix3x2 {
        let m = |m11, m12, m21, m22, m31, m32| Matrix3x2 { M11: m11, M12: m12, M21: m21, M22: m22, M31: m31, M32: m32 };
        match self.base() {
            Self::Bottom => m(1.0, 0.0, 0.0, -1.0, 0.0, WIN_H),
            Self::Left => m(0.0, -1.0, 1.0, 0.0, 0.0, WIN_W),
            Self::Right => m(0.0, 1.0, -1.0, 0.0, WIN_H, 0.0),
            _ => Matrix3x2::identity(),
        }
    }

    /// A window point (DIPs) in the edge frame.
    pub fn to_frame(self, x: f32, y: f32) -> (f32, f32) {
        match self.base() {
            Self::Bottom => (x, WIN_H - y),
            Self::Left => (WIN_W - y, x),
            Self::Right => (y, WIN_H - x),
            _ => (x, y),
        }
    }

    /// An edge-frame point in the window, DIPs.
    pub fn from_frame(self, a: f32, d: f32) -> (f32, f32) {
        match self.base() {
            Self::Bottom => (a, WIN_H - d),
            Self::Left => (d, WIN_W - a),
            Self::Right => (WIN_H - d, a),
            _ => (a, d),
        }
    }

    /// An edge-frame rectangle (left, top, right, bottom) in window pixels, at scale `s`.
    pub fn rect_px(self, (l, t, r, b): (i32, i32, i32, i32), s: f32) -> (i32, i32, i32, i32) {
        let (w, h) = ((WIN_W * s).round() as i32, (WIN_H * s).round() as i32);
        match self.base() {
            Self::Bottom => (l, h - b, r, h - t),
            Self::Left => (t, w - r, b, w - l),
            Self::Right => (h - b, l, h - t, r),
            _ => (l, t, r, b),
        }
    }

    /// Where along the edge a screen point is, pixels.
    fn along(self, p: POINT) -> i32 {
        if self.side() { p.y } else { p.x }
    }
}

#[derive(Default)]
pub struct Mover {
    /// Move mode is on: the notch is lit and a drag moves it.
    pub on: bool,
    /// While dragging: how far the notch's centre is along the edge from the pointer, pixels, and
    /// whether it has moved yet.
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

/// The primary monitor's rectangle and its work area (without the taskbar) in pixels, and its
/// scale.
pub fn primary_monitor() -> (RECT, RECT, f32) {
    unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (mi.rcMonitor, mi.rcWork, dx as f32 / 96.0)
    }
}

/// The rectangle the notch sits on the edge of: the whole screen at the top, as before, and the
/// work area elsewhere (corners included), so it sits beside the taskbar rather than over it.
fn area(edge: Edge, mon: &RECT, work: &RECT) -> RECT {
    if edge == Edge::Top { *mon } else { *work }
}

/// The ends of `edge` of `r`, pixels.
fn ends(edge: Edge, r: &RECT) -> (i32, i32) {
    if edge.side() { (r.top, r.bottom) } else { (r.left, r.right) }
}

/// The notch's centre along an edge running from `lo` to `hi` pixels, for `frac` of its length
/// from its middle: kept where the open panel (and a bubble `extra` DIPs to its right) fits, and
/// snapped to the middle when close to it.
pub fn centre(lo: i32, hi: i32, scale: f32, extra: f32, frac: f32) -> i32 {
    let len = (hi - lo) as f32;
    let mid = lo as f32 + len / 2.0;
    let half = ((crate::draw::panel_w() + crate::sheet::EXTRA) / 2.0 + MARGIN) * scale;
    let a = lo as f32 + half;
    let b = (hi as f32 - half - extra * scale).max(a);
    let x = (mid + frac * len).clamp(a, b);
    let x = if (x - mid).abs() < SNAP * scale && (a..=b).contains(&mid) { mid } else { x };
    x.round() as i32
}

/// The fraction of an edge's length from its middle for a notch centred at `x` pixels.
fn fraction(lo: i32, hi: i32, x: i32) -> f32 {
    let len = (hi - lo).max(1) as f32;
    ((x - lo) as f32 - len / 2.0) / len
}

/// The corner of `r` the point `p` is within `reach` pixels of both sides of, if any.
fn corner_at(p: POINT, r: &RECT, reach: i32) -> Option<Edge> {
    let (left, top) = (p.x - r.left < r.right - p.x, p.y - r.top < r.bottom - p.y);
    let dx = if left { p.x - r.left } else { r.right - p.x };
    let dy = if top { p.y - r.top } else { r.bottom - p.y };
    (dx < reach && dy < reach).then_some(match (top, left) {
        (true, true) => Edge::TopLeft,
        (true, false) => Edge::TopRight,
        (false, true) => Edge::BottomLeft,
        (false, false) => Edge::BottomRight,
    })
}

/// Window rectangle in pixels and the scale: on `edge`, with the notch's centre `frac` of the
/// edge's length from its middle. On the top edge it reaches `extra` DIPs further right (room for
/// the Split bubble).
pub fn placement(edge: Edge, frac: f32, extra: f32) -> (i32, i32, i32, i32, f32) {
    let (mon, work, s) = primary_monitor();
    let r = area(edge, &mon, &work);
    let extra = if edge == Edge::Top { extra } else { 0.0 };
    let (lo, hi) = ends(edge, &r);
    let c = centre(lo, hi, s, extra, frac);
    let (w, h) = ((WIN_W * s).round() as i32, (WIN_H * s).round() as i32);
    let start = c - (CX * s).round() as i32;
    let g = (GAP * s).round() as i32;
    match edge {
        Edge::Top => (start, r.top, w + (extra * s).round() as i32, h, s),
        Edge::Bottom => (start, r.bottom - h, w, h, s),
        Edge::Left => (r.left, start, h, w, s),
        Edge::Right => (r.right - h, start, h, w, s),
        Edge::TopLeft => (r.left + g, r.top + g, w, h, s),
        Edge::TopRight => (r.right - g - w, r.top + g, w, h, s),
        Edge::BottomLeft => (r.left + g, r.bottom - g - h, w, h, s),
        Edge::BottomRight => (r.right - g - w, r.bottom - g - h, w, h, s),
    }
}

impl App {
    pub fn edge(&self) -> Edge {
        self.settings.notch_edge
    }

    /// From the content frame to the window, DIPs, for the outline `o`: on the bottom edge the
    /// content sits upright against the notch's free side, and on an island it moves along with
    /// the outline into its corner.
    pub fn content_matrix(&self, o: &Outline) -> Matrix3x2 {
        let slide = Matrix3x2::translation(slide(o), 0.0);
        match self.edge().base() {
            Edge::Bottom => slide * Matrix3x2::translation(0.0, WIN_H - o.h),
            e => slide * e.matrix(),
        }
    }

    /// A window point (DIPs) in the content frame.
    pub fn to_content(&self, x: f32, y: f32) -> (f32, f32) {
        let o = self.body_outline();
        match self.edge().base() {
            Edge::Bottom => (x - slide(&o), y - (WIN_H - o.h)),
            Edge::Top => (x - slide(&o), y),
            e => e.to_frame(x, y),
        }
    }

    /// Whether the pointer at the edge-frame point (x, y), DIPs, is pushed against the screen's
    /// edge on the notch: on the notch's own first pixel row, or for an island, at the screen's
    /// edge beside it.
    pub fn pushed(&self, x: f32, y: f32) -> bool {
        let s = self.gfx.scale;
        if !self.edge().island() {
            return y * s < 1.5;
        }
        let o = self.footprint();
        x >= o.x && x <= o.x + o.w && (y * s + (GAP * s).round()).abs() < 1.5
    }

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
        crate::util::log(format!("move mode off, {} {:.4}", self.settings.notch_edge.key(), self.settings.notch_x));
        self.collapse_check();
    }

    /// A press on the window at (wx, wy), window DIPs; `empty` when nothing there takes clicks.
    /// True if move mode took it.
    pub fn move_press(&mut self, wx: f32, wy: f32, empty: bool) -> bool {
        let now = Instant::now();
        if self.mover.on {
            self.mover.grab = Some((self.grab_at(wx, wy), false));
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
        m.clicks.retain(|&(t, cx, cy)| now.saturating_duration_since(t) <= gap * 2 && (cx - wx).abs() <= WANDER && (cy - wy).abs() <= WANDER);
        m.clicks.push((now, wx, wy));
        if m.clicks.len() < 3 {
            return false;
        }
        m.clicks.clear();
        m.hold = Some((now, wx, wy));
        unsafe {
            SetCapture(self.hwnd);
        }
        self.check_moving();
        true
    }

    /// The pointer moved to (wx, wy), window DIPs, with the button held. True if move mode took
    /// it.
    pub fn move_drag(&mut self, wx: f32, wy: f32) -> bool {
        if let Some((_, hx, hy)) = self.mover.hold {
            if (wx - hx).abs() > WANDER || (wy - hy).abs() > WANDER {
                self.mover.hold = None;
            }
            return true;
        }
        let Some((grab, _)) = self.mover.grab else { return false };
        let p = self.screen_point(wx, wy);
        let (mon, work, s) = primary_monitor();
        // Into a corner: an island. Out of one, or along the edges: the nearest edge, once it's
        // clearly nearer than the one the notch is on.
        let was = self.edge();
        let gap = |e: Edge| {
            let r = area(e, &mon, &work);
            match e {
                Edge::Bottom => r.bottom - p.y,
                Edge::Left => p.x - r.left,
                Edge::Right => r.right - p.x,
                _ => p.y - r.top,
            }
        };
        let near = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right].into_iter().min_by_key(|&e| gap(e)).unwrap_or(was);
        let reach = ((CORNER + if was.island() { SWITCH } else { 0.0 }) * s) as i32;
        let edge = match corner_at(p, &work, reach) {
            Some(c) => c,
            None if was.island() => near,
            None if gap(near) + ((SWITCH * s) as i32) < gap(was) => near,
            None => was,
        };
        // Along a new edge the notch centres on the pointer.
        let grab = if edge == was { grab } else { 0 };
        let extra = self.settings.extra_width();
        if !edge.island() {
            let (lo, hi) = ends(edge, &area(edge, &mon, &work));
            let want = edge.along(p) + grab;
            let c = centre(lo, hi, s, if edge == Edge::Top { extra } else { 0.0 }, fraction(lo, hi, want));
            self.settings.notch_x = fraction(lo, hi, c);
        }
        self.mover.grab = Some((grab, true));
        self.mover.touched = Some(Instant::now());
        if edge != was {
            self.settings.notch_edge = edge;
            self.place();
            crate::util::log(format!("notch to {}", edge.key()));
        } else {
            let (x, y, ..) = placement(edge, self.settings.notch_x, extra);
            unsafe {
                let _ = SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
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
        if let Some((t, x, y)) = self.mover.hold
            && now.saturating_duration_since(t) >= HOLD
        {
            self.start_moving();
            // The press is still held, so the drag can start right away.
            self.mover.grab = Some((self.grab_at(x, y), false));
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

    /// How far the notch's centre is along the edge from a press at (wx, wy), window DIPs.
    fn grab_at(&self, wx: f32, wy: f32) -> i32 {
        let (cx, cy) = self.edge().from_frame(CX, 0.0);
        let (c, p) = (self.screen_point(cx, cy), self.screen_point(wx, wy));
        self.edge().along(c) - self.edge().along(p)
    }

    /// A window point (DIPs) on the screen, pixels.
    pub fn screen_point(&self, wx: f32, wy: f32) -> POINT {
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut wr);
        }
        let s = self.gfx.scale;
        POINT { x: wr.left + (wx * s).round() as i32, y: wr.top + (wy * s).round() as i32 }
    }
}

/// How far the outline `o` sits from the middle of the window, DIPs: on an island, how far it has
/// moved into its corner.
fn slide(o: &Outline) -> f32 {
    o.x - (WIN_W - o.w) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centre_snaps_and_fits() {
        // Close to the middle snaps to it; further out stays put.
        assert_eq!(centre(0, 1920, 1.0, 0.0, 0.005), 960);
        assert_eq!(centre(0, 1920, 1.0, 0.0, 0.1), 1152);
        // At the ends the open panel still fits, with the bubble's room on the right.
        let half = ((crate::draw::panel_w() + crate::sheet::EXTRA) / 2.0 + MARGIN).round() as i32;
        assert_eq!(centre(0, 1920, 1.0, 0.0, -0.5), half);
        assert_eq!(centre(0, 1920, 1.0, 110.0, 0.5), 1920 - half - 110);
        // A saved spot comes back where it was.
        assert!((fraction(0, 1920, centre(0, 1920, 1.0, 0.0, 0.2)) - 0.2).abs() < 0.001);
    }

    #[test]
    fn corners_make_islands() {
        let r = RECT { left: 72, top: 0, right: 2560, bottom: 1600 };
        let at = |x, y| corner_at(POINT { x, y }, &r, 144);
        assert_eq!(at(100, 20), Some(Edge::TopLeft));
        assert_eq!(at(2550, 100), Some(Edge::TopRight));
        assert_eq!(at(80, 1590), Some(Edge::BottomLeft));
        assert_eq!(at(2500, 1500), Some(Edge::BottomRight));
        // Near only one side, or in the middle: no corner.
        assert_eq!(at(1300, 5), None);
        assert_eq!(at(80, 800), None);
        assert_eq!(at(400, 400), None);
        // An island hugs its corner's side; on an edge the outline stays in the middle.
        assert_eq!(Edge::TopLeft.outline_x(200.0), 0.0);
        assert_eq!(Edge::BottomRight.outline_x(200.0), WIN_W - 200.0);
        assert_eq!(Edge::Top.outline_x(200.0), (WIN_W - 200.0) / 2.0);
        assert_eq!(Edge::TopRight.base(), Edge::Top);
        assert_eq!(Edge::BottomLeft.base(), Edge::Bottom);
    }

    #[test]
    fn frames_round_trip() {
        for e in Edge::ALL {
            assert_eq!(Edge::parse(e.key()), e);
        }
        for e in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            let (x, y) = e.from_frame(123.0, 17.0);
            assert_eq!(e.to_frame(x, y), (123.0, 17.0));
            // The matrix agrees with from_frame.
            let m = e.matrix();
            let (mx, my) = (123.0 * m.M11 + 17.0 * m.M21 + m.M31, 123.0 * m.M12 + 17.0 * m.M22 + m.M32);
            assert_eq!((mx, my), (x, y));
        }
        // On the edge itself: the notch's flat side touches the screen's edge.
        assert_eq!(Edge::Left.from_frame(CX, 0.0).0, 0.0);
        assert_eq!(Edge::Right.from_frame(CX, 0.0).0, WIN_H);
        assert_eq!(Edge::Bottom.from_frame(CX, 0.0).1, WIN_H);
        // Rectangles land the same way, at 150 %.
        let r = Edge::Left.rect_px((10, 0, 20, 5), 1.5);
        assert_eq!(r, (0, 1050 - 20, 5, 1050 - 10));
    }
}
