//! Live activities, and more than one at once. Besides music and the focus timer, the live notch
//! shows a call (the mic or camera in use), a screen recording and a download. Alone, each has
//! the live notch to itself; with others it shows in one of three ways (setting `together`):
//! - **Stacked:** each of the others as a thinner row under the first. On the half-sun they're
//!   bands round its rim, each one's words laid along its curve.
//! - **Split:** the second in a small bubble of its own beside the notch, splitting off like a
//!   droplet (a little half-sun beside the half-sun), and any more stacked. A notification or the
//!   bell needs the bubble more, and the second drops under the first until it's free.
//! - **Take turns:** they share the notch a few seconds each; the timer keeps it for its last ten
//!   seconds.
//!
//! The first is whichever comes first in `Activity`'s order: music, a call, a recording, the
//! timer, a download.

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::app::{App, SIZE_IDLE, SIZE_LIVE, SIZE_LYRIC};
use crate::bubble::Blob;
use crate::draw::{Align, CX, GREEN, GREY, Icon, RED};
use crate::shape::{Curve, SUN_LIVE, Shape};
use crate::util::{mmss, rect, with_alpha};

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

    /// DIPs the window reaches past its usual width on the right, for the second one's bubble.
    pub fn extra_width(self) -> f32 {
        if self == Together::Split { BUBBLE.0 + 26.0 } else { 0.0 }
    }
}

/// Something the live notch can show, in the order they take the notch.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Activity {
    Music,
    Call,
    Record,
    Timer,
    Download,
}

/// Where each running activity shows.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Layout {
    /// The whole live notch.
    pub lead: Option<Activity>,
    /// Rows under it (bands round the half-sun).
    pub under: Vec<Activity>,
    /// Its own bubble beside the notch.
    pub bubble: Option<Activity>,
}

/// What a row, a bubble or the notch shows for an activity other than music: a ring filling up
/// (or an icon), a word or two and a value, all in its colour.
pub struct Glance {
    pub icon: &'static str,
    pub ring: Option<f32>,
    pub color: D2D1_COLOR_F,
    pub label: String,
    pub value: String,
}

/// A row under the first: its height, and the narrowest the notch gets to hold one.
pub const UNDER_H: f32 = 18.0;
const UNDER_W: f32 = 150.0;
/// At most this many rows; any more wait their turn.
const MAX_UNDER: usize = 2;
/// The second one's bubble, and the little half-sun it is beside the half-sun.
pub const BUBBLE: (f32, f32) = (84.0, 26.0);
pub const SUN_BUBBLE: (f32, f32) = (66.0, 34.0);
/// Each band adds this much round the half-sun: width, height.
const BAND: (f32, f32) = (48.0, 16.0);
/// Taking turns: seconds each, and the timer keeps the notch for its last this many.
const TURN_S: f32 = 8.0;
const HOLD_S: f32 = 10.0;
const DOWNLOAD_BLUE: D2D1_COLOR_F = crate::water::BLUE;

/// The half-sun's live size with `bands` bands round it.
pub fn sun_band(bands: usize) -> (f32, f32) {
    let n = bands as f32;
    (SUN_LIVE.0 + BAND.0 * n, SUN_LIVE.1 + BAND.1 * n)
}

impl App {
    /// The activities running now, first first.
    pub fn activities(&self) -> Vec<Activity> {
        let s = &self.settings;
        let mut v = Vec::new();
        if self.media.is_some() {
            v.push(Activity::Music);
        }
        if s.live_calls && self.capture.call().is_some() {
            v.push(Activity::Call);
        }
        if s.live_recording && self.capture.recording().is_some() {
            v.push(Activity::Record);
        }
        if self.pomodoro.running() {
            v.push(Activity::Timer);
        }
        if s.live_downloads && !self.downloads.is_empty() {
            v.push(Activity::Download);
        }
        v
    }

