//! Brim's clips add-on: keeps the last stretch of the screen in memory, encoded by the GPU, and
//! saves it as an MP4 on a hotkey or from Brim. Nothing is written to disk until a save, and
//! nothing runs at all while it's switched off (Brim doesn't start it).
#![windows_subsystem = "windows"]

mod capture;
mod encode;
mod ring;
mod save;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use brim_addon::{Client, Opt, Value, kind, obj};
use ring::{Ring, SECOND};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::ID3D11Device;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
use windows::Win32::Media::MediaFoundation::{IMFMediaType, MF_VERSION, MFSTARTUP_LITE, MFStartup};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PWSTR, w};

const ICON: &str = "\u{E714}";
const WM_BRIM: u32 = WM_APP + 1;
const HOTKEY: i32 = 1;

const LENGTHS: &[&str] = &["15 s", "30 s", "1 min", "2 min"];
const LENGTH_SECS: &[i64] = &[15, 30, 60, 120];
const QUALITIES: &[&str] = &["720p 30", "1080p 60", "Screen size 60"];
const BITRATES: &[&str] = &["10 Mbps", "20 Mbps", "40 Mbps"];
const BITRATE_BPS: &[u32] = &[10_000_000, 20_000_000, 40_000_000];
const KEYS: &[&str] = &["Alt+F10", "Alt+F9", "Ctrl+Alt+S", "None"];

/// The add-on's settings, kept in its own folder.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Settings {
    length: usize,
    quality: usize,
    bitrate: usize,
    cursor: bool,
    /// Only keeps frames while a full-screen app (a game) is in front.
    fullscreen_only: bool,
    key: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { length: 1, quality: 1, bitrate: 1, cursor: false, fullscreen_only: true, key: 0 }
    }
}

impl Settings {
    fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let n: usize = v.trim().parse().unwrap_or(usize::MAX);
            match k.trim() {
                "length" if n < LENGTHS.len() => s.length = n,
                "quality" if n < QUALITIES.len() => s.quality = n,
                "bitrate" if n < BITRATES.len() => s.bitrate = n,
                "cursor" => s.cursor = n == 1,
                "fullscreen_only" => s.fullscreen_only = n == 1,
                "key" if n < KEYS.len() => s.key = n,
                _ => {}
            }
        }
        s
    }

    fn text(&self) -> String {
        format!(
            "length={}\nquality={}\nbitrate={}\ncursor={}\nfullscreen_only={}\nkey={}\n",
            self.length, self.quality, self.bitrate, self.cursor as u8, self.fullscreen_only as u8, self.key
        )
    }

    /// Lines and frames a second.
    fn shape(&self) -> (u32, u32) {
        match self.quality {
            0 => (720, 30),
            1 => (1080, 60),
            _ => (u32::MAX, 60),
        }
    }

    /// The ring's byte cap: the length at the bitrate, with room for the encoder overshooting.
    fn max_bytes(&self) -> usize {
        let secs = LENGTH_SECS[self.length] as usize + 2;
        BITRATE_BPS[self.bitrate] as usize / 8 * secs * 3 / 2
    }
}

/// What the capture thread is asked to do.
enum Command {
    Settings(Settings),
    Save,
    Quit,
}

/// What's kept between frames: the encoded stretch and the type it was encoded with.
struct Kept {
    ring: Ring,
    track: Option<IMFMediaType>,
}

fn main() {
    let Some(client) = Client::connect("clips", env!("CARGO_PKG_VERSION")) else { return };
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        if MFStartup(MF_VERSION, MFSTARTUP_LITE).is_err() {
            client.status("Media Foundation isn't available on this PC");
            return;
        }
    }
    let client = Arc::new(client);
    let path = client.data_dir().unwrap_or_else(|| ".".into()).join("settings.txt");
    let settings = Settings::parse(&std::fs::read_to_string(&path).unwrap_or_default());
    let Ok(hwnd) = make_window() else { return };
    let (tx, inbox): (Sender<Value>, Receiver<Value>) = channel();
    let target = hwnd.0 as isize;
    client.listen(move |msg| {
        let _ = tx.send(msg);
        unsafe {
            let _ = PostMessageW(Some(HWND(target as _)), WM_BRIM, WPARAM(0), LPARAM(0));
        }
    });
    let (cmd_tx, cmd_rx) = channel();
    let worker = {
        let client = client.clone();
        std::thread::spawn(move || run(client, settings, cmd_rx))
    };
    let mut app = App { client: client.clone(), settings, path, hwnd, commands: cmd_tx, last: Arc::new(Mutex::new(None)) };
    app.register_key();
    app.send_options();
    client.send(&obj(&[("type", "indicator".into()), ("on", true.into())]));
    unsafe {
        let mut msg = MSG::default();
        'outer: while GetMessageW(&mut msg, None, 0, 0).into() {
            match msg.message {
                WM_HOTKEY => app.save(),
                WM_BRIM => {
                    while let Ok(m) = inbox.try_recv() {
                        if !app.on_brim(m) {
                            break 'outer;
                        }
                    }
                }
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        }
        let _ = app.commands.send(Command::Quit);
        let _ = worker.join();
        let _ = DestroyWindow(hwnd);
    }
}

