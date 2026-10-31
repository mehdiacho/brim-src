//! Focus timer: focus rounds with a short break after each, and a long break after the last round
//! of a set. 25, 5 and 15 minutes and 4 rounds unless changed in Settings (`Plan`). Finishing a
//! phase starts the next one.

use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::app::{App, Hit};
use crate::draw::{Align, CHIP, cl, cr, GREY, Style, WHITE};
use crate::util::{rect, rgba, with_alpha};

/// How long each phase lasts, in minutes, and how many focus rounds earn the long break.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Plan {
    pub focus: u32,
    pub short: u32,
    pub long: u32,
    pub rounds: u32,
}

/// What Settings offers for each, in minutes (rounds for the last): (min, max, step).
pub const FOCUS_RANGE: (u32, u32, u32) = (5, 120, 5);
pub const SHORT_RANGE: (u32, u32, u32) = (1, 30, 1);
pub const LONG_RANGE: (u32, u32, u32) = (5, 60, 5);
pub const ROUNDS_RANGE: (u32, u32, u32) = (2, 8, 1);

impl Default for Plan {
    fn default() -> Self {
        Self { focus: 25, short: 5, long: 15, rounds: 4 }
    }
}

impl Plan {
    pub fn secs(&self, mode: Mode) -> f32 {
        60.0 * match mode {
            Mode::Focus => self.focus,
            Mode::Short => self.short,
            Mode::Long => self.long,
        } as f32
    }

    /// Every value on a step Settings offers, and within range.
    pub fn tidy(self) -> Self {
        let fit = |v: u32, (min, max, step): (u32, u32, u32)| ((v.clamp(min, max) - min + step / 2) / step * step + min).min(max);
        Self { focus: fit(self.focus, FOCUS_RANGE), short: fit(self.short, SHORT_RANGE), long: fit(self.long, LONG_RANGE), rounds: fit(self.rounds, ROUNDS_RANGE) }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Focus,
    Short,
    Long,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Focus => "Focus",
            Mode::Short => "Short break",
            Mode::Long => "Long break",
        }
    }

    pub fn color(self) -> D2D1_COLOR_F {
        match self {
            Mode::Focus => rgba(255, 98, 86, 1.0),
            Mode::Short => rgba(84, 214, 158, 1.0),
            Mode::Long => rgba(108, 158, 255, 1.0),
        }
    }
}

pub struct Pomodoro {
    pub mode: Mode,
    /// When the running phase ends; `None` while paused.
    ends: Option<Instant>,
    /// Seconds left while paused.
    left: f32,
    /// Focus rounds finished since the last long break.
    pub round: u32,
    pub plan: Plan,
}

impl Pomodoro {
    pub fn new(plan: Plan) -> Self {
        Self { mode: Mode::Focus, ends: None, left: plan.secs(Mode::Focus), round: 0, plan }
    }

    /// New lengths from Settings. A phase that hasn't started yet takes its new length at once; a
    /// running or paused one keeps going, and the next phase (or a reset) uses the new lengths.
    pub fn set_plan(&mut self, plan: Plan) {
        let fresh = self.ends.is_none() && self.left == self.plan.secs(self.mode);
        self.plan = plan;
        if fresh {
            self.left = plan.secs(self.mode);
        }
    }

    pub fn running(&self) -> bool {
        self.ends.is_some()
    }

    pub fn remaining(&self) -> f32 {
        match self.ends {
            Some(e) => e.saturating_duration_since(Instant::now()).as_secs_f32(),
            None => self.left,
        }
    }

    /// Share of the phase still to go, 1 at the start.
    pub fn fraction(&self) -> f32 {
        (self.remaining() / self.plan.secs(self.mode)).clamp(0.0, 1.0)
    }

    /// Whole seconds left, as m:ss (25:00 at the start of a 25-minute focus, 0:01 just before the end).
    pub fn clock(&self) -> String {
        crate::util::mmss(self.remaining().ceil())
    }

    pub fn toggle(&mut self) {
        if self.ends.is_some() {
            self.left = self.remaining();
            self.ends = None;
        } else {
            self.ends = Some(Instant::now() + Duration::from_secs_f32(self.left.max(1.0)));
        }
    }

    pub fn reset(&mut self) {
        self.ends = None;
        self.left = self.plan.secs(self.mode);
    }

    pub fn select(&mut self, mode: Mode) {
        // Skipping an earned long break still starts a fresh set of rounds; otherwise the count
        // runs past the plan's rounds and every later focus round ends in another long break.
        if self.round >= self.plan.rounds && mode != Mode::Long {
            self.round = 0;
        }
        self.mode = mode;
        self.reset();
    }

    /// If the running phase is over, move on to the next one (already running) and return the
    /// phase that ended.
    pub fn poll(&mut self) -> Option<Mode> {
        if Instant::now() < self.ends? {
            return None;
        }
        let ended = self.mode;
        let next = match ended {
            Mode::Focus => {
                self.round += 1;
                if self.round >= self.plan.rounds { Mode::Long } else { Mode::Short }
            }
            Mode::Long => {
                self.round = 0;
                Mode::Focus
            }
            Mode::Short => Mode::Focus,
        };
        self.mode = next;
        self.left = self.plan.secs(next);
        self.ends = Some(Instant::now() + Duration::from_secs_f32(self.left));
        Some(ended)
    }
}

