//! The notch window: state machine, message handling, timers and the frame loop.
//!
//! Architecture follows the Nusa teardown on purpose, so this build is a fair performance baseline:
//! a fixed 640×190 DIP topmost popup clipped to the pill with `SetWindowRgn`, springs stepped at
//! 250 Hz, a hybrid loop that drains messages and presents every vsync while anything is "moving",
//! a 1 s timer that re-asserts topmost, a 5 s idle check and a one-shot working-set trim at 8 s.

use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::time::Instant;

use windows::Win32::Foundation::*;
use windows::Win32::Globalization::{GetLocaleInfoEx, LCIDToLocaleName, LOCALE_SLOCALIZEDDISPLAYNAME};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::IDWriteTextLayout;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

use crate::gfx::Gfx;
use crate::lyrics::Lyrics;
use crate::media::{self, ART_PX, Cmd, MediaInfo, SHARED};
use crate::network::{self, Link, Net};
use crate::notifications::{self, Toast};
use crate::power::{self, Alert, Battery};
use crate::settings::Settings;
use crate::spring::{Spring, preset, substeps};
use crate::update::{self, Status};
use crate::util::{self, from_wide, log, rgba};
use crate::{audio, bluetooth, feedback, hooks, tray};

pub const WM_MEDIA: u32 = WM_APP + 1;
pub const WM_NOTIFICATION: u32 = WM_APP + 2;
pub const WM_LYRICS: u32 = WM_APP + 3;
pub const WM_BLUETOOTH: u32 = WM_APP + 4;
pub const WM_NETWORK: u32 = WM_APP + 5;
pub const WM_VOLUME_KEY: u32 = WM_APP + 6;
pub const WM_FULLSCREEN: u32 = WM_APP + 8;
pub const WM_CAPS: u32 = WM_APP + 10;
pub const WM_LAYOUT: u32 = WM_APP + 11;
pub const WM_ART: u32 = WM_APP + 12;
pub const WM_UPDATE: u32 = WM_APP + 13;
pub const WM_TRAY: u32 = WM_APP + 20;

// Lives in Win32_UI_Controls, which is otherwise unneeded.
const WM_MOUSELEAVE: u32 = 0x02A3;

const T_TRIM: usize = 2;
const T_TICK: usize = 3;
const T_VOLUME: usize = 7;
const T_OSD_HIDE: usize = 8;
const T_LAYOUT: usize = 9;
const T_COLLAPSE: usize = 10;
const T_MENU: usize = 0xC;
const T_INTRO: usize = 0xD;
const T_IDLE: usize = 0x12;
const T_NETWORK: usize = 0x14;

/// Nusa's "still moving" predicate effectively never goes false, so it renders every vsync even
/// when nothing changes (≈4% of a core at idle). The baseline reproduces that; turning this off is
/// the first optimisation.
pub const CONTINUOUS: bool = true;

pub const WIN_W: f32 = 640.0;
pub const WIN_H: f32 = 190.0;

pub const SIZE_IDLE: (f32, f32) = (112.0, 14.0);
pub const SIZE_LIVE: (f32, f32) = (200.0, 26.0);
pub const SIZE_EXPANDED: (f32, f32) = (520.0, 150.0);
pub const SIZE_OSD: (f32, f32) = (260.0, 34.0);
pub const SIZE_TOAST: (f32, f32) = (380.0, 64.0);

const OSD_MS: u32 = 1500;
const STATUS_MS: u32 = 2500;
const TOAST_MS: u32 = 4000;
/// Network changes arrive in bursts; wait this long after the last one before reading status.
const NETWORK_SETTLE_MS: u32 = 1000;
const AUTO_COLLAPSE_MS: u32 = 10_000;
/// With automatic installs on, a ready update waits for this much input idle time.
const AUTO_INSTALL_IDLE_MS: u32 = 120_000;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Osd {
    Volume,
    Brightness,
    Caps,
    Layout,
    Battery,
    Network,
    Bluetooth,
    Toast,
    Update,
}

