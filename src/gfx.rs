//! D3D11 device → DXGI composition swap chain → DirectComposition visual, with Direct2D and
//! DirectWrite drawing into the back buffer.
//!
//! Baseline choices match Nusa: default adapter (HARDWARE, then WARP), BGRA support, flip-sequential
//! two-buffer swap chain with premultiplied alpha and a frame-latency waitable object (default
//! latency 1) that each frame waits on before drawing. Unlike Nusa, the back buffer is wrapped as a
//! D2D target once per size and stays bound across frames.

use std::cell::RefCell;
use std::mem::ManuallyDrop;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::WaitForSingleObjectEx;
use windows::core::{Interface, Result, w};

use crate::util::rgba;

pub struct Gfx {
    _d3d: ID3D11Device,
    pub dc: ID2D1DeviceContext,
    pub dwrite: IDWriteFactory,
    swap: IDXGISwapChain1,
    latency: HANDLE,
    _dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub fonts: Fonts,
    /// Round line caps, for progress arcs.
    pub round_caps: Option<ID2D1StrokeStyle>,
    pub fx: Fx,
    /// The back buffer wrapped as a D2D target, made once per size. With a flip-sequential swap
    /// chain buffer 0 is always the one to draw into, so the same bitmap serves every frame.
    back: RefCell<Option<ID2D1Bitmap1>>,
}

/// Gradient brushes for the ambient effects. Their end points are set each frame.
pub struct Fx {
    /// Cyan to blue to violet: the resting notch's underglow.
    pub idle: ID2D1LinearGradientBrush,
    /// Blue to violet: the wash over the panel while a file is dragged onto the shelf.
    pub drag: ID2D1LinearGradientBrush,
    /// Black, opaque at the start point and clear at the end. Laid over a glow on the black pill,
    /// it fades the glow out towards the top.
    pub fade: ID2D1LinearGradientBrush,
    /// The same, with the shelf glow's softer falloff.
    pub drag_fade: ID2D1LinearGradientBrush,
    /// A soft light-blue halo behind each eye.
    pub halo: ID2D1RadialGradientBrush,
}

pub const IDLE_STOPS: [(f32, D2D1_COLOR_F); 3] = [(0.0, rgba(26, 189, 255, 1.0)), (0.5, rgba(41, 112, 255, 1.0)), (1.0, rgba(117, 77, 255, 1.0))];
pub const DRAG_STOPS: [(f32, D2D1_COLOR_F); 3] = [(0.0, rgba(40, 170, 240, 1.0)), (0.5, rgba(52, 104, 236, 1.0)), (1.0, rgba(104, 78, 222, 1.0))];

pub fn stops(dc: &ID2D1DeviceContext, stops: &[(f32, D2D1_COLOR_F)]) -> Result<ID2D1GradientStopCollection> {
    let list: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|&(position, color)| D2D1_GRADIENT_STOP { position, color }).collect();
    // The render target's version: straight-alpha stops, gamma 2.2, clamped.
    let rt: &ID2D1RenderTarget = dc;
    unsafe { rt.CreateGradientStopCollection(&list, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) }
}

pub fn linear(dc: &ID2D1DeviceContext, list: &[(f32, D2D1_COLOR_F)]) -> Result<ID2D1LinearGradientBrush> {
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES::default();
    unsafe { dc.CreateLinearGradientBrush(&props, None, &stops(dc, list)?) }
}

pub fn radial(dc: &ID2D1DeviceContext, list: &[(f32, D2D1_COLOR_F)]) -> Result<ID2D1RadialGradientBrush> {
    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES::default();
    unsafe { dc.CreateRadialGradientBrush(&props, None, &stops(dc, list)?) }
}

impl Fx {
    fn new(dc: &ID2D1DeviceContext) -> Result<Self> {
        let black = |a| rgba(0, 0, 0, a);
        Ok(Self {
            idle: linear(dc, &IDLE_STOPS)?,
            drag: linear(dc, &DRAG_STOPS)?,
            fade: linear(dc, &[(0.0, black(1.0)), (1.0, black(0.0))])?,
            drag_fade: linear(dc, &[(0.0, black(1.0)), (0.22, black(0.92)), (0.58, black(0.45)), (1.0, black(0.0))])?,
            halo: radial(dc, &[(0.0, rgba(140, 217, 255, 0.55)), (0.6, rgba(89, 166, 255, 0.15)), (1.0, rgba(77, 140, 255, 0.0))])?,
        })
    }
}

const SWAP_FLAGS: DXGI_SWAP_CHAIN_FLAG = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT;

