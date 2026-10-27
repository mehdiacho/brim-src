//! Brim's crosshair add-on: a click-through, topmost overlay drawn at the centre of the screen the
//! game is on. It never touches the game's process (no injection, no hooks into it): it only asks
//! Windows which window is in front, which keeps it clear of anti-cheat.
#![windows_subsystem = "windows"]

mod look;

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use brim_addon::{Client, Opt, Value, kind, obj};
use look::{COLOURS, GAP, Look, Looks, SHAPES, SHOW, SIZE, THICK};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PWSTR, w};

/// A message from Brim is waiting.
const WM_BRIM: u32 = WM_APP + 1;
/// Keeps it above other topmost windows that come and go.
const T_TOP: usize = 1;
/// Glyph for its notices and settings.
const ICON: &str = "\u{E710}";
/// Windows that are never "the game": Brim, the shell and this.
const IGNORED: &[&str] = &["brim.exe", "brim-crosshair.exe", "explorer.exe", "shellexperiencehost.exe", "startmenuexperiencehost.exe", "searchhost.exe"];

struct State {
    hwnd: HWND,
    client: Client,
    inbox: Receiver<Value>,
    looks: Looks,
    path: PathBuf,
    /// The exe (lower case) of the last window in front that wasn't Brim or the shell, and that
    /// window.
    game: Option<String>,
    game_hwnd: HWND,
    shown: Option<(Look, i32, i32)>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn main() {
    // Only runs under Brim: started with the pipe's name, which nothing else knows.
    let Some(client) = Client::connect("crosshair", env!("CARGO_PKG_VERSION")) else { return };
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let path = client.data_dir().unwrap_or_else(|| ".".into()).join("settings.txt");
    let Ok(hwnd) = make_window() else { return };
    let (tx, inbox): (Sender<Value>, _) = channel();
    let target = hwnd.0 as isize;
    client.listen(move |msg| {
        let _ = tx.send(msg);
        unsafe {
            let _ = PostMessageW(Some(HWND(target as _)), WM_BRIM, WPARAM(0), LPARAM(0));
        }
    });
    let looks = Looks::load(&path);
    STATE.with(|s| *s.borrow_mut() = Some(State { hwnd, client, inbox, looks, path, game: None, game_hwnd: HWND::default(), shown: None }));
    unsafe {
        // Out of context: Windows tells us about foreground changes; nothing is loaded into games.
        let hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
        SetTimer(Some(hwnd), T_TOP, 1000, None);
        with(|s| {
            s.follow(GetForegroundWindow());
            s.refresh();
            s.send_options();
            let game = s.game.clone().unwrap_or_default();
            s.client.show(ICON, "Crosshair on", &game);
        });
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            DispatchMessageW(&msg);
        }
        let _ = UnhookWinEvent(hook);
    }
}

impl State {
    /// Notes which game is in front, ignoring Brim (its menu), the shell and windows we can't
    /// name.
    fn follow(&mut self, fg: HWND) {
        let Some(exe) = exe_of(fg) else { return };
        if IGNORED.contains(&exe.as_str()) {
            return;
        }
        let changed = self.game.as_deref() != Some(&exe);
        self.game = Some(exe);
        self.game_hwnd = fg;
        if changed {
            self.send_options();
        }
    }

    fn look(&self) -> Look {
        self.looks.for_game(self.game.as_deref())
    }

    fn visible(&self) -> bool {
        match self.looks.show {
            0 => true,
            1 => unsafe { fullscreen(GetForegroundWindow()) },
            _ => self.game.as_ref().is_some_and(|g| self.looks.games.contains_key(g)),
        }
    }

