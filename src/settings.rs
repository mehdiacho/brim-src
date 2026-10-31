//! `key=value` settings in `%LOCALAPPDATA%\Brim\settings.txt`.

use crate::bubble::ToastStyle;
use crate::together::Together;
use crate::gfx::Font;
use crate::modules::{Kind, Prefs, Slot};
use crate::shape::{Roundness, Shape};
use crate::util::{data_dir, save_text};

#[derive(Clone, Debug)]
pub struct Settings {
    pub minimal: bool,
    pub mascot: bool,
    /// Fetch new releases in the background as soon as they are found (on unless turned off).
    pub auto_download: bool,
    /// Install a downloaded release by itself once the PC has been idle for a while.
    pub auto_install: bool,
    /// Version that last ran, to announce an update after it lands.
    pub version: String,
    /// Expanded-panel page shown last.
    pub page: usize,
    /// Shortcut that hides and shows Brim.
    pub hotkey: String,
    /// Outline of the notch: its shape, Nusa's ears at the top corners, and how round it is.
    pub shape: Shape,
    pub ears: bool,
    pub roundness: Roundness,
    /// Turn Windows' banners off for the apps Brim shows, so each notification shows once.
    pub banners: bool,
    /// How a new notification appears: in the notch, under a bell, or split off beside or below.
    pub toast_style: ToastStyle,
    /// The Media page shows the song's lyrics in a column beside the player.
    pub lyrics_view: bool,
    /// What the collapsed bar shows: the battery (and its percentage), the time (and the date),
    /// and the turning record while music plays.
    pub bar_battery: bool,
    pub bar_percent: bool,
    pub bar_time: bool,
    pub bar_date: bool,
    pub bar_record: bool,
    /// The song's progress also runs along the live notch's edge (the record's ring shows it
    /// anyway).
    pub bar_rim: bool,
    /// How much wider than usual the notch is, DIPs (below zero, narrower): the open panel by
    /// this much, and the bar spreads its parts apart by it (it never gets narrower than what it
    /// holds). Kept between `BAR_WIDTH_MIN` and `BAR_WIDTH_MAX`.
    pub bar_width: i32,
    /// How the focus timer shows while music plays: stacked under it, split off, or taking turns.
    pub together: Together,
    /// Typeface for the notch, the open panel and the lyrics.
    pub font: Font,
    /// What opens the resting notch: the pointer arriving on it, or only a click.
    pub open_on: OpenOn,
    /// Holding Ctrl by itself turns even the open panel see-through and click-through.
    pub peek: bool,
    /// The edge of the screen the notch is on, and where along it: its centre's distance from the
    /// edge's middle, as a fraction of the edge's length (0 is the middle).
    pub notch_edge: crate::edge::Edge,
    pub notch_x: f32,
    /// Dragged into a corner, the notch floats there as an island; otherwise it wraps round the
    /// corner on its way to the next edge.
    pub corner_island: bool,
    /// How much taller than usual the bar is, DIPs (below zero, shorter). Kept between
    /// `BAR_HEIGHT_MIN` and `BAR_HEIGHT_MAX`.
    pub bar_height: i32,
    /// The bar's corner radius in DIPs, or -1 for the Corners preset (`roundness`).
    pub corner: i32,
    /// The modules that are on and their slots in the bar, and each module's own settings.
    pub modules: Vec<(Kind, Slot)>,
    pub prefs: Prefs,
    /// The notifications page is kept across restarts (encrypted for this Windows account).
    pub keep_history: bool,
    /// Add-ons switched on, by id (`addons::CATALOG`).
    pub addons: Vec<String>,
    /// Which of the other live activities show: a download arriving, a call (the mic or camera
    /// in use) and a recording (screen capture in use).
    pub live_downloads: bool,
    pub live_calls: bool,
    pub live_recording: bool,
    /// The focus timer's lengths and rounds (`focus_min`, `short_min`, `long_min`, `focus_rounds`).
    pub timer: crate::pomodoro::Plan,
}

