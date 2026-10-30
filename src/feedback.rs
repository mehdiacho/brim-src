//! "Send feedback", from the Settings window: a small dark window where people pick what kind of
//! feedback it is (bug, idea, praise or question), write a message, and can add up to three
//! screenshots (captured, picked from a file or pasted) and, if they tick the box, their Brim
//! settings. It all goes to Brim's feedback endpoint (a Cloudflare Worker), which files it as an
//! issue in Brim's private GitHub repo for the developers. The Brim version and Windows build go
//! with each message; nothing else does.

use std::sync::Once;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Foundation::Uri;
use windows::Storage::Streams::UnicodeEncoding;
use windows::Web::Http::{HttpClient, HttpStringContent};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, ID2D1Bitmap};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_BITMAP, CF_UNICODETEXT};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::UI::Controls::{EM_SETCUEBANNER, SetWindowTheme};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{DefSubclassProc, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

use crate::ui::{self, Canvas};
use crate::util::{self, contains, from_wide, json_string, rect, rgba, wide};

const ENDPOINT: &str = "https://brim-feedback.mehdiacho.workers.dev/feedback";
const USER_AGENT: &str = concat!("Brim/", env!("CARGO_PKG_VERSION"), " (feedback)");

/// What the Worker takes: three screenshots of up to 4 MB each, and 8000 characters of settings.
const MAX_SHOTS: usize = 3;
const MAX_PNG: usize = 4 * 1024 * 1024 - 1024;
const MAX_SETTINGS: usize = 8000;
/// Screenshots wider than this are scaled down before they're sent.
const MAX_WIDTH: u32 = 1920;

/// The kinds of feedback, as the Worker names them, with their chip label and icon.
const KINDS: [(&str, &str, &str); 4] =
    [("bug", "Bug", "\u{EBE8}"), ("idea", "Idea", "\u{EA80}"), ("praise", "Praise", "\u{EB51}"), ("question", "Question", "\u{E9CE}")];
const IDEA: usize = 1;

const W: f32 = 500.0;
const H: f32 = 624.0;
const TITLE: f32 = 50.0;
const CHIP_TOP: f32 = 82.0;
const CHIP_W: f32 = 104.0;
const CHIP_H: f32 = 32.0;
const MESSAGE: D2D_RECT_F = D2D_RECT_F { left: 20.0, top: 146.0, right: W - 20.0, bottom: 266.0 };
const STRIP_TOP: f32 = 308.0;
const THUMB_W: f32 = 96.0;
const THUMB_H: f32 = 68.0;
const THUMB_GAP: f32 = 8.0;
const CAPTURE: D2D_RECT_F = D2D_RECT_F { left: 336.0, top: STRIP_TOP, right: W - 20.0, bottom: STRIP_TOP + 32.0 };
const ADD: D2D_RECT_F = D2D_RECT_F { left: 336.0, top: STRIP_TOP + 36.0, right: W - 20.0, bottom: STRIP_TOP + THUMB_H };
const CONTACT: D2D_RECT_F = D2D_RECT_F { left: 20.0, top: 420.0, right: W - 20.0, bottom: 454.0 };
const SETTINGS: D2D_RECT_F = D2D_RECT_F { left: 16.0, top: 464.0, right: 260.0, bottom: 496.0 };
const PRIVACY: D2D_RECT_F = D2D_RECT_F { left: 20.0, top: 500.0, right: W - 20.0, bottom: 534.0 };
const CLOSE: D2D_RECT_F = D2D_RECT_F { left: W - 52.0, top: 8.0, right: W - 12.0, bottom: 40.0 };
const SEND: D2D_RECT_F = D2D_RECT_F { left: W - 116.0, top: H - 54.0, right: W - 20.0, bottom: H - 20.0 };
const CANCEL: D2D_RECT_F = D2D_RECT_F { left: W - 220.0, top: H - 54.0, right: W - 124.0, bottom: H - 20.0 };
/// Edit-control background, matching the drawn field (the edits can't be translucent).
const FIELD: COLORREF = COLORREF(0x0025_2321);
const FIELD_D2D: D2D1_COLOR_F = rgba(0x21, 0x23, 0x25, 1.0);
const ERROR: D2D1_COLOR_F = rgba(255, 138, 118, 1.0);
const DIM: D2D1_COLOR_F = rgba(238, 240, 244, 0.3);
const INK: D2D1_COLOR_F = rgba(10, 12, 14, 1.0);

const ID_MESSAGE: usize = 1;
const ID_CONTACT: usize = 2;
const WM_SENT: u32 = WM_APP + 1;
/// Add the image on the clipboard, from Ctrl+V or Paste in either field.
const WM_PASTE_IMAGE: u32 = WM_APP + 2;
const T_CLOSE: usize = 1;
const T_CAPTURE: usize = 2;
const WM_MOUSELEAVE: u32 = 0x02A3;
const EM_LIMITTEXT: u32 = 0x00C5;
const EM_SETREADONLY: u32 = 0x00CF;

static OPEN: AtomicIsize = AtomicIsize::new(0);

#[derive(PartialEq)]
enum State {
    Editing,
    Sending,
    Sent,
    Failed(u16),
}

/// Something the pointer can be over.
#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Close,
    Send,
    Cancel,
    Kind(usize),
    Capture,
    Add,
    Remove(usize),
    Settings,
}