impl Osd {
    /// Volume and brightness draw a level bar; the rest draw text with an optional detail.
    pub fn has_level(self) -> bool {
        matches!(self, Osd::Volume | Osd::Brightness)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Button {
    Prev,
    PlayPause,
    Next,
}

pub struct App {
    pub hwnd: HWND,
    pub gfx: Gfx,
    pub brush: ID2D1SolidColorBrush,
    pub settings: Settings,
    pub start: Instant,
    last_frame: Instant,
    /// (frames, window start) for the `BRIM_LOG` frame-rate line.
    fps: (u32, Instant),

    pub w: Spring,
    pub h: Spring,
    pub intro: Spring,
    pub a_live: Spring,
    pub a_exp: Spring,
    pub a_osd: Spring,
    /// Level bar for the volume and brightness OSDs.
    pub level: Spring,

    pub hover: bool,
    tracking: bool,
    pub hot: Option<Button>,
    pub osd: Option<Osd>,
    pub osd_icon: &'static str,
    pub osd_text: String,
    /// Right-aligned secondary text (a percentage, a link name).
    pub osd_detail: String,
    pub toast: Option<Toast>,
    pub battery: Option<Battery>,
    /// Battery ring arc, rebuilt only when the battery reading changes (as Nusa does).
    pub battery_ring: Option<(Battery, ID2D1PathGeometry)>,
    net: Net,

    pub media: Option<MediaInfo>,
    pub art: Option<ID2D1BitmapBrush1>,
    pub art_key: u64,
    pub accent: D2D1_COLOR_F,
    pub lyrics: Option<Lyrics>,
    lyric_idx: Option<usize>,
    pub title_layout: Option<(String, IDWriteTextLayout, f32)>,
    pub marquee: bool,
    pub clock: (String, String),

    media_tx: Sender<Cmd>,
    update_tx: Sender<update::Req>,
    /// Version already announced by a tray balloon, so each release is announced once.
    announced: String,
    /// Set when this run is the first after an update, for a notice once the intro finishes.
    updated: bool,
    dirty: bool,
    hidden: bool,
    region: (i32, i32, i32, i32),
    taskbar_created: u32,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Run `f` on the app unless it is already borrowed further up the stack (a message sent
/// synchronously from inside a handler); those fall through to `DefWindowProcW`.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn primary_monitor() -> (RECT, f32) {
    unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (mi.rcMonitor, dx as f32 / 96.0)
    }
}

/// Window rectangle in pixels: fixed DIP size, top-centre of the primary monitor.
fn placement() -> (i32, i32, i32, i32, f32) {
    let (mon, scale) = primary_monitor();
    let w = (WIN_W * scale).round() as i32;
    let h = (WIN_H * scale).round() as i32;
    let x = mon.left + (mon.right - mon.left - w) / 2;
    (x, mon.top, w, h, scale)
}

pub fn run() -> Result<()> {
    let app = App::new()?;
    APP.with(|a| *a.borrow_mut() = Some(app));

    let mut msg = MSG::default();
    'outer: loop {
        unsafe {
            if with_app(|a| a.animating()).unwrap_or(false) {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        break 'outer;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                with_app(|a| a.frame());
            } else {
                if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    APP.with(|a| a.borrow_mut().take());
    Ok(())
}

impl App {
    fn new() -> Result<Self> {
        unsafe {
            let hinstance: HINSTANCE = GetModuleHandleW(None)?.into();
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: hinstance,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: w!("BrimWindow"),
                ..Default::default()
            };
            RegisterClassExW(&class);

            let (x, y, pw, ph, scale) = placement();
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE,
                w!("BrimWindow"),
                w!("Brim"),
                WS_POPUP,
                x,
                y,
                pw,
                ph,
                None,
                None,
                Some(hinstance),
                None,
            )?;
            util::set_main_hwnd(hwnd);

            let gfx = Gfx::new(hwnd, pw as u32, ph as u32, scale)?;
            let brush = gfx.dc.CreateSolidColorBrush(&rgba(0, 0, 0, 1.0), None)?;
            let mut settings = Settings::load();
            let current = env!("CARGO_PKG_VERSION");
            let updated = !settings.version.is_empty() && settings.version != current;
            if settings.version != current {
                settings.version = current.to_string();
                settings.save();
            }
            update::AUTO_DOWNLOAD.store(settings.auto_download, std::sync::atomic::Ordering::Relaxed);
            let update_tx = update::spawn();
            let media_tx = media::spawn();
            hooks::spawn_keyboard();
            hooks::install_win_events();
            bluetooth::spawn();
            notifications::spawn();
            network::watch();
            power::register(hwnd);
            tray::add(hwnd);
            let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));

            SetTimer(Some(hwnd), T_TICK, 1000, None);
            SetTimer(Some(hwnd), T_IDLE, 5000, None);
            SetTimer(Some(hwnd), T_TRIM, 8000, None);
            SetTimer(Some(hwnd), T_INTRO, 300, None);

            let now = Instant::now();
            let mut app = Self {
                hwnd,
                gfx,
                brush,
                settings,
                start: now,
                last_frame: now,
                fps: (0, now),
                w: Spring::new(SIZE_IDLE.0, preset::DEFAULT),
                h: Spring::new(SIZE_IDLE.1, preset::DEFAULT),
                intro: Spring::new(0.0, preset::INTRO),
                a_live: Spring::new(0.0, preset::CRITICAL),
                a_exp: Spring::new(0.0, preset::CRITICAL),
                a_osd: Spring::new(0.0, preset::CRITICAL),
                level: Spring::new(0.0, preset::FAST),
                hover: false,
                tracking: false,
                hot: None,
                osd: None,
                osd_icon: "",
                osd_text: String::new(),
                osd_detail: String::new(),
                toast: None,
                battery: power::battery(),
                battery_ring: None,
                net: network::status(),
                media: None,
                art: None,
                art_key: 0,
                accent: rgba(255, 255, 255, 1.0),
                lyrics: None,
                lyric_idx: None,
                title_layout: None,
                marquee: false,
                clock: clock_strings(),
                media_tx,
                update_tx,
                announced: String::new(),
                updated,
                dirty: true,
                hidden: false,
                region: (0, 0, 0, 0),
                taskbar_created,
            };
            app.update_region();
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(app)
        }
    }

