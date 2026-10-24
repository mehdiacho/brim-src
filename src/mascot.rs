//! Brim's mascot: two soft capsule eyes in the resting notch. Everything they do runs on springs,
//! so nothing snaps: they glance after the pointer and stretch a little as they move, blink with a
//! small bounce on reopening, droop and doze when the PC has been left alone, and hop and smile
//! when you finish something.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};
use windows::core::Result;
use windows_numerics::Vector2;

use crate::app::App;
use crate::draw::{Align, CX, WHITE};
use crate::spring::Spring;
use crate::util::{rect, with_alpha};

/// Collapsed size while the mascot is on: room for a face, not just a notch.
pub const SIZE: (f32, f32) = (150.0, 30.0);
const SLEEPY_MS: u32 = 120_000;
const BLINK: f32 = 0.11;
const HAPPY: Duration = Duration::from_millis(2500);
/// Eye centres sit this far either side of the middle.
const SPREAD: f32 = 18.0;
const EYE_W: f32 = 8.5;
const EYE_H: f32 = 12.5;
const HALO: f32 = 12.0;
/// How far the eyes travel towards the pointer.
const LOOK_X: f32 = 3.2;
const LOOK_Y: f32 = 2.0;

pub struct Mascot {
    happy_until: Option<Instant>,
    gx: Spring,
    gy: Spring,
    /// 1 open, near 0 shut; overshoots a touch on reopening.
    open: Spring,
    /// 0..1 from capsules to smiling arcs.
    joy: Spring,
    /// 0..1 from awake to dozing.
    sleep: Spring,
    /// Vertical offset; kicked on a cheer and left to wobble back.
    hop: Spring,
    /// Brightness of the eyes' halo and of the notch's underglow.
    pub glow: Spring,
}

impl Default for Mascot {
    fn default() -> Self {
        Self {
            happy_until: None,
            gx: Spring::new(0.0, (180.0, 15.0)),
            gy: Spring::new(0.0, (180.0, 15.0)),
            open: Spring::new(1.0, (1400.0, 46.0)),
            joy: Spring::new(0.0, (260.0, 21.0)),
            sleep: Spring::new(0.0, (40.0, 12.0)),
            hop: Spring::new(0.0, (300.0, 9.0)),
            glow: Spring::new(0.7, (60.0, 14.0)),
        }
    }
}

impl Mascot {
    /// Smile and hop for a couple of seconds.
    pub fn cheer(&mut self) {
        self.happy_until = Some(Instant::now() + HAPPY);
        self.hop.v = -55.0;
    }

    fn happy(&self) -> bool {
        self.happy_until.is_some_and(|t| Instant::now() < t)
    }

    /// Point every spring at where it should be heading this frame. `gaze` is the look offset.
    pub fn aim(&mut self, gaze: (f32, f32), t: f32) {
        let happy = self.happy();
        let asleep = !happy && idle_ms() > SLEEPY_MS;
        let (gx, gy) = if asleep { (0.0, 0.0) } else { gaze };
        self.gx.set(gx);
        self.gy.set(gy);
        self.open.set(if blinking(t) && !asleep && !happy { 0.05 } else { 1.0 });
        self.joy.set(happy as u8 as f32);
        self.sleep.set(asleep as u8 as f32);
        self.glow.set(if happy {
            0.85 + 0.15 * (t * 5.0).sin()
        } else if asleep {
            0.5
        } else {
            0.7 + 0.06 * (t * 1.3).sin()
        });
    }

    pub fn step(&mut self, dt: f32) {
        for s in [&mut self.gx, &mut self.gy, &mut self.open, &mut self.joy, &mut self.sleep, &mut self.hop, &mut self.glow] {
            s.step(dt);
        }
    }
}

/// Blinks come every 3.7 s, nudged by a per-cycle jitter so they don't feel mechanical.
fn blinking(t: f32) -> bool {
    let period = 3.7;
    let cycle = (t / period).floor();
    let jitter = ((cycle as u32).wrapping_mul(2_654_435_761) % 1000) as f32 / 1000.0 * 2.4;
    let phase = t - cycle * period;
    phase > jitter && phase < jitter + BLINK
}

fn idle_ms() -> u32 {
    let mut lii = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        let _ = GetLastInputInfo(&mut lii);
        GetTickCount().wrapping_sub(lii.dwTime)
    }
}

impl App {
    /// Aim the mascot's springs; called once a frame before they're stepped.
    pub fn aim_mascot(&mut self) {
        let cy = SIZE.1 / 2.0;
        let (mut dx, mut dy) = (0.0, 0.0);
        let mut pt = POINT::default();
        let mut wr = RECT::default();
        unsafe {
            if GetCursorPos(&mut pt).is_ok() && GetWindowRect(self.hwnd, &mut wr).is_ok() {
                let s = self.gfx.scale;
                let px = (pt.x - wr.left) as f32 / s - CX;
                let py = (pt.y - wr.top) as f32 / s - cy;
                let len = (px * px + py * py).sqrt().max(1.0);
                let pull = (len / 240.0).min(1.0);
                dx = px / len * LOOK_X * pull;
                dy = py / len * LOOK_Y * pull;
            }
        }
        let t = self.start.elapsed().as_secs_f32();
        self.mascot.aim((dx, dy), t);
    }