pub struct Fonts {
    pub title: IDWriteTextFormat,
    pub body: IDWriteTextFormat,
    pub small: IDWriteTextFormat,
    pub clock: IDWriteTextFormat,
    pub icon: IDWriteTextFormat,
    pub icon_large: IDWriteTextFormat,
    pub osd: IDWriteTextFormat,
    pub tiny: IDWriteTextFormat,
    pub label: IDWriteTextFormat,
    pub big: IDWriteTextFormat,
    pub icon_small: IDWriteTextFormat,
    pub icon_huge: IDWriteTextFormat,
    /// Lines in the lyrics column: bold, wrapping onto as many rows as they need.
    pub lyric: IDWriteTextFormat,
}

fn create_device() -> Result<ID3D11Device> {
    let mut last = None;
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let mut device = None;
        let hr = unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
        };
        match hr {
            Ok(()) => return Ok(device.unwrap()),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap())
}

fn text_format(
    dwrite: &IDWriteFactory,
    family: &windows::core::PCWSTR,
    weight: DWRITE_FONT_WEIGHT,
    size: f32,
) -> Result<IDWriteTextFormat> {
    unsafe {
        let f = dwrite.CreateTextFormat(*family, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))?;
        f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        let ellipsis = dwrite.CreateEllipsisTrimmingSign(&f)?;
        f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &ellipsis)?;
        Ok(f)
    }
}

/// The typeface for Brim's text, picked in the tray menu. All of them ship with Windows 11; the
/// icons stay Segoe Fluent Icons whatever this is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Font {
    #[default]
    SegoeVariable,
    SegoeUi,
    Bahnschrift,
    Cascadia,
}

impl Font {
    pub fn parse(s: &str) -> Self {
        match s {
            "segoe_ui" => Font::SegoeUi,
            "bahnschrift" => Font::Bahnschrift,
            "cascadia" => Font::Cascadia,
            _ => Font::SegoeVariable,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Font::SegoeVariable => "segoe_variable",
            Font::SegoeUi => "segoe_ui",
            Font::Bahnschrift => "bahnschrift",
            Font::Cascadia => "cascadia",
        }
    }

    pub const LABELS: &'static [&'static str] = &["Segoe Variable", "Segoe UI", "Bahnschrift", "Cascadia"];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn next(self) -> Self {
        match self {
            Font::SegoeVariable => Font::SegoeUi,
            Font::SegoeUi => Font::Bahnschrift,
            Font::Bahnschrift => Font::Cascadia,
            Font::Cascadia => Font::SegoeVariable,
        }
    }

    /// Family names for small text and for big text (the clock, titles, lyrics). Only Segoe UI
    /// Variable has separate cuts for the two.
    fn families(self) -> (&'static str, &'static str) {
        match self {
            Font::SegoeVariable => ("Segoe UI Variable Text", "Segoe UI Variable Display"),
            Font::SegoeUi => ("Segoe UI", "Segoe UI"),
            Font::Bahnschrift => ("Bahnschrift", "Bahnschrift"),
            Font::Cascadia => ("Cascadia Mono", "Cascadia Mono"),
        }
    }

    /// Size against Segoe's, so wide faces still fit the layouts' fixed columns.
    fn scale(self) -> f32 {
        match self {
            Font::Cascadia => 0.9,
            _ => 1.0,
        }
    }
}

/// Whether Windows has a font family by this name (Segoe UI Variable is missing on Windows 10).
fn installed(dwrite: &IDWriteFactory, family: &str) -> bool {
    unsafe {
        let mut fonts = None;
        if dwrite.GetSystemFontCollection(&mut fonts, false).is_err() {
            return false;
        }
        let Some(fonts) = fonts else { return false };
        let (mut index, mut found) = (0, windows::core::BOOL(0));
        fonts.FindFamilyName(&windows::core::HSTRING::from(family), &mut index, &mut found).is_ok() && found.as_bool()
    }
}

