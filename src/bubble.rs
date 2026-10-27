//! A second bubble beside or under the notch, for new notifications. How a new one appears is a
//! setting (`toast_style`):
//! - **In the notch** (the original): the notch itself grows into the notification.
//! - **Bell:** a small bubble with a bell and a count splits off beside the notch and waits;
//!   a click on it shows the notifications in the notch, one after another.
//! - **Split:** the notification itself splits off beside the notch.
//! - **Below:** the notification drops down under the notch.
//!
//! The split is drawn like a water droplet: while the bubble is close, a bridge joins it to the
//! notch, its edge curving in to a neck that thins as they move apart until it pinches off. The
//! bubble's springs overshoot a little, so it bounces as it lands. Going away runs the same in
//! reverse: the bubble is drawn back in and the bridge forms again.
//!
//! The notch stays centred on the screen; for Split the window reaches further right to make
//! room for the bubble.

use std::time::Instant;

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Gdi::*;
use windows_numerics::{Matrix3x2, Vector2};

use crate::app::{App, Osd, SIZE_TOAST, WIN_W};
use crate::draw::{CX, Icon, WHITE};
use crate::shape::Outline;
use crate::spring::Spring;
use crate::util::rgba;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum ToastStyle {
    #[default]
    Notch,
    Bell,
    Split,
    Below,
}

impl ToastStyle {
    pub fn parse(s: &str) -> Self {
        match s {
            "bell" => ToastStyle::Bell,
            "split" => ToastStyle::Split,
            "below" => ToastStyle::Below,
            _ => ToastStyle::Notch,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            ToastStyle::Notch => "notch",
            ToastStyle::Bell => "bell",
            ToastStyle::Split => "split",
            ToastStyle::Below => "below",
        }
    }

    pub const LABELS: &'static [&'static str] = &["In the notch", "Bell", "Split", "Below"];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn next(self) -> Self {
        match self {
            ToastStyle::Notch => ToastStyle::Bell,
            ToastStyle::Bell => ToastStyle::Split,
            ToastStyle::Split => ToastStyle::Below,
            ToastStyle::Below => ToastStyle::Notch,
        }
    }

    /// DIPs the window reaches past its usual width on the right, for the Split bubble.
    pub fn extra_width(self) -> f32 {
        if self == ToastStyle::Split { SPLIT_EXTRA } else { 0.0 }
    }
}

/// Room for a notification beside the widest resting notch (the live pill), with a margin.
const SPLIT_EXTRA: f32 = 190.0;
/// Space between the notch and a bubble that has split off.
const GAP: f32 = 16.0;
/// The bridge pinches off once the gap reaches this: just short of `GAP`, so it goes as the bud
/// overshoots on landing.
const PINCH: f32 = 14.0;
/// Bell bubble size.
pub const BELL: (f32, f32) = (54.0, 28.0);
/// What splits off first, beside the notch or under it, before it grows into the notification.
const BUD: (f32, f32) = (46.0, 30.0);
const BUD_BELOW: (f32, f32) = (64.0, 26.0);
/// How long the bell swings when a notification arrives.
const RING_S: f32 = 1.4;

/// The bubble's springs: softer than the notch's, so the split reads, with a little bounce.
const MOVE: (f32, f32) = (110.0, 13.0);
const GROW: (f32, f32) = (200.0, 19.0);
const FADE: (f32, f32) = (420.0, 41.0);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Bell,
    Toast,
    /// The second live activity, while the first has the notch.
    Activity,
}

/// A rounded rectangle; one beside the notch hangs from the top edge, with its top corners above
/// the window.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Blob {
    pub l: f32,
    pub t: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
}

impl Blob {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        if x < self.l || x > self.l + self.w || y < self.t.max(0.0) || y > self.t + self.h {
            return false;
        }
        let cx = x.max(self.l + self.r).min(self.l + self.w - self.r);
        let cy = y.max(self.t + self.r).min(self.t + self.h - self.r);
        (x - cx).powi(2) + (y - cy).powi(2) <= self.r * self.r
    }

    fn rect(&self) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT { rect: crate::util::rect(self.l, self.t, self.w, self.h), radiusX: self.r, radiusY: self.r }
    }
}

