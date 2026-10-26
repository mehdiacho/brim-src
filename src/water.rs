//! Water reminder: a daily goal split into one sip every 15 minutes across your active hours,
//! a bottle that needs refilling, and an hourly tally. Kept in `water.txt`.

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::app::{App, Hit};
use crate::draw::{Align, cl, cr, DIM, FAINT, GREY, Icon, RED, Style, WHITE};
use crate::util::{hhmm, load_pairs, rect, rgba, save_text, with_alpha};

pub const BLUE: D2D1_COLOR_F = rgba(80, 170, 255, 1.0);
pub const GOALS: [u32; 4] = [1500, 2000, 2500, 3000];
/// Minutes between reminders.
const SLOT: u32 = 15;
pub const SNOOZE_MIN: u32 = 10;
const BOTTLE_STEP: u32 = 50;
const HOUR_STEP: u32 = 30;
/// Width of the reminders card on the settings view.
const CARD_W: f32 = 96.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum View {
    Main,
    Settings,
}

pub struct Water {
    /// Bottle size, ml.
    pub bottle: u32,
    /// Daily goal, ml.
    pub goal: u32,
    /// Active hours, minutes after midnight.
    pub start: u32,
    pub end: u32,
    pub remind: bool,
    /// Day the tally below belongs to (yyyymmdd).
    pub day: u32,
    pub taken: u32,
    /// Drunk from the current bottle since it was last refilled.
    pub in_bottle: u32,
    /// Reminder slots already announced today.
    pub fired: u32,
    pub hours: [u32; 24],
    /// Minute of the day a snoozed reminder comes back.
    pub snooze: Option<u32>,
    pub view: View,
    /// Right-hand panel: 0 the goal ring, 1 the hourly chart.
    pub sub: u8,
    pub confirm_reset: bool,
}

impl Water {
    fn defaults() -> Self {
        Self {
            bottle: 500,
            goal: 2000,
            start: 8 * 60,
            end: 17 * 60,
            remind: false,
            day: 0,
            taken: 0,
            in_bottle: 0,
            fired: 0,
            hours: [0; 24],
            snooze: None,
            view: View::Main,
            sub: 0,
            confirm_reset: false,
        }
    }

    pub fn load() -> Self {
        let mut w = Self::defaults();
        for (k, v) in load_pairs("water.txt") {
            let n = v.parse::<u32>().unwrap_or(0);
            match k.as_str() {
                "bottle" => w.bottle = n.clamp(250, 2000),
                "goal" => w.goal = n.clamp(500, 5000),
                "start" => w.start = n.min(23 * 60),
                "end" => w.end = n.min(24 * 60),
                "remind" => w.remind = n == 1,
                "day" => w.day = n,
                "taken" => w.taken = n,
                "inb" => w.in_bottle = n,
                "fired" => w.fired = n,
                "hours" => {
                    for (slot, h) in w.hours.iter_mut().zip(v.split(',')) {
                        *slot = h.parse().unwrap_or(0);
                    }
                }
                _ => {}
            }
        }
        if w.end < w.start + 60 {
            w.end = (w.start + 60).min(24 * 60);
        }
        w
    }

    pub fn save(&self) {
        if cfg!(test) {
            return;
        }
        let hours: Vec<String> = self.hours.iter().map(u32::to_string).collect();
        save_text(
            "water.txt",
            &format!(
                "bottle={}\ngoal={}\nstart={}\nend={}\nremind={}\nday={}\ntaken={}\ninb={}\nfired={}\nhours={}\n",
                self.bottle,
                self.goal,
                self.start,
                self.end,
                self.remind as u8,
                self.day,
                self.taken,
                self.in_bottle,
                self.fired,
                hours.join(",")
            ),
        );
    }

    pub fn slots(&self) -> u32 {
        ((self.end - self.start) / SLOT).max(1)
    }

    /// One reminder's share of the goal, ml.
    pub fn sip(&self) -> u32 {
        (self.goal as f32 / self.slots() as f32).round().max(1.0) as u32
    }

    pub fn per_bottle(&self) -> u32 {
        (self.bottle as f32 / self.sip() as f32).round() as u32
    }

    pub fn refills(&self) -> u32 {
        self.goal.div_ceil(self.bottle).saturating_sub(1)
    }

    pub fn percent(&self) -> u32 {
        (self.taken * 100 / self.goal.max(1)).min(999)
    }

    /// Start a fresh tally when the date has changed.
    pub fn roll(&mut self, day: u32) {
        if self.day != day {
            self.day = day;
            self.taken = 0;
            self.in_bottle = 0;
            self.fired = 0;
            self.hours = [0; 24];
            self.snooze = None;
            self.save();
        }
    }