impl Default for Settings {
    fn default() -> Self {
        Self { minimal: false, mascot: false, auto_download: true, auto_install: false, version: String::new(), page: 0, hotkey: "Ctrl+Alt+B".into(), shape: Shape::Pill, ears: false, roundness: Roundness::Round, banners: false, toast_style: ToastStyle::Notch, lyrics_view: false, bar_battery: true, bar_percent: false, bar_time: true, bar_date: false, bar_record: true, bar_rim: false, bar_width: 0, together: Together::Stacked, font: Font::SegoeVariable, open_on: OpenOn::Hover, peek: true, notch_edge: crate::edge::Edge::Top, notch_x: 0.0, corner_island: false, bar_height: 0, corner: -1, modules: Vec::new(), prefs: Prefs::new(), keep_history: true, addons: Vec::new(), live_downloads: true, live_calls: true, live_recording: true, timer: crate::pomodoro::Plan::default() }
    }
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read_to_string(data_dir().join("settings.txt")).map_or_else(|_| Self::default(), |t| Self::parse(&t))
    }

    pub(crate) fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let on = v == "1";
            match k {
                "minimal" => s.minimal = on,
                "mascot" => s.mascot = on,
                "auto_download" => s.auto_download = on,
                "auto_install" => s.auto_install = on,
                "version" => s.version = v.to_string(),
                "page" => s.page = v.parse().unwrap_or(0),
                "hotkey" if !v.is_empty() => s.hotkey = v.to_string(),
                "shape" => {
                    s.shape = Shape::parse(v);
                    // "nusa" was the pill with ears before ears were their own option.
                    s.ears |= v == "nusa";
                }
                "ears" => s.ears = on,
                "roundness" => s.roundness = Roundness::parse(v),
                "banners" => s.banners = on,
                "toast_style" => s.toast_style = ToastStyle::parse(v),
                "lyrics_view" => s.lyrics_view = on,
                "bar_battery" => s.bar_battery = on,
                "bar_percent" => s.bar_percent = on,
                "bar_time" => s.bar_time = on,
                "bar_date" => s.bar_date = on,
                "bar_record" => s.bar_record = on,
                "bar_rim" => s.bar_rim = on,
                "bar_width" => s.bar_width = tidy_width(v.parse().unwrap_or(0)),
                "together" => s.together = Together::parse(v),
                "font" => s.font = Font::parse(v),
                "open_on" => s.open_on = OpenOn::parse(v),
                "notch_edge" => s.notch_edge = crate::edge::Edge::parse(v),
                "notch_x" => s.notch_x = v.parse::<f32>().ok().filter(|x| x.is_finite()).unwrap_or(0.0).clamp(-0.5, 0.5),
                "peek" => s.peek = on,
                "corner_island" => s.corner_island = on,
                "live_downloads" => s.live_downloads = on,
                "live_calls" => s.live_calls = on,
                "live_recording" => s.live_recording = on,
                "focus_min" => s.timer.focus = v.parse().unwrap_or(s.timer.focus),
                "short_min" => s.timer.short = v.parse().unwrap_or(s.timer.short),
                "long_min" => s.timer.long = v.parse().unwrap_or(s.timer.long),
                "focus_rounds" => s.timer.rounds = v.parse().unwrap_or(s.timer.rounds),
                "addons" => s.addons = v.split(',').map(str::trim).filter(|id| !id.is_empty()).map(String::from).collect(),
                "keep_history" => s.keep_history = on,
                "bar_height" => s.bar_height = tidy_height(v.parse().unwrap_or(0)),
                "corner" => s.corner = v.parse::<i32>().unwrap_or(-1).clamp(-1, CORNER_MAX),
                "modules" => s.modules = crate::modules::parse_list(v),
                _ if k.starts_with("mod.") => {
                    s.prefs.insert(k.to_string(), v.to_string());
                }
                _ => {}
            }
        }
        // A hand-edited settings.txt still gives lengths Settings offers.
        s.timer = s.timer.tidy();
        s
    }

    /// DIPs the window reaches past its usual width on the right, for a bubble beside the notch.
    pub fn extra_width(&self) -> f32 {
        self.toast_style.extra_width().max(self.together.extra_width())
    }

    /// The lines of settings.txt.
    pub(crate) fn text(&self) -> String {
        let text = format!(
            "minimal={}\nmascot={}\nauto_download={}\nauto_install={}\nversion={}\npage={}\nhotkey={}\nshape={}\nears={}\nroundness={}\nbanners={}\ntoast_style={}\nlyrics_view={}\nbar_battery={}\nbar_percent={}\nbar_time={}\nbar_date={}\nbar_record={}\nbar_rim={}\nbar_width={}\ntogether={}\nfont={}\nopen_on={}\npeek={}\nnotch_edge={}\nnotch_x={}\ncorner_island={}\nbar_height={}\ncorner={}\nmodules={}\nkeep_history={}\naddons={}\nlive_downloads={}\nlive_calls={}\nlive_recording={}\nfocus_min={}\nshort_min={}\nlong_min={}\nfocus_rounds={}\n",
            self.minimal as u8,
            self.mascot as u8,
            self.auto_download as u8,
            self.auto_install as u8,
            self.version,
            self.page,
            self.hotkey,
            self.shape.key(),
            self.ears as u8,
            self.roundness.key(),
            self.banners as u8,
            self.toast_style.key(),
            self.lyrics_view as u8,
            self.bar_battery as u8,
            self.bar_percent as u8,
            self.bar_time as u8,
            self.bar_date as u8,
            self.bar_record as u8,
            self.bar_rim as u8,
            self.bar_width,
            self.together.key(),
            self.font.key(),
            self.open_on.key(),
            self.peek as u8,
            self.notch_edge.key(),
            self.notch_x,
            self.corner_island as u8,
            self.bar_height,
            self.corner,
            crate::modules::list_key(&self.modules),
            self.keep_history as u8,
            self.addons.join(","),
            self.live_downloads as u8,
            self.live_calls as u8,
            self.live_recording as u8,
            self.timer.focus,
            self.timer.short,
            self.timer.long,
            self.timer.rounds
        );
        let mut text = text;
        for (k, v) in &self.prefs {
            text.push_str(&format!("{k}={v}\n"));
        }
        text
    }

    /// Write settings.txt, and let the settings window show the change.
    pub fn save(&self) {
        save_text("settings.txt", &self.text());
        crate::settings_app::changed();
    }

    pub fn bar_battery_index(&self) -> usize {
        if !self.bar_battery { 0 } else if self.bar_percent { 2 } else { 1 }
    }

    pub fn next_bar_battery(&mut self) {
        let i = (self.bar_battery_index() + 1) % BAR_BATTERY_LABELS.len();
        (self.bar_battery, self.bar_percent) = (i > 0, i == 2);
    }

    pub fn bar_clock_index(&self) -> usize {
        match (self.bar_time, self.bar_date) {
            (false, false) => 0,
            (true, false) => 1,
            _ => 2,
        }
    }

    pub fn next_bar_clock(&mut self) {
        let i = (self.bar_clock_index() + 1) % BAR_CLOCK_LABELS.len();
        (self.bar_time, self.bar_date) = (i > 0, i == 2);
    }
}

