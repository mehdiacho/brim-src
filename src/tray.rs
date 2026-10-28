//! Notification-area icon, its menu and balloons, and autostart (the HKCU Run entry, or the
//! package's startup task when running from the MSIX).

use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::ApplicationModel::{StartupTask, StartupTaskState};
use windows::core::{PCWSTR, h, w};

use crate::menu::Item;

use crate::app::WM_TRAY;
use crate::bubble::ToastStyle;
use crate::together::Together;
use crate::gfx::Font;
use crate::settings::{BAR_BATTERY_LABELS, BAR_CLOCK_LABELS, BAR_WIDTH_MAX, BAR_WIDTH_MIN, BAR_WIDTH_STEP, OpenOn, Settings};

use crate::shape::{Roundness, Shape};
use crate::update::Status;
use crate::util::{self, wide};

pub const ID_AUTOSTART: u32 = 1;
pub const ID_MASCOT: u32 = 2;
pub const ID_MINIMAL: u32 = 3;
/// The menu's header: opens the Brim site.
pub const ID_ABOUT: u32 = 4;
pub const ID_EXIT: u32 = 5;
pub const ID_CHECK: u32 = 6;
pub const ID_INSTALL: u32 = 7;
pub const ID_DOWNLOAD: u32 = 8;
pub const ID_AUTO_DOWNLOAD: u32 = 9;
pub const ID_AUTO_INSTALL: u32 = 10;
pub const ID_FEEDBACK: u32 = 11;
pub const ID_HIDE: u32 = 12;
pub const ID_SHAPE: u32 = 13;
pub const ID_EARS: u32 = 14;
pub const ID_ROUNDNESS: u32 = 15;
pub const ID_BANNERS: u32 = 16;
pub const ID_TOAST_STYLE: u32 = 17;
pub const ID_BAR_BATTERY: u32 = 18;
pub const ID_BAR_CLOCK: u32 = 19;
pub const ID_BAR_RECORD: u32 = 20;
pub const ID_BAR_RIM: u32 = 21;
pub const ID_BAR_WIDTH: u32 = 22;
pub const ID_TOGETHER: u32 = 23;
pub const ID_FONT: u32 = 24;
pub const ID_OPEN_ON: u32 = 25;
pub const ID_PEEK: u32 = 26;
pub const ID_MOVE: u32 = 27;
pub const ID_CORNER_ISLAND: u32 = 28;
pub const ID_STUDIO: u32 = 40;
/// Opens the Add-ons page.
pub const ID_ADDONS: u32 = 50;
pub const ID_KEEP_HISTORY: u32 = 70;
/// The Android companion's items (60–69 are kept for it).
pub const ID_PAIR_PHONE: u32 = 60;
pub const ID_PHONE_STATUS: u32 = 61;
pub const ID_FORGET_PHONE: u32 = 62;
pub const ID_PHONE_CLIPBOARD: u32 = 63;
/// The other live activities, each on or off.
pub const ID_LIVE_DOWNLOADS: u32 = 80;
pub const ID_LIVE_CALLS: u32 = 81;
pub const ID_LIVE_RECORDING: u32 = 82;

/// Sent as the tray callback's lParam when a balloon is clicked.
pub const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("Brim");
/// Matches the `windows.startupTask` TaskId in the package manifest.
const STARTUP_TASK: &windows::core::HSTRING = h!("BrimStartup");

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
}

pub fn add(hwnd: HWND) {
    let mut nid = data(hwnd);
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = make_icon();
    let tip = wide("Brim");
    nid.szTip[..tip.len()].copy_from_slice(&tip);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        let _ = DestroyIcon(nid.hIcon);
    }
}

