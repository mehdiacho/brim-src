//! The emoji row under a notification's reply box: the ones you use most first, then a short
//! everyday set. A tap puts the emoji in the reply at the caret. How often each was picked is kept
//! in `%LOCALAPPDATA%\Brim\emoji.txt` (just the emoji and a count, never what was written).

use crate::util::{data_dir, save_text};

/// Emoji the row shows.
pub const SHOWN: usize = 10;
/// Picks kept, so a burst of new ones can't push the old favourites out.
const KEEP: usize = 40;
const FILE: &str = "emoji.txt";
/// The everyday set that fills the row after the most-used ones.
const EVERYDAY: [&str; SHOWN] = [
    "\u{1F602}",         // tears of joy
    "\u{2764}\u{FE0F}",  // red heart
    "\u{1F44D}",         // thumbs up
    "\u{1F64F}",         // folded hands
    "\u{1F60A}",         // smiling eyes
    "\u{1F62D}",         // crying
    "\u{1F525}",         // fire
    "\u{1F605}",         // sweat smile
    "\u{1F60D}",         // heart eyes
    "\u{1F389}",         // party popper
];

#[derive(Default)]
pub struct Emoji {
    /// Each emoji picked and how often, most-used first (ties: most recent first).
    counts: Vec<(String, u32)>,
}

impl Emoji {
    pub fn load() -> Self {
        let text = std::fs::read_to_string(data_dir().join(FILE)).unwrap_or_default();
        let counts = text
            .lines()
            .filter_map(|l| {
                let (e, n) = l.rsplit_once(' ')?;
                Some((e.to_string(), n.parse().ok()?))
            })
            .filter(|(e, _)| !e.is_empty() && e.chars().count() <= 8)
            .take(KEEP)
            .collect();
        Self { counts }
    }

    /// The row: most-used first, then the everyday set, without repeats.
    pub fn row(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::with_capacity(SHOWN);
        for e in self.counts.iter().map(|(e, _)| e.as_str()).chain(EVERYDAY) {
            if out.len() == SHOWN {
                break;
            }
            if !out.contains(&e) {
                out.push(e);
            }
        }
        out
    }

    /// `e` was picked: count it and move it up past the ones it now beats or ties.
    pub fn picked(&mut self, e: &str) {
        let n = match self.counts.iter().position(|(x, _)| x == e) {
            Some(i) => self.counts.remove(i).1 + 1,
            None => 1,
        };
        let at = self.counts.iter().position(|(_, m)| *m <= n).unwrap_or(self.counts.len());
        self.counts.insert(at, (e.to_string(), n));
        self.counts.truncate(KEEP);
    }

    pub fn save(&self) {
        let text: String = self.counts.iter().map(|(e, n)| format!("{e} {n}\n")).collect();
        save_text(FILE, &text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn most_used_lead_the_row() {
        let mut e = Emoji::default();
        assert_eq!(e.row(), EVERYDAY.to_vec());
        e.picked("\u{1F44D}");
        e.picked("\u{1F600}");
        e.picked("\u{1F600}");
        let row = e.row();
        assert_eq!(&row[..2], ["\u{1F600}", "\u{1F44D}"]);
        // The everyday set fills the rest, with no repeat of the thumbs up.
        assert_eq!(row.len(), SHOWN);
        assert_eq!(row.iter().filter(|x| **x == "\u{1F44D}").count(), 1);
        // A tie goes to the one picked last.
        e.picked("\u{1F44D}");
        assert_eq!(&e.row()[..2], ["\u{1F44D}", "\u{1F600}"]);
    }
}
