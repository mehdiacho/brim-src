//! Scene drawing. Layers (live activity, expanded panel, OSD) are laid out against the window's
//! horizontal centre and cross-faded by their alpha springs, so the growing pill reveals them.

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::Result;
use windows_numerics::{Matrix3x2, Vector2};

use crate::app::{App, Button, Osd, SIZE_EXPANDED, SIZE_LIVE, SIZE_OSD, SIZE_TOAST, WIN_W};
use crate::media::ART_PX;
use crate::power::Battery;
use crate::util::{contains, mmss, rect, rgba, utf16, with_alpha};

const WHITE: D2D1_COLOR_F = rgba(255, 255, 255, 1.0);
const GREY: D2D1_COLOR_F = rgba(255, 255, 255, 0.6);
const DIM: D2D1_COLOR_F = rgba(255, 255, 255, 0.18);
const MARQUEE_GAP: f32 = 40.0;
const MARQUEE_SPEED: f32 = 28.0;

const CX: f32 = WIN_W / 2.0;

impl App {
    /// (left, width, height, corner radius) of the pill in DIPs.
    pub fn pill(&self) -> (f32, f32, f32, f32) {
        let s = self.intro.x.max(0.0);
        let w = (self.w.x * s).max(0.0);
        let h = (self.h.x * s).max(0.0);
        let r = (h * 0.5).min(26.0);
        ((WIN_W - w) / 2.0, w, h, r)
    }

