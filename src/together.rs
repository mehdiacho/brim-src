//! Music and the focus timer at once. Alone, the timer has the live notch to itself; with music
//! playing it shows in one of three ways (setting `together`):
//! - **Stacked:** a thinner row under the music with the timer's ring, phase and clock.
//! - **Split:** the timer in a small bubble of its own beside the notch, splitting off like a
//!   droplet. A notification or the bell needs the bubble more, and the timer drops under the
//!   music until it's free.
//! - **Take turns:** the music and the timer share the notch a few seconds each; the timer keeps
//!   it for its last ten seconds.

use crate::app::{App, SIZE_IDLE, SIZE_LIVE, SIZE_LYRIC};
use crate::bubble::Blob;
use crate::draw::{Align, CX, GREY};
use crate::shape::Shape;
use crate::util::{rect, with_alpha};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Together {
    #[default]
    Stacked,
    Split,
    Rotate,
}

impl Together {
    pub fn parse(s: &str) -> Self {
        match s {
            "split" => Together::Split,
            "rotate" => Together::Rotate,
            _ => Together::Stacked,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Together::Stacked => "stacked",
            Together::Split => "split",
            Together::Rotate => "rotate",
        }
    }

    pub const LABELS: &'static [&'static str] = &["Stacked", "Split", "Take turns"];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn next(self) -> Self {
        match self {
            Together::Stacked => Together::Split,
            Together::Split => Together::Rotate,
            Together::Rotate => Together::Stacked,
        }
    }

    /// DIPs the window reaches past its usual width on the right, for the timer's bubble.
    pub fn extra_width(self) -> f32 {
        if self == Together::Split { BUBBLE.0 + 26.0 } else { 0.0 }
    }
}

/// Where the running timer shows in the live notch.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Place {
    /// Not running, or the music's turn.
    #[default]
    Gone,
    /// The whole live notch.
    Pill,
    /// A row under the music.
    Under,
    /// Its own bubble beside the notch.
    Bubble,
}

/// The row under the music: its height, and the narrowest the notch gets to hold it.
pub const UNDER_H: f32 = 18.0;
const UNDER_W: f32 = 150.0;
/// The timer's bubble.
pub const BUBBLE: (f32, f32) = (84.0, 26.0);
/// Taking turns: seconds each, and the timer keeps the notch for its last this many.
const TURN_S: f32 = 8.0;
const HOLD_S: f32 = 10.0;

impl App {
    /// Where the running timer shows now.
    pub fn timer_place(&self) -> Place {
        if !self.live() || !self.pomodoro.running() {
            return Place::Gone;
        }
        if self.media.is_none() || self.shape() == Shape::Sun {
            return Place::Pill;
        }
        match self.settings.together {
            Together::Stacked => Place::Under,
            Together::Split if self.bubble_taken() || self.settings.notch_edge != crate::edge::Edge::Top => Place::Under,
            Together::Split => Place::Bubble,
            Together::Rotate if self.timer_turn() => Place::Pill,
            Together::Rotate => Place::Gone,
        }
    }

    /// Taking turns, the timer has the notch: first as it starts, then every other few seconds,
    /// and all its last ten.
    fn timer_turn(&self) -> bool {
        let p = &self.pomodoro;
        let gone = p.mode.secs() - p.remaining();
        p.remaining() < HOLD_S || (gone / TURN_S) as u64 % 2 == 0
    }

    /// The live notch's size: the music (the bar or the sung line), or the timer alone, with the
    /// timer's row under the music when stacked.
    pub fn live_size(&self) -> (f32, f32) {
        let place = self.timer_place();
        let (w, h) = if place == Place::Pill {
            SIZE_LIVE
        } else if self.lyric_pill() {
            SIZE_LYRIC
        } else {
            self.bar_size(true).unwrap_or(SIZE_IDLE)
        };
        if place == Place::Under { (w.max(UNDER_W), h + UNDER_H) } else { (w, h) }
    }

    /// Called every tick: taking turns, or a notification taking the bubble, moves the timer.
    pub fn follow_timer(&mut self) {
        let place = self.timer_place();
        if place != self.timer_at {
            self.timer_at = place;
            self.retarget();
        }
    }

    /// The timer alone in the live notch: its ring on the left and its clock on the right.
    pub fn draw_timer_pill(&self) {
        let p = &self.pomodoro;
        let (w, h) = SIZE_LIVE;
        let left = CX - w / 2.0;
        let c = p.mode.color();
        self.ring(left + 14.0, h / 2.0, 6.5, 2.5, with_alpha(c, 0.25));
        self.arc(left + 14.0, h / 2.0, 6.5, p.fraction(), 2.5, c);
        self.text_at(&p.clock(), &self.gfx.fonts.osd, rect(left + w - 70.0, 0.0, 60.0, h), c, Align::Right);
    }

    /// The timer's row under the music: a faint line, then its ring, its phase and its clock. It
    /// shows as the notch grows down to make room.
    pub fn draw_timer_row(&self) {
        let (x, w, h, _) = self.pill();
        let top = crate::draw::bar_h();
        let k = ((h - top) / UNDER_H).clamp(0.0, 1.0);
        if k < 0.05 {
            return;
        }
        let base = self.canvas.alpha.get();
        self.canvas.alpha.set(base * k);
        let p = &self.pomodoro;
        let c = p.mode.color();
        let fonts = &self.gfx.fonts;
        let cy = top + UNDER_H / 2.0 - 1.0;
        self.line(x + 14.0, top, x + w - 14.0, top, with_alpha(GREY, 0.18), 1.0);
        self.ring(x + 18.0, cy, 4.5, 2.0, with_alpha(c, 0.25));
        self.arc(x + 18.0, cy, 4.5, p.fraction(), 2.0, c);
        self.text(p.mode.label(), &fonts.small, rect(x + 28.0, top, w - 90.0, UNDER_H - 2.0), GREY);
        self.text_at(&p.clock(), &fonts.body, rect(x + w - 70.0, top, 56.0, UNDER_H - 2.0), c, Align::Right);
        self.canvas.alpha.set(base);
    }

    /// The timer in its bubble: its ring and its clock.
    pub fn draw_timer_bubble(&self, b: &Blob) {
        let p = &self.pomodoro;
        let c = p.mode.color();
        let cy = (b.t + b.h) / 2.0;
        self.ring(b.l + 15.0, cy, 6.0, 2.5, with_alpha(c, 0.25));
        self.arc(b.l + 15.0, cy, 6.0, p.fraction(), 2.5, c);
        self.text_at(&p.clock(), &self.gfx.fonts.osd, rect(b.l + 26.0, 0.0, b.w - 36.0, b.t + b.h), c, Align::Right);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_round_trip() {
        for t in [Together::Stacked, Together::Split, Together::Rotate] {
            assert_eq!(Together::parse(t.key()), t);
            assert!(!Together::LABELS[t.index()].is_empty());
        }
        assert_eq!(Together::parse("junk"), Together::Stacked);
        assert_eq!(Together::Rotate.next(), Together::Stacked);
        assert_eq!(Together::Stacked.extra_width(), 0.0);
    }
}
