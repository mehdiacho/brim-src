//! Global input hooks.
//!
//! * A `WH_KEYBOARD_LL` hook on its own thread (with its own message loop, so the main thread's
//!   rendering can never stall system input). It observes, passing every event on with
//!   `CallNextHookEx`: volume keys, Caps Lock and layout-switch chords are posted to the window,
//!   and it notes whether Ctrl is being held by itself (for seeing through the notch). The one
//!   exception is Left and Right while the panel is open and nothing is being typed (`set_paging`):
//!   those switch pages and go no further, their key-up and auto-repeat included.
//! * Out-of-context WinEvent hooks for foreground changes and move/size ends, which trigger the
//!   fullscreen check. These are delivered on the main thread through its message loop.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::{WM_CAPS, WM_FULLSCREEN, WM_LAYOUT, WM_PAGE_KEY, WM_VOLUME_KEY};
use crate::util::{log, post};

/// The non-repeating key currently held, so auto-repeat doesn't re-fire chords.
static HELD: AtomicU32 = AtomicU32::new(0);
/// Ctrl is down and nothing else has been pressed since: not a shortcut like Ctrl+C.
static CTRL_ALONE: AtomicBool = AtomicBool::new(false);

/// The panel is open and nothing is being typed: Left and Right switch pages.
static PAGING: AtomicBool = AtomicBool::new(false);
/// The arrow key taken for paging, so its auto-repeat and key-up are taken too.
static TAKEN: AtomicU32 = AtomicU32::new(0);

/// Whether Ctrl is being held by itself.
pub fn ctrl_alone() -> bool {
    CTRL_ALONE.load(Ordering::Relaxed)
}

/// Set by the UI thread whenever the panel opens or closes, or typing starts or stops.
pub fn set_paging(on: bool) {
    PAGING.store(on, Ordering::Relaxed);
}

/// What an arrow key does to the page: +1 for Right (the next tab), -1 for Left, 0 for a key
/// that isn't taken. Only with no modifier held, so Alt+Left and friends still reach the app
/// underneath.
pub fn page_step(vk: u32, modifier: bool) -> i32 {
    match vk {
        _ if modifier => 0,
        v if v == VK_RIGHT.0 as u32 => 1,
        v if v == VK_LEFT.0 as u32 => -1,
        _ => 0,
    }
}

pub fn spawn_keyboard() {
    let _ = std::thread::Builder::new().name("kbd-hook".into()).spawn(|| unsafe {
        crate::util::log_thread("kbd-hook");
        let module = GetModuleHandleW(None).ok().map(|m| m.into());
        let hook = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), module, 0) {
            Ok(h) => h,
            Err(e) => {
                log(format!("keyboard hook: {e}"));
                return;
            }
        };
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
        let _ = UnhookWindowsHookEx(hook);
    });
}

fn down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(vk.0 as i32) < 0 }
}

fn is(vk: u32, keys: &[VIRTUAL_KEY]) -> bool {
    keys.iter().any(|k| k.0 as u32 == vk)
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let vk = k.vkCode;
        let msg = wparam.0 as u32;
        let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
        let ctrl = [VK_CONTROL, VK_LCONTROL, VK_RCONTROL];

        // Paging: the key and everything that follows from it stop here.
        if TAKEN.load(Ordering::Relaxed) == vk {
            if is_up {
                TAKEN.store(0, Ordering::Relaxed);
            }
            return LRESULT(1);
        }
        if is_down && PAGING.load(Ordering::Relaxed) {
            let modifier = down(VK_SHIFT) || down(VK_CONTROL) || down(VK_MENU) || down(VK_LWIN) || down(VK_RWIN);
            let step = page_step(vk, modifier);
            if step != 0 {
                TAKEN.store(vk, Ordering::Relaxed);
                crate::util::post_with(WM_PAGE_KEY, step as isize as usize);
                return LRESULT(1);
            }
        }

        if is(vk, &ctrl) {
            // Only the first press counts, not its auto-repeat, and only with no other modifier.
            if is_down && HELD.load(Ordering::Relaxed) != vk {
                CTRL_ALONE.store(!down(VK_SHIFT) && !down(VK_MENU) && !down(VK_LWIN) && !down(VK_RWIN), Ordering::Relaxed);
            } else if is_up {
                CTRL_ALONE.store(false, Ordering::Relaxed);
            }
        } else if is_down {
            CTRL_ALONE.store(false, Ordering::Relaxed);
        }

        if is_down && (VK_VOLUME_MUTE.0 as u32..=VK_VOLUME_UP.0 as u32).contains(&vk) {
            post(WM_VOLUME_KEY);
        } else if is_up {
            HELD.store(0, Ordering::Relaxed);
            if vk == VK_CAPITAL.0 as u32 {
                post(WM_CAPS);
            }
        } else if is_down && HELD.swap(vk, Ordering::Relaxed) != vk {
            let shift = [VK_SHIFT, VK_LSHIFT, VK_RSHIFT];
            let alt = [VK_MENU, VK_LMENU, VK_RMENU];
            let chord = (vk == VK_SPACE.0 as u32 && (down(VK_LWIN) || down(VK_RWIN)))
                || (is(vk, &shift) && (down(VK_MENU) || down(VK_CONTROL)))
                || ((is(vk, &alt) || is(vk, &ctrl)) && down(VK_SHIFT));
            if chord {
                post(WM_LAYOUT);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

pub fn install_win_events() {
    unsafe {
        for event in [EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MOVESIZEEND] {
            let h = SetWinEventHook(event, event, None, Some(win_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
            if h.is_invalid() {
                log("SetWinEventHook failed");
            }
        }
    }
}

unsafe extern "system" fn win_event(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    post(WM_FULLSCREEN);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bare_left_and_right_page() {
        assert_eq!(page_step(VK_RIGHT.0 as u32, false), 1);
        assert_eq!(page_step(VK_LEFT.0 as u32, false), -1);
        assert_eq!(page_step(VK_LEFT.0 as u32, true), 0);
        assert_eq!(page_step(VK_UP.0 as u32, false), 0);
        assert_eq!(page_step(VK_SPACE.0 as u32, false), 0);
    }
}