/// A screenshot, ready to send, with the thumbnail drawn for it.
struct Shot {
    png: Vec<u8>,
    thumb: Option<ID2D1Bitmap>,
}

struct Fonts {
    title: IDWriteTextFormat,
    body: IDWriteTextFormat,
    small: IDWriteTextFormat,
    hint: IDWriteTextFormat,
    note: IDWriteTextFormat,
    icons: IDWriteTextFormat,
    tiny: IDWriteTextFormat,
    button: IDWriteTextFormat,
}

struct Feedback {
    canvas: Option<Canvas>,
    fonts: Option<Fonts>,
    backdrop: bool,
    message: HWND,
    contact: HWND,
    font: HFONT,
    brush: HBRUSH,
    focus: usize,
    hot: Option<Hit>,
    state: State,
    empty: bool,
    kind: usize,
    shots: Vec<Shot>,
    settings: bool,
    /// A problem with the last screenshot, shown on the status line until the next change.
    notice: Option<&'static str>,
    capturing: bool,
}

/// Open the feedback window, or bring it forward if it's already open.
pub fn open() {
    let existing = OPEN.load(Ordering::Acquire);
    unsafe {
        if existing != 0 {
            let hwnd = HWND(existing as _);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
            return;
        }
        static CLASS: Once = Once::new();
        let instance = GetModuleHandleW(None).unwrap_or_default();
        CLASS.call_once(|| {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hIcon: LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default(),
                lpszClassName: w!("BrimFeedback"),
                ..Default::default()
            };
            RegisterClassW(&wc);
        });

        // Centre on the work area of the monitor under the cursor.
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let mut dpi = (96u32, 96u32);
        let _ = windows::Win32::UI::HiDpi::GetDpiForMonitor(mon, windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1);
        let scale = dpi.0.max(96) as f32 / 96.0;
        let (w, h) = ((W * scale) as i32, (H * scale) as i32);
        let wa = mi.rcWork;
        let (x, y) = (wa.left + (wa.right - wa.left - w) / 2, (wa.top + (wa.bottom - wa.top - h) / 2).max(wa.top));

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_APPWINDOW,
            w!("BrimFeedback"),
            w!("Send feedback to Brim"),
            WS_POPUP | WS_CLIPCHILDREN | WS_SYSMENU | WS_MINIMIZEBOX,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(instance.into()),
            None,
        ) else {
            return;
        };
        OPEN.store(hwnd.0 as isize, Ordering::Release);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

fn os_version() -> String {
    let read = |name: PCWSTR| unsafe {
        let mut buf = [0u16; 64];
        let mut len = (buf.len() * 2) as u32;
        let key = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
        if RegGetValueW(HKEY_LOCAL_MACHINE, key, name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut len)).is_ok() {
            from_wide(&buf)
        } else {
            String::new()
        }
    };
    let build = read(w!("CurrentBuild"));
    let release = read(w!("DisplayVersion"));
    // ProductName still says "Windows 10" on Windows 11; the build number tells them apart.
    let name = if build.parse::<u32>().unwrap_or(0) >= 22000 { "Windows 11" } else { "Windows 10" };
    format!("{name} {release} (build {build})").replace("  ", " ")
}

/// What's sent, as the Worker reads it.
struct Message {
    kind: &'static str,
    message: String,
    contact: String,
    images: Vec<Vec<u8>>,
    settings: Option<String>,
}

fn body(m: &Message, os: &str) -> String {
    let images: Vec<String> = m
        .images
        .iter()
        .map(|png| format!("{{\"type\":\"image/png\",\"data\":\"{}\"}}", brim_addon::base64::encode(png)))
        .collect();
    let mut out = format!(
        "{{\"kind\":{},\"message\":{},\"contact\":{},\"version\":{},\"os\":{},\"images\":[{}]",
        json_string(m.kind),
        json_string(&m.message),
        json_string(&m.contact),
        json_string(env!("CARGO_PKG_VERSION")),
        json_string(os),
        images.join(","),
    );
    if let Some(s) = &m.settings {
        out += &format!(",\"settings\":{}", json_string(s));
    }
    out + "}"
}

/// The first `MAX_SETTINGS` characters of settings.txt, if there is one.
fn settings_text() -> Option<String> {
    let text = std::fs::read_to_string(util::data_dir().join("settings.txt")).ok()?;
    Some(text.chars().take(MAX_SETTINGS).collect())
}

/// Post the message; the HTTP status, or 0 if it never got an answer. `BRIM_FEEDBACK_ENDPOINT`
/// points it elsewhere, for the live test.
fn post(m: &Message) -> windows::core::Result<u16> {
    let endpoint = std::env::var("BRIM_FEEDBACK_ENDPOINT").unwrap_or_else(|_| ENDPOINT.to_string());
    let client = HttpClient::new()?;
    client.DefaultRequestHeaders()?.UserAgent()?.TryParseAdd(&HSTRING::from(USER_AGENT))?;
    let content = HttpStringContent::CreateFromStringWithEncodingAndMediaType(
        &HSTRING::from(body(m, &os_version())),
        UnicodeEncoding::Utf8,
        &HSTRING::from("application/json"),
    )?;
    let response = client.PostAsync(&Uri::CreateUri(&HSTRING::from(endpoint))?, &content)?.join()?;
    Ok(response.StatusCode()?.0 as u16)
}

