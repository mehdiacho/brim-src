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
use crate::packs;

use crate::app::WM_TRAY;
use crate::settings::Settings;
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
/// In the mascot list: off, then one id per manifest entry.
const ID_MASCOT_OFF: u32 = 100;
const ID_MASCOT_FIRST: u32 = 101;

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

/// Show Brim's menu at the cursor. Switches call `apply` with their id as they're flipped; the
/// return value is the command that closed the menu (0 if it was dismissed).
pub fn menu(hwnd: HWND, settings: &Settings, autostart: bool, update: &Status, apply: impl FnMut(u32) + 'static) -> u32 {
    let action = |id, icon, label: &str| Item::Action { id, icon, label: label.to_string(), accent: false, enabled: true };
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
        items.push(Item::Action { id, icon: "\u{E896}", label, accent: true, enabled });
    }
    items.extend([
        Item::Separator,
        toggle(ID_AUTOSTART, "\u{E7E8}", "Start with Windows", autostart),
        action(ID_MASCOT, "\u{E76E}", &mascot_label(&settings.mascot)),
        toggle(ID_MINIMAL, "\u{E73F}", "Minimal notch", settings.minimal),
        Item::Separator,
        Item::Label("Updates"),
        action(ID_CHECK, "\u{E895}", "Check for updates"),
        toggle(ID_AUTO_DOWNLOAD, "\u{E896}", "Download automatically", settings.auto_download),
        toggle(ID_AUTO_INSTALL, "\u{E777}", "Install automatically", settings.auto_install),
        Item::Separator,
        action(ID_FEEDBACK, "\u{ED15}", "Send feedback…"),
        action(ID_EXIT, "\u{E711}", "Quit Brim"),
    ]);
    crate::menu::show(hwnd, items, apply)
}

fn mascot_label(current: &str) -> String {
    if current.is_empty() {
        return "Mascot: off".to_string();
    }
    match packs::find(current) {
        Some(e) => format!("Mascot: {}", e.name),
        None => format!("Mascot: {current}"),
    }
}

/// The mascot list (the themed menu has no submenus, so this is a second menu opened from the
/// first): Off, then every pack in the manifest, the current one ticked. Returns the id picked,
/// "" for off, or None if dismissed.
pub fn mascot_menu(hwnd: HWND, current: &str) -> Option<String> {
    let entries = packs::entries();
    let pending = packs::pending();
    let tick = |on: bool| if on { "\u{E73E}" } else { "" };
    let mut items = vec![
        Item::Label("Mascot"),
        Item::Action { id: ID_MASCOT_OFF, icon: tick(current.is_empty()), label: "Off".to_string(), accent: false, enabled: true },
    ];
    if entries.is_empty() {
        items.push(Item::Action { id: 0, icon: "\u{E895}", label: "Looking for mascots…".to_string(), accent: false, enabled: false });
    }
    for (i, e) in entries.iter().enumerate() {
        let mut label = if e.style.trim().is_empty() { e.name.clone() } else { format!("{} · {}", e.name, e.style) };
        if pending.as_deref() == Some(e.id.as_str()) {
            label.push_str(" (downloading…)");
        }
        items.push(Item::Action { id: ID_MASCOT_FIRST + i as u32, icon: tick(e.id == current), label, accent: false, enabled: true });
    }
    match crate::menu::show(hwnd, items, |_| {}) {
        ID_MASCOT_OFF => Some(String::new()),
        id if id >= ID_MASCOT_FIRST => entries.get((id - ID_MASCOT_FIRST) as usize).map(|e| e.id.clone()),
        _ => None,
    }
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
