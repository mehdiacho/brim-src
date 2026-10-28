//! The notch window: state machine, message handling, timers and the frame loop.
//!
//! Architecture follows the Nusa teardown on purpose, so this build is a fair performance baseline:
//! a fixed 640×190 DIP topmost popup clipped to the pill with `SetWindowRgn`, springs stepped at
//! 250 Hz, a hybrid loop that drains messages and presents every vsync while anything is "moving",
//! a 1 s timer that re-asserts topmost, a 5 s idle check and a one-shot working-set trim at 8 s.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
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
use windows::Win32::System::SystemServices::MK_LBUTTON;
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, SetProcessWorkingSetSize};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

use crate::bubble::Bubble;
use crate::chime::{self, Chime};
use crate::draw::{Canvas, GREEN, Icon};
use crate::gfx::Gfx;
use crate::history::{History, HistoryHit};
use crate::lyrics::Lyrics;
use crate::mascot::{self, Mascot};
use crate::media::{self, ART_PX, Cmd, MediaInfo, SHARED};
use crate::network::{self, Link, Net};
use crate::banners;
use crate::notifications::{self, Toast};
use crate::textline::{TextLine, clipboard_text};
use crate::pomodoro::{self, Pomodoro};
use crate::power::{self, Alert, Battery};
use crate::settings::Settings;
use crate::shelf::{self, Shelf, ShelfHit};
use crate::spring::{Spring, preset, substeps};
use crate::todo::{Todo, TodoHit};
use crate::update::{self, Status};
use crate::util::{self, from_wide, local_now, log, rgba};
use crate::water::{self, Water};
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
/// Shelf thumbnails decoded on the worker thread are ready.
pub const WM_SHELF: u32 = WM_APP + 14;
/// Start dragging a shelf item out. Handled without the app borrowed: the drag is modal.
pub const WM_SHELF_DRAG: u32 = WM_APP + 15;
/// From the drop target: wParam 1 a drag entered, 0 it left, 2 something was dropped.
pub const WM_DRAG: u32 = WM_APP + 16;
/// The mic, camera or screen capture started or stopped being used (`capture::NOW`).
pub const WM_CAPTURE: u32 = WM_APP + 17;
/// The downloads arriving changed (`downloads::NOW`).
pub const WM_DOWNLOADS: u32 = WM_APP + 18;
pub const WM_TRAY: u32 = WM_APP + 20;
/// An add-on's thread has a message waiting.
pub const WM_ADDON: u32 = WM_APP + 21;
/// Switch add-on `wParam` (its place in `addons::CATALOG`) off (`lParam` 0), on (1) or over (2);
/// what the Add-ons page's switch does, also used by the live tests.
pub const WM_ADDON_SWITCH: u32 = WM_APP + 22;
/// Something happened with the paired phone (`companion::EVENTS`).
pub const WM_PHONE: u32 = WM_APP + 31;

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
/// Redraws while a text field has the keyboard, so its caret blinks.
const T_BLINK: usize = 0x15;
/// Checks the triple-click hold and how long move mode has been left untouched.
pub const T_MOVE: usize = 0x16;

/// Nusa's "still moving" predicate effectively never goes false, so it renders every vsync even
/// when nothing changes. The parity build did the same; on, this brings that back.
pub const CONTINUOUS: bool = false;

/// How often the window needs a frame.
#[derive(Clone, Copy, PartialEq)]
enum Pace {
    /// Something is moving: every vblank the present interval allows.
    Full,
    /// Only slow, time-driven things are changing (the underglow's sway, the breathing glows,
    /// a caret, a pulse): a frame every `AMBIENT` looks the same and costs far less.
    Ambient,
    /// Hidden: wait for a message.
    Idle,
}

/// Frame spacing while only the slow ambient effects change.
const AMBIENT: std::time::Duration = std::time::Duration::from_millis(33);
/// Between ambient frames the pointer is still checked this often, so the click-through notch
/// notices it as quickly as before.
const POLL_MS: u32 = 16;

/// Wide enough for the panel split for the lyrics (`sheet::EXTRA`), swelling under a drag.
pub const WIN_W: f32 = 700.0;
pub const WIN_H: f32 = 190.0;

pub const SIZE_IDLE: (f32, f32) = (112.0, 14.0);
pub const SIZE_LIVE: (f32, f32) = (200.0, 26.0);
/// The live notch while it shows the sung line (the lyrics view is on).
pub const SIZE_LYRIC: (f32, f32) = (360.0, 26.0);
pub const SIZE_EXPANDED: (f32, f32) = (500.0, 172.0);
pub const SIZE_OSD: (f32, f32) = (260.0, 34.0);
pub const SIZE_TOAST: (f32, f32) = (380.0, 64.0);
/// A notification with buttons adds a row for them.
pub const TOAST_BUTTONS_H: f32 = 36.0;
/// The emoji row under an open reply box.
pub const TOAST_EMOJI_H: f32 = 32.0;
pub const SIZE_PROMPT: (f32, f32) = (420.0, 64.0);

const OSD_MS: u32 = 1500;
const STATUS_MS: u32 = 2500;
const TOAST_MS: u32 = 5000;
/// Notifications with buttons stay longer, to give time to pick one.
const TOAST_BUTTONS_MS: u32 = 8000;
/// Longest reply, in characters.
const MAX_REPLY: usize = 1000;
/// Reminders with buttons wait this long for an answer; plain notices go sooner.
const PROMPT_MS: u32 = 15_000;
const NOTICE_MS: u32 = 6_000;
/// Network changes arrive in bursts; wait this long after the last one before reading status.
const NETWORK_SETTLE_MS: u32 = 1000;
const AUTO_COLLAPSE_MS: u32 = 10_000;
/// With automatic installs on, a ready update waits for this much input idle time.
const AUTO_INSTALL_IDLE_MS: u32 = 120_000;
/// Pointer travel (DIPs) with the button held before a press on a shelf item becomes a drag.
const DRAG_START: f32 = 6.0;
/// One notch of a mouse wheel.
const WHEEL_STEP: i32 = 120;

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
    /// A reminder or notice, with up to two buttons (`App::prompt`).
    Prompt,
}

impl Osd {
    /// Volume and brightness draw a level bar; the rest draw text with an optional detail.
    pub fn has_level(self) -> bool {
        matches!(self, Osd::Volume | Osd::Brightness)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Media,
    Focus,
    Water,
    Shelf,
    Todo,
    History,
    Studio,
}

impl Page {
    /// The name its tab shows while it's the current page.
    pub fn name(self) -> &'static str {
        match self {
            Page::Media => "Media",
            Page::Focus => "Focus",
            Page::Water => "Water",
            Page::Shelf => "Shelf",
            Page::Todo => "To-do",
            Page::History => "Notifications",
            Page::Studio => "Studio",
        }
    }
}

/// New pages go last, so saved page numbers keep their pages; the wheel wraps round from the
/// studio to Media.
pub const PAGES: [Page; 7] = [Page::Media, Page::Focus, Page::Water, Page::Shelf, Page::Todo, Page::History, Page::Studio];

/// Everything clickable. The drawing code registers each with its rectangle as it draws.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Prev,
    PlayPause,
    Next,
    Shuffle,
    Repeat,
    Seek,
    Page(u8),
    FocusToggle,
    FocusReset,
    FocusMode(pomodoro::Mode),
    Drink,
    WaterBell,
    WaterSettings,
    WaterBack,
    WaterSub(u8),
    Bottle(bool),
    /// Index into `water::GOALS`.
    Goal(u8),
    StartTime(bool),
    EndTime(bool),
    WaterReset,
    Shelf(ShelfHit),
    Todo(TodoHit),
    History(HistoryHit),
    /// A prompt button, by index.
    Prompt(u8),
    /// A notification's button, by index.
    ToastButton(u8),
    /// Put the notification away without opening it.
    ToastClose,
    /// Open the reply box.
    ToastReply,
    /// The reply box itself, to put the caret somewhere.
    ToastField,
    ToastSend,
    /// Show or hide the emoji row under the reply box.
    ToastEmoji,
    /// An emoji in that row, by its place.
    ToastEmojiPick(u8),
    /// The bell beside the notch: show the notifications waiting under it.
    Bell,
    /// The lyric line, the lyrics column's lines, and the timing chips.
    Lyrics(crate::nudge::NudgeHit),
    /// Split the Media page for the lyrics, or put it back.
    LyricsView,
    Studio(crate::studio::StudioHit),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Snooze,
    Drank,
    Refilled,
    TaskLater(u32),
    TaskStart(u32),
    Dismiss,
    /// A button an add-on put on its notice: (its slot, the button's id).
    Addon(u8, &'static str),
}

