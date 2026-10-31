//! Brim's settings: a normal app window with a sidebar of sections, opened from the tray, the
//! open notch's gear, or Brim's Start menu entry while Brim is running. It draws with Direct2D on
//! a Mica backdrop, light or dark as Windows is. Each row sends the same id the tray item it
//! replaces sent (`rows.rs`), so every change goes through the app's own code. Closed, it is
//! nothing at all: no window, no timer, no thread.

mod access;
pub mod rows;

use std::cell::{Cell, RefCell};
use std::sync::Once;
use std::time::Instant;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Accessibility::{IRawElementProviderSimple, UiaReturnRawElementProvider, UiaRootObjectId};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::app::App;
use crate::modules::{Kind, Slot};
use crate::spring::{Spring, preset, substeps};
use crate::textline::{TextLine, clipboard_text};
use crate::ui::Canvas;
use crate::util::{rect, rgba, utf16, with_alpha};
use rows::{Row, Section, Snapshot};
pub use rows::{ID_PAUSE, ID_SETTINGS};

/// The sidebar's width, and the content column's margins and widest.
const NAV_W: f32 = 252.0;
const NAV_ITEM: f32 = 36.0;
const NAV_GAP: f32 = 4.0;
const MARGIN: f32 = 28.0;
const MAX_CONTENT: f32 = 860.0;
const TITLE_H: f32 = 64.0;
const GROUP_H: f32 = 36.0;
const CARD_GAP: f32 = 4.0;
const CTL_H: f32 = 32.0;
const SLIDER_W: f32 = 180.0;
const FIELD_W: f32 = 300.0;
/// Opening size and smallest size, DIPs.
const SIZE: (f32, f32) = (940.0, 680.0);
const MIN: (f32, f32) = (680.0, 480.0);
const T_ANIM: usize = 1;
/// Rebuilds the rows now and then while a section shows live state (add-ons' memory, the phone).
const T_LIVE: usize = 2;
const WM_MOUSELEAVE: u32 = 0x02A3;

thread_local! {
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
    /// The open window, so `changed` can reach it without borrowing `WIN`.
    static OPEN: Cell<Option<HWND>> = const { Cell::new(None) };
    /// The rows need building again from the app.
    static STALE: Cell<bool> = const { Cell::new(true) };
}

