//! Brim's mascot: a downloadable SVG pack drawn in the collapsed notch. Its eyes follow the
//! pointer, it blinks every few seconds, dozes off when the PC has been left alone and cheers when
//! you finish something. The pack itself is plain drawing (see `packs`); this module only picks
//! which of its groups shows and where its `look` group points.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};
use windows::core::{Interface, PCWSTR, w};
use windows_numerics::Matrix3x2;

use crate::app::App;
use crate::draw::CX;

/// Collapsed size while a mascot is shown: the pack's viewBox.
pub const SIZE: (f32, f32) = (124.0, 22.0);
const SLEEPY_MS: u32 = 120_000;
const BLINK: f32 = 0.13;
const HAPPY: Duration = Duration::from_millis(2500);
/// Largest gaze offset, in viewBox units.
const LOOK: (f32, f32) = (2.0, 1.5);

/// The pack's top-level groups, in `State` order.
const GROUPS: [PCWSTR; 4] = [w!("idle"), w!("blink"), w!("sleep"), w!("happy")];

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Idle = 0,
    Blink = 1,
    Sleep = 2,
    Happy = 3,
}

/// A parsed pack, bound to the current device context.
pub struct Pack {
    pub id: String,
    pub file: String,
    /// Kept to rebuild the document after device loss.
    bytes: Vec<u8>,
    doc: ID2D1SvgDocument,
    groups: [ID2D1SvgElement; 4],
    look: ID2D1SvgElement,
    /// What was last written into the document, to skip redundant attribute writes.
    shown: Option<State>,
    opacity: f32,
    gaze: (f32, f32),
}

impl Pack {
    /// Parse `bytes` against `dc`. Fails if the device context can't draw SVG or the pack lacks a
    /// required group.
    pub fn new(dc: &ID2D1DeviceContext, id: &str, file: &str, bytes: Vec<u8>) -> windows::core::Result<Self> {
        let dc5: ID2D1DeviceContext5 = dc.cast()?;
        let stream = unsafe { SHCreateMemStream(Some(&bytes)) }.ok_or(windows::core::Error::from(windows::Win32::Foundation::E_OUTOFMEMORY))?;
        let doc = unsafe { dc5.CreateSvgDocument(&stream, D2D_SIZE_F { width: SIZE.0, height: SIZE.1 })? };
        let el = |id: PCWSTR| unsafe { doc.FindElementById(id) };
        let groups = [el(GROUPS[0])?, el(GROUPS[1])?, el(GROUPS[2])?, el(GROUPS[3])?];
        let look = el(w!("look"))?;
        Ok(Self { id: id.to_string(), file: file.to_string(), bytes, doc, groups, look, shown: None, opacity: -1.0, gaze: (f32::NAN, 0.0) })
    }

    /// The same pack on a new device context.
    pub fn rebuild(&self, dc: &ID2D1DeviceContext) -> windows::core::Result<Self> {
        Self::new(dc, &self.id, &self.file, self.bytes.clone())
    }

    fn show(&mut self, state: State, opacity: f32, gaze: (f32, f32)) {
        unsafe {
            if self.shown != Some(state) {
                for (i, g) in self.groups.iter().enumerate() {
                    let d = if i == state as usize { D2D1_SVG_DISPLAY_INLINE } else { D2D1_SVG_DISPLAY_NONE };
                    let _ = g.SetAttributeValue2(w!("display"), D2D1_SVG_ATTRIBUTE_POD_TYPE_DISPLAY, &d as *const _ as _, 4);
                }
                self.shown = Some(state);
                self.opacity = -1.0;
            }
            if self.opacity != opacity {
                let g = &self.groups[state as usize];
                let _ = g.SetAttributeValue2(w!("opacity"), D2D1_SVG_ATTRIBUTE_POD_TYPE_FLOAT, &opacity as *const f32 as _, 4);
                self.opacity = opacity;
            }
            if state == State::Idle && self.gaze != gaze {
                let m = Matrix3x2::translation(gaze.0, gaze.1);
                let _ = self.look.SetAttributeValue2(
                    w!("transform"),
                    D2D1_SVG_ATTRIBUTE_POD_TYPE_MATRIX,
                    &m as *const Matrix3x2 as _,
                    size_of::<Matrix3x2>() as u32,
                );
                self.gaze = gaze;
            }
        }
    }
}

#[derive(Default)]
pub struct Mascot {
    happy_until: Option<Instant>,
    pub pack: Option<Pack>,
}

impl Mascot {
    /// Cheer for a couple of seconds.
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

/// Gaze offset towards a pointer at (`px`, `py`) DIPs from the notch's centre: full deflection
/// from 240 DIPs out, easing to nothing right on top of it.
fn gaze(px: f32, py: f32) -> (f32, f32) {
    let len = (px * px + py * py).sqrt().max(1.0);
    let pull = (len / 240.0).min(1.0);
    (px / len * LOOK.0 * pull, py / len * LOOK.1 * pull)
}

impl App {
    pub fn draw_mascot(&mut self) {
        let (_, _, h, _) = self.pill();
        if h < 8.0 {
            return;
        }
        let t = self.start.elapsed().as_secs_f32();
        let state = if self.mascot.happy() {
            State::Happy
        } else if idle_ms() > SLEEPY_MS {
            State::Sleep
        } else if blinking(t) {
            State::Blink
        } else {
            State::Idle
        };

        // Where the pointer is, relative to the notch, in DIPs.
        let mut look = (0.0, 0.0);
        let mut pt = POINT::default();
        let mut wr = RECT::default();
        unsafe {
            if GetCursorPos(&mut pt).is_ok() && GetWindowRect(self.hwnd, &mut wr).is_ok() {
                let s = self.gfx.scale;
                let px = (pt.x - wr.left) as f32 / s - CX;
                let py = (pt.y - wr.top) as f32 / s - h / 2.0;
                look = gaze(px, py);
            }
        }

        let alpha = self.canvas.alpha.get();
        let dc = self.gfx.dc.clone();
        let Some(pack) = self.mascot.pack.as_mut() else { return };
        pack.show(state, alpha, look);
        let Ok(dc5) = dc.cast::<ID2D1DeviceContext5>() else { return };
        unsafe {
            let mut old = Matrix3x2::default();
            dc.GetTransform(&mut old);
            let k = h / SIZE.1;
            let place = Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: CX - SIZE.0 / 2.0 * k, M32: 0.0 };
            dc.SetTransform(&(place * old));
            dc5.DrawSvgDocument(&pack.doc);
            dc.SetTransform(&old);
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

    #[test]
    fn gaze_stays_in_bounds() {
        for (px, py) in [(0.0, 0.0), (1000.0, 0.0), (-1000.0, 0.0), (0.0, 900.0), (300.0, -300.0), (5.0, 5.0)] {
            let (x, y) = gaze(px, py);
            assert!(x.abs() <= LOOK.0 + 1e-4 && y.abs() <= LOOK.1 + 1e-4, "{px},{py} -> {x},{y}");
        }
        assert!((gaze(1000.0, 0.0).0 - LOOK.0).abs() < 1e-4);
        assert!((gaze(0.0, -1000.0).1 + LOOK.1).abs() < 1e-4);
    }
}