    /// Where each shows now.
    pub fn layout(&self) -> Layout {
        let mut l = Layout::default();
        if !self.live() {
            return l;
        }
        let all = self.activities();
        if all.len() > 1 && self.settings.together == Together::Rotate {
            l.lead = Some(self.turn(&all));
            return l;
        }
        let mut rest = all[1..].to_vec();
        l.lead = Some(all[0]);
        let split = self.settings.together == Together::Split && self.settings.notch_edge == crate::edge::Edge::Top;
        if split && !rest.is_empty() && !self.bubble_taken() {
            l.bubble = Some(rest.remove(0));
        }
        rest.truncate(MAX_UNDER);
        l.under = rest;
        l
    }

    /// Taking turns, whose turn it is: the timer for all its last ten seconds, otherwise each
    /// for a few seconds in order.
    fn turn(&self, all: &[Activity]) -> Activity {
        if all.contains(&Activity::Timer) && self.pomodoro.remaining() < HOLD_S {
            return Activity::Timer;
        }
        all[(self.start.elapsed().as_secs_f32() / TURN_S) as usize % all.len()]
    }

    /// Music has the live notch (the bar or the sung line).
    pub fn music_leads(&self) -> bool {
        self.layout().lead == Some(Activity::Music)
    }

    /// The live notch's size: the music (the bar or the sung line) or another activity, with a
    /// row for each stacked under it.
    pub fn live_size(&self) -> (f32, f32) {
        let (w, h) = self.lead_size();
        let n = self.layout().under.len() as f32;
        if n > 0.0 { (w.max(UNDER_W), h + UNDER_H * n) } else { (w, h) }
    }

    /// The size of the first activity alone, without the rows under it.
    pub fn lead_size(&self) -> (f32, f32) {
        match self.layout().lead {
            Some(Activity::Music) if self.lyric_pill() => SIZE_LYRIC,
            Some(Activity::Music) => self.bar_size(true).unwrap_or(SIZE_IDLE),
            Some(_) => SIZE_LIVE,
            None => SIZE_IDLE,
        }
    }

    /// The live half-sun's size, with a band for each stacked.
    pub fn sun_live(&self) -> (f32, f32) {
        sun_band(self.layout().under.len())
    }

    /// Called every tick: taking turns, a notification taking the bubble, or something starting
    /// or stopping moves things about.
    pub fn follow_live(&mut self) {
        let l = self.layout();
        // A call's or a recording's time counts up.
        let counting = |a: &Activity| matches!(a, Activity::Call | Activity::Record);
        self.dirty |= l.lead.iter().chain(&l.under).chain(&l.bubble).any(counting);
        if l != self.live_at {
            self.live_at = l;
            self.retarget();
        }
    }

    /// What `a` shows, except for music, which has its own layouts.
    pub fn glance(&self, a: Activity) -> Glance {
        let user = |u: Option<&crate::capture::User>| u.map_or((String::new(), String::new()), |u| (u.app.clone(), mmss(crate::capture::since_secs(u.since) as f32)));
        match a {
            Activity::Timer | Activity::Music => {
                let p = &self.pomodoro;
                Glance { icon: "", ring: Some(p.fraction()), color: p.mode.color(), label: p.mode.label().into(), value: p.clock() }
            }
            Activity::Call => {
                let (label, value) = user(self.capture.call());
                let icon = if self.capture.cam.is_empty() { "\u{E720}" } else { "\u{E714}" };
                Glance { icon, ring: None, color: GREEN, label, value }
            }
            Activity::Record => {
                let (label, value) = user(self.capture.recording());
                Glance { icon: "\u{E7C8}", ring: None, color: RED, label, value }
            }
            Activity::Download => {
                let d = &self.downloads;
                let busy: Vec<_> = d.iter().filter(|d| !d.done).collect();
                let (icon, label, value) = match busy.as_slice() {
                    [] => ("\u{E73E}", d.last().map_or(String::new(), |d| d.name.clone()), "Done".into()),
                    [one] => ("\u{E896}", one.name.clone(), crate::downloads::size(one.bytes)),
                    many => ("\u{E896}", format!("{} files", many.len()), crate::downloads::size(many.iter().map(|d| d.bytes).sum())),
                };
                Glance { icon, ring: None, color: DOWNLOAD_BLUE, label, value }
            }
        }
    }