struct App {
    client: Arc<Client>,
    settings: Settings,
    path: PathBuf,
    hwnd: HWND,
    commands: Sender<Command>,
    /// The last clip saved, for its Open and Folder buttons.
    last: Arc<Mutex<Option<PathBuf>>>,
}

impl App {
    fn register_key(&self) {
        unsafe {
            let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY);
            let (mods, vk) = match self.settings.key {
                0 => (MOD_ALT, VK_F10),
                1 => (MOD_ALT, VK_F9),
                2 => (MOD_CONTROL | MOD_ALT, VIRTUAL_KEY(b'S' as u16)),
                _ => return,
            };
            if RegisterHotKey(Some(self.hwnd), HOTKEY, mods | MOD_NOREPEAT, vk.0 as u32).is_err() {
                self.client.status(&format!("{} is taken by another app; pick another key, or save from here", KEYS[self.settings.key]));
            }
        }
    }

    fn send_options(&self) {
        let s = &self.settings;
        let save = format!("Save the last {}", LENGTHS[s.length]);
        let items = [
            Opt::Action { id: "save", label: &save },
            Opt::Choice { id: "length", label: "Length", choices: LENGTHS, index: s.length },
            Opt::Choice { id: "quality", label: "Quality", choices: QUALITIES, index: s.quality },
            Opt::Choice { id: "bitrate", label: "Bitrate", choices: BITRATES, index: s.bitrate },
            Opt::Toggle { id: "fullscreen_only", label: "Only while a full-screen app is in front", on: s.fullscreen_only },
            Opt::Toggle { id: "cursor", label: "Show the pointer", on: s.cursor },
            Opt::Choice { id: "key", label: "Save key", choices: KEYS, index: s.key },
        ];
        let icons = ["\u{E74E}", "\u{E916}", "\u{E7F4}", "\u{E9D9}", "\u{E740}", "\u{E8B0}", "\u{E765}"];
        let list: Vec<Value> = items.iter().zip(icons).map(|(o, i)| o.to_value(i)).collect();
        self.client.send(&obj(&[("type", "options".into()), ("items", list.into())]));
    }

    fn save(&self) {
        let _ = self.commands.send(Command::Save);
    }

    fn on_brim(&mut self, msg: Value) -> bool {
        match kind(&msg) {
            "quit" => return false,
            "action" => match msg.str("id").unwrap_or("") {
                "save" => self.save(),
                "open" => open(self.last.lock().ok().and_then(|l| l.clone()), false),
                "folder" => open(self.last.lock().ok().and_then(|l| l.clone()), true),
                _ => {}
            },
            "set" => {
                let n = match msg.get("value") {
                    Some(Value::Bool(b)) => *b as usize,
                    _ => msg.int("value").unwrap_or(0).max(0) as usize,
                };
                let s = &mut self.settings;
                match msg.str("id").unwrap_or("") {
                    "length" => s.length = n.min(LENGTHS.len() - 1),
                    "quality" => s.quality = n.min(QUALITIES.len() - 1),
                    "bitrate" => s.bitrate = n.min(BITRATES.len() - 1),
                    "fullscreen_only" => s.fullscreen_only = n != 0,
                    "cursor" => s.cursor = n != 0,
                    "key" => s.key = n.min(KEYS.len() - 1),
                    _ => return true,
                }
                let _ = std::fs::write(&self.path, self.settings.text());
                self.register_key();
                let _ = self.commands.send(Command::Settings(self.settings));
                self.send_options();
            }
            _ => {}
        }
        true
    }
}

/// Opens a saved clip, or its folder with it selected.
fn open(clip: Option<PathBuf>, folder: bool) {
    let Some(clip) = clip else { return };
    unsafe {
        if folder {
            let args = HSTRING::from(format!("/select,\"{}\"", clip.display()));
            ShellExecuteW(None, w!("open"), w!("explorer.exe"), &args, None, SW_SHOWNORMAL);
        } else {
            ShellExecuteW(None, w!("open"), &HSTRING::from(clip.as_os_str()), None, None, SW_SHOWNORMAL);
        }
    }
}

