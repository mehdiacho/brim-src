//! Brim's settings from the phone (#56): the same rows the settings window shows, sent as JSON,
//! and the phone's changes run through the window's own `settings_command`.
//!
//! The phone asks with `settings_get` and gets `settings` back, then again after every change
//! (from either side) for as long as that connection lasts. It changes one row at a time with
//! `set`. Only switches, choices and sliders cross: buttons open windows on the PC or forget the
//! phone, and typed fields wait for a later version. A `set` is checked against the rows as they
//! are now, so the phone can't reach anything the window couldn't.

use crate::util::json_string;
use crate::settings_app::rows::{self, Row, Section, Snapshot};

/// The phone's copy of every section, as one `settings` message.
pub fn message(snap: &Snapshot) -> String {
    let sections: Vec<String> = Section::ALL
        .iter()
        .filter_map(|&section| {
            let rows: Vec<String> = rows::rows(section, snap).iter().filter_map(row_json).collect();
            // A section with nothing the phone can change (About) isn't sent.
            let any = rows.iter().any(|r| !r.starts_with("{\"k\":\"group\"") && !r.starts_with("{\"k\":\"info\""));
            any.then(|| format!("{{\"name\":{},\"rows\":[{}]}}", json_string(section.name()), rows.join(",")))
        })
        .collect();
    format!("{{\"t\":\"settings\",\"sections\":[{}]}}", sections.join(","))
}

fn row_json(row: &Row) -> Option<String> {
    let s = json_string;
    Some(match row {
        Row::Group(label) => format!("{{\"k\":\"group\",\"label\":{}}}", s(label)),
        Row::Info { label, note, .. } => format!("{{\"k\":\"info\",\"label\":{},\"note\":{}}}", s(label), s(note)),
        Row::Switch { id, label, note, on, .. } => format!("{{\"k\":\"switch\",\"id\":{id},\"label\":{},\"note\":{},\"on\":{on}}}", s(label), s(note)),
        Row::Choice { id, label, note, options, index, .. } => {
            let options: Vec<String> = options.iter().map(|o| s(o)).collect();
            format!("{{\"k\":\"choice\",\"id\":{id},\"label\":{},\"note\":{},\"options\":[{}],\"index\":{index}}}", s(label), s(note), options.join(","))
        }
        Row::Slider { id, label, note, min, max, step, value, .. } => {
            format!("{{\"k\":\"slider\",\"id\":{id},\"label\":{},\"note\":{},\"min\":{min},\"max\":{max},\"step\":{step},\"value\":{value}}}", s(label), s(note))
        }
        Row::Button { .. } | Row::Field { .. } => return None,
    })
}

/// What `set {id, value}` asks of `settings_command`, checked against the rows as they are: a
/// switch's wanted state (0 or 1), a choice's option, or a slider's value. Empty when the phone
/// asked for something no row offers, or for what's already so.
pub fn commands(snap: &Snapshot, id: u32, value: i64) -> Vec<(u32, i32)> {
    let Some(row) = Section::ALL.iter().flat_map(|&s| rows::rows(s, snap)).find(|r| row_id(r) == Some(id)) else { return Vec::new() };
    // By reference: Row has a Drop (it wipes clipboard previews), so it can't be taken apart.
    match &row {
        &Row::Switch { on, .. } => {
            if (value != 0) != on {
                vec![(id, 0)]
            } else {
                Vec::new()
            }
        }
        &Row::Choice { ref options, index, base, .. } => {
            let Some(k) = usize::try_from(value).ok().filter(|k| *k < options.len()) else { return Vec::new() };
            match base {
                Some(b) => vec![(id, b + k as i32)],
                // The tray's item steps round its options, so step round to this one.
                None => std::iter::repeat_n((id, 0), (k + options.len() - index) % options.len()).collect(),
            }
        }
        &Row::Slider { min, max, step, value: now, .. } => {
            let v = value.clamp(min as i64, max as i64) as i32;
            let v = (min + (v - min + step / 2) / step.max(1) * step).clamp(min, max);
            if v != now { vec![(id, v)] } else { Vec::new() }
        }
        _ => Vec::new(),
    }
}

fn row_id(row: &Row) -> Option<u32> {
    match row {
        Row::Switch { id, .. } | Row::Choice { id, .. } | Row::Slider { id, .. } => Some(*id),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use crate::tray::{ID_BAR_WIDTH, ID_EARS, ID_FORGET_PHONE, ID_PAIR_PHONE, ID_SHAPE};

    fn snapshot() -> Snapshot {
        Snapshot {
            settings: Settings::default(),
            hidden: false,
            autostart: false,
            paused: false,
            update: crate::update::Status::Idle,
            phones: vec![crate::companion::Paired { name: "Pixel 8".into(), status: "Pixel 8 · Connected".into(), primary: true }],
            addons: Vec::new(),
            modules: Vec::new(),
            corner_now: 8,
        }
    }

    #[test]
    fn the_message_is_json_with_no_buttons() {
        let m = message(&snapshot());
        let o = windows::Data::Json::JsonObject::Parse(&windows::core::HSTRING::from(&m)).unwrap();
        assert_eq!(o.GetNamedString(&"t".into()).unwrap(), "settings");
        let sections = o.GetNamedArray(&"sections".into()).unwrap();
        assert!(sections.Size().unwrap() > 3);
        assert!(m.contains("\"k\":\"switch\"") && m.contains("\"k\":\"choice\"") && m.contains("\"k\":\"slider\""));
        assert!(!m.contains(&format!("\"id\":{ID_FORGET_PHONE},")) && !m.contains(&format!("\"id\":{ID_PAIR_PHONE},")));
        assert!(!m.contains("About & feedback"));
    }

    #[test]
    fn a_set_is_checked_against_the_rows() {
        let v = snapshot();
        // A switch: only a change does anything.
        assert_eq!(commands(&v, ID_EARS, (!v.settings.ears) as i64), vec![(ID_EARS, 0)]);
        assert!(commands(&v, ID_EARS, v.settings.ears as i64).is_empty());
        // A choice that steps round: from the current option to the one asked for.
        let n = crate::shape::Shape::LABELS.len();
        let now = v.settings.shape.index();
        let to = (now + n - 1) % n;
        assert_eq!(commands(&v, ID_SHAPE, to as i64).len(), n - 1);
        assert!(commands(&v, ID_SHAPE, n as i64).is_empty());
        // A slider: clamped and snapped to its step.
        let c = commands(&v, ID_BAR_WIDTH, 1_000_000);
        assert_eq!(c, vec![(ID_BAR_WIDTH, crate::settings::BAR_WIDTH_MAX)]);
        // Buttons and unknown ids do nothing.
        assert!(commands(&v, ID_FORGET_PHONE, 0).is_empty());
        assert!(commands(&v, 0xDEAD, 1).is_empty());
    }
}