pub struct Prompt {
    pub icon: Icon,
    pub tint: D2D1_COLOR_F,
    pub title: String,
    pub body: String,
    /// Up to two buttons; the last is drawn as the primary one.
    pub actions: Vec<(&'static str, Action)>,
    /// A picture in place of the icon (an add-on's clip, say), `addons::THUMB_PX` square.
    pub thumb: Option<ID2D1BitmapBrush1>,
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
    /// Frames since the last fps line, by what asked for them (`full_reason`, or "ambient").
    why: Vec<(&'static str, u32)>,

    pub w: Spring,
    pub h: Spring,
    pub intro: Spring,
    pub a_live: Spring,
    pub a_exp: Spring,
    pub a_osd: Spring,
    /// Level bar for the volume and brightness OSDs.
    pub level: Spring,
    /// Slide-in of the current page, 0 → 1.
    pub page_t: Spring,
    /// The page tabs: where the capsule is, in tabs from the first, and how far each tab is
    /// open to show its name (the current one is).
    pub tab_x: Spring,
    pub tab_open: [Spring; PAGES.len()],

    pub hover: bool,
    tracking: bool,
    /// Moving the notch along the edge.
    pub mover: crate::edge::Mover,
    pub hot: Option<Hit>,
    /// What the button went down on, and where.
    pub press: Option<(Hit, f32, f32)>,
    /// Fraction of the track while the progress bar is being dragged.
    pub seek: Option<f32>,
    /// Left edge and width of the progress bar as last drawn.
    pub seek_bar: (f32, f32),
    pub canvas: Canvas,
    pub page: usize,
    /// +1 when the page came in from the right, -1 from the left.
    pub page_dir: f32,
    wheel: i32,

    pub osd: Option<Osd>,
    pub osd_icon: &'static str,
    pub osd_text: String,
    /// Right-aligned secondary text (a percentage, a link name).
    pub osd_detail: String,
    pub toast: Option<Toast>,
    /// The shown notification's icon.
    pub toast_icon: Option<ID2D1BitmapBrush1>,
    /// Recent notifications, for the notifications page.
    pub history: History,
    /// Notifications waiting their turn.
    pub toasts: VecDeque<Toast>,
    /// The bubble beside or under the notch, for the Bell, Split and Below styles.
    pub bubble: Bubble,
    /// The bell was clicked: show what was waiting one after another, until none are left.
    pub reading: bool,
    /// What's being typed into the shown toast's reply box, once it's open.
    pub reply: Option<TextLine>,
    /// The emoji row is out under the reply box.
    pub emoji_open: bool,
    pub emoji: crate::emoji::Emoji,
    pub prompt: Option<Prompt>,
    /// Prompts waiting their turn, or pushed aside by a quick OSD.
    prompts: VecDeque<Prompt>,
    pub battery: Option<Battery>,
    /// Battery ring arc, rebuilt only when the battery reading changes (as Nusa does).
    /// How far the record in the live notch has turned, in radians; it turns while music plays.
    pub disc: f32,
    net: Net,

    pub media: Option<MediaInfo>,
    pub art: Option<ID2D1BitmapBrush1>,
    pub art_key: u64,
    pub accent: D2D1_COLOR_F,
    pub lyrics: Option<Lyrics>,
    lyric_idx: Option<usize>,
    /// Where the live activities showed when the notch was last aimed.
    pub live_at: crate::together::Layout,
    /// Who is using the mic, the camera and screen capture, and the downloads arriving.
    pub capture: crate::capture::Capture,
    pub downloads: Vec<crate::downloads::Download>,
    /// The per-song lyric timing chips.
    pub nudge: crate::nudge::Nudge,
    /// The Media page split for the lyrics.
    pub sheet: crate::sheet::Sheet,
    pub title_layout: Option<(String, IDWriteTextLayout, f32)>,
    pub marquee: bool,
    pub clock: (String, String),

    pub pomodoro: Pomodoro,
    pub water: Water,
    pub todo: Todo,
    pub studio: crate::studio::Studio,
    /// The modules the bar shows, made only for the ones that are on.
    pub modules: crate::modules::Modules,
    pub shelf: Shelf,
    pub mascot: Mascot,
    pub ambient: crate::fx::Ambient,
    /// (yyyymmdd, minute of the day) as of the last tick.
    pub now: (u32, u32),
    /// The window has keyboard focus, for typing into the to-do form.
    pub focused: bool,
    /// Window that had the foreground before we took it, given back afterwards.
    prev_foreground: HWND,
    /// Something is being dragged over the notch.
    pub drag_over: bool,
    /// Shelf file waiting for `WM_SHELF_DRAG`.
    pub drag_out: Option<PathBuf>,

    media_tx: Sender<Cmd>,
    update_tx: Sender<update::Req>,
    /// Version already announced by a tray balloon, so each release is announced once.
    announced: String,
    /// Set when this run is the first after an update, for a notice once the intro finishes.
    updated: bool,
    pub dirty: bool,
    hidden: bool,
    /// A fullscreen app is in front.
    fullscreen: bool,
    /// Hidden with the shortcut or the tray menu.
    pub user_hidden: bool,
    pub reach: crate::reach::Reach,
    pub region: [i32; 16],
    /// Half-sun roundness: 1 for the half oval at rest, `SUN_DOME` for the open panel, 0 for
    /// notifications and reminders.
    pub round: Spring,
    /// 1 while the pointer rests on the notch but clicks pass through it (see-through look).
    pub see_through: Spring,
    taskbar_created: u32,
    pub addons: crate::addons::Addons,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Run `f` on the app unless it is already borrowed further up the stack (a message sent
/// synchronously from inside a handler); those fall through to `DefWindowProcW`.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

/// Window rectangle in pixels, the scale and the notch's spot in the window, where the settings
/// put the notch in the frame of `frame`.
fn placement(s: &Settings, frame: crate::edge::Edge) -> (i32, i32, i32, i32, f32, crate::edge::Spot) {
    crate::edge::placement(frame, crate::edge::spot_frac(frame, s.notch_edge, s.notch_x), s.extra_width())
}

pub fn run() -> Result<()> {
    let app = App::new()?;
    APP.with(|a| *a.borrow_mut() = Some(app));
    with_app(|a| a.register_hotkey());

    let mut msg = MSG::default();
    'outer: loop {
        unsafe {
            let pace = with_app(|a| a.pace()).unwrap_or(Pace::Idle);
            if pace != Pace::Idle {
                if pace == Pace::Ambient {
                    let wait = with_app(|a| a.ambient_wait()).unwrap_or(POLL_MS);
                    MsgWaitForMultipleObjectsEx(None, wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                }
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        break 'outer;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                with_app(|a| if pace == Pace::Full || a.last_frame.elapsed() >= AMBIENT { a.frame() } else { a.between_frames() });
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

            let mut settings = Settings::load();
            crate::draw::set_widen(settings.bar_width);
            crate::draw::set_taller(settings.bar_height);
            let (x, y, pw, ph, scale, spot) = placement(&settings, settings.notch_edge.base());
            let hwnd = CreateWindowExW(
                // Layered so that WS_EX_TRANSPARENT can make the resting notch click-through.
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE | WS_EX_LAYERED,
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
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;

            let gfx = Gfx::new(hwnd, pw as u32, ph as u32, scale, settings.font)?;
            let brush = gfx.dc.CreateSolidColorBrush(&rgba(0, 0, 0, 1.0), None)?;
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
            crate::capture::spawn();
            crate::downloads::spawn();
            banners::WANTED.store(settings.banners, std::sync::atomic::Ordering::Relaxed);
            notifications::spawn();
            crate::companion::start();
            network::watch();
            power::register(hwnd);
            tray::add(hwnd);
            shelf::register(hwnd);
            let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));

            SetTimer(Some(hwnd), T_TICK, 1000, None);
            SetTimer(Some(hwnd), T_IDLE, 5000, None);
            SetTimer(Some(hwnd), T_TRIM, 8000, None);
            SetTimer(Some(hwnd), T_INTRO, 300, None);

            let now = Instant::now();
            let page = settings.page.min(PAGES.len() - 1);
            let modules = crate::modules::Modules::new(&settings.modules, &settings.prefs);
            let (day, minute) = local_now();
            let mut app = Self {
                hwnd,
                gfx,
                brush,
                settings,
                start: now,
                last_frame: now,
                fps: (0, now),
                why: Vec::new(),
                w: Spring::new(SIZE_IDLE.0, preset::DEFAULT),
                h: Spring::new(SIZE_IDLE.1, preset::DEFAULT),
                intro: Spring::new(0.0, preset::INTRO),
                a_live: Spring::new(0.0, preset::CRITICAL),
                a_exp: Spring::new(0.0, preset::CRITICAL),
                a_osd: Spring::new(0.0, preset::CRITICAL),
                level: Spring::new(0.0, preset::FAST),
                page_t: Spring::new(1.0, preset::CRITICAL),
                tab_x: Spring::new(page as f32, preset::DEFAULT),
                tab_open: std::array::from_fn(|i| Spring::new(if i == page { 1.0 } else { 0.0 }, preset::DEFAULT)),
                hover: false,
                tracking: false,
                mover: Default::default(),
                hot: None,
                press: None,
                seek: None,
                seek_bar: (0.0, 0.0),
                canvas: Canvas::default(),
                page,
                page_dir: 1.0,
                wheel: 0,
                osd: None,
                osd_icon: "",
                osd_text: String::new(),
                osd_detail: String::new(),
                toast: None,
                toast_icon: None,
                history: History::default(),
                toasts: VecDeque::new(),
                bubble: Bubble::default(),
                reading: false,
                reply: None,
                emoji_open: false,
                emoji: crate::emoji::Emoji::load(),
                prompt: None,
                prompts: VecDeque::new(),
                battery: power::battery(),
                disc: 0.0,
                net: network::status(),
                media: None,
                art: None,
                art_key: 0,
                accent: rgba(255, 255, 255, 1.0),
                lyrics: None,
                lyric_idx: None,
                live_at: Default::default(),
                capture: Default::default(),
                downloads: Vec::new(),
                nudge: Default::default(),
                sheet: Default::default(),
                title_layout: None,
                marquee: false,
                clock: clock_strings(),
                pomodoro: Pomodoro::new(),
                water: Water::load(),
                todo: Todo::load(),
                studio: Default::default(),
                modules,
                shelf: Shelf::load(),
                mascot: Mascot::default(),
                ambient: Default::default(),
                now: (day, minute),
                focused: false,
                prev_foreground: HWND::default(),
                drag_over: false,
                drag_out: None,
                media_tx,
                update_tx,
                announced: String::new(),
                updated,
                dirty: true,
                hidden: false,
                fullscreen: false,
                user_hidden: false,
                reach: Default::default(),
                region: [0; 16],
                round: Spring::new(1.0, preset::DEFAULT),
                see_through: Spring::new(0.0, preset::FAST),
                taskbar_created,
                addons: crate::addons::Addons::new(),
            };
            for id in app.settings.addons.clone() {
                if let Some(i) = app.addons.find(&id) {
                    app.addons.set_on(i, true);
                }
            }
            app.water.roll(day);
            app.todo.roll(day);
            app.mover.settle_at(app.settings.notch_edge);
            app.mover.spot = spot;
            app.load_history();
            app.retarget();
            app.update_region();
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(app)
        }
    }

    fn springs(&mut self) -> [&mut Spring; 28] {
        let [float, wrap] = self.mover.springs();
        let [bl, bt, bw, bh, ba] = self.bubble.springs();
        let [lit, aside, cue] = self.reach.springs();
        let [o0, o1, o2, o3, o4, o5, o6] = &mut self.tab_open;
        [
            &mut self.round,
            &mut self.see_through,
            &mut self.w,
            &mut self.h,
            &mut self.intro,
            &mut self.a_live,
            &mut self.a_exp,
            &mut self.a_osd,
            &mut self.level,
            &mut self.page_t,
            &mut self.tab_x,
            o0,
            o1,
            o2,
            o3,
            o4,
            o5,
            o6,
            bl,
            bt,
            bw,
            bh,
            ba,
            lit,
            aside,
            cue,
            float,
            wrap,
        ]
    }

    /// The collapsed notch shows a live activity: something playing, a focus round, a call, a
    /// recording or a download.
    pub fn live(&self) -> bool {
        !self.settings.minimal && !self.activities().is_empty()
    }

    /// Whether the live notch shows the sung line instead of the clock and the record: the
    /// lyrics view is on and this song has synced lyrics.
    pub fn lyric_pill(&self) -> bool {
        self.settings.lyrics_view && self.music_leads() && self.lyrics.as_ref().is_some_and(|l| !l.lines.is_empty())
    }

    fn playing(&self) -> bool {
        self.media.as_ref().is_some_and(|m| m.playing)
    }

    /// Stay expanded whatever the pointer does: typing into the form, a drag over the notch, or
    /// dragging the progress bar.
    fn keep_open(&self) -> bool {
        // A seek only counts while it still holds the capture: one whose button-up never came
        // (capture taken away mid-drag) mustn't pin the panel open.
        ((self.todo.form.is_some() || self.studio.field.is_some()) && self.focused) || self.drag_over || (self.seek.is_some() && self.capturing())
    }

    fn capturing(&self) -> bool {
        let held = unsafe { GetCapture() };
        held == self.hwnd
    }

    pub fn retarget(&mut self) {
        // A notification in the bubble leaves the notch as it was, and the notch doesn't open
        // under the pointer while it's there.
        let beside = self.toast_in_bubble();
        let (osd, hover) = if beside { (None, false) } else { (self.osd, self.hover) };
        let sun = self.sun_size(osd, hover, self.live());
        let dome = self.shape() == crate::shape::Shape::Sun && osd.is_none() && hover;
        self.round.set(if sun.is_some() { 1.0 } else if dome { crate::shape::SUN_DOME } else { 0.0 });
        let (w, h) = sun.unwrap_or_else(|| match osd {
            Some(Osd::Toast) => self.toast_size(),
            Some(Osd::Prompt) => SIZE_PROMPT,
            Some(_) => SIZE_OSD,
            // A drag swells the panel a little, so it reads as ready to take the file.
            None if hover && self.drag_over => (self.expanded_w() * 1.018, SIZE_EXPANDED.1 * 1.035),
            None if hover => (self.expanded_w(), SIZE_EXPANDED.1),
            None if self.live() => self.live_size(),
            None if self.mascot_shown() => mascot::SIZE,
            // The resting bar is as big as the live notch; minimal mode, or a bar with nothing
            // turned on, keeps the small pill.
            None if !self.settings.minimal => self.bar_size(false).unwrap_or(SIZE_IDLE),
            None => SIZE_IDLE,
        });
        self.w.set(w);
        self.h.set(h);
        let osd = osd.is_some();
        self.a_osd.set(osd as u8 as f32);
        self.a_exp.set((!osd && hover) as u8 as f32);
        self.a_live.set((!osd && !hover && self.live()) as u8 as f32);
        self.live_at = self.layout();
        self.aim_bubble();
    }

    /// The bar's size for what it is set to show, just wide enough to hold it, or `None` when it
    /// shows nothing. `music` is whether the record can be on it.
    pub fn bar_size(&self, music: bool) -> Option<(f32, f32)> {
        let parts = self.bar_parts(music);
        let (first, last) = (parts.first()?.0, parts.last()?.0);
        let pad = |p| if p == crate::draw::BarPart::Record { crate::draw::RECORD_PAD } else { crate::draw::BAR_PAD };
        let inner: f32 = parts.iter().map(|p| p.1).sum::<f32>() + crate::draw::BAR_GAP * (parts.len() - 1) as f32;
        let spare = crate::draw::widen().max(0.0);
        Some(((pad(first) + inner + pad(last)).max(crate::draw::BAR_MIN_W) + spare, crate::draw::bar_h()))
    }

    /// The open panel's width: wider while the Media page is split for the lyrics.
    fn expanded_w(&self) -> f32 {
        crate::draw::panel_w() + if self.lyrics_split() { crate::sheet::EXTRA } else { 0.0 }
    }

    /// The menu's width slider moved: the notch follows at once, springing to its new size.
    pub fn set_bar_width(&mut self, w: i32) {
        let w = crate::settings::tidy_width(w);
        if w == self.settings.bar_width {
            return;
        }
        self.settings.bar_width = w;
        self.settings.save();
        crate::draw::set_widen(w);
        // The lyrics column's lines were laid out for the old width.
        self.sheet.relayout();
        self.retarget();
        self.dirty = true;
    }


    /// Switch every bit of text to `font` straight away.
    fn set_font(&mut self, font: crate::gfx::Font) {
        self.settings.font = font;
        self.settings.save();
        if let Err(e) = self.gfx.set_font(font) {
            log(format!("font change failed: {e}"));
        }
        // Widths and laid-out lines were measured in the old font.
        self.canvas.forget_widths();
        self.title_layout = None;
        self.sheet.relayout();
        self.retarget();
        self.dirty = true;
    }

    fn animating(&mut self) -> bool {
        self.pace() == Pace::Full
    }

    fn pace(&mut self) -> Pace {
        if self.hidden {
            return Pace::Idle;
        }
        if self.full_reason().is_some() { Pace::Full } else { Pace::Ambient }
    }

    /// What needs every frame right now, if anything; the fps line counts frames by it.
    fn full_reason(&mut self) -> Option<&'static str> {
        let shows_media = self.a_live.target > 0.0 || self.a_exp.target > 0.0;
        let why = [
            (CONTINUOUS, "continuous"),
            (self.dirty, "dirty"),
            (self.history.animating(), "history"),
            (self.bubble.ringing(), "bell"),
            (self.nudge.animating(), "nudge"),
            (self.sheet.animating(), "sheet"),
            (self.mascot.moving(), "mascot"),
            (self.ambient.moving(), "glow"),
            (self.shelf.moving(), "shelf"),
            (self.todo.moving(), "todo"),
            (self.playing() && shows_media, "music"),
            (self.marquee && self.hover, "marquee"),
        ];
        if let Some(&(_, w)) = why.iter().find(|w| w.0) {
            return Some(w);
        }
        self.springs().iter().any(|s| !s.settled()).then_some("springs")
    }

    /// How long to wait for a message before the next ambient frame or pointer check.
    fn ambient_wait(&self) -> u32 {
        let left = AMBIENT.saturating_sub(self.last_frame.elapsed()).as_millis() as u32;
        left.min(POLL_MS)
    }

    /// Between ambient frames: what the pointer is doing, and whether that starts something
    /// moving (the next turn of the loop then draws at once).
    fn between_frames(&mut self) {
        self.reach_poll();
        self.aim_mascot();
        self.aim_ambient();
        self.aim_nudge();
        self.aim_sheet();
    }

    fn frame(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32();
        self.last_frame = now;
        if self.playing() {
            // A turn every three seconds.
            self.disc = (self.disc + dt.min(0.1) * std::f32::consts::TAU / 3.0) % std::f32::consts::TAU;
        }
        self.fps.0 += 1;
        let why = self.full_reason().unwrap_or("ambient");
        match self.why.iter_mut().find(|w| w.0 == why) {
            Some(w) => w.1 += 1,
            None => self.why.push((why, 1)),
        }
        if now - self.fps.1 >= std::time::Duration::from_secs(5) {
            let why: Vec<String> = self.why.drain(..).map(|(w, n)| format!("{w} {n}")).collect();
            log(format!("fps {:.1} ({}){}", self.fps.0 as f32 / (now - self.fps.1).as_secs_f32(), why.join(", "), self.reach.take_stats()));
            self.fps = (0, now);
        }
        self.reach_poll();
        self.aim_mascot();
        self.aim_ambient();
        self.aim_nudge();
        self.aim_sheet();
        let (n, step) = substeps(dt);
        for _ in 0..n {
            for s in self.springs() {
                s.step(step);
            }
            self.mascot.step(step);
            self.ambient.step(step);
            self.nudge.step(step);
            self.sheet.step(step);
        }
        self.bubble.settle();
        self.update_region();
        if let Err(e) = self.draw() {
            log(format!("present failed ({e}); recreating device"));
            self.recreate_device();
        }
        self.dirty = false;
    }

    fn recreate_device(&mut self) {
        let (w, h, scale) = (self.gfx.width, self.gfx.height, self.gfx.scale);
        match Gfx::new(self.hwnd, w, h, scale, self.settings.font) {
            Ok(g) => {
                self.gfx = g;
                if let Ok(b) = unsafe { self.gfx.dc.CreateSolidColorBrush(&rgba(0, 0, 0, 1.0), None) } {
                    self.brush = b;
                }
                self.title_layout = None;
                self.canvas.forget_widths();
                self.art_key = 0;
                self.load_art();
                self.on_shelf_thumbs();
            }
            Err(e) => log(format!("device recreate failed: {e}")),
        }
    }

    /// The outline in window pixels, with the top corners pushed above the window.
    fn update_region(&mut self) {
        let o = self.body_outline();
        let bubble = self.bubble_region(&o, self.gfx.scale);
        self.region = self.shape_region(self.hwnd, &o, self.gfx.scale, bubble);
    }

    pub fn place(&mut self) {
        let (x, y, w, h, scale, spot) = placement(&self.settings, self.edge());
        self.mover.spot = spot;
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
        }
        if let Err(e) = self.gfx.resize(w as u32, h as u32, scale) {
            log(format!("resize: {e}"));
            self.recreate_device();
        }
        self.region = [0; 16];
        self.update_region();
        self.dirty = true;
    }

    /// Pointer position in window DIPs, and whether it's over the pill or the bubble.
    /// In the content frame (see `edge.rs`).
    pub fn cursor(&self) -> Option<(f32, f32, bool)> {
        let (wx, wy) = self.cursor_window()?;
        let (ex, ey) = self.edge().to_frame(wx, wy);
        let (x, y) = self.to_content(wx, wy);
        // An island's gap from the screen's edge, in line with it, counts as on it: that's where
        // the pointer is pushed to open it.
        let o = self.body_outline();
        let gap = self.settings.notch_edge.island() && ey < o.y && ex >= o.x && ex <= o.x + o.w;
        Some((x, y, o.contains(ex, ey) || gap || self.on_bubble(x, y)))
    }

    /// Pointer position in window DIPs.
    pub fn cursor_window(&self) -> Option<(f32, f32)> {
        let mut pt = POINT::default();
        let mut wr = RECT::default();
        unsafe {
            GetCursorPos(&mut pt).ok()?;
            GetWindowRect(self.hwnd, &mut wr).ok()?;
        }
        let s = self.gfx.scale;
        Some(((pt.x - wr.left) as f32 / s, (pt.y - wr.top) as f32 / s))
    }

    fn show_osd(&mut self, kind: Osd, icon: &'static str, text: impl Into<String>, detail: impl Into<String>) {
        // A quick OSD pushes a reminder aside rather than losing it.
        if kind != Osd::Prompt
            && let Some(p) = self.prompt.take()
        {
            self.prompts.push_front(p);
        }
        self.osd = Some(kind);
        self.osd_icon = icon;
        self.osd_text = text.into();
        self.osd_detail = detail.into();
        let ms = match kind {
            Osd::Prompt if self.prompt.as_ref().is_some_and(|p| !p.actions.is_empty()) => PROMPT_MS,
            Osd::Prompt => NOTICE_MS,
            Osd::Toast if self.toast.as_ref().is_some_and(Self::toast_row) => TOAST_BUTTONS_MS,
            Osd::Toast | Osd::Update => TOAST_MS,
            Osd::Battery | Osd::Network | Osd::Bluetooth => STATUS_MS,
            _ => OSD_MS,
        };
        if !(kind == Osd::Toast && self.toast_sticky()) {
            unsafe {
                SetTimer(Some(self.hwnd), T_OSD_HIDE, ms, None);
            }
        }
        self.retarget();
    }

    /// Show a reminder now, or after the one already on screen.
    pub fn show_prompt(&mut self, p: Prompt) {
        if self.osd == Some(Osd::Prompt) {
            self.prompts.push_back(p);
            return;
        }
        self.prompt = Some(p);
        self.show_osd(Osd::Prompt, "", "", "");
    }

    fn hide_osd(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), T_OSD_HIDE);
        }
        self.osd = None;
        self.toast = None;
        self.toast_icon = None;
        self.emoji_open = false;
        if self.reply.take().is_some() {
            self.release_focus();
        }
        self.prompt = None;
        // Under the bell, only an alarm or call goes ahead without being asked for.
        let next = self.toasts.front().is_some_and(|t| !self.bell_waits() || t.sticky);
        if next {
            return self.next_toast();
        }
        if self.toasts.is_empty() {
            self.reading = false;
        }
        match self.prompts.pop_front() {
            Some(p) => self.show_prompt(p),
            None => self.retarget(),
        }
    }

    fn show_level(&mut self, kind: Osd, icon: &'static str, level: f32) {
        self.level.set(level);
        self.show_osd(kind, icon, format!("{}", (level * 100.0).round() as u32), "");
    }

    fn on_power_status(&mut self) {
        let now = power::battery();
        if self.settings.bar_percent && now.map(|b| b.percent) != self.battery.map(|b| b.percent) {
            self.dirty = true;
        }
        let (Some(prev), Some(cur)) = (self.battery, now) else {
            self.battery = now;
            self.retarget();
            return;
        };
        self.battery = now;
        self.retarget();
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
        // Opened or cleared elsewhere: it no longer needs showing, unless a reply is being typed.
        let gone: Vec<u32> = notifications::GONE.lock().unwrap().drain(..).collect();
        self.toasts.retain(|t| !gone.contains(&t.id));
        for &id in &gone {
            self.dirty |= self.history.remove(id).is_some();
        }
        if self.osd == Some(Osd::Toast) && self.reply.is_none() && self.toast.as_ref().is_some_and(|t| gone.contains(&t.id)) {
            self.hide_osd();
        }
        // Everything that arrives goes on the notifications page, shown or not.
        let held: Vec<Toast> = notifications::HELD.lock().unwrap().drain(..).collect();
        let fresh: Vec<Toast> = notifications::QUEUE.lock().unwrap().drain(..).collect();
        for t in held.into_iter().chain(fresh.iter().cloned()) {
            self.remember(t, None);
        }
        let arrived = !fresh.is_empty();
        self.toasts.extend(fresh);
        if self.bell_waits() {
            // They wait under the bell, except an alarm or call, which goes first.
            if let Some(i) = self.toasts.iter().position(|t| t.sticky) {
                let t = self.toasts.remove(i).unwrap();
                self.toasts.push_front(t);
                if self.osd != Some(Osd::Toast) {
                    return self.next_toast();
                }
            }
            if arrived {
                self.bubble.ring();
            }
            return self.retarget();
        }
        if self.osd != Some(Osd::Toast) {
            self.next_toast();
        }
    }

    /// The paired phone paired, connected, went away or ran low.
    fn on_phone(&mut self) {
        use crate::companion::Event;
        let events: Vec<Event> = crate::companion::EVENTS.lock().unwrap().drain(..).collect();
        for e in events {
            let (name, detail) = match e {
                Event::Paired(name) => {
                    crate::companion::pairing::paired(&name);
                    (name, "Paired".to_string())
                }
                Event::Connected { name, battery: Some((level, _)) } => (name, format!("{level}%")),
                Event::Connected { name, battery: None } => (name, "Connected".to_string()),
                Event::Disconnected(name) => (name, "Disconnected".to_string()),
                Event::LowBattery { name, level } => (name, format!("{level}% left")),
            };
            self.show_osd(Osd::Bluetooth, "\u{E8EA}", name, detail);
        }
    }

    /// The shown toast is an alarm, reminder or call, which waits to be acted on.
    fn toast_sticky(&self) -> bool {
        self.toast.as_ref().is_some_and(|t| t.sticky)
    }

    /// Tell the notifications thread whether Windows' banners should be off: the switch is on
    /// and Brim is on screen to show notifications instead.
    pub fn sync_banners(&self) {
        banners::WANTED.store(self.settings.banners && !self.user_hidden, std::sync::atomic::Ordering::Relaxed);
        crate::notifications::wake();
    }

    /// Show the oldest waiting notification; each gets its turn.
    fn next_toast(&mut self) {
        let Some(t) = self.toasts.pop_front() else { return };
        let listed = self.history.entries.iter().find(|e| e.toast.id == t.id).and_then(|e| e.icon.clone());
        self.toast_icon = listed.or_else(|| self.toast_brush(&t));
        let app = t.app.clone();
        self.toast = Some(t);
        self.show_osd(Osd::Toast, "\u{EA8F}", app, "");
    }

    /// A brush for the notification's icon, if it has one.
    pub fn toast_brush(&self, t: &Toast) -> Option<ID2D1BitmapBrush1> {
        let bmp = self.gfx.bitmap(t.icon.as_ref()?, notifications::ICON_PX, notifications::ICON_PX).ok()?;
        let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
        };
        unsafe { self.gfx.dc.CreateBitmapBrush(&bmp, Some(&props), None).ok() }
    }

    pub fn toast_size(&self) -> (f32, f32) {
        let row = self.toast.as_ref().is_some_and(Self::toast_row);
        let emoji = self.reply.is_some() && self.emoji_open;
        (SIZE_TOAST.0, SIZE_TOAST.1 + if row { TOAST_BUTTONS_H } else { 0.0 } + if emoji { TOAST_EMOJI_H } else { 0.0 })
    }

    /// Show or hide the emoji row; the notification grows down to hold it.
    fn toggle_emoji(&mut self) {
        self.emoji_open = !self.emoji_open;
        self.request_focus();
        self.retarget();
    }

    /// Put the emoji at this place in the row into the reply at the caret.
    fn pick_emoji(&mut self, i: u8) {
        let Some(e) = self.emoji.row().get(i as usize).map(|e| e.to_string()) else { return };
        if let Some(r) = self.reply.as_mut() {
            r.paste(&e);
        }
        self.emoji.picked(&e);
        self.emoji.save();
        self.request_focus();
        self.dirty = true;
    }

    /// Bring a notification on the notifications page back up with its reply box open, so it
    /// can be answered from there. Whatever was showing waits its turn.
    pub fn reply_from_history(&mut self, id: u32) {
        let Some(e) = self.history.entries.iter().find(|e| e.toast.id == id) else { return };
        let (t, icon) = (e.toast.clone(), e.icon.clone());
        if t.reply.is_none() {
            return;
        }
        if self.osd == Some(Osd::Toast)
            && let Some(shown) = self.toast.take()
        {
            self.toasts.push_front(shown);
        }
        self.reply = None;
        self.emoji_open = false;
        self.toast_icon = icon;
        let app = t.app.clone();
        self.toast = Some(t);
        self.show_osd(Osd::Toast, "\u{EA8F}", app, "");
        self.open_reply();
    }

    /// The toast has a row under its text: buttons, or a reply box.
    fn toast_row(t: &Toast) -> bool {
        !t.buttons.is_empty() || t.reply.is_some()
    }

    /// Open the shown toast's reply box and take the keyboard for it.
    fn open_reply(&mut self) {
        if self.toast.as_ref().is_some_and(|t| t.reply.is_some()) {
            self.reply = Some(TextLine::new(String::new(), MAX_REPLY));
            self.request_focus();
            self.dirty = true;
        }
    }

    /// Send what's typed to the app, then move on to the next notification. Nothing is sent
    /// while the box is blank.
    fn send_reply(&mut self) {
        let text = self.reply.as_ref().map(|r| r.text.trim().to_string()).unwrap_or_default();
        if text.is_empty() {
            return;
        }
        if let Some(t) = &self.toast
            && let Some(r) = &t.reply
        {
            notifications::activate(t, r.send.clone(), t.user_input(Some(&text)));
            self.history.remove(t.id);
        }
        self.hide_osd();
    }

    /// Close the reply box and give the keyboard back, leaving the toast up.
    fn cancel_reply(&mut self) {
        if self.reply.take().is_some() {
            self.emoji_open = false;
            self.retarget();
            self.release_focus();
            self.dirty = true;
        }
    }

    /// WM_CHAR while the reply box has the keyboard.
    fn reply_char(&mut self, ch: u16) {
        if let Some(r) = self.reply.as_mut() {
            r.char(ch);
        }
    }

    /// WM_KEYDOWN while the reply box has the keyboard. True if handled.
    fn reply_key(&mut self, vk: u16) -> bool {
        let vk = VIRTUAL_KEY(vk);
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        // AltGr arrives as Ctrl+Alt and types characters of its own.
        let ctrl = down(VK_CONTROL) && !down(VK_MENU);
        match vk {
            VK_ESCAPE => self.cancel_reply(),
            VK_RETURN => self.send_reply(),
            _ if (ctrl && vk == VK_V) || (down(VK_SHIFT) && vk == VK_INSERT) => {
                if let Some(text) = clipboard_text(self.hwnd)
                    && let Some(r) = self.reply.as_mut()
                {
                    r.paste(&text);
                }
            }
            _ => return self.reply.as_mut().is_some_and(|r| r.key(vk, ctrl)),
        }
        true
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
            T_MOVE => self.move_tick(),
            T_IDLE => {
                let mut lii = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
                let idle = unsafe {
                    let _ = GetLastInputInfo(&mut lii);
                    GetTickCount().wrapping_sub(lii.dwTime)
                };
                if self.hover && idle > AUTO_COLLAPSE_MS && !self.keep_open() {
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
                // A reminder or notification waits while the pointer is on it, and a reply while
                // it's being typed.
                let typing = self.reply.is_some() && self.focused;
                if matches!(self.osd, Some(Osd::Prompt | Osd::Toast)) && (typing || self.cursor().is_some_and(|c| c.2)) {
                    unsafe { SetTimer(hwnd, T_OSD_HIDE, 2000, None) };
                    return;
                }
                self.hide_osd();
            }
            T_NETWORK => {
                unsafe {
                    let _ = KillTimer(hwnd, T_NETWORK);
                }
                self.on_network();
            }
            T_COLLAPSE => {
                // Opened from the tray: wait a little for the pointer to come.
                if self.studio_held() {
                    unsafe { SetTimer(hwnd, T_COLLAPSE, 500, None) };
                    return;
                }
                if self.keep_open() {
                    unsafe {
                        let _ = KillTimer(hwnd, T_COLLAPSE);
                    }
                    return;
                }
                // Still over the pill (a drop, or the end of a captured drag): check again shortly
                // rather than trusting that a move will arrive before the pointer leaves.
                if self.cursor().is_some_and(|c| c.2) {
                    self.tracking = false;
                    unsafe { SetTimer(hwnd, T_COLLAPSE, 500, None) };
                    return;
                }
                // Still where the lyrics button was clicked, though the panel narrowed away from
                // under it: stay open until the pointer moves.
                let at = self.cursor().map(|c| (c.0, c.1));
                if at.is_some() && at == self.sheet.held {
                    unsafe { SetTimer(hwnd, T_COLLAPSE, 500, None) };
                    return;
                }
                self.sheet.held = None;
                unsafe {
                    let _ = KillTimer(hwnd, T_COLLAPSE);
                }
                self.hover = false;
                self.hot = None;
                self.press = None;
                self.seek = None;
                self.retarget();
            }
            T_MENU => {
                if self.animating() {
                    self.frame();
                }
            }
            T_BLINK => {
                if self.focused {
                    self.dirty = true;
                } else {
                    unsafe {
                        let _ = KillTimer(hwnd, T_BLINK);
                    }
                }
            }
            _ => {}
        }
    }

    /// 1 s heartbeat: clock, lyric line, timers and reminders.
    fn tick(&mut self) {
        self.save_history();
        let clock = clock_strings();
        if clock != self.clock {
            self.clock = clock;
            self.dirty = true;
            // The bar fits the time snugly, so it follows it from 9:59 to 10:00.
            self.retarget();
        }
        let idx = match (&self.media, &self.lyrics) {
            (Some(m), Some(l)) => l.line_at(m.position_now()),
            _ => None,
        };
        if idx != self.lyric_idx {
            self.lyric_idx = idx;
            self.dirty = true;
        }
        if let Some(ended) = self.pomodoro.poll() {
            self.on_phase_end(ended);
        }
        self.follow_live();
        let now = local_now();
        if now != self.now {
            self.now = now;
            self.on_minute(now.0, now.1);
        }
        // Modules cost nothing while hidden, and redraw only when what they show changes.
        if !self.hidden && self.modules.poll() {
            self.dirty = true;
            self.retarget();
        }
    }

    /// Back to the top of the topmost band, but only when another app's visible window has got
    /// above it: asking is a cheap read, while moving the window wakes the window manager every
    /// time. Called on the WinEvents for a new foreground window or a topmost one being shown,
    /// rather than polled.
    fn stay_on_top(&self) {
        if self.hidden {
            return;
        }
        unsafe {
            let me = GetCurrentProcessId();
            let mut above = GetWindow(self.hwnd, GW_HWNDPREV).ok();
            while let Some(w) = above {
                let mut pid = 0;
                GetWindowThreadProcessId(w, Some(&mut pid));
                if pid != me && IsWindowVisible(w).as_bool() {
                    let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    return;
                }
                above = GetWindow(w, GW_HWNDPREV).ok();
            }
        }
    }

    /// Once a minute: roll the day over and fire any reminders that are due.
    fn on_minute(&mut self, day: u32, minute: u32) {
        self.water.roll(day);
        self.todo.roll(day);
        if self.water.due(minute) {
            chime::play(Chime::Water);
            self.show_prompt(Prompt {
                icon: Icon::Drop,
                tint: water::BLUE,
                title: "Time for a sip".into(),
                body: format!("About {} ml keeps you on track", self.water.sip()),
                actions: vec![("Later", Action::Snooze), ("Drank", Action::Drank)],
                thumb: None,
            });
        }
        while let Some((id, title)) = self.todo.due(minute) {
            chime::play(Chime::Task);
            self.show_prompt(Prompt {
                icon: Icon::Glyph("\u{E823}"),
                tint: GREEN,
                title: "Task time".into(),
                body: title,
                actions: vec![("Later", Action::TaskLater(id)), ("Start", Action::TaskStart(id))],
                thumb: None,
            });
        }
    }

    fn on_phase_end(&mut self, ended: pomodoro::Mode) {
        let next = self.pomodoro.mode;
        let mins = (next.secs() / 60.0).round() as u32;
        let (chime, glyph, title, body) = match ended {
            pomodoro::Mode::Focus => {
                (Chime::Rest, "\u{E708}", "Round done, take a breather".to_string(), format!("{} · {mins} min", next.label()))
            }
            _ => (Chime::Focus, "\u{E916}", "Break's over".to_string(), format!("Back to focus · {mins} min")),
        };
        chime::play(chime);
        self.mascot.cheer();
        self.show_prompt(Prompt { icon: Icon::Glyph(glyph), tint: next.color(), title, body, actions: Vec::new(), thumb: None });
        self.retarget();
    }

    fn on_media(&mut self) {
        let media = SHARED.lock().unwrap().media.clone();
        let new_track = media.as_ref().map(|m| m.key) != self.media.as_ref().map(|m| m.key);
        self.media = media;
        if new_track {
            self.lyrics = None;
            self.lyric_idx = None;
            self.title_layout = None;
            self.seek = None;
        }
        self.retarget();
    }

    fn on_lyrics(&mut self) {
        let lyrics = SHARED.lock().unwrap().lyrics.clone();
        if lyrics.as_ref().map(|l| l.key) == self.media.as_ref().map(|m| m.key) {
            self.lyrics = lyrics;
            self.dirty = true;
            // The live notch widens for the sung line when the lyrics view is on.
            self.retarget();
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
        self.fullscreen = unsafe { foreground_is_fullscreen(self.hwnd) };
        self.apply_visibility();
    }

    pub fn apply_visibility(&mut self) {
        let hide = self.fullscreen || self.user_hidden;
        if hide != self.hidden {
            self.hidden = hide;
            unsafe {
                let _ = ShowWindow(self.hwnd, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE });
            }
            // Other topmost windows may have come up while it was hidden.
            self.stay_on_top();
            self.dirty = true;
        }
    }

    /// The pointer has come to the resting notch (or clicked it, with open on click): open it.
    pub fn open_from_rest(&mut self) {
        unsafe {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            self.tracking = TrackMouseEvent(&mut tme).is_ok();
            let _ = KillTimer(Some(self.hwnd), T_COLLAPSE);
        }
        self.hover = true;
        self.retarget();
    }

    /// Switch the expanded panel to page `i`, sliding it in from the side its tab is on.
    pub fn set_page(&mut self, i: usize) {
        let n = PAGES.len();
        let i = i % n;
        if i == self.page {
            return;
        }
        self.page_dir = if i > self.page { 1.0 } else { -1.0 };
        self.release_focus();
        self.page = i;
        self.page_t.x = 0.0;
        self.page_t.v = 0.0;
        self.page_t.set(1.0);
        self.tab_x.set(i as f32);
        for (k, open) in self.tab_open.iter_mut().enumerate() {
            open.set(if k == i { 1.0 } else { 0.0 });
        }
        self.hot = None;
        self.settings.page = i;
        self.settings.save();
        self.dirty = true;
    }

    pub fn show_page(&mut self, page: Page) {
        if let Some(i) = PAGES.iter().position(|p| *p == page) {
            self.set_page(i);
        }
    }

    /// Take keyboard focus (for the to-do form). The window is `WS_EX_NOACTIVATE`, so clicks
    /// never activate it; this is the only way it gets focus.
    pub fn request_focus(&mut self) {
        if self.focused {
            return;
        }
        unsafe {
            let fg = GetForegroundWindow();
            if fg != self.hwnd {
                self.prev_foreground = fg;
            }
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(Some(self.hwnd));
            SetTimer(Some(self.hwnd), T_BLINK, 265, None);
        }
        self.focused = true;
    }

    /// Give keyboard focus back to whatever had it before `request_focus`.
    pub fn release_focus(&mut self) {
        if !self.focused {
            return;
        }
        self.focused = false;
        let prev = std::mem::take(&mut self.prev_foreground);
        unsafe {
            if !prev.is_invalid() && IsWindow(Some(prev)).as_bool() {
                let _ = SetForegroundWindow(prev);
            }
        }
        // The WM_ACTIVATE that would arm the collapse arrives while the app is borrowed and is
        // lost, and the pointer may be far away by now (it left while the form was typed into).
        self.collapse_check();
    }

    /// `left`: the left button is down (MK_LBUTTON).
    /// The pointer moved to (wx, wy), window DIPs.
    fn mouse_move(&mut self, wx: f32, wy: f32, left: bool) {
        let (x, y) = self.to_content(wx, wy);
        // The pointer got here, so the tray's wait for it is over.
        self.studio.held = None;
        if !left && (self.seek.is_some() || self.press.is_some()) {
            // The button came up somewhere this window never heard about (capture taken away, a
            // secure desktop): drop the gesture rather than seek or drag with no button held.
            self.seek = None;
            self.press = None;
            self.dirty = true;
        }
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
        if left && self.move_drag(wx, wy) {
            return;
        }
        // On the bubble the notch stays as it is, and with open on click only a click opens it.
        // In move mode it stays closed.
        let hover = !self.mover.on && !self.on_bubble(x, y) && (self.hover || self.settings.open_on == crate::settings::OpenOn::Hover);
        if hover != self.hover {
            self.hover = hover;
            self.retarget();
        }
        if self.seek.is_some() {
            self.seek = Some(self.seek_fraction(x));
            self.dirty = true;
            return;
        }
        if let Some((Hit::Shelf(h), x0, y0)) = self.press
            && ((x - x0).powi(2) + (y - y0).powi(2)).sqrt() > DRAG_START
        {
            self.press = None;
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Some(path) = self.shelf_drag_begin(h) {
                self.drag_out = Some(path);
                unsafe {
                    let _ = PostMessageW(Some(self.hwnd), WM_SHELF_DRAG, WPARAM(0), LPARAM(0));
                }
            }
            return;
        }
        let hot = self.hit_at(x, y);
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

    fn seek_fraction(&self, x: f32) -> f32 {
        let (left, width) = self.seek_bar;
        if width <= 0.0 { 0.0 } else { ((x - left) / width).clamp(0.0, 1.0) }
    }

    fn button_down(&mut self, wx: f32, wy: f32) {
        let (x, y) = self.to_content(wx, wy);
        // A seek whose button-up was lost must not swallow this click.
        self.seek = None;
        if self.mover.on {
            self.press = None;
            self.move_press(wx, wy, true);
            return;
        }
        if !self.hover && self.reach.armed() {
            self.press = None;
            return self.open_from_rest();
        }
        let hit = self.hit_at(x, y);
        // A triple click on an empty spot of the open panel, held, starts move mode.
        if self.move_press(wx, wy, hit.is_none() && self.hover) {
            self.press = None;
            return;
        }
        let Some(h) = hit else {
            self.press = None;
            return;
        };
        unsafe {
            SetCapture(self.hwnd);
        }
        if h == Hit::Seek {
            self.seek = Some(self.seek_fraction(x));
            self.dirty = true;
        } else {
            self.press = Some((h, x, y));
        }
    }

    /// Play the track from `secs`; the shown position moves at once.
    fn seek_to(&mut self, secs: f32) {
        if let Some(m) = self.media.as_mut() {
            m.position = secs;
            m.sampled = Instant::now();
            let _ = self.media_tx.send(Cmd::Seek(secs));
        }
        self.dirty = true;
    }

    fn button_up(&mut self, wx: f32, wy: f32) {
        let (x, y) = self.to_content(wx, wy);
        let had_capture = self.capturing();
        if had_capture {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        if self.move_release() {
            return;
        }
        if let Some(f) = self.seek.take() {
            if let Some(d) = self.media.as_ref().map(|m| m.duration) {
                self.seek_to(f * d);
            }
            self.dirty = true;
            self.collapse_check();
            return;
        }
        if self.osd == Some(Osd::Update) {
            self.press = None;
            self.install_update();
            return;
        }
        if self.osd == Some(Osd::Toast) {
            self.press = None;
            // In the bubble, only a click on it counts.
            if self.toast_in_bubble() && !self.on_bubble(x, y) {
                return;
            }
            // The reply box and its buttons keep the toast up; while it's open, only Send and
            // the close button end it, so a stray click can't lose what's typed.
            let hit = self.hit_at(x, y);
            match hit {
                Some(Hit::ToastReply) => return self.open_reply(),
                Some(Hit::ToastSend) => return self.send_reply(),
                Some(Hit::ToastEmoji) => return self.toggle_emoji(),
                Some(Hit::ToastEmojiPick(i)) => return self.pick_emoji(i),
                _ if self.reply.is_some() && hit != Some(Hit::ToastClose) => {
                    let font = &self.gfx.fonts.body;
                    let dx = self.toast_offset().0;
                    let caret = self.reply.as_ref().map(|r| self.text_caret_at(r, crate::draw::reply_text_left(), font, x - dx));
                    if let (Some(r), Some(c)) = (self.reply.as_mut(), caret)
                        && hit == Some(Hit::ToastField)
                    {
                        r.caret = c;
                        r.touch();
                    }
                    self.request_focus();
                    self.dirty = true;
                    return;
                }
                _ => {}
            }
            // A click opens it the way Windows would, a button does what it says, and the close
            // button only puts it away. Each also moves on to the next.
            self.hover = false;
            self.reach_block();
            if let Some(t) = self.toast.take() {
                // Buttons carry the inputs' values, as in Windows; the toast itself doesn't.
                let act = match hit {
                    Some(Hit::ToastButton(i)) => t.buttons.get(i as usize).map(|b| (b.1.clone(), t.user_input(None))),
                    Some(Hit::ToastClose) => None,
                    _ => Some((t.launch.clone(), Vec::new())),
                };
                if hit == Some(Hit::ToastClose) && crate::companion::is_phone(t.id) {
                    crate::companion::dismiss(t.id);
                }
                if let Some((act, input)) = act {
                    notifications::activate(&t, act, input);
                    // Acted on, so done with, as Windows treats a clicked banner.
                    self.history.remove(t.id);
                }
            }
            self.hide_osd();
            return;
        }
        let Some((h, _, _)) = self.press.take() else {
            // The gesture was dropped under the button (a track change ended a seek), but the
            // pointer may still have ended up outside.
            if had_capture {
                self.collapse_check();
            }
            return;
        };
        if self.hit_at(x, y) == Some(h) {
            self.activate(h);
        }
        if had_capture {
            self.collapse_check();
        }
    }

    /// `WM_CAPTURECHANGED` to another window: a press or seek in progress will never see its
    /// button-up.
    fn capture_lost(&mut self) {
        self.move_lost();
        if self.seek.is_some() || self.press.is_some() {
            self.seek = None;
            self.press = None;
            self.dirty = true;
            self.collapse_check();
        }
    }

    /// After a captured gesture the pointer may have ended up outside without a leave event.
    pub fn collapse_check(&mut self) {
        self.tracking = false;
        unsafe {
            SetTimer(Some(self.hwnd), T_COLLAPSE, 250, None);
        }
    }

    fn wheel(&mut self, delta: i32, wx: f32, wy: f32) {
        let (x, y) = self.to_content(wx, wy);
        if !self.hover || self.osd.is_some() {
            return;
        }
        let scrolled = match PAGES[self.page] {
            Page::Media => self.sheet_wheel(delta, x),
            Page::Shelf => self.shelf_scroll(delta, x, y),
            Page::Todo => self.todo_scroll(delta, x, y),
            Page::History => self.history_scroll(delta, x, y),
            _ => false,
        };
        if scrolled {
            self.wheel = 0;
            self.dirty = true;
            return;
        }
        self.wheel += delta;
        if self.wheel.abs() >= WHEEL_STEP {
            let n = PAGES.len();
            let next = if self.wheel < 0 { self.page + 1 } else { self.page + n - 1 };
            self.wheel = 0;
            self.set_page(next);
        }
    }

    fn activate(&mut self, h: Hit) {
        let minute = self.now.1;
        match h {
            Hit::Prev | Hit::PlayPause | Hit::Next => {
                let cmd = match h {
                    Hit::Prev => Cmd::Prev,
                    Hit::Next => Cmd::Next,
                    _ => Cmd::PlayPause,
                };
                // Optimistic toggle so the glyph flips immediately; the next poll confirms it.
                if let (Cmd::PlayPause, Some(m)) = (cmd, self.media.as_mut()) {
                    m.position = m.position_now();
                    m.sampled = Instant::now();
                    m.playing = !m.playing;
                }
                let _ = self.media_tx.send(cmd);
            }
            // Flipped here at once, like play and pause; the next poll confirms it.
            Hit::Shuffle => {
                if let Some(on) = self.media.as_mut().and_then(|m| m.shuffle.as_mut()) {
                    *on = !*on;
                    let _ = self.media_tx.send(Cmd::Shuffle(*on));
                }
            }
            Hit::Repeat => {
                use crate::media::Repeat;
                if let Some(r) = self.media.as_mut().and_then(|m| m.repeat.as_mut()) {
                    *r = match r {
                        Repeat::Off => Repeat::List,
                        Repeat::List => Repeat::Track,
                        Repeat::Track => Repeat::Off,
                    };
                    let _ = self.media_tx.send(Cmd::Repeat(*r));
                }
            }
            Hit::Seek => {}
            Hit::Page(i) => self.set_page(i as usize),
            Hit::FocusToggle => {
                self.pomodoro.toggle();
                self.retarget();
            }
            Hit::FocusReset => {
                self.pomodoro.reset();
                self.retarget();
            }
            Hit::FocusMode(m) => {
                self.pomodoro.select(m);
                self.retarget();
            }
            Hit::Drink => self.drink(minute),
            Hit::WaterBell => {
                self.water.remind = !self.water.remind;
                if self.water.remind {
                    // Count from now, so switching reminders on doesn't fire a catch-up at once.
                    self.water.catch_up(minute);
                }
                self.water.save();
            }
            Hit::WaterSettings => {
                self.water.view = water::View::Settings;
                self.water.confirm_reset = false;
            }
            Hit::WaterBack => {
                self.water.view = water::View::Main;
                self.water.confirm_reset = false;
            }
            Hit::WaterSub(i) => self.water.sub = i,
            Hit::Bottle(up) => self.water.step_bottle(up),
            Hit::Goal(i) => {
                if let Some(g) = water::GOALS.get(i as usize) {
                    self.water.goal = *g;
                    self.water.save();
                }
            }
            Hit::StartTime(up) => self.water.step_start(up, minute),
            Hit::EndTime(up) => self.water.step_end(up),
            Hit::WaterReset => {
                if self.water.confirm_reset {
                    self.water.reset_today(minute);
                    self.water.confirm_reset = false;
                } else {
                    self.water.confirm_reset = true;
                }
            }
            Hit::Shelf(s) => self.shelf_click(s),
            Hit::Todo(t) => self.todo_click(t),
            Hit::History(h) => self.history_click(h),
            Hit::Prompt(i) => {
                let action = self.prompt.as_ref().and_then(|p| p.actions.get(i as usize)).map(|a| a.1);
                if let Some(a) = action {
                    self.hide_osd();
                    self.act(a);
                }
            }
            // Handled on button-up with the rest of the notification.
            Hit::ToastButton(_) | Hit::ToastClose | Hit::ToastReply | Hit::ToastField | Hit::ToastSend | Hit::ToastEmoji | Hit::ToastEmojiPick(_) => {}
            Hit::Bell => {
                self.reading = true;
                self.reach_block();
                self.next_toast();
            }
            Hit::Lyrics(crate::nudge::NudgeHit::Seek(i)) => {
                if let Some(secs) = self.lyric_start(i) {
                    self.seek_to(secs);
                    self.end_browse();
                }
            }
            Hit::Lyrics(n) => self.nudge_click(n),
            Hit::LyricsView => self.toggle_lyrics_view(),
            Hit::Studio(h) => self.studio_click(h),
        }
        if !matches!(h, Hit::WaterReset) {
            self.water.confirm_reset = false;
        }
        self.dirty = true;
    }

    fn drink(&mut self, minute: u32) {
        let reached = self.water.taken < self.water.goal;
        let empty = self.water.drink(minute);
        if reached && self.water.taken >= self.water.goal {
            self.mascot.cheer();
            chime::play(Chime::Task);
            self.show_prompt(Prompt {
                icon: Icon::Drop,
                tint: water::BLUE,
                title: "Goal reached".into(),
                body: "That's your water for today. Nicely done.".into(),
                actions: Vec::new(),
                thumb: None,
            });
        }
        if empty {
            self.show_prompt(Prompt {
                icon: Icon::Drop,
                tint: water::BLUE,
                title: "Bottle's empty".into(),
                body: format!("Fill it back up to {} ml", self.water.bottle),
                actions: vec![("Not yet", Action::Dismiss), ("Refilled", Action::Refilled)],
                thumb: None,
            });
        }
    }

    fn act(&mut self, a: Action) {
        let minute = self.now.1;
        match a {
            Action::Snooze => {
                // Capped at 23:59: a later minute never comes before midnight clears the snooze.
                self.water.snooze = Some((minute + water::SNOOZE_MIN).min(util::LAST_MINUTE));
                self.water.save();
            }
            Action::Drank => self.drink(minute),
            Action::Refilled => self.water.refill(),
            Action::TaskLater(id) => self.todo.later(id, minute),
            Action::TaskStart(id) => {
                self.todo.start(id);
                self.show_page(Page::Todo);
            }
            Action::Dismiss => {}
            Action::Addon(slot, id) => self.addons.action(slot as usize, id),
        }
    }

    fn on_drag(&mut self, state: usize) {
        match state {
            1 => {
                self.drag_over = true;
                self.hover = true;
                self.show_page(Page::Shelf);
                self.retarget();
            }
            2 => {
                self.drag_over = false;
                self.ambient.dropped = Some(Instant::now());
                self.on_shelf_drop();
                self.show_page(Page::Shelf);
                self.collapse_check();
            }
            _ => {
                self.drag_over = false;
                self.collapse_check();
            }
        }
        self.dirty = true;
    }

    /// Messages from the add-ons' threads.
    fn on_addons(&mut self) {
        while let Some(r) = self.addons.next() {
            match r {
                crate::addons::Reaction::None => {}
                crate::addons::Reaction::Redraw => self.dirty = true,
                crate::addons::Reaction::Show(s) => {
                    let thumb = s.thumb.and_then(|px| {
                        let bmp = self.gfx.bitmap(&px, crate::addons::THUMB_PX, crate::addons::THUMB_PX).ok()?;
                        let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                            extendModeX: D2D1_EXTEND_MODE_CLAMP,
                            extendModeY: D2D1_EXTEND_MODE_CLAMP,
                            interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
                        };
                        unsafe { self.gfx.dc.CreateBitmapBrush(&bmp, Some(&props), None).ok() }
                    });
                    let tint = s.color.map_or(GREEN, |[r, g, b]| rgba(r, g, b, 1.0));
                    let actions = s.actions.into_iter().map(|(label, id)| (label, Action::Addon(s.slot as u8, id))).collect();
                    self.show_prompt(Prompt { icon: Icon::Glyph(s.icon), tint, title: s.text, body: s.detail, actions, thumb });
                }
            }
        }
    }

    /// Switches an add-on off (0), on (1) or over (2), and remembers it.
    pub fn switch_addon(&mut self, slot: usize, how: isize) {
        if slot >= self.addons.slots.len() {
            return;
        }
        let on = match how {
            0 => false,
            1 => true,
            _ => !self.addons.slots[slot].wanted,
        };
        self.addons.set_on(slot, on);
        self.save_addons();
    }

    /// A row of the Add-ons page was used.
    pub fn addon_page_command(&mut self, id: u32, value: i32) {
        if self.addons.page_command(id, value) {
            self.save_addons();
        }
    }

    fn save_addons(&mut self) {
        self.settings.addons = self.addons.wanted_ids();
        self.settings.save();
    }

    fn command(&mut self, cmd: u32) {
        match cmd {
            tray::ID_AUTOSTART => tray::set_autostart(!tray::autostart_enabled()),
            tray::ID_MASCOT => {
                self.settings.mascot = !self.settings.mascot;
                self.settings.save();
                self.retarget();
            }
            tray::ID_HIDE => self.toggle_hidden(),
            tray::ID_SHAPE | tray::ID_EARS | tray::ID_ROUNDNESS => {
                let s = &mut self.settings;
                match cmd {
                    tray::ID_SHAPE => s.shape = s.shape.next(),
                    tray::ID_EARS => s.ears = !s.ears,
                    _ => {
                        s.roundness = s.roundness.next();
                        // Picking a preset clears the studio's own radius.
                        s.corner = -1;
                    }
                }
                s.save();
                self.retarget();
            }
            tray::ID_FONT => self.set_font(self.settings.font.next()),
            tray::ID_BAR_BATTERY | tray::ID_BAR_CLOCK | tray::ID_BAR_RECORD | tray::ID_BAR_RIM => {
                let s = &mut self.settings;
                match cmd {
                    tray::ID_BAR_BATTERY => s.next_bar_battery(),
                    tray::ID_BAR_CLOCK => s.next_bar_clock(),
                    tray::ID_BAR_RIM => s.bar_rim = !s.bar_rim,
                    _ => s.bar_record = !s.bar_record,
                }
                s.save();
                self.retarget();
            }
            tray::ID_OPEN_ON => {
                self.settings.open_on = self.settings.open_on.next();
                self.settings.save();
            }
            tray::ID_MOVE => self.start_moving(),
            tray::ID_STUDIO => self.open_studio(),
            tray::ID_PEEK => {
                self.settings.peek = !self.settings.peek;
                self.settings.save();
            }
            tray::ID_CORNER_ISLAND => self.set_corner_island(!self.settings.corner_island),
            tray::ID_MINIMAL => {
                self.settings.minimal = !self.settings.minimal;
                self.settings.save();
                self.retarget();
            }
            tray::ID_LIVE_DOWNLOADS | tray::ID_LIVE_CALLS | tray::ID_LIVE_RECORDING => {
                let s = &mut self.settings;
                let flag = match cmd {
                    tray::ID_LIVE_DOWNLOADS => &mut s.live_downloads,
                    tray::ID_LIVE_CALLS => &mut s.live_calls,
                    _ => &mut s.live_recording,
                };
                *flag = !*flag;
                self.settings.save();
                self.retarget();
            }
            tray::ID_TOGETHER => {
                let was = self.settings.extra_width();
                self.settings.together = self.settings.together.next();
                self.settings.save();
                if was != self.settings.extra_width() {
                    self.place();
                }
                self.retarget();
            }
            tray::ID_TOAST_STYLE => {
                let was = self.settings.toast_style;
                self.settings.toast_style = was.next();
                self.settings.save();
                self.reading = false;
                if was.extra_width().max(self.settings.together.extra_width()) != self.settings.extra_width() {
                    self.place();
                }
                // What waited under the bell shows now; nothing new waits under a bell just
                // turned on.
                if self.osd != Some(Osd::Toast) && !self.bell_waits() {
                    self.next_toast();
                }
                self.retarget();
            }
            tray::ID_KEEP_HISTORY => {
                self.settings.keep_history = !self.settings.keep_history;
                self.settings.save();
                // Off forgets what was kept; on keeps what's on the page now.
                self.history.unsaved = true;
                self.save_history();
            }
            tray::ID_BANNERS => {
                self.settings.banners = !self.settings.banners;
                self.settings.save();
                self.sync_banners();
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

/// ("14:05", "Thu 23 Oct") in the user's locale.
fn clock_strings() -> (String, String) {
    use windows::Win32::Globalization::{ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetTimeFormatEx, TIME_NOSECONDS};
    unsafe {
        let mut t = [0u16; 32];
        let mut d = [0u16; 64];
        GetTimeFormatEx(None, TIME_NOSECONDS, None, None, Some(&mut t));
        GetDateFormatEx(None, ENUM_DATE_FORMATS_FLAGS(0), None, w!("ddd d MMM"), Some(&mut d), None);
        (from_wide(&t), from_wide(&d))
    }
}

fn lparam_point(lp: LPARAM, scale: f32) -> (f32, f32) {
    let x = (lp.0 & 0xFFFF) as i16 as f32;
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
    (x / scale, y / scale)
}

/// The Add-ons page, as a menu of its own. Like the tray menu, it runs a modal loop, so it's shown
/// without holding the app borrow.
fn show_addons_page(hwnd: HWND) {
    let Some(items) = with_app(|a| a.addons.page()) else { return };
    unsafe { SetTimer(Some(hwnd), T_MENU, 16, None) };
    crate::menu::show(hwnd, items, |id, v| {
        with_app(|a| a.addon_page_command(id, v));
    });
    unsafe {
        let _ = KillTimer(Some(hwnd), T_MENU);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // What's under the pointer is drawn from where it is, so input always gets a frame straight
    // away rather than waiting for the next ambient one.
    if (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&msg) || matches!(msg, WM_MOUSELEAVE | WM_KEYDOWN | WM_KEYUP | WM_CHAR) {
        with_app(|a| a.dirty = true);
    }
    let handled = match msg {
        WM_DESTROY => {
            with_app(|a| a.save_history());
            tray::remove(hwnd);
            with_app(|a| a.addons.stop_all());
            // Windows shows its banners again while Brim isn't running.
            banners::WANTED.store(false, std::sync::atomic::Ordering::Relaxed);
            banners::apply(false);
            unsafe { PostQuitMessage(0) };
            Some(())
        }
        // Signing out or shutting down ends Brim without WM_DESTROY.
        WM_ENDSESSION if wp.0 != 0 => {
            with_app(|a| a.save_history());
            banners::WANTED.store(false, std::sync::atomic::Ordering::Relaxed);
            banners::apply(false);
            Some(())
        }
        WM_HOTKEY if wp.0 as i32 == crate::reach::HOTKEY_ID => {
            with_app(|a| a.toggle_hidden());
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
                    (a.settings.clone(), a.user_hidden)
                });
                if let Some((settings, hidden)) = state {
                    let apply = |c, v| {
                        with_app(|a| if c == tray::ID_BAR_WIDTH { a.set_bar_width(v) } else { a.command(c) });
                    };

                    let cmd = tray::menu(hwnd, &settings, hidden, tray::autostart_enabled(), &update::status(), apply);
                    unsafe {
                        let _ = KillTimer(Some(hwnd), T_MENU);
                    }
                    match cmd {
                        tray::ID_ADDONS => show_addons_page(hwnd),
                        tray::ID_ABOUT => update::open(update::PAGE),
                        tray::ID_FEEDBACK => feedback::open(),
                        tray::ID_PAIR_PHONE => crate::companion::pairing::open(),
                        tray::ID_FORGET_PHONE => crate::companion::forget(),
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
        WM_SYSCOMMAND if (wp.0 & 0xFFF0) as u32 == SC_CLOSE => {
            // Alt+F4 while the to-do form has the keyboard: close the form, never the app (the
            // tray's Exit is the way out). Swallowed even if the app is busy.
            with_app(|a| {
                if a.reply.is_some() {
                    a.cancel_reply();
                } else if a.todo.form.is_some() {
                    a.close_todo_form();
                    a.dirty = true;
                } else if a.studio.field.is_some() {
                    a.close_studio_field();
                    a.dirty = true;
                }
            });
            Some(())
        }
        WM_SHELF_DRAG => {
            // `DoDragDrop` runs its own modal loop; keep frames coming from a timer meanwhile.
            if let Some(path) = with_app(|a| a.drag_out.take()).flatten() {
                unsafe { SetTimer(Some(hwnd), T_MENU, 16, None) };
                shelf::drag_out(hwnd, &path);
                unsafe {
                    let _ = KillTimer(Some(hwnd), T_MENU);
                }
                with_app(|a| {
                    a.shelf_after_drag();
                    a.collapse_check();
                });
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
                a.mouse_move(x, y, wp.0 & MK_LBUTTON.0 as usize != 0);
                true
            }
            WM_CAPTURECHANGED => {
                // Releases of our own arrive while the app is borrowed and never get here.
                if HWND(lp.0 as _) != hwnd {
                    a.capture_lost();
                }
                true
            }
            WM_MOUSELEAVE => {
                a.mouse_leave();
                true
            }
            WM_LBUTTONDOWN => {
                let (x, y) = lparam_point(lp, a.gfx.scale);
                a.button_down(x, y);
                true
            }
            WM_LBUTTONUP => {
                let (x, y) = lparam_point(lp, a.gfx.scale);
                a.button_up(x, y);
                true
            }
            WM_MOUSEWHEEL => {
                // Wheel coordinates are on the screen.
                let mut pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
                unsafe {
                    let _ = ScreenToClient(hwnd, &mut pt);
                }
                let s = a.gfx.scale;
                let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as i32;
                a.wheel(delta, pt.x as f32 / s, pt.y as f32 / s);
                true
            }
            // The reply box comes first: it's on top of whatever page the form is on.
            WM_CHAR if a.focused && a.reply.is_some() => {
                a.reply_char(wp.0 as u16);
                a.dirty = true;
                true
            }
            WM_KEYDOWN if a.focused && a.reply.is_some() => {
                let handled = a.reply_key(wp.0 as u16);
                a.dirty = true;
                handled
            }
            WM_CHAR if a.focused && a.todo.form.is_some() => {
                a.todo_char(wp.0 as u16);
                a.dirty = true;
                true
            }
            WM_KEYDOWN if a.focused && a.todo.form.is_some() => {
                let handled = a.todo_key(wp.0 as u16);
                a.dirty = true;
                handled
            }
            WM_CHAR if a.focused && a.studio.field.is_some() => {
                a.studio_char(wp.0 as u16);
                a.dirty = true;
                true
            }
            WM_KEYDOWN if a.focused && a.studio.field.is_some() => {
                let handled = a.studio_key(wp.0 as u16);
                a.dirty = true;
                handled
            }
            WM_ACTIVATE => {
                if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE {
                    a.focused = false;
                    a.prev_foreground = HWND::default();
                    // A half-typed reply stays, but the toast goes in the usual time unless the
                    // pointer is on it.
                    if a.reply.is_some() && !a.toast_sticky() {
                        unsafe { SetTimer(Some(hwnd), T_OSD_HIDE, TOAST_BUTTONS_MS, None) };
                    }
                    a.collapse_check();
                }
                false
            }
            WM_MOUSEACTIVATE => false,
            WM_DRAG => {
                a.on_drag(wp.0);
                true
            }
            WM_SHELF => {
                a.on_shelf_thumbs();
                a.dirty = true;
                true
            }
            WM_MEDIA => {
                a.on_media();
                true
            }
            WM_ADDON => {
                a.on_addons();
                true
            }
            WM_ADDON_SWITCH => {
                a.switch_addon(wp.0, lp.0);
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
            WM_CAPTURE => {
                a.capture = crate::capture::NOW.lock().unwrap().clone();
                a.retarget();
                true
            }
            WM_DOWNLOADS => {
                a.downloads = crate::downloads::NOW.lock().unwrap().clone();
                a.retarget();
                true
            }
            WM_NOTIFICATION => {
                a.on_notification();
                true
            }
            WM_PHONE => {
                a.on_phone();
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
                a.stay_on_top();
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
