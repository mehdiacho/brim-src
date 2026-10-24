//! The notch's outline: the classic pill, Nusa's flared shape, or a half-sun hanging from the
//! top edge. The outline drives the drawn body, the window region and the hover test, and the
//! half-sun lays its resting content out along arcs instead of lines.
//!
//! Every shape is a rectangle whose top corners sit above the window and whose bottom corners
//! are rounded by `r` (from `App::pill`). The half-sun is the case `r = w/2 = h`, so it morphs
//! into a rounded "dome" for the panel and popups just by easing `r`.

use std::f32::consts::PI;
use std::mem::ManuallyDrop;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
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
    /// Concave "ears" flare out at the top corners.
    Nusa,
    /// A semicircle at rest; the panel and popups become a dome.
    Sun,
}

/// Half-sun sizes (width, height): at rest, with the mascot, live, and for quick OSDs.
pub const SUN_IDLE: (f32, f32) = (48.0, 24.0);
pub const SUN_MASCOT: (f32, f32) = (88.0, 44.0);
pub const SUN_LIVE: (f32, f32) = (116.0, 58.0);
pub const SUN_OSD: (f32, f32) = (136.0, 68.0);

impl Shape {
    pub fn parse(s: &str) -> Self {
        match s {
            "nusa" => Shape::Nusa,
            "sun" => Shape::Sun,
            _ => Shape::Pill,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Shape::Pill => "pill",
            Shape::Nusa => "nusa",
            Shape::Sun => "sun",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Shape::Pill => "Pill",
            Shape::Nusa => "Flared",
            Shape::Sun => "Half-sun",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Shape::Pill => Shape::Nusa,
            Shape::Nusa => Shape::Sun,
            Shape::Sun => Shape::Pill,
        }
    }
}

/// Nusa's outline at height `h`: bottom radius and ear radius grow with the panel.
pub fn nusa_radii(w: f32, h: f32) -> (f32, f32) {
    let t = ((h - 30.0) / 110.0).clamp(0.0, 1.0);
    let r = (14.0 + 18.0 * t).min(h / 2.0).min(w / 2.0).max(0.0);
    let e = (10.0 + 12.0 * t).min(h - r).max(0.0);
    (r, e)
}

/// Whether (px, py) is inside a rect hanging from y = 0 with bottom corners rounded by `r`.
pub fn inside(px: f32, py: f32, x: f32, w: f32, h: f32, r: f32) -> bool {
    if px < x || px > x + w || py < 0.0 || py > h {
        return false;
    }
    if py <= h - r {
        return true;
    }
    let cx = px.clamp(x + r, x + w - r);
    let (dx, dy) = (px - cx, py - (h - r));
    dx * dx + dy * dy <= r * r
}

impl App {
    pub fn shape(&self) -> Shape {
        self.settings.shape
    }

    /// Ear radius of the flared shape (0 for the others).
    pub fn ear(&self) -> f32 {
        if self.shape() != Shape::Nusa {
            return 0.0;
        }
        let (_, w, h, _) = self.pill();
        nusa_radii(w, h).1
    }

    /// Bottom corner radius for the current shape at this size.
    pub fn corner(&self, w: f32, h: f32) -> f32 {
        match self.shape() {
            Shape::Pill => (h * 0.5).min(26.0),
            Shape::Nusa => nusa_radii(w, h).0,
            Shape::Sun => {
                let round = self.round.x.clamp(0.0, 1.0);
                let dome = (h * 0.5).min(w * 0.5);
                dome + (h.min(w * 0.5) - dome) * round
            }
        }
    }

    /// Size to grow towards when the half-sun is chosen, or None to keep the pill's.
    pub fn sun_size(&self, osd: Option<Osd>, hover: bool, live: bool) -> Option<(f32, f32)> {
        if self.shape() != Shape::Sun {
            return None;
        }
        match osd {
            Some(Osd::Toast) | Some(Osd::Prompt) | Some(Osd::Update) => None,
            Some(_) => Some(SUN_OSD),
            None if hover => None,
            None if live => Some(SUN_LIVE),
            None if self.settings.mascot => Some(SUN_MASCOT),
            None => Some(SUN_IDLE),
        }
    }

