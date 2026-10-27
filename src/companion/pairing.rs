//! "Pair a phone…": a small dark window with the pairing QR code, the address to type in by hand,
//! and how it's going. The code's one-time secret dies when the window closes.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Mutex, Once};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use super::qr::Qr;
use crate::ui::{self, Canvas};
use crate::util::{contains, rect, rgba};

const W: f32 = 360.0;
const H: f32 = 500.0;
const TITLE: f32 = 50.0;
const CLOSE: D2D_RECT_F = D2D_RECT_F { left: W - 52.0, top: 8.0, right: W - 12.0, bottom: 40.0 };
const CODE: D2D_RECT_F = D2D_RECT_F { left: 40.0, top: 92.0, right: W - 40.0, bottom: 92.0 + W - 80.0 };
/// Posted to the window when the phone has paired; the name is in `PAIRED`.
const WM_PAIRED: u32 = WM_APP + 1;
const T_CLOSE: usize = 1;
const T_TICK: usize = 2;
const WM_MOUSELEAVE: u32 = 0x02A3;

static OPEN: AtomicIsize = AtomicIsize::new(0);
static PAIRED: Mutex<Option<String>> = Mutex::new(None);

struct Pairing {
    canvas: Option<Canvas>,
    fonts: Option<(IDWriteTextFormat, IDWriteTextFormat, IDWriteTextFormat, IDWriteTextFormat)>,
    backdrop: bool,
    qr: Option<Qr>,
    address: String,
    opened: std::time::Instant,
    paired: Option<String>,
    hot: bool,
}

/// Open the pairing window, or bring it forward. Brim starts listening as it opens.
pub fn open() {
    let existing = OPEN.load(Ordering::Acquire);
    unsafe {
        if existing != 0 {
            let hwnd = HWND(existing as _);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
            return;
        }
    }
    let Some(link) = super::begin_pairing() else {
        crate::util::log("companion: pairing couldn't start");
        return;
    };
    *PAIRED.lock().unwrap() = None;
    let state = Box::new(Pairing {
        canvas: None,
        fonts: None,
        backdrop: false,
        qr: Qr::encode(link.as_bytes()),
        address: address_line(&link),
        opened: std::time::Instant::now(),
        paired: None,
        hot: false,
    });
    unsafe {
        static CLASS: Once = Once::new();
        let instance = GetModuleHandleW(None).unwrap_or_default();
        CLASS.call_once(|| {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hIcon: LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default(),
                lpszClassName: w!("BrimPairing"),
                ..Default::default()
            };
            RegisterClassW(&wc);
        });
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
        let (x, y) = (wa.left + (wa.right - wa.left - w) / 2, wa.top + (wa.bottom - wa.top - h) / 2);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_APPWINDOW,
            w!("BrimPairing"),
            w!("Pair a phone with Brim"),
            WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX,
            x,
            y,
            w,
            h,
            None,
            None,
            Some(instance.into()),
            Some(Box::into_raw(state) as _),
        ) else {
            super::end_pairing();
            return;
        };
        OPEN.store(hwnd.0 as isize, Ordering::Release);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// The phone paired: say so, then close.
pub fn paired(name: &str) {
    *PAIRED.lock().unwrap() = Some(name.to_string());
    let hwnd = OPEN.load(Ordering::Acquire);
    if hwnd != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as _)), WM_PAIRED, WPARAM(0), LPARAM(0));
        }
    }
}

/// "192.168.0.10 · port 47821", from the link's `h` and `p`.
fn address_line(link: &str) -> String {
    let query = link.split_once('?').map_or("", |q| q.1);
    let get = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(k).and_then(|v| v.strip_prefix('='))).unwrap_or("");
    let host = get("h").split(',').next().unwrap_or("");
    format!("{host} · port {}", get("p"))
}