/// A tray balloon (shown as a Windows notification); clicking it sends `NIN_BALLOONUSERCLICK`.
pub fn balloon(hwnd: HWND, title: &str, text: &str) {
    let mut nid = data(hwnd);
    nid.uFlags = NIF_INFO;
    nid.dwInfoFlags = NIIF_INFO;
    let title: Vec<u16> = wide(title).into_iter().take(nid.szInfoTitle.len() - 1).collect();
    let text: Vec<u16> = wide(text).into_iter().take(nid.szInfo.len() - 1).collect();
    nid.szInfoTitle[..title.len()].copy_from_slice(&title);
    nid.szInfo[..text.len()].copy_from_slice(&text);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

pub fn remove(hwnd: HWND) {
    let nid = data(hwnd);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Show Brim's menu at the cursor. Switches, choices, the width slider and Check for updates call
/// `apply` with their id (and the slider's value) and leave the menu open; the return value is the command that closed it (0 if it was
/// dismissed).
pub fn menu(hwnd: HWND, settings: &Settings, hidden: bool, autostart: bool, update: &Status, apply: impl FnMut(u32, i32) + 'static) -> u32 {
    let action = |id, icon, label: &str| Item::Action { id, icon, label: label.to_string(), accent: false, enabled: true, stay: false };
    let toggle = |id, icon, label: &str, on| Item::Toggle { id, icon, label: label.to_string(), on };
    let mut items = vec![Item::Header {
        id: ID_ABOUT,
        title: "Brim".to_string(),
        detail: format!("Version {} · beta", env!("CARGO_PKG_VERSION")),
    }];
    let pending = match update {
        Status::Ready(r, _) => Some((ID_INSTALL, format!("Install update {}", r.version), true)),
        Status::Available(r) => Some((ID_DOWNLOAD, format!("Get update {}", r.version), true)),
        Status::Downloading(r) => Some((0, format!("Downloading update {}…", r.version), false)),
        Status::Idle => None,
    };
    if let Some((id, label, enabled)) = pending {
        items.push(Item::Action { id, icon: "\u{E896}", label, accent: true, enabled, stay: false });
    }
    items.extend([
        Item::Separator,
        toggle(ID_HIDE, "\u{ED1A}", &format!("Hide Brim ({})", settings.hotkey), hidden),
        toggle(ID_AUTOSTART, "\u{E7E8}", "Start with Windows", autostart),
        toggle(ID_MASCOT, "\u{E76E}", "Mascot", settings.mascot),
        toggle(ID_MINIMAL, "\u{E73F}", "Minimal notch", settings.minimal),
        Item::Choice { id: ID_OPEN_ON, icon: "\u{E7C9}", label: "Open on".into(), options: opts(OpenOn::LABELS), index: settings.open_on.index() },
        toggle(ID_PEEK, "\u{E890}", "Hold Ctrl to see through", settings.peek),
        action(ID_MOVE, "\u{E7C2}", "Move the notch"),
        toggle(ID_CORNER_ISLAND, "\u{E737}", "Islands in corners", settings.corner_island),
        toggle(ID_BANNERS, "\u{EA8F}", "Hide Windows banners", settings.banners),
        Item::Choice { id: ID_TOAST_STYLE, icon: "\u{E8BD}", label: "New notifications".into(), options: opts(ToastStyle::LABELS), index: settings.toast_style.index() },
        toggle(ID_KEEP_HISTORY, "\u{E81C}", "Keep notification history", settings.keep_history),
        Item::Separator,
        Item::Label("Look"),
        action(ID_STUDIO, "\u{E771}", "Notch studio…"),
        Item::Choice { id: ID_SHAPE, icon: "\u{F158}", label: "Shape".into(), options: opts(Shape::LABELS), index: settings.shape.index() },
        Item::Choice { id: ID_ROUNDNESS, icon: "\u{E7F4}", label: "Corners".into(), options: opts(Roundness::LABELS), index: settings.roundness.index() },
        toggle(ID_EARS, "\u{E7C3}", "Flared ears", settings.ears),
        Item::Choice { id: ID_FONT, icon: "\u{E8D2}", label: "Font".into(), options: opts(Font::LABELS), index: settings.font.index() },
        Item::Separator,
        Item::Label("Notch bar"),
        Item::Choice { id: ID_BAR_BATTERY, icon: "\u{E83F}", label: "Battery".into(), options: opts(BAR_BATTERY_LABELS), index: settings.bar_battery_index() },
        Item::Choice { id: ID_BAR_CLOCK, icon: "\u{E823}", label: "Clock".into(), options: opts(BAR_CLOCK_LABELS), index: settings.bar_clock_index() },
        toggle(ID_BAR_RECORD, "\u{E8D6}", "Record with music", settings.bar_record),
        toggle(ID_BAR_RIM, "\u{E9D2}", "Progress along the edge", settings.bar_rim),
        Item::Choice { id: ID_TOGETHER, icon: "\u{E916}", label: "Several at once".into(), options: opts(Together::LABELS), index: settings.together.index() },
        toggle(ID_LIVE_DOWNLOADS, "\u{E896}", "Show downloads", settings.live_downloads),
        toggle(ID_LIVE_CALLS, "\u{E720}", "Show calls", settings.live_calls),
        toggle(ID_LIVE_RECORDING, "\u{E7C8}", "Show screen recording", settings.live_recording),
        Item::Slider { id: ID_BAR_WIDTH, icon: "\u{E740}", label: "Width".into(), min: BAR_WIDTH_MIN, max: BAR_WIDTH_MAX, step: BAR_WIDTH_STEP, value: settings.bar_width },
        Item::Separator,
        action(ID_ADDONS, "\u{EA86}", "Add-ons…"),
        Item::Separator,
        Item::Label("Phone"),
    ]);
    match crate::companion::status() {
        Some(status) => items.extend([
            Item::Action { id: ID_PHONE_STATUS, icon: "\u{E8EA}", label: status, accent: false, enabled: false, stay: false },
            toggle(ID_PHONE_CLIPBOARD, "\u{E77F}", "Share clipboard", settings.phone_clipboard),
            action(ID_FORGET_PHONE, "\u{E74D}", "Forget phone"),
        ]),
        None => items.push(action(ID_PAIR_PHONE, "\u{E8EA}", "Pair a phone…")),
    }
    items.extend([
        Item::Separator,
        Item::Label("Updates"),
        Item::Action { id: ID_CHECK, icon: "\u{E895}", label: "Check for updates".into(), accent: false, enabled: true, stay: true },
        toggle(ID_AUTO_DOWNLOAD, "\u{E896}", "Download automatically", settings.auto_download),
        toggle(ID_AUTO_INSTALL, "\u{E777}", "Install automatically", settings.auto_install),
        Item::Separator,
        action(ID_FEEDBACK, "\u{ED15}", "Send feedback…"),
        action(ID_EXIT, "\u{E711}", "Quit Brim"),
    ]);
    crate::menu::show(hwnd, items, apply)
}

/// A choice's labels, owned (the menu also shows add-ons' own choices).
fn opts(labels: &[&str]) -> Vec<String> {
    labels.iter().map(|l| l.to_string()).collect()
}

fn startup_task() -> windows::core::Result<StartupTask> {
    StartupTask::GetAsync(STARTUP_TASK)?.join()
}

pub fn autostart_enabled() -> bool {
    if util::packaged() {
        return startup_task().and_then(|t| t.State()).is_ok_and(|s| s == StartupTaskState::Enabled);
    }
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, RRF_RT_REG_SZ, None, None, None) == ERROR_SUCCESS }
}