    /// Redraws it if its look or place changed, puts it back on top, and hides it when it
    /// shouldn't show.
    fn refresh(&mut self) {
        unsafe {
            if !self.visible() {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                self.shown = None;
                return;
            }
            let look = self.look();
            let (cx, cy) = centre(self.game_hwnd);
            if self.shown != Some((look, cx, cy)) {
                draw(self.hwnd, &look, cx, cy);
                self.shown = Some((look, cx, cy));
            }
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }

    /// Tells Brim the settings to show on its Add-ons page, for the look that's being edited.
    fn send_options(&self) {
        let game = self.game.as_deref();
        let own = game.is_some_and(|g| self.looks.games.contains_key(g));
        let l = self.looks.for_game(game);
        let label = match game {
            Some(g) => format!("Own look for {g}"),
            None => "Own look for the game in front".into(),
        };
        let items = [
            Opt::Choice { id: "show", label: "Show", choices: SHOW, index: self.looks.show },
            Opt::Toggle { id: "own", label: &label, on: own },
            Opt::Choice { id: "shape", label: "Shape", choices: SHAPES, index: l.shape },
            Opt::Choice { id: "colour", label: "Colour", choices: COLOURS, index: l.colour },
            Opt::Slider { id: "size", label: "Size", min: SIZE.0, max: SIZE.1, step: 1, value: l.size },
            Opt::Slider { id: "gap", label: "Gap", min: GAP.0, max: GAP.1, step: 1, value: l.gap },
            Opt::Slider { id: "thick", label: "Thickness", min: THICK.0, max: THICK.1, step: 1, value: l.thick },
            Opt::Toggle { id: "outline", label: "Outline", on: l.outline },
        ];
        let icons = ["\u{E890}", "\u{E7FC}", "\u{F158}", "\u{E790}", "\u{E740}", "\u{E9A6}", "\u{E76F}", "\u{E91F}"];
        let list: Vec<Value> = items.iter().zip(icons).map(|(o, i)| o.to_value(i)).collect();
        self.client.send(&obj(&[("type", "options".into()), ("items", list.into())]));
        let status = match (&self.game, own) {
            (Some(g), true) => format!("{g} has its own look"),
            _ => "Using the usual look".into(),
        };
        self.client.status(&status);
    }

    fn on_brim(&mut self, msg: Value) -> bool {
        match kind(&msg) {
            "quit" => return false,
            "set" => {
                let id = msg.str("id").unwrap_or("");
                let n = match msg.get("value") {
                    Some(Value::Bool(b)) => *b as i64,
                    _ => msg.int("value").unwrap_or(0),
                } as i32;
                let game = self.game.clone();
                match id {
                    "show" => self.looks.show = (n.max(0) as usize).min(SHOW.len() - 1),
                    "own" => match (&game, n != 0) {
                        (Some(g), true) => {
                            let usual = self.looks.default;
                            self.looks.games.entry(g.clone()).or_insert(usual);
                        }
                        (Some(g), false) => {
                            self.looks.games.remove(g);
                        }
                        _ => {}
                    },
                    _ => {
                        let l = self.looks.editing(game.as_deref());
                        match id {
                            "shape" => l.shape = (n.max(0) as usize).min(SHAPES.len() - 1),
                            "colour" => l.colour = (n.max(0) as usize).min(COLOURS.len() - 1),
                            "size" => l.size = n.clamp(SIZE.0, SIZE.1),
                            "gap" => l.gap = n.clamp(GAP.0, GAP.1),
                            "thick" => l.thick = n.clamp(THICK.0, THICK.1),
                            "outline" => l.outline = n != 0,
                            _ => {}
                        }
                    }
                }
                self.looks.save(&self.path);
                self.refresh();
                if id == "own" || id == "show" {
                    self.send_options();
                }
            }
            _ => {}
        }
        true
    }
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, hwnd: HWND, _: i32, _: i32, _: u32, _: u32) {
    with(|s| {
        s.follow(hwnd);
        s.refresh();
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_BRIM => {
            let keep = with(|s| {
                while let Ok(m) = s.inbox.try_recv() {
                    if !s.on_brim(m) {
                        return false;
                    }
                }
                true
            });
            if keep == Some(false) {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            with(|s| s.refresh());
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            with(|s| {
                s.shown = None;
                s.refresh();
            });
            LRESULT(0)
        }
        // Clicks go straight through to the game.
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn make_window() -> windows::core::Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: instance.into(), lpszClassName: w!("BrimCrosshair"), ..Default::default() };
        RegisterClassW(&wc);
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("BrimCrosshair"),
            w!("Brim crosshair"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
}

/// Puts the crosshair's pixels on screen, centred on (cx, cy).
fn draw(hwnd: HWND, look: &Look, cx: i32, cy: i32) {
    let (px, side) = look.pixels();
    let r = look.reach();
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: side, biHeight: -side, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        if let Ok(bmp) = CreateDIBSection(Some(mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u32, px.len());
            let old = SelectObject(mem, bmp.into());
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
            let at = POINT { x: cx - r, y: cy - r };
            let size = SIZE { cx: side, cy: side };
            let _ = UpdateLayeredWindow(hwnd, Some(screen), Some(&at), Some(&size), Some(mem), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
            SelectObject(mem, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    }
}

/// The centre of the screen the game is on (the primary screen before there is one).
fn centre(game: HWND) -> (i32, i32) {
    unsafe {
        let mon = if game.is_invalid() { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) } else { MonitorFromWindow(game, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let m = mi.rcMonitor;
        ((m.left + m.right) / 2, (m.top + m.bottom) / 2)
    }
}

/// The window covers its whole screen.
unsafe fn fullscreen(hwnd: HWND) -> bool {
    unsafe {
        let mut wr = RECT::default();
        if hwnd.is_invalid() || GetWindowRect(hwnd, &mut wr).is_err() {
            return false;
        }
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
        let m = mi.rcMonitor;
        wr.left <= m.left && wr.top <= m.top && wr.right >= m.right && wr.bottom >= m.bottom
    }
}

/// The file name of the process that owns `hwnd`, lower case.
fn exe_of(hwnd: HWND) -> Option<String> {
    unsafe {
        if hwnd.is_invalid() {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(process);
        ok.ok()?;
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        Some(path.rsplit('\\').next()?.to_lowercase())
    }
}