fn text_of(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd).max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        GetWindowTextW(hwnd, &mut buf);
        from_wide(&buf)
    }
}

fn wic() -> windows::core::Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

/// Encode `src` as a PNG under the Worker's limit: no wider than `MAX_WIDTH`, and smaller again
/// until it fits. `alpha` keeps transparency; screen grabs have none worth keeping.
fn encode(wic: &IWICImagingFactory, src: &IWICBitmapSource, alpha: bool) -> windows::core::Result<Vec<u8>> {
    let (mut w, mut h) = (0u32, 0u32);
    unsafe { src.GetSize(&mut w, &mut h)? };
    let mut fit = (MAX_WIDTH as f32 / w.max(1) as f32).min(1.0);
    let mut last = Err(windows::core::Error::from(E_FAIL));
    for _ in 0..5 {
        let (sw, sh) = (((w as f32 * fit) as u32).max(1), ((h as f32 * fit) as u32).max(1));
        last = unsafe { encode_at(wic, src, sw, sh, alpha) };
        if last.is_ok() {
            break;
        }
        fit *= 0.7;
    }
    last
}

/// One try: a PNG `w`×`h`, written into a buffer the size of the limit, so a bigger one fails.
unsafe fn encode_at(wic: &IWICImagingFactory, src: &IWICBitmapSource, w: u32, h: u32, alpha: bool) -> windows::core::Result<Vec<u8>> {
    unsafe {
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(src, w, h, WICBitmapInterpolationModeHighQualityCubic)?;
        let mut format = if alpha { GUID_WICPixelFormat32bppBGRA } else { GUID_WICPixelFormat24bppBGR };
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&scaler, &format, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        let mut buf = vec![0u8; MAX_PNG];
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(&mut buf)?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
        frame.Initialize(None)?;
        frame.SetSize(w, h)?;
        frame.SetPixelFormat(&mut format)?;
        frame.WriteSource(&conv, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()?;
        let mut size = 0u64;
        stream.Seek(0, windows::Win32::System::Com::STREAM_SEEK_CUR, Some(&mut size))?;
        buf.truncate(size as usize);
        Ok(buf)
    }
}

/// Premultiplied BGRA pixels for a `w`×`h` thumbnail: `src` cropped to fill it, with rounded
/// corners `r` pixels across.
fn thumb_pixels(wic: &IWICImagingFactory, src: &IWICBitmapSource, w: u32, h: u32, r: f32) -> windows::core::Result<Vec<u8>> {
    unsafe {
        let (mut sw, mut sh) = (0u32, 0u32);
        src.GetSize(&mut sw, &mut sh)?;
        let (sw, sh) = (sw.max(1), sh.max(1));
        let want = w as f32 / h as f32;
        let (cw, ch) = if sw as f32 / sh as f32 > want { (((sh as f32 * want) as u32).max(1), sh) } else { (sw, ((sw as f32 / want) as u32).max(1)) };
        let clip = wic.CreateBitmapClipper()?;
        let crop = WICRect { X: ((sw - cw) / 2) as i32, Y: ((sh - ch) / 2) as i32, Width: cw as i32, Height: ch as i32 };
        clip.Initialize(src, &crop)?;
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&clip, w, h, WICBitmapInterpolationModeFant)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&scaler, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        let mut px = vec![0u8; (w * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
        round_corners(&mut px, w, h, r);
        Ok(px)
    }
}

/// Fade out premultiplied pixels outside a rounded rectangle, with a one-pixel soft edge.
fn round_corners(px: &mut [u8], w: u32, h: u32, r: f32) {
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let dx = (r - fx).max(fx - (w as f32 - r)).max(0.0);
            let dy = (r - fy).max(fy - (h as f32 - r)).max(0.0);
            if dx == 0.0 || dy == 0.0 {
                continue;
            }
            let cover = (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            let i = ((y * w + x) * 4) as usize;
            for c in &mut px[i..i + 4] {
                *c = (*c as f32 * cover) as u8;
            }
        }
    }
}

/// The monitor `hwnd` is on, as a bitmap.
fn grab_monitor(wic: &IWICImagingFactory, hwnd: HWND) -> windows::core::Result<IWICBitmap> {
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let r = mi.rcMonitor;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp.into());
        let copied = BitBlt(mem, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY | CAPTUREBLT);
        SelectObject(mem, old);
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        let out = copied.and_then(|_| wic.CreateBitmapFromHBITMAP(bmp, HPALETTE::default(), WICBitmapIgnoreAlpha));
        let _ = DeleteObject(bmp.into());
        out
    }
}

/// The registered clipboard format browsers and the Snipping Tool put PNGs under.
fn png_format() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("PNG")) }
}

/// True when the clipboard holds an image and no text, so Ctrl+V should add a screenshot rather
/// than paste into the field.
fn clipboard_has_image() -> bool {
    unsafe {
        let image = IsClipboardFormatAvailable(CF_BITMAP.0 as u32).is_ok() || IsClipboardFormatAvailable(png_format()).is_ok();
        image && IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_err()
    }
}

