//! Shared pieces for Brim's own windows (the tray menu, the feedback box): a Direct2D canvas on a
//! plain HWND, and the DWM attributes that make a window dark and rounded, with an acrylic
//! backdrop on Windows 11.

use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{PCWSTR, Result, w};

use crate::util::{rgba, utf16};

pub const TEXT: D2D1_COLOR_F = rgba(238, 240, 244, 1.0);
pub const MIST: D2D1_COLOR_F = rgba(238, 240, 244, 0.55);
pub const FAINT: D2D1_COLOR_F = rgba(255, 255, 255, 0.08);
pub const HOVER: D2D1_COLOR_F = rgba(255, 255, 255, 0.075);
pub const GREEN: D2D1_COLOR_F = rgba(107, 220, 140, 1.0);
/// Window fill: see-through over the acrylic backdrop, solid where there is none.
pub const fn panel(backdrop: bool) -> D2D1_COLOR_F {
    if backdrop { rgba(18, 19, 22, 0.72) } else { rgba(22, 23, 26, 1.0) }
}

pub const UI: PCWSTR = w!("Segoe UI Variable Text");
pub const ICONS: PCWSTR = w!("Segoe Fluent Icons");

/// Dark title bar and controls, rounded corners and a quiet border, and if `acrylic` is asked for,
/// the acrylic backdrop. Returns true when Windows took the backdrop (Windows 11 22H2 and later),
/// so the caller can draw a translucent fill. Windows with GDI child controls can't use it: GDI
/// leaves alpha at zero, so the controls would show through.
pub fn style(hwnd: HWND, acrylic: bool) -> bool {
    unsafe {
        let set = |attr: DWMWINDOWATTRIBUTE, v: u32| {
            DwmSetWindowAttribute(hwnd, attr, &v as *const u32 as _, 4).is_ok()
        };
        set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
        set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0 as u32);
        set(DWMWA_BORDER_COLOR, COLORREF(0x0031_2E2B).0);
        let backdrop = acrylic && set(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW.0 as u32);
        if backdrop {
            let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 });
        }
        backdrop
    }
}

pub fn format(dwrite: &IDWriteFactory, family: PCWSTR, weight: DWRITE_FONT_WEIGHT, size: f32) -> Result<IDWriteTextFormat> {
    unsafe {
        let f = dwrite.CreateTextFormat(family, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))?;
        f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        let ellipsis = dwrite.CreateEllipsisTrimmingSign(&f)?;
        f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &ellipsis)?;
        Ok(f)
    }
}

/// A Direct2D render target on a window, drawing in DIPs.
pub struct Canvas {
    pub rt: ID2D1HwndRenderTarget,
    brush: ID2D1SolidColorBrush,
    pub dwrite: IDWriteFactory,
    pub scale: f32,
}

impl Canvas {
    pub fn new(hwnd: HWND) -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dpi = GetDpiForWindow(hwnd).max(96) as f32;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: dpi,
                dpiY: dpi,
                ..Default::default()
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd, pixelSize: client_size(hwnd), presentOptions: D2D1_PRESENT_OPTIONS_NONE };
            let rt = factory.CreateHwndRenderTarget(&props, &hwnd_props)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt.CreateSolidColorBrush(&TEXT, None)?;
            let dwrite = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            Ok(Self { rt, brush, dwrite, scale: dpi / 96.0 })
        }
    }

    pub fn resize(&self, hwnd: HWND) {
        unsafe {
            let _ = self.rt.Resize(&client_size(hwnd));
        }
    }

    pub fn begin(&self, background: D2D1_COLOR_F) {
        unsafe {
            self.rt.BeginDraw();
            self.rt.Clear(Some(&background));
        }
    }

    /// False if the target must be recreated (device lost).
    pub fn end(&self) -> bool {
        unsafe { self.rt.EndDraw(None, None).is_ok() }
    }

    pub fn fill(&self, r: D2D_RECT_F, radius: f32, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&color);
            self.rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, &self.brush);
        }
    }

    pub fn stroke(&self, r: D2D_RECT_F, radius: f32, color: D2D1_COLOR_F, width: f32) {
        unsafe {
            self.brush.SetColor(&color);
            self.rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, &self.brush, width, None);
        }
    }

    pub fn text(&self, s: &str, fmt: &IDWriteTextFormat, r: D2D_RECT_F, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&color);
            self.rt.DrawText(&utf16(s), fmt, &r, &self.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    pub fn line(&self, x0: f32, y0: f32, x1: f32, y1: f32, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&color);
            self.rt.DrawLine(
                windows_numerics::Vector2 { X: x0, Y: y0 },
                windows_numerics::Vector2 { X: x1, Y: y1 },
                &self.brush,
                1.0 / self.scale,
                None,
            );
        }
    }
}

fn client_size(hwnd: HWND) -> D2D_SIZE_U {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    D2D_SIZE_U { width: (rc.right - rc.left).max(1) as u32, height: (rc.bottom - rc.top).max(1) as u32 }
}

/// Small on/off switch, `t` from 0 (off) to 1 (on), with its left edge at `x` and centred on `cy`.
pub fn switch(c: &Canvas, x: f32, cy: f32, t: f32) {
    let (w, h) = (34.0, 18.0);
    let track = D2D_RECT_F { left: x, top: cy - h / 2.0, right: x + w, bottom: cy + h / 2.0 };
    let off = rgba(255, 255, 255, 0.0);
    let mix = |a: D2D1_COLOR_F, b: D2D1_COLOR_F| D2D1_COLOR_F {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    };
    c.fill(track, h / 2.0, mix(off, GREEN));
    if t < 0.999 {
        c.stroke(track, h / 2.0, rgba(255, 255, 255, 0.45 * (1.0 - t)), 1.0);
    }
    let knob = 12.0 + 2.0 * t;
    let kx = x + 3.0 + (w - 6.0 - knob) * t + knob / 2.0;
    let kr = D2D_RECT_F { left: kx - knob / 2.0, top: cy - knob / 2.0, right: kx + knob / 2.0, bottom: cy + knob / 2.0 };
    c.fill(kr, knob / 2.0, mix(rgba(238, 240, 244, 0.8), rgba(12, 14, 16, 1.0)));
}