    /// Fill the body and start clipping content to it. Pair with `end_body`.
    pub fn begin_body(&self, x: f32, w: f32, h: f32, r: f32) {
        let dc = &self.gfx.dc;
        let black = rgba(0, 0, 0, 1.0);
        match self.shape() {
            Shape::Pill => self.fill(rect(x, -r, w, h + r), r, black),
            Shape::Nusa => match flared_path(dc, x, w, h, r, self.ear()) {
                Ok(g) => unsafe {
                    self.brush.SetColor(&black);
                    dc.FillGeometry(&g, &self.brush, None);
                },
                Err(_) => self.fill(rect(x, -r, w, h + r), r, black),
            },
            Shape::Sun => {
                self.fill(rect(x, -r, w, h + r), r, black);
                let rr = D2D1_ROUNDED_RECT { rect: rect(x, -r, w, h + r), radiusX: r, radiusY: r };
                let mask = unsafe { dc.GetFactory().and_then(|f| f.CreateRoundedRectangleGeometry(&rr)) };
                if let Ok(mask) = mask {
                    let params = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: rect(x, 0.0, w, h),
                        geometricMask: ManuallyDrop::new(Some(mask.cast().unwrap())),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2::identity(),
                        opacity: 1.0,
                        opacityBrush: ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                    };
                    unsafe { dc.PushLayer(&params, None) };
                    let _ = ManuallyDrop::into_inner(params.geometricMask);
                    return;
                }
            }
        }
        unsafe { dc.PushAxisAlignedClip(&rect(x, 0.0, w, h), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    }

    pub fn end_body(&self, layered: bool) {
        unsafe {
            if layered {
                self.gfx.dc.PopLayer();
            } else {
                self.gfx.dc.PopAxisAlignedClip();
            }
        }
    }

    /// Lay `s` glyph by glyph along the lower half of the circle centred on (cx, cy), reading
    /// left to right with each glyph turned to the tangent and its top towards the centre. Text
    /// longer than `span` radians is cut short with an ellipsis.
    pub fn text_on_arc(&self, s: &str, fmt: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat, cx: f32, cy: f32, radius: f32, span: f32, color: D2D1_COLOR_F) {
        let mut glyphs: Vec<(String, f32)> = s.chars().map(|c| {
            let g = c.to_string();
            let a = self.width(&g, fmt);
            (g, a)
        }).collect();
        let total = |g: &[(String, f32)]| g.iter().map(|x| x.1).sum::<f32>();
        let room = span * radius;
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
        let mut theta = PI / 2.0 + total(&glyphs) / radius / 2.0;
        for (g, a) in &glyphs {
            let mid = theta - a / 2.0 / radius;
            theta -= a / radius;
            let at = Matrix3x2::translation(cx + radius * mid.cos(), cy + radius * mid.sin());
            unsafe { dc.SetTransform(&(Matrix3x2::rotation((mid - PI / 2.0).to_degrees()) * at * base)) };
            self.text_at(g, fmt, rect(-a / 2.0 - 3.0, -20.0, a + 6.0, 40.0), color, Align::Centre);
        }
        unsafe { dc.SetTransform(&base) };
    }

    /// Arc along the lower half of a circle, from `from` to `to` degrees (0 = three o'clock,
    /// 90 = six o'clock), drawn left to right with round caps.
    pub fn lower_arc(&self, cx: f32, cy: f32, r: f32, from: f32, to: f32, width: f32, color: D2D1_COLOR_F) {
        if from - to < 0.5 {
            return;
        }
        let at = |deg: f32| {
            let t = deg.to_radians();
            Vector2 { X: cx + r * t.cos(), Y: cy + r * t.sin() }
        };
        let made = unsafe {
            (|| -> Result<ID2D1PathGeometry> {
                let g = self.gfx.dc.GetFactory()?.CreatePathGeometry()?;
                let sink = g.Open()?;
                sink.BeginFigure(at(from), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: at(to),
                    size: D2D_SIZE_F { width: r, height: r },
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

    /// The live activity on the half-sun: album art in the middle, the title along the rim, and
    /// the album colour filling from the left as the track plays. A focus round shows its clock
    /// with the remaining time sweeping the rim.
    pub fn draw_live_sun(&self) {
        let (w, _) = SUN_LIVE;
        let r = w / 2.0;
        let fonts = &self.gfx.fonts;
        let p = &self.pomodoro;
        self.draw_progress_glow();
        if p.running() {
            let c = p.mode.color();
            self.lower_arc(CX, 0.0, r - 6.0, 165.0, 15.0, 3.0, with_alpha(c, 0.25));
            self.lower_arc(CX, 0.0, r - 6.0, 165.0, 165.0 - 150.0 * p.fraction(), 3.0, c);
            self.text_at(&p.clock(), &fonts.osd, rect(CX - 40.0, 8.0, 80.0, 22.0), c, Align::Centre);
            return;
        }
        let Some(m) = &self.media else { return };
        let art = 26.0;
        self.art(rect(CX - art / 2.0, 6.0, art, art), art / 2.0);
        let line = if m.artist.is_empty() { m.title.clone() } else { format!("{} · {}", m.title, m.artist) };
        self.text_on_arc(&line, &fonts.small, CX, 0.0, r - 11.0, 2.3, WHITE);
    }

    /// Quick OSDs on the half-sun: the icon in the middle, and either a gauge along the rim
    /// (volume, brightness) or the message along it.
    pub fn draw_osd_sun(&self, kind: Osd) {
        let (w, _) = SUN_OSD;
        let r = w / 2.0;
        let fonts = &self.gfx.fonts;
        self.text_at(self.osd_icon, &fonts.icon, rect(CX - 16.0, 6.0, 32.0, 28.0), WHITE, Align::Centre);
        if kind.has_level() {
            let level = self.level.x.clamp(0.0, 1.0);
            self.lower_arc(CX, 0.0, r - 9.0, 160.0, 20.0, 4.0, DIM);
            self.lower_arc(CX, 0.0, r - 9.0, 160.0, 160.0 - 140.0 * level.max(0.01), 4.0, WHITE);
            self.text_at(&self.osd_text, &fonts.osd, rect(CX - 30.0, 30.0, 60.0, 18.0), GREY, Align::Centre);
            return;
        }
        self.text_on_arc(&self.osd_text, &fonts.osd, CX, 0.0, r - 12.0, 2.2, WHITE);
        if !self.osd_detail.is_empty() {
            self.text_at(&self.osd_detail, &fonts.small, rect(CX - 34.0, 30.0, 68.0, 16.0), GREY, Align::Centre);
        }
    }

    /// Window region for the outline, in pixels. The top corners sit above the window.
    pub fn shape_region(&self, hwnd: HWND, x: f32, w: f32, h: f32, r: f32, s: f32) -> (i32, i32, i32, i32, i32, i32) {
        let e = self.ear();
        let key = (
            (x * s).floor() as i32,
            (-r * s).floor() as i32,
            ((x + w) * s).ceil() as i32 + 1,
            (h * s).ceil() as i32 + 1,
            (2.0 * r * s).round() as i32,
            (e * s).round() as i32,
        );
        if key == self.region {
            return key;
        }
        let (l, t, rt, b, d, ep) = key;
        unsafe {
            let hrgn = CreateRoundRectRgn(l, t, rt, b, d, d);
            if ep > 0 {
                // Each ear: the square beside a top corner minus the circle that carves it.
                for (sx, cx) in [(l - ep, l - ep), (rt - 1, rt - 1 + ep)] {
                    let sq = CreateRectRgn(sx, 0, sx + ep, ep);
                    let circle = CreateEllipticRgn(cx - ep, 0, cx + ep, 2 * ep);
                    CombineRgn(Some(sq), Some(sq), Some(circle), RGN_DIFF);
                    CombineRgn(Some(hrgn), Some(hrgn), Some(sq), RGN_OR);
                    let _ = DeleteObject(sq.into());
                    let _ = DeleteObject(circle.into());
                }
            }
            SetWindowRgn(hwnd, Some(hrgn), false);
        }
        key
    }
}

/// Nusa's outline: concave quarter-arcs flaring out at the top corners, convex `r` corners at
/// the bottom.
fn flared_path(dc: &ID2D1DeviceContext, x: f32, w: f32, h: f32, r: f32, e: f32) -> Result<ID2D1PathGeometry> {
    let v = |x: f32, y: f32| Vector2 { X: x, Y: y };
    let arc = |p: Vector2, rad: f32, dir| D2D1_ARC_SEGMENT {
        point: p,
        size: D2D_SIZE_F { width: rad, height: rad },
        rotationAngle: 0.0,
        sweepDirection: dir,
        arcSize: D2D1_ARC_SIZE_SMALL,
    };
    let right = x + w;
    unsafe {
        let g = dc.GetFactory()?.CreatePathGeometry()?;
        let sink = g.Open()?;
        sink.BeginFigure(v(x - e, 0.0), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddArc(&arc(v(x, e), e, D2D1_SWEEP_DIRECTION_CLOCKWISE));
        sink.AddLine(v(x, h - r));
        sink.AddArc(&arc(v(x + r, h), r, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE));
        sink.AddLine(v(right - r, h));
        sink.AddArc(&arc(v(right, h - r), r, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE));
        sink.AddLine(v(right, e));
        sink.AddArc(&arc(v(right + e, 0.0), e, D2D1_SWEEP_DIRECTION_CLOCKWISE));
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        Ok(g)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_round_trip() {
        for s in [Shape::Pill, Shape::Nusa, Shape::Sun] {
            assert_eq!(Shape::parse(s.key()), s);
        }
        assert_eq!(Shape::parse("bogus"), Shape::Pill);
        assert_eq!(Shape::Sun.next(), Shape::Pill);
    }

    #[test]
    fn nusa_radii_follow_the_teardown() {
        // Collapsed: r 14 / ears 10 once the pill is tall enough; expanded at 140: 32 / 22.
        assert_eq!(nusa_radii(420.0, 140.0), (32.0, 22.0));
        let (r, e) = nusa_radii(200.0, 30.0);
        assert_eq!((r, e), (14.0, 10.0));
        // A thin pill clamps both to fit.
        let (r, e) = nusa_radii(112.0, 14.0);
        assert!(r <= 7.0 && e <= 14.0 - r);
    }

    #[test]
    fn half_sun_hover_follows_the_curve() {
        // Semicircle of radius 50 hanging from (50, 0).
        assert!(inside(50.0, 49.0, 0.0, 100.0, 50.0, 50.0));
        assert!(inside(10.0, 5.0, 0.0, 100.0, 50.0, 50.0));
        assert!(!inside(5.0, 45.0, 0.0, 100.0, 50.0, 50.0));
        assert!(!inside(101.0, 1.0, 0.0, 100.0, 50.0, 50.0));
    }
}
