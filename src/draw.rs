//! Scene drawing. Layers (live activity, expanded panel, OSD) are laid out against the window's
//! horizontal centre and cross-faded by their alpha springs, so the growing pill reveals them.
//!
//! Drawing is immediate-mode: every helper multiplies its colour by the current layer's alpha
//! (`App::alpha`), and clickable things register their rectangle with `App::hit` as they're drawn,
//! so hit-testing always matches what's on screen.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

use crate::app::{App, Hit, Osd, PAGES, Page, SIZE_EXPANDED, SIZE_LIVE, SIZE_LYRIC, SIZE_OSD, SIZE_PROMPT, SIZE_TOAST, WIN_W};
use crate::media::{ART_PX, Repeat};
use crate::shape::{SEE_THROUGH, SUN_ART, SUN_ART_RADIUS, SUN_DOME, Shape};
use crate::together::Activity;
use crate::util::{contains, mmss, rect, rgba, utf16, with_alpha};

pub const WHITE: D2D1_COLOR_F = rgba(255, 255, 255, 1.0);
pub const GREY: D2D1_COLOR_F = rgba(255, 255, 255, 0.6);
pub const DIM: D2D1_COLOR_F = rgba(255, 255, 255, 0.18);
pub const FAINT: D2D1_COLOR_F = rgba(255, 255, 255, 0.08);
/// Resting fill of a plain button.
pub const CHIP: D2D1_COLOR_F = rgba(255, 255, 255, 0.11);
pub const RED: D2D1_COLOR_F = rgba(255, 98, 86, 1.0);
pub const GREEN: D2D1_COLOR_F = rgba(92, 210, 120, 1.0);
const MARQUEE_GAP: f32 = 40.0;
const MARQUEE_SPEED: f32 = 28.0;

/// Side of the album art on the open media page.
const MEDIA_ART: f32 = 88.0;
/// Its side once the page is split for the lyrics.
const SPLIT_ART: f32 = 56.0;
pub const CX: f32 = WIN_W / 2.0;
pub const PAD: f32 = 36.0;
/// The width setting (`Settings::bar_width`), DIPs, kept here so every page can lay itself out
/// against the panel's edges without the settings to hand.
static WIDEN: AtomicI32 = AtomicI32::new(0);

pub fn set_widen(w: i32) {
    WIDEN.store(w, Ordering::Relaxed);
}

/// How much wider than usual the notch is set to be (below zero, narrower).
pub fn widen() -> f32 {
    WIDEN.load(Ordering::Relaxed) as f32
}

/// The height setting (`Settings::bar_height`), DIPs, kept here like the width.
static TALLER: AtomicI32 = AtomicI32::new(0);

pub fn set_taller(h: i32) {
    TALLER.store(h, Ordering::Relaxed);
}

/// The bar's height: the live notch's, moved by the height setting.
pub fn bar_h() -> f32 {
    SIZE_LIVE.1 + TALLER.load(Ordering::Relaxed) as f32
}

/// The open panel's width, before the lyrics column widens it.
pub fn panel_w() -> f32 {
    SIZE_EXPANDED.0 + widen()
}

/// Left and right edges of the content column, inside the open panel's padding.
pub fn cl() -> f32 {
    CX - panel_w() / 2.0 + PAD
}

pub fn cr() -> f32 {
    CX + panel_w() / 2.0 - PAD
}

/// Vertical centre of the page arrows.
pub const MID_Y: f32 = 90.0;
/// The record at the bar's right end, the art on it, and the ring round it that fills up as the
/// song plays.
const DISC_R: f32 = 8.5;
const LABEL_R: f32 = 6.0;
const RING_R: f32 = 11.0;
/// The bar's parts sit `BAR_GAP` apart, `BAR_PAD` in from its ends (`RECORD_PAD` beside the
/// record, which sits in the rounded end).
pub const BAR_GAP: f32 = 8.0;
pub const BAR_PAD: f32 = 12.0;
pub const RECORD_PAD: f32 = 2.0;
pub const BAR_MIN_W: f32 = 72.0;
/// The battery's body, without its nub.
const BATTERY_W: f32 = 22.0;
const BATTERY_H: f32 = 12.0;
/// Room for the times either side of the progress line.
const TIME_W: f32 = 40.0;
/// The page tabs: their centre line, an icon's width, the space between tabs, the capsule's
/// height, and the room after an open tab's name.
const TAB_Y: f32 = SIZE_EXPANDED.1 - 16.0;
const TAB_W: f32 = 30.0;
const TAB_GAP: f32 = 4.0;
const TAB_H: f32 = 22.0;
const TAB_NAME_PAD: f32 = 10.0;
/// How far the tab row's ends rise on the half-sun's dome.
const TAB_BEND: f32 = 9.0;
/// The unread dot on the Notifications tab.
const UNREAD_R: f32 = 3.0;

/// Middle of the record at the right end of a bar `w` wide.
fn record_centre(w: f32) -> (f32, f32) {
    (CX + w / 2.0 - RECORD_PAD - RING_R - 1.0, bar_h() / 2.0)
}