/// Everything a capture needs, made together so a failure anywhere can start over cleanly.
struct Pipeline {
    capture: capture::Capture,
    encoder: encode::Encoder,
    fps: u32,
}

/// The device and encoder: the GPU's own encoder on its own adapter when there is one, else the
/// software encoder at 720p 30 (and it says so).
fn build(s: &Settings, monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> windows::core::Result<Pipeline> {
    let (max_h, fps) = s.shape();
    let bitrate = BITRATE_BPS[s.bitrate];
    let factory: Option<IDXGIFactory4> = unsafe { CreateDXGIFactory1().ok() };
    for found in encode::hardware() {
        let adapter: Option<IDXGIAdapter> = match (&factory, found.luid) {
            (Some(f), Some(luid)) => unsafe { f.EnumAdapterByLuid(luid).ok() },
            _ => None,
        };
        let Ok(device) = capture::device(adapter.as_ref()) else { continue };
        let Ok(cap) = capture::Capture::new(&device, monitor, max_h, s.cursor) else { continue };
        if let Ok(encoder) = encode::Encoder::new(&device, cap.out.0, cap.out.1, fps, bitrate, Some(&found)) {
            return Ok(Pipeline { capture: cap, encoder, fps });
        }
    }
    let device: ID3D11Device = capture::device(None)?;
    let cap = capture::Capture::new(&device, monitor, 720, s.cursor)?;
    let encoder = encode::Encoder::new(&device, cap.out.0, cap.out.1, 30, bitrate.min(10_000_000), None)?;
    Ok(Pipeline { capture: cap, encoder, fps: 30 })
}

/// The capture thread: frames at a steady rate into the encoder, its output into the ring, and
/// saves when asked.
fn run(client: Arc<Client>, mut settings: Settings, commands: Receiver<Command>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let kept = Arc::new(Mutex::new(Kept { ring: Ring::new(LENGTH_SECS[settings.length] * SECOND, settings.max_bytes()), track: None }));
    let saving = Arc::new(AtomicBool::new(false));
    let last_clip: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
    let mut pipeline: Option<Pipeline> = None;
    let mut monitor = foreground_monitor();
    let mut retry_at = Instant::now();
    let mut frames = 0i64;
    let mut repeat = None;
    loop {
        // Commands first, without waiting.
        loop {
            match commands.try_recv() {
                Ok(Command::Quit) | Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                Ok(Command::Settings(s)) => {
                    let rebuild = s.quality != settings.quality || s.bitrate != settings.bitrate || s.cursor != settings.cursor;
                    settings = s;
                    if let Ok(mut k) = kept.lock() {
                        k.ring.max_time = LENGTH_SECS[s.length] * SECOND;
                        k.ring.max_bytes = s.max_bytes();
                    }
                    if rebuild {
                        pipeline = None;
                        retry_at = Instant::now();
                    }
                }
                Ok(Command::Save) => start_save(&client, &kept, &saving, &last_clip, pipeline.as_ref()),
                Err(_) => break,
            }
        }
        if pipeline.is_none() && Instant::now() >= retry_at {
            if let Ok(mut k) = kept.lock() {
                k.ring.clear();
                k.track = None;
            }
            match build(&settings, monitor) {
                Ok(p) => {
                    let how = if p.encoder.hardware() { format!("on {}", p.encoder.name) } else { "with the software encoder (no GPU encoder answered), which uses CPU".into() };
                    client.status(&format!("Keeping the last {} at {}×{} {} fps, {how}", LENGTHS[settings.length], p.capture.out.0, p.capture.out.1, p.fps));
                    frames = 0;
                    repeat = None;
                    pipeline = Some(p);
                }
                Err(e) => {
                    client.status(&format!("Can't capture the screen: {}", e.message()));
                    retry_at = Instant::now() + Duration::from_secs(3);
                }
            }
        }
        let Some(p) = pipeline.as_mut() else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let tick = Instant::now();
        let wanted = !settings.fullscreen_only || fullscreen_in_front();
        let mut failed = false;
        // Output first: the hardware encoder asks for the next frame once it's taken.
        let mut out = Vec::new();
        if p.encoder.drain(&mut |s| out.push(s)).is_err() {
            failed = true;
        }
        if !out.is_empty() {
            if let Ok(mut k) = kept.lock() {
                if k.track.is_none() {
                    k.track = p.encoder.output_type().ok();
                }
                for s in out {
                    k.ring.push(s);
                }
            }
        }
        if wanted {
            match p.capture.frame() {
                Ok(Some(t)) => repeat = Some(t),
                Ok(None) => {}
                Err(_) => failed = true,
            }
            // A steady rate: an unchanged screen repeats the last frame.
            if let Some(t) = &repeat {
                let pts = frames * SECOND / p.fps as i64;
                if p.encoder.feed(t, pts).is_err() {
                    failed = true;
                }
                frames += 1;
            }
        }
        if failed {
            // The screen changed size, the GPU reset or the monitor went: start over.
            pipeline = None;
            monitor = foreground_monitor();
            retry_at = Instant::now() + Duration::from_millis(500);
            continue;
        }
        let period = Duration::from_nanos(1_000_000_000 / p.fps as u64);
        if let Some(rest) = period.checked_sub(tick.elapsed()) {
            std::thread::sleep(rest);
        }
    }
}

/// Snapshots the ring and writes it out on a thread of its own. A save while one is still
/// writing is dropped, so two never share a file.
fn start_save(client: &Arc<Client>, kept: &Arc<Mutex<Kept>>, saving: &Arc<AtomicBool>, last: &Arc<Mutex<Option<PathBuf>>>, pipeline: Option<&Pipeline>) {
    if saving.swap(true, Ordering::AcqRel) {
        return;
    }
    let (samples, track) = match kept.lock() {
        Ok(k) => (k.ring.snapshot(), k.track.clone()),
        Err(_) => (Vec::new(), None),
    };
    let (Some(track), false) = (track, samples.is_empty()) else {
        client.show(ICON, "Nothing to save yet", "Clips keeps frames while it's on");
        saving.store(false, Ordering::Release);
        return;
    };
    let thumb = pipeline.and_then(|p| p.capture.thumbnail(256));
    let app = foreground_app().unwrap_or_else(|| "Screen".into());
    let (client, saving, last) = (client.clone(), saving.clone(), last.clone());
    let track = Track(track);
    std::thread::spawn(move || {
        let track = track;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let done = clips_dir().and_then(|dir| {
            let path = save::free_name(&dir, &format!("{app} {}", stamp()));
            save::save(&samples, &track.0, &path).map(|_| path).map_err(|e| e.message())
        });
        match done {
            Ok(path) => {
                let secs = samples.last().map_or(0, |s| (s.pts + s.dur) / SECOND);
                let image = thumb.and_then(|(px, w, h)| save::jpeg(&px, w, h).ok()).map(|j| brim_addon::base64::encode(&j));
                let mut msg = obj(&[
                    ("type", "show".into()),
                    ("icon", ICON.into()),
                    ("text", "Clip saved".into()),
                    ("detail", format!("{secs} s of {app}").into()),
                    ("actions", vec![obj(&[("id", "open".into()), ("label", "Open".into())]), obj(&[("id", "folder".into()), ("label", "Folder".into())])].into()),
                ]);
                if let Some(image) = image {
                    msg.set("image", image);
                }
                client.send(&msg);
                if let Ok(mut l) = last.lock() {
                    *l = Some(path);
                }
            }
            Err(e) => {
                client.show(ICON, "Couldn't save the clip", &e);
            }
        }
        saving.store(false, Ordering::Release);
    });
}

/// A media type handed to the saving thread. Media Foundation's types are free-threaded.
struct Track(IMFMediaType);
unsafe impl Send for Track {}

/// `Videos\Brim clips`, made if need be.
fn clips_dir() -> Result<PathBuf, String> {
    let videos = unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Videos, KF_FLAG_DEFAULT, None).map_err(|e| e.message())?;
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        PathBuf::from(s)
    };
    let dir = videos.join("Brim clips");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// The local time as `yyyy-mm-dd hh.mm.ss`.
