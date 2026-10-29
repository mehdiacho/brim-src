//! The tray menu: Brim's own dark popup in place of the system menu. Switches flip, choices cycle,
//! sliders drag and "stay" actions run in place, each applied at once; anything else closes the
//! menu and is returned to the caller. Like

//! `TrackPopupMenu`, it runs a modal loop until it closes, and it closes when it loses focus.

use std::sync::Once;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint, ValidateRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use crate::ui::{self, Canvas};
use crate::util::{rect, rgba};

const WIDTH: f32 = 272.0;
const PAD: f32 = 6.0;
const HEADER: f32 = 54.0;
const ITEM: f32 = 34.0;
const SEPARATOR: f32 = 9.0;
const LABEL: f32 = 26.0;
const NOTE: f32 = 20.0;
/// A slider's track: its length, and how far its right end sits in from the row's.
const TRACK_W: f32 = 104.0;
const TRACK_END: f32 = 46.0;
const KNOB_R: f32 = 6.0;
const T_ANIM: usize = 1;
const WM_MOUSELEAVE: u32 = 0x02A3;

#[derive(Clone)]
pub enum Item {
    /// Name and version; clicking it returns its id.
    Header { id: u32, title: String, detail: String },
    /// With `stay`, it runs without closing the menu and greys out until the menu is reopened.
    Action { id: u32, icon: &'static str, label: String, accent: bool, enabled: bool, stay: bool },
    Toggle { id: u32, icon: &'static str, label: String, on: bool },
    /// Cycles through `options` on each click, showing the current one on the right.
    Choice { id: u32, icon: &'static str, label: String, options: Vec<String>, index: usize },
    /// A value from `min` to `max` in steps of `step`, dragged along a track or stepped with the
    /// arrow keys, showing the value on the right.
    Slider { id: u32, icon: &'static str, label: String, min: i32, max: i32, step: i32, value: i32 },
    Label(&'static str),
    /// A line of small dim text under the row above, e.g. what an add-on costs.
    Note(String),
    Separator,
}

impl Item {
    fn height(&self) -> f32 {
        match self {
            Item::Header { .. } => HEADER,
            Item::Action { .. } | Item::Toggle { .. } | Item::Choice { .. } | Item::Slider { .. } => ITEM,
            Item::Label(_) => LABEL,
            Item::Note(_) => NOTE,
            Item::Separator => SEPARATOR,
        }
    }

    fn selectable(&self) -> bool {
        matches!(self, Item::Header { .. } | Item::Toggle { .. } | Item::Choice { .. } | Item::Slider { .. } | Item::Action { enabled: true, .. })
    }
}

struct Menu {
    items: Vec<Item>,
    /// Switch positions, eased towards each toggle's state.
    knobs: Vec<f32>,
    hot: Option<usize>,
    /// The slider being dragged, if any.
    dragging: Option<usize>,
    canvas: Option<Canvas>,
    backdrop: bool,
    /// Body, title, small, icons, and body set flush right.
    fonts: Option<(IDWriteTextFormat, IDWriteTextFormat, IDWriteTextFormat, IDWriteTextFormat, IDWriteTextFormat)>,
    apply: Box<dyn FnMut(u32, i32)>,
    result: u32,
    done: bool,
}

fn total_height(items: &[Item]) -> f32 {
    PAD * 2.0 + items.iter().map(Item::height).sum::<f32>()
}

/// Show the menu at the cursor. `apply` is called with the id of each item used in place, and a
/// slider's new value (0 for anything else); the return value is the id of the item that closed
/// the menu, or 0 if it was dismissed.
pub fn show(owner: HWND, items: Vec<Item>, apply: impl FnMut(u32, i32) + 'static) -> u32 {
    static CLASS: Once = Once::new();
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        CLASS.call_once(|| {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: w!("BrimMenu"),
                ..Default::default()
            };
            RegisterClassW(&wc);
        });

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let (mut dpi_x, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let scale = dpi_x.max(96) as f32 / 96.0;
        let size = SIZE { cx: (WIDTH * scale).round() as i32, cy: (total_height(&items) * scale).round() as i32 };
        let mut at = RECT::default();
        let flags = TPM_CENTERALIGN | TPM_BOTTOMALIGN | TPM_WORKAREA;
        if CalculatePopupWindowPosition(&pt, &size, flags.0, None, &mut at).is_err() {
            at = RECT { left: pt.x - size.cx / 2, top: pt.y - size.cy, right: 0, bottom: 0 };
        }

        let knobs = items.iter().map(|i| if let Item::Toggle { on: true, .. } = i { 1.0 } else { 0.0 }).collect();
        let menu = Box::into_raw(Box::new(Menu {
            items,
            knobs,
            hot: None,
            dragging: None,
            canvas: None,
            backdrop: false,
            fonts: None,
            apply: Box::new(apply),
            result: 0,
            done: false,
        }));

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            w!("BrimMenu"),
            w!("Brim"),
            WS_POPUP,
            at.left,
            at.top,
            size.cx,
            size.cy,
            Some(owner),
            None,
            Some(instance.into()),
            None,
        ) else {
            drop(Box::from_raw(menu));
            return 0;
        };
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, menu as isize);
        (*menu).backdrop = ui::style(hwnd, true);
        if let Ok(c) = Canvas::new(hwnd) {
            let f = |weight, size| ui::format(&c.dwrite, ui::UI, weight, size);
            let icons = ui::format(&c.dwrite, ui::ICONS, DWRITE_FONT_WEIGHT_NORMAL, 15.0);
            if let (Ok(body), Ok(title), Ok(small), Ok(icons), Ok(right)) = (
                f(DWRITE_FONT_WEIGHT_NORMAL, 12.5),
                f(DWRITE_FONT_WEIGHT_SEMI_BOLD, 14.0),
                f(DWRITE_FONT_WEIGHT_NORMAL, 11.0),
                icons,
                f(DWRITE_FONT_WEIGHT_NORMAL, 12.5),
            ) {
                let _ = icons.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                let _ = right.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
                (*menu).fonts = Some((body, title, small, icons, right));
            }
            (*menu).canvas = Some(c);
        }

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));

        let mut msg = MSG::default();
        while !(*menu).done {
            match GetMessageW(&mut msg, None, 0, 0).0 {
                0 => {
                    // Leave WM_QUIT for the main loop.
                    PostQuitMessage(msg.wParam.0 as i32);
                    break;
                }
                -1 => break,
                _ => {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = DestroyWindow(hwnd);
        let menu = Box::from_raw(menu);
        menu.result
    }
}

impl Menu {
    fn rows(&self) -> impl Iterator<Item = (usize, f32, f32)> + '_ {
        let mut y = PAD;
        self.items.iter().enumerate().map(move |(i, item)| {
            let top = y;
            y += item.height();
            (i, top, item.height())
        })
    }

    fn hit(&self, y: f32) -> Option<usize> {
        self.rows().find(|&(i, top, h)| y >= top && y < top + h && self.items[i].selectable()).map(|(i, ..)| i)
    }

    fn activate(&mut self, hwnd: HWND, i: usize) {
        match &mut self.items[i] {
            Item::Toggle { id, on, .. } => {
                *on = !*on;
                (self.apply)(*id, 0);
                unsafe { SetTimer(Some(hwnd), T_ANIM, 16, None) };
            }
            Item::Choice { id, options, index, .. } => {
                *index = (*index + 1) % options.len().max(1);
                (self.apply)(*id, 0);
            }
            Item::Action { id, enabled, stay: true, .. } if *enabled => {
                *enabled = false;
                (self.apply)(*id, 0);
            }
            Item::Header { id, .. } | Item::Action { id, enabled: true, .. } => {
                self.result = *id;
                self.done = true;
            }
            _ => {}
        }
    }

    /// Set slider `i` to `value`, on a step and in range, applying it if it changed.
    fn slide(&mut self, i: usize, value: i32) {
        if let Item::Slider { id, min, max, step, value: v, .. } = &mut self.items[i] {
            let to = (min.saturating_add(((value - *min) as f32 / *step as f32).round() as i32 * *step)).clamp(*min, *max);
            if to != *v {
                *v = to;
                (self.apply)(*id, to);
            }
        }
    }

    /// Slider `i`'s value under the pointer at `x`, along its track.
    fn slide_to(&mut self, i: usize, x: f32) {
        if let Item::Slider { min, max, .. } = self.items[i] {
            let left = WIDTH - PAD - TRACK_END - TRACK_W;
            let along = ((x - left) / TRACK_W).clamp(0.0, 1.0);
            self.slide(i, min + (along * (max - min) as f32).round() as i32);
        }
    }

    /// The arrow keys on a slider: one step down or up.
    fn nudge(&mut self, up: bool) -> bool {
        let Some(i) = self.hot else { return false };
        let Item::Slider { step, value, .. } = self.items[i] else { return false };
        self.slide(i, if up { value + step } else { value - step });
        true
    }

    fn step(&mut self, down: bool) {
        let n = self.items.len();
        let mut i = self.hot.unwrap_or(if down { n - 1 } else { 0 });
        for _ in 0..n {
            i = if down { (i + 1) % n } else { (i + n - 1) % n };
            if self.items[i].selectable() {
                self.hot = Some(i);
                return;
            }
        }
    }

    /// Ease the switches; false once they've all arrived.
    fn animate(&mut self) -> bool {
        let mut moving = false;
        for (k, item) in self.knobs.iter_mut().zip(&self.items) {
            if let Item::Toggle { on, .. } = item {
                let target = if *on { 1.0 } else { 0.0 };
                *k += (target - *k) * 0.35;
                if (target - *k).abs() < 0.01 {
                    *k = target;
                } else {
                    moving = true;
                }
            }
        }
        moving
    }

    fn paint(&self) {
        let (Some(c), Some((body, title, small, icons, flush))) = (&self.canvas, &self.fonts) else { return };
        c.begin(ui::panel(self.backdrop));
        let right = WIDTH - PAD;
        for (i, top, h) in self.rows() {
            let item = &self.items[i];
            if self.hot == Some(i) {
                c.fill(D2D_RECT_F { left: PAD, top: top + 1.0, right, bottom: top + h - 1.0 }, 6.0, ui::HOVER);
            }
            match item {
                Item::Header { title: t, detail, .. } => {
                    // The notch itself, as a tiny pill with a rim.
                    let pill = rect(PAD + 12.0, top + h / 2.0 - 7.0, 34.0, 14.0);
                    c.fill(pill, 7.0, rgba(0, 0, 0, 1.0));
                    c.stroke(pill, 7.0, rgba(255, 255, 255, 0.55), 1.2);
                    c.fill(rect(PAD + 37.0, top + h / 2.0 - 2.0, 4.0, 4.0), 2.0, ui::GREEN);
                    let x = PAD + 58.0;
                    c.text(t, title, rect(x, top + 9.0, right - x - 12.0, 20.0), ui::TEXT);
                    c.text(detail, small, rect(x, top + 28.0, right - x - 12.0, 16.0), ui::MIST);
                    c.text("\u{E8A7}", icons, rect(right - 34.0, top, 28.0, h), ui::MIST);
                }
                Item::Action { icon, label, accent, enabled, .. } => {
                    let color = if !enabled { ui::MIST } else if *accent { ui::GREEN } else { ui::TEXT };
                    c.text(icon, icons, rect(PAD + 8.0, top, 28.0, h), color);
                    c.text(label, if *accent { title } else { body }, rect(PAD + 44.0, top, right - PAD - 52.0, h), color);
                }
                Item::Toggle { icon, label, .. } => {
                    c.text(icon, icons, rect(PAD + 8.0, top, 28.0, h), ui::TEXT);
                    c.text(label, body, rect(PAD + 44.0, top, right - PAD - 96.0, h), ui::TEXT);
                    ui::switch(c, right - 48.0, top + h / 2.0, self.knobs[i]);
                }
                Item::Choice { icon, label, options, index, .. } => {
                    c.text(icon, icons, rect(PAD + 8.0, top, 28.0, h), ui::TEXT);
                    c.text(label, body, rect(PAD + 44.0, top, right - PAD - 150.0, h), ui::TEXT);
                    let value = options.get(*index).map(String::as_str).unwrap_or("");
                    c.text(value, flush, rect(right - 130.0, top, 102.0, h), ui::MIST);
                    c.text("\u{E76C}", icons, rect(right - 28.0, top, 22.0, h), ui::MIST);
                }
                Item::Slider { icon, label, min, max, value, .. } => {
                    c.text(icon, icons, rect(PAD + 8.0, top, 28.0, h), ui::TEXT);
                    c.text(label, body, rect(PAD + 44.0, top, right - PAD - 52.0 - TRACK_W - TRACK_END, h), ui::TEXT);
                    let (left, cy) = (right - TRACK_END - TRACK_W, top + h / 2.0);
                    let along = (value - min) as f32 / (max - min).max(1) as f32;
                    // The usual width (zero) is marked with a tick, so it's easy to go back to.
                    let zero = left + TRACK_W * (-min) as f32 / (max - min).max(1) as f32;
                    if (*min..=*max).contains(&0) {
                        c.fill(rect(zero - 0.75, cy - 5.0, 1.5, 10.0), 0.75, ui::MIST);
                    }
                    c.fill(rect(left, cy - 1.5, TRACK_W, 3.0), 1.5, ui::FAINT);
                    let kx = left + TRACK_W * along;
                    // With no zero on the track (an add-on's size, say), it fills from the left.
                    let zero = if (*min..=*max).contains(&0) { zero } else { left };
                    let from = zero.min(kx);
                    c.fill(rect(from, cy - 1.5, (zero.max(kx) - from).max(0.0), 3.0), 1.5, ui::GREEN);
                    c.fill(rect(kx - KNOB_R, cy - KNOB_R, 2.0 * KNOB_R, 2.0 * KNOB_R), KNOB_R, ui::TEXT);
                    let shown = if *value > 0 && *min < 0 { format!("+{value}") } else if *value < 0 { format!("\u{2212}{}", -value) } else { "0".into() };
                    c.text(&shown, flush, rect(right - TRACK_END + 4.0, top, TRACK_END - 12.0, h), ui::MIST);
                }
                Item::Label(text) => {
                    c.text(&text.to_uppercase(), small, rect(PAD + 14.0, top + 4.0, right - PAD - 20.0, h - 4.0), ui::MIST);
                }
                Item::Note(text) => {
                    c.text(text, small, rect(PAD + 44.0, top - 6.0, right - PAD - 52.0, h), ui::MIST);
                }
                Item::Separator => c.line(PAD + 10.0, top + h / 2.0, right - 10.0, top + h / 2.0, ui::FAINT),
            }
        }
        c.end();
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Menu;
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    let m = unsafe { &mut *ptr };
    let scale = m.canvas.as_ref().map_or(1.0, |c| c.scale);
    let point_y = || ((lp.0 >> 16) as i16) as f32 / scale;
    let point_x = || (lp.0 as i16) as f32 / scale;
    let repaint = || unsafe {
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false);
    };
    match msg {
        WM_PAINT => {
            m.paint();
            unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            }
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEMOVE if m.dragging.is_some() => {
            if let Some(i) = m.dragging {
                m.slide_to(i, point_x());
            }
            repaint();
        }
        WM_LBUTTONDOWN => {
            if let Some(i) = m.hit(point_y()).filter(|&i| matches!(m.items[i], Item::Slider { .. })) {
                m.dragging = Some(i);
                unsafe { SetCapture(hwnd) };
                m.slide_to(i, point_x());
                repaint();
            }
        }
        WM_MOUSEMOVE => {
            let hot = m.hit(point_y());
            if hot != m.hot {
                m.hot = hot;
                repaint();
            }
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
        }
        WM_MOUSELEAVE => {
            m.hot = None;
            repaint();
        }
        WM_LBUTTONUP if m.dragging.is_some() => {
            m.dragging = None;
            unsafe {
                let _ = ReleaseCapture();
            }
            repaint();
        }
        WM_LBUTTONUP => {
            if let Some(i) = m.hit(point_y()).filter(|&i| !matches!(m.items[i], Item::Slider { .. })) {
                m.activate(hwnd, i);
                repaint();
            }
        }
        WM_KEYDOWN => {
            match VIRTUAL_KEY(wp.0 as u16) {
                VK_ESCAPE => m.done = true,
                VK_DOWN | VK_TAB => m.step(true),
                VK_UP => m.step(false),
                VK_LEFT | VK_RIGHT => {
                    if !m.nudge(VIRTUAL_KEY(wp.0 as u16) == VK_RIGHT) {
                        return LRESULT(0);
                    }
                }

                VK_RETURN | VK_SPACE => {
                    if let Some(i) = m.hot {
                        m.activate(hwnd, i);
                    }
                }
                _ => return LRESULT(0),
            }
            repaint();
        }
        WM_TIMER if wp.0 == T_ANIM => {
            if !m.animate() {
                unsafe {
                    let _ = KillTimer(Some(hwnd), T_ANIM);
                }
            }
            repaint();
        }
        WM_ACTIVATE if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE => m.done = true,
        WM_SIZE => {
            if let Some(c) = &m.canvas {
                c.resize(hwnd);
            }
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    if m.done {
        // Wake the modal loop so it notices.
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
    }
    LRESULT(0)
}