pub(crate) fn with_win<R>(f: impl FnOnce(&mut Win) -> R) -> Option<R> {
    WIN.with(|w| w.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

/// Something the rows show changed (a setting was saved, from here or anywhere else).
pub fn changed() {
    STALE.with(|s| s.set(true));
    if let Some(hwnd) = OPEN.with(Cell::get) {
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

/// Where the keyboard is: on the sidebar's current section, or on a row.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Focus {
    Nav,
    Row(usize),
}

/// What the pointer is over.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Target {
    Nav(usize),
    /// A row's card (its control, for a switch, button or field).
    Row(usize),
    /// One option of a choice.
    Option(usize, usize),
    Slider(usize),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Role {
    Tab,
    Switch,
    Choice,
    Slider,
    Button,
    Field,
}

/// A tab or row as screen readers see it.
pub(crate) struct Node {
    pub name: String,
    pub help: String,
    pub role: Role,
    /// Client DIPs, as drawn now.
    pub rect: D2D_RECT_F,
    pub on: Option<bool>,
}

/// Where a row went, in content coordinates (before scrolling).
struct Laid {
    card: D2D_RECT_F,
    control: D2D_RECT_F,
    /// A choice's options.
    options: Vec<D2D_RECT_F>,
    /// The control sits under the text rather than beside it.
    stacked: bool,
}

struct Fonts {
    body: IDWriteTextFormat,
    centre: IDWriteTextFormat,
    right: IDWriteTextFormat,
    strong: IDWriteTextFormat,
    strong_centre: IDWriteTextFormat,
    caption: IDWriteTextFormat,
    title: IDWriteTextFormat,
    icon: IDWriteTextFormat,
}

impl Fonts {
    fn new(dwrite: &IDWriteFactory) -> windows::core::Result<Self> {
        let text = w!("Segoe UI Variable Text");
        let display = w!("Segoe UI Variable Display");
        let f = |family, weight, size| crate::ui::format(dwrite, family, weight, size);
        let fonts = Self {
            body: f(text, DWRITE_FONT_WEIGHT_NORMAL, 14.0)?,
            centre: f(text, DWRITE_FONT_WEIGHT_NORMAL, 14.0)?,
            right: f(text, DWRITE_FONT_WEIGHT_NORMAL, 14.0)?,
            strong: f(text, DWRITE_FONT_WEIGHT_SEMI_BOLD, 14.0)?,
            strong_centre: f(text, DWRITE_FONT_WEIGHT_SEMI_BOLD, 14.0)?,
            caption: f(text, DWRITE_FONT_WEIGHT_NORMAL, 12.0)?,
            title: f(display, DWRITE_FONT_WEIGHT_SEMI_BOLD, 28.0)?,
            icon: f(crate::ui::ICONS, DWRITE_FONT_WEIGHT_NORMAL, 16.0)?,
        };
        unsafe {
            for c in [&fonts.centre, &fonts.strong_centre, &fonts.icon] {
                c.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            }
            fonts.right.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?;
        }
        Ok(fonts)
    }
}

/// Windows 11's own fills for each theme.
struct Palette {
    background: D2D1_COLOR_F,
    text: D2D1_COLOR_F,
    sub: D2D1_COLOR_F,
    card: D2D1_COLOR_F,
    card_hot: D2D1_COLOR_F,
    stroke: D2D1_COLOR_F,
    control: D2D1_COLOR_F,
    control_hot: D2D1_COLOR_F,
    selected: D2D1_COLOR_F,
    nav_hot: D2D1_COLOR_F,
    track: D2D1_COLOR_F,
    thumb: D2D1_COLOR_F,
}

/// Brim's green, as the tray menu's switches have it. Brim has no accent setting of its own.
const ON: D2D1_COLOR_F = crate::ui::GREEN;
const KNOB_ON: D2D1_COLOR_F = rgba(12, 14, 16, 1.0);

const DARK: Palette = Palette {
    background: rgba(32, 32, 32, 1.0),
    text: rgba(255, 255, 255, 1.0),
    sub: rgba(255, 255, 255, 0.72),
    card: rgba(255, 255, 255, 0.05),
    card_hot: rgba(255, 255, 255, 0.08),
    stroke: rgba(255, 255, 255, 0.06),
    control: rgba(255, 255, 255, 0.06),
    control_hot: rgba(255, 255, 255, 0.09),
    selected: rgba(255, 255, 255, 0.14),
    nav_hot: rgba(255, 255, 255, 0.04),
    track: rgba(255, 255, 255, 0.4),
    thumb: rgba(69, 69, 69, 1.0),
};

const LIGHT: Palette = Palette {
    background: rgba(243, 243, 243, 1.0),
    text: rgba(0, 0, 0, 0.9),
    sub: rgba(0, 0, 0, 0.62),
    card: rgba(255, 255, 255, 0.7),
    card_hot: rgba(249, 249, 249, 0.55),
    stroke: rgba(0, 0, 0, 0.06),
    control: rgba(255, 255, 255, 0.8),
    control_hot: rgba(249, 249, 249, 0.6),
    selected: rgba(0, 0, 0, 0.07),
    nav_hot: rgba(0, 0, 0, 0.035),
    track: rgba(0, 0, 0, 0.4),
    thumb: rgba(255, 255, 255, 1.0),
};

pub(crate) struct Win {
    hwnd: HWND,
    canvas: Option<Canvas>,
    fonts: Option<Fonts>,
    pub scale: f32,
    light: bool,
    /// Windows took the Mica backdrop.
    mica: bool,
    section: usize,
    rows: Vec<Row>,
    laid: Vec<Laid>,
    content_h: f32,
    pub nodes: Vec<Node>,
    focus: Focus,
    /// The last input was the keyboard, so the focus ring shows.
    keys: bool,
    hot: Option<Target>,
    press: Option<Target>,
    /// Each row's switch position, springing between off and on.
    knobs: Vec<Spring>,
    scroll: Spring,
    /// A module's field being typed into: its row, and the text.
    field: Option<(usize, TextLine)>,
    last: Instant,
    tracking: bool,
}

/// What a message asked of the app, done once `WIN` is let go.
#[derive(Default)]
struct After {
    sends: Vec<(u32, i32)>,
    field: Option<(Kind, String)>,
    announce: Option<usize>,
}

/// Open the window, or bring it forward if it's open.
pub fn open() {
    if let Some(hwnd) = OPEN.with(Cell::get) {
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    static CLASS: Once = Once::new();
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        CLASS.call_once(|| {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hIcon: LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default(),
                lpszClassName: w!("BrimSettings"),
                ..Default::default()
            };
            RegisterClassW(&wc);
        });
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BrimSettings"),
            w!("Brim settings"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            None,
            None,
            Some(instance.into()),
            None,
        ) else {
            return;
        };
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let light = light_theme();
        let mica = backdrop(hwnd, light);
        OPEN.with(|o| o.set(Some(hwnd)));
        STALE.with(|s| s.set(true));
        WIN.with(|w| {
            *w.borrow_mut() = Some(Win {
                hwnd,
                canvas: None,
                fonts: None,
                scale,
                light,
                mica,
                section: 0,
                rows: Vec::new(),
                laid: Vec::new(),
                content_h: 0.0,
                nodes: Vec::new(),
                focus: Focus::Nav,
                keys: false,
                hot: None,
                press: None,
                knobs: Vec::new(),
                scroll: Spring::new(0.0, preset::CRITICAL),
                field: None,
                last: Instant::now(),
                tracking: false,
            })
        });
        // Centred on the monitor the window landed on, at its scale.
        let (w, h) = ((SIZE.0 * scale) as i32, (SIZE.1 * scale) as i32);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
        let work = mi.rcWork;
        let (w, h) = (w.min(work.right - work.left), h.min(work.bottom - work.top));
        let _ = SetWindowPos(hwnd, None, work.left + (work.right - work.left - w) / 2, work.top + (work.bottom - work.top - h) / 2, w, h, SWP_NOZORDER);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Apps are in light mode (Settings → Personalisation → Colours).
fn light_theme() -> bool {
    // Live tests shoot both themes without changing Windows' own setting.
    match std::env::var("BRIM_THEME").as_deref() {
        Ok("light") => return true,
        Ok("dark") => return false,
        _ => {}
    }
    let (mut v, mut size) = (0u32, 4u32);
    let got = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as _),
            Some(&mut size),
        )
    };
    got.is_ok() && v != 0
}

/// The title bar in the theme's colours, and Mica behind the whole window. True when Windows
/// took Mica (Windows 11 22H2 and later); otherwise the window paints a solid background.
fn backdrop(hwnd: HWND, light: bool) -> bool {
    unsafe {
        let set = |attr: DWMWINDOWATTRIBUTE, v: u32| DwmSetWindowAttribute(hwnd, attr, &v as *const u32 as _, 4).is_ok();
        set(DWMWA_USE_IMMERSIVE_DARK_MODE, !light as u32);
        let mica = set(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW.0 as u32);
        if mica {
            let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 });
        }
        mica
    }
}

/// Move the keyboard to screen-reader node `i` (UI Automation's SetFocus).
pub(crate) fn focus_node(i: usize) {
    with_win(|w| {
        if i < Section::ALL.len() {
            w.show_section(i);
            w.focus = Focus::Nav;
        } else {
            let row = w.focusable().nth(i - Section::ALL.len());
            if let Some(r) = row {
                w.focus = Focus::Row(r);
            }
        }
        w.keys = true;
        w.reveal();
        w.invalidate();
    });
}

/// Use node `i`, as Enter would.
pub(crate) fn activate_node(i: usize) {
    focus_node(i);
    let after = with_win(|w| {
        let mut after = After::default();
        w.activate(&mut after);
        after
    });
    if let Some(after) = after {
        finish(after);
    }
}

