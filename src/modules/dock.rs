//! The dock: a few pinned apps, files or folders, shown in the bar by their shell icons. The
//! paths are typed in the studio, `;` between them. Launching them from the bar waits for
//! clickable modules (issue #1), so for now it's a row of icons.

use super::{Face, Module, Prefs, dim, image};

/// The most it shows.
pub const MAX: usize = 6;

pub struct Dock {
    items: Vec<String>,
}

impl Dock {
    pub fn load(prefs: &Prefs) -> Self {
        Self { items: parse_items(prefs.get("mod.dock.items").map_or("", String::as_str)) }
    }
}

/// `C:\Windows\notepad.exe; "X:\Projects"` as a list: trimmed, unquoted, no repeats, at most
/// `MAX`.
pub fn parse_items(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in s.split([';', '\n']) {
        let item = item.trim().trim_matches('"').trim();
        if !item.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(item)) && out.len() < MAX {
            out.push(item.to_string());
        }
    }
    out
}

impl Module for Dock {
    fn poll(&mut self) -> bool {
        false
    }

    fn face(&self) -> Face {
        if self.items.is_empty() {
            return vec![dim("Dock")];
        }
        self.items.iter().map(image).collect()
    }

    fn save(&self, prefs: &mut Prefs) {
        prefs.insert("mod.dock.items".into(), self.items.join(";"));
    }

    fn note(&self) -> Option<String> {
        self.items.is_empty().then(|| "Add apps, files or folders".into())
    }

    fn field(&self) -> Option<(&'static str, String)> {
        Some(("Apps, files or folders, with ; between them", self.items.join("; ")))
    }

    fn set_field(&mut self, s: String) {
        self.items = parse_items(&s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_parse_tidily() {
        let items = parse_items(r#" C:\Windows\notepad.exe ; "X:\Projects" ;; c:\windows\NOTEPAD.EXE; shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"#);
        assert_eq!(items, [r"C:\Windows\notepad.exe", r"X:\Projects", r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"]);
        assert_eq!(parse_items("a;b;c;d;e;f;g;h").len(), MAX);
        assert!(parse_items(" ; ").is_empty());
        let mut prefs = Prefs::new();
        Dock { items }.save(&mut prefs);
        assert_eq!(Dock::load(&prefs).face().len(), 3);
    }
}