impl App {
    pub fn draw_focus(&self) {
        let p = &self.pomodoro;
        let fonts = &self.gfx.fonts;
        let tint = p.mode.color();

        // Ring that empties as the phase runs, with a soft glow while it's running.
        let (cx, cy, r) = (cl() + 50.0, 92.0, 40.0);
        if p.running() {
            self.ring(cx, cy, r, 17.0, with_alpha(tint, 0.06));
            self.ring(cx, cy, r, 11.0, with_alpha(tint, 0.12));
        }
        self.ring(cx, cy, r, 6.0, with_alpha(tint, 0.2));
        self.arc(cx, cy, r, p.fraction(), 6.0, tint);
        let glyph = if p.mode == Mode::Focus { "\u{E916}" } else { "\u{E708}" };
        self.text_at(glyph, &fonts.icon_huge, rect(cx - r, cy - r, 2.0 * r, 2.0 * r), WHITE, Align::Centre);

        let tx = cl() + 112.0;
        self.text(&p.clock(), &fonts.clock, rect(tx, 38.0, 170.0, 46.0), WHITE);
        let label = match p.mode {
            Mode::Focus => format!("Focus · round {} of {}", p.round + 1, p.plan.rounds),
            m => m.label().to_string(),
        };
        self.text(&label, &fonts.body, rect(tx + 2.0, 84.0, 220.0, 18.0), GREY);

        let px = cr() - 22.0;
        let play = if p.running() { "\u{E769}" } else { "\u{E768}" };
        self.round_button(Hit::FocusToggle, px, 62.0, 21.0, play, tint);
        self.round_button(Hit::FocusReset, px - 52.0, 62.0, 16.0, "\u{E72C}", CHIP);

        let mut x = tx;
        for m in [Mode::Focus, Mode::Short, Mode::Long] {
            let style = if p.mode == m { Style::Tint(m.color()) } else { Style::Plain };
            self.pill_button(Hit::FocusMode(m), rect(x, 114.0, 88.0, 26.0), None, m.label(), style);
            x += 94.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fourth_round_earns_the_long_break() {
        let mut p = Pomodoro::new(Plan::default());
        let mut seen = Vec::new();
        for _ in 0..8 {
            p.ends = Some(Instant::now() - Duration::from_secs(1));
            p.poll();
            seen.push(p.mode);
        }
        use Mode::*;
        assert_eq!(seen, [Short, Focus, Short, Focus, Short, Focus, Long, Focus]);
        assert_eq!(p.round, 0);
    }

    #[test]
    fn skipping_the_long_break_starts_new_rounds() {
        let mut p = Pomodoro::new(Plan::default());
        for _ in 0..7 {
            p.ends = Some(Instant::now() - Duration::from_secs(1));
            p.poll();
        }
        assert_eq!((p.mode, p.round), (Mode::Long, p.plan.rounds));
        p.select(Mode::Focus);
        assert_eq!(p.round, 0);
        p.toggle();
        p.ends = Some(Instant::now() - Duration::from_secs(1));
        p.poll();
        assert_eq!(p.mode, Mode::Short);
    }

    #[test]
    fn pause_keeps_the_time_left() {
        let mut p = Pomodoro::new(Plan::default());
        p.toggle();
        p.toggle();
        assert!(!p.running());
        assert!(p.remaining() > p.plan.secs(Mode::Focus) - 1.0);
        assert_eq!(p.clock(), "25:00");
    }

    #[test]
    fn a_plan_of_your_own_sets_the_lengths_and_the_rounds() {
        let plan = Plan { focus: 50, short: 10, long: 30, rounds: 2 };
        let mut p = Pomodoro::new(plan);
        assert_eq!(p.clock(), "50:00");
        let mut seen = Vec::new();
        for _ in 0..4 {
            p.ends = Some(Instant::now() - Duration::from_secs(1));
            p.poll();
            seen.push((p.mode, p.remaining().round() as u32));
        }
        use Mode::*;
        assert_eq!(seen, [(Short, 600), (Focus, 3000), (Long, 1800), (Focus, 3000)]);
    }

    #[test]
    fn a_new_plan_reaches_a_phase_that_hasnt_started() {
        let mut p = Pomodoro::new(Plan::default());
        p.set_plan(Plan { focus: 45, ..Plan::default() });
        assert_eq!(p.clock(), "45:00");
        // Started: it keeps its time; a reset takes the new length.
        p.toggle();
        p.set_plan(Plan { focus: 10, ..Plan::default() });
        assert!(p.remaining() > 44.0 * 60.0);
        p.reset();
        assert_eq!(p.clock(), "10:00");
    }

    #[test]
    fn plans_are_tidied_onto_the_steps() {
        assert_eq!(Plan { focus: 27, short: 0, long: 200, rounds: 9 }.tidy(), Plan { focus: 25, short: 1, long: 60, rounds: 8 });
        assert_eq!(Plan { focus: 28, short: 7, long: 17, rounds: 3 }.tidy(), Plan { focus: 30, short: 7, long: 15, rounds: 3 });
        assert_eq!(Plan::default().tidy(), Plan::default());
    }
}
