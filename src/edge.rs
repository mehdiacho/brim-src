//! Moving the notch to anywhere along an edge of the screen.
//!
//! Triple-click an empty spot on the open panel and hold the third press for about two seconds,
//! or pick "Move the notch" in the tray menu. The notch closes and lights up; drag it along the
//! edge, or towards another edge, and let go where it should stay. Near the middle of an edge it
//! snaps to the middle. A click without a drag, or a few seconds untouched, leaves it where it is.
//!
//! The notch faces the edge it's on: its flat side lies on the edge and it hangs into the
//! screen. Only its outline turns; what it shows is always upright, so on the left and right
//! edges it stands out from the side like a tab.
//!
//! Everything is laid out as if on the top edge, and turned into place when drawn. Two frames
//! matter:
//! - The edge frame: x along the edge and y away from it, so the outline is the same on every
//!   edge. The window region, the hover area and the pointer's reach work in it.
//! - The content frame, where what the notch shows is drawn and its buttons are hit: the panel
//!   laid out as on the top edge, moved to wherever the outline is.
//!
//! The window stays on the screen, and the notch slides inside it, so a drag takes it right into
//! a corner. There it either wraps round the corner, squaring up against both sides so it can
//! carry on along the other edge, or (with "Islands in corners") comes off the edges and floats
//! as an island: rounded all round, a little way in from both sides, and growing out of its
//! corner when it opens. Pushing the pointer against the screen's edge beside an island opens it.
//! In a corner both edges' outlines are the same shape, so the notch changes edge there without
//! a jump.
//!
//! The spot is kept as the edge and a fraction of that edge's length from its middle, so it stays
//! in the same place across resolution and scale changes. Bubbles beside the notch only go with
//! the top edge; elsewhere notifications and the timer show in the notch.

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
use crate::spring::{Spring, preset};

/// How long the third press of the triple click is held before move mode starts.
const HOLD: Duration = Duration::from_millis(2000);
/// How far the pointer may wander between the clicks, and during the hold, DIPs.
const WANDER: f32 = 8.0;
/// Move mode ends by itself after this long untouched.
const IDLE: Duration = Duration::from_secs(8);
/// Within this many DIPs of the middle, the notch snaps to the middle.
const SNAP: f32 = 14.0;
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

    /// The window's length along this edge and its depth into the screen, DIPs. The window is
    /// the same size on every edge: lying along the top and bottom, standing out from the sides.
    pub fn span(self) -> (f32, f32) {
        if self.side() { (WIN_H, WIN_W) } else { (WIN_W, WIN_H) }
    }

    /// Which end of this edge `corner` is at: false for its start (its left or top end), true
    /// for the other; None when the corner isn't on this edge.
    pub fn end_of(self, corner: Edge) -> Option<bool> {
        match (self.base(), corner) {
            (Self::Top, Self::TopLeft) | (Self::Bottom, Self::BottomLeft) | (Self::Left, Self::TopLeft) | (Self::Right, Self::TopRight) => Some(false),
            (Self::Top, Self::TopRight) | (Self::Bottom, Self::BottomRight) | (Self::Left, Self::BottomLeft) | (Self::Right, Self::BottomRight) => Some(true),
            _ => None,
        }
    }

    /// From the edge frame to the window, DIPs.
    pub fn matrix(self) -> Matrix3x2 {
        let m = |m11, m12, m21, m22, m31, m32| Matrix3x2 { M11: m11, M12: m12, M21: m21, M22: m22, M31: m31, M32: m32 };
        match self.base() {
            Self::Bottom => m(1.0, 0.0, 0.0, -1.0, 0.0, WIN_H),
            Self::Left => m(0.0, 1.0, 1.0, 0.0, 0.0, 0.0),
            Self::Right => m(0.0, 1.0, -1.0, 0.0, WIN_W, 0.0),
            _ => Matrix3x2::identity(),
        }
    }

    /// A window point (DIPs) in the edge frame.
    pub fn to_frame(self, x: f32, y: f32) -> (f32, f32) {
        match self.base() {
            Self::Bottom => (x, WIN_H - y),
            Self::Left => (y, x),
            Self::Right => (y, WIN_W - x),
            _ => (x, y),
        }
    }

    /// An edge-frame point in the window, DIPs.
    pub fn from_frame(self, a: f32, d: f32) -> (f32, f32) {
        match self.base() {
            Self::Bottom => (a, WIN_H - d),
            Self::Left => (d, a),
            Self::Right => (WIN_W - d, a),
            _ => (a, d),
        }
    }

    /// An edge-frame rectangle (left, top, right, bottom) in window pixels, at scale `s`.
    pub fn rect_px(self, (l, t, r, b): (i32, i32, i32, i32), s: f32) -> (i32, i32, i32, i32) {
        let (w, h) = ((WIN_W * s).round() as i32, (WIN_H * s).round() as i32);
        match self.base() {
            Self::Bottom => (l, h - b, r, h - t),
            Self::Left => (t, l, b, r),
            Self::Right => (w - b, l, w - t, r),
            _ => (l, t, r, b),
        }
    }

    /// Where along the edge a screen point is, pixels.
    fn along(self, p: POINT) -> i32 {
        if self.side() { p.y } else { p.x }
    }
}