impl Feedback {
    fn send(&mut self, hwnd: HWND) {
        if self.state == State::Sending || self.state == State::Sent || self.capturing {
            return;
        }
        let message = text_of(self.message).trim().to_string();
        if message.is_empty() {
            self.empty = true;
            unsafe {
                let _ = SetFocus(Some(self.message));
            }
            return;
        }
        let m = Message {
            kind: KINDS[self.kind].0,
            message,
            contact: text_of(self.contact).trim().to_string(),
            images: self.shots.iter().map(|s| s.png.clone()).collect(),
            settings: if self.settings { settings_text() } else { None },
        };
        self.state = State::Sending;
        self.notice = None;
        let target = hwnd.0 as isize;
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let status = post(&m).unwrap_or_else(|e| {
                util::log(format!("feedback: {e}"));
                0
            });
            unsafe {
                let _ = PostMessageW(Some(HWND(target as _)), WM_SENT, WPARAM(status as usize), LPARAM(0));
            }
        });
    }

    fn can_add(&self) -> bool {
        self.shots.len() < MAX_SHOTS && matches!(self.state, State::Editing | State::Failed(_)) && !self.capturing
    }

    /// Encode `src` and add it with its thumbnail; says so on the status line if it can't.
    fn add(&mut self, wic: &IWICImagingFactory, src: &IWICBitmapSource, alpha: bool) {
        if !self.can_add() {
            return;
        }
        let Ok(png) = encode(wic, src, alpha) else {
            self.notice = Some("Couldn't use that image. Try a PNG or JPEG.");
            return;
        };
        let thumb = self.canvas.as_ref().and_then(|c| {
            let (w, h) = ((THUMB_W * c.scale).round() as u32, (THUMB_H * c.scale).round() as u32);
            let px = thumb_pixels(wic, src, w, h, 6.0 * c.scale).ok()?;
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            unsafe { c.rt.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr() as _), w * 4, &props).ok() }
        });
        self.shots.push(Shot { png, thumb });
        self.notice = None;
        if let State::Failed(_) = self.state {
            self.state = State::Editing;
        }
    }

    /// Hide the window, then grab its monitor once it's gone (`T_CAPTURE`).
    fn start_capture(&mut self, hwnd: HWND) {
        if !self.can_add() {
            return;
        }
        self.capturing = true;
        self.hot = None;
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
            SetTimer(Some(hwnd), T_CAPTURE, 300, None);
        }
    }

    fn finish_capture(&mut self, hwnd: HWND) {
        let grabbed = wic().and_then(|f| grab_monitor(&f, hwnd).map(|b| (f, b)));
        self.capturing = false;
        match grabbed {
            Ok((f, bmp)) => self.add(&f, &bmp.into(), false),
            Err(_) => self.notice = Some("Couldn't capture the screen."),
        }
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
    }

    /// Pick PNG or JPEG files to add, as many as there's room for.
    fn pick_files(&mut self, hwnd: HWND) {
        if !self.can_add() {
            return;
        }
        let paths = unsafe {
            let pick = || -> windows::core::Result<Vec<String>> {
                let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
                let filters = [COMDLG_FILTERSPEC { pszName: w!("Images (PNG, JPEG)"), pszSpec: w!("*.png;*.jpg;*.jpeg") }];
                dialog.SetFileTypes(&filters)?;
                dialog.SetTitle(w!("Add a screenshot"))?;
                dialog.SetOptions(dialog.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST)?;
                dialog.Show(Some(hwnd))?;
                let items = dialog.GetResults()?;
                let mut out = Vec::new();
                for i in 0..items.GetCount()? {
                    let path = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                    out.push(path.to_string().unwrap_or_default());
                    windows::Win32::System::Com::CoTaskMemFree(Some(path.0 as _));
                }
                Ok(out)
            };
            pick().unwrap_or_default()
        };
        let Ok(f) = wic() else { return };
        for path in paths {
            let frame = unsafe {
                f.CreateDecoderFromFilename(&HSTRING::from(path.as_str()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
                    .and_then(|d| d.GetFrame(0))
            };
            match frame {
                Ok(frame) => self.add(&f, &frame.into(), true),
                Err(_) => self.notice = Some("Couldn't open that image. Try a PNG or JPEG."),
            }
        }
    }

    /// Add the image on the clipboard: its PNG if it has one, or else its bitmap.
    fn paste(&mut self, hwnd: HWND) {
        if !self.can_add() {
            if self.shots.len() >= MAX_SHOTS {
                self.notice = Some("Three screenshots is the most. Remove one to add another.");
            }
            return;
        }
        let Ok(f) = wic() else { return };
        unsafe {
            if OpenClipboard(Some(hwnd)).is_err() {
                return;
            }
            let png = GetClipboardData(png_format()).ok().and_then(|h| {
                let g = HGLOBAL(h.0);
                let p = GlobalLock(g) as *const u8;
                if p.is_null() {
                    return None;
                }
                let bytes = std::slice::from_raw_parts(p, GlobalSize(g)).to_vec();
                let _ = GlobalUnlock(g);
                Some(bytes)
            });
            let bitmap = if png.is_none() {
                GetClipboardData(CF_BITMAP.0 as u32).ok().and_then(|h| f.CreateBitmapFromHBITMAP(HBITMAP(h.0), HPALETTE::default(), WICBitmapIgnoreAlpha).ok())
            } else {
                None
            };
            let _ = CloseClipboard();
            if let Some(mut bytes) = png {
                let frame = f.CreateStream().and_then(|s| {
                    s.InitializeFromMemory(&mut bytes)?;
                    f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnLoad)?.GetFrame(0)
                });
                match frame {
                    Ok(frame) => self.add(&f, &frame.into(), true),
                    Err(_) => self.notice = Some("Couldn't use the image on the clipboard."),
                }
            } else if let Some(bmp) = bitmap {
                self.add(&f, &bmp.into(), false);
            }
        }
    }

    fn chip(i: usize) -> D2D_RECT_F {
        rect(20.0 + i as f32 * (CHIP_W + 8.0), CHIP_TOP, CHIP_W, CHIP_H)
    }

    fn thumb(i: usize) -> D2D_RECT_F {
        rect(20.0 + i as f32 * (THUMB_W + THUMB_GAP), STRIP_TOP, THUMB_W, THUMB_H)
    }

    /// The remove button's hit area: the thumbnail's top-right corner.
    fn remove(i: usize) -> D2D_RECT_F {
        let t = Self::thumb(i);
        D2D_RECT_F { left: t.right - 30.0, top: t.top, right: t.right, bottom: t.top + 30.0 }
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let fixed = [(CLOSE, Hit::Close), (SEND, Hit::Send), (CANCEL, Hit::Cancel), (CAPTURE, Hit::Capture), (ADD, Hit::Add), (SETTINGS, Hit::Settings)];
        if let Some((_, h)) = fixed.iter().find(|(r, _)| contains(r, x, y)) {
            return Some(*h);
        }
        if let Some(i) = (0..KINDS.len()).find(|&i| contains(&Self::chip(i), x, y)) {
            return Some(Hit::Kind(i));
        }
        (0..self.shots.len()).find(|&i| contains(&Self::remove(i), x, y)).map(Hit::Remove)
    }

    fn status(&self) -> (String, D2D1_COLOR_F) {
        match self.state {
            State::Editing if self.empty => ("Write a message first.".into(), ERROR),
            State::Editing | State::Failed(_) if self.notice.is_some() => (self.notice.unwrap_or_default().into(), ERROR),
            State::Editing => {
                let mut parts = vec![format!("Brim {}", env!("CARGO_PKG_VERSION")), "your Windows version".to_string()];
                match self.shots.len() {
                    0 => {}
                    1 => parts.push("1 screenshot".into()),
                    n => parts.push(format!("{n} screenshots")),
                }
                if self.settings {
                    parts.push("your Brim settings".into());
                }
                let last = parts.pop().unwrap_or_default();
                (format!("Sent with {} and {last}.", parts.join(", ")), ui::MIST)
            }
            State::Sending => ("Sending…".into(), ui::MIST),
            State::Sent => ("Thanks! Your message is on its way.".into(), ui::GREEN),
            State::Failed(429) => ("That's a lot of messages this hour. Try again later.".into(), ERROR),
            State::Failed(413) | State::Failed(400) => ("It didn't go through. Try fewer or smaller screenshots.".into(), ERROR),
            State::Failed(_) => ("Couldn't send it. Check your connection and try again.".into(), ERROR),
        }
    }

    fn paint(&self) {
        let (Some(c), Some(f)) = (&self.canvas, &self.fonts) else { return };
        let editable = matches!(self.state, State::Editing | State::Failed(_));
        c.begin(ui::panel(self.backdrop));
        c.text("Send feedback", &f.title, rect(20.0, 0.0, W - 80.0, TITLE), ui::TEXT);
        if self.hot == Some(Hit::Close) {
            c.fill(CLOSE, 6.0, ui::HOVER);
        }
        c.text("\u{E8BB}", &f.icons, CLOSE, ui::TEXT);
        c.text("What works, what breaks, what you'd like next.", &f.body, rect(20.0, TITLE - 4.0, W - 40.0, 22.0), ui::MIST);

        // Kind chips: exactly one is on.
        for (i, (_, name, icon)) in KINDS.iter().enumerate() {
            let r = Self::chip(i);
            let on = self.kind == i;
            if on {
                c.fill(r, CHIP_H / 2.0, rgba(107, 220, 140, 0.16));
                c.stroke(r, CHIP_H / 2.0, rgba(107, 220, 140, 0.9), 1.0);
            } else {
                if self.hot == Some(Hit::Kind(i)) && editable {
                    c.fill(r, CHIP_H / 2.0, ui::HOVER);
                }
                c.stroke(r, CHIP_H / 2.0, ui::FAINT, 1.0);
            }
            let ink = if on { ui::TEXT } else { ui::MIST };
            c.text(icon, &f.icons, rect(r.left + 12.0, r.top, 18.0, CHIP_H), if on { ui::GREEN } else { ink });
            c.text(name, &f.body, rect(r.left + 36.0, r.top, CHIP_W - 44.0, CHIP_H), ink);
        }

        let label = |text: &str, top: f32| c.text(text, &f.small, rect(MESSAGE.left + 2.0, top - 24.0, W - 44.0, 20.0), ui::MIST);
        label("Message", MESSAGE.top);
        label("Screenshots, up to 3", STRIP_TOP);
        label("Your email or handle, if you'd like a reply (optional)", CONTACT.top);
        for (r, id) in [(MESSAGE, ID_MESSAGE), (CONTACT, ID_CONTACT)] {
            c.fill(r, 8.0, FIELD_D2D);
            let edge = if id == ID_MESSAGE && self.empty {
                ERROR
            } else if self.focus == id {
                ui::GREEN
            } else {
                ui::FAINT
            };
            c.stroke(r, 8.0, edge, if self.focus == id || (id == ID_MESSAGE && self.empty) { 1.5 } else { 1.0 });
        }

        // Screenshot strip: thumbnails, empty slots, and the two ways to add one.
        if self.shots.is_empty() {
            let r = D2D_RECT_F { left: 20.0, top: STRIP_TOP, right: Self::thumb(MAX_SHOTS - 1).right, bottom: STRIP_TOP + THUMB_H };
            c.stroke(r, 8.0, ui::FAINT, 1.0);
            c.text("Paste one with Ctrl+V,\nor capture or add one.", &f.hint, r, DIM);
        }
        for i in 0..MAX_SHOTS {
            let r = Self::thumb(i);
            let Some(shot) = self.shots.get(i) else {
                if !self.shots.is_empty() {
                    c.stroke(r, 6.0, ui::FAINT, 1.0);
                }
                continue;
            };
            match &shot.thumb {
                Some(b) => unsafe { c.rt.DrawBitmap(b, Some(&r), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) },
                None => c.fill(r, 6.0, FIELD_D2D),
            }
            c.stroke(r, 6.0, rgba(255, 255, 255, 0.1), 1.0);
            if editable {
                let (cx, cy) = (r.right - 13.0, r.top + 13.0);
                let dot = D2D_RECT_F { left: cx - 9.0, top: cy - 9.0, right: cx + 9.0, bottom: cy + 9.0 };
                let hot = self.hot == Some(Hit::Remove(i));
                c.fill(dot, 9.0, rgba(12, 13, 15, if hot { 0.92 } else { 0.72 }));
                c.text("\u{E711}", &f.tiny, dot, if hot { ui::TEXT } else { rgba(238, 240, 244, 0.85) });
            }
        }
        let room = self.can_add();
        for (r, hit, icon, text) in [(CAPTURE, Hit::Capture, "\u{E722}", "Capture screen"), (ADD, Hit::Add, "\u{E8B9}", "Add image…")] {
            if room && self.hot == Some(hit) {
                c.fill(r, 8.0, ui::HOVER);
            }
            c.stroke(r, 8.0, ui::FAINT, 1.0);
            let ink = if room { ui::TEXT } else { DIM };
            c.text(icon, &f.icons, rect(r.left + 10.0, r.top, 18.0, r.bottom - r.top), ink);
            c.text(text, &f.body, rect(r.left + 34.0, r.top, r.right - r.left - 40.0, r.bottom - r.top), ink);
        }

        // The opt-in for settings.txt.
        let bx = rect(SETTINGS.left + 4.0, (SETTINGS.top + SETTINGS.bottom) / 2.0 - 8.0, 16.0, 16.0);
        if self.settings {
            c.fill(bx, 4.0, ui::GREEN);
            c.text("\u{E73E}", &f.tiny, bx, INK);
        } else {
            if self.hot == Some(Hit::Settings) && editable {
                c.fill(bx, 4.0, ui::HOVER);
            }
            c.stroke(bx, 4.0, rgba(238, 240, 244, 0.45), 1.0);
        }
        c.text("Include my Brim settings", &f.body, rect(bx.right + 10.0, SETTINGS.top, 220.0, SETTINGS.bottom - SETTINGS.top), ui::TEXT);

        c.text(
            "It goes to the Brim developers as an issue in a private GitHub repo, and nowhere else. Screenshots show whatever is on screen, so look them over first.",
            &f.note,
            PRIVACY,
            ui::MIST,
        );
        let (status, color) = self.status();
        c.text(&status, &f.small, rect(20.0, PRIVACY.bottom + 6.0, W - 40.0, 20.0), color);

        if self.hot == Some(Hit::Cancel) {
            c.fill(CANCEL, 8.0, ui::HOVER);
        }
        c.stroke(CANCEL, 8.0, ui::FAINT, 1.0);
        c.text(if self.state == State::Sent { "Close" } else { "Cancel" }, &f.button, CANCEL, ui::TEXT);
        let busy = matches!(self.state, State::Sending | State::Sent);
        let fill = if busy { rgba(107, 220, 140, 0.45) } else if self.hot == Some(Hit::Send) { rgba(130, 232, 160, 1.0) } else { ui::GREEN };
        c.fill(SEND, 8.0, fill);
        c.text(if self.state == State::Sending { "Sending" } else { "Send" }, &f.button, SEND, INK);
        c.end();
    }

    fn click(&mut self, hwnd: HWND, hit: Hit) {
        let editable = matches!(self.state, State::Editing | State::Failed(_));
        match hit {
            Hit::Close | Hit::Cancel => unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            Hit::Send => self.send(hwnd),
            Hit::Kind(i) if editable => self.kind = i,
            Hit::Settings if editable => self.settings = !self.settings,
            Hit::Remove(i) if editable && i < self.shots.len() => {
                self.shots.remove(i);
                self.notice = None;
            }
            Hit::Capture => self.start_capture(hwnd),
            Hit::Add => self.pick_files(hwnd),
            _ => {}
        }
    }

    fn create_children(&mut self, hwnd: HWND, scale: f32) {
        unsafe {
            let instance = GetModuleHandleW(None).unwrap_or_default();
            self.font = CreateFontW(
                -(14.0 * scale).round() as i32,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI Variable Text"),
            );
            self.brush = CreateSolidBrush(FIELD);
            let make = |id: usize, r: D2D_RECT_F, style: WINDOW_STYLE| {
                let (pad_x, pad_y) = (10.0, if id == ID_MESSAGE { 8.0 } else { 7.0 });
                let edit = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("EDIT"),
                    None,
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | style,
                    ((r.left + pad_x) * scale) as i32,
                    ((r.top + pad_y) * scale) as i32,
                    ((r.right - r.left - pad_x * 2.0) * scale) as i32,
                    ((r.bottom - r.top - pad_y * 2.0) * scale) as i32,
                    Some(hwnd),
                    Some(HMENU(id as _)),
                    Some(instance.into()),
                    None,
                )
                .unwrap_or_default();
                SendMessageW(edit, WM_SETFONT, Some(WPARAM(self.font.0 as usize)), Some(LPARAM(1)));
                let _ = SetWindowTheme(edit, w!("DarkMode_Explorer"), None);
                let _ = SetWindowSubclass(edit, Some(edit_proc), id, hwnd.0 as usize);
                edit
            };
            let multi = WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32);
            self.message = make(ID_MESSAGE, MESSAGE, multi);
            self.contact = make(ID_CONTACT, CONTACT, WINDOW_STYLE(ES_AUTOHSCROLL as u32));
            SendMessageW(self.message, EM_LIMITTEXT, Some(WPARAM(4000)), None);
            SendMessageW(self.contact, EM_LIMITTEXT, Some(WPARAM(200)), None);
            let cue = wide("name@example.com");
            SendMessageW(self.contact, EM_SETCUEBANNER, Some(WPARAM(0)), Some(LPARAM(cue.as_ptr() as isize)));
            let _ = SetFocus(Some(self.message));
        }
    }
}

