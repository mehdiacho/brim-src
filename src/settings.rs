//! `key=value` settings in `%LOCALAPPDATA%\Brim\settings.txt`.

use crate::util::{data_dir, save_text};

#[derive(Clone, Debug)]
pub struct Settings {
    pub minimal: bool,
    /// Id of the chosen mascot pack; empty when the mascot is off.
    pub mascot: String,
    /// Fetch new releases in the background as soon as they are found (on unless turned off).
    pub auto_download: bool,
    /// Install a downloaded release by itself once the PC has been idle for a while.
    pub auto_install: bool,
    /// Version that last ran, to announce an update after it lands.
    pub version: String,
    /// Expanded-panel page shown last.
    pub page: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self { minimal: false, mascot: String::new(), auto_download: true, auto_install: false, version: String::new(), page: 0 }
    }
}

impl Settings {
    pub fn load() -> Self {
        match std::fs::read_to_string(data_dir().join("settings.txt")) {
            Ok(text) => Self::parse(&text),
            Err(_) => Self::default(),
        }
    }

    fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let on = v == "1";
            match k {
                "minimal" => s.minimal = on,
                "mascot" => s.mascot = mascot_id(v),
                "auto_download" => s.auto_download = on,
                "auto_install" => s.auto_install = on,
                "version" => s.version = v.to_string(),
                "page" => s.page = v.parse().unwrap_or(0),
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let text = format!(
            "minimal={}\nmascot={}\nauto_download={}\nauto_install={}\nversion={}\npage={}\n",
            self.minimal as u8, self.mascot, self.auto_download as u8, self.auto_install as u8, self.version, self.page
        );
        save_text("settings.txt", &text);
    }
}

/// The built-in eyes used to be a switch (`mascot=1`/`0`); both now mean off. Anything that isn't
/// a plain pack id is dropped too.
fn mascot_id(v: &str) -> String {
    let plain = v.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if v == "1" || v == "0" || !plain { String::new() } else { v.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mascot_setting_migrates() {
        assert_eq!(Settings::parse("mascot=1").mascot, "");
        assert_eq!(Settings::parse("mascot=0").mascot, "");
        assert_eq!(Settings::parse("mascot=").mascot, "");
        assert_eq!(Settings::parse("mascot=dot").mascot, "dot");
        assert_eq!(Settings::parse("mascot = blob-2 ").mascot, "blob-2");
        assert_eq!(Settings::parse("mascot=../x").mascot, "");
        assert_eq!(Settings::parse("minimal=1").mascot, "");
        let s = Settings::parse("minimal=1\nmascot=dot\npage=2\n");
        assert!(s.minimal);
        assert_eq!(s.mascot, "dot");
        assert_eq!(s.page, 2);
    }
}