/// The bubble goes out as a small bud that pinches off the notch and then grows into what it
/// shows; it comes back by shrinking to the bud and then being drawn in.
pub struct Bubble {
    pub l: Spring,
    pub t: Spring,
    pub w: Spring,
    pub h: Spring,
    /// The content's opacity.
    pub a: Spring,
    /// What it shows; None once it's fully drawn back in.
    pub kind: Option<Kind>,
    /// Out, or on its way back in.
    pub out: bool,
    /// Under the notch rather than beside it.
    pub below: bool,
    /// Pinched off on the way out; the bridge only forms again on the way back in.
    apart: bool,
    /// On the way back, shrunk to the bud and being drawn in.
    returning: bool,
    /// Full size once grown.
    full: (f32, f32),
    /// The notch's right edge and bottom it splits from.
    anchor: (f32, f32),
    /// When the bell last rang.
    rang: Option<Instant>,
}

impl Default for Bubble {
    fn default() -> Self {
        Self {
            l: Spring::new(0.0, MOVE),
            t: Spring::new(0.0, MOVE),
            w: Spring::new(0.0, GROW),
            h: Spring::new(0.0, GROW),
            a: Spring::new(0.0, FADE),
            kind: None,
            out: false,
            below: false,
            apart: false,
            returning: false,
            full: (0.0, 0.0),
            anchor: (0.0, 0.0),
            rang: None,
        }
    }
}

impl Bubble {
    pub fn springs(&mut self) -> [&mut Spring; 5] {
        [&mut self.l, &mut self.t, &mut self.w, &mut self.h, &mut self.a]
    }

    fn bud(&self) -> (f32, f32) {
        match (self.kind, self.below) {
            (Some(Kind::Bell), _) => BELL,
            (_, true) => BUD_BELOW,
            _ => BUD,
        }
    }

    /// Send it out (or keep it out) at this size, beside a notch whose right edge will be at
    /// `right`, or under one `bottom` deep.
    fn aim_out(&mut self, kind: Kind, below: bool, full: (f32, f32), right: f32, bottom: f32) {
        if self.kind.is_none() || self.below != below || self.returning {
            self.below = below;
            self.kind = Some(kind);
            self.apart = false;
            self.returning = false;
            self.snap_in(right, bottom);
        }
        self.kind = Some(kind);
        self.out = true;
        self.full = full;
        self.anchor = (right, bottom);
        self.aim();
    }

    /// Point the springs at the bud while it's still joined to the notch, and at the full size
    /// once it has pinched off.
    fn aim(&mut self) {
        let (right, bottom) = self.anchor;
        let (w, h) = if self.apart { self.full } else { self.bud() };
        if self.below {
            self.l.set(CX - w / 2.0);
            self.t.set(bottom + GAP);
        } else {
            self.l.set(right + GAP);
            self.t.set(0.0);
        }
        self.w.set(w);
        self.h.set(h);
        self.a.set(if self.apart || self.kind == Some(Kind::Bell) { 1.0 } else { 0.0 });
    }

    /// The bridge just broke: grow into the notification.
    fn pinch(&mut self) {
        if self.out && !self.apart {
            self.apart = true;
            self.aim();
        }
    }

    /// Where it starts and ends: tucked inside the notch's edge.
    fn tucked(&self, right: f32, bottom: f32) -> (f32, f32, f32, f32) {
        if self.below {
            let w = ((right - CX) * 2.0 * 0.6).max(20.0);
            (CX - w / 2.0, (bottom - 16.0).max(0.0), w, 14.0)
        } else {
            (right - 26.0, 0.0, 20.0, (bottom * 0.8).max(10.0))
        }
    }

    fn snap_in(&mut self, right: f32, bottom: f32) {
        let (l, t, w, h) = self.tucked(right, bottom);
        for (s, v) in [(&mut self.l, l), (&mut self.t, t), (&mut self.w, w), (&mut self.h, h), (&mut self.a, 0.0)] {
            s.snap(v);
        }
    }

    /// Bring it back: first shrink to the bud where it is, then (in `settle`) draw it in.
    fn aim_in(&mut self, right: f32, bottom: f32) {
        if self.kind.is_none() {
            return;
        }
        self.anchor = (right, bottom);
        if self.out {
            self.out = false;
            self.apart = false;
            let (w, h) = self.bud();
            if self.below {
                self.l.set(CX - w / 2.0);
            }
            self.w.set(w);
            self.h.set(h);
            self.a.set(0.0);
        }
        if self.returning {
            self.draw_in();
        }
    }

