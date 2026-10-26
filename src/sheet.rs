//! The lyrics view. A button on the Media page widens the panel and splits it: the player moves
//! into a column on the left, and the song's lyrics scroll by on the right, centred on the line
//! being sung. That line is large and white; the others are smaller and dimmer, fading out towards
//! the column's top and bottom. A click on a line plays the song from there, the wheel looks ahead
//! or back (gliding back to the sung line a few seconds later), and the timing chips sit in the
//! column's top corner. Remembered as `lyrics_view` in settings.txt.

use std::time::Instant;

use windows::Win32::Graphics::Direct2D::{D2D1_ANTIALIAS_MODE_ALIASED, D2D1_DRAW_TEXT_OPTIONS_NONE};
use windows::Win32::Graphics::DirectWrite::*;
use windows_numerics::{Matrix3x2, Vector2};

use crate::app::{App, Hit, PAGES, Page};
use crate::draw::{Align, GREY, PAD, WHITE, cl, panel_w};
use crate::lyrics::Lyrics;
use crate::nudge::NudgeHit;
use crate::spring::{preset, Spring};
use crate::util::{rect, utf16, with_alpha};

/// How much wider the panel gets for the lyrics, DIPs.
pub const EXTRA: f32 = 120.0;
/// Width of the player column, from the content's left edge.
pub const PLAYER_W: f32 = 250.0;
/// The divider and the lyrics column, from the content's left edge.
const DIVIDER_X: f32 = 263.0;
const COLUMN_X: f32 = 276.0;
/// Width of the lyrics column once the panel has widened.
pub fn column_w() -> f32 {
    panel_w() + EXTRA - 2.0 * PAD - COLUMN_X
}
/// Top and bottom of the lyrics column, which ends above the page tabs.
const TOP: f32 = 38.0;
const BOTTOM: f32 = 140.0;
/// The band at the column's top that the timing chips sit in.
const CHIPS_BAND: f32 = TOP + 20.0;
/// The other lines are drawn this much smaller than the sung one, this bright.
const SMALL: f32 = 0.78;
const REST: f32 = 0.45;
/// Space between lines, DIPs.
const GAP: f32 = 8.0;
/// Seconds after the wheel stops before the column glides back to the sung line.
const BROWSE_SECS: f32 = 3.0;
/// One wheel notch scrolls this far, DIPs.
const NOTCH: f32 = 34.0;
/// Lines are sung a moment after they're shown, as on the one-line lyric.
const LEAD: f32 = 0.25;

/// A laid-out line: its text at full size, and how tall that is.
struct Line {
    layout: IDWriteTextLayout,
    h: f32,
}

impl Line {
    /// Height it takes in the column, before the sung line is enlarged.
    fn slot(&self) -> f32 {
        self.h * SMALL
    }
}

/// The split's springs and the laid-out lines.
pub struct Sheet {
    /// 0 → 1 as the panel widens and splits.
    pub t: Spring,
    /// Where the sung line's centre is, from the top of the first line.
    focus: Spring,
    /// How far the wheel has moved the view from the sung line.
    browse: Spring,
    browsed: Option<Instant>,
    /// The lines of song `key`, ready to draw.
    lines: Option<(u64, Vec<Line>)>,
    /// Where the pointer was when the lyrics button was last clicked, in window DIPs. Turning the
    /// split off narrows the panel away from under it, and the panel stays open until it moves.
    pub held: Option<(f32, f32)>,
}

impl Default for Sheet {
    fn default() -> Self {
        Self { t: Spring::new(0.0, preset::DEFAULT), focus: Spring::new(0.0, preset::FAST), browse: Spring::new(0.0, preset::CRITICAL), browsed: None, lines: None, held: None }
    }
}

impl Sheet {
    pub fn step(&mut self, dt: f32) {
        self.t.step(dt);
        self.focus.step(dt);
        self.browse.step(dt);
    }

    pub fn animating(&self) -> bool {
        !self.t.settled() || !self.focus.settled() || !self.browse.settled() || self.browsed.is_some()
    }

    /// Lay the lines out again next time, for a column that changed width.
    pub fn relayout(&mut self) {
        self.lines = None;
    }

    /// Centre of each line, from the top of the first.
    fn centres(lines: &[Line]) -> Vec<f32> {
        let mut y = 0.0;
        lines
            .iter()
            .map(|l| {
                let c = y + l.slot() / 2.0;
                y += l.slot() + GAP;
                c
            })
            .collect()
    }
}

/// The lines to show: each lyric line (♪ for an empty one), with a ♪ first when the singing
/// starts a while in.
pub fn shown_lines(lyrics: &Lyrics) -> Vec<(f32, &str)> {
    let mut out = Vec::with_capacity(lyrics.lines.len() + 1);
    if lyrics.lines.first().is_some_and(|l| l.0 > 1.0) {
        out.push((0.0, "\u{266A}"));
    }
    out.extend(lyrics.lines.iter().map(|(t, s)| (*t, if s.is_empty() { "\u{266A}" } else { s.as_str() })));
    out
}

