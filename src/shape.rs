//! The notch's outline, built from three independent choices (all in the tray menu):
//! - **Shape:** a pill, or a half-sun (half an oval hanging from the top edge).
//! - **Ears:** Nusa's concave flares at the top corners, on either shape.
//! - **Roundness:** how round the bottom corners are (soft, round or full).
//!
//! Every outline is a rectangle whose top corners sit above the window and whose bottom corners
//! are elliptical with radii (rx, ry). The half-sun is the case rx = w/2, ry = h, so it eases
//! into an ordinary rounded panel when it opens just by easing the radii. The outline drives the
//! drawn body, the clip for everything inside it, the window region and the hover test, and the
//! half-sun lays its resting content along the curve instead of in lines.

use std::f32::consts::PI;
use std::mem::ManuallyDrop;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::IDWriteTextFormat;
use windows::Win32::Graphics::Gdi::*;
use windows::core::{Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

use crate::app::{App, Osd};
use crate::draw::{Align, CX, DIM, GREY, WHITE};
use crate::util::{rect, rgba, with_alpha};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Shape {
    #[default]
    Pill,
    /// Half an oval at rest; it opens into a rounded panel.
    Sun,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Roundness {
    Soft,
    #[default]
    Round,
    /// As round as the size allows: the open panel's bottom becomes a stadium.
    Full,
}

/// Half-sun sizes (width, height): at rest, with the mascot, live, and for quick OSDs. They're
/// half ovals about three times as wide as they are tall.
pub const SUN_IDLE: (f32, f32) = (64.0, 20.0);
pub const SUN_MASCOT: (f32, f32) = (104.0, 36.0);
pub const SUN_LIVE: (f32, f32) = (150.0, 50.0);
pub const SUN_OSD: (f32, f32) = (176.0, 58.0);
/// How far the half-sun's open panel keeps its curve (0 an ordinary rounded panel, 1 a half
/// oval): a dome whose bottom corners sweep wide, with the page tabs bent along it.
pub const SUN_DOME: f32 = 0.35;
/// For the updater's longer messages.
pub const SUN_WIDE: (f32, f32) = (236.0, 76.0);

impl Shape {
    /// The saved value; "nusa" was the pill with ears before ears became their own option.
    pub fn parse(s: &str) -> Self {
        if s == "sun" { Shape::Sun } else { Shape::Pill }
    }

    pub fn key(self) -> &'static str {
        match self {
            Shape::Pill => "pill",
            Shape::Sun => "sun",
        }
    }

    pub const LABELS: &'static [&'static str] = &["Pill", "Half-sun"];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn next(self) -> Self {
        match self {
            Shape::Pill => Shape::Sun,
            Shape::Sun => Shape::Pill,
        }
    }
}

impl Roundness {
    pub fn parse(s: &str) -> Self {
        match s {
            "soft" => Roundness::Soft,
            "full" => Roundness::Full,
            _ => Roundness::Round,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Roundness::Soft => "soft",
            Roundness::Round => "round",
            Roundness::Full => "full",
        }
    }

    pub const LABELS: &'static [&'static str] = &["Soft", "Round", "Full"];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn next(self) -> Self {
        match self {
            Roundness::Soft => Roundness::Round,
            Roundness::Round => Roundness::Full,
            Roundness::Full => Roundness::Soft,
        }
    }

    /// Bottom corner radius at this size. Round is Nusa's (14 → 32 as the panel grows).
    pub fn radius(self, w: f32, h: f32) -> f32 {
        let t = ((h - 30.0) / 110.0).clamp(0.0, 1.0);
        let r = match self {
            Roundness::Soft => 6.0 + 8.0 * t,
            Roundness::Round => 14.0 + 18.0 * t,
            Roundness::Full => f32::MAX,
        };
        r.min(h * 0.5).min(w * 0.5).max(0.0)
    }
}

/// The bottom corner radius at size (w, h): the preset's, or with `corner` set (not -1), the
/// studio's radius for the bar, growing with the outline the way Round does (14 → 32).
pub fn corner_radius(preset: Roundness, corner: i32, w: f32, h: f32) -> f32 {
    if corner < 0 {
        return preset.radius(w, h);
    }
    let t = ((h - 30.0) / 110.0).clamp(0.0, 1.0);
    (corner as f32 * (1.0 + 18.0 / 14.0 * t)).min(h * 0.5).min(w * 0.5).max(0.0)
}