    fn draw_in(&mut self) {
        let (l, t, w, h) = self.tucked(self.anchor.0, self.anchor.1);
        self.l.set(l);
        self.t.set(t);
        self.w.set(w);
        self.h.set(h);
    }

    /// Once it has shrunk to the bud on the way back, draw it in; once it's in, it's gone.
    pub fn settle(&mut self) {
        if self.out || self.kind.is_none() {
            return;
        }
        let near = |s: &Spring, d: f32| (s.x - s.target).abs() < d;
        if !self.returning {
            if near(&self.w, 8.0) && near(&self.h, 8.0) {
                self.returning = true;
                self.draw_in();
            }
        } else if self.springs().iter().all(|s| near(s, 0.5)) {
            self.kind = None;
            self.returning = false;
        }
    }

    /// This frame's shape, while there is one.
    pub fn blob(&self, round: impl Fn(f32, f32) -> f32, sun: bool) -> Option<Blob> {
        self.kind?;
        let (w, h) = (self.w.x.max(1.0), self.h.x.max(1.0));
        // Beside the half-sun an activity's bubble is a little half-sun: its corners take its whole
        // depth.
        let deep = sun && !self.below && self.kind == Some(Kind::Activity);
        let r = if deep { (w / 2.0).min(h) } else { round(w, h).min(w / 2.0).min(h / 2.0) };
        // Beside the notch it hangs from the top edge, so its top corners are out of sight.
        let (t, h) = if self.below { (self.t.x, h) } else { (-r, h + r) };
        // Under the notch it stays centred as it grows, rather than swaying with its own spring.
        let l = if self.below { CX - w / 2.0 } else { self.l.x };
        Some(Blob { l, t, w, h, r })
    }

    pub fn ring(&mut self) {
        self.rang = Some(Instant::now());
    }

    /// The bell is still swinging.
    pub fn ringing(&self) -> bool {
        self.kind == Some(Kind::Bell) && self.rang.is_some_and(|at| at.elapsed().as_secs_f32() < RING_S)
    }

    /// The bell's swing in degrees, dying away after it rings.
    fn swing(&self) -> f32 {
        let Some(at) = self.rang else { return 0.0 };
        let s = at.elapsed().as_secs_f32();
        if s > RING_S { 0.0 } else { 22.0 * (s * 18.0).sin() * (-s * 3.2).exp() }
    }
}

