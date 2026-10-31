//! What each section of the settings window shows: its rows, built from a snapshot of Brim's
//! state, and the id each row sends back. The ids are the tray's own (`tray::ID_*`), so a row
//! does exactly what the old tray item did.

use crate::bubble::ToastStyle;
use crate::edge::Edge;
use crate::gfx::Font;
use crate::menu::Item;
use crate::modules::{Kind, Slot};
use crate::settings::*;
use crate::shape::{Roundness, Shape};
use crate::together::Together;
use crate::tray::*;
use crate::update::Status;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Notch,
    Bar,
    Live,
    Notifications,
    Lyrics,
    Look,
    Modules,
    Addons,
    Phone,
    Updates,
    About,
}

impl Section {
    pub const ALL: [Section; 11] = [
        Section::Notch,
        Section::Bar,
        Section::Live,
        Section::Notifications,
        Section::Lyrics,
        Section::Look,
        Section::Modules,
        Section::Addons,
        Section::Phone,
        Section::Updates,
        Section::About,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Section::Notch => "Notch",
            Section::Bar => "Bar items",
            Section::Live => "Live activities",
            Section::Notifications => "Notifications",
            Section::Lyrics => "Lyrics",
            Section::Look => "Look",
            Section::Modules => "Studio modules",
            Section::Addons => "Add-ons",
            Section::Phone => "Phone",
            Section::Updates => "Updates",
            Section::About => "About & feedback",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Section::Notch => "\u{F158}",
            Section::Bar => "\u{E823}",
            Section::Live => "\u{E916}",
            Section::Notifications => "\u{EA8F}",
            Section::Lyrics => "\u{E8D6}",
            Section::Look => "\u{E790}",
            Section::Modules => "\u{E771}",
            Section::Addons => "\u{EA86}",
            Section::Phone => "\u{E8EA}",
            Section::Updates => "\u{E895}",
            Section::About => "\u{E946}",
        }
    }
}