/// Send what a message asked of the app, with the window let go (the app's code may come back
/// here), then rebuild the rows from the result.
fn finish(after: After) {
    let hwnd = OPEN.with(Cell::get);
    for (id, value) in after.sends {
        // These open windows of their own, so like the tray they run without the app borrowed.
        use crate::tray::{ID_ABOUT, ID_FEEDBACK, ID_FORGET_PHONE, ID_PAIR_PHONE};
        match id {
            ID_FEEDBACK => crate::feedback::open(),
            ID_ABOUT => crate::update::open(crate::update::PAGE),
            ID_PAIR_PHONE => crate::companion::pairing::open(),
            ID_FORGET_PHONE => crate::companion::forget(),
            _ => {
                App::with(|a| a.settings_command(id, value));
            }
        }
    }
    if let Some((k, text)) = after.field {
        App::with(|a| a.set_module_field(k, text));
    }
    changed();
    if let (Some(i), Some(hwnd)) = (after.announce, hwnd) {
        access::focus_changed(hwnd, i);
    }
}

impl Win {
    fn palette(&self) -> &'static Palette {
        if self.light { &LIGHT } else { &DARK }
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn client(&self) -> (f32, f32) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        ((rc.right - rc.left) as f32 / self.scale, (rc.bottom - rc.top) as f32 / self.scale)
    }

    fn section(&self) -> Section {
        Section::ALL[self.section]
    }

    fn focusable(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows.iter().enumerate().filter(|(_, r)| r.focusable()).map(|(i, _)| i)
    }

    pub fn focused_node(&self) -> Option<usize> {
        match self.focus {
            Focus::Nav => Some(self.section),
            Focus::Row(r) => self.focusable().position(|i| i == r).map(|p| Section::ALL.len() + p),
        }
    }

    fn show_section(&mut self, i: usize) {
        if i == self.section && !self.rows.is_empty() {
            return;
        }
        self.section = i;
        self.field = None;
        self.scroll.snap(0.0);
        self.rows.clear();
        self.knobs.clear();
        STALE.with(|s| s.set(true));
        unsafe {
            // Add-ons' memory, the phone's state and the clipboard history change on their own.
            if matches!(self.section(), Section::Modules | Section::Addons | Section::Phone | Section::Updates) {
                SetTimer(Some(self.hwnd), T_LIVE, 2000, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), T_LIVE);
            }
        }
    }

    /// Build the rows again from the app's state, if anything changed.
    fn refresh(&mut self) {
        if !STALE.with(Cell::get) {
            return;
        }
        let Some(snap) = App::with(|a| a.settings_snapshot()) else { return };
        STALE.with(|s| s.set(false));
        // The keyboard stays on the same clipboard entry when the list moves under it.
        let held = match self.focus {
            Focus::Row(r) => match self.rows.get(r) {
                Some(Row::Button { id: rows::ID_CLIP, send, .. }) => Some(*send),
                _ => None,
            },
            Focus::Nav => None,
        };
        self.rows = rows::rows(self.section(), &snap);
        if let Some(key) = held
            && let Some(r) = self.rows.iter().position(|r| matches!(r, Row::Button { id: rows::ID_CLIP, send, .. } if *send == key))
        {
            self.focus = Focus::Row(r);
        }
        // Switches keep their springs, so a flip animates; new ones start where they are.
        self.knobs.resize_with(self.rows.len(), || Spring::new(0.0, preset::FAST));
        let first = self.laid.is_empty();
        for (k, r) in self.knobs.iter_mut().zip(&self.rows) {
            let on = matches!(r, Row::Switch { on: true, .. }) as u8 as f32;
            if first {
                k.snap(on);
            } else if k.target != on {
                k.set(on);
            }
        }
        if let Focus::Row(r) = self.focus
            && self.rows.get(r).is_none_or(|r| !r.focusable())
        {
            self.focus = Focus::Nav;
        }
        if let Some((r, _)) = &self.field
            && !matches!(self.rows.get(*r), Some(Row::Field { .. }))
        {
            self.field = None;
        }
        self.animate();
    }

    fn measure(&self, s: &str, fmt: &IDWriteTextFormat) -> f32 {
        let Some(c) = &self.canvas else { return 0.0 };
        unsafe {
            c.dwrite
                .CreateTextLayout(&utf16(s), fmt, 4000.0, 100.0)
                .and_then(|l| {
                    let mut m = DWRITE_TEXT_METRICS::default();
                    l.GetMetrics(&mut m).map(|_| m.widthIncludingTrailingWhitespace)
                })
                .unwrap_or(0.0)
        }
    }

    fn content_x(&self, width: f32) -> (f32, f32) {
        let left = NAV_W + MARGIN;
        (left, (width - MARGIN).min(left + MAX_CONTENT).max(left + 200.0))
    }

    fn nav_rect(i: usize) -> D2D_RECT_F {
        rect(8.0, 8.0 + i as f32 * (NAV_ITEM + NAV_GAP), NAV_W - 16.0, NAV_ITEM)
    }

    /// Place every row, and the screen-reader nodes with them.
    fn lay_out(&mut self) {
        let Some(fonts) = &self.fonts else { return };
        let (width, _) = self.client();
        let (left, right) = self.content_x(width);
        let mut laid = Vec::with_capacity(self.rows.len());
        let mut y = TITLE_H;
        for (i, row) in self.rows.iter().enumerate() {
            if let Row::Group(_) = row {
                y += if i == 0 { 0.0 } else { 16.0 };
                laid.push(Laid { card: rect(left, y, right - left, GROUP_H), control: rect(0.0, 0.0, 0.0, 0.0), options: Vec::new(), stacked: false });
                y += GROUP_H;
                continue;
            }
            let text_x = left + 56.0;
            let base = if row.note().is_empty() { 52.0 } else { 66.0 };
            let (cw, options) = match row {
                Row::Switch { .. } => (40.0 + 44.0, Vec::new()),
                Row::Choice { options, .. } => {
                    let ws: Vec<f32> = options.iter().map(|o| self.measure(o, &fonts.strong) + 28.0).collect();
                    (ws.iter().sum::<f32>() + 4.0, ws)
                }
                Row::Slider { .. } => (SLIDER_W + 52.0, Vec::new()),
                Row::Button { button, value, .. } => {
                    let v = if value.is_empty() { 0.0 } else { self.measure(value, &fonts.body) + 16.0 };
                    (self.measure(button, &fonts.body) + 40.0 + v, Vec::new())
                }
                Row::Field { .. } => (FIELD_W, Vec::new()),
                _ => (0.0, Vec::new()),
            };
            // The control goes under the text when the text would be left too little room.
            let room = right - 18.0 - text_x - 180.0;
            let stacked = cw > room;
            let h = if stacked { base + CTL_H + 10.0 } else { base };
            let card = rect(left, y, right - left, h);
            let control = if stacked {
                rect(text_x, y + base - 6.0, cw.min(right - 18.0 - text_x), CTL_H)
            } else {
                rect(right - 18.0 - cw, y + (h - CTL_H) / 2.0, cw, CTL_H)
            };
            let mut opts = Vec::new();
            let mut x = control.left + 2.0;
            for ow in options {
                opts.push(rect(x, control.top + 2.0, ow, CTL_H - 4.0));
                x += ow;
            }
            laid.push(Laid { card, control, options: opts, stacked });
            y += h + CARD_GAP;
        }
        self.content_h = y + MARGIN;
        self.laid = laid;

        let scroll = self.scroll.x;
        let mut nodes: Vec<Node> = Section::ALL
            .iter()
            .map(|s| Node { name: s.name().into(), help: String::new(), role: Role::Tab, rect: Self::nav_rect(s.index()), on: None })
            .collect();
        for (row, l) in self.rows.iter().zip(&self.laid) {
            let (role, name, on) = match row {
                Row::Switch { label, on, .. } => (Role::Switch, label.clone(), Some(*on)),
                Row::Choice { label, options, index, .. } => (Role::Choice, format!("{label}: {}", options.get(*index).map_or("none", String::as_str)), None),
                Row::Slider { label, value, .. } => (Role::Slider, format!("{label}: {value}"), None),
                Row::Button { label, button, value, .. } if value.is_empty() => (Role::Button, format!("{label}, {button}"), None),
                Row::Button { label, button, value, .. } => (Role::Button, format!("{label} ({value}), {button}"), None),
                Row::Field { label, text, .. } => (Role::Field, format!("{label}: {text}"), None),
                Row::Group(_) | Row::Info { .. } => continue,
            };
            let mut r = l.card;
            r.top -= scroll;
            r.bottom -= scroll;
            nodes.push(Node { name, help: row.note().into(), role, rect: r, on });
        }
        self.nodes = nodes;
    }

    fn max_scroll(&self) -> f32 {
        (self.content_h - self.client().1).max(0.0)
    }

    /// Scroll so the focused row is in view.
    fn reveal(&mut self) {
        let Focus::Row(r) = self.focus else { return };
        let Some(l) = self.laid.get(r) else { return };
        let (_, h) = self.client();
        let top = self.scroll.target;
        // Keep the group heading above the first card in view too.
        let want_top = if r > 0 && matches!(self.rows.get(r - 1), Some(Row::Group(_))) { l.card.top - GROUP_H } else { l.card.top } - 12.0;
        let to = if want_top < top { want_top } else if l.card.bottom + 12.0 > top + h { l.card.bottom + 12.0 - h } else { top };
        self.scroll.set(to.clamp(0.0, self.max_scroll()));
        self.animate();
    }

    fn animate(&self) {
        unsafe { SetTimer(Some(self.hwnd), T_ANIM, 16, None) };
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32();
        self.last = now;
        let (n, h) = substeps(dt);
        for _ in 0..n {
            self.scroll.step(h);
            for k in &mut self.knobs {
                k.step(h);
            }
        }
        if self.scroll.settled() && self.knobs.iter().all(Spring::settled) {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), T_ANIM);
            }
        }
        self.invalidate();
    }

    fn target_at(&self, x: f32, y: f32) -> Option<Target> {
        let inside = |r: &D2D_RECT_F, x: f32, y: f32| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        if x < NAV_W {
            return (0..Section::ALL.len()).find(|&i| inside(&Self::nav_rect(i), x, y)).map(Target::Nav);
        }
        let y = y + self.scroll.x;
        for (i, (row, l)) in self.rows.iter().zip(&self.laid).enumerate() {
            if !row.focusable() || !inside(&l.card, x, y) {
                continue;
            }
            return Some(match row {
                Row::Choice { .. } => match l.options.iter().position(|o| inside(o, x, y)) {
                    Some(k) => Target::Option(i, k),
                    None => Target::Row(i),
                },
                Row::Slider { .. } if inside(&self.track(l), x, y) => Target::Slider(i),
                _ => Target::Row(i),
            });
        }
        None
    }

    /// A slider's track, wider by the thumb's reach so it's easy to catch.
    fn track(&self, l: &Laid) -> D2D_RECT_F {
        let c = l.control;
        rect(c.right - SLIDER_W - 10.0, c.top, SLIDER_W + 20.0, c.bottom - c.top)
    }

    fn slider_value(&self, i: usize, x: f32) -> Option<i32> {
        let (Some(Row::Slider { min, max, step, .. }), Some(l)) = (self.rows.get(i), self.laid.get(i)) else { return None };
        let c = l.control;
        let f = ((x - (c.right - SLIDER_W)) / SLIDER_W).clamp(0.0, 1.0);
        let v = *min as f32 + f * (*max - *min) as f32;
        Some(((v / *step as f32).round() as i32 * step).clamp(*min, *max))
    }

    /// Use the focused thing, as Enter or Space would.
    fn activate(&mut self, after: &mut After) {
        let Focus::Row(r) = self.focus else { return };
        match self.rows.get(r) {
            Some(Row::Switch { id, .. }) => after.sends.push((*id, 0)),
            Some(Row::Button { id, send, .. }) => after.sends.push((*id, *send)),
            Some(Row::Choice { index, options, .. }) => {
                let next = (index + 1) % options.len();
                self.pick(r, next, after);
            }
            Some(Row::Field { .. }) => self.edit(r),
            _ => {}
        }
    }

    /// Choose option `k` of the choice on row `r`.
    fn pick(&self, r: usize, k: usize, after: &mut After) {
        let Some(Row::Choice { id, options, index, base, .. }) = self.rows.get(r) else { return };
        match base {
            Some(b) => after.sends.push((*id, b + k as i32)),
            // The tray's item stepped round the options, so step round to this one.
            None => after.sends.extend(std::iter::repeat_n((*id, 0), (k + options.len() - index) % options.len())),
        }
    }

    fn nudge_slider(&self, r: usize, by: i32, after: &mut After) {
        if let Some(Row::Slider { id, min, max, step, value, .. }) = self.rows.get(r) {
            let v = (value + by * step).clamp(*min, *max);
            if v != *value {
                after.sends.push((*id, v));
            }
        }
    }

    fn edit(&mut self, r: usize) {
        if let Some(Row::Field { text, .. }) = self.rows.get(r) {
            self.field = Some((r, TextLine::new(text.clone(), 1000)));
            self.focus = Focus::Row(r);
        }
    }

    fn end_edit(&mut self, keep: bool, after: &mut After) {
        let Some((r, t)) = self.field.take() else { return };
        if keep && let Some(Row::Field { kind, .. }) = self.rows.get(r) {
            after.field = Some((*kind, t.text));
        }
    }

    /// Move the keyboard to the next (or previous) row, or round to the sidebar.
    fn step_focus(&mut self, forward: bool) {
        let list: Vec<usize> = self.focusable().collect();
        self.focus = match (self.focus, forward) {
            (Focus::Nav, true) => list.first().map_or(Focus::Nav, |&r| Focus::Row(r)),
            (Focus::Nav, false) => list.last().map_or(Focus::Nav, |&r| Focus::Row(r)),
            (Focus::Row(r), _) => {
                let p = list.iter().position(|&i| i == r).unwrap_or(0);
                match if forward { list.get(p + 1) } else { p.checked_sub(1).and_then(|p| list.get(p)) } {
                    Some(&n) => Focus::Row(n),
                    None => Focus::Nav,
                }
            }
        };
        self.reveal();
    }

    fn key(&mut self, vk: VIRTUAL_KEY, after: &mut After) -> bool {
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        self.keys = true;
        if let Some((_, t)) = &mut self.field {
            match vk {
                VK_RETURN => self.end_edit(true, after),
                VK_ESCAPE => self.end_edit(false, after),
                VK_TAB => {
                    self.end_edit(true, after);
                    self.step_focus(!shift);
                }
                _ if ctrl && vk == VK_V => {
                    if let Some(s) = clipboard_text(self.hwnd) {
                        t.paste(&s);
                    }
                }
                _ => return t.key(vk, ctrl),
            }
            return true;
        }
        let before = self.focused_node();
        let n = Section::ALL.len();
        match (self.focus, vk) {
            (_, VK_TAB) if ctrl => self.show_section((self.section + if shift { n - 1 } else { 1 }) % n),
            (_, VK_TAB) => self.step_focus(!shift),
            (Focus::Nav, VK_UP | VK_LEFT) => self.show_section((self.section + n - 1) % n),
            (Focus::Nav, VK_DOWN) => self.show_section((self.section + 1) % n),
            (Focus::Nav, VK_HOME) => self.show_section(0),
            (Focus::Nav, VK_END) => self.show_section(n - 1),
            (Focus::Nav, VK_RIGHT | VK_RETURN | VK_SPACE) => self.step_focus(true),
            (Focus::Row(_), VK_UP) => self.step_focus(false),
            (Focus::Row(_), VK_DOWN) => self.step_focus(true),
            (Focus::Row(_), VK_ESCAPE) => self.focus = Focus::Nav,
            (Focus::Row(r), VK_LEFT | VK_RIGHT) => {
                let by = if vk == VK_LEFT { -1 } else { 1 };
                match self.rows.get(r) {
                    Some(Row::Slider { .. }) => self.nudge_slider(r, by, after),
                    Some(Row::Choice { index, options, .. }) => {
                        let k = *index as i32 + by;
                        if (0..options.len() as i32).contains(&k) {
                            self.pick(r, k as usize, after);
                        }
                    }
                    _ if vk == VK_LEFT => self.focus = Focus::Nav,
                    _ => {}
                }
            }
            (Focus::Row(r), VK_HOME | VK_END) => {
                if let Some(Row::Slider { min, max, value, id, .. }) = self.rows.get(r) {
                    let v = if vk == VK_HOME { *min } else { *max };
                    if v != *value {
                        after.sends.push((*id, v));
                    }
                }
            }
            (Focus::Row(_), VK_RETURN | VK_SPACE) => self.activate(after),
            _ => return false,
        }
        if self.focused_node() != before {
            after.announce = self.focused_node();
        }
        true
    }

    fn click(&mut self, t: Target, after: &mut After) {
        if !matches!(t, Target::Row(r) if matches!(self.rows.get(r), Some(Row::Field { .. }))) {
            self.end_edit(true, after);
        }
        match t {
            Target::Nav(i) => {
                self.show_section(i);
                self.focus = Focus::Nav;
            }
            Target::Option(r, k) => {
                self.focus = Focus::Row(r);
                self.pick(r, k, after);
            }
            Target::Row(r) => {
                self.focus = Focus::Row(r);
                match self.rows.get(r) {
                    Some(Row::Field { .. }) if self.field.is_none() => self.edit(r),
                    Some(Row::Switch { .. }) | Some(Row::Button { .. }) => self.activate(after),
                    _ => {}
                }
            }
            Target::Slider(r) => self.focus = Focus::Row(r),
        }
    }

    fn handle(&mut self, msg: u32, wp: WPARAM, lp: LPARAM, after: &mut After) -> Option<LRESULT> {
        let point = || ((lp.0 & 0xFFFF) as i16 as f32, ((lp.0 >> 16) & 0xFFFF) as i16 as f32);
        match msg {
            WM_PAINT => {
                self.paint();
                unsafe {
                    let _ = ValidateRect(Some(self.hwnd), None);
                }
            }
            WM_ERASEBKGND => return Some(LRESULT(1)),
            WM_SIZE => {
                if let Some(c) = &self.canvas {
                    c.resize(self.hwnd);
                }
                self.scroll.snap(self.scroll.x.min(self.max_scroll()));
                self.invalidate();
            }
            WM_DPICHANGED => {
                self.scale = (wp.0 & 0xFFFF) as f32 / 96.0;
                self.canvas = None;
                self.fonts = None;
                let r = unsafe { &*(lp.0 as *const RECT) };
                unsafe {
                    let _ = SetWindowPos(self.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
            WM_GETMINMAXINFO => {
                let info = unsafe { &mut *(lp.0 as *mut MINMAXINFO) };
                info.ptMinTrackSize = POINT { x: (MIN.0 * self.scale) as i32, y: (MIN.1 * self.scale) as i32 };
            }
            WM_SETTINGCHANGE => {
                let light = light_theme();
                if light != self.light {
                    self.light = light;
                    self.mica = backdrop(self.hwnd, light);
                    self.invalidate();
                }
                return None;
            }
            WM_TIMER if wp.0 == T_ANIM => self.tick(),
            WM_TIMER if wp.0 == T_LIVE => changed(),
            WM_MOUSEMOVE => {
                if !self.tracking {
                    let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    self.tracking = true;
                }
                let (x, y) = point();
                let (x, y) = (x / self.scale, y / self.scale);
                if let Some(Target::Slider(r)) = self.press {
                    if let (Some(v), Some(Row::Slider { id, value, .. })) = (self.slider_value(r, x), self.rows.get(r))
                        && v != *value
                    {
                        after.sends.push((*id, v));
                    }
                } else {
                    let hot = self.target_at(x, y);
                    if hot != self.hot {
                        self.hot = hot;
                        self.invalidate();
                    }
                }
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.hot = None;
                self.invalidate();
            }
            WM_LBUTTONDOWN => {
                let (x, y) = point();
                let (x, y) = (x / self.scale, y / self.scale);
                self.keys = false;
                self.press = self.target_at(x, y);
                unsafe { SetCapture(self.hwnd) };
                if let Some(Target::Slider(r)) = self.press {
                    self.focus = Focus::Row(r);
                    if let (Some(v), Some(Row::Slider { id, value, .. })) = (self.slider_value(r, x), self.rows.get(r))
                        && v != *value
                    {
                        after.sends.push((*id, v));
                    }
                }
                self.invalidate();
            }
            WM_LBUTTONUP => {
                let (x, y) = point();
                let (x, y) = (x / self.scale, y / self.scale);
                unsafe {
                    let _ = ReleaseCapture();
                }
                let press = self.press.take();
                match (press, self.target_at(x, y)) {
                    (Some(p), Some(t)) if p == t || matches!(p, Target::Slider(_)) => self.click(p, after),
                    (None, None) => self.end_edit(true, after),
                    _ => {}
                }
                self.invalidate();
            }
            WM_MOUSEWHEEL => {
                let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0;
                let to = (self.scroll.target - delta * 96.0).clamp(0.0, self.max_scroll());
                self.scroll.set(to);
                self.animate();
            }
            WM_KEYDOWN => {
                if !self.key(VIRTUAL_KEY(wp.0 as u16), after) {
                    return None;
                }
                self.invalidate();
            }
            WM_CHAR => {
                if let Some((_, t)) = &mut self.field {
                    let unit = wp.0 as u16;
                    // Control characters (Enter, Esc, Tab, Backspace) were WM_KEYDOWN's.
                    if unit >= 0x20 && unit != 0x7F {
                        t.char(unit);
                        self.invalidate();
                    }
                } else {
                    return None;
                }
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                if msg == WM_KILLFOCUS {
                    self.end_edit(true, after);
                }
                self.invalidate();
                return None;
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn paint(&mut self) {
        if self.canvas.is_none() {
            self.canvas = Canvas::new(self.hwnd).ok();
            self.fonts = self.canvas.as_ref().and_then(|c| Fonts::new(&c.dwrite).ok());
            if let Some(c) = &self.canvas {
                self.scale = c.scale;
            }
        }
        self.refresh();
        self.lay_out();
        let (Some(c), Some(f)) = (&self.canvas, &self.fonts) else { return };
        let p = self.palette();
        let (width, height) = self.client();
        c.begin(if self.mica { rgba(0, 0, 0, 0.0) } else { p.background });
        let focused = unsafe { GetFocus() } == self.hwnd;
        let ring = |r: D2D_RECT_F, radius: f32| {
            let r = D2D_RECT_F { left: r.left - 3.0, top: r.top - 3.0, right: r.right + 3.0, bottom: r.bottom + 3.0 };
            c.stroke(r, radius + 3.0, p.text, 2.0);
        };

        // The sidebar.
        for (i, s) in Section::ALL.iter().enumerate() {
            let r = Self::nav_rect(i);
            let current = i == self.section;
            if current {
                c.fill(r, 4.0, p.selected);
                c.fill(rect(r.left, r.top + 10.0, 3.0, NAV_ITEM - 20.0), 1.5, p.text);
            } else if self.hot == Some(Target::Nav(i)) {
                c.fill(r, 4.0, p.nav_hot);
            }
            c.text(s.icon(), &f.icon, rect(r.left + 12.0, r.top, 24.0, NAV_ITEM), p.text);
            c.text(s.name(), &f.body, rect(r.left + 46.0, r.top, r.right - r.left - 52.0, NAV_ITEM), p.text);
            if current && focused && self.keys && self.focus == Focus::Nav {
                ring(r, 4.0);
            }
        }

        // The section, scrolled.
        let (left, right) = self.content_x(width);
        let dy = -self.scroll.x;
        let shift = |r: D2D_RECT_F| D2D_RECT_F { top: r.top + dy, bottom: r.bottom + dy, ..r };
        unsafe {
            c.rt.PushAxisAlignedClip(&rect(NAV_W, 0.0, width - NAV_W, height), windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED);
        }
        c.text(self.section().name(), &f.title, shift(rect(left, 8.0, right - left, 48.0)), p.text);
        for (i, (row, l)) in self.rows.iter().zip(&self.laid).enumerate() {
            let card = shift(l.card);
            if card.bottom < 0.0 || card.top > height {
                continue;
            }
            if let Row::Group(name) = row {
                c.text(name, &f.strong, rect(card.left + 2.0, card.top + 6.0, card.right - card.left, GROUP_H - 10.0), p.text);
                continue;
            }
            let hot = matches!(self.hot, Some(Target::Row(r) | Target::Option(r, _) | Target::Slider(r)) if r == i);
            c.fill(card, 6.0, if hot && row.focusable() { p.card_hot } else { p.card });
            c.stroke(card, 6.0, p.stroke, 1.0);
            let icon = match row {
                Row::Switch { icon, .. } | Row::Choice { icon, .. } | Row::Slider { icon, .. } | Row::Button { icon, .. } | Row::Info { icon, .. } => *icon,
                Row::Field { .. } => "\u{E70F}",
                Row::Group(_) => "",
            };
            let text_x = card.left + 56.0;
            let base = if row.note().is_empty() { 52.0 } else { 66.0 };
            let text_w = if l.stacked { card.right - text_x - 18.0 } else { (shift(l.control).left - 16.0 - text_x).max(80.0) };
            if !icon.is_empty() {
                c.text(icon, &f.icon, rect(card.left + 16.0, card.top, 24.0, base), p.text);
            }
            if row.note().is_empty() {
                c.text(row.label(), &f.body, rect(text_x, card.top, text_w, base), p.text);
            } else {
                c.text(row.label(), &f.body, rect(text_x, card.top + 12.0, text_w, 22.0), p.text);
                c.text(row.note(), &f.caption, rect(text_x, card.top + 34.0, text_w, 18.0), p.sub);
            }
            let ctl = shift(l.control);
            let pressed = |t: Target| self.press == Some(t);
            match row {
                Row::Switch { on, .. } => {
                    let t = self.knobs.get(i).map_or(*on as u8 as f32, |k| k.x).clamp(0.0, 1.0);
                    let track = rect(ctl.right - 40.0, ctl.top + 6.0, 40.0, 20.0);
                    c.text(if *on { "On" } else { "Off" }, &f.right, rect(ctl.left, ctl.top, ctl.right - ctl.left - 52.0, CTL_H), p.text);
                    let mix = |a: D2D1_COLOR_F, b: D2D1_COLOR_F| D2D1_COLOR_F { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: a.a + (b.a - a.a) * t };
                    c.fill(track, 10.0, with_alpha(ON, t));
                    if t < 0.999 {
                        c.stroke(track, 10.0, with_alpha(p.sub, 1.0 - t), 1.0);
                    }
                    let knob = if hot { 14.0 } else { 12.0 };
                    let kx = track.left + 4.0 + knob / 2.0 + (40.0 - 8.0 - knob) * t;
                    let ky = track.top + 10.0;
                    c.fill(rect(kx - knob / 2.0, ky - knob / 2.0, knob, knob), knob / 2.0, mix(p.sub, KNOB_ON));
                }
                Row::Choice { options, index, .. } => {
                    c.fill(ctl, 6.0, p.control);
                    c.stroke(ctl, 6.0, p.stroke, 1.0);
                    for (k, (o, r)) in options.iter().zip(&l.options).enumerate() {
                        let r = shift(*r);
                        if k == *index {
                            c.fill(r, 4.0, p.selected);
                            c.text(o, &f.strong_centre, r, p.text);
                        } else {
                            if self.hot == Some(Target::Option(i, k)) {
                                c.fill(r, 4.0, if pressed(Target::Option(i, k)) { p.selected } else { p.nav_hot });
                            }
                            c.text(o, &f.centre, r, p.sub);
                        }
                    }
                }
                Row::Slider { min, max, value, .. } => {
                    let shown = if *min < 0 && *value > 0 { format!("+{value}") } else { value.to_string() };
                    c.text(&shown, &f.right, rect(ctl.left, ctl.top, ctl.right - ctl.left - SLIDER_W - 14.0, CTL_H), p.text);
                    let (x0, cy) = (ctl.right - SLIDER_W, ctl.top + CTL_H / 2.0);
                    let at = x0 + SLIDER_W * (*value - *min) as f32 / (*max - *min).max(1) as f32;
                    c.fill(rect(x0, cy - 2.0, SLIDER_W, 4.0), 2.0, p.track);
                    c.fill(rect(x0, cy - 2.0, at - x0, 4.0), 2.0, ON);
                    c.fill(rect(at - 10.0, cy - 10.0, 20.0, 20.0), 10.0, p.thumb);
                    c.stroke(rect(at - 10.0, cy - 10.0, 20.0, 20.0), 10.0, p.stroke, 1.0);
                    let dot = if pressed(Target::Slider(i)) { 8.0 } else if hot { 14.0 } else { 11.0 };
                    c.fill(rect(at - dot / 2.0, cy - dot / 2.0, dot, dot), dot / 2.0, ON);
                }
                Row::Button { button, value, .. } => {
                    let bw = self.measure(button, &f.body) + 40.0;
                    let b = rect(ctl.right - bw, ctl.top, bw, CTL_H);
                    if !value.is_empty() {
                        c.text(value, &f.right, rect(ctl.left, ctl.top, ctl.right - ctl.left - bw - 16.0, CTL_H), p.sub);
                    }
                    c.fill(b, 4.0, if pressed(Target::Row(i)) { p.selected } else if hot { p.control_hot } else { p.control });
                    c.stroke(b, 4.0, p.stroke, 1.0);
                    c.text(button, &f.centre, b, p.text);
                }
                Row::Field { text, placeholder, .. } => {
                    let editing = self.field.as_ref().filter(|(r, _)| *r == i).map(|(_, t)| t);
                    c.fill(ctl, 4.0, p.control);
                    c.stroke(ctl, 4.0, p.stroke, 1.0);
                    if editing.is_some() {
                        c.fill(rect(ctl.left + 1.0, ctl.bottom - 2.0, ctl.right - ctl.left - 2.0, 2.0), 1.0, p.text);
                    }
                    let shown = editing.map_or(text.as_str(), |t| t.text.as_str());
                    let inner = rect(ctl.left + 10.0, ctl.top, ctl.right - ctl.left - 20.0, CTL_H);
                    // Keep the caret in view by sliding long text left.
                    let caret_x = editing.map(|t| self.measure(&t.text.chars().take(t.caret).collect::<String>(), &f.body));
                    let slide = caret_x.map_or(0.0, |x| (x - (inner.right - inner.left - 4.0)).max(0.0));
                    unsafe { c.rt.PushAxisAlignedClip(&inner, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED) };
                    if shown.is_empty() {
                        c.text(placeholder, &f.body, inner, p.sub);
                    } else {
                        c.text(shown, &f.body, rect(inner.left - slide, inner.top, 4000.0, CTL_H), p.text);
                    }
                    if let Some(x) = caret_x
                        && focused
                    {
                        let x = inner.left + x - slide;
                        c.fill(rect(x, ctl.top + 7.0, 1.0, CTL_H - 14.0), 0.0, p.text);
                    }
                    unsafe { c.rt.PopAxisAlignedClip() };
                }
                Row::Info { .. } | Row::Group(_) => {}
            }
            if focused && self.keys && self.focus == Focus::Row(i) {
                ring(card, 6.0);
            }
        }
        // A thin bar shows where in a long section you are.
        let max = self.max_scroll();
        if max > 0.0 {
            let h = (height * height / self.content_h).max(32.0);
            let y = (height - h) * (self.scroll.x / max).clamp(0.0, 1.0);
            c.fill(rect(width - 6.0, y + 2.0, 3.0, h - 4.0), 1.5, with_alpha(p.sub, 0.5));
        }
        unsafe { c.rt.PopAxisAlignedClip() };
        if !c.end() {
            self.canvas = None;
            self.fonts = None;
            self.invalidate();
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_GETOBJECT if lp.0 as i32 == UiaRootObjectId => {
                let root: IRawElementProviderSimple = access::Root { hwnd }.into();
                return UiaReturnRawElementProvider(hwnd, wp, lp, &root);
            }
            WM_DESTROY => {
                // Let go of any screen reader's hold on the providers.
                UiaReturnRawElementProvider(hwnd, WPARAM(0), LPARAM(0), None);
                OPEN.with(|o| o.set(None));
                let win = WIN.with(|w| w.borrow_mut().take());
                drop(win);
                return LRESULT(0);
            }
            _ => {}
        }
        let mut after = After::default();
        let out = with_win(|w| w.handle(msg, wp, lp, &mut after)).flatten();
        if !after.sends.is_empty() || after.field.is_some() || after.announce.is_some() {
            finish(after);
        }
        out.unwrap_or_else(|| DefWindowProcW(hwnd, msg, wp, lp))
    }
}

impl Section {
    fn index(self) -> usize {
        Section::ALL.iter().position(|&s| s == self).unwrap_or(0)
    }
}

impl App {
    /// What the settings window's rows are built from.
    pub fn settings_snapshot(&self) -> Snapshot {
        let corner_now = {
            let (w, h) = self.bar_size(false).unwrap_or((crate::draw::BAR_MIN_W, crate::draw::bar_h()));
            crate::shape::corner_radius(self.settings.roundness, self.settings.corner, w, h).round() as i32
        };
        Snapshot {
            settings: self.settings.clone(),
            hidden: self.user_hidden,
            autostart: crate::tray::autostart_enabled(),
            paused: crate::notifications::PAUSED.load(std::sync::atomic::Ordering::Relaxed),
            update: crate::update::status(),
            phone: crate::companion::status(),
            addons: self.addons.page(),
            modules: Kind::ALL
                .iter()
                .map(|&k| {
                    let m = self.modules.get(k);
                    let view = rows::ModuleView {
                        slot: self.modules.slot(k),
                        field: m.and_then(|m| m.field()),
                        note: m.and_then(|m| m.note()),
                        // Only what the list shows: a short preview of each, wiped when the view goes.
                        clips: m.and_then(|m| m.clips()).map(|c| rows::Clips(c.iter().take(rows::CLIPS_SHOWN).map(|t| (crate::modules::clipboard::key(t), rows::one_line(t))).collect())),
                    };
                    (k, view)
                })
                .collect(),
            corner_now,
        }
    }

    /// A row in the settings window was used: its id (a tray id, or one of the window's own), and
    /// a slider's value or a choice's pick.
    pub fn settings_command(&mut self, id: u32, value: i32) {
        use crate::tray::{ID_BAR_WIDTH, ID_ROUNDNESS};
        match id {
            ID_BAR_WIDTH => self.set_bar_width(value),
            rows::ID_BAR_HEIGHT => self.set_bar_height(value),
            rows::ID_CORNER => self.set_corner(value),
            rows::ID_FOCUS_MIN | rows::ID_SHORT_MIN | rows::ID_LONG_MIN | rows::ID_FOCUS_ROUNDS => {
                let mut plan = self.settings.timer;
                let v = value.max(0) as u32;
                match id {
                    rows::ID_FOCUS_MIN => plan.focus = v,
                    rows::ID_SHORT_MIN => plan.short = v,
                    rows::ID_LONG_MIN => plan.long = v,
                    _ => plan.rounds = v,
                }
                let plan = plan.tidy();
                if plan != self.settings.timer {
                    self.settings.timer = plan;
                    self.settings.save();
                    self.pomodoro.set_plan(plan);
                    self.dirty = true;
                }
            }
            rows::ID_MODULE_SLOT => {
                let Some(&k) = Kind::ALL.get(value as usize / 3) else { return };
                let slot = [None, Some(Slot::Left), Some(Slot::Right)][value as usize % 3];
                self.modules.set(k, slot, &mut self.settings.prefs);
                self.save_modules();
                self.retarget();
                self.dirty = true;
            }
            rows::ID_LYRICS_VIEW => self.toggle_lyrics_view(),
            rows::ID_CLIPS_CLEAR => self.studio_click(crate::studio::StudioHit::ClipsClear),
            rows::ID_CLIP => {
                let hwnd = self.hwnd;
                if let Some(c) = self.modules.get_mut(Kind::Clipboard).and_then(|m| m.clipboard()) {
                    c.restore_key(value as u32, hwnd);
                }
            }
            rows::ID_ROUNDNESS_SET => {
                // Stand one before the pick, so the tray's own step lands on it and clears the radius.
                let pick = (value.max(0) as usize).min(crate::shape::Roundness::LABELS.len() - 1);
                while self.settings.roundness.next().index() != pick {
                    self.settings.roundness = self.settings.roundness.next();
                }
                self.command(ID_ROUNDNESS);
            }
            id if id >= crate::addons::PAGE => self.addon_page_command(id, value),
            _ => self.command(id),
        }
    }

    /// A module's typed setting from the settings window, kept as the studio's field keeps it.
    pub fn set_module_field(&mut self, k: Kind, text: String) {
        if let Some(m) = self.modules.get_mut(k) {
            m.set_field(text.trim().to_string());
        }
        self.save_modules();
        if self.modules.poll() {
            self.retarget();
        }
    }
}
