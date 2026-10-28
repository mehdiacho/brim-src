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

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
use windows::core::w;

/// Longest a start waits for a Brim that's on its way out.
const OUTGOING: Duration = Duration::from_secs(20);

/// Take the single-instance mutex, held for the life of the process. A Brim that's quitting, was
/// just killed, or is being replaced by an update holds it until its last thread is gone, which
/// after a kill can be many seconds; its window goes first. So while no Brim window is up, wait
/// for the mutex. Another Brim that's really running (its window is up) means this one exits.
unsafe fn single_instance() -> Option<HANDLE> {
    let mutex = unsafe { CreateMutexW(None, false, w!("Local\\Brim.SingleInstance")) }.ok()?;
    let start = Instant::now();
    loop {
        let got = unsafe { WaitForSingleObject(mutex, 250) };
        if got == WAIT_OBJECT_0 || got == WAIT_ABANDONED {
            return Some(mutex);
        }
        if unsafe { FindWindowW(w!("BrimWindow"), None) }.is_ok() || start.elapsed() > OUTGOING {
            unsafe {
                let _ = CloseHandle(mutex);
            }
            return None;
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let [_, arg, pid] = args.as_slice()
        && arg == banners::WATCH_ARG
    {
        banners::watch(pid.parse().unwrap_or(0));
        return;
    }
    unsafe {
        let Some(_instance) = single_instance() else { return };
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // OLE rather than plain COM: the shelf is a drag-and-drop target.
        let _ = OleInitialize(None);
    }
    util::log_thread("main");
    if let Err(e) = app::run() {
        util::log(format!("fatal: {e}"));
    }
}