    fn springs(&mut self) -> [&mut Spring; 7] {
        [&mut self.w, &mut self.h, &mut self.intro, &mut self.a_live, &mut self.a_exp, &mut self.a_osd, &mut self.level]
    }

    pub fn live(&self) -> bool {
        !self.settings.minimal && self.media.is_some()
    }

    fn playing(&self) -> bool {
        self.media.as_ref().is_some_and(|m| m.playing)
    }

    fn retarget(&mut self) {
        let (w, h) = if self.osd == Some(Osd::Toast) {
            SIZE_TOAST
        } else if self.osd.is_some() {
            SIZE_OSD
        } else if self.hover {
            SIZE_EXPANDED
        } else if self.live() {
            SIZE_LIVE
        } else {
            SIZE_IDLE
        };
        self.w.set(w);
        self.h.set(h);
        let osd = self.osd.is_some();
        self.a_osd.set(osd as u8 as f32);
        self.a_exp.set((!osd && self.hover) as u8 as f32);
        self.a_live.set((!osd && !self.hover && self.live()) as u8 as f32);
        self.dirty = true;
    }

    fn animating(&mut self) -> bool {
        if self.hidden {
            return false;
        }
        if CONTINUOUS || self.dirty || self.springs().iter().any(|s| !s.settled()) {
            return true;
        }
        let shows_media = self.a_live.target > 0.0 || self.a_exp.target > 0.0;
        (self.playing() && shows_media) || (self.marquee && self.hover)
    }

    fn frame(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32();
        self.last_frame = now;
        self.fps.0 += 1;
        if now - self.fps.1 >= std::time::Duration::from_secs(5) {
            log(format!("fps {:.1}", self.fps.0 as f32 / (now - self.fps.1).as_secs_f32()));
            self.fps = (0, now);
        }
        let (n, step) = substeps(dt);
        for _ in 0..n {
            for s in self.springs() {
                s.step(step);
            }
        }
        self.update_region();
        if let Err(e) = self.draw() {
            log(format!("present failed ({e}); recreating device"));
            self.recreate_device();
        }
        self.dirty = false;
    }