/// Where along the window the notch is centred, and the stretch of the window it may use (all
/// of it, less any part beside the top edge that's over a taskbar), DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub anchor: f32,
    pub room: (f32, f32),
}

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
    /// The edge whose frame the notch is in: Top, Bottom, Left or Right. An island keeps the
    /// frame of the edge it came from.
    pub frame: Edge,
    pub spot: Spot,
    /// The corner the pointer is in while dragging, if any.
    corner: Option<Edge>,
    /// The corner the notch last went into, which it floats or wraps towards.
    toward: Edge,
    /// How far the notch has become an island in that corner, and how far it has wrapped round
    /// it: 0 to 1.
    pub float: Spring,
    pub wrap: Spring,
}

impl Default for Mover {
    fn default() -> Self {
        Self {
            on: false,
            grab: None,
            clicks: Vec::new(),
            hold: None,
            touched: None,
            frame: Edge::Top,
            spot: Spot { anchor: CX, room: (0.0, WIN_W) },
            corner: None,
            toward: Edge::TopLeft,
            float: Spring::new(0.0, preset::CRITICAL),
            wrap: Spring::new(0.0, preset::CRITICAL),
        }
    }
}

impl Mover {
    pub fn springs(&mut self) -> [&mut Spring; 2] {
        [&mut self.float, &mut self.wrap]
    }