    /// The ring (or icon) at the start of a glance, centred on (cx, cy).
    fn glance_mark(&self, g: &Glance, cx: f32, cy: f32, r: f32, width: f32) {
        match g.ring {
            Some(f) => {
                self.ring(cx, cy, r, width, with_alpha(g.color, 0.25));
                self.arc(cx, cy, r, f, width, g.color);
            }
            None => self.icon(Icon::Glyph(g.icon), cx, cy, r + 0.5, g.color),
        }
    }

    /// An activity alone in the live notch: its ring or icon on the left, its name, and its
    /// value on the right.
    pub fn draw_glance_pill(&self, g: &Glance) {
        let (w, h) = SIZE_LIVE;
        let left = CX - w / 2.0;
        let fonts = &self.gfx.fonts;
        self.glance_mark(g, left + 14.0, h / 2.0, 6.5, 2.5);
        let vw = self.width(&g.value, &fonts.osd) + 2.0;
        self.text_at(&g.value, &fonts.osd, rect(left + w - 12.0 - vw, 0.0, vw, h), g.color, Align::Right);
        self.text(&g.label, &fonts.small, rect(left + 28.0, 0.0, (w - 48.0 - vw).max(0.0), h), GREY);
    }

    /// The `i`th row under the first: a faint line, then the ring or icon, the name and the
    /// value. It shows as the notch grows down to make room.
    pub fn draw_glance_row(&self, g: &Glance, i: usize) {
        let (w, h) = (self.w.x, self.h.x);
        let x = CX - w / 2.0;
        let top = self.lead_size().1 + UNDER_H * i as f32;
        let k = ((h - top) / UNDER_H).clamp(0.0, 1.0);
        if k < 0.05 {
            return;
        }
        let base = self.canvas.alpha.get();
        self.canvas.alpha.set(base * k);
        let fonts = &self.gfx.fonts;
        let cy = top + UNDER_H / 2.0 - 1.0;
        self.line(x + 14.0, top, x + w - 14.0, top, with_alpha(GREY, 0.18), 1.0);
        self.glance_mark(g, x + 18.0, cy, 4.5, 2.0);
        let vw = self.width(&g.value, &fonts.body) + 2.0;
        self.text(&g.label, &fonts.small, rect(x + 28.0, top, (w - 52.0 - vw).max(0.0), UNDER_H - 2.0), GREY);
        self.text_at(&g.value, &fonts.body, rect(x + w - 14.0 - vw, top, vw, UNDER_H - 2.0), g.color, Align::Right);
        self.canvas.alpha.set(base);
    }

    /// The second one in its bubble: its ring or icon and its value. Beside the half-sun the
    /// bubble is a little half-sun, with the value in the middle and the ring round its rim.
    pub fn draw_glance_bubble(&self, b: &Blob) {
        let Some(a) = self.layout().bubble else { return };
        let g = self.glance(a);
        let fonts = &self.gfx.fonts;
        let bottom = b.t + b.h;
        if self.shape() == Shape::Sun {
            let cx = b.l + b.w / 2.0;
            let rim = Curve { cx, cy: 0.0, a: b.w / 2.0 - 5.0, b: bottom - 5.0 };
            if let Some(f) = g.ring {
                self.lower_arc(rim, 168.0, 12.0, 2.5, with_alpha(g.color, 0.25));
                self.lower_arc(rim, 168.0, 168.0 - 156.0 * f, 2.5, g.color);
                self.text_at(&g.value, &fonts.body, rect(cx - 30.0, 2.0, 60.0, 18.0), g.color, Align::Centre);
            } else {
                self.icon(Icon::Glyph(g.icon), cx, 9.0, 6.0, g.color);
                self.text_at(&g.value, &fonts.small, rect(cx - 30.0, 15.0, 60.0, 13.0), g.color, Align::Centre);
            }
            return;
        }
        let cy = bottom / 2.0;
        self.glance_mark(&g, b.l + 15.0, cy, 6.0, 2.5);
        self.text_at(&g.value, &fonts.osd, rect(b.l + 26.0, 0.0, b.w - 36.0, bottom), g.color, Align::Right);
    }