    fn recreate_device(&mut self) {
        let (w, h, scale) = (self.gfx.width, self.gfx.height, self.gfx.scale);
        match Gfx::new(self.hwnd, w, h, scale) {
            Ok(g) => {
                self.gfx = g;
                if let Ok(b) = unsafe { self.gfx.dc.CreateSolidColorBrush(&rgba(0, 0, 0, 1.0), None) } {
                    self.brush = b;
                }
                self.title_layout = None;
                self.battery_ring = None;
                self.art_key = 0;
                self.load_art();
            }
            Err(e) => log(format!("device recreate failed: {e}")),
        }
    }

    /// Pill rectangle in window pixels, with the top corners pushed above the window.
    fn update_region(&mut self) {
        let (x, w, h, r) = self.pill();
        let s = self.gfx.scale;
        let rgn = (
            (x * s).floor() as i32,
            (-r * s).floor() as i32,
            ((x + w) * s).ceil() as i32 + 1,
            (h * s).ceil() as i32 + 1,
        );
        if rgn == self.region {
            return;
        }
        self.region = rgn;
        let d = (2.0 * r * s).round() as i32;
        unsafe {
            let hrgn = CreateRoundRectRgn(rgn.0, rgn.1, rgn.2, rgn.3, d, d);
            SetWindowRgn(self.hwnd, Some(hrgn), false);
        }
    }