impl Pairing {
    fn paint(&self) {
        let (Some(c), Some((title, body, small, icons))) = (&self.canvas, &self.fonts) else { return };
        c.begin(ui::panel(self.backdrop));
        c.text("Pair a phone", title, rect(20.0, 0.0, W - 80.0, TITLE), ui::TEXT);
        if self.hot {
            c.fill(CLOSE, 6.0, ui::HOVER);
        }
        c.text("\u{E8BB}", icons, CLOSE, ui::TEXT);
        c.text("Scan this with the Brim app on your Android phone.", body, rect(20.0, TITLE - 4.0, W - 40.0, 22.0), ui::MIST);

        c.fill(CODE, 12.0, rgba(255, 255, 255, 1.0));
        if let Some(qr) = &self.qr {
            // Four modules of quiet zone, as readers expect. Every module is a whole number of
            // pixels on the pixel grid: uneven ones can make a scanner misread the code.
            let px = 1.0 / c.scale;
            let side = CODE.right - CODE.left;
            let cell = (side * c.scale / (qr.size + 8) as f32).floor().max(1.0) * px;
            let inset = (side - cell * qr.size as f32) / 2.0;
            let snap = |v: f32| (v * c.scale).round() * px;
            let (x0, y0) = (snap(CODE.left + inset), snap(CODE.top + inset));
            unsafe { c.rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED) };
            let ink = rgba(10, 12, 14, 1.0);
            for y in 0..qr.size {
                let mut x = 0;
                while x < qr.size {
                    if !qr.dark(x, y) {
                        x += 1;
                        continue;
                    }
                    let start = x;
                    while x < qr.size && qr.dark(x, y) {
                        x += 1;
                    }
                    c.fill(rect(x0 + start as f32 * cell, y0 + y as f32 * cell, (x - start) as f32 * cell, cell), 0.0, ink);
                }
            }
            unsafe { c.rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        }

        let below = CODE.bottom + 16.0;
        c.text("Or type this in the app:", small, rect(20.0, below, W - 40.0, 18.0), ui::MIST);
        c.text(&self.address, body, rect(20.0, below + 20.0, W - 40.0, 22.0), ui::TEXT);
        let (status, color) = match &self.paired {
            Some(name) => (format!("Paired with {name}."), ui::GREEN),
            None => {
                let left = super::PAIR_FOR.saturating_sub(self.opened.elapsed()).as_secs().div_ceil(60);
                (format!("Waiting for your phone… The code works for {left} more min."), ui::MIST)
            }
        };
        c.text(&status, small, rect(20.0, H - 40.0, W - 40.0, 20.0), color);
        c.end();
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = unsafe { &*(lp.0 as *const CREATESTRUCTW) };
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize) };
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Pairing;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    let p = unsafe { &mut *ptr };
    let scale = p.canvas.as_ref().map_or(1.0, |c| c.scale);
    let repaint = || unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    };
    let close = || unsafe {
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    };
    match msg {
        WM_CREATE => {
            p.backdrop = ui::style(hwnd, true);
            if let Ok(c) = Canvas::new(hwnd) {
                let f = |family, weight, size| ui::format(&c.dwrite, family, weight, size);
                if let (Ok(title), Ok(body), Ok(small), Ok(icons)) = (
                    f(ui::UI, DWRITE_FONT_WEIGHT_SEMI_BOLD, 15.0),
                    f(ui::UI, DWRITE_FONT_WEIGHT_NORMAL, 12.5),
                    f(ui::UI, DWRITE_FONT_WEIGHT_NORMAL, 11.5),
                    f(ui::ICONS, DWRITE_FONT_WEIGHT_NORMAL, 11.0),
                ) {
                    unsafe {
                        let _ = icons.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                    }
                    p.fonts = Some((title, body, small, icons));
                }
                p.canvas = Some(c);
            }
            // The countdown, once a minute is plenty, plus the code's expiry.
            unsafe { SetTimer(Some(hwnd), T_TICK, 30_000, None) };
        }
        WM_PAINT => {
            p.paint();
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
            return LRESULT(if y < TITLE && !contains(&CLOSE, x, y) { HTCAPTION } else { HTCLIENT } as isize);
        }
        WM_MOUSEMOVE => {
            let (x, y) = ((lp.0 & 0xFFFF) as i16 as f32 / scale, (lp.0 >> 16) as i16 as f32 / scale);
            let hot = contains(&CLOSE, x, y);
            if hot != p.hot {
                p.hot = hot;
                repaint();
            }
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
        }
        WM_MOUSELEAVE => {
            p.hot = false;
            repaint();
        }
        WM_LBUTTONUP => {
            let (x, y) = ((lp.0 & 0xFFFF) as i16 as f32 / scale, (lp.0 >> 16) as i16 as f32 / scale);
            if contains(&CLOSE, x, y) {
                close();
            }
        }
        WM_KEYDOWN if VIRTUAL_KEY(wp.0 as u16) == VK_ESCAPE => close(),
        WM_PAIRED => {
            p.paired = PAIRED.lock().unwrap().clone();
            repaint();
            unsafe { SetTimer(Some(hwnd), T_CLOSE, 1600, None) };
        }
        WM_TIMER if wp.0 == T_CLOSE => close(),
        WM_TIMER if wp.0 == T_TICK => {
            if p.paired.is_none() && p.opened.elapsed() >= super::PAIR_FOR {
                close();
            }
            repaint();
        }
        WM_DESTROY => unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            OPEN.store(0, Ordering::Release);
            drop(Box::from_raw(ptr));
            super::end_pairing();
        },
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}
