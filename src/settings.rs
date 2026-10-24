//! `key=value` settings in `%LOCALAPPDATA%\Brim\settings.txt`.

use crate::shape::Shape;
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
    /// How long the pointer rests on the notch before it opens, in ms.
    pub hover_delay: u32,
    /// Outline of the notch.
    pub shape: Shape,
}

impl Default for Settings {
    fn default() -> Self {
        Self { minimal: false, mascot: false, auto_download: true, auto_install: false, version: String::new(), page: 0, hotkey: "Ctrl+Alt+B".into(), hover_delay: 250, shape: Shape::Pill }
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
                "hover_delay" => s.hover_delay = v.parse().map_or(s.hover_delay, |ms: u32| ms.min(2000)),
                "shape" => s.shape = Shape::parse(v),
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let text = format!(
            "minimal={}\nmascot={}\nauto_download={}\nauto_install={}\nversion={}\npage={}\nhotkey={}\nhover_delay={}\nshape={}\n",
            self.minimal as u8,
            self.mascot as u8,
            self.auto_download as u8,
            self.auto_install as u8,
            self.version,
            self.page,
            self.hotkey,
            self.hover_delay,
            self.shape.key()
        );
        save_text("settings.txt", &text);
    }
}