/// Which shown line is being sung at `pos` seconds: the ♪ before the first line counts as one.
pub fn sung(lyrics: &Lyrics, pos: f32) -> usize {
    let lead = lyrics.lines.first().is_some_and(|l| l.0 > 1.0) as usize;
    lyrics.line_at(pos + LEAD).map_or(0, |i| i + lead)
}

/// Fade towards the column's ends: 1 near the middle, 0 at the edges (`u` from 0 at the middle
/// to 1 at an edge).
fn fade(u: f32) -> f32 {
    let k = ((u - 0.3) / 0.7).clamp(0.0, 1.0);
    (1.0 - k) * (1.0 - k)
}

impl App {
    /// The panel splits for the lyrics: the view is on, the Media page is up and something plays.
    pub fn lyrics_split(&self) -> bool {
        self.settings.lyrics_view && PAGES[self.page] == Page::Media && self.media.is_some()
    }

    /// How far the panel has widened each side, DIPs.
    pub fn spread(&self) -> f32 {
        self.sheet.t.x * EXTRA / 2.0
    }

    pub fn toggle_lyrics_view(&mut self) {
        self.settings.lyrics_view = !self.settings.lyrics_view;
        self.settings.save();
        self.sheet.held = self.cursor().map(|c| (c.0, c.1));
        self.dirty = true;
    }

    /// Aim the split and the scroll, before the frame's springs step.
    pub fn aim_sheet(&mut self) {
        let split = self.lyrics_split();
        if split != (self.sheet.t.target > 0.5) {
            self.sheet.t.set(split as u8 as f32);
            self.retarget();
        }
        let now = Instant::now();
        if self.sheet.browsed.is_some_and(|t| now.saturating_duration_since(t).as_secs_f32() >= BROWSE_SECS) {
            self.sheet.browsed = None;
            self.sheet.browse.set(0.0);
        }
        if let Some(c) = self.sung_centre() {
            self.sheet.focus.set(c);
        }
    }

    /// Centre of the sung line, when its lines are laid out.
    fn sung_centre(&self) -> Option<f32> {
        let (media, lyrics) = (self.media.as_ref()?, self.lyrics.as_ref()?);
        let (key, lines) = self.sheet.lines.as_ref()?;
        if *key != lyrics.key || lyrics.key != media.key {
            return None;
        }
        let pos = match self.seek {
            Some(f) => f * media.duration,
            None => media.position_now(),
        };
        Sheet::centres(lines).get(sung(lyrics, pos)).copied()
    }

    /// Seconds where shown line `i` starts, after the song's shift.
    pub fn lyric_start(&self, i: u16) -> Option<f32> {
        let lyrics = self.lyrics.as_ref()?;
        let (start, _) = *shown_lines(lyrics).get(i as usize)?;
        Some(if start > 0.0 { start + lyrics.offset } else { 0.0 })
    }

    /// The view glides back to the sung line, as after a seek.
    pub fn end_browse(&mut self) {
        self.sheet.browsed = None;
        self.sheet.browse.set(0.0);
    }

    /// The wheel over the lyrics column scrolls through the lines.
    pub fn sheet_wheel(&mut self, delta: i32, x: f32) -> bool {
        let left = cl() - self.spread() + COLUMN_X;
        if self.sheet.t.target < 0.5 || x < left {
            return false;
        }
        let Some((_, lines)) = self.sheet.lines.as_ref() else { return true };
        let centres = Sheet::centres(lines);
        let (first, last) = (centres.first().copied().unwrap_or(0.0), centres.last().copied().unwrap_or(0.0));
        let focus = self.sheet.focus.target;
        let to = self.sheet.browse.target - delta as f32 / 120.0 * NOTCH;
        self.sheet.browse.set(to.clamp(first - focus, last - focus));
        self.sheet.browsed = Some(Instant::now());
        true
    }