    /// An activity other than music alone on the live half-sun: its ring or icon and its value
    /// in the middle, and its name along the rim. The timer's ring is the rim itself.
    pub fn draw_glance_sun(&self, g: &Glance) {
        let fonts = &self.gfx.fonts;
        let rim = |inset| Curve { cx: CX, cy: 0.0, a: SUN_LIVE.0 / 2.0 - inset, b: SUN_LIVE.1 - inset };
        if let Some(f) = g.ring {
            self.lower_arc(rim(6.0), 168.0, 12.0, 3.0, with_alpha(g.color, 0.25));
            self.lower_arc(rim(6.0), 168.0, 168.0 - 156.0 * f, 3.0, g.color);
            self.text_at(&g.value, &fonts.osd, rect(CX - 40.0, 6.0, 80.0, 22.0), g.color, Align::Centre);
            return;
        }
        let vw = self.width(&g.value, &fonts.osd);
        let x = CX - (14.0 + 4.0 + vw) / 2.0;
        self.icon(Icon::Glyph(g.icon), x + 7.0, 16.0, 6.5, g.color);
        self.text(&g.value, &fonts.osd, rect(x + 18.0, 5.0, vw + 2.0, 22.0), g.color);
        self.text_on_curve(&g.label, &fonts.small, rim(10.5), 165.0, 15.0, GREY);
    }

    /// The bands round the live half-sun, one for each stacked: a faint arc where it starts
    /// (filling up with the timer's ring), and its name and value along the band's middle. Each
    /// shows as the half-sun grows out to make room.
    pub fn draw_sun_bands(&self, under: &[Activity]) {
        let fonts = &self.gfx.fonts;
        let base = self.canvas.alpha.get();
        for (i, &a) in under.iter().enumerate() {
            let (inner, outer) = (sun_band(i), sun_band(i + 1));
            let k = ((self.h.x - inner.1) / BAND.1).clamp(0.0, 1.0);
            if k < 0.05 {
                continue;
            }
            self.canvas.alpha.set(base * k);
            let g = self.glance(a);
            let edge = Curve { cx: CX, cy: 0.0, a: inner.0 / 2.0 + 1.0, b: inner.1 + 1.0 };
            self.lower_arc(edge, 174.0, 6.0, 1.5, with_alpha(GREY, 0.2));
            if let Some(f) = g.ring {
                self.lower_arc(edge, 174.0, 174.0 - 168.0 * f, 1.5, g.color);
            }
            let mid = Curve { cx: CX, cy: 0.0, a: (inner.0 + outer.0) / 4.0, b: (inner.1 + outer.1) / 2.0 };
            let line = if g.label.is_empty() { g.value } else { format!("{} · {}", g.label, g.value) };
            self.text_on_curve(&line, &fonts.small, mid, 170.0, 10.0, g.color);
        }
        self.canvas.alpha.set(base);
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
        // The little half-sun fits where the bubble does.
        assert!(SUN_BUBBLE.0 <= BUBBLE.0);
    }

    #[test]
    fn bands_keep_the_half_sun_wide() {
        assert_eq!(sun_band(0), SUN_LIVE);
        let (w, h) = sun_band(2);
        assert!(w / h > 2.5 && w / h < 3.5);
        assert!(w <= 300.0);
    }
}
