//! The per-song lyric nudge. When a song's LRCLIB lyrics were timed against a different release,
//! they run early or late all the way through. With the pointer on the lyric line, small − and +
//! chips fade in at its right end, around the current shift: each click moves the lines a quarter
//! of a second earlier or later, and a click on the shift itself puts it back to none.
//!
//! Brim remembers the shift per song in `lyrics-offsets.txt`, one `seconds<TAB>artist<TAB>title`
//! line per song, most recently changed last. Only songs with a shift are kept.

use std::sync::Mutex;
use std::time::Instant;

use crate::app::{App, Hit};
use crate::draw::{Align, CHIP, FAINT, GREY, WHITE};
use crate::spring::{preset, Spring};
use crate::util::{data_dir, rect, save_text, with_alpha};

/// One click's shift, seconds.
pub const STEP: f32 = 0.25;
/// Furthest a song can be shifted either way, seconds.
pub const MAX: f32 = 10.0;
/// Songs remembered; the ones changed longest ago drop off.
const KEEP: usize = 500;
const FILE: &str = "lyrics-offsets.txt";
/// Seconds the shift stays lit after a change, before it dims.
const LIT: f32 = 1.2;
/// Chip radius, the width of the shift between the chips, and the gaps either side of it.
const CHIP_R: f32 = 8.0;
const VALUE_W: f32 = 50.0;
const GAP: f32 = 3.0;
/// Room the chips take at the end of the line.
pub const CHIPS_W: f32 = 4.0 * CHIP_R + 2.0 * GAP + VALUE_W;

/// Clickable parts of the lyric line; wrapped in `Hit::Lyrics`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum NudgeHit {
    /// The line itself. A click does nothing; the pointer on it brings up the chips.
    Line,
    Earlier,
    Later,
    /// The shown shift: back to none.
    Reset,
    /// A line in the lyrics column, by index: plays the song from there (`App::lyric_seek`).
    Seek(u16),
}

/// The key a song is remembered by: artist and title, lowercased, with runs of whitespace (tabs
/// and line breaks too) folded to one space, so the file stays one song per line.
pub fn song_key(artist: &str, title: &str) -> String {
    let fold = |s: &str| s.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{}\t{}", fold(artist), fold(title))
}

/// Round to the nearest step and keep in range; anything unreadable is no shift.
fn tidy(secs: f32) -> f32 {
    if !secs.is_finite() {
        return 0.0;
    }
    ((secs / STEP).round() * STEP).clamp(-MAX, MAX)
}

/// `secs` moved one step later, or earlier.
pub fn step(secs: f32, later: bool) -> f32 {
    tidy(secs + if later { STEP } else { -STEP })
}

/// The shift as shown: "+0.50 s", "−1.25 s", "0.00 s".
pub fn label(secs: f32) -> String {
    if secs == 0.0 { "0.00 s".into() } else { format!("{secs:+.2} s").replace('-', "\u{2212}") }
}

/// Remembered shifts as (song key, seconds), the most recently changed last.
#[derive(Default, Debug, PartialEq)]
pub struct Offsets {
    entries: Vec<(String, f32)>,
}

impl Offsets {
    /// Read the file's lines; ones that don't make sense are skipped.
    pub fn parse(text: &str) -> Self {
        let mut o = Self::default();
        for line in text.lines() {
            let mut parts = line.splitn(3, '\t');
            let (Some(secs), Some(artist), Some(title)) = (parts.next(), parts.next(), parts.next()) else { continue };
            let Ok(secs) = secs.trim().parse::<f32>() else { continue };
            o.set(song_key(artist, title), secs);
        }
        o
    }

    pub fn text(&self) -> String {
        self.entries.iter().map(|(song, secs)| format!("{secs:+.2}\t{song}\n")).collect()
    }

    /// The shift for a song key, seconds (0 when there's none).
    pub fn get(&self, song: &str) -> f32 {
        self.entries.iter().find(|e| e.0 == song).map_or(0.0, |e| e.1)
    }

    /// Remember a song's shift as its latest change. No shift forgets the song.
    pub fn set(&mut self, song: String, secs: f32) {
        let secs = tidy(secs);
        self.entries.retain(|e| e.0 != song);
        if secs != 0.0 {
            self.entries.push((song, secs));
            let extra = self.entries.len().saturating_sub(KEEP);
            self.entries.drain(..extra);
        }
    }
}