    /// Log one sip at `minute`. True when the bottle should now be empty.
    pub fn drink(&mut self, minute: u32) -> bool {
        let sip = self.sip();
        self.taken += sip;
        self.hours[(minute / 60).min(23) as usize] += sip;
        self.in_bottle += sip;
        self.snooze = None;
        self.save();
        self.in_bottle >= self.bottle
    }

    pub fn refill(&mut self) {
        self.in_bottle = 0;
        self.save();
    }

    /// True when a reminder is due at `minute` (and records that it was shown).
    pub fn due(&mut self, minute: u32) -> bool {
        if !self.remind || self.taken >= self.goal {
            return false;
        }
        if let Some(at) = self.snooze {
            if minute >= at {
                self.snooze = None;
                // The snoozed reminder stands in for any slots that passed meanwhile.
                self.catch_up(minute);
                self.save();
                return true;
            }
            return false;
        }
        if minute < self.start + SLOT || minute > self.end {
            return false;
        }
        let slot = (minute - self.start) / SLOT;
        if slot > self.fired {
            self.fired = slot;
            self.save();
            return true;
        }
        false
    }

    pub fn reset_today(&mut self, minute: u32) {
        self.taken = 0;
        self.in_bottle = 0;
        self.hours = [0; 24];
        self.snooze = None;
        // Don't fire a catch-up reminder straight after a reset.
        self.fired = minute.saturating_sub(self.start) / SLOT;
        self.save();
    }

    /// Count every slot up to `minute` as fired, so none of them brings a catch-up reminder.
    pub fn catch_up(&mut self, minute: u32) {
        self.fired = self.fired.max(minute.saturating_sub(self.start) / SLOT);
    }

    pub fn step_bottle(&mut self, up: bool) {
        self.bottle = if up { self.bottle + BOTTLE_STEP } else { self.bottle.saturating_sub(BOTTLE_STEP) }.clamp(250, 2000);
        self.save();
    }

    /// Move the start of active hours. `fired` counts slots from `start`, so it is recounted from
    /// `minute` against the new start: moving later doesn't silence the rest of the day, and moving
    /// earlier doesn't fire a catch-up at once.
    pub fn step_start(&mut self, up: bool, minute: u32) {
        let s = if up { self.start + HOUR_STEP } else { self.start.saturating_sub(HOUR_STEP) };
        self.start = s.min(self.end - 60);
        self.fired = minute.saturating_sub(self.start) / SLOT;
        self.save();
    }

    pub fn step_end(&mut self, up: bool) {
        let e = if up { self.end + HOUR_STEP } else { self.end.saturating_sub(HOUR_STEP) };
        self.end = e.clamp(self.start + 60, 24 * 60);
        self.save();
    }
}

fn litres(ml: u32) -> String {
    format!("{:.1}", ml as f32 / 1000.0)
}

impl App {
    pub fn draw_water(&self) {
        match self.water.view {
            View::Main => self.draw_water_main(),
            View::Settings => self.draw_water_settings(),
        }
    }

    fn draw_water_main(&self) {
        let w = &self.water;
        let fonts = &self.gfx.fonts;

        let amount = litres(w.taken);
        self.text(&amount, &fonts.big, rect(cl(), 34.0, 140.0, 42.0), WHITE);
        let aw = self.width(&amount, &fonts.big);
        self.text(&format!("/ {} L", litres(w.goal)), &fonts.body, rect(cl() + aw + 6.0, 46.0, 90.0, 26.0), GREY);

        // Reminder switch with a bell on the knob.
        let sw = rect(cl() + 190.0, 44.0, 40.0, 22.0);
        self.toggle_switch(Hit::WaterBell, sw, w.remind, BLUE, "\u{EA8F}");

        let state = if w.remind { "reminders on" } else { "reminders off" };
        self.text(&format!("Today · {}% · {state}", w.percent()), &fonts.small, rect(cl(), 76.0, 230.0, 16.0), GREY);
        let frac = (w.taken as f32 / w.goal.max(1) as f32).min(1.0);
        self.fill(rect(cl(), 98.0, 230.0, 5.0), 2.5, DIM);
        self.fill(rect(cl(), 98.0, (230.0 * frac).max(5.0), 5.0), 2.5, BLUE);

        self.pill_button(Hit::Drink, rect(cl(), 112.0, 98.0, 28.0), Some(Icon::Drop), "Drink", Style::Tint(BLUE));
        self.pill_button(Hit::WaterSettings, rect(cl() + 106.0, 112.0, 104.0, 28.0), Some(Icon::Glyph("\u{E713}")), "Settings", Style::Plain);

        let divider = cl() + 248.0;
        self.fill(rect(divider, 42.0, 1.0, 100.0), 0.0, FAINT);

        // Sub-page dots for the right-hand panel.
        for i in 0..2u8 {
            let on = w.sub == i;
            let (dx, dy) = (cr() - 20.0 + i as f32 * 10.0, 40.0);
            self.circle(dx, dy, if on { 3.0 } else { 2.5 }, if on { WHITE } else { DIM });
            self.hit(Hit::WaterSub(i), rect(dx - 5.0, dy - 6.0, 10.0, 12.0));
        }

        let (rx, rw) = (divider + 14.0, cr() - divider - 14.0);
        if w.sub == 0 {
            let (cx, cy, r) = (rx + rw / 2.0, 92.0, 38.0);
            self.ring(cx, cy, r, 7.0, DIM);
            self.arc(cx, cy, r, frac, 7.0, BLUE);
            self.text_at(&w.percent().to_string(), &fonts.title, rect(cx - r, cy - 16.0, 2.0 * r, 22.0), WHITE, Align::Centre);
            self.drop_icon(cx - 8.0, cy + 13.0, 9.0, BLUE);
            self.text(&"%", &fonts.small, rect(cx - 1.0, cy + 6.0, 20.0, 14.0), GREY);
        } else {
            self.draw_water_chart(rx, rw);
        }
    }

