//! Brim's mascot: a pair of eyes in the collapsed notch. They follow the pointer, blink every few
//! seconds, doze off when the PC has been left alone and smile when you finish something.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};

use crate::app::App;
use crate::draw::{CX, WHITE};
use crate::util::rgba;

/// Collapsed size while the mascot is on, a little taller than the plain notch to fit the eyes.
pub const SIZE: (f32, f32) = (124.0, 22.0);
const SLEEPY_MS: u32 = 120_000;
const BLINK: f32 = 0.13;
const HAPPY: Duration = Duration::from_millis(2500);

#[derive(Default)]
pub struct Mascot {
    happy_until: Option<Instant>,
}

impl Mascot {
    /// Smile for a couple of seconds.
    pub fn cheer(&mut self) {
        self.happy_until = Some(Instant::now() + HAPPY);
    }

    fn happy(&self) -> bool {
        self.happy_until.is_some_and(|t| Instant::now() < t)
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
    pub fn draw_mascot(&self) {
        let (_, _, h, _) = self.pill();
        if h < 8.0 {
            return;
        }
        let cy = h / 2.0;
        let gap = 13.0;
        let t = self.start.elapsed().as_secs_f32();

        // Where the pointer is, relative to the notch, in DIPs.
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
                dx = px / len * 1.8 * pull;
                dy = py / len * 1.4 * pull;
            }
        }

        let pupil = rgba(14, 15, 18, 1.0);
        for side in [-1.0f32, 1.0] {
            let x = CX + side * gap;
            if self.mascot.happy() {
                // Smiling eyes: little upturned arcs.
                self.line(x - 4.0, cy + 1.5, x, cy - 2.5, WHITE, 1.8);
                self.line(x, cy - 2.5, x + 4.0, cy + 1.5, WHITE, 1.8);
            } else if idle_ms() > SLEEPY_MS {
                self.fill(crate::util::rect(x - 4.0, cy, 8.0, 1.6), 0.8, WHITE);
            } else if blinking(t) {
                self.fill(crate::util::rect(x - 4.0, cy - 0.6, 8.0, 1.4), 0.7, WHITE);
            } else {
                self.circle(x, cy, 4.2, WHITE);
                self.circle(x + dx, cy + dy, 2.1, pupil);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blinks_are_brief_and_regular() {
        let mut on = 0;
        let steps = 37_000;
        for i in 0..steps {
            if blinking(i as f32 * 0.001) {
                on += 1;
            }
        }
        // Ten cycles of 3.7 s, each with one 0.13 s blink.
        assert!((1200..=1400).contains(&on), "{on}");
    }
}