/// Loaded on first use. The lyrics thread reads it as lyrics arrive; the window changes it.
static STORE: Mutex<Option<Offsets>> = Mutex::new(None);

fn with_store<R>(f: impl FnOnce(&mut Offsets) -> R) -> R {
    let mut store = STORE.lock().unwrap();
    f(store.get_or_insert_with(|| Offsets::parse(&std::fs::read_to_string(data_dir().join(FILE)).unwrap_or_default())))
}

/// The shift remembered for a song, seconds (0 when there's none).
pub fn offset(artist: &str, title: &str) -> f32 {
    with_store(|o| o.get(&song_key(artist, title)))
}

fn remember(artist: &str, title: &str, secs: f32) {
    let text = with_store(|o| {
        o.set(song_key(artist, title), secs);
        o.text()
    });
    save_text(FILE, &text);
}

/// The chips' fade, and how lit the shift is after a change.
pub struct Nudge {
    chips: Spring,
    lit: Spring,
    /// When the shift last changed; it stays lit for `LIT`, then dims.
    changed: Option<Instant>,
}

impl Default for Nudge {
    fn default() -> Self {
        Self { chips: Spring::new(0.0, preset::CRITICAL), lit: Spring::new(0.0, preset::CRITICAL), changed: None }
    }
}

impl Nudge {
    /// Aim the springs: chips in while the pointer is on the line (`snap` puts them there at
    /// once), and the shift dimmed once it has been lit long enough.
    fn aim(&mut self, over: bool, snap: bool, now: Instant) {
        let to = over as u8 as f32;
        if snap { self.chips.snap(to) } else { self.chips.set(to) }
        if self.changed.is_some_and(|t| now.saturating_duration_since(t).as_secs_f32() >= LIT) {
            self.changed = None;
            self.lit.set(0.0);
        }
    }

    /// Light the shift up, to show a click was heard.
    fn light(&mut self, now: Instant) {
        self.lit.snap(1.0);
        self.changed = Some(now);
    }

    pub fn step(&mut self, dt: f32) {
        self.chips.step(dt);
        self.lit.step(dt);
    }

    /// How far the chips have faded in, 0 → 1.
    pub fn shown(&self) -> f32 {
        self.chips.x.clamp(0.0, 1.0)
    }

    /// Still fading, or the shift is still lit, so the panel needs another frame.
    pub fn animating(&self) -> bool {
        !self.chips.settled() || !self.lit.settled() || self.changed.is_some()
    }
}

impl App {
    /// Aim the chips at the pointer, before the frame's springs step.
    pub fn aim_nudge(&mut self) {
        let shown = self.lyrics.as_ref().is_some_and(|l| !l.lines.is_empty());
        let over = shown && matches!(self.hot, Some(Hit::Lyrics(_)));
        // Sliding in from another page, the chips are just where they should be.
        let snap = !shown || self.page_t.x < 0.99;
        self.nudge.aim(over, snap, Instant::now());
    }

    /// The lyric line at `pos` seconds in the `w`-wide row at (x, y), or the album before the first
    /// line and when there are no synced lyrics. While the pointer is on it, the timing chips fade
    /// in at its right end; with `chips` off (the lyrics column has them) it is only text.
    pub fn draw_lyric_line(&self, album: &str, pos: f32, x: f32, y: f32, w: f32, chips: bool) {
        let fonts = &self.gfx.fonts;
        let lyrics = self.lyrics.as_ref().filter(|l| !l.lines.is_empty());
        let a = if chips { self.nudge.chips.x.clamp(0.0, 1.0) } else { 0.0 };

        let text_w = if a > 0.01 { w - CHIPS_W - 8.0 } else { w };
        let r = rect(x, y, text_w, 18.0);
        match lyrics.and_then(|l| l.line_at(pos + 0.25).map(|i| l.lines[i].1.as_str())) {
            Some("") => self.text("\u{266A}", &fonts.body, r, self.accent),
            Some(line) => self.text(line, &fonts.body, r, self.accent),
            None => self.text(album, &fonts.small, r, with_alpha(GREY, 0.7)),
        }
        if lyrics.is_none() || !chips {
            return;
        }
        // Stops short of the progress bar's band underneath.
        self.hit(Hit::Lyrics(NudgeHit::Line), rect(x, y, w, 16.0));
        self.draw_chips(x + w, y + 9.0);
    }

