#![windows_subsystem = "windows"]

mod addons;
mod app;
mod apps;
mod audio;
mod banners;
mod bluetooth;
mod bubble;
mod capture;
mod chime;
mod companion;
mod downloads;
mod draw;
mod emoji;
mod edge;
mod feedback;
mod feeds;
mod fx;
mod gfx;
mod history;
mod hooks;
mod lyrics;
mod mascot;
mod media;
mod menu;
mod modules;
mod network;
mod notifications;
mod nudge;
mod pomodoro;
mod reach;
mod shape;
mod power;
mod settings;
mod sheet;
mod shelf;
mod spring;
mod studio;
mod textline;
mod together;
mod todo;
mod tray;
mod ui;
mod update;
mod util;
mod water;

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::core::{PCWSTR, w};

/// The single-instance mutex, held by the running Brim.
const INSTANCE: PCWSTR = w!("Local\\Brim.SingleInstance");

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let [_, flag, pid] = args.as_slice()
        && flag == banners::GUARD_ARG
    {
        banners::guard(pid.parse().unwrap_or(0));
        return;
    }
    // Started by the updater: the old process may still be on its way out, so give it a moment.
    let tries = if std::env::args().any(|a| a == "--updated") { 50 } else { 1 };
    unsafe {
        // Held for the life of the process; a second instance exits.
        let mut instance = None;
        for i in 0..tries {
            let h = CreateMutexW(None, true, INSTANCE);
            if GetLastError() != ERROR_ALREADY_EXISTS {
                instance = h.ok();
                break;
            }
            if let Ok(h) = h {
                let _ = CloseHandle(h);
            }
            if i + 1 < tries {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
        let Some(_instance) = instance else { return };
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // OLE rather than plain COM: the shelf is a drag-and-drop target.
        let _ = OleInitialize(None);
    }
    util::log_thread("main");
    if let Err(e) = app::run() {
        util::log(format!("fatal: {e}"));
    }
}