/// What the collapsed bar can show, left to right.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BarPart {
    Battery,
    Clock,
    Record,
    /// A module from the notch studio.
    Module(crate::modules::Kind),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Align {
    Left,
    Centre,
    Right,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Style {
    Plain,
    /// Filled with a colour (the selected or primary action).
    Tint(D2D1_COLOR_F),
    /// Disabled: drawn faint and doesn't register a hit.
    Ghost,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Icon {
    Glyph(&'static str),
    /// A water drop, drawn as a path.
    Drop,
}

impl Page {
    /// The glyph on its tab.
    fn icon(self) -> Icon {
        match self {
            Page::Media => Icon::Glyph("\u{E8D6}"),
            Page::Focus => Icon::Glyph("\u{E916}"),
            Page::Water => Icon::Drop,
            Page::Shelf => Icon::Glyph("\u{E7B8}"),
            Page::Todo => Icon::Glyph("\u{E9D5}"),
            Page::History => Icon::Glyph("\u{EA8F}"),
            Page::Studio => Icon::Glyph("\u{E771}"),
        }
    }
}

/// Per-frame drawing state behind `&self`, so page code can stay `&self`.
#[derive(Default)]
pub struct Canvas {
    pub alpha: std::cell::Cell<f32>,
    /// Horizontal offset of the sliding page, added to registered hit rectangles.
    pub off_x: std::cell::Cell<f32>,
    /// Vertical offset, for the notification in the bubble under the notch.
    pub off_y: std::cell::Cell<f32>,
    pub hits_on: std::cell::Cell<bool>,
    pub hits: std::cell::RefCell<Vec<(Hit, D2D_RECT_F)>>,
    /// The album art is drawn once, on its own, moving between the live notch and the open
    /// panel; the layers leave it out.
    pub shared_art: std::cell::Cell<bool>,
    /// From the content frame to the window this frame (see `edge.rs`): transforms set while
    /// drawing are made on top of it.
    pub base: std::cell::Cell<Matrix3x2>,
    widths: std::cell::RefCell<HashMap<(String, usize), f32>>,
}

impl Canvas {
    /// Drop the measured widths, for text formats that were made again.
    pub fn forget_widths(&self) {
        self.widths.borrow_mut().clear();
    }
}

impl App {
    /// (left, width, height, smaller corner radius) of the notch in DIPs.
    pub fn pill(&self) -> (f32, f32, f32, f32) {
        let o = self.body_outline();
        (o.x, o.w, o.h, o.rx.min(o.ry))
    }

    pub fn a(&self, c: D2D1_COLOR_F) -> D2D1_COLOR_F {
        with_alpha(c, self.canvas.alpha.get())
    }

    pub fn fill(&self, r: D2D_RECT_F, radius: f32, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&self.a(color));
            if radius > 0.0 {
                let rr = D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius };
                self.gfx.dc.FillRoundedRectangle(&rr, &self.brush);
            } else {
                self.gfx.dc.FillRectangle(&r, &self.brush);
            }
        }
    }

    pub fn outline(&self, r: D2D_RECT_F, radius: f32, color: D2D1_COLOR_F, width: f32) {
        unsafe {
            self.brush.SetColor(&self.a(color));
            let rr = D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius };
            self.gfx.dc.DrawRoundedRectangle(&rr, &self.brush, width, None);
        }
    }

    pub fn line(&self, x0: f32, y0: f32, x1: f32, y1: f32, color: D2D1_COLOR_F, width: f32) {
        unsafe {
            self.brush.SetColor(&self.a(color));
            self.gfx.dc.DrawLine(Vector2 { X: x0, Y: y0 }, Vector2 { X: x1, Y: y1 }, &self.brush, width, None);
        }
    }

    pub fn text(&self, s: &str, fmt: &IDWriteTextFormat, r: D2D_RECT_F, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&self.a(color));
            self.gfx.dc.DrawText(&utf16(s), fmt, &r, &self.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    /// `text`, with emoji in their own colours: for what the user types.
    pub fn typed_text(&self, s: &str, fmt: &IDWriteTextFormat, r: D2D_RECT_F, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&self.a(color));
            self.gfx.dc.DrawText(&utf16(s), fmt, &r, &self.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    /// Text whose emoji keep their own colours (plain `text` draws them in `color`).
    pub fn color_text(&self, s: &str, fmt: &IDWriteTextFormat, r: D2D_RECT_F, color: D2D1_COLOR_F, align: Align) {
        let a = match align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Centre => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        };
        unsafe {
            let before = fmt.GetTextAlignment();
            let before_v = fmt.GetParagraphAlignment();
            let _ = fmt.SetTextAlignment(a);
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            self.brush.SetColor(&self.a(color));
            self.gfx.dc.DrawText(&utf16(s), fmt, &r, &self.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, DWRITE_MEASURING_MODE_NATURAL);
            let _ = fmt.SetTextAlignment(before);
            let _ = fmt.SetParagraphAlignment(before_v);
        }
    }

    pub fn text_at(&self, s: &str, fmt: &IDWriteTextFormat, r: D2D_RECT_F, color: D2D1_COLOR_F, align: Align) {
        let a = match align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Centre => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        };
        unsafe {
            let before = fmt.GetTextAlignment();
            let _ = fmt.SetTextAlignment(a);
            self.text(s, fmt, r, color);
            let _ = fmt.SetTextAlignment(before);
        }
    }

    /// Advance width of `s` in `fmt`, cached.
    pub fn width(&self, s: &str, fmt: &IDWriteTextFormat) -> f32 {
        let key = (s.to_string(), fmt.as_raw() as usize);
        if let Some(w) = self.canvas.widths.borrow().get(&key) {
            return *w;
        }
        let w = unsafe {
            self.gfx.dwrite.CreateTextLayout(&utf16(s), fmt, 10_000.0, 100.0).ok().map_or(0.0, |l| {
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = l.GetMetrics(&mut m);
                m.widthIncludingTrailingWhitespace
            })
        };
        let mut cache = self.canvas.widths.borrow_mut();
        if cache.len() > 512 {
            cache.clear();
        }
        cache.insert(key, w);
        w
    }

    pub fn circle(&self, cx: f32, cy: f32, r: f32, color: D2D1_COLOR_F) {
        let e = D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: r, radiusY: r };
        unsafe {
            self.brush.SetColor(&self.a(color));
            self.gfx.dc.FillEllipse(&e, &self.brush);
        }
    }

    pub fn ring(&self, cx: f32, cy: f32, r: f32, width: f32, color: D2D1_COLOR_F) {
        let e = D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: r, radiusY: r };
        unsafe {
            self.brush.SetColor(&self.a(color));
            self.gfx.dc.DrawEllipse(&e, &self.brush, width, None);
        }
    }

    /// Clockwise arc from twelve o'clock covering `frac` of the circle, with round caps.
    pub fn arc(&self, cx: f32, cy: f32, r: f32, frac: f32, width: f32, color: D2D1_COLOR_F) {
        if frac <= 0.001 {
            return;
        }
        if frac >= 0.999 {
            return self.ring(cx, cy, r, width, color);
        }
        let Ok(g) = arc_geometry(&self.gfx.dc, Vector2 { X: cx, Y: cy }, r, frac) else { return };
        unsafe {
            self.brush.SetColor(&self.a(color));
            let style = self.gfx.round_caps.as_ref();
            self.gfx.dc.DrawGeometry(&g, &self.brush, width, style);
        }
    }

    /// Register a clickable rectangle for the layer being drawn.
    pub fn hit(&self, h: Hit, r: D2D_RECT_F) {
        if self.canvas.hits_on.get() {
            let (dx, dy) = (self.canvas.off_x.get(), self.canvas.off_y.get());
            self.canvas.hits.borrow_mut().push((h, D2D_RECT_F { left: r.left + dx, right: r.right + dx, top: r.top + dy, bottom: r.bottom + dy }));
        }
    }

    pub fn hot(&self, h: Hit) -> bool {
        self.hot == Some(h)
    }

    /// Topmost registered hit under the point.
    pub fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        self.canvas.hits.borrow().iter().rev().find(|(_, r)| contains(r, x, y)).map(|(h, _)| *h)
    }

    pub fn icon(&self, icon: Icon, cx: f32, cy: f32, size: f32, color: D2D1_COLOR_F) {
        match icon {
            Icon::Glyph(g) => {
                let fonts = &self.gfx.fonts;
                let f = if size < 12.0 { &fonts.icon_small } else if size < 17.0 { &fonts.icon } else { &fonts.icon_large };
                self.text_at(g, f, rect(cx - size, cy - size, 2.0 * size, 2.0 * size), color, Align::Centre);
            }
            Icon::Drop => self.drop_icon(cx, cy, size, color),
        }
    }

    /// A water drop of height `h` centred on (cx, cy).
    pub fn drop_icon(&self, cx: f32, cy: f32, h: f32, color: D2D1_COLOR_F) {
        let r = h * 0.36;
        let (top, by) = (cy - h / 2.0, cy + h / 2.0 - r);
        let made = unsafe {
            (|| -> Result<ID2D1PathGeometry> {
                let g = self.gfx.dc.GetFactory()?.CreatePathGeometry()?;
                let sink = g.Open()?;
                sink.BeginFigure(Vector2 { X: cx, Y: top }, D2D1_FIGURE_BEGIN_FILLED);
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: Vector2 { X: cx + r * 0.25, Y: top + h * 0.3 },
                    point2: Vector2 { X: cx + r, Y: by - r * 0.4 },
                    point3: Vector2 { X: cx + r, Y: by },
                });
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: Vector2 { X: cx - r, Y: by },
                    size: D2D_SIZE_F { width: r, height: r },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                });
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: Vector2 { X: cx - r, Y: by - r * 0.4 },
                    point2: Vector2 { X: cx - r * 0.25, Y: top + h * 0.3 },
                    point3: Vector2 { X: cx, Y: top },
                });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                sink.Close()?;
                Ok(g)
            })()
        };
        if let Ok(g) = made {
            unsafe {
                self.brush.SetColor(&self.a(color));
                self.gfx.dc.FillGeometry(&g, &self.brush, None);
            }
        }
    }

    /// Rounded button with an optional icon and a label; registers `h` unless it's a ghost.
    pub fn pill_button(&self, h: Hit, r: D2D_RECT_F, icon: Option<Icon>, label: &str, style: Style) {
        let hot = self.hot(h) && style != Style::Ghost;
        let radius = (r.bottom - r.top) / 2.0;
        let (bg, fg) = match style {
            Style::Plain => (if hot { rgba(255, 255, 255, 0.2) } else { CHIP }, WHITE),
            Style::Tint(c) => (if hot { with_alpha(c, 0.8) } else { with_alpha(c, 0.62) }, WHITE),
            Style::Ghost => (rgba(255, 255, 255, 0.05), rgba(255, 255, 255, 0.3)),
        };
        self.fill(r, radius, bg);
        let fonts = &self.gfx.fonts;
        let cy = (r.top + r.bottom) / 2.0;
        match icon {
            Some(i) => {
                let lw = self.width(label, &fonts.label);
                let total = 14.0 + 6.0 + lw;
                let x0 = (r.left + r.right) / 2.0 - total / 2.0;
                self.icon(i, x0 + 7.0, cy, if i == Icon::Drop { 13.0 } else { 7.0 }, fg);
                self.text(label, &fonts.label, rect(x0 + 20.0, r.top, lw + 2.0, r.bottom - r.top), fg);
            }
            None => self.text_at(label, &fonts.label, r, fg, Align::Centre),
        }
        if style != Style::Ghost {
            self.hit(h, r);
        }
    }

    /// Circular icon button.
    pub fn round_button(&self, h: Hit, cx: f32, cy: f32, radius: f32, glyph: &'static str, fill: D2D1_COLOR_F) {
        let fill = if self.hot(h) { D2D1_COLOR_F { a: (fill.a + 0.12).min(1.0), ..fill } } else { fill };
        let fill = if self.hot(h) && fill.a >= 0.99 { with_alpha(fill, 0.85) } else { fill };
        self.circle(cx, cy, radius, fill);
        self.icon(Icon::Glyph(glyph), cx, cy, (radius * 0.62).max(6.0), WHITE);
        self.hit(h, rect(cx - radius, cy - radius, 2.0 * radius, 2.0 * radius));
    }

    /// On/off switch with a glyph on its knob.
    pub fn toggle_switch(&self, h: Hit, r: D2D_RECT_F, on: bool, tint: D2D1_COLOR_F, glyph: &'static str) {
        let ht = r.bottom - r.top;
        let track = if on { with_alpha(tint, 0.7) } else if self.hot(h) { rgba(255, 255, 255, 0.24) } else { DIM };
        self.fill(r, ht / 2.0, track);
        let kr = ht / 2.0 - 2.5;
        let kx = if on { r.right - ht / 2.0 } else { r.left + ht / 2.0 };
        let cy = (r.top + r.bottom) / 2.0;
        self.circle(kx, cy, kr, if on { WHITE } else { rgba(220, 222, 228, 1.0) });
        self.icon(Icon::Glyph(glyph), kx, cy, 5.5, if on { with_alpha(tint, 1.0) } else { rgba(40, 42, 46, 1.0) });
        self.hit(h, r);
    }

    pub fn art(&self, r: D2D_RECT_F, radius: f32) {
        self.art_turned(r, radius, 0.0);
    }

    /// The album art turned by `angle` radians about its middle (the record's label).
    fn art_turned(&self, r: D2D_RECT_F, radius: f32, angle: f32) {
        let Some(brush) = &self.art else {
            self.fill(r, radius, DIM);
            self.text_at("\u{E8D6}", &self.gfx.fonts.icon, r, GREY, Align::Centre);
            return;
        };
        let k = (r.right - r.left) / ART_PX as f32;
        let (sin, cos) = angle.sin_cos();
        let (hw, hh) = ((r.right - r.left) / 2.0, (r.bottom - r.top) / 2.0);
        let (dx, dy) = (-hw * cos + hh * sin + r.left + hw, -hw * sin - hh * cos + r.top + hh);
        unsafe {
            brush.SetTransform(&Matrix3x2 { M11: k * cos, M12: k * sin, M21: -k * sin, M22: k * cos, M31: dx, M32: dy });
            brush.SetOpacity(self.canvas.alpha.get());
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
        self.canvas.hits.borrow_mut().clear();
        self.canvas.off_x.set(0.0);
        let o = self.body_outline();
        let see = self.see_through.x.clamp(0.0, 1.0);
        // The outline is drawn in the edge frame and what it shows in the content frame.
        let (frame, content) = (self.edge().matrix(), self.content_matrix(&o));
        self.canvas.base.set(content);
        unsafe { dc.SetTransform(&frame) };
        // The bubble and its bridge go under the notch, so the notch's own edge stays on top.
        self.fill_bubble(&o);
        if o.w >= 1.0 && o.h >= 1.0 && self.begin_body(&o, 1.0 - (1.0 - SEE_THROUGH) * see) {
            unsafe { dc.SetTransform(&content) };
            self.canvas.alpha.set(1.0);
            self.canvas.hits_on.set(false);
            self.canvas.shared_art.set(self.art_morphs());
            // The resting layer gives way to the sum of the others, so it can't peek through
            // while one fades out and the next fades in.
            let rest = 1.0 - (self.a_live.x + self.a_exp.x + self.a_osd.x).clamp(0.0, 1.0);
            // Stepped aside for a window button, the notch is only a line: what it shows fades.
            let calm = 1.0 - self.reach.aside();
            if rest * calm > 0.01 {
                self.layer(rest * calm, false);
                self.draw_idle_glow(self.mascot.glow.x);
                if self.mascot_shown() {
                    self.draw_mascot();
                } else if !self.settings.minimal && self.shape() != Shape::Sun {
                    self.draw_bar(false);
                }
            }
            if self.a_live.x > 0.01 {
                // On the way out it clears quickly, so its text isn't left over the growing panel.
                let fading = if self.a_live.target > 0.0 { self.a_live.x } else { self.a_live.x.powi(3) };
                self.layer(fading * calm, self.a_live.target > 0.0);
                self.draw_live();
            }
            if self.a_exp.x > 0.01 {
                self.layer(self.a_exp.x, self.a_exp.target > 0.0);
                self.draw_expanded();
            }
            if self.a_osd.x > 0.01 {
                self.layer(self.a_osd.x, self.a_osd.target > 0.0);
                self.draw_osd();
            }
            if self.canvas.shared_art.get() {
                self.draw_shared_art();
            }
            self.end_body();
            unsafe { dc.SetTransform(&frame) };
            self.draw_lit_rim(&o, self.reach.lit.x.clamp(0.0, 1.0));
            self.draw_edge_cue(&o, self.reach.cue.x.clamp(0.0, 1.0));
        }
        self.draw_bubble();
        self.gfx.end_frame(self.present_interval())
    }

    fn layer(&self, alpha: f32, interactive: bool) {
        self.canvas.alpha.set(alpha.clamp(0.0, 1.0));
        self.canvas.hits_on.set(interactive && alpha > 0.4);
    }

    /// Nusa presents every other vblank while collapsed and not hovered, and every vblank when
    /// hovered, expanded or showing an OSD.
    fn present_interval(&self) -> u32 {
        if self.hover || self.osd.is_some() { 1 } else { 2 }
    }

    /// Whether the album art grows from the live notch into its place on the open panel (and
    /// back): music in the live notch, the media page up, and nothing else in the way.
    fn art_morphs(&self) -> bool {
        self.media.is_some()
            && self.live()
            && self.music_leads()
            && self.osd.is_none()
            && self.a_osd.x < 0.01
            && PAGES[self.page] == Page::Media
            && self.page_t.x > 0.99
            && !self.lyric_pill()
            && (self.shape() == Shape::Sun || self.settings.bar_record)
    }

    /// Album art on the live notch: (rect, corner radius).
    fn live_art(&self) -> (D2D_RECT_F, f32) {
        if self.shape() == Shape::Sun {
            return (SUN_ART, SUN_ART_RADIUS);
        }
        let w = self.bar_size(true).map_or(SIZE_LIVE.0, |s| s.0);
        let (cx, cy) = record_centre(w);
        (rect(cx - LABEL_R, cy - LABEL_R, 2.0 * LABEL_R, 2.0 * LABEL_R), LABEL_R)
    }

    /// The art on its way between the live notch and the open panel, following the notch's
    /// height so it moves exactly as the body grows.
    fn draw_shared_art(&self) {
        let (from, r0) = self.live_art();
        let live_h = if self.shape() == Shape::Sun { self.sun_live().1 } else { self.live_size().1 };
        let k = ((self.h.x - live_h) / (SIZE_EXPANDED.1 - live_h)).clamp(0.0, 1.0);
        let mut to = self.media_art();
        to.left -= self.spread();
        to.right -= self.spread();
        let lerp = |a: f32, b: f32| a + (b - a) * k;
        let r = D2D_RECT_F { left: lerp(from.left, to.left), top: lerp(from.top, to.top), right: lerp(from.right, to.right), bottom: lerp(from.bottom, to.bottom) };
        self.canvas.alpha.set((self.a_live.x + self.a_exp.x).min(1.0));
        // Off the record, the label turns back upright as it grows.
        let record = self.shape() != Shape::Sun;
        let turn = if self.disc > std::f32::consts::PI { self.disc - std::f32::consts::TAU } else { self.disc };
        self.art_turned(r, lerp(r0, 12.0), if record { turn * (1.0 - k) } else { 0.0 });
        if record && k < 1.0 {
            self.circle((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, 1.4 * (1.0 - k), rgba(0, 0, 0, 1.0));
        }
        self.canvas.alpha.set(1.0);
    }

    fn draw_live(&self) {
        let shared = self.canvas.shared_art.get();
        let l = self.layout();
        // The song's progress stays off the others, where it would read as theirs.
        let music = l.lead == Some(Activity::Music);
        if self.shape() == Shape::Sun {
            if music {
                self.draw_progress_rim();
            }
            return self.draw_live_sun(&l, !shared);
        }
        if self.settings.bar_rim && music {
            self.draw_progress_rim();
        }
        // Taking turns, what's in the notch fades in as the notch settles at its size.
        let base = self.canvas.alpha.get();
        if self.settings.together == crate::together::Together::Rotate {
            self.canvas.alpha.set(base * (1.0 - (self.w.x - self.w.target).abs() / 30.0).clamp(0.0, 1.0));
        }
        match l.lead {
            Some(Activity::Music) if self.lyric_pill() => self.draw_lyric_pill(),
            Some(Activity::Music) => self.draw_bar(true),
            Some(a) => self.draw_glance_pill(&self.glance(a)),
            None => {}
        }
        self.canvas.alpha.set(base);
        for (i, &a) in l.under.iter().enumerate() {
            self.draw_glance_row(&self.glance(a), i);
        }
    }

    /// The resting bar, and the live notch while music plays: the battery (and its percentage)
    /// on the left, the time (with the date before it) in the middle and, with music, a record
    /// turning at the right end with the art as its label. Each part can be turned off. A bar set
    /// wider shares the extra room out between the parts, or either side of a lone one.
    pub fn draw_bar(&self, music: bool) {
        let Some((w, h)) = self.bar_size(music) else { return };
        let parts = self.bar_parts(music);
        let fonts = &self.gfx.fonts;
        let first = parts[0].0;
        let spare = widen().max(0.0);
        let (lead, gap) = if parts.len() > 1 { (0.0, BAR_GAP + spare / (parts.len() - 1) as f32) } else { (spare / 2.0, BAR_GAP) };
        let mut x = CX - w / 2.0 + lead + if first == BarPart::Record { RECORD_PAD } else { BAR_PAD };
        for (part, pw) in parts {
            match part {
                BarPart::Battery => {
                    self.draw_battery(x, h / 2.0, BATTERY_W);
                    if let Some(b) = self.battery.filter(|_| self.settings.bar_percent) {
                        let bx = x + BATTERY_W + 2.0 + 4.0;
                        self.text(&format!("{}%", b.percent), &fonts.body, rect(bx, 0.0, x + pw - bx + 2.0, h), WHITE);
                    }
                }
                BarPart::Clock => {
                    let (time, date) = self.bar_clock();
                    let dw = if date.is_empty() { 0.0 } else { self.width(date, &fonts.body) + 5.0 };
                    self.text(date, &fonts.body, rect(x, 0.0, dw + 2.0, h), GREY);
                    self.text(time, &fonts.osd, rect(x + dw, 0.0, pw - dw + 2.0, h), WHITE);
                }
                BarPart::Record => self.draw_record(w),
                BarPart::Module(k) => {
                    if let Some(m) = self.modules.get(k) {
                        self.draw_face(&m.face(), x, 0.0, pw, h);
                    }
                }
            }
            x += pw + gap;
        }
        // An add-on's dot (a clip recording, say) just inside the bar's left end.
        if let Some([r, g, b]) = self.addons.dot() {
            self.circle(CX - w / 2.0 + 5.0, h / 2.0, 2.5, rgba(r, g, b, 1.0));
        }
    }

    /// The bar's time and date as set to show them (either may be empty).
    fn bar_clock(&self) -> (&str, &str) {
        let s = &self.settings;
        (if s.bar_time { self.clock.0.as_str() } else { "" }, if s.bar_date { self.clock.1.as_str() } else { "" })
    }

    /// The parts the bar shows and how wide each is; the record only with `music`.
    pub fn bar_parts(&self, music: bool) -> Vec<(BarPart, f32)> {
        let s = &self.settings;
        let fonts = &self.gfx.fonts;
        let mut parts = Vec::new();
        // Modules don't fit the half-sun, which has no bar.
        let modules = |slot| -> Vec<(BarPart, f32)> {
            if self.shape() == Shape::Sun {
                return Vec::new();
            }
            self.modules.in_slot(slot).map(|(k, m)| (BarPart::Module(k), self.face_width(&m.room()).max(self.face_width(&m.face())))).collect()
        };
        parts.extend(modules(crate::modules::Slot::Left));
        if let Some(b) = self.battery.filter(|_| s.bar_battery) {
            let pct = if s.bar_percent { 4.0 + self.width(&format!("{}%", b.percent), &fonts.body) } else { 0.0 };
            parts.push((BarPart::Battery, BATTERY_W + 2.0 + pct));
        }
        let (time, date) = self.bar_clock();
        if !time.is_empty() || !date.is_empty() {
            let tw = if time.is_empty() { 0.0 } else { self.width(time, &fonts.osd) };
            let dw = if date.is_empty() { 0.0 } else { self.width(date, &fonts.body) + if time.is_empty() { 0.0 } else { 5.0 } };
            parts.push((BarPart::Clock, tw + dw));
        }
        parts.extend(modules(crate::modules::Slot::Right));
        if music && s.bar_record {
            parts.push((BarPart::Record, 2.0 * (RING_R + 1.0)));
        }
        parts
    }

    /// The record at the right end of a bar `w` wide: the art turning as its label, and a ring
    /// round it that fills up as the song plays.
    fn draw_record(&self, w: f32) {
        let (cx, cy) = record_centre(w);
        self.ring(cx, cy, RING_R, 2.0, FAINT);
        if self.media.as_ref().is_some_and(|m| m.duration > 0.0) {
            self.arc(cx, cy, RING_R, self.ambient.progress.x.clamp(0.0, 1.0), 2.0, self.accent);
        }
        self.circle(cx, cy, DISC_R, rgba(24, 24, 27, 1.0));
        self.ring(cx, cy, DISC_R - 0.5, 0.8, rgba(255, 255, 255, 0.16));
        if !self.canvas.shared_art.get() {
            let (r, radius) = self.live_art();
            self.art_turned(r, radius, self.disc);
            self.circle(cx, cy, 1.4, rgba(0, 0, 0, 1.0));
        }
    }

    /// The live notch with the lyrics view on: a note and the sung line over the album's glow,
    /// or the song's title in the gaps.
    fn draw_lyric_pill(&self) {
        let (w, h) = SIZE_LYRIC;
        self.draw_lyric_glow();
        let Some(m) = &self.media else { return };
        let fonts = &self.gfx.fonts;
        let line = self.lyrics.as_ref().and_then(|l| l.line_at(m.position_now() + 0.25).map(|i| l.lines[i].1.as_str()));
        let (s, font, colour) = match line {
            Some("") | None => (m.title.as_str(), &fonts.body, GREY),
            Some(line) => (line, &fonts.osd, WHITE),
        };
        // The note and the line, centred together; a long line ends in an ellipsis.
        let tw = self.width(s, font).min(w - 2.0 * 18.0 - 22.0);
        let x = CX - (22.0 + tw) / 2.0;
        self.text_at("\u{266A}", &fonts.osd, rect(x, 0.0, 16.0, h), WHITE, Align::Centre);
        self.text(s, font, rect(x + 22.0, 0.0, tw + 1.0, h), colour);
    }

    fn draw_expanded(&mut self) {
        let page = PAGES[self.page];
        let t = self.page_t.x.clamp(0.0, 1.0);
        let off = (1.0 - t) * 26.0 * self.page_dir;
        let base = self.canvas.alpha.get();

        // The album wash belongs to the media page and fades with it.
        self.canvas.alpha.set(base * if page == Page::Media { t } else { 0.0 });
        self.draw_media_wash();
        self.canvas.alpha.set(base);
        self.draw_drag_glow();
        self.draw_clock_header();

        self.canvas.alpha.set(base * t.max(0.15));
        // The media page is laid out as if unwidened; it moves left as the panel widens.
        let off = if page == Page::Media { off - self.spread() } else { off };
        self.canvas.off_x.set(off);
        unsafe { self.gfx.dc.SetTransform(&(Matrix3x2::translation(off, 0.0) * self.canvas.base.get())) };
        match page {
            Page::Media => self.draw_media(),
            Page::Focus => {
                let c = self.pomodoro.mode.color();
                self.draw_title("Focus", Some(("Timer", c)), None);
                self.draw_focus();
            }
            Page::Water => {
                if self.water.view == crate::water::View::Settings {
                    self.draw_title("Water settings", None, Some(Hit::WaterBack));
                } else {
                    self.draw_title("Water", Some(("Tracker", crate::water::BLUE)), None);
                }
                self.draw_water();
            }
            Page::Shelf => {
                self.draw_title("Shelf", None, None);
                self.draw_shelf();
            }
            Page::Todo => {
                self.draw_title("To-do", Some(("Today", GREEN)), None);
                self.draw_todo();
            }
            Page::History => {
                self.draw_title(crate::history::TITLE, None, None);
                self.draw_history();
            }
            Page::Studio => self.draw_studio(),
        }
        unsafe { self.gfx.dc.SetTransform(&self.canvas.base.get()) };
        self.canvas.off_x.set(0.0);
        self.canvas.alpha.set(base);
        self.draw_ripple();

        self.draw_tabs();
    }

    /// The page tabs along the bottom edge: an icon for each page, one click to get there. The
    /// current one opens into a capsule with its name; the capsule slides and stretches between
    /// them.
    fn draw_tabs(&self) {
        let fonts = &self.gfx.fonts;
        let n = PAGES.len();
        // Each tab is an icon wide, plus as much of its name as it's open.
        let widths: Vec<f32> = PAGES.iter().zip(&self.tab_open).map(|(p, o)| TAB_W + o.x.clamp(0.0, 1.0) * (self.width(p.name(), &fonts.label) + TAB_NAME_PAD)).collect();
        let total = widths.iter().sum::<f32>() + (n - 1) as f32 * TAB_GAP;
        let mut lefts = Vec::with_capacity(n);
        let mut x = CX - total / 2.0;
        for w in &widths {
            lefts.push(x);
            x += w + TAB_GAP;
        }

        // The capsule, between the two tabs either side of where it is.
        let at = self.tab_x.x.clamp(0.0, (n - 1) as f32);
        let i = (at.floor() as usize).min(n - 2);
        let f = at - i as f32;
        let left = lefts[i] + (lefts[i + 1] - lefts[i]) * f;
        let right = lefts[i] + widths[i] + (lefts[i + 1] + widths[i + 1] - lefts[i] - widths[i]) * f;
        // On the half-sun's dome the row bends up at its ends, along the curve of its bottom.
        let bend = if self.shape() == Shape::Sun { TAB_BEND * (self.round.x / SUN_DOME).clamp(0.0, 1.0) } else { 0.0 };
        let lift = |x: f32| bend * ((x - CX) / (total / 2.0).max(1.0)).powi(2);
        let y = TAB_Y - lift((left + right) / 2.0);
        self.fill(rect(left, y - TAB_H / 2.0, right - left, TAB_H), TAB_H / 2.0, CHIP);

        for (i, page) in PAGES.iter().enumerate() {
            let open = self.tab_open[i].x.clamp(0.0, 1.0);
            let hot = self.hot(Hit::Page(i as u8));
            let lit = if hot { 0.9 } else { 0.42 };
            let colour = rgba(255, 255, 255, lit + (1.0 - lit) * open);
            let cx = lefts[i] + TAB_W / 2.0;
            let y = TAB_Y - lift(lefts[i] + widths[i] / 2.0);
            match page.icon() {
                Icon::Drop => self.drop_icon(cx, y, 11.0, colour),
                icon => self.icon(icon, cx, y, 7.0, colour),
            }
            // Something new on the Notifications page: a dot at the bell's shoulder, cut out of
            // the bell by a ring of the panel's black. It pops in and out on its spring.
            let dot = self.unread_dot.x.max(0.0);
            if *page == Page::History && dot > 0.01 {
                let (dx, dy) = (cx + 6.0, y - 5.5);
                self.circle(dx, dy, (UNREAD_R + 1.5) * dot, rgba(0, 0, 0, 1.0));
                self.circle(dx, dy, UNREAD_R * dot, RED);
            }
            // The name comes in over the second half of the opening, so it never spills out.
            let k = ((open - 0.5) * 2.0).clamp(0.0, 1.0);
            if k > 0.01 {
                let base = self.canvas.alpha.get();
                self.canvas.alpha.set(base * k);
                let r = rect(lefts[i] + TAB_W - 4.0, y - TAB_H / 2.0, widths[i] - TAB_W + 4.0, TAB_H);
                self.text(page.name(), &fonts.label, r, WHITE);
                self.canvas.alpha.set(base);
            }
            self.hit(Hit::Page(i as u8), rect(lefts[i] - TAB_GAP / 2.0, y - TAB_H / 2.0 - 2.0, widths[i] + TAB_GAP, TAB_H + 4.0));
        }
    }

    /// Page title at the top left, optionally with a coloured second word or a back button.
    pub fn draw_title(&self, first: &str, second: Option<(&str, D2D1_COLOR_F)>, back: Option<Hit>) {
        let fonts = &self.gfx.fonts;
        let mut x = cl();
        if let Some(b) = back {
            self.round_button(b, cl() + 10.0, 20.0, 10.0, "\u{E76B}", CHIP);
            x += 26.0;
        }
        self.text(first, &fonts.title, rect(x, 8.0, 220.0, 24.0), WHITE);
        if let Some((s, c)) = second {
            let w = self.width(first, &fonts.title);
            self.text(s, &fonts.title, rect(x + w + 4.0, 8.0, 160.0, 24.0), c);
        }
    }

    /// Battery, date and time at the top right; the same on every page.
    fn draw_clock_header(&mut self) {
        let fonts = &self.gfx.fonts;
        let (time, date) = (self.clock.0.clone(), self.clock.1.clone());
        let tw = self.width(&time, &fonts.osd);
        let dw = self.width(&date, &fonts.body);
        let right = cr() + self.spread();
        self.text(&time, &fonts.osd, rect(right - tw, 8.0, tw + 2.0, 24.0), WHITE);
        self.text(&date, &fonts.body, rect(right - tw - 8.0 - dw, 8.0, dw + 2.0, 24.0), GREY);
        self.draw_battery(right - tw - 8.0 - dw - 12.0 - BATTERY_W - 2.0, 20.0, BATTERY_W);
    }

    /// Battery, after Windows 11's: a thin outline filled to the charge level (green while
    /// charging, red when low) with a white bolt over it while charging. `x` is its left edge,
    /// `cy` its middle and `w` its body's width; the nub adds 2 more.
    fn draw_battery(&self, x: f32, cy: f32, w: f32) {
        let Some(battery) = self.battery else { return };
        let h = (w * BATTERY_H / BATTERY_W).round();
        let colour = if battery.ac {
            GREEN
        } else if battery.percent <= crate::power::LOW {
            RED
        } else {
            WHITE
        };
        let edge = rgba(255, 255, 255, 0.55);
        let top = cy - h / 2.0;
        self.outline(rect(x + 0.5, top + 0.5, w - 1.0, h - 1.0), 3.0, edge, 1.0);
        self.fill(rect(x + w + 0.5, cy - h * 0.17, 1.5, h * 0.34), 0.7, edge);
        let level = (battery.percent as f32 / 100.0).clamp(0.08, 1.0);
        self.fill(rect(x + 2.0, top + 2.0, (w - 4.0) * level, h - 4.0), 1.6, colour);
        if battery.ac {
            // Solid white, cut out of the fill by a dark edge so it reads on green.
            let (bw, bh) = (h * 0.72, h + 2.0);
            let Ok(g) = bolt_geometry(&self.gfx.dc, x + w / 2.0 - bw / 2.0, cy - bh / 2.0, bw, bh) else { return };
            unsafe {
                self.brush.SetColor(&self.a(rgba(0, 0, 0, 0.9)));
                self.gfx.dc.DrawGeometry(&g, &self.brush, 1.6, None);
                self.brush.SetColor(&self.a(WHITE));
                self.gfx.dc.FillGeometry(&g, &self.brush, None);
            }
        }
    }

    /// The lyrics button's microphone, `s` across, in outline.
    fn draw_mic(&self, cx: f32, cy: f32, s: f32, colour: D2D1_COLOR_F) {
        let Ok((g, head, r)) = mic_geometry(&self.gfx.dc, cx, cy, s) else { return };
        let width = s * 0.075;
        self.ring(head.X, head.Y, r, width, colour);
        unsafe {
            self.brush.SetColor(&self.a(colour));
            self.gfx.dc.DrawGeometry(&g, &self.brush, width, self.gfx.round_caps.as_ref());
        }
    }

    /// The album art's place on the open media page; smaller once it's split for the lyrics.
    fn media_art(&self) -> D2D_RECT_F {
        let side = MEDIA_ART + (SPLIT_ART - MEDIA_ART) * self.sheet.t.x;
        rect(cl(), 40.0, side, side)
    }

    fn draw_media(&mut self) {
        let fonts = &self.gfx.fonts;
        let accent = self.accent;
        self.draw_title("Now", Some(("Playing", accent)), None);
        let Some(media) = self.media.clone() else {
            self.marquee = false;
            self.icon(Icon::Glyph("\u{E8D6}"), cl() + 30.0, MID_Y, 18.0, GREY);
            self.text("Nothing playing", &fonts.title, rect(cl() + 66.0, MID_Y - 22.0, 300.0, 22.0), WHITE);
            let hint = "Start something in any player and it shows up here.";
            self.text(hint, &fonts.small, rect(cl() + 66.0, MID_Y + 2.0, 340.0, 16.0), GREY);
            return;
        };

        // `f` of the way to the lyrics split: the player narrows into a column on the left.
        let f = self.sheet.t.x;
        let fa = f.clamp(0.0, 1.0);
        let lerp = |a: f32, b: f32| a + (b - a) * f;
        let art = self.media_art();
        if !self.canvas.shared_art.get() {
            self.art(art, 12.0);
        }

        let tx = art.right + 16.0;
        let right = lerp(cr(), cl() + crate::sheet::PLAYER_W);
        let tw = right - tx;
        self.draw_track_title(&media.title, tx, 40.0, tw);
        let fonts = &self.gfx.fonts;
        self.text(&media.artist, &fonts.body, rect(tx, 61.0, tw, 18.0), GREY);

        // Current lyric line (with its timing chips), or the album when there are no synced
        // lyrics. Split, the lyrics have their own column, so the album takes the line's place.
        let pos = match self.seek {
            Some(f) => f * media.duration,
            None => media.position_now(),
        };
        let base = self.canvas.alpha.get();
        if fa < 1.0 {
            self.canvas.alpha.set(base * (1.0 - fa));
            self.draw_lyric_line(&media.album, pos, tx, 80.0, tw, fa < 0.5);
        }
        if fa > 0.0 {
            self.canvas.alpha.set(base * fa);
            self.text(&media.album, &fonts.small, rect(tx, 80.0, tw, 18.0), with_alpha(GREY, 0.7));
        }
        self.canvas.alpha.set(base);

        // Progress, draggable to seek: a thin line in the album's colour with a knob at its head,
        // between the time gone and the time left. The knob glides to a clicked point; the track
        // jumps. Split, it runs under the art too.
        let bx = tx + (cl() - tx) * f;
        let bw = right - bx;
        let (lx, lw) = (bx + TIME_W, bw - 2.0 * TIME_W);
        let frac = self.ambient.progress.x.clamp(0.0, 1.0);
        let hot = self.hot(Hit::Seek) || self.seek.is_some();
        let (thick, knob) = if hot { (4.0, 6.0) } else { (3.0, 4.5) };
        let py = 106.0;
        self.fill(rect(lx, py - thick / 2.0, lw, thick), thick / 2.0, DIM);
        let head = lx + lw * frac;
        self.fill(rect(lx, py - thick / 2.0, (head - lx).max(thick), thick), thick / 2.0, self.accent);
        self.text_at(&mmss(pos), &fonts.small, rect(bx, py - 8.0, TIME_W - 8.0, 16.0), GREY, Align::Left);
        if media.duration > 0.0 {
            self.circle(head, py, knob, WHITE);
            self.hit(Hit::Seek, rect(lx - 6.0, 96.0, lw + 12.0, 20.0));
            // In window coordinates, for reading the pointer against.
            self.seek_bar = (lx + self.canvas.off_x.get(), lw);
            let rest = format!("-{}", mmss(media.duration - pos));
            self.text_at(&rest, &fonts.small, rect(right - TIME_W + 8.0, py - 8.0, TIME_W - 8.0, 16.0), GREY, Align::Right);
        }

        // Transport controls, under the middle of the progress line.
        let mid = bx + bw / 2.0;
        let gap = lerp(46.0, 40.0);
        let cy = 129.0;
        for (hit, dx, glyph) in [
            (Hit::Prev, -gap, "\u{E892}"),
            (Hit::PlayPause, 0.0, if media.playing { "\u{E769}" } else { "\u{E768}" }),
            (Hit::Next, gap, "\u{E893}"),
        ] {
            let c = (mid + dx, cy);
            if self.hot(hit) {
                self.circle(c.0, c.1, 16.0, rgba(255, 255, 255, 0.14));
            }
            self.text_at(glyph, &self.gfx.fonts.icon_large, rect(c.0 - 18.0, c.1 - 15.0, 36.0, 30.0), WHITE, Align::Centre);
            self.hit(hit, rect(c.0 - 18.0, c.1 - 15.0, 36.0, 30.0));
        }

        // Shuffle before Prev and repeat after Next, when the player lets them change: in the
        // accent with a dot while on. The lyrics switch moves out one place for repeat.
        let side = [
            (Hit::Shuffle, -2.0, "\u{E8B1}", media.shuffle),
            (Hit::Repeat, 2.0, if media.repeat == Some(Repeat::Track) { "\u{E8ED}" } else { "\u{E8EE}" }, media.repeat.map(|r| r != Repeat::Off)),
        ];
        for (hit, k, glyph, on) in side {
            let Some(on) = on else { continue };
            let c = (mid + k * gap, cy);
            if self.hot(hit) {
                self.circle(c.0, c.1, 14.0, rgba(255, 255, 255, 0.14));
            }
            self.text_at(glyph, &self.gfx.fonts.icon, rect(c.0 - 16.0, c.1 - 12.0, 32.0, 24.0), if on { self.accent } else { GREY }, Align::Centre);
            if on {
                self.circle(c.0, c.1 + 12.0, 1.5, self.accent);
            }
            self.hit(hit, rect(c.0 - 16.0, c.1 - 15.0, 32.0, 30.0));
        }

        // The lyrics view's switch, a microphone after Next: in the accent with a dot while on.
        let c = (mid + if media.repeat.is_some() { 3.0 } else { 2.0 } * gap, cy);
        if self.hot(Hit::LyricsView) {
            self.circle(c.0, c.1, 14.0, rgba(255, 255, 255, 0.14));
        }
        let on = self.settings.lyrics_view;
        self.draw_mic(c.0, c.1 - 1.0, 23.0, if on { self.accent } else { GREY });
        if on {
            self.circle(c.0, c.1 + 12.0, 1.5, self.accent);
        }
        self.hit(Hit::LyricsView, rect(c.0 - 16.0, c.1 - 15.0, 32.0, 30.0));

        self.draw_sheet(f);
    }

    fn draw_track_title(&mut self, title: &str, x: f32, y: f32, avail: f32) {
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
            self.brush.SetColor(&self.a(WHITE));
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

    fn draw_osd(&self) {
        let Some(kind) = self.osd else { return };
        match kind {
            // Unless it's in the bubble beside the notch.
            Osd::Toast if self.toast_in_bubble() => return,
            Osd::Toast => return self.draw_toast(),
            Osd::Prompt => return self.draw_prompt(),
            _ if self.shape() == Shape::Sun => return self.draw_osd_sun(kind),
            Osd::Update => {}
            _ => {}
        }
        let (w, h) = SIZE_OSD;
        let left = CX - w / 2.0;
        let fonts = &self.gfx.fonts;
        self.text_at(self.osd_icon, &fonts.icon, rect(left + 8.0, 0.0, 28.0, h), WHITE, Align::Centre);
        if kind.has_level() {
            let (bx, bw) = (left + 42.0, w - 42.0 - 46.0);
            self.fill(rect(bx, h / 2.0 - 2.0, bw, 4.0), 2.0, DIM);
            self.fill(rect(bx, h / 2.0 - 2.0, (bw * self.level.x.clamp(0.0, 1.0)).max(4.0), 4.0), 2.0, WHITE);
            self.text(&self.osd_text, &fonts.osd, rect(left + w - 38.0, 0.0, 30.0, h), GREY);
            return;
        }
        let detail_w = if self.osd_detail.is_empty() { 0.0 } else { 96.0 };
        self.text(&self.osd_text, &fonts.osd, rect(left + 42.0, 0.0, w - 54.0 - detail_w, h), WHITE);
        if detail_w > 0.0 {
            self.text_at(&self.osd_detail, &fonts.body, rect(left + w - 14.0 - detail_w, 0.0, detail_w, h), GREY, Align::Right);
        }
    }

    pub fn draw_toast(&self) {
        let Some(t) = &self.toast else { return };
        let (w, h) = SIZE_TOAST;
        let left = CX - w / 2.0;
        let fonts = &self.gfx.fonts;
        let tile = rect(left + 14.0, (h - 32.0) / 2.0, 32.0, 32.0);
        match &self.toast_icon {
            Some(brush) => self.bitmap_tile(brush, tile, 8.0, crate::notifications::ICON_PX),
            None => {
                self.fill(tile, 9.0, DIM);
                self.text_at(self.osd_icon, &fonts.icon, tile, WHITE, Align::Centre);
            }
        }
        let (tx, tw) = (left + 58.0, w - 58.0 - 36.0);
        self.text(&t.app, &fonts.small, rect(tx, 8.0, tw, 14.0), GREY);
        self.text(&t.title, &fonts.osd, rect(tx, 22.0, tw, 18.0), WHITE);
        self.text(&t.body, &fonts.small, rect(tx, 40.0, tw, 16.0), GREY);
        // Close: faint until the pointer is on it.
        let close = rect(left + w - 34.0, 8.0, 22.0, 22.0);
        if self.hot(Hit::ToastClose) {
            self.fill(close, 11.0, rgba(255, 255, 255, 0.14));
        }
        let fg = if self.hot(Hit::ToastClose) { WHITE } else { rgba(255, 255, 255, 0.35) };
        self.icon(Icon::Glyph("\u{E711}"), left + w - 23.0, 19.0, 6.0, fg);
        self.hit(Hit::ToastClose, close);
        if let (Some(line), Some(reply)) = (&self.reply, &t.reply) {
            let field = reply_field();
            let active = self.focused;
            let bg = if self.hot(Hit::ToastField) && !active { rgba(255, 255, 255, 0.1) } else { rgba(255, 255, 255, 0.07) };
            self.fill(field, 13.0, bg);
            if active {
                let edge = rect(field.left + 0.75, field.top + 0.75, field.right - field.left - 1.5, field.bottom - field.top - 1.5);
                self.outline(edge, 12.25, with_alpha(GREEN, 0.8), 1.5);
            }
            self.hit(Hit::ToastField, field);
            let inner = rect(reply_text_left(), field.top, field.right - reply_text_left() - 12.0, field.bottom - field.top);
            self.draw_text_line(line, inner, &fonts.body, &reply.placeholder, active);
            // The emoji button, lit while its row is out.
            let side = field.bottom - field.top;
            let (ex, ey) = (field.right + 6.0 + side / 2.0, field.top + side / 2.0);
            let lit = self.emoji_open || self.hot(Hit::ToastEmoji);
            self.circle(ex, ey, side / 2.0, if lit { rgba(255, 255, 255, 0.16) } else { rgba(255, 255, 255, 0.07) });
            self.icon(Icon::Glyph("\u{E76E}"), ex, ey, 7.0, if self.emoji_open { WHITE } else { rgba(255, 255, 255, 0.75) });
            self.hit(Hit::ToastEmoji, rect(field.right + 6.0, field.top, side, side));
            let style = if line.text.trim().is_empty() { Style::Ghost } else { Style::Tint(GREEN) };
            let sx = field.right + 6.0 + side + 6.0;
            let send = rect(sx, field.top, left + w - 18.0 - sx, side);
            self.pill_button(Hit::ToastSend, send, Some(Icon::Glyph("\u{E724}")), &reply.label, style);
            if self.emoji_open {
                // Most-used first, evenly across under the box and its buttons.
                let row = self.emoji.row();
                let (rx, rw) = (field.left, left + w - 18.0 - field.left);
                let each = rw / crate::emoji::SHOWN as f32;
                let top = field.bottom + 4.0;
                for (i, e) in row.iter().enumerate() {
                    let hit = Hit::ToastEmojiPick(i as u8);
                    let cell = rect(rx + i as f32 * each, top, each, 28.0);
                    if self.hot(hit) {
                        self.circle(cell.left + each / 2.0, top + 14.0, 14.0, rgba(255, 255, 255, 0.14));
                    }
                    self.color_text(e, &fonts.osd, cell, WHITE, Align::Centre);
                    self.hit(hit, cell);
                }
            }
            return;
        }
        // The reply opener comes first, then the toast's own buttons.
        let opener = t.reply.as_ref().map(|_| (Hit::ToastReply, Some(Icon::Glyph("\u{E97A}")), "Reply"));
        let buttons = t.buttons.iter().enumerate().map(|(i, (label, _))| (Hit::ToastButton(i as u8), None, label.as_str()));
        let row: Vec<_> = opener.into_iter().chain(buttons).collect();
        if row.is_empty() {
            return;
        }
        let n = row.len() as f32;
        let (bx, bw) = (tx, left + w - 18.0 - tx);
        let each = (bw - 6.0 * (n - 1.0)) / n;
        for (i, (hit, icon, label)) in row.into_iter().enumerate() {
            let r = rect(bx + i as f32 * (each + 6.0), h + 2.0, each, 26.0);
            self.pill_button(hit, r, icon, label, Style::Plain);
        }
    }

    /// A square premultiplied bitmap (`px` wide) drawn into `r` with rounded corners.
    pub fn bitmap_tile(&self, brush: &ID2D1BitmapBrush1, r: D2D_RECT_F, radius: f32, px: u32) {
        let k = (r.right - r.left) / px as f32;
        unsafe {
            brush.SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: r.left, M32: r.top });
            brush.SetOpacity(self.canvas.alpha.get());
            let rr = D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius };
            self.gfx.dc.FillRoundedRectangle(&rr, brush);
        }
    }

    /// A reminder with up to two buttons (water, tasks, focus rounds).
    fn draw_prompt(&self) {
        let Some(p) = &self.prompt else { return };
        let (w, h) = SIZE_PROMPT;
        let left = CX - w / 2.0;
        let fonts = &self.gfx.fonts;
        let tile = rect(left + 14.0, (h - 34.0) / 2.0, 34.0, 34.0);
        if let Some(thumb) = &p.thumb {
            self.bitmap_tile(thumb, tile, 10.0, crate::addons::THUMB_PX);
        } else {
            self.fill(tile, 10.0, with_alpha(p.tint, 0.22));
            self.icon(p.icon, left + 31.0, h / 2.0, if p.icon == Icon::Drop { 16.0 } else { 9.0 }, p.tint);
        }
        let bw = 76.0;
        let buttons = p.actions.len() as f32;
        let tx = left + 60.0;
        let tw = w - 60.0 - 16.0 - buttons * (bw + 6.0);
        self.text(&p.title, &fonts.osd, rect(tx, 13.0, tw, 20.0), WHITE);
        self.text(&p.body, &fonts.small, rect(tx, 33.0, tw, 16.0), GREY);
        let mut x = left + w - 16.0 - buttons * (bw + 6.0) + 6.0;
        for (i, (label, _)) in p.actions.iter().enumerate() {
            let last = i + 1 == p.actions.len();
            let style = if last { Style::Tint(p.tint) } else { Style::Plain };
            self.pill_button(Hit::Prompt(i as u8), rect(x, (h - 28.0) / 2.0, bw, 28.0), None, label, style);
            x += bw + 6.0;
        }
    }
}

