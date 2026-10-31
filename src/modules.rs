//! Modules: small things the bar shows beside the battery and the clock, picked in the notch
//! studio (`docs/notes/notch-studio.md`). A module that's off doesn't exist; one that's on is
//! polled once a second and only asks for a frame when its text changes.

use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2, MIB_IF_TYPE_LOOPBACK};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

pub mod battery;
pub mod clipboard;
pub mod dock;
pub mod gpu;
pub mod media;
pub mod mic;

/// Each module's own settings, as the `mod.<kind>.<key>=value` lines of settings.txt.
pub type Prefs = BTreeMap<String, String>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Stopwatch,
    System,
    Network,
    Calendar,
    Weather,
    Gpu,
    Battery,
    Media,
    Mic,
    Clipboard,
    Dock,
}

impl Kind {
    /// In the order the Modules view lists them.
    pub const ALL: [Kind; 11] = [Kind::Stopwatch, Kind::System, Kind::Network, Kind::Calendar, Kind::Weather, Kind::Gpu, Kind::Battery, Kind::Media, Kind::Mic, Kind::Clipboard, Kind::Dock];

    pub fn key(self) -> &'static str {
        match self {
            Kind::Stopwatch => "stopwatch",
            Kind::System => "system",
            Kind::Network => "network",
            Kind::Calendar => "calendar",
            Kind::Weather => "weather",
            Kind::Gpu => "gpu",
            Kind::Battery => "battery",
            Kind::Media => "media",
            Kind::Mic => "mic",
            Kind::Clipboard => "clipboard",
            Kind::Dock => "dock",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.key() == s)
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Stopwatch => "Stopwatch",
            Kind::System => "CPU & RAM",
            Kind::Network => "Network",
            Kind::Calendar => "Calendar",
            Kind::Weather => "Weather",
            Kind::Gpu => "GPU",
            Kind::Battery => "Battery",
            Kind::Media => "Now playing",
            Kind::Mic => "Microphone",
            Kind::Clipboard => "Clipboard",
            Kind::Dock => "Dock",
        }
    }

    /// What it does, for the Modules view while it's off.
    pub fn hint(self) -> &'static str {
        match self {
            Kind::Stopwatch => "Time anything",
            Kind::System => "Processor and memory",
            Kind::Network => "Download and upload",
            Kind::Calendar => "Next event, from an iCal link",
            Kind::Weather => "Temperature and sky",
            Kind::Gpu => "Graphics load and memory",
            Kind::Battery => "Time left and charge rate",
            Kind::Media => "Song and artist",
            Kind::Mic => "In use, and Windows' mute",
            Kind::Clipboard => "Recent copies, in memory only",
            Kind::Dock => "Pinned apps and folders",
        }
    }

    /// A new module of this kind, with its saved settings.
    pub fn make(self, prefs: &Prefs) -> Box<dyn Module> {
        match self {
            Kind::Stopwatch => Box::new(Stopwatch::load(prefs)),
            Kind::System => Box::new(System::default()),
            Kind::Network => Box::new(Network::default()),
            Kind::Calendar => Box::new(crate::feeds::Calendar::load(prefs)),
            Kind::Weather => Box::new(crate::feeds::Weather::load(prefs)),
            Kind::Gpu => Box::new(gpu::Gpu::new()),
            Kind::Battery => Box::new(battery::Battery::default()),
            Kind::Media => Box::new(media::Media::default()),
            Kind::Mic => Box::new(mic::Mic::default()),
            Kind::Clipboard => Box::new(clipboard::Clipboard::new()),
            Kind::Dock => Box::new(dock::Dock::load(prefs)),
        }
    }
}

/// Where in the bar a module sits: before the battery, or after the clock.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    Left,
    Right,
}