/// Nusa's ear radius at height `h` (10 → 22 as the panel grows), kept within the outline.
pub fn ear_radius(h: f32) -> f32 {
    let t = ((h - 30.0) / 110.0).clamp(0.0, 1.0);
    (10.0 + 12.0 * t).min(h * 0.5).max(0.0)
}

/// One frame's outline in window DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub x: f32,
    pub w: f32,
    pub h: f32,
    pub rx: f32,
    pub ry: f32,
    /// Ear radius (0 without ears).
    pub e: f32,
    /// Where the top side is, and its corners' radius: 0 and 0 on an edge, where it's flat
    /// against the screen's edge; rounded on an island.
    pub y: f32,
    pub top: f32,
    /// How far each end (the start and the end along the edge) has squared up to wrap round a
    /// corner: 0 not at all, 1 square against both sides of the screen.
    pub sq: (f32, f32),
}

impl Outline {
    /// The same outline moved `d` inwards (ears keep their size).
    pub fn inset(&self, d: f32) -> Self {
        Self {
            x: self.x + d,
            w: (self.w - 2.0 * d).max(0.0),
            h: (self.h - d).max(0.0),
            rx: (self.rx - d).max(0.0),
            ry: (self.ry - d).max(0.0),
            e: self.e,
            y: if self.top > 0.0 { self.y + d } else { self.y },
            top: (self.top - d).max(0.0),
            sq: self.sq,
        }
    }

    /// Left edge of the body at height `y` (it curves in through the bottom corners).
    pub fn left_at(&self, y: f32) -> f32 {
        self.x + inward(self.rx, self.ry, self.h, y)
    }

    /// Bottom of the body at `x` (it rises through the bottom corners).
    pub fn bottom_at(&self, x: f32) -> f32 {
        let d = (x - self.x).min(self.x + self.w - x);
        if self.rx <= 0.0 || d >= self.rx {
            return self.h;
        }
        let k = ((self.rx - d.max(0.0)) / self.rx).min(1.0);
        self.h - self.ry * (1.0 - (1.0 - k * k).sqrt())
    }

    /// Height at which the ears meet the body (0 without ears).
    fn attach(&self) -> f32 {
        if self.e > 0.5 { self.e.min(self.h) } else { 0.0 }
    }

    /// Whether (px, py) is inside the body (the ears don't count).
    pub fn contains(&self, px: f32, py: f32) -> bool {
        if px < self.x || px > self.x + self.w || py < self.y || py > self.h {
            return false;
        }
        let top = self.h - self.ry;
        if py <= top || self.rx <= 0.0 || self.ry <= 0.0 {
            return true;
        }
        // Nearest corner centre. max/min rather than clamp: clamp panics when rx is w/2 and
        // rounding leaves its bounds a hair the wrong way round.
        let cx = px.max(self.x + self.rx).min(self.x + self.w - self.rx);
        let (dx, dy) = ((px - cx) / self.rx, (py - top) / self.ry);
        dx * dx + dy * dy <= 1.0
    }