    /// Hourly intake over the active hours.
    fn draw_water_chart(&self, x: f32, w: f32) {
        let water = &self.water;
        let fonts = &self.gfx.fonts;
        let first = water.start / 60;
        let last = (water.end.saturating_sub(1) / 60).max(first);
        let n = (last - first + 1) as f32;
        let peak = (first..=last).map(|h| water.hours[h as usize]).max().unwrap_or(0);
        let scale = peak.max(250).div_ceil(250) * 250;
        let (top, bottom) = (50.0, 128.0);
        let plot_w = w - 34.0;
        for (i, y) in [(scale, top), (scale / 2, (top + bottom) / 2.0), (0, bottom)] {
            self.fill(rect(x, y, plot_w, 1.0), 0.0, FAINT);
            self.text(&i.to_string(), &fonts.tiny, rect(x + plot_w + 4.0, y - 7.0, 32.0, 14.0), GREY);
        }
        let slot = plot_w / n;
        let bw = (slot - 4.0).clamp(2.0, 10.0);
        for h in first..=last {
            let i = (h - first) as f32;
            let bx = x + i * slot + (slot - bw) / 2.0;
            let v = water.hours[h as usize] as f32 / scale as f32;
            self.fill(rect(bx, top, bw, bottom - top), bw / 2.0, with_alpha(WHITE, 0.05));
            if v > 0.0 {
                let bh = ((bottom - top) * v).max(bw);
                self.fill(rect(bx, bottom - bh, bw, bh), bw / 2.0, BLUE);
            }
            if (h - first) % 3 == 0 {
                self.text_at(&format!("{h:02}"), &fonts.tiny, rect(bx - 10.0, bottom + 3.0, bw + 20.0, 13.0), GREY, Align::Centre);
            }
        }
    }

