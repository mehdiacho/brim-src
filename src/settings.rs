//! `key=value` settings in `%LOCALAPPDATA%\Brim\settings.txt`.

use crate::bubble::ToastStyle;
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
}

impl Default for Settings {
    fn default() -> Self {
        Self { minimal: false, mascot: false, auto_download: true, auto_install: false, version: String::new(), page: 0, hotkey: "Ctrl+Alt+B".into(), shape: Shape::Pill, ears: false, roundness: Roundness::Round, banners: false, toast_style: ToastStyle::Notch, lyrics_view: false }
    }
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Self::default();
        let Ok(text) = std::fs::read_to_string(data_dir().join("settings.txt")) else {
            return s;
        };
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
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let text = format!(
            "minimal={}\nmascot={}\nauto_download={}\nauto_install={}\nversion={}\npage={}\nhotkey={}\nshape={}\nears={}\nroundness={}\nbanners={}\ntoast_style={}\nlyrics_view={}\n",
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
            self.lyrics_view as u8
        );
        save_text("settings.txt", &text);
    }
}