    /// The − shift + chips, faded in with the pointer on the lyrics, ending at `right` and
    /// centred on `cy`.
    pub fn draw_chips(&self, right: f32, cy: f32) {
        let a = self.nudge.chips.x.clamp(0.0, 1.0);
        let Some(lyrics) = self.lyrics.as_ref().filter(|l| !l.lines.is_empty() && a > 0.01) else { return };
        let fonts = &self.gfx.fonts;
        let (base, hits) = (self.canvas.alpha.get(), self.canvas.hits_on.get());
        self.canvas.alpha.set(base * a);
        // Half faded in before they take clicks, so a chip can't be hit before it's seen.
        self.canvas.hits_on.set(hits && a > 0.5);
        self.round_button(Hit::Lyrics(NudgeHit::Later), right - CHIP_R, cy, CHIP_R, "\u{E710}", CHIP);
        let value = rect(right - 2.0 * CHIP_R - GAP - VALUE_W, cy - CHIP_R, VALUE_W, 2.0 * CHIP_R);
        let secs = lyrics.offset;
        let lit = self.nudge.lit.x.clamp(0.0, 1.0);
        let reset = Hit::Lyrics(NudgeHit::Reset);
        if lit > 0.0 {
            self.fill(value, CHIP_R, with_alpha(self.accent, 0.28 * lit));
        }
        if secs != 0.0 && self.hot(reset) {
            self.fill(value, CHIP_R, FAINT);
        }
        let rest = if secs != 0.0 { 0.75 } else { 0.45 };
        self.text_at(&label(secs), &fonts.small, value, with_alpha(WHITE, rest + (1.0 - rest) * lit), Align::Centre);
        if secs != 0.0 {
            self.hit(reset, value);
        }
        self.round_button(Hit::Lyrics(NudgeHit::Earlier), value.left - GAP - CHIP_R, cy, CHIP_R, "\u{E738}", CHIP);
        self.canvas.alpha.set(base);
        self.canvas.hits_on.set(hits);
    }