impl Slot {
    pub fn key(self) -> &'static str {
        match self {
            Slot::Left => "left",
            Slot::Right => "right",
        }
    }

    pub fn parse(s: &str) -> Option<Slot> {
        match s {
            "left" => Some(Slot::Left),
            "right" => Some(Slot::Right),
            _ => None,
        }
    }

    /// Off, then left, then right, then off again.
    pub fn next(slot: Option<Slot>) -> Option<Slot> {
        match slot {
            None => Some(Slot::Left),
            Some(Slot::Left) => Some(Slot::Right),
            Some(Slot::Right) => None,
        }
    }

    pub fn label(slot: Option<Slot>) -> &'static str {
        match slot {
            None => "Off",
            Some(Slot::Left) => "Left",
            Some(Slot::Right) => "Right",
        }
    }
}

/// The saved list of modules that are on, `stopwatch:right,system:left`.
pub fn parse_list(s: &str) -> Vec<(Kind, Slot)> {
    let mut list: Vec<(Kind, Slot)> = Vec::new();
    for item in s.split(',') {
        let Some((k, slot)) = item.trim().split_once(':') else { continue };
        if let (Some(k), Some(slot)) = (Kind::parse(k), Slot::parse(slot))
            && !list.iter().any(|e| e.0 == k)
        {
            list.push((k, slot));
        }
    }
    list
}

pub fn list_key(list: &[(Kind, Slot)]) -> String {
    list.iter().map(|(k, s)| format!("{}:{}", k.key(), s.key())).collect::<Vec<_>>().join(",")
}

/// How a run of a module's face is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    /// The value: white, in the bar's bold face.
    Bright,
    /// A label: grey.
    Dim,
    /// A Segoe Fluent icon.
    Glyph,
    /// A file's or an app's icon from the shell; the text is its path.
    Image,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Run {
    pub text: String,
    pub tone: Tone,
}

/// What a module shows: runs drawn left to right with a little space between them.
pub type Face = Vec<Run>;

pub fn bright(s: impl Into<String>) -> Run {
    Run { text: s.into(), tone: Tone::Bright }
}

pub fn dim(s: impl Into<String>) -> Run {
    Run { text: s.into(), tone: Tone::Dim }
}

pub fn glyph(s: &'static str) -> Run {
    Run { text: s.into(), tone: Tone::Glyph }
}

pub fn image(path: impl Into<String>) -> Run {
    Run { text: path.into(), tone: Tone::Image }
}

/// `s` cut to `n` characters, with an ellipsis when it was longer.
pub fn clip(s: &str, n: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= n {
        return s.to_string();
    }
    s.chars().take(n.saturating_sub(1)).collect::<String>().trim_end().to_string() + "\u{2026}"
}

pub trait Module {
    /// Called once a second while it's on and Brim isn't hidden. True when what it shows
    /// changed: the only time the notch redraws for it.
    fn poll(&mut self) -> bool;
    /// What it shows now.
    fn face(&self) -> Face;
    /// The widest it will be, so a number ticking over doesn't make the bar breathe.
    fn room(&self) -> Face {
        self.face()
    }
    /// Write its own settings.
    fn save(&self, _prefs: &mut Prefs) {}
    /// The stopwatch, for its buttons on the Modules view.
    fn stopwatch(&mut self) -> Option<&mut Stopwatch> {
        None
    }
    /// Running on its own (the stopwatch), for its play or pause button.
    fn ticking(&self) -> bool {
        false
    }
    /// The clipboard history, for the window's clipboard messages and its list in the studio.
    fn clipboard(&mut self) -> Option<&mut clipboard::Clipboard> {
        None
    }
    /// The clipboard history's entries, newest first, for its list in the studio.
    fn clips(&self) -> Option<&[String]> {
        None
    }
    /// A line for the Modules view under its name, when its face isn't enough (what to set up,
    /// or what went wrong).
    fn note(&self) -> Option<String> {
        None
    }
    /// The one thing typed in for it (the calendar's link, the weather's place): what the field
    /// asks for, and what's in it now.
    fn field(&self) -> Option<(&'static str, String)> {
        None
    }
    fn set_field(&mut self, _s: String) {}
}

/// The modules that are on, in their slots.
#[derive(Default)]
pub struct Modules {
    on: Vec<(Kind, Slot, Box<dyn Module>)>,
}