    fn fill(&self, r: D2D_RECT_F, radius: f32, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&color);
            if radius > 0.0 {
                let rr = D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius };
                self.gfx.dc.FillRoundedRectangle(&rr, &self.brush);
            } else {
                self.gfx.dc.FillRectangle(&r, &self.brush);
            }
        }
    }

    fn text(&self, s: &str, fmt: &IDWriteTextFormat, r: D2D_RECT_F, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&color);
            self.gfx.dc.DrawText(&utf16(s), fmt, &r, &self.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    fn art(&self, r: D2D_RECT_F, radius: f32, alpha: f32) {
        let Some(brush) = &self.art else {
            self.fill(r, radius, with_alpha(DIM, alpha));
            self.text("\u{E8D6}", &self.gfx.fonts.icon, r, with_alpha(GREY, alpha));
            return;
        };
        let k = (r.right - r.left) / ART_PX as f32;
        unsafe {
            brush.SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: r.left, M32: r.top });
            brush.SetOpacity(alpha);
            let rr = D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius };
            self.gfx.dc.FillRoundedRectangle(&rr, brush);
        }
    }

    pub fn draw(&mut self) -> Result<()> {
        let dc = self.gfx.dc.clone();
        self.gfx.begin_frame()?;
        unsafe {
            dc.SetTransform(&Matrix3x2::identity());
            dc.Clear(Some(&D2D1_COLOR_F::default()));
        }
        let (x, w, h, r) = self.pill();
        if w >= 1.0 && h >= 1.0 {
            self.fill(rect(x, -r, w, h + r), r, rgba(0, 0, 0, 1.0));
            unsafe { dc.PushAxisAlignedClip(&rect(x, 0.0, w, h), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
            if self.a_live.x > 0.01 {
                self.draw_live(self.a_live.x.min(1.0));
            }
            if self.a_exp.x > 0.01 {
                self.draw_expanded(self.a_exp.x.min(1.0));
            }
            if self.a_osd.x > 0.01 {
                self.draw_osd(self.a_osd.x.min(1.0));
            }
            unsafe { dc.PopAxisAlignedClip() };
        }
        self.gfx.end_frame(self.present_interval())
    }

    /// Nusa presents every other vblank while collapsed and not hovered, and every vblank when
    /// hovered, expanded or showing an OSD.
    fn present_interval(&self) -> u32 {
        if self.hover || self.osd.is_some() { 1 } else { 2 }
    }

    fn draw_live(&self, a: f32) {
        let (w, h) = SIZE_LIVE;
        let left = CX - w / 2.0;
        self.art(rect(left + 5.0, 4.0, h - 8.0, h - 8.0), 4.0, a);

        // Four equaliser bars, animated while playing.
        let playing = self.media.as_ref().is_some_and(|m| m.playing);
        let t = self.start.elapsed().as_secs_f32();
        let (bw, gap, max, min) = (3.0, 2.5, 12.0, 3.0);
        let right = left + w - 9.0;
        for i in 0..4 {
            let level = if playing {
                let f = [7.3, 9.1, 6.2, 8.4][i];
                let p = [0.0, 1.7, 3.1, 4.6][i];
                0.5 + 0.5 * (t * f + p).sin() * (t * f * 0.37 + p).cos()
            } else {
                0.0
            };
            let bh = min + (max - min) * level.abs();
            let bx = right - (4 - i) as f32 * (bw + gap) + gap;
            self.fill(rect(bx, (h - bh) / 2.0, bw, bh), 1.5, with_alpha(self.accent, a));
        }
    }

    fn draw_expanded(&mut self, a: f32) {
        let (w, h) = SIZE_EXPANDED;
        let left = CX - w / 2.0;
        let fonts = &self.gfx.fonts;

        let Some(media) = self.media.clone() else {
            self.marquee = false;
            let (time, date) = &self.clock;
            self.text(time, &fonts.clock, rect(left + 28.0, 26.0, 300.0, 48.0), with_alpha(WHITE, a));
            self.text(date, &fonts.body, rect(left + 30.0, 76.0, 300.0, 20.0), with_alpha(GREY, a));
            self.text("Nothing playing", &fonts.small, rect(left + 30.0, h - 36.0, 300.0, 16.0), with_alpha(GREY, a * 0.7));
            self.draw_battery(left + w - 28.0 - 22.0, 26.0, 28.0, a);
            return;
        };

        let art = 100.0;
        self.art(rect(left + 22.0, (h - art) / 2.0, art, art), 12.0, a);

        let tx = left + 22.0 + art + 18.0;
        let tw = left + w - 22.0 - tx;
        self.draw_title(&media.title, tx, 20.0, tw, a);
        let fonts = &self.gfx.fonts;
        self.text(&media.artist, &fonts.body, rect(tx, 42.0, tw, 18.0), with_alpha(GREY, a));

        // Current lyric line, or the album when there are no synced lyrics.
        let pos = media.position_now();
        let line = self.lyrics.as_ref().and_then(|l| l.line_at(pos + 0.25).map(|i| l.lines[i].1.clone()));
        match line {
            Some(l) if l.is_empty() => self.text("\u{266A}", &fonts.body, rect(tx, 62.0, tw, 18.0), with_alpha(self.accent, a)),
            Some(l) => self.text(&l, &fonts.body, rect(tx, 62.0, tw, 18.0), with_alpha(self.accent, a)),
            None => self.text(&media.album, &fonts.small, rect(tx, 62.0, tw, 18.0), with_alpha(GREY, a * 0.7)),
        }

        // Progress.
        let frac = if media.duration > 0.0 { (pos / media.duration).clamp(0.0, 1.0) } else { 0.0 };
        self.fill(rect(tx, 90.0, tw, 4.0), 2.0, with_alpha(DIM, a));
        self.fill(rect(tx, 90.0, (tw * frac).max(4.0), 4.0), 2.0, with_alpha(WHITE, a));
        self.text(&mmss(pos), &fonts.small, rect(tx, 97.0, 60.0, 14.0), with_alpha(GREY, a));
        if media.duration > 0.0 {
            let rest = format!("-{}", mmss(media.duration - pos));
            unsafe { fonts.small.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING).ok() };
            self.text(&rest, &fonts.small, rect(tx + tw - 60.0, 97.0, 60.0, 14.0), with_alpha(GREY, a));
            unsafe { fonts.small.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING).ok() };
        }

        // Transport controls.
        for (button, r) in self.buttons() {
            if self.hot == Some(button) {
                let c = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
                let e = D2D1_ELLIPSE { point: Vector2 { X: c.0, Y: c.1 }, radiusX: 17.0, radiusY: 17.0 };
                unsafe {
                    self.brush.SetColor(&with_alpha(rgba(255, 255, 255, 0.14), a));
                    self.gfx.dc.FillEllipse(&e, &self.brush);
                }
            }
            let glyph = match button {
                Button::Prev => "\u{E892}",
                Button::PlayPause if media.playing => "\u{E769}",
                Button::PlayPause => "\u{E768}",
                Button::Next => "\u{E893}",
            };
            self.text(glyph, &self.gfx.fonts.icon_large, r, with_alpha(WHITE, a));
        }
    }

    /// Battery ring: an arc for the charge level around the percentage, or a bolt while charging.
    fn draw_battery(&mut self, x: f32, y: f32, size: f32, a: f32) {
        let Some(battery) = self.battery else { return };
        let r = size / 2.0 - 2.0;
        let c = Vector2 { X: x + size / 2.0, Y: y + size / 2.0 };
        if self.battery_ring.as_ref().is_none_or(|(b, _)| *b != battery) {
            self.battery_ring = ring(&self.gfx.dc, battery, c, r).ok().map(|g| (battery, g));
        }
        let colour = if battery.ac {
            rgba(120, 220, 140, 1.0)
        } else if battery.percent <= crate::power::LOW {
            rgba(255, 110, 90, 1.0)
        } else {
            WHITE
        };
        let e = D2D1_ELLIPSE { point: c, radiusX: r, radiusY: r };
        unsafe {
            self.brush.SetColor(&with_alpha(DIM, a));
            self.gfx.dc.DrawEllipse(&e, &self.brush, 2.5, None);
            if let Some((_, g)) = &self.battery_ring {
                self.brush.SetColor(&with_alpha(colour, a));
                self.gfx.dc.DrawGeometry(g, &self.brush, 2.5, None);
            }
        }
        let fonts = &self.gfx.fonts;
        let r = rect(x, y, size, size);
        if battery.ac {
            self.text("\u{E945}", &fonts.icon, r, with_alpha(colour, a));
        } else {
            unsafe { fonts.small.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER).ok() };
            self.text(&battery.percent.to_string(), &fonts.small, r, with_alpha(WHITE, a));
            unsafe { fonts.small.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING).ok() };
        }
    }

    fn draw_title(&mut self, title: &str, x: f32, y: f32, avail: f32, a: f32) {
        let stale = self.title_layout.as_ref().is_none_or(|(t, _, _)| t != title);
        if stale {
            let layout = unsafe { self.gfx.dwrite.CreateTextLayout(&utf16(title), &self.gfx.fonts.title, 10_000.0, 20.0) };
            self.title_layout = layout.ok().map(|l| {
                let mut m = DWRITE_TEXT_METRICS::default();
                unsafe { l.GetMetrics(&mut m).ok() };
                (title.to_string(), l, m.widthIncludingTrailingWhitespace)
            });
        }
        let Some((_, layout, width)) = &self.title_layout else { return };
        let width = *width;
        self.marquee = width > avail;
        let dc = &self.gfx.dc;
        unsafe {
            self.brush.SetColor(&with_alpha(WHITE, a));
            dc.PushAxisAlignedClip(&rect(x, y, avail, 20.0), D2D1_ANTIALIAS_MODE_ALIASED);
            if self.marquee {
                let period = width + MARQUEE_GAP;
                let off = (self.start.elapsed().as_secs_f32() * MARQUEE_SPEED) % period;
                for k in 0..2 {
                    let ox = x - off + k as f32 * period;
                    dc.DrawTextLayout(Vector2 { X: ox, Y: y }, layout, &self.brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
            } else {
                dc.DrawTextLayout(Vector2 { X: x, Y: y }, layout, &self.brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            dc.PopAxisAlignedClip();
        }
    }

    fn draw_osd(&self, a: f32) {
        let Some(kind) = self.osd else { return };
        if kind == Osd::Toast {
            return self.draw_toast(a);
        }
        let (w, h) = SIZE_OSD;
        let left = CX - w / 2.0;
        let fonts = &self.gfx.fonts;
        self.text(self.osd_icon, &fonts.icon, rect(left + 8.0, 0.0, 28.0, h), with_alpha(WHITE, a));
        if kind.has_level() {
            let (bx, bw) = (left + 42.0, w - 42.0 - 46.0);
            self.fill(rect(bx, h / 2.0 - 2.0, bw, 4.0), 2.0, with_alpha(DIM, a));
            self.fill(rect(bx, h / 2.0 - 2.0, (bw * self.level.x.clamp(0.0, 1.0)).max(4.0), 4.0), 2.0, with_alpha(WHITE, a));
            self.text(&self.osd_text, &fonts.osd, rect(left + w - 38.0, 0.0, 30.0, h), with_alpha(GREY, a));
            return;
        }
        let detail_w = if self.osd_detail.is_empty() { 0.0 } else { 96.0 };
        self.text(&self.osd_text, &fonts.osd, rect(left + 42.0, 0.0, w - 54.0 - detail_w, h), with_alpha(WHITE, a));
        if detail_w > 0.0 {
            unsafe { fonts.body.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING).ok() };
            self.text(&self.osd_detail, &fonts.body, rect(left + w - 14.0 - detail_w, 0.0, detail_w, h), with_alpha(GREY, a));
            unsafe { fonts.body.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING).ok() };
        }
    }

    fn draw_toast(&self, a: f32) {
        let Some(t) = &self.toast else { return };
        let (w, h) = SIZE_TOAST;
        let left = CX - w / 2.0;
        let fonts = &self.gfx.fonts;
        self.fill(rect(left + 14.0, (h - 32.0) / 2.0, 32.0, 32.0), 9.0, with_alpha(DIM, a));
        self.text(self.osd_icon, &fonts.icon, rect(left + 14.0, (h - 32.0) / 2.0, 32.0, 32.0), with_alpha(WHITE, a));
        let (tx, tw) = (left + 58.0, w - 58.0 - 18.0);
        self.text(&t.app, &fonts.small, rect(tx, 8.0, tw, 14.0), with_alpha(GREY, a));
        self.text(&t.title, &fonts.osd, rect(tx, 22.0, tw, 18.0), with_alpha(WHITE, a));
        self.text(&t.body, &fonts.small, rect(tx, 40.0, tw, 16.0), with_alpha(GREY, a));
    }

    /// Transport button hit rectangles in window DIPs (only meaningful while expanded with media).
    pub fn buttons(&self) -> [(Button, D2D_RECT_F); 3] {
        let (w, h) = SIZE_EXPANDED;
        let left = CX - w / 2.0;
        let tx = left + 22.0 + 100.0 + 18.0;
        let mid = (tx + left + w - 22.0) / 2.0;
        let cy = h - 26.0;
        let r = |dx: f32| rect(mid + dx - 18.0, cy - 16.0, 36.0, 32.0);
        [(Button::Prev, r(-52.0)), (Button::PlayPause, r(0.0)), (Button::Next, r(52.0))]
    }

    pub fn button_at(&self, x: f32, y: f32) -> Option<Button> {
        if !self.hover || self.osd.is_some() || self.media.is_none() {
            return None;
        }
        self.buttons().into_iter().find(|(_, r)| contains(r, x, y)).map(|(b, _)| b)
    }
}

/// Clockwise arc from twelve o'clock covering the charge level.
fn ring(dc: &ID2D1DeviceContext, b: Battery, c: Vector2, r: f32) -> Result<ID2D1PathGeometry> {
    let sweep = (b.percent as f32 * 3.6).min(359.9).to_radians();
    unsafe {
        let geometry = dc.GetFactory()?.CreatePathGeometry()?;
        let sink = geometry.Open()?;
        sink.BeginFigure(Vector2 { X: c.X, Y: c.Y - r }, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: Vector2 { X: c.X + r * sweep.sin(), Y: c.Y - r * sweep.cos() },
            size: D2D_SIZE_F { width: r, height: r },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if sweep > std::f32::consts::PI { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        Ok(geometry)
    }
}