    pub fn nudge_click(&mut self, h: NudgeHit) {
        let (Some(media), Some(lyrics)) = (&self.media, self.lyrics.as_mut()) else { return };
        if lyrics.key != media.key || lyrics.lines.is_empty() {
            return;
        }
        let secs = match h {
            NudgeHit::Line | NudgeHit::Seek(_) => return,
            NudgeHit::Earlier => step(lyrics.offset, false),
            NudgeHit::Later => step(lyrics.offset, true),
            NudgeHit::Reset => 0.0,
        };
        if secs != lyrics.offset {
            lyrics.offset = secs;
            remember(&media.artist, &media.title, secs);
        }
        // Lit even at the limit, so the click shows it was heard.
        self.nudge.light(Instant::now());
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn songs_key_on_folded_artist_and_title() {
        assert_eq!(song_key("  The  Band ", "Song\tTitle\n"), "the band\tsong title");
        assert_eq!(song_key("ÉLAN", "Ça Va"), song_key("élan", "ça va"));
        assert_ne!(song_key("a b", "c"), song_key("a", "b c"));
    }

    #[test]
    fn steps_by_quarters_within_ten_seconds() {
        assert_eq!(step(0.0, true), 0.25);
        assert_eq!(step(0.0, false), -0.25);
        assert_eq!(step(0.25, false), 0.0);
        assert_eq!(step(MAX, true), MAX);
        assert_eq!(step(-MAX, false), -MAX);
        // A hand-edited value lands back on the grid.
        assert_eq!(step(0.3, true), 0.5);
        let mut s = 0.0;
        for _ in 0..100 {
            s = step(s, true);
        }
        assert_eq!(s, MAX);
    }

    #[test]
    fn labels_read_as_seconds() {
        assert_eq!(label(0.0), "0.00 s");
        assert_eq!(label(-0.0), "0.00 s");
        assert_eq!(label(0.5), "+0.50 s");
        assert_eq!(label(-1.25), "\u{2212}1.25 s");
        assert_eq!(label(10.0), "+10.00 s");
    }

    #[test]
    fn remembers_only_shifted_songs() {
        let mut o = Offsets::default();
        let song = song_key("Artist", "Title");
        o.set(song.clone(), 0.75);
        assert_eq!(o.get(&song), 0.75);
        assert_eq!(o.get(&song_key("artist", "title")), 0.75);
        assert_eq!(o.get(&song_key("Artist", "Other")), 0.0);
        o.set(song.clone(), 0.0);
        assert_eq!(o, Offsets::default());
        assert_eq!(o.text(), "");
    }

    #[test]
    fn file_round_trips_and_skips_nonsense() {
        let mut o = Offsets::default();
        o.set(song_key("A", "One"), 1.5);
        o.set(song_key("B", "Two = Three"), -0.25);
        let text = o.text();
        assert_eq!(text, "+1.50\ta\tone\n-0.25\tb\ttwo = three\n");
        assert_eq!(Offsets::parse(&text), o);

        let messy = "junk\n+0.50\tonly artist\nabc\tx\ty\n+0.3\tC\tThree\n0\td\tfour\n+99\te\tfive\nNaN\tf\tsix\n";
        let p = Offsets::parse(messy);
        assert_eq!(p.text(), "+0.25\tc\tthree\n+10.00\te\tfive\n");
    }

    #[test]
    fn latest_change_goes_last_and_oldest_drop_off() {
        let mut o = Offsets::default();
        for i in 0..KEEP + 20 {
            o.set(song_key("artist", &format!("song {i}")), 1.0);
        }
        assert_eq!(o.entries.len(), KEEP);
        assert_eq!(o.get(&song_key("artist", "song 19")), 0.0);
        assert_eq!(o.get(&song_key("artist", "song 20")), 1.0);
        // Changing an old one makes it the newest, so it outlives the rest.
        o.set(song_key("artist", "song 20"), 2.0);
        assert_eq!(o.entries.last().unwrap().0, song_key("artist", "song 20"));
        o.set(song_key("artist", "new"), 1.0);
        assert_eq!(o.get(&song_key("artist", "song 20")), 2.0);
        assert_eq!(o.get(&song_key("artist", "song 21")), 0.0);
    }

    /// Step a nudge's springs for `secs` seconds.
    fn run(n: &mut Nudge, secs: f32) {
        for _ in 0..(secs / crate::spring::SUBSTEP) as usize {
            n.step(crate::spring::SUBSTEP);
        }
    }

    #[test]
    fn chips_fade_in_and_out_with_the_pointer() {
        let t0 = Instant::now();
        let mut n = Nudge::default();
        assert!(!n.animating());
        n.aim(true, false, t0);
        run(&mut n, 0.05);
        assert!(n.chips.x > 0.0 && n.chips.x < 1.0, "{}", n.chips.x);
        assert!(n.animating());
        run(&mut n, 1.0);
        assert_eq!(n.chips.x, 1.0);
        assert!(!n.animating());
        // Off the line, they fade out; snapped, they're gone at once.
        n.aim(false, false, t0);
        run(&mut n, 1.0);
        assert_eq!(n.chips.x, 0.0);
        n.aim(true, true, t0);
        assert_eq!(n.chips.x, 1.0);
        assert!(!n.animating());
    }

    #[test]
    fn shift_lights_up_then_dims() {
        let t0 = Instant::now();
        let mut n = Nudge::default();
        n.light(t0);
        assert_eq!(n.lit.x, 1.0);
        // Held while it's fresh.
        n.aim(false, false, t0 + Duration::from_secs_f32(LIT - 0.05));
        run(&mut n, 0.5);
        assert_eq!(n.lit.x, 1.0);
        assert!(n.animating());
        // Then dims, and the panel can rest again.
        n.aim(false, false, t0 + Duration::from_secs_f32(LIT));
        run(&mut n, 0.05);
        assert!(n.lit.x > 0.0 && n.lit.x < 1.0, "{}", n.lit.x);
        run(&mut n, 1.0);
        assert_eq!(n.lit.x, 0.0);
        assert!(!n.animating());
    }
}