/// What opens the resting notch.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpenOn {
    /// The pointer arriving on it (when there's nothing to click beneath), or a push on the top edge.
    Hover,
    /// Only a click on it; the pointer arriving lights it up a little.
    Click,
}

impl OpenOn {
    pub fn parse(s: &str) -> Self {
        if s == "click" { OpenOn::Click } else { OpenOn::Hover }
    }

    pub fn key(self) -> &'static str {
        match self {
            OpenOn::Hover => "hover",
            OpenOn::Click => "click",
        }
    }

    pub const LABELS: &'static [&'static str] = &["Hover", "Click"];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn next(self) -> Self {
        match self {
            OpenOn::Hover => OpenOn::Click,
            OpenOn::Click => OpenOn::Hover,
        }
    }
}

/// The width setting's range and step, DIPs. The panel can't grow past what the window holds
/// with the lyrics column open, nor shrink so far that the pages' columns crowd.
pub const BAR_WIDTH_MIN: i32 = -20;
pub const BAR_WIDTH_MAX: i32 = 60;
pub const BAR_WIDTH_STEP: i32 = 10;

/// A width on a step and in range.
pub fn tidy_width(w: i32) -> i32 {
    ((w as f32 / BAR_WIDTH_STEP as f32).round() as i32 * BAR_WIDTH_STEP).clamp(BAR_WIDTH_MIN, BAR_WIDTH_MAX)
}