    /// Settle at `edge` straight away, as at start-up: an island floats at once.
    pub fn settle_at(&mut self, edge: Edge) {
        self.frame = edge.base();
        if edge.island() {
            self.toward = edge;
        }
        self.float.snap(edge.island() as u8 as f32);
        self.wrap.snap(0.0);
    }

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
/// from its middle, snapped to the middle when close to it.
pub fn centre(lo: i32, hi: i32, scale: f32, frac: f32) -> i32 {
    let len = (hi - lo) as f32;
    let mid = lo as f32 + len / 2.0;
    let x = mid + frac.clamp(-0.5, 0.5) * len;
    let x = if (x - mid).abs() < SNAP * scale { mid } else { x };
    x.round() as i32
}

/// Where along `frame` the notch at `edge` is, as a fraction from its middle: `x` on an edge, and
/// the end the corner is at for an island.
pub fn spot_frac(frame: Edge, edge: Edge, x: f32) -> f32 {
    match frame.end_of(edge) {
        Some(end) if edge.island() => if end { 0.5 } else { -0.5 },
        _ => x,
    }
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

/// Window rectangle in pixels, the scale, and the notch's spot in the window: in `frame`'s frame,
/// with the notch's centre `frac` of the edge's length from its middle. The window stays on the
/// screen and the notch slides along inside it, right up to the screen's corner. On the top edge
/// the window reaches `extra` DIPs further right (room for the Split bubble).
pub fn placement(frame: Edge, frac: f32, extra: f32) -> (i32, i32, i32, i32, f32, Spot) {
    let (mon, work, s) = primary_monitor();
    let frame = frame.base();
    let r = area(frame, &mon, &work);
    let extra = if frame == Edge::Top { (extra * s).round() as i32 } else { 0 };
    let (lo, hi) = ends(frame, &r);
    let c = centre(lo, hi, s, frac);
    let (w, h) = ((WIN_W * s).round() as i32, (WIN_H * s).round() as i32);
    let span = (frame.span().0 * s).round() as i32;
    let start = (c - span / 2).min(hi - span - extra).max(lo);
    // Beside the top edge, the part of the window over a taskbar on the left or right is off
    // limits.
    let (wlo, whi) = ends(frame, &work);
    let room = (((wlo - start).max(0)) as f32 / s, (span - (start + span - whi).max(0)) as f32 / s);
    let spot = Spot { anchor: (c - start) as f32 / s, room };
    match frame {
        Edge::Bottom => (start, r.bottom - h, w, h, s, spot),
        Edge::Left => (r.left, start, w, h, s, spot),
        Edge::Right => (r.right - w, start, w, h, s, spot),
        _ => (start, r.top, w + extra, h, s, spot),
    }
}

impl App {
    /// The edge whose frame the notch is in (see `Mover::frame`).
    pub fn edge(&self) -> Edge {
        self.mover.frame
    }

    /// From the content frame to the window, DIPs, for the outline `o`.
    pub fn content_matrix(&self, o: &Outline) -> Matrix3x2 {
        let (x, y) = self.content_at(o);
        Matrix3x2::translation(x, y)
    }

    /// A window point (DIPs) in the content frame.
    pub fn to_content(&self, x: f32, y: f32) -> (f32, f32) {
        let (cx, cy) = self.content_at(&self.body_outline());
        (x - cx, y - cy)
    }

    /// How far the content frame is moved in the window for the outline `o`, DIPs: what the
    /// notch shows is laid out round the middle of the top edge, and moved to the outline,
    /// upright, wherever that is.
    fn content_at(&self, o: &Outline) -> (f32, f32) {
        let e = self.edge();
        let (x0, y0) = e.from_frame(o.x, o.y);
        let (x1, y1) = e.from_frame(o.x + o.w, o.h);
        let w = if e.side() { o.h - o.y } else { o.w };
        (x0.min(x1) - (WIN_W - w) / 2.0, y0.min(y1))
    }

    /// Where the outline starts along the window for a notch `len` long, DIPs: centred on the
    /// anchor and kept in the room, and drawn into the corner it's floating (`float`) or
    /// wrapping (`wrap`) into.
    pub fn notch_along(&self, len: f32, float: f32, wrap: f32) -> f32 {
        let Spot { anchor, room: (lo, hi) } = self.mover.spot;
        let x = (anchor - len / 2.0).min(hi - len).max(lo);
        let k = float.max(wrap);
        match self.edge().end_of(self.mover.toward) {
            Some(false) if k > 0.0 => x + (lo - x) * k + GAP * float,
            Some(true) if k > 0.0 => x + (hi - len - x) * k - GAP * float,
            _ => x,
        }
    }

    /// How far into a corner each end of the notch has wrapped, start and end: 0 to 1.
    pub fn wrapped_ends(&self) -> (f32, f32) {
        let k = self.mover.wrap.x.clamp(0.0, 1.0);
        match self.edge().end_of(self.mover.toward) {
            Some(false) => (k, 0.0),
            Some(true) => (0.0, k),
            None => (0.0, 0.0),
        }
    }

    /// Whether the pointer at the edge-frame point (x, y), DIPs, is pushed against the screen's
    /// edge on the notch: on the window's first pixel row, and for an island, in line with it.
    pub fn pushed(&self, x: f32, y: f32) -> bool {
        if y * self.gfx.scale >= 1.5 {
            return false;
        }
        let o = self.footprint();
        !self.settings.notch_edge.island() || (x >= o.x && x <= o.x + o.w)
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
        // Let go wrapped round a corner, the notch unwraps along its edge, tucked into the corner.
        if let Some(c) = m.corner.take()
            && !self.settings.corner_island
        {
            self.mover.wrap.set(0.0);
            self.settings.notch_x = if self.edge().end_of(c) == Some(true) { 0.5 } else { -0.5 };
            self.shift(self.settings.notch_x);
        }
        // An island reached along a side settles into the frame of its top or bottom edge, as it
        // starts after a restart. In the corner the two look the same.
        let edge = self.settings.notch_edge;
        if edge.island() && self.edge() != edge.base() {
            self.mover.frame = edge.base();
            self.place();
        }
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
        // In a corner the notch keeps its edge and floats or wraps there. Leaving one, it goes
        // along whichever edge the pointer leaves by; elsewhere it moves to the nearest edge once
        // that's clearly nearer than its own.
        let held = self.mover.corner;
        let reach = ((CORNER + if held.is_some() { SWITCH } else { 0.0 }) * s) as i32;
        let corner = corner_at(p, &work, reach);
        let frame = match corner {
            Some(c) if was.end_of(c).is_some() => was,
            Some(_) => near,
            None if held.is_some() => near,
            None if gap(near) + ((SWITCH * s) as i32) < gap(was) => near,
            None => was,
        };
        let grab = match held.or(corner) {
            _ if frame == was => grab,
            // Round a corner, it starts on the new edge tucked into the corner, where the two
            // edges' outlines meet, and follows the pointer from there.
            Some(c) => {
                let (lo, hi) = ends(frame, &work);
                let half = ((if frame.side() { self.h.x } else { self.w.x }) / 2.0 * s).round() as i32;
                (if frame.end_of(c) == Some(true) { hi - half } else { lo + half }) - frame.along(p)
            }
            // Across the screen, it centres on the pointer.
            None => 0,
        };
        let (lo, hi) = ends(frame, &area(frame, &mon, &work));
        let x = fraction(lo, hi, frame.along(p) + grab).clamp(-0.5, 0.5);
        // Close to the middle it snaps there, as `centre` puts it.
        self.settings.notch_x = if (x * (hi - lo) as f32).abs() < SNAP * s { 0.0 } else { x };
        let island = self.settings.corner_island;
        if let Some(c) = corner {
            self.mover.toward = c;
        }
        self.mover.float.set((corner.is_some() && island) as u8 as f32);
        self.mover.wrap.set((corner.is_some() && !island) as u8 as f32);
        self.mover.corner = corner;
        self.settings.notch_edge = match corner {
            Some(c) if island => c,
            _ => frame,
        };
        self.mover.grab = Some((grab, true));
        self.mover.touched = Some(Instant::now());
        if frame != was {
            self.mover.frame = frame;
            self.place();
            crate::util::log(format!("notch to {}", frame.key()));
        } else {
            self.shift(self.settings.notch_x);
        }
        true
    }

    /// Move the window along its edge to put the notch's centre `frac` of the edge's length from
    /// its middle.
    fn shift(&mut self, frac: f32) {
        let (x, y, .., spot) = placement(self.edge(), frac, self.settings.extra_width());
        self.mover.spot = spot;
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        self.dirty = true;
    }

    /// Turn islands in corners on or off. Turned off, an island settles onto its edge, tucked
    /// into the corner.
    pub fn set_corner_island(&mut self, on: bool) {
        self.settings.corner_island = on;
        let edge = self.settings.notch_edge;
        if !on && edge.island() {
            self.settings.notch_edge = self.edge();
            self.settings.notch_x = if self.edge().end_of(edge) == Some(true) { 0.5 } else { -0.5 };
            self.mover.float.set(0.0);
            self.shift(self.settings.notch_x);
        }
        self.settings.save();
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
        let (cx, cy) = self.edge().from_frame(self.mover.spot.anchor, 0.0);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centre_snaps_and_reaches_the_ends() {
        // Close to the middle snaps to it; further out stays put.
        assert_eq!(centre(0, 1920, 1.0, 0.005), 960);
        assert_eq!(centre(0, 1920, 1.0, 0.1), 1152);
        // The notch can go right to the ends; the window stays on the screen instead.
        assert_eq!(centre(0, 1920, 1.0, -0.5), 0);
        assert_eq!(centre(0, 1920, 1.0, 0.7), 1920);
        // A saved spot comes back where it was.
        assert!((fraction(0, 1920, centre(0, 1920, 1.0, 0.2)) - 0.2).abs() < 0.001);
        // An island sits at its corner's end of the edge it's on.
        assert_eq!(spot_frac(Edge::Left, Edge::BottomLeft, 0.1), 0.5);
        assert_eq!(spot_frac(Edge::Top, Edge::TopLeft, 0.1), -0.5);
        assert_eq!(spot_frac(Edge::Top, Edge::Top, 0.1), 0.1);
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
        // Each corner is at one end of both its edges, and on neither end of the others.
        assert_eq!(Edge::TopRight.base(), Edge::Top);
        assert_eq!(Edge::BottomLeft.base(), Edge::Bottom);
        assert_eq!(Edge::Top.end_of(Edge::TopRight), Some(true));
        assert_eq!(Edge::Right.end_of(Edge::TopRight), Some(false));
        assert_eq!(Edge::Left.end_of(Edge::BottomLeft), Some(true));
        assert_eq!(Edge::Bottom.end_of(Edge::TopLeft), None);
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
        assert_eq!(Edge::Right.from_frame(CX, 0.0).0, WIN_W);
        assert_eq!(Edge::Bottom.from_frame(CX, 0.0).1, WIN_H);
        // Rectangles land the same way, at 150 %.
        assert_eq!(Edge::Left.rect_px((10, 0, 20, 5), 1.5), (0, 10, 5, 20));
        assert_eq!(Edge::Right.rect_px((10, 0, 20, 5), 1.5), (1050 - 5, 10, 1050, 20));
        // The window is the same size everywhere, standing out from the sides.
        assert_eq!(Edge::Left.span(), (WIN_H, WIN_W));
    }
}