    fn place(&mut self) {
        let (x, y, w, h, scale) = placement();
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
        }
        if let Err(e) = self.gfx.resize(w as u32, h as u32, scale) {
            log(format!("resize: {e}"));
            self.recreate_device();
        }
        self.region = (0, 0, 0, 0);
        self.update_region();
        self.dirty = true;
    }

    fn show_osd(&mut self, kind: Osd, icon: &'static str, text: impl Into<String>, detail: impl Into<String>) {
        self.osd = Some(kind);
        self.osd_icon = icon;
        self.osd_text = text.into();
        self.osd_detail = detail.into();
        let ms = match kind {
            Osd::Toast | Osd::Update => TOAST_MS,
            Osd::Battery | Osd::Network | Osd::Bluetooth => STATUS_MS,
            _ => OSD_MS,
        };
        unsafe {
            SetTimer(Some(self.hwnd), T_OSD_HIDE, ms, None);
        }
        self.retarget();
    }

    fn show_level(&mut self, kind: Osd, icon: &'static str, level: f32) {
        self.level.set(level);
        self.show_osd(kind, icon, format!("{}", (level * 100.0).round() as u32), "");
    }

    fn on_power_status(&mut self) {
        let now = power::battery();
        let (Some(prev), Some(cur)) = (self.battery, now) else {
            self.battery = now;
            return;
        };
        self.battery = now;
        let pct = format!("{}%", cur.percent);
        let icon = battery_glyph(cur);
        match power::alert(prev, cur) {
            Some(Alert::Plugged) => self.show_osd(Osd::Battery, icon, "Charging", pct),
            Some(Alert::Unplugged) => self.show_osd(Osd::Battery, icon, "On battery", pct),
            Some(Alert::Low) => self.show_osd(Osd::Battery, icon, "Battery low", pct),
            Some(Alert::Critical) => self.show_osd(Osd::Battery, icon, "Battery critical", pct),
            Some(Alert::Full) => self.show_osd(Osd::Battery, icon, "Charged", pct),
            None => {}
        }
    }

    fn on_network(&mut self) {
        let net = network::status();
        if net == self.net {
            return;
        }
        self.net = net.clone();
        match net {
            Net::Online(link, name) => self.show_osd(Osd::Network, link_glyph(link), "Connected", name),
            Net::Limited(link, name) => self.show_osd(Osd::Network, link_glyph(link), "No internet", name),
            Net::Offline => self.show_osd(Osd::Network, "\u{F384}", "Offline", ""),
        }
    }

    fn on_bluetooth(&mut self) {
        let Some(e) = bluetooth::EVENTS.lock().unwrap().pop() else { return };
        bluetooth::EVENTS.lock().unwrap().clear();
        let detail = match (e.connected, e.battery) {
            (true, Some(b)) => format!("{b}%"),
            (true, None) => "Connected".into(),
            (false, _) => "Disconnected".into(),
        };
        self.show_osd(Osd::Bluetooth, "\u{E702}", e.name, detail);
    }

    fn on_notification(&mut self) {
        let Some(t) = notifications::QUEUE.lock().unwrap().pop() else { return };
        notifications::QUEUE.lock().unwrap().clear();
        let app = t.app.clone();
        self.toast = Some(t);
        self.show_osd(Osd::Toast, "\u{EA8F}", app, "");
    }

    fn on_update(&mut self, code: usize) {
        let current = format!("v{}", env!("CARGO_PKG_VERSION"));
        match (code, update::status()) {
            (update::READY, Status::Ready(r, _)) => {
                let v = format!("v{}", r.version);
                self.show_osd(Osd::Update, "\u{E896}", "Update ready", v.clone());
                if self.announced != r.version {
                    self.announced = r.version.clone();
                    let how = if self.settings.auto_install {
                        "It will install by itself when you're away, or click here to install it now."
                    } else {
                        "Click here, or choose Install update from the Brim tray menu."
                    };
                    tray::balloon(self.hwnd, &format!("Brim {v} is ready to install"), how);
                }
            }
            (update::AVAILABLE, Status::Available(r)) => {
                let v = format!("v{}", r.version);
                self.show_osd(Osd::Update, "\u{E896}", "Update available", v.clone());
                if self.announced != r.version {
                    self.announced = r.version.clone();
                    tray::balloon(self.hwnd, &format!("Brim {v} is available"), "Click here to download and install it.");
                }
            }
            (update::UP_TO_DATE, _) => self.show_osd(Osd::Update, "\u{E930}", "Brim is up to date", current),
            (update::FAILED, _) => self.show_osd(Osd::Update, "\u{E783}", "Couldn't reach the update server", ""),
            _ => {}
        }
    }

    /// Install the downloaded update, or start downloading one that was only found.
    fn install_update(&mut self) {
        match update::status() {
            Status::Ready(r, path) => match update::install(&path) {
                Ok(()) => {
                    log(format!("update: installing {}", r.version));
                    if !util::packaged() {
                        unsafe {
                            let _ = DestroyWindow(self.hwnd);
                        }
                    }
                }
                Err(e) => {
                    log(format!("update: install failed: {e}"));
                    self.show_osd(Osd::Update, "\u{E783}", "Couldn't install the update", "");
                    update::open(update::PAGE);
                }
            },
            Status::Available(_) => {
                let _ = self.update_tx.send(update::Req::Download);
            }
            _ => {}
        }
    }

    fn on_timer(&mut self, id: usize) {
        let hwnd = Some(self.hwnd);
        match id {
            T_TICK => self.tick(),
            T_IDLE => {
                let mut lii = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
                let idle = unsafe {
                    let _ = GetLastInputInfo(&mut lii);
                    GetTickCount().wrapping_sub(lii.dwTime)
                };
                if self.hover && idle > AUTO_COLLAPSE_MS {
                    self.hover = false;
                    self.retarget();
                }
                if self.settings.auto_install
                    && !self.hover
                    && idle > AUTO_INSTALL_IDLE_MS
                    && matches!(update::status(), Status::Ready(..))
                {
                    self.install_update();
                }
            }
            T_TRIM => unsafe {
                let _ = KillTimer(hwnd, T_TRIM);
                let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
            },
            T_INTRO => {
                unsafe {
                    let _ = KillTimer(hwnd, T_INTRO);
                }
                self.intro.set(1.0);
                self.retarget();
                if std::mem::take(&mut self.updated) {
                    self.show_osd(Osd::Update, "\u{E930}", "Updated to", format!("v{}", env!("CARGO_PKG_VERSION")));
                }
            }
            T_VOLUME => {
                unsafe {
                    let _ = KillTimer(hwnd, T_VOLUME);
                }
                if let Some((level, muted)) = audio::volume() {
                    let icon = if muted { "\u{E74F}" } else { "\u{E767}" };
                    self.show_level(Osd::Volume, icon, if muted { 0.0 } else { level });
                }
            }
            T_LAYOUT => {
                unsafe {
                    let _ = KillTimer(hwnd, T_LAYOUT);
                }
                self.show_osd(Osd::Layout, "\u{E774}", keyboard_layout_name(), "");
            }
            T_OSD_HIDE => {
                unsafe {
                    let _ = KillTimer(hwnd, T_OSD_HIDE);
                }
                self.osd = None;
                self.toast = None;
                self.retarget();
            }
            T_NETWORK => {
                unsafe {
                    let _ = KillTimer(hwnd, T_NETWORK);
                }
                self.on_network();
            }
            T_COLLAPSE => {
                unsafe {
                    let _ = KillTimer(hwnd, T_COLLAPSE);
                }
                self.hover = false;
                self.hot = None;
                self.retarget();
            }
            T_MENU => {
                if self.animating() {
                    self.frame();
                }
            }
            _ => {}
        }
    }

    /// 1 s heartbeat: clock, lyric line, and re-asserting topmost over other topmost windows.
    fn tick(&mut self) {
        let clock = clock_strings();
        if clock != self.clock {
            self.clock = clock;
            self.dirty = true;
        }
        let idx = match (&self.media, &self.lyrics) {
            (Some(m), Some(l)) => l.line_at(m.position_now()),
            _ => None,
        };
        if idx != self.lyric_idx {
            self.lyric_idx = idx;
            self.dirty = true;
        }
        if !self.hidden {
            unsafe {
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    fn on_media(&mut self) {
        let media = SHARED.lock().unwrap().media.clone();
        let new_track = media.as_ref().map(|m| m.key) != self.media.as_ref().map(|m| m.key);
        self.media = media;
        if new_track {
            self.lyrics = None;
            self.lyric_idx = None;
            self.title_layout = None;
        }
        self.retarget();
    }

    fn on_lyrics(&mut self) {
        let lyrics = SHARED.lock().unwrap().lyrics.clone();
        if lyrics.as_ref().map(|l| l.key) == self.media.as_ref().map(|m| m.key) {
            self.lyrics = lyrics;
            self.dirty = true;
        }
    }

    fn load_art(&mut self) {
        let shared = SHARED.lock().unwrap();
        let Some(art) = &shared.art else { return };
        if art.key == self.art_key {
            return;
        }
        let made = self.gfx.bitmap(&art.pixels, ART_PX, ART_PX).and_then(|bmp| unsafe {
            let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                extendModeX: D2D1_EXTEND_MODE_CLAMP,
                extendModeY: D2D1_EXTEND_MODE_CLAMP,
                interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
            };
            self.gfx.dc.CreateBitmapBrush(&bmp, Some(&props), None)
        });
        match made {
            Ok(brush) => {
                self.art = Some(brush);
                self.art_key = art.key;
                let [r, g, b] = art.accent;
                self.accent = rgba(r, g, b, 1.0);
                self.dirty = true;
            }
            Err(e) => log(format!("art upload: {e}")),
        }
    }

    fn check_fullscreen(&mut self) {
        let full = unsafe { foreground_is_fullscreen(self.hwnd) };
        if full != self.hidden {
            self.hidden = full;
            unsafe {
                let _ = ShowWindow(self.hwnd, if full { SW_HIDE } else { SW_SHOWNOACTIVATE });
            }
            self.dirty = true;
        }
    }

    fn mouse_move(&mut self, x: f32, y: f32) {
        unsafe {
            if !self.tracking {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: self.hwnd,
                    dwHoverTime: 0,
                };
                self.tracking = TrackMouseEvent(&mut tme).is_ok();
            }
            let _ = KillTimer(Some(self.hwnd), T_COLLAPSE);
        }
        if !self.hover {
            self.hover = true;
            self.retarget();
        }
        let hot = self.button_at(x, y);
        if hot != self.hot {
            self.hot = hot;
            self.dirty = true;
        }
    }

    fn mouse_leave(&mut self) {
        self.tracking = false;
        unsafe {
            SetTimer(Some(self.hwnd), T_COLLAPSE, 250, None);
        }
    }

    fn click(&mut self, x: f32, y: f32) {
        if self.osd == Some(Osd::Update) {
            self.install_update();
            return;
        }
        let cmd = match self.button_at(x, y) {
            Some(Button::Prev) => Cmd::Prev,
            Some(Button::PlayPause) => Cmd::PlayPause,
            Some(Button::Next) => Cmd::Next,
            None => return,
        };
        // Optimistic toggle so the glyph flips immediately; the next poll confirms it.
        if let (Cmd::PlayPause, Some(m)) = (cmd, self.media.as_mut()) {
            m.position = m.position_now();
            m.sampled = Instant::now();
            m.playing = !m.playing;
            self.dirty = true;
        }
        let _ = self.media_tx.send(cmd);
    }

    fn command(&mut self, cmd: u32) {
        match cmd {
            tray::ID_AUTOSTART => tray::set_autostart(!tray::autostart_enabled()),
            tray::ID_MASCOT => {
                self.settings.mascot = !self.settings.mascot;
                self.settings.save();
            }
            tray::ID_MINIMAL => {
                self.settings.minimal = !self.settings.minimal;
                self.settings.save();
                self.retarget();
            }
            tray::ID_CHECK => {
                let _ = self.update_tx.send(update::Req::Check);
            }
            tray::ID_INSTALL | tray::ID_DOWNLOAD => self.install_update(),
            tray::ID_AUTO_DOWNLOAD => {
                self.settings.auto_download = !self.settings.auto_download;
                self.settings.save();
                update::AUTO_DOWNLOAD.store(self.settings.auto_download, std::sync::atomic::Ordering::Relaxed);
            }
            tray::ID_AUTO_INSTALL => {
                self.settings.auto_install = !self.settings.auto_install;
                self.settings.save();
            }
            _ => {}
        }
    }
}