/// The toast's reply box, in the row under its text, leaving room for the send button.
fn reply_field() -> D2D_RECT_F {
    let (w, h) = SIZE_TOAST;
    let left = CX - w / 2.0;
    let tx = left + 58.0;
    // Room on the right for the emoji button and Send.
    rect(tx, h + 2.0, left + w - 18.0 - 84.0 - 32.0 - tx, 26.0)
}

/// Where the reply's text starts.
pub fn reply_text_left() -> f32 {
    reply_field().left + 12.0
}

/// Clockwise arc from twelve o'clock covering `frac` of a circle.
/// A lightning bolt filling the box at (x, y), `w` by `h`.
fn bolt_geometry(dc: &ID2D1DeviceContext, x: f32, y: f32, w: f32, h: f32) -> Result<ID2D1PathGeometry> {
    let p = |u: f32, v: f32| Vector2 { X: x + u * w, Y: y + v * h };
    unsafe {
        let geometry = dc.GetFactory()?.CreatePathGeometry()?;
        let sink = geometry.Open()?;
        sink.BeginFigure(p(0.62, 0.0), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLines(&[p(0.05, 0.58), p(0.45, 0.58), p(0.36, 1.0), p(0.95, 0.40), p(0.55, 0.40)]);
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        Ok(geometry)
    }
}

/// A hand-held microphone's handle, `s` across, leaning with its head up and right: a tapered
/// stem with a rounded end, closed by the band under the head. Also gives the head's centre and
/// radius.
fn mic_geometry(dc: &ID2D1DeviceContext, cx: f32, cy: f32, s: f32) -> Result<(ID2D1PathGeometry, Vector2, f32)> {
    // Laid out along an axis pointing down from the head, then turned 45° so the handle points
    // down and left, centred on (cx, cy).
    let (c, k) = (std::f32::consts::FRAC_1_SQRT_2, s);
    let p = |u: f32, v: f32| {
        let (u, v) = (u * k, (v - 0.2) * k);
        Vector2 { X: cx + u * c - v * c, Y: cy + u * c + v * c }
    };
    let (head_r, band, end, end_r): (f32, f32, f32, f32) = (0.17, 0.06, 0.52, 0.07);
    let top = (head_r * head_r - band * band).sqrt();
    unsafe {
        let geometry = dc.GetFactory()?.CreatePathGeometry()?;
        let sink = geometry.Open()?;
        sink.BeginFigure(p(-top, band), D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddLine(p(-end_r, end));
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: p(end_r, end),
            size: D2D_SIZE_F { width: end_r * k, height: end_r * k },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
        sink.AddLine(p(top, band));
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        Ok((geometry, p(0.0, 0.0), head_r * k))
    }
}

fn arc_geometry(dc: &ID2D1DeviceContext, c: Vector2, r: f32, frac: f32) -> Result<ID2D1PathGeometry> {
    let sweep = (frac * 360.0).clamp(0.1, 359.9).to_radians();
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