    /// The outline as a path from the top-left (the left ear's tip) round to the top-right, and
    /// on an island on round its top too. Closed along the top, it's the body to fill; open, it's
    /// the rim.
    pub fn path(&self, dc: &ID2D1DeviceContext, closed: bool) -> Result<ID2D1PathGeometry> {
        let Outline { x, w, h, rx, ry, e, y, top, sq } = *self;
        let right = x + w;
        // Each end's free corner, squared off as far as that end has wrapped round a corner.
        let (rxl, ryl) = (rx * (1.0 - sq.0), ry * (1.0 - sq.0));
        let (rxr, ryr) = (rx * (1.0 - sq.1), ry * (1.0 - sq.1));
        let (side_l, side_r) = ((h - ryl).max(0.0), (h - ryr).max(0.0));
        let attach = self.attach();
        // Where the sides start: under the ears, or under an island's top corners.
        let start = if attach > 0.0 { attach } else { y + top };
        let xl = x + inward(rxl, ryl, h, start);
        let xr = right - inward(rxr, ryr, h, start);
        let v = |x: f32, y: f32| Vector2 { X: x, Y: y };
        let arc = |p: Vector2, ax: f32, ay: f32, dir| D2D1_ARC_SEGMENT {
            point: p,
            size: D2D_SIZE_F { width: ax.max(0.01), height: ay.max(0.01) },
            rotationAngle: 0.0,
            sweepDirection: dir,
            arcSize: D2D1_ARC_SIZE_SMALL,
        };
        let (cw, ccw) = (D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE);
        let begin = if closed { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW };
        unsafe {
            let g = dc.GetFactory()?.CreatePathGeometry()?;
            let sink = g.Open()?;
            if attach > 0.0 {
                sink.BeginFigure(v(xl - e, 0.0), begin);
                sink.AddArc(&arc(v(xl, attach), e, e, cw));
            } else {
                sink.BeginFigure(v(xl, start), begin);
            }
            if start < side_l {
                sink.AddLine(v(x, side_l));
            }
            sink.AddArc(&arc(v(x + rxl, h), rxl, ryl, ccw));
            if right - rxr > x + rxl {
                sink.AddLine(v(right - rxr, h));
            }
            if start < side_r {
                sink.AddArc(&arc(v(right, side_r), rxr, ryr, ccw));
                sink.AddLine(v(xr, start));
            } else {
                sink.AddArc(&arc(v(xr, start), rxr, ryr, ccw));
            }
            if attach > 0.0 {
                sink.AddArc(&arc(v(xr + e, 0.0), e, e, cw));
            }
            if top > 0.0 {
                sink.AddArc(&arc(v(right - top, y), top, top, ccw));
                if right - top > x + top {
                    sink.AddLine(v(x + top, y));
                }
                sink.AddArc(&arc(v(x, y + top), top, top, ccw));
            }
            sink.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
            sink.Close()?;
            Ok(g)
        }
    }
}

/// How far in from its side a body `h` tall is at height `y`, where it curves in through a bottom
/// corner of radii (rx, ry).
fn inward(rx: f32, ry: f32, h: f32, y: f32) -> f32 {
    let dy = y - (h - ry);
    if dy <= 0.0 || ry <= 0.0 {
        return 0.0;
    }
    let k = (dy / ry).min(1.0);
    rx * (1.0 - (1.0 - k * k).max(0.0).sqrt())
}

/// The lower half of an oval centred on (cx, cy), for laying things along the bottom of a
/// curve. Angles run like a clock face turned: 0 is the right end, 90 the lowest point, 180 the
/// left end.
#[derive(Clone, Copy)]
pub struct Curve {
    pub cx: f32,
    pub cy: f32,
    pub a: f32,
    pub b: f32,
}

impl Curve {
    fn at(&self, t: f32) -> (f32, f32) {
        (self.cx + self.a * t.cos(), self.cy + self.b * t.sin())
    }

    /// (angle, distance along the curve from the left end), sampled from π down to 0.
    fn lengths(&self) -> Vec<(f32, f32)> {
        const N: usize = 96;
        let mut out = Vec::with_capacity(N + 1);
        let (mut s, mut prev) = (0.0, self.at(PI));
        out.push((PI, 0.0));
        for i in 1..=N {
            let t = PI * (1.0 - i as f32 / N as f32);
            let p = self.at(t);
            s += ((p.0 - prev.0).powi(2) + (p.1 - prev.1).powi(2)).sqrt();
            out.push((t, s));
            prev = p;
        }
        out
    }

    fn angle_at(table: &[(f32, f32)], s: f32) -> f32 {
        let i = table.partition_point(|&(_, l)| l < s).clamp(1, table.len() - 1);
        let ((t0, l0), (t1, l1)) = (table[i - 1], table[i]);
        t0 + (t1 - t0) * ((s - l0) / (l1 - l0).max(1e-6)).clamp(0.0, 1.0)
    }

    fn length_at(table: &[(f32, f32)], t: f32) -> f32 {
        let i = table.partition_point(|&(tt, _)| tt > t).clamp(1, table.len() - 1);
        let ((t0, l0), (t1, l1)) = (table[i - 1], table[i]);
        l0 + (l1 - l0) * ((t - t0) / (t1 - t0)).clamp(0.0, 1.0)
    }
}

