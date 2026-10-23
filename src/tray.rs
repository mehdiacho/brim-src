//! Notification-area icon, its menu and balloons, and autostart (the HKCU Run entry, or the
//! package's startup task when running from the MSIX).

use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::ApplicationModel::{StartupTask, StartupTaskState};
use windows::core::{PCWSTR, h, w};

use crate::app::WM_TRAY;
use crate::settings::Settings;
use crate::update::Status;
use crate::util::{self, wide};

pub const ID_AUTOSTART: u32 = 1;
pub const ID_MASCOT: u32 = 2;
pub const ID_MINIMAL: u32 = 3;
pub const ID_ABOUT: u32 = 4;
pub const ID_EXIT: u32 = 5;
pub const ID_CHECK: u32 = 6;
pub const ID_INSTALL: u32 = 7;
pub const ID_DOWNLOAD: u32 = 8;
pub const ID_AUTO_DOWNLOAD: u32 = 9;
pub const ID_AUTO_INSTALL: u32 = 10;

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

/// Show the context menu at the cursor and return the chosen command (0 if dismissed).
pub fn menu(hwnd: HWND, settings: &Settings, autostart: bool, update: &Status) -> u32 {
    let check = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return 0 };
        match update {
            Status::Ready(r, _) => {
                let label = wide(&format!("Install update {}", r.version));
                let _ = AppendMenuW(m, MF_STRING, ID_INSTALL as usize, PCWSTR(label.as_ptr()));
                let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            }
            Status::Available(r) => {
                let label = wide(&format!("Download update {}", r.version));
                let _ = AppendMenuW(m, MF_STRING, ID_DOWNLOAD as usize, PCWSTR(label.as_ptr()));
                let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            }
            Status::Downloading(r) => {
                let label = wide(&format!("Downloading update {}…", r.version));
                let _ = AppendMenuW(m, MF_STRING | MF_GRAYED, 0, PCWSTR(label.as_ptr()));
                let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            }
            Status::Idle => {}
        }
        let _ = AppendMenuW(m, MF_STRING | check(autostart), ID_AUTOSTART as usize, w!("Start with Windows"));
        let _ = AppendMenuW(m, MF_STRING | check(settings.mascot), ID_MASCOT as usize, w!("Mascot"));
        let _ = AppendMenuW(m, MF_STRING | check(settings.minimal), ID_MINIMAL as usize, w!("Minimal notch"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        if let Ok(updates) = CreatePopupMenu() {
            let _ = AppendMenuW(updates, MF_STRING, ID_CHECK as usize, w!("Check for updates"));
            let _ = AppendMenuW(updates, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(updates, MF_STRING | check(settings.auto_download), ID_AUTO_DOWNLOAD as usize, w!("Download updates automatically"));
            let _ = AppendMenuW(updates, MF_STRING | check(settings.auto_install), ID_AUTO_INSTALL as usize, w!("Install updates automatically"));
            let _ = AppendMenuW(m, MF_POPUP, updates.0 as usize, w!("Updates"));
        }
        let _ = AppendMenuW(m, MF_STRING, ID_ABOUT as usize, w!("About"));
        let _ = AppendMenuW(m, MF_STRING, ID_EXIT as usize, w!("Exit"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, None, hwnd, None);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(m);
        cmd.0 as u32
    }
}

pub fn about(hwnd: HWND) {
    let text = format!(
        "Brim {}\n\nAn open-source living notch for Windows.\nBeta build: thanks for testing.",
        env!("CARGO_PKG_VERSION")
    );
    let text = wide(&text);
    unsafe {
        MessageBoxW(Some(hwnd), PCWSTR(text.as_ptr()), w!("About Brim"), MB_OK | MB_ICONINFORMATION);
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