    fn draw_water_settings(&self) {
        let w = &self.water;
        let fonts = &self.gfx.fonts;
        let row = |label: &str, cy: f32| self.text(label, &fonts.osd, rect(cl(), cy - 10.0, 56.0, 20.0), WHITE);
        let stepper = |minus: Hit, plus: Hit, x: f32, cy: f32, value: &str, vw: f32| {
            self.round_button(minus, x + 11.0, cy, 11.0, "\u{E738}", crate::draw::CHIP);
            self.text_at(value, &fonts.osd, rect(x + 24.0, cy - 10.0, vw, 20.0), WHITE, Align::Centre);
            self.round_button(plus, x + 24.0 + vw + 13.0, cy, 11.0, "\u{E710}", crate::draw::CHIP);
        };

        row("Bottle", 52.0);
        stepper(Hit::Bottle(false), Hit::Bottle(true), cl() + 54.0, 52.0, &format!("{} ml", w.bottle), 62.0);
        let note = format!("{} ml a sip · {} per bottle", w.sip(), w.per_bottle());
        self.text(&note, &fonts.small, rect(cl() + 178.0, 44.0, 146.0, 16.0), GREY);

        row("Goal", 87.0);
        for (i, g) in GOALS.iter().enumerate() {
            let style = if w.goal == *g { Style::Tint(BLUE) } else { Style::Plain };
            self.pill_button(Hit::Goal(i as u8), rect(cl() + 54.0 + i as f32 * 64.0, 74.0, 58.0, 26.0), None, &format!("{} L", litres(*g)), style);
        }

        row("Hours", 122.0);
        stepper(Hit::StartTime(false), Hit::StartTime(true), cl() + 54.0, 122.0, &hhmm(w.start), 46.0);
        self.text_at("to", &fonts.small, rect(cl() + 160.0, 114.0, 22.0, 16.0), GREY, Align::Centre);
        stepper(Hit::EndTime(false), Hit::EndTime(true), cl() + 184.0, 122.0, &hhmm(w.end), 46.0);

        // A fixed width from the right edge, so a narrower panel takes the room from the gap.
        let card = rect(cr() - CARD_W, 38.0, CARD_W, 70.0);
        self.fill(card, 12.0, with_alpha(BLUE, 0.12));
        self.text_at(&w.slots().to_string(), &fonts.title, rect(card.left, 42.0, card.right - card.left, 22.0), BLUE, Align::Centre);
        self.text_at("reminders", &fonts.tiny, rect(card.left, 63.0, card.right - card.left, 13.0), GREY, Align::Centre);
        self.fill(rect(card.left + 16.0, 79.0, card.right - card.left - 32.0, 1.0), 0.0, FAINT);
        let refills = match w.refills() {
            1 => "1 refill".to_string(),
            n => format!("{n} refills"),
        };
        self.text_at(&refills, &fonts.small, rect(card.left, 84.0, card.right - card.left, 18.0), WHITE, Align::Centre);

        let (label, style) = if w.confirm_reset { ("Sure?", Style::Tint(RED)) } else { ("Reset today", Style::Plain) };
        self.pill_button(Hit::WaterReset, rect(card.left, 114.0, card.right - card.left, 26.0), Some(Icon::Glyph("\u{E74D}")), label, style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Water {
        Water { remind: true, ..Water::defaults() }
    }

    #[test]
    fn splits_the_goal_into_sips() {
        let w = sample();
        assert_eq!(w.slots(), 36);
        assert_eq!(w.sip(), 56);
        assert_eq!(w.per_bottle(), 9);
        assert_eq!(w.refills(), 3);
    }

    #[test]
    fn reminders_fire_once_per_slot() {
        let mut w = sample();
        // Nothing before the first slot has passed, or outside active hours.
        assert!(!w.due(8 * 60 + 10));
        assert!(!w.due(18 * 60));
        assert!(w.due(8 * 60 + 15));
        assert!(!w.due(8 * 60 + 16));
        assert!(w.due(8 * 60 + 31));
        // A snooze brings it back once, at the snoozed minute.
        w.snooze = Some(9 * 60);
        assert!(!w.due(8 * 60 + 59));
        assert!(w.due(9 * 60));
        assert!(w.snooze.is_none());
        // Goal met: no more reminders.
        w.taken = w.goal;
        assert!(!w.due(10 * 60));
    }

    #[test]
    fn a_snooze_absorbs_the_slots_it_spans() {
        let mut w = sample();
        assert!(w.due(8 * 60 + 15));
        w.snooze = Some(8 * 60 + 39);
        assert!(!w.due(8 * 60 + 30));
        assert!(w.due(8 * 60 + 39));
        // The 08:30 slot was covered by the snoozed reminder; no second prompt a minute later.
        assert!(!w.due(8 * 60 + 40));
        assert!(w.due(8 * 60 + 45));
    }

    #[test]
    fn moving_the_start_recounts_fired_slots() {
        let mut w = sample();
        assert!(w.due(13 * 60));
        assert_eq!(w.fired, 20);
        // Start moves from 08:00 to 12:00 at 13:00: reminders carry on through the afternoon.
        for _ in 0..8 {
            w.step_start(true, 13 * 60);
        }
        assert_eq!(w.start, 12 * 60);
        assert!(!w.due(13 * 60 + 1));
        assert!(w.due(13 * 60 + 15));
        // Moving it back earlier doesn't fire a catch-up straight away.
        for _ in 0..8 {
            w.step_start(false, 13 * 60 + 16);
        }
        assert!(!w.due(13 * 60 + 17));
    }

    #[test]
    fn bottle_empties_after_its_sips() {
        let mut w = sample();
        let sips: Vec<bool> = (0..w.per_bottle()).map(|_| w.drink(9 * 60)).collect();
        assert!(sips[..sips.len() - 1].iter().all(|e| !e));
        assert!(*sips.last().unwrap());
        assert_eq!(w.hours[9], w.sip() * w.per_bottle());
    }
}