    pub fn draw_mascot(&self) {
        let (_, _, h, _) = self.pill();
        if h < 10.0 {
            return;
        }
        let m = &self.mascot;
        // Scale with the pill while it grows or shrinks, so the face never spills out.
        let s = (h / SIZE.1).min(1.0);
        let cy = h / 2.0 + m.hop.x * s;
        let sleep = m.sleep.x.clamp(0.0, 1.0);
        let joy = m.joy.x.clamp(0.0, 1.0);
        let open = m.open.x.clamp(0.0, 1.15);
        // Squash and stretch: the eyes widen and flatten a little while they travel.
        let stretch = (m.gx.v.abs() * 0.01).min(0.22);
        let ew = EYE_W * s * (1.0 + stretch);
        let lid = open * (1.0 - 0.86 * sleep) * (1.0 - joy);
        let eh = (EYE_H * s * lid * (1.0 - 0.4 * stretch)).max(1.7 * s);
        let ink = 1.0 - 0.3 * sleep;
        let layer = self.canvas.alpha.get();
        let halo = &self.gfx.fx.halo;

        for side in [-1.0f32, 1.0] {
            let ex = CX + side * SPREAD * s + m.gx.x * s;
            let ey = cy + m.gy.x * s + sleep * 1.5 * s;
            unsafe {
                halo.SetCenter(Vector2 { X: ex, Y: ey });
                halo.SetRadiusX(HALO * s * 1.2);
                halo.SetRadiusY(HALO * s);
                halo.SetOpacity(layer * m.glow.x.clamp(0.0, 1.0));
                let e = D2D1_ELLIPSE { point: Vector2 { X: ex, Y: ey }, radiusX: HALO * s * 1.2, radiusY: HALO * s };
                self.gfx.dc.FillEllipse(&e, halo);
            }
            if joy < 0.98 {
                self.fill(rect(ex - ew / 2.0, ey - eh / 2.0, ew, eh), ew.min(eh) / 2.0, with_alpha(WHITE, ink * (1.0 - joy)));
            }
            if joy > 0.02 {
                // Smiling eyes: an upturned arc that rises into place as the capsule folds away.
                let lift = (1.0 - joy) * 2.0 * s;
                let _ = self.smile(ex, ey + lift, 5.0 * s, 3.4 * s, 2.4 * s, with_alpha(WHITE, joy));
            }
        }

        if sleep > 0.5 {
            // A small "z" floats up from the right eye every 4 s.
            let t = self.start.elapsed().as_secs_f32();
            let p = (t % 4.0) / 1.4;
            if p < 1.0 {
                let fade = (sleep - 0.5) * 2.0 * (1.0 - p) * (p * 6.0).min(1.0);
                let x = CX + SPREAD * s + 9.0 * s + 6.0 * p;
                let y = cy - 8.0 * s - 8.0 * p;
                self.text_at("z", &self.gfx.fonts.tiny, rect(x - 6.0, y - 7.0, 12.0, 14.0), with_alpha(WHITE, 0.8 * fade), Align::Centre);
            }
        }
    }

    /// An upturned arc `w` wide either side of (cx, cy), peaking `rise` above it.
    fn smile(&self, cx: f32, cy: f32, w: f32, rise: f32, width: f32, color: D2D1_COLOR_F) -> Result<()> {
        unsafe {
            let g = self.gfx.dc.GetFactory()?.CreatePathGeometry()?;
            let sink = g.Open()?;
            sink.BeginFigure(Vector2 { X: cx - w, Y: cy + rise * 0.45 }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                point1: Vector2 { X: cx, Y: cy - rise * 1.55 },
                point2: Vector2 { X: cx + w, Y: cy + rise * 0.45 },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            self.brush.SetColor(&with_alpha(color, self.canvas.alpha.get()));
            self.gfx.dc.DrawGeometry(&g, &self.brush, width, self.gfx.round_caps.as_ref());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spring::SUBSTEP;

    #[test]
    fn blinks_are_brief_and_regular() {
        let mut on = 0;
        let steps = 37_000;
        for i in 0..steps {
            if blinking(i as f32 * 0.001) {
                on += 1;
            }
        }
        // Ten cycles of 3.7 s, each with one 0.11 s blink.
        assert!((1000..=1200).contains(&on), "{on}");
    }

    #[test]
    fn a_blink_nearly_shuts_and_reopens_with_a_little_bounce() {
        let mut m = Mascot::default();
        m.open.set(0.05);
        let mut low: f32 = 1.0;
        for _ in 0..(BLINK / SUBSTEP) as usize {
            m.step(SUBSTEP);
            low = low.min(m.open.x);
        }
        assert!(low < 0.3, "only closed to {low}");
        m.open.set(1.0);
        let mut peak: f32 = 0.0;
        for _ in 0..500 {
            m.step(SUBSTEP);
            peak = peak.max(m.open.x);
        }
        assert!(peak > 1.0 && peak < 1.15, "peak {peak}");
    }

    #[test]
    fn a_cheer_hops_and_settles() {
        let mut m = Mascot::default();
        m.cheer();
        let mut top: f32 = 0.0;
        for _ in 0..2000 {
            m.step(SUBSTEP);
            top = top.min(m.hop.x);
        }
        assert!(top < -2.0 && top > -5.0, "hop {top}");
        assert!(m.hop.x.abs() < 0.01);
    }
}