fn battery_glyph(b: Battery) -> &'static str {
    // Segoe Fluent Icons has eleven-step battery glyphs, plain and charging.
    const PLAIN: [&str; 11] = [
        "\u{EBA0}", "\u{EBA1}", "\u{EBA2}", "\u{EBA3}", "\u{EBA4}", "\u{EBA5}", "\u{EBA6}", "\u{EBA7}", "\u{EBA8}", "\u{EBA9}", "\u{EBAA}",
    ];
    const CHARGING: [&str; 11] = [
        "\u{EBAB}", "\u{EBAC}", "\u{EBAD}", "\u{EBAE}", "\u{EBAF}", "\u{EBB0}", "\u{EBB1}", "\u{EBB2}", "\u{EBB3}", "\u{EBB4}", "\u{EBB5}",
    ];
    let step = ((b.percent as usize + 5) / 10).min(10);
    if b.ac { CHARGING[step] } else { PLAIN[step] }
}

fn link_glyph(link: Link) -> &'static str {
    match link {
        Link::Wifi => "\u{E701}",
        Link::Ethernet => "\u{E839}",
        Link::Cellular => "\u{EC3B}",
    }
}

unsafe fn foreground_is_fullscreen(own: HWND) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() || fg == own {
            return false;
        }
        let mut class = [0u16; 64];
        let n = GetClassNameW(fg, &mut class) as usize;
        let class = from_wide(&class[..n]);
        if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            return false;
        }
        let mut wr = RECT::default();
        if GetWindowRect(fg, &mut wr).is_err() {
            return false;
        }
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let ours = MonitorFromWindow(own, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let m = mi.rcMonitor;
        mon == ours && wr.left <= m.left && wr.top <= m.top && wr.right >= m.right && wr.bottom >= m.bottom
    }
}