/// One line of a section. Every row but `Group` and `Info` is a card with a control on its right.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// A heading over the cards that follow.
    Group(String),
    Switch { id: u32, icon: &'static str, label: String, note: String, on: bool },
    /// Every option at once, the current one lit. A pick sends `id` once per step round the cycle
    /// (as the tray's item did), or `id` with `base + option` when `base` is set.
    Choice { id: u32, icon: &'static str, label: String, note: String, options: Vec<String>, index: usize, base: Option<i32> },
    Slider { id: u32, icon: &'static str, label: String, note: String, min: i32, max: i32, step: i32, value: i32 },
    /// A button; `value` is text shown beside it, and `send` goes with `id` when it's pressed.
    Button { id: u32, icon: &'static str, label: String, note: String, button: String, value: String, send: i32 },
    /// A module's one typed setting (the calendar's link, the weather's place).
    Field { kind: Kind, label: String, placeholder: String, text: String },
    /// A card of plain text.
    Info { icon: &'static str, label: String, note: String },
}

/// A clipboard entry's preview is wiped when its row goes, as the history wipes the entry.
impl Drop for Row {
    fn drop(&mut self) {
        if let Row::Button { id: ID_CLIP, label, .. } = self {
            crate::modules::clipboard::wipe(label);
        }
    }
}

impl Row {
    /// Takes the keyboard (and is listed for screen readers).
    pub fn focusable(&self) -> bool {
        !matches!(self, Row::Group(_) | Row::Info { .. })
    }

    pub fn label(&self) -> &str {
        match self {
            Row::Group(l) => l,
            Row::Switch { label, .. } | Row::Choice { label, .. } | Row::Slider { label, .. } | Row::Button { label, .. } | Row::Field { label, .. } | Row::Info { label, .. } => label,
        }
    }

    pub fn note(&self) -> &str {
        match self {
            Row::Switch { note, .. } | Row::Choice { note, .. } | Row::Slider { note, .. } | Row::Button { note, .. } | Row::Info { note, .. } => note,
            Row::Field { placeholder, .. } => placeholder,
            Row::Group(_) => "",
        }
    }
}

/// Sent from the settings window only (the tray's ids are 1–99; 110–119 are this window's).
pub const ID_SETTINGS: u32 = 110;
pub const ID_PAUSE: u32 = 111;
pub const ID_BAR_HEIGHT: u32 = 112;
pub const ID_CORNER: u32 = 113;
/// A module's slot: the value is its place in `Kind::ALL` times three, plus off, left or right.
pub const ID_MODULE_SLOT: u32 = 114;
pub const ID_LYRICS_VIEW: u32 = 115;
/// A Corners preset by its place in `Roundness::LABELS`; it also clears a radius of your own.
pub const ID_ROUNDNESS_SET: u32 = 116;
/// Empties the clipboard history.
pub const ID_CLIPS_CLEAR: u32 = 117;
/// Puts a clipboard history entry back on the clipboard: the value is its `clipboard::key`, so
/// the right one goes back however the history has moved since. Above the add-ons' ids.
pub const ID_CLIP: u32 = 0x20000;
/// The most clipboard entries listed.
pub const CLIPS_SHOWN: usize = 12;

/// A module as the window shows it.
#[derive(Clone, Default)]
pub struct ModuleView {
    pub slot: Option<Slot>,
    /// Its typed setting: what it asks for, and what's there now.
    pub field: Option<(&'static str, String)>,
    /// A line under its name when its face isn't enough (setup hints, what went wrong).
    pub note: Option<String>,
    /// The clipboard history, newest first.
    pub clips: Option<Clips>,
}

/// The clipboard entries the window lists: each one's key and its preview on one short line,
/// wiped when they go, as the history wipes its entries.
#[derive(Clone, Default)]
pub struct Clips(pub Vec<(u32, String)>);

impl Drop for Clips {
    fn drop(&mut self) {
        for (_, preview) in &mut self.0 {
            crate::modules::clipboard::wipe(preview);
        }
    }
}

/// What the rows are built from, copied out of the app so the rows can be built (and tested)
/// without it.
#[derive(Clone)]
pub struct Snapshot {
    pub settings: Settings,
    pub hidden: bool,
    pub autostart: bool,
    pub paused: bool,
    pub update: Status,
    /// The paired phones, in the order they were paired.
    pub phones: Vec<crate::companion::Paired>,
    /// The Add-ons page's items, as the add-on host lists them.
    pub addons: Vec<Item>,
    /// Each module, in `Kind::ALL`'s order.
    pub modules: Vec<(Kind, ModuleView)>,
    /// The bar's corner radius right now, DIPs, for the slider while the preset is in charge.
    pub corner_now: i32,
}

fn opts(labels: &[&str]) -> Vec<String> {
    labels.iter().map(|l| l.to_string()).collect()
}

fn switch(id: u32, icon: &'static str, label: &str, note: &str, on: bool) -> Row {
    Row::Switch { id, icon, label: label.into(), note: note.into(), on }
}

fn choice(id: u32, icon: &'static str, label: &str, note: &str, labels: &[&str], index: usize) -> Row {
    Row::Choice { id, icon, label: label.into(), note: note.into(), options: opts(labels), index, base: None }
}

fn button(id: u32, icon: &'static str, label: &str, note: &str, button: &str) -> Row {
    Row::Button { id, icon, label: label.into(), note: note.into(), button: button.into(), value: String::new(), send: 0 }
}

/// A clip on one short line: its first line, cut at 80 characters. Built in place, so the only
/// copy made is the one returned (and wiped with its row).
pub fn one_line(s: &str) -> String {
    let first = s.trim().lines().next().unwrap_or("");
    let mut cut = String::with_capacity(first.len().min(320) + 3);
    cut.extend(first.chars().take(80));
    if cut.len() < s.trim().len() {
        cut.push('…');
    }
    cut
}

fn group(name: &str) -> Row {
    Row::Group(name.into())
}

fn edge_name(e: Edge) -> &'static str {
    match e {
        Edge::Top => "Top edge",
        Edge::Bottom => "Bottom edge",
        Edge::Left => "Left edge",
        Edge::Right => "Right edge",
        Edge::TopLeft => "Top-left corner",
        Edge::TopRight => "Top-right corner",
        Edge::BottomLeft => "Bottom-left corner",
        _ => "Bottom-right corner",
    }
}

pub fn rows(section: Section, v: &Snapshot) -> Vec<Row> {
    let s = &v.settings;
    match section {
        Section::Notch => vec![
            group("Shape"),
            choice(ID_SHAPE, "\u{F158}", "Shape", "The resting notch's outline", Shape::LABELS, s.shape.index()),
            switch(ID_EARS, "\u{E7C3}", "Flared ears", "Curves out into the screen's edge at the top corners", s.ears),
            // With a radius of your own, no preset is lit.
            Row::Choice {
                id: ID_ROUNDNESS_SET,
                icon: "\u{E7F4}",
                label: "Corners".into(),
                note: if s.corner >= 0 { "A radius of your own is in use; pick one to go back" } else { "How round the bar's corners are" }.into(),
                options: opts(Roundness::LABELS),
                index: if s.corner >= 0 { Roundness::LABELS.len() } else { s.roundness.index() },
                base: Some(0),
            },
            Row::Slider { id: ID_CORNER, icon: "\u{E7F4}", label: "Corner radius".into(), note: "DIPs, for exactly the corners you want".into(), min: 0, max: CORNER_MAX, step: 1, value: if s.corner >= 0 { s.corner } else { v.corner_now.clamp(0, CORNER_MAX) } },
            group("Size"),
            Row::Slider { id: ID_BAR_WIDTH, icon: "\u{E740}", label: "Width".into(), note: "Wider or narrower than usual, DIPs".into(), min: BAR_WIDTH_MIN, max: BAR_WIDTH_MAX, step: BAR_WIDTH_STEP, value: s.bar_width },
            Row::Slider { id: ID_BAR_HEIGHT, icon: "\u{E7C3}", label: "Height".into(), note: "Taller or shorter than usual, DIPs".into(), min: BAR_HEIGHT_MIN, max: BAR_HEIGHT_MAX, step: BAR_HEIGHT_STEP, value: s.bar_height },
            group("Position"),
            Row::Button { id: ID_MOVE, icon: "\u{E7C2}", label: "Move the notch".into(), note: "Or triple-click and hold it, then drag it along any edge".into(), button: "Move".into(), value: edge_name(s.notch_edge).into(), send: 0 },
            switch(ID_CORNER_ISLAND, "\u{E737}", "Islands in corners", "Dragged into a corner, it floats there instead of wrapping round", s.corner_island),
            button(ID_STUDIO, "\u{E771}", "Notch studio", "A true-size preview of the bar, in the open notch", "Open"),
            group("Behaviour"),
            choice(ID_OPEN_ON, "\u{E7C9}", "Open on", "What opens the resting notch", OpenOn::LABELS, s.open_on.index()),
            switch(ID_PEEK, "\u{E890}", "Hold Ctrl to see through", "Holding Ctrl alone makes even the open panel click-through", s.peek),
            switch(ID_HIDE, "\u{ED1A}", "Hide Brim", &format!("Shortcut: {}", s.hotkey), v.hidden),
            switch(ID_AUTOSTART, "\u{E7E8}", "Start with Windows", "", v.autostart),
        ],
        Section::Bar => vec![
            group("In the resting bar"),
            choice(ID_BAR_BATTERY, "\u{E83F}", "Battery", "", BAR_BATTERY_LABELS, s.bar_battery_index()),
            choice(ID_BAR_CLOCK, "\u{E823}", "Clock", "", BAR_CLOCK_LABELS, s.bar_clock_index()),
            group("While music plays"),
            switch(ID_BAR_RECORD, "\u{E8D6}", "Turning record", "The album art spins, with the song's progress round it", s.bar_record),
            switch(ID_BAR_RIM, "\u{E9D2}", "Progress along the edge", "A thin line along the notch's rim", s.bar_rim),
        ],
        Section::Live => vec![
            group("Show"),
            switch(ID_LIVE_DOWNLOADS, "\u{E896}", "Downloads", "A file arriving in your Downloads folder", s.live_downloads),
            switch(ID_LIVE_CALLS, "\u{E720}", "Calls", "While an app uses the microphone or camera", s.live_calls),
            switch(ID_LIVE_RECORDING, "\u{E7C8}", "Screen recording", "While an app captures the screen", s.live_recording),
            group("Together"),
            choice(ID_TOGETHER, "\u{E916}", "Several at once", "How the focus timer shows while music plays", Together::LABELS, s.together.index()),
        ],
        Section::Notifications => vec![
            group("Showing"),
            choice(ID_TOAST_STYLE, "\u{E8BD}", "New notifications", "Where a new one appears", ToastStyle::LABELS, s.toast_style.index()),
            switch(ID_BANNERS, "\u{EA8F}", "Hide Windows banners", "Each notification shows once, in the notch", s.banners),
            switch(ID_PAUSE, "\u{E769}", "Pause notifications", "Until you turn it off or Brim restarts; calls and alarms still come through", v.paused),
            group("History"),
            switch(ID_KEEP_HISTORY, "\u{E81C}", "Keep notification history", "Kept across restarts, encrypted for your Windows account", s.keep_history),
        ],
        Section::Lyrics => vec![
            group("Lyrics"),
            switch(ID_LYRICS_VIEW, "\u{E8D6}", "Lyrics beside the player", "Splits the Media page for the song's synced lyrics, from LRCLIB", s.lyrics_view),
        ],
        Section::Look => vec![
            group("Text"),
            choice(ID_FONT, "\u{E8D2}", "Font", "For the notch, the open panel and the lyrics", Font::LABELS, s.font.index()),
            group("Character"),
            switch(ID_MASCOT, "\u{E76E}", "Mascot", "Eyes in the resting notch", s.mascot),
            switch(ID_MINIMAL, "\u{E73F}", "Minimal notch", "Hide the resting notch until something happens", s.minimal),
        ],
        Section::Modules => {
            let mut rows = vec![group("In the bar")];
            for (i, (k, m)) in v.modules.iter().enumerate() {
                let index = match m.slot {
                    None => 0,
                    Some(Slot::Left) => 1,
                    Some(Slot::Right) => 2,
                };
                let labels = [Slot::label(None), Slot::label(Some(Slot::Left)), Slot::label(Some(Slot::Right))];
                let note = m.note.clone().unwrap_or_else(|| k.hint().into());
                rows.push(Row::Choice { id: ID_MODULE_SLOT, icon: "\u{E771}", label: k.name().into(), note, options: opts(&labels), index, base: Some(i as i32 * 3) });
                if let (Some(_), Some((ask, text))) = (m.slot, &m.field) {
                    rows.push(Row::Field { kind: *k, label: format!("{} · {}", k.name(), ask), placeholder: (*ask).into(), text: text.clone() });
                }
            }
            if let Some(clips) = v.modules.iter().find_map(|(_, m)| m.slot.and(m.clips.as_ref())) {
                rows.push(group("Clipboard history"));
                rows.push(Row::Info { icon: "\u{E72E}", label: "Kept in memory only, never saved; passwords are skipped".into(), note: String::new() });
                for (key, preview) in clips.0.iter().take(CLIPS_SHOWN) {
                    rows.push(Row::Button { id: ID_CLIP, icon: "\u{E77F}", label: preview.clone(), note: String::new(), button: "Copy".into(), value: String::new(), send: *key as i32 });
                }
                if !clips.0.is_empty() {
                    rows.push(button(ID_CLIPS_CLEAR, "\u{E74D}", "Clear the history", "", "Clear"));
                }
            }
            rows
        }
        Section::Addons => addon_rows(&v.addons),
        Section::Phone if v.phones.is_empty() => vec![group("Android"), button(ID_PAIR_PHONE, "\u{E8EA}", "Pair a phone", "Shows your phone's notifications, battery and music in the notch", "Pair…")],
        Section::Phone => phone_rows(&v.phones, s.phone_clipboard),
        Section::Updates => {
            let mut rows = vec![group("This version")];
            let (id, label, action) = match &v.update {
                Status::Ready(r, _) => (ID_INSTALL, format!("Brim {} is ready", r.version), "Install"),
                Status::Available(r) => (ID_DOWNLOAD, format!("Brim {} is available", r.version), "Get it"),
                Status::Downloading(r) => (0, format!("Downloading Brim {}…", r.version), ""),
                Status::Idle => (ID_CHECK, format!("Brim {}", env!("CARGO_PKG_VERSION")), "Check for updates"),
            };
            rows.push(if id == 0 { Row::Info { icon: "\u{E896}", label, note: String::new() } } else { button(id, "\u{E895}", &label, "", action) });
            rows.extend([
                group("Automatically"),
                switch(ID_AUTO_DOWNLOAD, "\u{E896}", "Download updates", "As soon as one is found", s.auto_download),
                switch(ID_AUTO_INSTALL, "\u{E777}", "Install updates", "Once the PC has been idle for a while", s.auto_install),
            ]);
            rows
        }
        Section::About => vec![
            group("Brim"),
            Row::Info { icon: "\u{E946}", label: format!("Brim {} · beta", env!("CARGO_PKG_VERSION")), note: "A living notch for Windows. Free and open source (MIT).".into() },
            button(ID_ABOUT, "\u{E774}", "Website", "mehdiacho.tech/brim", "Open"),
            group("Feedback"),
            button(ID_FEEDBACK, "\u{ED15}", "Send feedback", "Goes straight to Mehdi, with your Brim version and Windows build", "Write…"),
        ],
    }
}

/// The Phone section once a phone is paired. With several, one is picked as primary (#66).
fn phone_rows(phones: &[crate::companion::Paired], clipboard: bool) -> Vec<Row> {
    let several = phones.len() > 1;
    let mut rows = vec![group("Paired")];
    for p in phones {
        let note = if several && p.primary { "Primary phone" } else { "Notifications, battery and media from your phone" };
        rows.push(Row::Info { icon: "\u{E8EA}", label: p.status.clone(), note: note.into() });
    }
    if several {
        rows.push(Row::Choice {
            id: ID_PRIMARY_PHONE,
            icon: "\u{E734}",
            label: "Primary phone".into(),
            note: "Its music shows and its banners go first; the clipboard goes to it".into(),
            options: phones.iter().map(|p| p.name.clone()).collect(),
            index: phones.iter().position(|p| p.primary).unwrap_or(0),
            base: Some(0),
        });
    }
    rows.extend([
        switch(ID_PHONE_CLIPBOARD, "\u{E77F}", "Share clipboard", "Copied text goes both ways, never what Windows marks private", clipboard),
        button(ID_PAIR_PHONE, "\u{E710}", "Pair another phone", "Up to four at once", "Pair…"),
        if several {
            button(ID_FORGET_PHONE, "\u{E74D}", "Forget phones", "They will all need pairing again", "Forget all")
        } else {
            button(ID_FORGET_PHONE, "\u{E74D}", "Forget phone", "It will need pairing again", "Forget")
        },
    ]);
    rows
}

/// The add-on host's page items, as rows: a note goes under the row above it, a separator starts
/// a new group.
fn addon_rows(items: &[Item]) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for item in items {
        match item {
            Item::Header { detail, .. } => rows.push(Row::Group(detail.clone())),
            Item::Toggle { id, icon, label, on } => rows.push(switch(*id, icon, label, "", *on)),
            Item::Choice { id, icon, label, options, index } => rows.push(Row::Choice { id: *id, icon, label: label.clone(), note: String::new(), options: options.clone(), index: *index, base: None }),
            Item::Slider { id, icon, label, min, max, step, value } => rows.push(Row::Slider { id: *id, icon, label: label.clone(), note: String::new(), min: *min, max: *max, step: *step, value: *value }),
            Item::Action { id, icon, label, enabled: true, .. } => rows.push(button(*id, icon, label, "", "Run")),
            Item::Action { icon, label, .. } => rows.push(Row::Info { icon, label: label.clone(), note: String::new() }),
            Item::Note(n) => match rows.last_mut() {
                Some(Row::Switch { note, .. } | Row::Choice { note, .. } | Row::Slider { note, .. } | Row::Button { note, .. } | Row::Info { note, .. }) if note.is_empty() => *note = n.clone(),
                _ => rows.push(Row::Info { icon: "", label: n.clone(), note: String::new() }),
            },
            Item::Separator => {}
        }
    }
    rows
}

/// The settings.txt keys each row's id writes.
#[cfg(test)]
pub fn keys(id: u32) -> &'static [&'static str] {
    match id {
        ID_SHAPE => &["shape"],
        ID_EARS => &["ears"],
        ID_ROUNDNESS_SET => &["roundness", "corner"],
        ID_CORNER => &["corner"],
        ID_BAR_WIDTH => &["bar_width"],
        ID_BAR_HEIGHT => &["bar_height"],
        ID_MOVE => &["notch_edge", "notch_x"],
        ID_CORNER_ISLAND => &["corner_island"],
        ID_OPEN_ON => &["open_on"],
        ID_PEEK => &["peek"],
        ID_BAR_BATTERY => &["bar_battery", "bar_percent"],
        ID_BAR_CLOCK => &["bar_time", "bar_date"],
        ID_BAR_RECORD => &["bar_record"],
        ID_BAR_RIM => &["bar_rim"],
        ID_LIVE_DOWNLOADS => &["live_downloads"],
        ID_LIVE_CALLS => &["live_calls"],
        ID_LIVE_RECORDING => &["live_recording"],
        ID_TOGETHER => &["together"],
        ID_TOAST_STYLE => &["toast_style"],
        ID_BANNERS => &["banners"],
        ID_KEEP_HISTORY => &["keep_history"],
        ID_LYRICS_VIEW => &["lyrics_view"],
        ID_FONT => &["font"],
        ID_MASCOT => &["mascot"],
        ID_MINIMAL => &["minimal"],
        ID_MODULE_SLOT => &["modules"],
        ID_AUTO_DOWNLOAD => &["auto_download"],
        ID_AUTO_INSTALL => &["auto_install"],
        ID_PHONE_CLIPBOARD => &["phone_clipboard"],
        _ => &[],
    }
}

/// Keys Brim keeps for itself, with nothing to set: the version that last ran, the page shown
/// last, and the hide shortcut (shown on the Hide row, not editable yet).
#[cfg(test)]
pub const INTERNAL: &[&str] = &["version", "page", "hotkey"];

#[cfg(test)]
mod tests {
    use super::*;

    fn phone(name: &str, primary: bool) -> crate::companion::Paired {
        crate::companion::Paired { name: name.into(), status: format!("{name} · Connected"), primary }
    }

    /// One phone: no Primary row. Two: a choice of them, the primary lit.
    #[test]
    fn primary_phone_shows_with_two() {
        let one = Snapshot { phones: vec![phone("Pixel 8", true)], ..snapshot() };
        assert!(!rows(Section::Phone, &one).iter().any(|r| matches!(r, Row::Choice { id: ID_PRIMARY_PHONE, .. })));
        let two = Snapshot { phones: vec![phone("Pixel 8", false), phone("Galaxy", true)], ..snapshot() };
        let choice = rows(Section::Phone, &two).into_iter().find(|r| matches!(r, Row::Choice { id: ID_PRIMARY_PHONE, .. }));
        assert!(matches!(choice, Some(Row::Choice { index: 1, base: Some(0), ref options, .. }) if options == &["Pixel 8", "Galaxy"]));
    }

    fn snapshot() -> Snapshot {
        let mut settings = Settings::default();
        settings.modules = vec![(Kind::Weather, Slot::Left)];
        Snapshot {
            settings,
            hidden: false,
            autostart: false,
            paused: false,
            update: Status::Idle,
            phones: Vec::new(),
            addons: vec![Item::Header { id: 0, title: "Add-ons".into(), detail: "Each runs on its own".into() }, Item::Separator, Item::Toggle { id: 0x10000, icon: "\u{E713}", label: "Crosshair".into(), on: false }, Item::Note("1 MB".into())],
            modules: Kind::ALL
                .iter()
                .map(|&k| {
                    let weather = k == Kind::Weather;
                    (k, ModuleView { slot: weather.then_some(Slot::Left), field: weather.then(|| ("Place", "Lyon".to_string())), ..Default::default() })
                })
                .collect(),
            corner_now: 8,
        }
    }

    /// Every key settings.txt holds is written by some row, or is one Brim keeps for itself.
    #[test]
    fn every_setting_has_a_control() {
        let v = snapshot();
        let mut reached: Vec<&str> = INTERNAL.to_vec();
        // The Phone section's switches show once a phone is paired.
        let paired = Snapshot { phones: vec![phone("Pixel 8", true), phone("Galaxy", false)], ..v.clone() };
        for section in Section::ALL {
            for row in rows(section, &v).into_iter().chain(rows(section, &paired)) {
                match row {
                    Row::Switch { id, .. } | Row::Choice { id, .. } | Row::Slider { id, .. } | Row::Button { id, .. } => reached.extend(keys(id)),
                    Row::Field { .. } => reached.push("mod."),
                    Row::Info { .. } | Row::Group(_) => {}
                }
            }
        }
        let mut s = v.settings.clone();
        s.prefs.insert("mod.weather.place".into(), "Lyon".into());
        s.addons = vec!["crosshair".into()];
        reached.push("addons");
        for line in s.text().lines() {
            let key = line.split_once('=').unwrap().0;
            let key = if key.starts_with("mod.") { "mod." } else { key };
            assert!(reached.contains(&key), "no control writes `{key}`");
        }
    }

    /// The add-ons key is written by the Add-ons section's switches.
    #[test]
    fn addon_items_become_rows() {
        let rows = addon_rows(&snapshot().addons);
        assert_eq!(rows[0], Row::Group("Each runs on its own".into()));
        assert!(matches!(&rows[1], Row::Switch { id: 0x10000, note, .. } if note == "1 MB"));
    }

    /// A module that's on and asks for something gets a field under it.
    #[test]
    fn modules_get_their_field() {
        let rows = rows(Section::Modules, &snapshot());
        let field = rows.iter().position(|r| matches!(r, Row::Field { kind: Kind::Weather, text, .. } if text == "Lyon")).unwrap();
        assert!(matches!(&rows[field - 1], Row::Choice { index: 1, base: Some(12), .. }));
        assert_eq!(rows.iter().filter(|r| matches!(r, Row::Field { .. })).count(), 1);
    }

    #[test]
    fn the_clipboard_lists_its_clips_only_while_on() {
        let mut v = snapshot();
        let at = v.modules.iter().position(|(k, _)| *k == Kind::Clipboard).unwrap();
        let m = &mut v.modules[at].1;
        m.clips = Some(Clips(vec![(7, one_line("first line\nsecond")), (9, one_line("b"))]));
        m.note = Some("2 kept".into());
        let copies = |v: &Snapshot| rows(Section::Modules, v).iter().filter(|r| matches!(r, Row::Button { id: ID_CLIP, .. })).count();
        assert_eq!(copies(&v), 0);
        v.modules[at].1.slot = Some(Slot::Right);
        assert_eq!(copies(&v), 2);
        let rows = rows(Section::Modules, &v);
        assert!(rows.iter().any(|r| matches!(r, Row::Button { label, send: 7, .. } if label == "first line…")));
        assert!(rows.iter().any(|r| matches!(r, Row::Choice { note, .. } if note == "2 kept")));
        assert!(rows.iter().any(|r| matches!(r, Row::Button { id: ID_CLIPS_CLEAR, .. })));
    }

    #[test]
    fn a_radius_of_your_own_lights_no_preset() {
        let mut v = snapshot();
        let corners = |v: &Snapshot| rows(Section::Notch, v).into_iter().find_map(|r| match r {
            Row::Choice { id: ID_ROUNDNESS_SET, index, .. } => Some(index),
            _ => None,
        });
        assert_eq!(corners(&v), Some(v.settings.roundness.index()));
        v.settings.corner = 15;
        assert_eq!(corners(&v), Some(Roundness::LABELS.len()));
    }

    /// Every choice's current option is one it offers (or none, past the end).
    #[test]
    fn choices_are_in_range() {
        let v = snapshot();
        for section in Section::ALL {
            for row in rows(section, &v) {
                if let Row::Choice { options, index, label, .. } = &row {
                    assert!(*index <= options.len(), "{label}");
                }
                if let Row::Slider { min, max, value, label, .. } = &row {
                    assert!((*min..=*max).contains(value), "{label}");
                }
            }
        }
    }

    /// Settings written by the window come back the same.
    #[test]
    fn settings_round_trip() {
        let mut s = Settings::default();
        s.shape = Shape::Sun;
        s.ears = true;
        s.corner = 5;
        s.bar_width = 30;
        s.bar_height = -4;
        s.toast_style = ToastStyle::Below;
        s.font = Font::Bahnschrift;
        s.lyrics_view = true;
        s.live_calls = false;
        s.modules = vec![(Kind::Calendar, Slot::Right)];
        let back = Settings::parse(&s.text());
        assert_eq!(back.text(), s.text());
    }
}
