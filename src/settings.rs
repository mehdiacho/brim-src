//! `key=value` settings in `%LOCALAPPDATA%\Notch\settings.txt`.

use crate::util::data_dir;

#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub minimal: bool,
    pub mascot: bool,
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Self::default();
        let Ok(text) = std::fs::read_to_string(data_dir().join("settings.txt")) else {
            return s;
        };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let on = v.trim() == "1";
            match k.trim() {
                "minimal" => s.minimal = on,
                "mascot" => s.mascot = on,
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let text = format!("minimal={}\nmascot={}\n", self.minimal as u8, self.mascot as u8);
        let _ = std::fs::write(data_dir().join("settings.txt"), text);
    }
}
