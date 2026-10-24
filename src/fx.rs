//! Ambient light. The resting notch has a slow cyan-to-violet underglow; while something plays,
//! a soft glow in the album's colour drifts along the bottom of the pill; and a file dragged onto
//! the shelf washes the panel in blue, with a brighter pool that follows the pointer and a ripple
//! when it's dropped.
//!
//! Every glow is drawn on the opaque black pill and then faded towards the top by laying a black
//! gradient over it, which looks the same as masking it and costs one more fill.

use std::cell::RefCell;
use std::time::Instant;

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::core::Interface;
use windows_numerics::Vector2;

use crate::app::App;
use crate::gfx::{DRAG_STOPS, radial};
use crate::spring::Spring;
use crate::util::{rect, rgba};

const RIPPLE_S: f32 = 1.4;

pub struct Ambient {
    /// Strength of the album-colour aura: full while playing, dimmer when paused, off without art.
    pub media: Spring,
    /// 0..1 while a drag is over the notch.
    pub drag: Spring,
    pub dropped: Option<Instant>,
    /// The aura's brush, made for one device and one album colour.
    aura: RefCell<Option<(usize, [u32; 3], ID2D1RadialGradientBrush)>>,
}

impl Default for Ambient {
    fn default() -> Self {
        Self {
            media: Spring::new(0.0, (60.0, 15.0)),
            drag: Spring::new(0.0, (260.0, 24.0)),
            dropped: None,
            aura: RefCell::new(None),
        }
    }
}

impl Ambient {
    pub fn step(&mut self, dt: f32) {
        self.media.step(dt);
        self.drag.step(dt);
    }
}

/// The colour `stops` show at `u`.
fn sample(stops: &[(f32, D2D1_COLOR_F)], u: f32) -> D2D1_COLOR_F {
    let u = u.clamp(0.0, 1.0);
    for pair in stops.windows(2) {
        let ((p0, c0), (p1, c1)) = (pair[0], pair[1]);
        if u <= p1 {
            let k = ((u - p0) / (p1 - p0).max(1e-6)).clamp(0.0, 1.0);
            let mix = |a: f32, b: f32| a + (b - a) * k;
            return D2D1_COLOR_F { r: mix(c0.r, c1.r), g: mix(c0.g, c1.g), b: mix(c0.b, c1.b), a: mix(c0.a, c1.a) };
        }
    }
    stops.last().map_or(D2D1_COLOR_F::default(), |s| s.1)
}

/// `c` scaled so its brightest channel is `top`, so dark covers still give a visible glow.
fn normalised(c: D2D1_COLOR_F, top: f32) -> D2D1_COLOR_F {
    let m = c.r.max(c.g).max(c.b).max(0.05);
    let k = top / m;
    D2D1_COLOR_F { r: (c.r * k).min(1.0), g: (c.g * k).min(1.0), b: (c.b * k).min(1.0), a: 1.0 }
}

impl App {
    /// Aim the ambient springs; called once a frame before they're stepped.
    pub fn aim_ambient(&mut self) {
        let shown = self.art.is_some() && self.media.is_some();
        let playing = self.media.as_ref().is_some_and(|m| m.playing);
        self.ambient.media.set(if !shown { 0.0 } else if playing { 1.0 } else { 0.45 });
        self.ambient.drag.set(self.drag_over as u8 as f32);
    }

    /// Lay the black fade over `[top, bottom]` of the pill: opaque at `top`, clear at `bottom`.
    fn fade(&self, brush: &ID2D1LinearGradientBrush, top: f32, bottom: f32) {
        let (x, w, _, _) = self.pill();
        unsafe {
            brush.SetStartPoint(Vector2 { X: 0.0, Y: top });
            brush.SetEndPoint(Vector2 { X: 0.0, Y: bottom });
            self.gfx.dc.FillRectangle(&rect(x, 0.0, w, bottom), brush);
        }
    }

    /// The resting notch's underglow, at `intensity` (the mascot's mood sets it).
    pub fn draw_idle_glow(&self, intensity: f32) {
        let (x, w, h, _) = self.pill();
        if h < 4.0 {
            return;
        }
        let t = self.start.elapsed().as_secs_f32();
        let sway = (t * 0.7).sin() * 0.12 * w;
        let fx = &self.gfx.fx;
        let top = 0.1 * h;
        unsafe {
            fx.idle.SetStartPoint(Vector2 { X: x + sway, Y: 0.0 });
            fx.idle.SetEndPoint(Vector2 { X: x + w + sway, Y: 0.0 });
            fx.idle.SetOpacity(self.canvas.alpha.get() * intensity.clamp(0.0, 1.0));
            self.gfx.dc.FillRectangle(&rect(x, top, w, h - top), &fx.idle);
        }
        self.fade(&fx.fade, top, h);
    }