impl App {
    /// The notch's shape. Standing out from a side, the half-sun's curve would face the wrong
    /// way, so it's a pill there.
    pub fn shape(&self) -> Shape {
        if self.edge().side() { Shape::Pill } else { self.settings.shape }
    }

    /// This frame's outline, from the size springs.
    pub fn body_outline(&self) -> Outline {
        self.outline_aside(self.reach.aside())
    }

    /// Where the notch is, ignoring how far it has stepped aside for a window button.
    pub fn footprint(&self) -> Outline {
        self.outline_aside(0.0)
    }

    /// The outline with its height `aside` of the way down to a thin line along the top.
    fn outline_aside(&self, aside: f32) -> Outline {
        let s = self.intro.x.max(0.0);
        let (w, h) = ((self.w.x * s).max(0.0), (self.h.x * s).max(0.0));
        // Standing out from a side, what the notch shows is as tall as the notch is long, and as
        // wide as it is deep.
        let side = self.edge().side();
        let depth = if side { w } else { h };
        let depth = depth - (depth - ASIDE_H).max(0.0) * aside;
        let (w, h) = if side { (depth, h) } else { (w, depth) };
        let r = corner_radius(self.settings.roundness, self.settings.corner, w, h);
        let (rx, ry) = match self.shape() {
            Shape::Pill => (r, r),
            Shape::Sun => {
                let k = self.round.x.clamp(0.0, 1.0);
                (r + (w * 0.5 - r) * k, r + (h - r) * k)
            }
        };
        let (len, rx, ry) = if side { (h, ry, rx) } else { (w, rx, ry) };
        // Floating in a corner, it comes away from both sides, its top rounds like its bottom and
        // its ears fold away. Wrapping round one, the ears fold away too, so the outline is the
        // same seen from either edge.
        let float = self.mover.float.x.clamp(0.0, 1.0);
        let wrap = self.mover.wrap.x.clamp(0.0, 1.0);
        let e = if self.settings.ears { ear_radius(h) * (1.0 - float.max(wrap)) } else { 0.0 };
        let top = rx.min(ry).min(depth - ry).max(0.0) * float;
        let lift = crate::edge::GAP * float;
        let x = self.notch_along(len, float, wrap);
        Outline { x, w: len, h: lift + depth, rx, ry, e, y: lift, top, sq: self.wrapped_ends() }
    }

    /// Size to grow towards when the half-sun is chosen, or None to use the pill's.
    pub fn sun_size(&self, osd: Option<Osd>, hover: bool, live: bool) -> Option<(f32, f32)> {
        if self.shape() != Shape::Sun {
            return None;
        }
        match osd {
            Some(Osd::Toast | Osd::Prompt) => None,
            Some(Osd::Update) => Some(SUN_WIDE),
            Some(_) => Some(SUN_OSD),
            None if hover => None,
            None if live => Some(self.sun_live()),
            None if self.mascot_shown() => Some(SUN_MASCOT),
            None => Some(SUN_IDLE),
        }
    }

    /// The mascot lives in the resting notch only, and minimal mode keeps that notch small.
    pub fn mascot_shown(&self) -> bool {
        self.settings.mascot && !self.settings.minimal
    }

    /// Fill the body and clip everything drawn after it to the outline, all at `opacity`. Pair
    /// with `end_body` when it returns true.
    pub fn begin_body(&self, o: &Outline, opacity: f32) -> bool {
        let Some(path) = self.push_body(o, opacity) else { return false };
        unsafe {
            self.brush.SetColor(&rgba(0, 0, 0, 1.0));
            self.gfx.dc.FillGeometry(&path, &self.brush, None);
        }
        true
    }