fn keyboard_layout_name() -> String {
    unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let lcid = (GetKeyboardLayout(thread).0 as usize & 0xFFFF) as u32;
        let mut name = [0u16; 85];
        if LCIDToLocaleName(lcid, Some(&mut name), 0) == 0 {
            return format!("{lcid:04X}");
        }
        let mut display = [0u16; 128];
        let n = GetLocaleInfoEx(windows::core::PCWSTR(name.as_ptr()), LOCALE_SLOCALIZEDDISPLAYNAME, Some(&mut display));
        if n > 0 { from_wide(&display) } else { from_wide(&name) }
    }
}

/// ("14:05", "Thursday, 23 October") in the user's locale.
fn clock_strings() -> (String, String) {
    use windows::Win32::Globalization::{DATE_LONGDATE, GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS};
    unsafe {
        let mut t = [0u16; 32];
        let mut d = [0u16; 96];
        GetTimeFormatEx(None, TIME_NOSECONDS, None, None, Some(&mut t));
        GetDateFormatEx(None, DATE_LONGDATE, None, None, Some(&mut d), None);
        (from_wide(&t), from_wide(&d))
    }
}

fn lparam_point(lp: LPARAM, scale: f32) -> (f32, f32) {
    let x = (lp.0 & 0xFFFF) as i16 as f32;
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
    (x / scale, y / scale)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let handled = match msg {
        WM_DESTROY => {
            tray::remove(hwnd);
            unsafe { PostQuitMessage(0) };
            Some(())
        }
        WM_TRAY => {
            let ev = (lp.0 & 0xFFFF) as u32;
            if ev == tray::NIN_BALLOONUSERCLICK {
                with_app(|a| a.install_update());
            } else if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP {
                // The menu runs a modal loop that dispatches back into this wndproc, so it must be
                // shown without holding the app borrow.
                let state = with_app(|a| {
                    unsafe { SetTimer(Some(hwnd), T_MENU, 16, None) };
                    a.settings.clone()
                });
                if let Some(settings) = state {
                    let apply = |c| {
                        with_app(|a| a.command(c));
                    };
                    let cmd = tray::menu(hwnd, &settings, tray::autostart_enabled(), &update::status(), apply);
                    unsafe {
                        let _ = KillTimer(Some(hwnd), T_MENU);
                    }
                    match cmd {
                        tray::ID_ABOUT => update::open(update::PAGE),
                        tray::ID_FEEDBACK => feedback::open(),
                        tray::ID_EXIT => unsafe {
                            let _ = DestroyWindow(hwnd);
                        },
                        c => {
                            with_app(|a| a.command(c));
                        }
                    }
                }
            }
            Some(())
        }
        _ => with_app(|a| match msg {
            WM_TIMER => {
                a.on_timer(wp.0);
                true
            }
            WM_MOUSEMOVE => {
                let (x, y) = lparam_point(lp, a.gfx.scale);
                a.mouse_move(x, y);
                true
            }
            WM_MOUSELEAVE => {
                a.mouse_leave();
                true
            }
            WM_LBUTTONUP => {
                let (x, y) = lparam_point(lp, a.gfx.scale);
                a.click(x, y);
                true
            }
            WM_MOUSEACTIVATE => false,
            WM_MEDIA => {
                a.on_media();
                true
            }
            WM_ART => {
                a.load_art();
                true
            }
            WM_LYRICS => {
                a.on_lyrics();
                true
            }
            WM_VOLUME_KEY => {
                unsafe { SetTimer(Some(hwnd), T_VOLUME, 60, None) };
                true
            }
            WM_CAPS => {
                let on = unsafe { GetKeyState(VK_CAPITAL.0 as i32) } & 1 != 0;
                a.show_osd(Osd::Caps, "\u{E765}", if on { "Caps Lock on" } else { "Caps Lock off" }, "");
                true
            }
            WM_POWERBROADCAST => {
                match wp.0 as u32 {
                    PBT_APMPOWERSTATUSCHANGE => a.on_power_status(),
                    PBT_APMRESUMEAUTOMATIC => {
                        a.battery = power::battery();
                        a.place();
                    }
                    PBT_POWERSETTINGCHANGE => {
                        if let Some(pct) = unsafe { power::brightness(lp.0 as *const _) } {
                            a.show_level(Osd::Brightness, "\u{E706}", pct.min(100) as f32 / 100.0);
                        }
                    }
                    _ => {}
                }
                true
            }
            WM_NETWORK => {
                unsafe { SetTimer(Some(hwnd), T_NETWORK, NETWORK_SETTLE_MS, None) };
                true
            }
            WM_BLUETOOTH => {
                a.on_bluetooth();
                true
            }
            WM_NOTIFICATION => {
                a.on_notification();
                true
            }
            WM_UPDATE => {
                a.on_update(wp.0);
                true
            }
            WM_LAYOUT => {
                unsafe { SetTimer(Some(hwnd), T_LAYOUT, 150, None) };
                true
            }
            WM_FULLSCREEN => {
                a.check_fullscreen();
                true
            }
            WM_DPICHANGED | WM_DISPLAYCHANGE => {
                a.place();
                true
            }
            m if m == a.taskbar_created && m != 0 => {
                tray::add(hwnd);
                true
            }
            _ => false,
        })
        .and_then(|h| h.then_some(())),
    };
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    match handled {
        Some(()) => LRESULT(0),
        None => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}