/// Keys the edits shouldn't handle themselves: Tab moves between fields, Esc closes, Ctrl+Enter
/// sends, and Ctrl+V (or Paste) with only an image on the clipboard adds it as a screenshot.
unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, id: usize, parent: usize) -> LRESULT {
    let parent = HWND(parent as _);
    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
    let post = |msg: u32, wp: usize| unsafe {
        let _ = PostMessageW(Some(parent), msg, WPARAM(wp), LPARAM(0));
    };
    match msg {
        WM_KEYDOWN => match VIRTUAL_KEY(wp.0 as u16) {
            VK_TAB => {
                let other = if id == ID_MESSAGE { ID_CONTACT } else { ID_MESSAGE };
                unsafe {
                    if let Ok(next) = GetDlgItem(Some(parent), other as i32) {
                        let _ = SetFocus(Some(next));
                    }
                }
                return LRESULT(0);
            }
            VK_ESCAPE => {
                post(WM_CLOSE, 0);
                return LRESULT(0);
            }
            VK_RETURN if ctrl || id == ID_CONTACT => {
                post(WM_COMMAND, IDOK.0 as usize);
                return LRESULT(0);
            }
            VK_V if ctrl && clipboard_has_image() => {
                post(WM_PASTE_IMAGE, 0);
                return LRESULT(0);
            }
            _ => {}
        },
        WM_PASTE if clipboard_has_image() => {
            post(WM_PASTE_IMAGE, 0);
            return LRESULT(0);
        }
        // Swallow the characters those keys would type (and the beep for them).
        WM_CHAR if matches!(wp.0, 0x09 | 0x1B | 0x0A) || (wp.0 == 0x0D && (ctrl || id == ID_CONTACT)) => return LRESULT(0),
        WM_CHAR if wp.0 == 0x16 && clipboard_has_image() => return LRESULT(0),
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_CREATE {
        let scale = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0;
        let mut fb = Box::new(Feedback {
            canvas: None,
            fonts: None,
            backdrop: ui::style(hwnd, false),
            message: HWND::default(),
            contact: HWND::default(),
            font: HFONT::default(),
            brush: HBRUSH::default(),
            focus: ID_MESSAGE,
            hot: None,
            state: State::Editing,
            empty: false,
            kind: IDEA,
            shots: Vec::new(),
            settings: false,
            notice: None,
            capturing: false,
        });
        if let Ok(c) = Canvas::new(hwnd) {
            let f = |family, weight, size| ui::format(&c.dwrite, family, weight, size);
            if let (Ok(title), Ok(body), Ok(small), Ok(hint), Ok(note), Ok(icons), Ok(tiny), Ok(button)) = (
                f(ui::UI, DWRITE_FONT_WEIGHT_SEMI_BOLD, 15.0),
                f(ui::UI, DWRITE_FONT_WEIGHT_NORMAL, 12.5),
                f(ui::UI, DWRITE_FONT_WEIGHT_NORMAL, 11.5),
                f(ui::UI, DWRITE_FONT_WEIGHT_NORMAL, 11.5),
                f(ui::UI, DWRITE_FONT_WEIGHT_NORMAL, 11.5),
                f(ui::ICONS, DWRITE_FONT_WEIGHT_NORMAL, 11.0),
                f(ui::ICONS, DWRITE_FONT_WEIGHT_NORMAL, 8.0),
                f(ui::UI, DWRITE_FONT_WEIGHT_SEMI_BOLD, 12.5),
            ) {
                unsafe {
                    let _ = icons.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                    let _ = tiny.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                    let _ = button.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                    let _ = hint.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                    let _ = hint.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
                    let _ = note.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
                    let _ = note.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                }
                fb.fonts = Some(Fonts { title, body, small, hint, note, icons, tiny, button });
            }
            fb.canvas = Some(c);
        }
        fb.create_children(hwnd, scale);
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(fb) as isize) };
        return LRESULT(0);
    }
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Feedback;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    let fb = unsafe { &mut *ptr };
    let scale = fb.canvas.as_ref().map_or(1.0, |c| c.scale);
    let point = || ((lp.0 & 0xFFFF) as i16 as f32 / scale, (lp.0 >> 16) as i16 as f32 / scale);
    let repaint = || unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    };
    match msg {
        WM_PAINT => {
            fb.paint();
            unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            }
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_NCHITTEST => {
            let mut pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: (lp.0 >> 16) as i16 as i32 };
            unsafe {
                let _ = ScreenToClient(hwnd, &mut pt);
            }
            let (x, y) = (pt.x as f32 / scale, pt.y as f32 / scale);
            let over_close = contains(&CLOSE, x, y);
            return LRESULT(if y < TITLE && !over_close { HTCAPTION } else { HTCLIENT } as isize);
        }
        WM_MOUSEMOVE => {
            let (x, y) = point();
            let hot = fb.hit(x, y);
            if hot != fb.hot {
                fb.hot = hot;
                repaint();
            }
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
        }
        WM_MOUSELEAVE => {
            fb.hot = None;
            repaint();
        }
        WM_LBUTTONUP => {
            let (x, y) = point();
            if let Some(hit) = fb.hit(x, y) {
                fb.click(hwnd, hit);
                repaint();
            }
        }
        WM_PASTE_IMAGE => {
            fb.paste(hwnd);
            repaint();
        }
        WM_COMMAND => {
            let (id, code) = (wp.0 & 0xFFFF, ((wp.0 >> 16) & 0xFFFF) as u32);
            if id == IDOK.0 as usize && lp.0 == 0 {
                fb.send(hwnd);
            } else if code == EN_SETFOCUS {
                fb.focus = id;
            } else if code == EN_KILLFOCUS && fb.focus == id {
                fb.focus = 0;
            } else if code == EN_CHANGE && id == ID_MESSAGE && fb.empty {
                fb.empty = false;
            } else if code == EN_CHANGE && matches!(fb.state, State::Failed(_)) {
                fb.state = State::Editing;
            } else {
                return LRESULT(0);
            }
            repaint();
        }
        // Read-only edits (once sent) ask with WM_CTLCOLORSTATIC, and stay dark the same way.
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => unsafe {
            let dc = HDC(wp.0 as _);
            SetTextColor(dc, COLORREF(0x00F4_F0EE));
            SetBkColor(dc, FIELD);
            return LRESULT(fb.brush.0 as isize);
        },
        WM_SENT => {
            let status = wp.0 as u16;
            if (200..300).contains(&status) {
                fb.state = State::Sent;
                unsafe {
                    SendMessageW(fb.message, EM_SETREADONLY, Some(WPARAM(1)), None);
                    SendMessageW(fb.contact, EM_SETREADONLY, Some(WPARAM(1)), None);
                    SetTimer(Some(hwnd), T_CLOSE, 1600, None);
                }
            } else {
                fb.state = State::Failed(status);
            }
            repaint();
        }
        WM_TIMER if wp.0 == T_CLOSE => unsafe {
            let _ = DestroyWindow(hwnd);
        },
        WM_TIMER if wp.0 == T_CAPTURE => {
            unsafe {
                let _ = KillTimer(Some(hwnd), T_CAPTURE);
            }
            fb.finish_capture(hwnd);
            repaint();
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xFFFF) as u32 != WA_INACTIVE {
                let target = if fb.focus == ID_CONTACT { fb.contact } else { fb.message };
                unsafe {
                    let _ = SetFocus(Some(target));
                }
            }
        }
        WM_DESTROY => unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            OPEN.store(0, Ordering::Release);
            let fb = Box::from_raw(ptr);
            let _ = DeleteObject(fb.font.into());
            let _ = DeleteObject(fb.brush.into());
        },
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_carries_every_field() {
        let m = Message {
            kind: "bug",
            message: "Hi \"there\"".into(),
            contact: "me".into(),
            images: vec![vec![0x89, b'P', b'N', b'G']],
            settings: Some("shape=pill".into()),
        };
        let b = body(&m, "Windows 11");
        assert!(b.starts_with("{\"kind\":\"bug\",\"message\":\"Hi \\\"there\\\"\""));
        assert!(b.contains("\"images\":[{\"type\":\"image/png\",\"data\":\"iVBORw==\"}]"));
        assert!(b.ends_with(",\"settings\":\"shape=pill\"}"));
    }

    #[test]
    fn body_leaves_settings_out_unless_asked() {
        let m = Message { kind: "idea", message: "x".into(), contact: String::new(), images: vec![], settings: None };
        let b = body(&m, "");
        assert!(b.contains("\"images\":[]"));
        assert!(!b.contains("settings"));
    }

    #[test]
    fn corners_fade_and_middle_stays() {
        let (w, h) = (20u32, 10u32);
        let mut px = vec![255u8; (w * h * 4) as usize];
        round_corners(&mut px, w, h, 4.0);
        assert_eq!(px[0], 0, "the very corner is clear");
        let mid = ((5 * w + 10) * 4) as usize;
        assert_eq!(px[mid], 255, "the middle is untouched");
    }
}