    /// Lay out the song's lines for the column, once per song.
    fn lay_out(&mut self, lyrics: &Lyrics) {
        if self.sheet.lines.as_ref().is_some_and(|(k, l)| *k == lyrics.key && l.len() == shown_lines(lyrics).len()) {
            return;
        }
        let fmt = &self.gfx.fonts.lyric;
        let lines = shown_lines(lyrics)
            .into_iter()
            .filter_map(|(_, text)| {
                let layout = unsafe { self.gfx.dwrite.CreateTextLayout(&utf16(text), fmt, column_w(), 1000.0) }.ok()?;
                unsafe { layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER).ok()? };
                let mut m = DWRITE_TEXT_METRICS::default();
                unsafe { layout.GetMetrics(&mut m).ok()? };
                Some(Line { layout, h: m.height })
            })
            .collect();
        self.sheet.lines = Some((lyrics.key, lines));
        // A new song starts at its sung line, not scrolling there from the last one.
        if let Some(c) = self.sung_centre() {
            self.sheet.focus.snap(c);
        }
        self.sheet.browsed = None;
        self.sheet.browse.snap(0.0);
    }

    /// The divider and the lyrics column, `f` of the way split (page coordinates, before the
    /// spread: the content's left edge is `cl()`).

    pub fn draw_sheet(&mut self, f: f32) {
        let a = f.clamp(0.0, 1.0);
        if a < 0.01 {
            return;
        }
        let base = self.canvas.alpha.get();
        self.canvas.alpha.set(base * a);
        let x = cl() + COLUMN_X + (1.0 - a) * 24.0;
        let dx = cl() + DIVIDER_X;
        self.line(dx, TOP + 6.0, dx, BOTTOM - 4.0, with_alpha(WHITE, 0.12), 1.0);

        let mid = (TOP + BOTTOM) / 2.0;
        let fonts = &self.gfx.fonts;
        let message = rect(x, mid - 10.0, column_w(), 20.0);
        let key = self.media.as_ref().map(|m| m.key);
        let lyrics = match self.lyrics.clone() {
            Some(l) if Some(l.key) == key => l,
            _ => {
                self.text_at("Loading lyrics\u{2026}", &fonts.body, message, GREY, Align::Centre);
                self.canvas.alpha.set(base);
                return;
            }
        };
        if lyrics.lines.is_empty() {
            self.text_at("Lyrics not available", &fonts.body, message, GREY, Align::Centre);
            self.canvas.alpha.set(base);
            return;
        }
        self.lay_out(&lyrics);

        let column = rect(x, TOP, column_w(), BOTTOM - TOP);
        self.hit(Hit::Lyrics(NudgeHit::Line), column);
        let Some((_, lines)) = self.sheet.lines.as_ref() else {
            self.canvas.alpha.set(base);
            return;
        };
        let centres = Sheet::centres(lines);
        let (focus, view) = (self.sheet.focus.x, self.sheet.focus.x + self.sheet.browse.x);
        let off = self.canvas.off_x.get();
        let dc = &self.gfx.dc;
        unsafe { dc.PushAxisAlignedClip(&column, D2D1_ANTIALIAS_MODE_ALIASED) };
        for (i, (line, c)) in lines.iter().zip(&centres).enumerate() {
            let y = mid + c - view;
            if y + line.h < TOP || y - line.h > BOTTOM {
                continue;
            }
            // Large and bright at the sung line, easing down as the scroll moves on.
            let e = (1.0 - (c - focus).abs() / 22.0).clamp(0.0, 1.0);
            let s = SMALL + (1.0 - SMALL) * e;
            let mut alpha = (REST + (1.0 - REST) * e) * fade((y - mid).abs() / (mid - TOP));
            let top = y - line.h * s / 2.0;
            // Lines are centred in the column, and shrink about its middle.
            let left = x + column_w() * (1.0 - s) / 2.0;
            // Out of the way of the chips while they're up.
            if top < CHIPS_BAND {
                alpha *= 1.0 - 0.85 * self.nudge.shown();
            }
            unsafe {
                dc.SetTransform(&(Matrix3x2 { M11: s, M12: 0.0, M21: 0.0, M22: s, M31: off + left, M32: top } * self.canvas.base.get()));
                self.brush.SetColor(&with_alpha(WHITE, base * a * alpha));
                dc.DrawTextLayout(Vector2 { X: 0.0, Y: 0.0 }, &line.layout, &self.brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            // The whole row takes the click, not just the words.
            let r = rect(x, top.max(TOP), column_w(), (top + line.h * s).min(BOTTOM) - top.max(TOP));
            self.hit(Hit::Lyrics(NudgeHit::Seek(i as u16)), r);
        }
        unsafe {
            dc.SetTransform(&(Matrix3x2::translation(off, 0.0) * self.canvas.base.get()));
            dc.PopAxisAlignedClip();
        }
        // Chips over the top lines, which have faded out there anyway.
        self.draw_chips(x + column_w(), TOP + 9.0);
        self.canvas.alpha.set(base);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(lines: &[(f32, &str)]) -> Lyrics {
        Lyrics { key: 1, lines: lines.iter().map(|(t, s)| (*t, s.to_string())).collect(), offset: 0.0 }
    }

    #[test]
    fn a_note_stands_for_the_wait_and_the_gaps() {
        let l = song(&[(12.0, "first"), (15.0, ""), (20.0, "second")]);
        let shown: Vec<&str> = shown_lines(&l).iter().map(|x| x.1).collect();
        assert_eq!(shown, ["\u{266A}", "first", "\u{266A}", "second"]);
        assert_eq!(sung(&l, 3.0), 0);
        assert_eq!(sung(&l, 12.5), 1);
        assert_eq!(sung(&l, 25.0), 3);
        // Singing from the start: no note first.
        let l = song(&[(0.5, "first"), (4.0, "second")]);
        assert_eq!(shown_lines(&l).len(), 2);
        assert_eq!(sung(&l, 0.0), 0);
        assert_eq!(sung(&l, 4.0), 1);
    }

    #[test]
    fn lines_fade_out_towards_the_ends() {
        assert_eq!(fade(0.0), 1.0);
        assert_eq!(fade(0.3), 1.0);
        assert!(fade(0.6) < 1.0 && fade(0.6) > fade(0.9));
        assert_eq!(fade(1.0), 0.0);
        assert_eq!(fade(1.5), 0.0);
    }
}
