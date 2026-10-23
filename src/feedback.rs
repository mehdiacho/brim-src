//! "Send feedback" from the tray menu: a small dark window with a message box and an optional
//! contact field. Messages go to Brim's feedback endpoint (a Cloudflare Worker), which keeps them
//! and mails them to Mehdi. The Brim version and Windows build go with each message, and nothing
//! else does.

use std::sync::Once;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Foundation::Uri;
use windows::Storage::Streams::UnicodeEncoding;
use windows::Web::Http::{HttpClient, HttpStringContent};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::UI::Controls::{EM_SETCUEBANNER, SetWindowTheme};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

use crate::ui::{self, Canvas};
use crate::util::{self, contains, from_wide, rect, rgba, wide};

const ENDPOINT: &str = "https://brim-feedback.mehdiacho.workers.dev/feedback";
const USER_AGENT: &str = concat!("Brim/", env!("CARGO_PKG_VERSION"), " (feedback)");

const W: f32 = 440.0;
const H: f32 = 400.0;
const TITLE: f32 = 50.0;
const MESSAGE: D2D_RECT_F = D2D_RECT_F { left: 20.0, top: 100.0, right: W - 20.0, bottom: 240.0 };
const CONTACT: D2D_RECT_F = D2D_RECT_F { left: 20.0, top: 276.0, right: W - 20.0, bottom: 310.0 };
const CLOSE: D2D_RECT_F = D2D_RECT_F { left: W - 52.0, top: 8.0, right: W - 12.0, bottom: 40.0 };
const SEND: D2D_RECT_F = D2D_RECT_F { left: W - 116.0, top: H - 54.0, right: W - 20.0, bottom: H - 20.0 };
const CANCEL: D2D_RECT_F = D2D_RECT_F { left: W - 220.0, top: H - 54.0, right: W - 124.0, bottom: H - 20.0 };
/// Edit-control background, matching the drawn field (the edits can't be translucent).
const FIELD: COLORREF = COLORREF(0x0025_2321);
const FIELD_D2D: D2D1_COLOR_F = rgba(0x21, 0x23, 0x25, 1.0);
const ERROR: D2D1_COLOR_F = rgba(255, 138, 118, 1.0);

const ID_MESSAGE: usize = 1;
const ID_CONTACT: usize = 2;
const WM_SENT: u32 = WM_APP + 1;
const T_CLOSE: usize = 1;
const WM_MOUSELEAVE: u32 = 0x02A3;
const EM_LIMITTEXT: u32 = 0x00C5;
const EM_SETREADONLY: u32 = 0x00CF;

static OPEN: AtomicIsize = AtomicIsize::new(0);

#[derive(PartialEq)]
enum State {
    Editing,
    Sending,
    Sent,
    Failed,
}

struct Feedback {
    canvas: Option<Canvas>,
    fonts: Option<(IDWriteTextFormat, IDWriteTextFormat, IDWriteTextFormat, IDWriteTextFormat, IDWriteTextFormat)>,
    backdrop: bool,
    message: HWND,
    contact: HWND,
    font: HFONT,
    brush: HBRUSH,
    focus: usize,
    hot: Option<D2D_RECT_F>,
    state: State,
    empty: bool,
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
        let (x, y) = (wa.left + (wa.right - wa.left - w) / 2, wa.top + (wa.bottom - wa.top - h) / 2);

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

fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn post(message: &str, contact: &str) -> windows::core::Result<bool> {
    let body = format!(
        "{{\"message\":{},\"contact\":{},\"version\":{},\"os\":{}}}",
        json_string(message),
        json_string(contact),
        json_string(env!("CARGO_PKG_VERSION")),
        json_string(&os_version()),
    );
    let client = HttpClient::new()?;
    client.DefaultRequestHeaders()?.UserAgent()?.TryParseAdd(&HSTRING::from(USER_AGENT))?;
    let content = HttpStringContent::CreateFromStringWithEncodingAndMediaType(&HSTRING::from(body), UnicodeEncoding::Utf8, &HSTRING::from("application/json"))?;
    let response = client.PostAsync(&Uri::CreateUri(&HSTRING::from(ENDPOINT))?, &content)?.join()?;
    response.IsSuccessStatusCode()
}

fn text_of(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd).max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        GetWindowTextW(hwnd, &mut buf);
        from_wide(&buf)
    }
}