fn stamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}.{:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// The app in front, by its exe's name (`Game` for `game.exe`), safe for a file name.
fn foreground_app() -> Option<String> {
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(process);
        ok.ok()?;
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        let stem = Path::new(&path).file_stem()?.to_string_lossy().to_string();
        Some(file_safe(&stem))
    }
}

fn file_safe(name: &str) -> String {
    let s: String = name.chars().filter(|c| !r#"<>:"/\|?*"#.contains(*c) && !c.is_control()).take(40).collect();
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => "Screen".into(),
    }
}

/// The monitor the app in front is on.
fn foreground_monitor() -> windows::Win32::Graphics::Gdi::HMONITOR {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) } else { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) }
    }
}

/// The window in front covers its whole screen (and isn't the desktop).
fn fullscreen_in_front() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() || hwnd == GetDesktopWindow() || hwnd == GetShellWindow() {
            return false;
        }
        let mut wr = RECT::default();
        if GetWindowRect(hwnd, &mut wr).is_err() {
            return false;
        }
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
        let m = mi.rcMonitor;
        wr.left <= m.left && wr.top <= m.top && wr.right >= m.right && wr.bottom >= m.bottom
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn make_window() -> windows::core::Result<HWND> {
    unsafe {
        let instance = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)?;
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: instance.into(), lpszClassName: w!("BrimClips"), ..Default::default() };
        RegisterClassW(&wc);
        // A message-only window: it holds the hotkey and is never seen.
        CreateWindowExW(WINDOW_EX_STYLE::default(), w!("BrimClips"), w!("Brim clips"), WINDOW_STYLE::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(instance.into()), None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        let s = Settings { length: 3, quality: 0, bitrate: 2, cursor: true, fullscreen_only: false, key: 2 };
        assert_eq!(Settings::parse(&s.text()), s);
    }

    #[test]
    fn bad_settings_fall_back() {
        let s = Settings::parse("length=9\nquality=x\nkey=-1\n");
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn the_cap_fits_the_length() {
        let s = Settings::default();
        // 30 s at 20 Mbps is 75 MB; the cap leaves room above that.
        assert!(s.max_bytes() > 75_000_000 && s.max_bytes() < 150_000_000);
    }

    /// The whole pipeline on the screen for a few seconds, into a file in temp. Captures the
    /// screen, so it's not run by default: `cargo test --release -p brim-clips -- --ignored`.
    #[test]
    #[ignore]
    fn records_and_saves_the_screen() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_LITE).unwrap();
        }
        let s = Settings { fullscreen_only: false, ..Settings::default() };
        let p = build(&s, foreground_monitor()).unwrap();
        record(p, &s, "brim-clips-test.mp4");
    }

    /// The software encoder's path, as on a PC without a GPU encoder.
    #[test]
    #[ignore]
    fn records_with_the_software_encoder() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_LITE).unwrap();
        }
        let s = Settings { fullscreen_only: false, ..Settings::default() };
        let device = capture::device(None).unwrap();
        let capture = capture::Capture::new(&device, foreground_monitor(), 720, false).unwrap();
        let encoder = encode::Encoder::new(&device, capture.out.0, capture.out.1, 30, 10_000_000, None).unwrap();
        record(Pipeline { capture, encoder, fps: 30 }, &s, "brim-clips-test-sw.mp4");
    }

    fn record(mut p: Pipeline, s: &Settings, name: &str) {
        eprintln!("encoder: {} (hardware {}), {}x{} at {}", p.encoder.name, p.encoder.hardware(), p.capture.out.0, p.capture.out.1, p.fps);
        let mut ring = Ring::new(30 * SECOND, s.max_bytes());
        let mut repeat = None;
        let start = Instant::now();
        let mut frames = 0i64;
        let mut fed = 0;
        while start.elapsed() < Duration::from_secs(3) {
            let tick = Instant::now();
            if let Some(t) = p.capture.frame().unwrap() {
                repeat = Some(t);
            }
            // Output first: the hardware encoder asks for the next frame once it's taken.
            p.encoder.drain(&mut |x| ring.push(x)).unwrap();
            if let Some(t) = &repeat {
                fed += p.encoder.feed(t, frames * SECOND / p.fps as i64).unwrap() as i32;
                frames += 1;
            }
            if let Some(rest) = Duration::from_nanos(1_000_000_000 / p.fps as u64).checked_sub(tick.elapsed()) {
                std::thread::sleep(rest);
            }
        }
        std::thread::sleep(Duration::from_millis(200));
        p.encoder.drain(&mut |x| ring.push(x)).unwrap();
        let snap = ring.snapshot();
        eprintln!("frames {frames}, fed {fed}, kept {}, span {} ms", snap.len(), ring.span() / 10_000);
        assert!(snap[0].key && ring.span() > 2 * SECOND);
        let path = std::env::temp_dir().join(name);
        let _ = std::fs::remove_file(&path);
        save::save(&snap, &p.encoder.output_type().unwrap(), &path).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() > 10_000);
        let (px, w, h) = p.capture.thumbnail(256).unwrap();
        assert!(w == 256 && h > 0 && px.len() == (w * h * 4) as usize);
        eprintln!("saved {}", path.display());
    }

    #[test]
    fn names_are_file_safe() {
        assert_eq!(file_safe("eldenring"), "Eldenring");
        assert_eq!(file_safe("a:b?c"), "Abc");
        assert_eq!(file_safe(""), "Screen");
    }
}