impl Modules {
    pub fn new(list: &[(Kind, Slot)], prefs: &Prefs) -> Self {
        Self { on: list.iter().map(|&(k, s)| (k, s, k.make(prefs))).collect() }
    }

    pub fn slot(&self, k: Kind) -> Option<Slot> {
        self.on.iter().find(|e| e.0 == k).map(|e| e.1)
    }

    /// Move a module to `slot`, making it if it was off, and saving and dropping it if it's
    /// turned off.
    pub fn set(&mut self, k: Kind, slot: Option<Slot>, prefs: &mut Prefs) {
        let at = self.on.iter().position(|e| e.0 == k);
        match (at, slot) {
            (Some(i), Some(s)) => self.on[i].1 = s,
            (Some(i), None) => {
                let (_, _, m) = self.on.remove(i);
                m.save(prefs);
            }
            (None, Some(s)) => self.on.push((k, s, k.make(prefs))),
            (None, None) => {}
        }
    }

    /// None is on.
    pub fn is_empty(&self) -> bool {
        self.on.is_empty()
    }

    pub fn list(&self) -> Vec<(Kind, Slot)> {
        self.on.iter().map(|e| (e.0, e.1)).collect()
    }

    /// Poll every module that's on; true if any changed.
    pub fn poll(&mut self) -> bool {
        self.on.iter_mut().fold(false, |changed, e| e.2.poll() | changed)
    }

    pub fn save(&self, prefs: &mut Prefs) {
        for e in &self.on {
            e.2.save(prefs);
        }
    }

    pub fn get(&self, k: Kind) -> Option<&dyn Module> {
        self.on.iter().find(|e| e.0 == k).map(|e| e.2.as_ref())
    }

    pub fn get_mut(&mut self, k: Kind) -> Option<&mut Box<dyn Module>> {
        self.on.iter_mut().find(|e| e.0 == k).map(|e| &mut e.2)
    }

    /// The modules in `slot`, in order.
    pub fn in_slot(&self, slot: Slot) -> impl Iterator<Item = (Kind, &dyn Module)> {
        self.on.iter().filter(move |e| e.1 == slot).map(|e| (e.0, e.2.as_ref()))
    }
}

fn unix_ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn pref_u64(prefs: &Prefs, key: &str) -> u64 {
    prefs.get(key).and_then(|v| v.parse().ok()).unwrap_or(0)
}

/// A stopwatch that keeps running across restarts: the time banked before its last pause, and
/// when it was last started (wall-clock, so a restart can pick it up).
pub struct Stopwatch {
    banked: Duration,
    since: Option<SystemTime>,
    shown: u64,
}

impl Stopwatch {
    fn load(prefs: &Prefs) -> Self {
        let since = pref_u64(prefs, "mod.stopwatch.since");
        let since = (since > 0).then(|| UNIX_EPOCH + Duration::from_millis(since));
        let mut s = Self { banked: Duration::from_millis(pref_u64(prefs, "mod.stopwatch.banked")), since, shown: 0 };
        s.shown = s.elapsed().as_secs();
        s
    }

    pub fn elapsed(&self) -> Duration {
        self.banked + self.since.map_or(Duration::ZERO, |t| SystemTime::now().duration_since(t).unwrap_or_default())
    }

    pub fn running(&self) -> bool {
        self.since.is_some()
    }

    /// Start it, or pause it with the time so far banked.
    pub fn toggle(&mut self) {
        if self.running() {
            self.banked = self.elapsed();
            self.since = None;
        } else {
            self.since = Some(SystemTime::now());
        }
    }

    pub fn reset(&mut self) {
        self.banked = Duration::ZERO;
        self.since = self.since.map(|_| SystemTime::now());
        self.shown = 0;
    }
}