impl Feedback {
    fn send(&mut self, hwnd: HWND) {
        if self.state == State::Sending || self.state == State::Sent {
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
        let contact = text_of(self.contact).trim().to_string();
        self.state = State::Sending;
        let target = hwnd.0 as isize;
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let ok = post(&message, &contact).unwrap_or_else(|e| {
                util::log(format!("feedback: {e}"));
                false
            });
            unsafe {
                let _ = PostMessageW(Some(HWND(target as _)), WM_SENT, WPARAM(ok as usize), LPARAM(0));
            }
        });
    }

    fn paint(&self) {
        let (Some(c), Some((title, body, small, icons, button))) = (&self.canvas, &self.fonts) else { return };
        c.begin(ui::panel(self.backdrop));
        c.text("Send feedback", title, rect(20.0, 0.0, W - 80.0, TITLE), ui::TEXT);
        if self.hot == Some(CLOSE) {
            c.fill(CLOSE, 6.0, ui::HOVER);
        }
        c.text("\u{E8BB}", icons, CLOSE, ui::TEXT);
        c.text("What works, what breaks, what you'd like next.", body, rect(20.0, TITLE - 4.0, W - 40.0, 22.0), ui::MIST);

        let label = |text: &str, top: f32| c.text(text, small, rect(MESSAGE.left + 2.0, top - 24.0, W - 44.0, 20.0), ui::MIST);
        label("Message", MESSAGE.top);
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

        let (status, color) = match self.state {
            State::Editing if self.empty => ("Write a message first.".to_string(), ERROR),
            State::Editing => (format!("Sent with Brim {} and your Windows version.", env!("CARGO_PKG_VERSION")), ui::MIST),
            State::Sending => ("Sending…".to_string(), ui::MIST),
            State::Sent => ("Thanks! Your message is on its way.".to_string(), ui::GREEN),
            State::Failed => ("Couldn't send it. Check your connection and try again.".to_string(), ERROR),
        };
        c.text(&status, small, rect(20.0, CONTACT.bottom + 12.0, W - 40.0, 20.0), color);

        if self.hot == Some(CANCEL) {
            c.fill(CANCEL, 8.0, ui::HOVER);
        }
        c.stroke(CANCEL, 8.0, ui::FAINT, 1.0);
        c.text(if self.state == State::Sent { "Close" } else { "Cancel" }, button, CANCEL, ui::TEXT);
        let busy = matches!(self.state, State::Sending | State::Sent);
        let fill = if busy { rgba(107, 220, 140, 0.45) } else if self.hot == Some(SEND) { rgba(130, 232, 160, 1.0) } else { ui::GREEN };
        c.fill(SEND, 8.0, fill);
        c.text(if self.state == State::Sending { "Sending" } else { "Send" }, button, SEND, rgba(10, 12, 14, 1.0));
        c.end();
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

/// Keys the edits shouldn't handle themselves: Tab moves between fields, Esc closes, Ctrl+Enter sends.
unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, id: usize, parent: usize) -> LRESULT {
    let parent = HWND(parent as _);
    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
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
                unsafe {
                    let _ = PostMessageW(Some(parent), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                return LRESULT(0);
            }
            VK_RETURN if ctrl || id == ID_CONTACT => {
                unsafe {
                    let _ = PostMessageW(Some(parent), WM_COMMAND, WPARAM(IDOK.0 as usize), LPARAM(0));
                }
                return LRESULT(0);
            }
            _ => {}
        },
        // Swallow the characters those keys would type (and the beep for them).
        WM_CHAR if matches!(wp.0, 0x09 | 0x1B | 0x0A) || (wp.0 == 0x0D && (ctrl || id == ID_CONTACT)) => return LRESULT(0),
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
        });
        if let Ok(c) = Canvas::new(hwnd) {
            let f = |family, weight, size| ui::format(&c.dwrite, family, weight, size);
            if let (Ok(title), Ok(body), Ok(small), Ok(icons), Ok(button)) = (
                f(ui::UI, DWRITE_FONT_WEIGHT_SEMI_BOLD, 15.0),
                f(ui::UI, DWRITE_FONT_WEIGHT_NORMAL, 12.5),
                f(ui::UI, DWRITE_FONT_WEIGHT_NORMAL, 11.5),
                f(ui::ICONS, DWRITE_FONT_WEIGHT_NORMAL, 11.0),
                f(ui::UI, DWRITE_FONT_WEIGHT_SEMI_BOLD, 12.5),
            ) {
                unsafe {
                    let _ = icons.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                    let _ = button.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                }
                fb.fonts = Some((title, body, small, icons, button));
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
            let hot = [CLOSE, SEND, CANCEL].into_iter().find(|r| contains(r, x, y));
            if hot.map(|r| r.left) != fb.hot.map(|r| r.left) {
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
            if contains(&CLOSE, x, y) || contains(&CANCEL, x, y) {
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            } else if contains(&SEND, x, y) {
                fb.send(hwnd);
                repaint();
            }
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
            } else if code == EN_CHANGE && fb.state == State::Failed {
                fb.state = State::Editing;
            } else {
                return LRESULT(0);
            }
            repaint();
        }
        WM_CTLCOLOREDIT => unsafe {
            let dc = HDC(wp.0 as _);
            SetTextColor(dc, COLORREF(0x00F4_F0EE));
            SetBkColor(dc, FIELD);
            return LRESULT(fb.brush.0 as isize);
        },
        WM_SENT => {
            if wp.0 != 0 {
                fb.state = State::Sent;
                unsafe {
                    SendMessageW(fb.message, EM_SETREADONLY, Some(WPARAM(1)), None);
                    SendMessageW(fb.contact, EM_SETREADONLY, Some(WPARAM(1)), None);
                    SetTimer(Some(hwnd), T_CLOSE, 1600, None);
                }
            } else {
                fb.state = State::Failed;
            }
            repaint();
        }
        WM_TIMER if wp.0 == T_CLOSE => unsafe {
            let _ = DestroyWindow(hwnd);
        },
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