    /// Clip to the outline at `opacity`; returns the outline's path. Pop with `end_body`.
    fn push_body(&self, o: &Outline, opacity: f32) -> Option<ID2D1PathGeometry> {
        let dc = &self.gfx.dc;
        let path = o.path(dc, true).ok()?;
        unsafe {
            let params = D2D1_LAYER_PARAMETERS1 {
                contentBounds: rect(o.x - o.e, 0.0, o.w + 2.0 * o.e, o.h),
                geometricMask: ManuallyDrop::new(path.cast().ok()),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: opacity.clamp(0.0, 1.0),
                opacityBrush: ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            dc.PushLayer(&params, None);
            drop(ManuallyDrop::into_inner(params.geometricMask));
        }
        Some(path)
    }

    /// While clicks pass through, the top edge stays solid with a light line under it: the place
    /// to push the pointer to open the notch. Under the line a dark keyline and a soft shadow, so
    /// it reads like the pointer does: light over dark windows, outlined over light or coloured
    /// ones. `k` fades it in and out.
    pub fn draw_edge_cue(&self, o: &Outline, k: f32) {
        if k < 0.01 || self.push_body(o, k).is_none() {
            return;
        }
        let dc = &self.gfx.dc;
        let (left, width) = (o.x - o.e, o.w + 2.0 * o.e);
        let pulse = 0.8 + 0.2 * (self.start.elapsed().as_secs_f32() * 3.0).sin();
        unsafe {
            self.brush.SetColor(&rgba(0, 0, 0, 1.0));
            dc.FillRectangle(&rect(left, 0.0, width, EDGE_BAND), &self.brush);
            // A soft shadow under the keyline, then the keyline, then the line itself.
            let under = EDGE_BAND + EDGE_LINE + EDGE_KEY;
            for i in 0..6 {
                let f = 1.0 - i as f32 / 6.0;
                self.brush.SetColor(&rgba(0, 0, 0, 0.3 * f * f));
                dc.FillRectangle(&rect(left, under + i as f32 * 1.5, width, 1.5), &self.brush);
            }
            self.brush.SetColor(&rgba(0, 0, 0, 0.8));
            dc.FillRectangle(&rect(left, EDGE_BAND + EDGE_LINE, width, EDGE_KEY), &self.brush);
            self.brush.SetColor(&with_alpha(EDGE_COLOR, pulse));
            dc.FillRectangle(&rect(left, EDGE_BAND, width, EDGE_LINE), &self.brush);
        }
        self.end_body();
    }

    /// A faint light rim: the resting notch saying a click here opens it.
    pub fn draw_lit_rim(&self, o: &Outline, k: f32) {
        if k < 0.01 {
            return;
        }
        let Ok(path) = o.inset(0.75).path(&self.gfx.dc, false) else { return };
        unsafe {
            self.brush.SetColor(&with_alpha(WHITE, 0.3 * k));
            self.gfx.dc.DrawGeometry(&path, &self.brush, 1.5, None);
        }
    }

    pub fn end_body(&self) {
        unsafe { self.gfx.dc.PopLayer() };
    }

    /// Track progress as a thin strip along the rim: it starts at the top-left, runs down and
    /// along the bottom, and has curved back up to the top-right when the track ends.
    pub fn draw_rim_progress(&self, color: D2D1_COLOR_F, frac: f32) {
        const WIDTH: f32 = 2.5;
        let alpha = self.canvas.alpha.get();
        if alpha < 0.01 || frac <= 0.002 {
            return;
        }
        let o = self.body_outline().inset(WIDTH / 2.0);
        let dc = &self.gfx.dc;
        let made = (|| -> Result<(ID2D1PathGeometry, ID2D1StrokeStyle)> {
            let path = o.path(dc, false)?;
            let len = unsafe { path.ComputeLength(None, 0.25)? };
            // Dash lengths are in stroke widths: one dash as long as the progress, then a gap
            // longer than the rest of the path.
            let dashes = [frac.min(1.0) * len / WIDTH, 2.0 * len / WIDTH + 1.0];
            let props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_FLAT,
                endCap: D2D1_CAP_STYLE_FLAT,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 1.0,
                dashStyle: D2D1_DASH_STYLE_CUSTOM,
                dashOffset: 0.0,
            };
            let style = unsafe { dc.GetFactory()?.CreateStrokeStyle(&props, Some(&dashes))? };
            Ok((path, style))
        })();
        if let Ok((path, style)) = made {
            unsafe {
                self.brush.SetColor(&with_alpha(color, alpha));
                dc.DrawGeometry(&path, &self.brush, WIDTH, &style);
            }
        }
    }