/// The height setting's range and step, DIPs, on the bar's usual 26.
pub const BAR_HEIGHT_MIN: i32 = -6;
pub const BAR_HEIGHT_MAX: i32 = 10;
pub const BAR_HEIGHT_STEP: i32 = 2;
/// The largest corner radius the studio offers; past half the bar's height it changes nothing.
pub const CORNER_MAX: i32 = 18;

pub fn tidy_height(h: i32) -> i32 {
    ((h as f32 / BAR_HEIGHT_STEP as f32).round() as i32 * BAR_HEIGHT_STEP).clamp(BAR_HEIGHT_MIN, BAR_HEIGHT_MAX)
}

/// The bar's battery and clock, each one menu choice over its two switches.
pub const BAR_BATTERY_LABELS: &[&str] = &["Off", "Icon", "Icon and %"];
pub const BAR_CLOCK_LABELS: &[&str] = &["Off", "Time", "Date and time"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_choices_cycle_through_every_option() {
        let mut s = Settings::default();
        assert_eq!((s.bar_battery_index(), s.bar_clock_index()), (1, 1));
        let battery: Vec<_> = (0..3).map(|_| {
            s.next_bar_battery();
            (s.bar_battery, s.bar_percent)
        }).collect();
        assert_eq!(battery, [(true, true), (false, false), (true, false)]);
        let clock: Vec<_> = (0..3).map(|_| {
            s.next_bar_clock();
            (s.bar_time, s.bar_date)
        }).collect();
        assert_eq!(clock, [(true, true), (false, false), (true, false)]);
    }

    #[test]
    fn fonts_round_trip_and_cycle() {
        let mut f = Font::default();
        for _ in 0..Font::LABELS.len() {
            assert_eq!(Font::parse(f.key()), f);
            f = f.next();
        }
        assert_eq!(f, Font::default());
        assert_eq!(Font::parse("nonsense"), Font::SegoeVariable);
    }

    #[test]
    fn open_on_round_trips() {
        for o in [OpenOn::Hover, OpenOn::Click] {
            assert_eq!(OpenOn::parse(o.key()), o);
            assert_eq!(o.next().next(), o);
        }
        assert_eq!(OpenOn::LABELS[OpenOn::Click.index()], "Click");
        // Anything unknown, including no line at all, keeps the old behaviour.
        assert_eq!(OpenOn::parse(""), OpenOn::Hover);
        assert!(Settings::default().peek);
    }

    #[test]
    fn studio_settings_round_trip() {
        let mut s = Settings::default();
        assert_eq!((s.bar_height, s.corner), (0, -1));
        s.bar_height = tidy_height(7);
        s.corner = 4;
        s.modules = vec![(Kind::Network, Slot::Left), (Kind::Stopwatch, Slot::Right)];
        s.prefs.insert("mod.weather.place".into(), "Lyon".into());
        let back = Settings::parse(&s.text());
        assert_eq!((back.bar_height, back.corner, back.modules.clone()), (8, 4, s.modules.clone()));
        assert_eq!(back.prefs.get("mod.weather.place").map(String::as_str), Some("Lyon"));
        assert_eq!((tidy_height(-99), tidy_height(99)), (BAR_HEIGHT_MIN, BAR_HEIGHT_MAX));
    }

    #[test]
    fn widths_snap_to_a_step_in_range() {
        let got = [tidy_width(0), tidy_width(14), tidy_width(15), tidy_width(-99), tidy_width(500)];
        assert_eq!(got, [0, 10, 20, BAR_WIDTH_MIN, BAR_WIDTH_MAX]);
    }
}