impl Fonts {
    fn new(dwrite: &IDWriteFactory, font: Font) -> Result<Self> {
        let font = if installed(dwrite, font.families().0) { font } else { Font::SegoeUi };
        let (ui, display) = font.families();
        let (ui, display) = (windows::core::HSTRING::from(ui), windows::core::HSTRING::from(display));
        let (ui, display) = (windows::core::PCWSTR(ui.as_ptr()), windows::core::PCWSTR(display.as_ptr()));
        let k = font.scale();
        let icons = w!("Segoe Fluent Icons");
        let fonts = Self {
            title: text_format(dwrite, &display, DWRITE_FONT_WEIGHT_SEMI_BOLD, 15.0 * k)?,
            body: text_format(dwrite, &ui, DWRITE_FONT_WEIGHT_NORMAL, 12.5 * k)?,
            small: text_format(dwrite, &ui, DWRITE_FONT_WEIGHT_NORMAL, 10.5 * k)?,
            clock: text_format(dwrite, &display, DWRITE_FONT_WEIGHT_SEMI_BOLD, 34.0 * k)?,
            icon: text_format(dwrite, &icons, DWRITE_FONT_WEIGHT_NORMAL, 14.0)?,
            icon_large: text_format(dwrite, &icons, DWRITE_FONT_WEIGHT_NORMAL, 20.0)?,
            osd: text_format(dwrite, &ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 12.5 * k)?,
            tiny: text_format(dwrite, &ui, DWRITE_FONT_WEIGHT_NORMAL, 9.5 * k)?,
            label: text_format(dwrite, &ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 11.5 * k)?,
            big: text_format(dwrite, &display, DWRITE_FONT_WEIGHT_BOLD, 30.0 * k)?,
            icon_small: text_format(dwrite, &icons, DWRITE_FONT_WEIGHT_NORMAL, 10.0)?,
            icon_huge: text_format(dwrite, &icons, DWRITE_FONT_WEIGHT_NORMAL, 26.0)?,
            lyric: text_format(dwrite, &display, DWRITE_FONT_WEIGHT_BOLD, 16.0 * k)?,
        };
        unsafe {
            fonts.lyric.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            fonts.lyric.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
        }
        for f in [&fonts.icon, &fonts.icon_large, &fonts.icon_small, &fonts.icon_huge] {
            unsafe { f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)? };
        }
        Ok(fonts)
    }
}

impl Gfx {
    pub fn new(hwnd: HWND, width: u32, height: u32, scale: f32, font: Font) -> Result<Self> {
        unsafe {
            let d3d = create_device()?;
            let dxgi: IDXGIDevice = d3d.cast()?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;

            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: SWAP_FLAGS.0 as u32,
                ..Default::default()
            };
            let swap = factory.CreateSwapChainForComposition(&d3d, &desc, None)?;
            let latency = swap.cast::<IDXGISwapChain2>()?.GetFrameLatencyWaitableObject();

            let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dc = d2d.CreateDevice(&dxgi)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = dcomp.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            dcomp.Commit()?;

            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let fonts = Fonts::new(&dwrite, font)?;

            let caps = D2D1_STROKE_STYLE_PROPERTIES1 {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                ..Default::default()
            };
            let round_caps = d2d.CreateStrokeStyle(&caps, None).ok().and_then(|s| s.cast::<ID2D1StrokeStyle>().ok());
            let fx = Fx::new(&dc)?;
            let gfx = Self { _d3d: d3d, dc, dwrite, swap, latency, _dcomp: dcomp, _target: target, _visual: visual, width, height, scale, fonts, round_caps, fx, back: RefCell::new(None) };
            Ok(gfx)
        }
    }

    /// Wait for the swap chain (at most 100 ms), make sure the back buffer is bound and begin
    /// drawing.
    pub fn begin_frame(&self) -> Result<()> {
        unsafe {
            WaitForSingleObjectEx(self.latency, 100, true);
        }
        self.bind_target()?;
        unsafe { self.dc.BeginDraw() };
        Ok(())
    }

    fn bind_target(&self) -> Result<()> {
        let mut back = self.back.borrow_mut();
        if back.is_some() {
            return Ok(());
        }
        unsafe {
            let surface: IDXGISurface = self.swap.GetBuffer(0)?;
            let dpi = 96.0 * self.scale;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: dpi,
                dpiY: dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: ManuallyDrop::new(None),
            };
            let bmp = self.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            self.dc.SetTarget(&bmp);
            self.dc.SetDpi(dpi, dpi);
            *back = Some(bmp);
        }
        Ok(())
    }

    /// Make every text format again in `font`.
    pub fn set_font(&mut self, font: Font) -> Result<()> {
        self.fonts = Fonts::new(&self.dwrite, font)?;
        Ok(())
    }

    pub fn resize(&mut self, width: u32, height: u32, scale: f32) -> Result<()> {
        if (width, height, scale) == (self.width, self.height, self.scale) {
            return Ok(());
        }
        // The swap chain can only resize once nothing holds its buffers.
        self.back.borrow_mut().take();
        unsafe {
            self.dc.SetTarget(None);
            self.swap.ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, SWAP_FLAGS)?;
        }
        self.width = width;
        self.height = height;
        self.scale = scale;
        Ok(())
    }

    /// End the D2D frame and present after `interval` vblanks. An error means the device was lost.
    pub fn end_frame(&self, interval: u32) -> Result<()> {
        unsafe {
            self.dc.EndDraw(None, None)?;
            self.swap.Present(interval, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }

    /// Upload premultiplied BGRA pixels as a drawable bitmap.
    pub fn bitmap(&self, pixels: &[u8], w: u32, h: u32) -> Result<ID2D1Bitmap1> {
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: ManuallyDrop::new(None),
        };
        unsafe { self.dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(pixels.as_ptr() as _), w * 4, &props) }
    }
}

impl Drop for Gfx {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.latency);
        }
    }
}