    /// Lay `s` glyph by glyph along `curve`, centred on its lowest point, reading left to right
    /// with each glyph turned to the curve and its top towards the centre. Text longer than the
    /// stretch from `from` to `to` degrees is cut short with an ellipsis.
    pub fn text_on_curve(&self, s: &str, fmt: &IDWriteTextFormat, curve: Curve, from: f32, to: f32, color: D2D1_COLOR_F) {
        let table = curve.lengths();
        let room = Curve::length_at(&table, to.to_radians()) - Curve::length_at(&table, from.to_radians());
        let mut glyphs: Vec<(String, f32)> = s
            .chars()
            .map(|c| {
                let g = c.to_string();
                let a = self.width(&g, fmt);
                (g, a)
            })
            .collect();
        let total = |g: &[(String, f32)]| g.iter().map(|x| x.1).sum::<f32>();
        if total(&glyphs) > room {
            let dots = self.width("…", fmt);
            while !glyphs.is_empty() && total(&glyphs) + dots > room {
                glyphs.pop();
            }
            while glyphs.last().is_some_and(|g| g.0.trim().is_empty()) {
                glyphs.pop();
            }
            glyphs.push(("…".to_string(), dots));
        }
        let dc = &self.gfx.dc;
        let mut base = Matrix3x2::identity();
        unsafe { dc.GetTransform(&mut base) };
        let mut at = Curve::length_at(&table, PI / 2.0) - total(&glyphs) / 2.0;
        for (g, a) in &glyphs {
            let t = Curve::angle_at(&table, at + a / 2.0);
            at += a;
            let (px, py) = curve.at(t);
            // Reading direction (left to right is decreasing t).
            let turn = (-curve.b * t.cos()).atan2(curve.a * t.sin()).to_degrees();
            unsafe { dc.SetTransform(&(Matrix3x2::rotation(turn) * Matrix3x2::translation(px, py) * base)) };
            self.text_at(g, fmt, rect(-a / 2.0 - 3.0, -20.0, a + 6.0, 40.0), color, Align::Centre);
        }
        unsafe { dc.SetTransform(&base) };
    }