    /// A glow in the album's colour rising from the bottom of the pill, drifting side to side.
    pub fn draw_aura(&self) {
        let k = self.ambient.media.x.clamp(0.0, 1.0) * self.canvas.alpha.get();
        if k < 0.01 {
            return;
        }
        let (x, w, h, _) = self.pill();
        let c = normalised(self.accent, 0.9);
        let dev = self.gfx.dc.as_raw() as usize;
        let key = [c.r.to_bits(), c.g.to_bits(), c.b.to_bits()];
        let mut cache = self.ambient.aura.borrow_mut();
        if !cache.as_ref().is_some_and(|(d, k, _)| *d == dev && *k == key) {
            let made = radial(&self.gfx.dc, &[(0.0, D2D1_COLOR_F { a: 0.6, ..c }), (0.55, D2D1_COLOR_F { a: 0.22, ..c }), (1.0, D2D1_COLOR_F { a: 0.0, ..c })]);
            *cache = made.ok().map(|b| (dev, key, b));
        }
        let Some((_, _, brush)) = cache.as_ref() else { return };
        let t = self.start.elapsed().as_secs_f32();
        let cx = x + w / 2.0 + (t * 0.45).sin() * 0.26 * w;
        unsafe {
            brush.SetCenter(Vector2 { X: cx, Y: h });
            brush.SetRadiusX(0.34 * w);
            brush.SetRadiusY(1.1 * h);
            brush.SetOpacity(k);
            self.gfx.dc.FillRectangle(&rect(x, 0.0, w, h), brush);
        }
    }

    /// The blue wash over the panel while a drag is over it, with a pool of light under the pointer.
    pub fn draw_drag_glow(&self) {
        let a = self.ambient.drag.x.clamp(0.0, 1.0) * self.canvas.alpha.get();
        if a < 0.01 {
            return;
        }
        let (x, w, h, _) = self.pill();
        let fx = &self.gfx.fx;
        unsafe {
            fx.drag.SetStartPoint(Vector2 { X: x, Y: 0.0 });
            fx.drag.SetEndPoint(Vector2 { X: x + w, Y: 0.0 });
            fx.drag.SetOpacity(a);
            self.gfx.dc.FillRectangle(&rect(x, 0.0, w, h), &fx.drag);
        }
        self.fade(&fx.drag_fade, 0.0, h);

        let Some((px, _, _)) = self.cursor() else { return };
        let c = sample(&DRAG_STOPS, (px - x) / w.max(1.0));
        let c = D2D1_COLOR_F { r: (c.r + 0.2).min(1.0), g: (c.g + 0.2).min(1.0), b: (c.b + 0.2).min(1.0), a: 1.0 };
        let Ok(pool) = radial(&self.gfx.dc, &[(0.0, c), (0.55, D2D1_COLOR_F { a: 0.45, ..c }), (1.0, D2D1_COLOR_F { a: 0.0, ..c })]) else { return };
        unsafe {
            pool.SetCenter(Vector2 { X: px.clamp(x, x + w), Y: h + 18.0 });
            pool.SetRadiusX(90.0);
            pool.SetRadiusY(60.0);
            pool.SetOpacity(a * 0.9);
            self.gfx.dc.FillRectangle(&rect(x, 0.0, w, h), &pool);
        }
    }

    /// Three soft rings spreading out from the bottom of the panel after a drop.
    pub fn draw_ripple(&self) {
        let Some(at) = self.ambient.dropped else { return };
        let p = at.elapsed().as_secs_f32() / RIPPLE_S;
        if p >= 1.0 {
            return;
        }
        let q = 1.0 - (1.0 - p).powi(3);
        let (x, w, h, _) = self.pill();
        let r = 430.0 * q + 24.0;
        // Three rings 60, 36 and 15 wide on the same radius, summed into one soft band: hard
        // stroke edges would show as stripes.
        let outer = r + 30.0;
        let k = (1.0 - q) * 0.22 * self.canvas.alpha.get();
        let c = rgba(199, 236, 255, 1.0);
        let band = [(-30.0, 0.0), (-18.0, 0.35), (-7.5, 0.95), (0.0, 1.95), (7.5, 0.95), (18.0, 0.35), (30.0, 0.0)];
        let mut list = vec![(0.0, D2D1_COLOR_F { a: 0.0, ..c })];
        list.extend(band.iter().filter(|(d, _)| r + d > 0.0).map(|&(d, a)| ((r + d) / outer, D2D1_COLOR_F { a: (a * k).min(1.0), ..c })));
        let Ok(brush) = radial(&self.gfx.dc, &list) else { return };
        let (cx, cy) = (x + w / 2.0, h - 14.0);
        unsafe {
            brush.SetCenter(Vector2 { X: cx, Y: cy });
            brush.SetRadiusX(outer);
            brush.SetRadiusY(outer);
            self.gfx.dc.FillRectangle(&rect(x, 0.0, w, h), &brush);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampling_walks_the_stops() {
        let a = sample(&DRAG_STOPS, 0.0);
        let b = sample(&DRAG_STOPS, 1.0);
        let mid = sample(&DRAG_STOPS, 0.5);
        assert_eq!((a.r, b.r), (DRAG_STOPS[0].1.r, DRAG_STOPS[2].1.r));
        assert!((mid.g - DRAG_STOPS[1].1.g).abs() < 1e-6);
        assert_eq!(sample(&DRAG_STOPS, 7.0).b, DRAG_STOPS[2].1.b);
    }

    #[test]
    fn dark_colours_are_lifted() {
        let c = normalised(rgba(40, 10, 5, 1.0), 0.9);
        assert!((c.r - 0.9).abs() < 1e-5);
        assert!(c.g < c.r && c.b < c.g);
    }
}