/// The bridge between the notch and the bubble while they're close: from each one's edge, curving
/// in to a neck halfway across that thins to nothing as the gap reaches `PINCH`.
fn bridge(dc: &ID2D1DeviceContext, o: &Outline, b: &Blob, below: bool) -> Option<(ID2D1PathGeometry, D2D_RECT_F)> {
    let v = |x: f32, y: f32| Vector2 { X: x, Y: y };
    let cubic = |p1: Vector2, p2: Vector2, p3: Vector2| D2D1_BEZIER_SEGMENT { point1: p1, point2: p2, point3: p3 };
    let g = if below { b.t - o.h } else { b.l - (o.x + o.w) };
    let s = (1.0 - g / PINCH).clamp(0.0, 1.0);
    if s <= 0.01 {
        return None;
    }
    // The ends sink only at the very end; the neck thins all the way.
    let (end, neck) = (s.powf(0.35), 0.9 * s.powf(0.7));
    unsafe {
        let path = dc.GetFactory().ok()?.CreatePathGeometry().ok()?;
        let sink = path.Open().ok()?;
        let bounds;
        if below {
            let y0 = o.h - o.ry.min(o.h * 0.4);
            let y1 = b.t + b.r.min(b.h * 0.5);
            if y1 <= y0 + 1.0 {
                return None;
            }
            let wa = (CX - o.left_at(y0)) * end;
            let wb = b.w / 2.0 * end;
            let wn = (CX - o.left_at(y0)).min(b.w / 2.0) * neck;
            let ym = (y0 + y1) / 2.0;
            let (d0, d1) = ((ym - y0) * 0.55, (y1 - ym) * 0.55);
            sink.BeginFigure(v(CX - wa, y0), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddBezier(&cubic(v(CX - wa, y0 + d0), v(CX - wn, ym - d0 * 0.8), v(CX - wn, ym)));
            sink.AddBezier(&cubic(v(CX - wn, ym + d1 * 0.8), v(CX - wb, y1 - d1), v(CX - wb, y1)));
            sink.AddLine(v(CX + wb, y1));
            sink.AddBezier(&cubic(v(CX + wb, y1 - d1), v(CX + wn, ym + d1 * 0.8), v(CX + wn, ym)));
            sink.AddBezier(&cubic(v(CX + wn, ym - d0 * 0.8), v(CX + wa, y0 + d0), v(CX + wa, y0)));
            let half = wa.max(wb);
            bounds = crate::util::rect(CX - half, y0, 2.0 * half, y1 - y0);
        } else {
            let x0 = o.x + o.w - o.rx.min(o.w * 0.25);
            let x1 = b.l + b.r.min(b.w * 0.5);
            if x1 <= x0 + 1.0 {
                return None;
            }
            let bottom = b.t + b.h;
            let (ha, hb) = (o.h * end, bottom * end);
            let hn = o.h.min(bottom) * neck;
            let xm = (x0 + x1) / 2.0;
            let (d0, d1) = ((xm - x0) * 0.55, (x1 - xm) * 0.55);
            sink.BeginFigure(v(x0, 0.0), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(v(x0, ha));
            sink.AddBezier(&cubic(v(x0 + d0, ha), v(xm - d0 * 0.8, hn), v(xm, hn)));
            sink.AddBezier(&cubic(v(xm + d1 * 0.8, hn), v(x1 - d1, hb), v(x1, hb)));
            sink.AddLine(v(x1, 0.0));
            bounds = crate::util::rect(x0, 0.0, x1 - x0, ha.max(hb));
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close().ok()?;
        Some((path, bounds))
    }
}

impl App {
    /// Away from the top edge notifications show in the notch.
    pub fn toast_style(&self) -> ToastStyle {
        if self.settings.notch_edge == crate::edge::Edge::Top { self.settings.toast_style } else { ToastStyle::Notch }
    }

    /// The shown notification is in the bubble rather than the notch.
    pub fn toast_in_bubble(&self) -> bool {
        self.osd == Some(Osd::Toast) && matches!(self.toast_style(), ToastStyle::Split | ToastStyle::Below)
    }

    /// Notifications wait under the bell until it's clicked.
    pub fn bell_waits(&self) -> bool {
        self.toast_style() == ToastStyle::Bell && !self.reading
    }

    /// The bell is out beside the notch, with notifications waiting under it.
    fn bell_out(&self) -> bool {
        self.toast_style() == ToastStyle::Bell && !self.toasts.is_empty() && self.osd.is_none() && !self.hover && !self.user_hidden
    }

    /// A notification or the bell has the bubble, so the timer can't.
    pub fn bubble_taken(&self) -> bool {
        self.toast_in_bubble() || (self.toast_style() == ToastStyle::Bell && !self.toasts.is_empty())
    }

    /// Point the bubble at what it should show now. Called from `retarget`, after the notch's own
    /// targets are set.
    pub fn aim_bubble(&mut self) {
        let s = self.intro.target.max(0.0);
        let right = (WIN_W + self.w.target * s) / 2.0;
        let bottom = self.h.target * s;
        let second = self.layout().bubble.is_some() && !self.hover && !self.user_hidden;
        if self.toast_in_bubble() {
            let below = self.toast_style() == ToastStyle::Below;
            self.bubble.aim_out(Kind::Toast, below, self.toast_size(), right, bottom);
        } else if self.bell_out() {
            self.bubble.aim_out(Kind::Bell, false, BELL, right, bottom);
        } else if second {
            let size = if self.shape() == crate::shape::Shape::Sun { crate::together::SUN_BUBBLE } else { crate::together::BUBBLE };
            self.bubble.aim_out(Kind::Activity, false, size, right, bottom);
        } else {
            self.bubble.aim_in(right, bottom);
        }
        self.dirty = true;
    }

    /// This frame's bubble, if there is one.
    pub fn bubble_blob(&self) -> Option<Blob> {
        let (r, corner) = (self.settings.roundness, self.settings.corner);
        self.bubble.blob(|w, h| crate::shape::corner_radius(r, corner, w, h), self.shape() == crate::shape::Shape::Sun)
    }

    /// (dx, dy) from where the notification is laid out (in the notch) to where it's drawn.
    pub fn toast_offset(&self) -> (f32, f32) {
        match self.bubble_blob() {
            Some(b) if self.toast_in_bubble() => {
                if self.bubble.below {
                    (0.0, b.t)
                } else {
                    (b.l - (CX - SIZE_TOAST.0 / 2.0), 0.0)
                }
            }
            _ => (0.0, 0.0),
        }
    }

    /// Whether (x, y) in DIPs is on the bubble.
    pub fn on_bubble(&self, x: f32, y: f32) -> bool {
        self.bubble.out && self.bubble_blob().is_some_and(|b| b.contains(x, y))
    }

    /// Fill the bubble and the bridge to the notch `o`, drawn before the notch.
    pub fn fill_bubble(&mut self, o: &Outline) {
        let pinched = self.bubble_blob().zip(Some(o)).is_some_and(|(b, o)| {
            let g = if self.bubble.below { b.t - o.h } else { b.l - (o.x + o.w) };
            g >= PINCH
        });
        if pinched {
            self.bubble.pinch();
        }
        let Some(b) = self.bubble_blob() else { return };
        let dc = self.gfx.dc.clone();
        self.brush_black();
        unsafe {
            dc.FillRoundedRectangle(&b.rect(), &self.brush);
            if !self.bubble.apart
                && o.w >= 1.0
                && let Some((path, _)) = bridge(&dc, o, &b, self.bubble.below)
            {
                dc.FillGeometry(&path, &self.brush, None);
            }
        }
    }

    /// What the bubble shows, clipped to it, drawn after the notch.
    pub fn draw_bubble(&self) {
        let Some(b) = self.bubble_blob() else { return };
        let dc = &self.gfx.dc;
        let a = self.bubble.a.x.clamp(0.0, 1.0);
        if a < 0.01 {
            return;
        }
        let Ok(clip) = (unsafe { dc.GetFactory().and_then(|f| f.CreateRoundedRectangleGeometry(&b.rect())) }) else { return };
        unsafe {
            let params = D2D1_LAYER_PARAMETERS1 {
                contentBounds: crate::util::rect(b.l, b.t.max(0.0), b.w, b.h),
                geometricMask: std::mem::ManuallyDrop::new(windows::core::Interface::cast(&clip).ok()),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            dc.PushLayer(&params, None);
            drop(std::mem::ManuallyDrop::into_inner(params.geometricMask));
        }
        self.canvas.alpha.set(a);
        self.canvas.hits_on.set(self.bubble.out && a > 0.4);
        match self.bubble.kind {
            Some(Kind::Toast) => {
                let (dx, dy) = self.toast_offset();
                self.canvas.off_x.set(dx);
                self.canvas.off_y.set(dy);
                unsafe { dc.SetTransform(&(Matrix3x2::translation(dx, dy) * self.canvas.base.get())) };
                self.draw_toast();
                unsafe { dc.SetTransform(&self.canvas.base.get()) };
                self.canvas.off_x.set(0.0);
                self.canvas.off_y.set(0.0);
            }
            Some(Kind::Bell) => self.draw_bell(&b),
            Some(Kind::Activity) => self.draw_glance_bubble(&b),
            None => {}
        }
        unsafe { dc.PopLayer() };
    }

    fn draw_bell(&self, b: &Blob) {
        let fonts = &self.gfx.fonts;
        let n = self.toasts.len();
        let bottom = b.t + b.h;
        let cy = bottom / 2.0;
        let label = if n > 99 { "99+".to_string() } else { n.to_string() };
        let tw = self.width(&label, &fonts.body);
        let total = 14.0 + 5.0 + tw;
        let x = b.l + (b.w - total) / 2.0;
        let (bx, by) = (x + 7.0, cy);
        let dc = &self.gfx.dc;
        let swing = self.bubble.swing();
        unsafe { dc.SetTransform(&(Matrix3x2::rotation(swing) * Matrix3x2::translation(bx, by - 6.0) * self.canvas.base.get())) };
        let hover = self.hot(crate::app::Hit::Bell);
        let fg = if hover { WHITE } else { rgba(255, 255, 255, 0.85) };
        self.icon(Icon::Glyph("\u{EA8F}"), 0.0, 6.0, 7.0, fg);
        unsafe { dc.SetTransform(&self.canvas.base.get()) };
        self.text(&label, &fonts.body, crate::util::rect(x + 19.0, 0.0, tw + 2.0, bottom), fg);
        self.hit(crate::app::Hit::Bell, crate::util::rect(b.l, 0.0, b.w, bottom));
    }

    fn brush_black(&self) {
        unsafe { self.brush.SetColor(&rgba(0, 0, 0, 1.0)) };
    }

    /// Add the bubble and its bridge to the window region `hrgn` (pixels at scale `s`).
    pub fn bubble_region(&self, o: &Outline, s: f32) -> [i32; 9] {
        let Some(b) = self.bubble_blob() else { return [0; 9] };
        let px = |v: f32| (v * s).round() as i32;
        let mut key = [px(b.l), px(b.t), px(b.l + b.w) + 1, px(b.t + b.h) + 1, px(2.0 * b.r), 0, 0, 0, 0];
        if !self.bubble.apart
            && o.w >= 1.0
            && let Some((_, r)) = bridge(&self.gfx.dc, o, &b, self.bubble.below)
        {
            key[5..].copy_from_slice(&[(r.left * s).floor() as i32, (r.top * s).floor() as i32, (r.right * s).ceil() as i32, (r.bottom * s).ceil() as i32]);
        }
        key
    }
}

/// Combine the bubble part of a region key into `hrgn`.
pub fn add_region(hrgn: HRGN, key: &[i32; 9]) {
    let [l, t, r, b, d, bl, bt, br, bb] = *key;
    if r <= l {
        return;
    }
    unsafe {
        let blob = CreateRoundRectRgn(l, t, r, b, d.max(1), d.max(1));
        CombineRgn(Some(hrgn), Some(hrgn), Some(blob), RGN_OR);
        let _ = DeleteObject(blob.into());
        if br > bl {
            let bridge = CreateRectRgn(bl, bt, br, bb);
            CombineRgn(Some(hrgn), Some(hrgn), Some(bridge), RGN_OR);
            let _ = DeleteObject(bridge.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_round_trip() {
        for s in [ToastStyle::Notch, ToastStyle::Bell, ToastStyle::Split, ToastStyle::Below] {
            assert_eq!(ToastStyle::parse(s.key()), s);
            assert_eq!(ToastStyle::LABELS[s.index()].is_empty(), false);
        }
        assert_eq!(ToastStyle::parse("junk"), ToastStyle::Notch);
        assert_eq!(ToastStyle::Below.next(), ToastStyle::Notch);
        assert_eq!(ToastStyle::Split.extra_width(), SPLIT_EXTRA);
    }

    #[test]
    fn hanging_blob_hides_its_top_corners() {
        let mut b = Bubble::default();
        b.aim_out(Kind::Bell, false, BELL, 420.0, 26.0);
        for s in b.springs() {
            s.snap(s.target);
        }
        let blob = b.blob(|_, _| 14.0, false).unwrap();
        assert_eq!(blob.l, 420.0 + GAP);
        assert_eq!(blob.t, -14.0);
        assert_eq!(blob.t + blob.h, BELL.1);
        // The top edge is square: the corner is above the window.
        assert!(blob.contains(blob.l + 0.5, 0.5));
        assert!(!blob.contains(blob.l + 0.5, BELL.1 - 0.5));
    }

    fn run(b: &mut Bubble, steps: usize) {
        for _ in 0..steps {
            for s in b.springs() {
                s.step(crate::spring::SUBSTEP);
            }
            b.settle();
        }
    }

    #[test]
    fn buds_then_grows_then_goes_back_the_same_way() {
        let mut b = Bubble::default();
        b.aim_out(Kind::Toast, false, SIZE_TOAST, 420.0, 26.0);
        // A bud first, with nothing showing yet.
        assert_eq!((b.w.target, b.h.target, b.a.target), (BUD.0, BUD.1, 0.0));
        run(&mut b, 2000);
        b.pinch();
        assert_eq!((b.w.target, b.h.target, b.a.target), (SIZE_TOAST.0, SIZE_TOAST.1, 1.0));
        run(&mut b, 2000);
        // Back: shrink to the bud where it is, then be drawn in.
        b.aim_in(420.0, 26.0);
        assert_eq!((b.l.target, b.w.target), (420.0 + GAP, BUD.0));
        run(&mut b, 10);
        assert!(b.kind.is_some() && !b.returning);
        run(&mut b, 2000);
        assert_eq!(b.kind, None);
    }
}