    /// Arc along `curve` from `from` to `to` degrees, drawn left to right with round caps.
    pub fn lower_arc(&self, curve: Curve, from: f32, to: f32, width: f32, color: D2D1_COLOR_F) {
        if from - to < 0.5 {
            return;
        }
        let at = |deg: f32| {
            let (x, y) = curve.at(deg.to_radians());
            Vector2 { X: x, Y: y }
        };
        let made = unsafe {
            (|| -> Result<ID2D1PathGeometry> {
                let g = self.gfx.dc.GetFactory()?.CreatePathGeometry()?;
                let sink = g.Open()?;
                sink.BeginFigure(at(from), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: at(to),
                    size: D2D_SIZE_F { width: curve.a, height: curve.b },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                    arcSize: if from - to > 180.0 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close()?;
                Ok(g)
            })()
        };
        if let Ok(g) = made {
            unsafe {
                self.brush.SetColor(&with_alpha(color, self.canvas.alpha.get()));
                self.gfx.dc.DrawGeometry(&g, &self.brush, width, self.gfx.round_caps.as_ref());
            }
        }
    }

    /// The live activities on the half-sun. Music puts the album art in the middle and the title
    /// and artist along the rim; the others their value in the middle (a focus round's time left
    /// sweeping the rim). Any stacked with it are bands round the rim. `art` is false while the
    /// art is drawn on its own to grow into the open panel.
    pub fn draw_live_sun(&self, l: &crate::together::Layout, art: bool) {
        self.draw_sun_bands(&l.under);
        match l.lead {
            Some(crate::together::Activity::Music) => {}
            Some(a) => return self.draw_glance_sun(&self.glance(a)),
            None => return,
        }
        let fonts = &self.gfx.fonts;
        let Some(m) = &self.media else { return };
        if art {
            self.art(SUN_ART, SUN_ART_RADIUS);
        }
        let line = if m.artist.is_empty() { m.title.clone() } else { format!("{} · {}", m.title, m.artist) };
        self.text_on_curve(&line, &fonts.small, sun_rim(SUN_LIVE, 10.5), 165.0, 15.0, WHITE);
    }

    /// Quick OSDs on the half-sun: the icon in the middle, and either a gauge along the rim
    /// (volume, brightness) or the message along it.
    pub fn draw_osd_sun(&self, kind: Osd) {
        let fonts = &self.gfx.fonts;
        if kind == Osd::Update {
            // The message along the rim, the version under the icon.
            self.text_at(self.osd_icon, &fonts.icon, rect(CX - 16.0, 4.0, 32.0, 24.0), WHITE, Align::Centre);
            self.text_at(&self.osd_detail, &fonts.small, rect(CX - 50.0, 28.0, 100.0, 14.0), GREY, Align::Centre);
            self.text_on_curve(&self.osd_text, &fonts.osd, sun_rim(SUN_WIDE, 13.0), 170.0, 10.0, WHITE);
            return;
        }
        self.text_at(self.osd_icon, &fonts.icon, rect(CX - 16.0, 3.0, 32.0, 24.0), WHITE, Align::Centre);
        if kind.has_level() {
            let level = self.level.x.clamp(0.0, 1.0);
            let rim = sun_rim(SUN_OSD, 8.0);
            self.lower_arc(rim, 168.0, 12.0, 4.0, DIM);
            self.lower_arc(rim, 168.0, 168.0 - 156.0 * level.max(0.01), 4.0, WHITE);
            self.text_at(&self.osd_text, &fonts.osd, rect(CX - 30.0, 24.0, 60.0, 16.0), GREY, Align::Centre);
            return;
        }
        self.text_on_curve(&self.osd_text, &fonts.osd, sun_rim(SUN_OSD, 12.0), 168.0, 12.0, WHITE);
        if !self.osd_detail.is_empty() {
            self.text_at(&self.osd_detail, &fonts.small, rect(CX - 40.0, 22.0, 80.0, 14.0), GREY, Align::Centre);
        }
    }

    /// Window region for the outline, in pixels, plus the bubble beside it (`bubble`, from
    /// `bubble_region`). The top corners sit above the window.
    pub fn shape_region(&self, hwnd: HWND, o: &Outline, s: f32, bubble: [i32; 9]) -> [i32; 16] {
        // Squared up into a corner, the corners are only as round as the squarest end's.
        let round = 1.0 - o.sq.0.max(o.sq.1);
        let body = [
            (o.x * s).floor() as i32,
            // On an edge the top corners sit above the window, so the top is flat. On an island
            // they sit far enough above its top for its own (smaller) top corners to fit.
            if o.top > 0.0 { ((o.y - (o.ry - o.top).max(0.0)) * s).floor() as i32 } else { (-o.ry * s).floor() as i32 },
            ((o.x + o.w) * s).ceil() as i32 + 1,
            (o.h * s).ceil() as i32 + 1,
            (2.0 * o.rx * round * s).round() as i32,
            (2.0 * o.ry * round * s).round() as i32,
            (o.attach() * s).round() as i32,
        ];
        let mut key = [0; 16];
        key[..7].copy_from_slice(&body);
        key[7..].copy_from_slice(&bubble);
        if key == self.region {
            return key;
        }
        let [l, t, r, b, dx, dy, e] = body;
        // Laid out along the top edge, then turned onto the notch's edge.
        let edge = self.edge();
        let at = |rc| edge.rect_px(rc, s);
        let (dx, dy) = if edge.side() { (dy, dx) } else { (dx, dy) };
        unsafe {
            let (l, t, r, b) = at((l, t, r, b));
            let hrgn = CreateRoundRectRgn(l, t, r, b, dx.max(1), dy.max(1));
            let [l, _, r, ..] = body;
            if e > 0 {
                // Each ear: the square beside the body at the top minus the circle that carves
                // it. On the half-sun the body has already curved in where the ear meets it.
                let inner = ((o.left_at(o.attach()) - o.x) * s).round() as i32;
                for sx in [l + inner - e, r - 1 - inner] {
                    let cx = if sx < l + inner { sx } else { sx + e };
                    let (ql, qt, qr, qb) = at((sx, 0, sx + e, e));
                    let sq = CreateRectRgn(ql, qt, qr, qb);
                    let (cl, ct, cr, cb) = at((cx - e, 0, cx + e, 2 * e));
                    let circle = CreateEllipticRgn(cl, ct, cr, cb);
                    CombineRgn(Some(sq), Some(sq), Some(circle), RGN_DIFF);
                    CombineRgn(Some(hrgn), Some(hrgn), Some(sq), RGN_OR);
                    let _ = DeleteObject(sq.into());
                    let _ = DeleteObject(circle.into());
                }
            }
            crate::bubble::add_region(hrgn, &bubble);
            SetWindowRgn(hwnd, Some(hrgn), false);
        }
        key
    }
}

/// While clicks pass through: how much of the body is left showing, the solid band along the top
/// edge, and the colour of the line under it.
pub const SEE_THROUGH: f32 = 0.4;
/// How tall the notch is while it steps aside for a window button.
pub const ASIDE_H: f32 = 3.0;
const EDGE_BAND: f32 = 3.0;
/// The line, nearly white with a touch of blue, and the dark keyline under it.
const EDGE_COLOR: D2D1_COLOR_F = rgba(232, 242, 255, 1.0);
const EDGE_LINE: f32 = 1.5;
const EDGE_KEY: f32 = 1.0;

/// The half-sun's rim at size (w, h), moved `inset` inwards.
fn sun_rim((w, h): (f32, f32), inset: f32) -> Curve {
    Curve { cx: CX, cy: 0.0, a: w / 2.0 - inset, b: h - inset }
}

/// Where the album art sits on the live half-sun.
pub const SUN_ART: D2D_RECT_F = D2D_RECT_F { left: CX - 12.0, top: 5.0, right: CX + 12.0, bottom: 29.0 };
pub const SUN_ART_RADIUS: f32 = 12.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_round_trip() {
        for s in [Shape::Pill, Shape::Sun] {
            assert_eq!(Shape::parse(s.key()), s);
            assert_eq!(Shape::LABELS.len(), 2);
        }
        assert_eq!(Shape::parse("nusa"), Shape::Pill);
        for r in [Roundness::Soft, Roundness::Round, Roundness::Full] {
            assert_eq!(Roundness::parse(r.key()), r);
        }
        assert_eq!(Roundness::Full.next(), Roundness::Soft);
    }