/// `m:ss`, or `h:mm:ss` from an hour.
pub fn stopwatch_text(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

impl Module for Stopwatch {
    fn poll(&mut self) -> bool {
        let secs = self.elapsed().as_secs();
        std::mem::replace(&mut self.shown, secs) != secs
    }

    fn face(&self) -> Face {
        vec![glyph("\u{E916}"), bright(stopwatch_text(self.shown))]
    }

    fn room(&self) -> Face {
        let wide = if self.shown >= 3600 { "8:88:88" } else { "88:88" };
        vec![glyph("\u{E916}"), bright(wide)]
    }

    fn save(&self, prefs: &mut Prefs) {
        prefs.insert("mod.stopwatch.banked".into(), self.banked.as_millis().to_string());
        prefs.insert("mod.stopwatch.since".into(), self.since.map_or(0, unix_ms).to_string());
    }

    fn stopwatch(&mut self) -> Option<&mut Stopwatch> {
        Some(self)
    }

    fn ticking(&self) -> bool {
        self.running()
    }
}

/// CPU use since the last poll and memory in use, in whole percent.
#[derive(Default)]
pub struct System {
    /// (idle, total) processor time at the last poll, 100 ns units.
    last: Option<(u64, u64)>,
    cpu: u32,
    ram: u32,
}

fn ticks(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}

/// Busy share of the processor between two (idle, total) readings, in percent. Kernel time
/// includes idle time, so total is kernel plus user.
pub fn cpu_percent(before: (u64, u64), after: (u64, u64)) -> u32 {
    let idle = after.0.saturating_sub(before.0);
    let total = after.1.saturating_sub(before.1);
    if total == 0 { 0 } else { ((total.saturating_sub(idle)) as f64 * 100.0 / total as f64).round().min(100.0) as u32 }
}

impl Module for System {
    fn poll(&mut self) -> bool {
        let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        let now = unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok().map(|_| (ticks(idle), ticks(kernel) + ticks(user)));
        let cpu = match (self.last, now) {
            (Some(before), Some(after)) => cpu_percent(before, after),
            _ => self.cpu,
        };
        self.last = now;
        let mut mem = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        let ram = if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_ok() { mem.dwMemoryLoad } else { self.ram };
        let changed = (cpu, ram) != (self.cpu, self.ram);
        (self.cpu, self.ram) = (cpu, ram);
        changed
    }

    fn face(&self) -> Face {
        vec![dim("CPU"), bright(format!("{}%", self.cpu)), dim("RAM"), bright(format!("{}%", self.ram))]
    }

    fn room(&self) -> Face {
        vec![dim("CPU"), bright("100%"), dim("RAM"), bright("100%")]
    }
}

/// Bytes a second down and up, across the network adapters that are up.
#[derive(Default)]
pub struct Network {
    /// (received, sent, when) at the last poll.
    last: Option<(u64, u64, Instant)>,
    down: String,
    up: String,
}

/// Octets received and sent so far by the hardware interfaces that are up (no loopback, no
/// filter drivers, which would count the same traffic again).
fn octets() -> Option<(u64, u64)> {
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table).is_err() || table.is_null() {
            return None;
        }
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let mut sum = (0u64, 0u64);
        for r in rows {
            let flags = r.InterfaceAndOperStatusFlags._bitfield;
            let (hardware, filter) = (flags & 1 != 0, flags & 2 != 0);
            if hardware && !filter && r.Type != MIB_IF_TYPE_LOOPBACK && r.OperStatus == IfOperStatusUp {
                sum.0 += r.InOctets;
                sum.1 += r.OutOctets;
            }
        }
        FreeMibTable(table as _);
        Some(sum)
    }
}

/// A rate in bytes a second, short: `0K`, `12K`, `1.2M`, `34M`, `1.2G`.
pub fn rate_text(bps: f64) -> String {
    let k = bps / 1000.0;
    if k < 999.5 {
        format!("{:.0}K", k)
    } else if k < 9_950.0 {
        format!("{:.1}M", k / 1000.0)
    } else if k < 999_500.0 {
        format!("{:.0}M", k / 1000.0)
    } else {
        format!("{:.1}G", k / 1_000_000.0)
    }
}