/// Only ever called from the menu toggle.
pub fn set_autostart(on: bool) {
    if util::packaged() {
        // Packaged apps can't use the Run key; the manifest declares a startup task instead.
        if let Ok(task) = startup_task() {
            if on {
                let _ = task.RequestEnableAsync().and_then(|op| op.join());
            } else {
                let _ = task.Disable();
            }
        }
        return;
    }
    unsafe {
        if on {
            let Ok(exe) = std::env::current_exe() else { return };
            let value = wide(&format!("\"{}\"", exe.display()));
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                RUN_VALUE,
                REG_SZ.0,
                Some(value.as_ptr() as _),
                (value.len() * 2) as u32,
            );
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
        }
    }
}

/// A small black pill with a light rim, drawn into a 32-bit DIB so it reads on light and dark
/// taskbars without shipping an image.
fn make_icon() -> HICON {
    unsafe {
        let s = GetSystemMetrics(SM_CXSMICON).max(16);
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: s,
                biHeight: -s,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(color) = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
        };
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (s * s) as usize);

        let sf = s as f32;
        let (hw, hh) = (sf * 0.46, sf * 0.2);
        let r = hh;
        for y in 0..s {
            for x in 0..s {
                // Signed distance to a rounded rectangle centred in the icon.
                let px_x = (x as f32 + 0.5 - sf / 2.0).abs() - (hw - r);
                let px_y = (y as f32 + 0.5 - sf / 2.0).abs() - (hh - r);
                let outside = (px_x.max(0.0).powi(2) + px_y.max(0.0).powi(2)).sqrt();
                let d = outside + px_x.max(px_y).min(0.0) - r;
                let a = (0.5 - d).clamp(0.0, 1.0);
                let rim = (d + 1.8).clamp(0.0, 1.0);
                let c = (rim * 235.0) as u32;
                let a = (a * 255.0) as u32;
                px[(y * s + x) as usize] = (a << 24) | (c << 16) | (c << 8) | c;
            }
        }

        let mask = CreateBitmap(s, s, 1, 1, None);
        let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}