    #[test]
    fn round_follows_nusa() {
        assert_eq!(Roundness::Round.radius(420.0, 140.0), 32.0);
        assert_eq!(Roundness::Round.radius(200.0, 30.0), 14.0);
        assert_eq!(Roundness::Full.radius(500.0, 172.0), 86.0);
        assert!(Roundness::Soft.radius(112.0, 14.0) <= 7.0);
        assert_eq!(ear_radius(140.0), 22.0);
    }

    #[test]
    fn half_oval_hover_follows_the_curve() {
        // 150 × 50 half oval at x = 245, with rx exactly w/2 (the case that crashed).
        let o = Outline { x: 245.0, w: 150.0, h: 50.0, rx: 75.0, ry: 50.0, e: 0.0, y: 0.0, top: 0.0, sq: (0.0, 0.0) };
        assert!(o.contains(320.0, 49.0));
        assert!(o.contains(250.0, 5.0));
        assert!(!o.contains(250.0, 45.0));
        assert!(!o.contains(396.0, 1.0));
        // Bounds a float hair apart must not panic.
        let odd = Outline { x: 245.1, w: 149.99997, h: 50.0, rx: 75.0, ry: 50.0, e: 0.0, y: 0.0, top: 0.0, sq: (0.0, 0.0) };
        assert!(odd.contains(320.0, 30.0));
        assert_eq!(o.left_at(0.0), 245.0);
        assert!((o.left_at(50.0) - 320.0).abs() < 1e-3);
        assert_eq!(o.bottom_at(320.0), 50.0);
        assert!(o.bottom_at(250.0) < 20.0);
        assert!((o.bottom_at(245.0) - 0.0).abs() < 1e-3);
    }

    #[test]
    fn curve_is_measured_evenly() {
        let c = Curve { cx: 0.0, cy: 0.0, a: 60.0, b: 30.0 };
        let table = c.lengths();
        let total = table.last().unwrap().1;
        let mid = Curve::length_at(&table, PI / 2.0);
        assert!((mid - total / 2.0).abs() < 0.5);
        assert!((Curve::angle_at(&table, mid) - PI / 2.0).abs() < 0.02);
    }
}
