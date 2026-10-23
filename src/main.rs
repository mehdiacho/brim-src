#![windows_subsystem = "windows"]

mod app;
mod audio;
mod bluetooth;
mod draw;
mod gfx;
mod hooks;
mod lyrics;
mod media;
mod network;
mod notifications;
mod power;
mod settings;
mod spring;
mod tray;
mod util;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::core::w;

fn main() {
    unsafe {
        // Held for the life of the process; a second instance exits immediately.
        let _instance = CreateMutexW(None, true, w!("Local\\WindowsNotch.SingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    util::log_thread("main");
    if let Err(e) = app::run() {
        util::log(format!("fatal: {e}"));
    }
}