impl Module for Network {
    fn poll(&mut self) -> bool {
        let Some((rx, tx)) = octets() else { return false };
        let now = Instant::now();
        let last = self.last.replace((rx, tx, now));
        let Some((rx0, tx0, then)) = last else { return false };
        let secs = (now - then).as_secs_f64().max(0.2);
        let down = rate_text(rx.saturating_sub(rx0) as f64 / secs);
        let up = rate_text(tx.saturating_sub(tx0) as f64 / secs);
        let changed = down != self.down || up != self.up;
        (self.down, self.up) = (down, up);
        changed
    }

    fn face(&self) -> Face {
        let show = |s: &str| if s.is_empty() { "0K".to_string() } else { s.to_string() };
        vec![dim("\u{2193}"), bright(show(&self.down)), dim("\u{2191}"), bright(show(&self.up))]
    }

    fn room(&self) -> Face {
        vec![dim("\u{2193}"), bright("888K"), dim("\u{2191}"), bright("888K")]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_lists_round_trip_and_skip_junk() {
        let list = parse_list("stopwatch:right, system:left,nonsense:left,network:middle,stopwatch:left");
        assert_eq!(list, [(Kind::Stopwatch, Slot::Right), (Kind::System, Slot::Left)]);
        assert_eq!(parse_list(&list_key(&list)), list);
        assert!(parse_list("").is_empty());
        for k in Kind::ALL {
            assert_eq!(Kind::parse(k.key()), Some(k));
        }
    }

    #[test]
    fn slots_cycle_off_left_right() {
        let mut s = None;
        let seen: Vec<_> = (0..3).map(|_| {
            s = Slot::next(s);
            Slot::label(s)
        }).collect();
        assert_eq!(seen, ["Left", "Right", "Off"]);
    }

    #[test]
    fn off_modules_do_not_exist() {
        let mut prefs = Prefs::new();
        let mut m = Modules::new(&[(Kind::System, Slot::Left)], &prefs);
        m.set(Kind::Stopwatch, Some(Slot::Right), &mut prefs);
        assert_eq!(m.list(), [(Kind::System, Slot::Left), (Kind::Stopwatch, Slot::Right)]);
        m.set(Kind::System, None, &mut prefs);
        m.set(Kind::Stopwatch, None, &mut prefs);
        assert!(m.list().is_empty() && m.get(Kind::System).is_none());
        // Turning the stopwatch off saved where it was.
        assert_eq!(prefs.get("mod.stopwatch.since").map(String::as_str), Some("0"));
    }

    #[test]
    fn stopwatch_banks_time_across_pauses_and_restarts() {
        let mut prefs = Prefs::new();
        prefs.insert("mod.stopwatch.banked".into(), "61000".into());
        let mut s = Stopwatch::load(&prefs);
        assert!(!s.running());
        assert_eq!(stopwatch_text(s.elapsed().as_secs()), "1:01");
        s.toggle();
        assert!(s.running() && s.elapsed() >= Duration::from_secs(61));
        // A start ten seconds ago, saved and loaded again, still counts those seconds.
        s.since = Some(SystemTime::now() - Duration::from_secs(10));
        s.save(&mut prefs);
        let mut again = Stopwatch::load(&prefs);
        assert_eq!(again.elapsed().as_secs(), 71);
        again.toggle();
        assert!(!again.running());
        assert_eq!(again.elapsed().as_secs(), 71);
        again.reset();
        assert_eq!(again.elapsed(), Duration::ZERO);
        assert_eq!(stopwatch_text(3725), "1:02:05");
    }

    #[test]
    fn cpu_and_rates_read_sensibly() {
        assert_eq!(cpu_percent((100, 1000), (150, 1100)), 50);
        assert_eq!(cpu_percent((100, 1000), (100, 1000)), 0);
        assert_eq!([rate_text(0.0), rate_text(12_300.0), rate_text(1_234_000.0), rate_text(34_000_000.0), rate_text(1.2e9)], ["0K", "12K", "1.2M", "34M", "1.2G"]);
    }
}
