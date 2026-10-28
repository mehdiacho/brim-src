//! Ambient light. The resting notch has a slow cyan-to-violet underglow. While something plays,
//! the album's colour fills the live pill from the left as far as the track has got, and washes
//! up through the lower part of the open panel. A file dragged onto the shelf washes the panel in
//! blue, with a brighter pool that follows the pointer and a ripple when it's dropped.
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
use crate::gfx::{DRAG_STOPS, linear, radial};
use crate::spring::Spring;
use crate::util::{rect, rgba};

const RIPPLE_S: f32 = 1.4;

pub struct Ambient {
    /// Strength of the album-colour aura: full while playing, dimmer when paused, off without art.
    pub media: Spring,
    /// 0..1 while a drag is over the notch.
    pub drag: Spring,
    pub dropped: Option<Instant>,
    /// How far through the track the progress glow and seek bar show. It follows the real
    /// position, so a click on the seek bar glides there instead of jumping.
    pub progress: Spring,
    track: Option<u64>,
    /// The album-colour brushes, made for one device and one colour: a radial spread and a
    /// vertical wash.
    aura: RefCell<Option<(usize, [u32; 3], ID2D1RadialGradientBrush, ID2D1LinearGradientBrush)>>,
}

impl Default for Ambient {
    fn default() -> Self {
        Self {
            media: Spring::new(0.0, (60.0, 15.0)),
            drag: Spring::new(0.0, (260.0, 24.0)),
            dropped: None,
            progress: Spring::new(0.0, (170.0, 26.0)),
            track: None,
            aura: RefCell::new(None),
        }
    }
}

impl Ambient {
    /// Whether a spring or the drop ripple is moving.
    pub fn moving(&self) -> bool {
        !(self.media.settled() && self.drag.settled() && self.progress.settled()) || self.dropped.is_some_and(|at| at.elapsed().as_secs_f32() < RIPPLE_S)
    }

    pub fn step(&mut self, dt: f32) {
        self.media.step(dt);
        self.drag.step(dt);
        self.progress.step(dt);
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
        let Some(m) = &self.media else { return };
        let target = match self.seek {
            Some(f) => f,
            None if m.duration > 0.0 => (m.position_now() / m.duration).clamp(0.0, 1.0),
            None => 0.0,
        };
        let p = &mut self.ambient.progress;
        // A new track starts where it starts rather than sweeping back from the old one.
        if self.ambient.track != Some(m.key) {
            self.ambient.track = Some(m.key);
            (p.x, p.v) = (target, 0.0);
        }
        p.set(target);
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

    /// Run `f` with the album-colour brushes, or not at all when they can't be made.
    fn with_aura(&self, f: impl FnOnce(&ID2D1RadialGradientBrush, &ID2D1LinearGradientBrush)) {
        let c = normalised(self.accent, 0.9);
        let dev = self.gfx.dc.as_raw() as usize;
        let key = [c.r.to_bits(), c.g.to_bits(), c.b.to_bits()];
        let mut cache = self.ambient.aura.borrow_mut();
        if !cache.as_ref().is_some_and(|(d, k, _, _)| *d == dev && *k == key) {
            let a = |a: f32| D2D1_COLOR_F { a, ..c };
            let spread = radial(&self.gfx.dc, &[(0.0, a(0.6)), (0.55, a(0.22)), (1.0, a(0.0))]);
            let wash = linear(&self.gfx.dc, &[(0.0, a(0.0)), (0.3, a(0.12)), (1.0, a(0.6))]);
            *cache = spread.and_then(|s| wash.map(|w| (dev, key, s, w))).ok();
        }
        if let Some((_, _, spread, wash)) = cache.as_ref() {
            f(spread, wash);
        }
    }

    /// Track progress as a thin strip of the album's colour along the live notch's rim.
    /// Without cover art it's a soft white, dimmer while paused.
    pub fn draw_progress_rim(&self) {
        let Some(m) = &self.media else { return };
        let (color, k) = if self.art.is_some() {
            (normalised(self.accent, 0.9), self.ambient.media.x.clamp(0.0, 1.0))
        } else {
            (D2D1_COLOR_F { r: 0.85, g: 0.86, b: 0.88, a: 1.0 }, if m.playing { 0.8 } else { 0.4 })
        };
        if k < 0.01 {
            return;
        }
        let base = self.canvas.alpha.get();
        self.canvas.alpha.set(base * k);
        self.draw_rim_progress(color, self.ambient.progress.x.clamp(0.0, 1.0));
        self.canvas.alpha.set(base);
    }

    /// The album's colour washing up through the bottom of the open panel, spread wide and
    /// brightest in the middle, breathing gently while it plays. It stays low under the player
    /// and rises to four-fifths of the panel while it's split for the lyrics.
    pub fn draw_media_wash(&self) {
        let mut k = self.ambient.media.x.clamp(0.0, 1.0) * self.canvas.alpha.get();
        if k < 0.01 {
            return;
        }
        if self.media.as_ref().is_some_and(|m| m.playing) {
            k *= 0.93 + 0.07 * (self.start.elapsed().as_secs_f32() * 0.8).sin();
        }
        let (x, w, h, _) = self.pill();
        let f = self.sheet.t.x.clamp(0.0, 1.0);
        let lerp = |a: f32, b: f32| a + (b - a) * f;
        self.with_aura(|spread, wash| unsafe {
            wash.SetStartPoint(Vector2 { X: 0.0, Y: lerp(0.62, 0.2) * h });
            wash.SetEndPoint(Vector2 { X: 0.0, Y: h });
            wash.SetOpacity(k * 0.75);
            self.gfx.dc.FillRectangle(&rect(x, 0.0, w, h), wash);
            spread.SetCenter(Vector2 { X: x + w / 2.0, Y: 1.05 * h });
            spread.SetRadiusX(0.62 * w);
            spread.SetRadiusY(lerp(0.5, 0.95) * h);
            spread.SetOpacity(k * 0.8);
            self.gfx.dc.FillRectangle(&rect(x, 0.0, w, h), spread);
        });
    }

    /// The album's colour glowing up from under the sung line in the live notch.
    pub fn draw_lyric_glow(&self) {
        let k = self.ambient.media.x.clamp(0.0, 1.0) * self.canvas.alpha.get();
        if k < 0.01 {
            return;
        }
        let (x, w, h, _) = self.pill();
        self.with_aura(|spread, _| unsafe {
            spread.SetCenter(Vector2 { X: x + w / 2.0, Y: 1.1 * h });
            spread.SetRadiusX(0.62 * w);
            spread.SetRadiusY(1.4 * h);
            spread.SetOpacity(k);
            self.gfx.dc.FillRectangle(&rect(x, 0.0, w, h), spread);
        });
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
