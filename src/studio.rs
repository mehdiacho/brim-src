//! The notch studio: the last page of the open panel, where the notch's shape is set and the
//! modules the bar shows are picked. Its Shape view starts with a true-size preview of the
//! resting bar, since the open panel hides the real one. See `docs/notes/notch-studio.md`.

use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows_numerics::Matrix3x2;

use crate::app::{App, Hit, PAGES, Page};
use crate::draw::{Align, CHIP, CX, GREEN, GREY, Icon, Style, WHITE, cl, cr};
use crate::modules::{Face, Kind, Slot, Tone};
use crate::settings::{BAR_HEIGHT_STEP, BAR_WIDTH_STEP, CORNER_MAX};
use crate::shape::{Outline, Shape, corner_radius, ear_radius};
use crate::textline::{TextLine, clipboard_text};
use crate::util::{rect, rgba, with_alpha};

/// Space between a module's runs, DIPs.
const RUN_GAP: f32 = 4.0;
/// The preview's strip of "screen" under the clock header.
const PREVIEW_TOP: f32 = 38.0;
const PREVIEW_H: f32 = 44.0;
/// The Modules view's rows.
const ROW_TOP: f32 = 38.0;
const ROW_H: f32 = 34.0;
/// Opened from the tray, the panel stays open this long for the pointer to get there.
pub const HOLD: Duration = Duration::from_secs(6);
/// Longest calendar link or place that can be typed.
const MAX_FIELD: usize = 1000;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum View {
    #[default]
    Shape,
    Modules,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum StudioHit {
    View(View),
    /// Narrower or wider (false, true), and the same for the others.
    Width(bool),
    Height(bool),
    Corner(bool),
    /// Back to the tray's Corners preset.
    Preset,
    Shape,
    Ears,
    /// Off, left, right, off again.
    Slot(Kind),
    Watch,
    WatchReset,
    /// Open the field for a module's link or place.
    Edit(Kind),
    Field,
    Save,
    Cancel,
}

#[derive(Default)]
pub struct Studio {
    pub view: View,
    /// The field being typed into, and whose it is.
    pub field: Option<(Kind, TextLine)>,
    /// Opened from the tray: when, so the panel waits a little for the pointer.
    pub held: Option<Instant>,
}

impl App {
    /// How wide `face` draws.
    pub fn face_width(&self, face: &Face) -> f32 {
        let runs: f32 = face.iter().map(|r| self.width(&r.text, self.run_font(r.tone))).sum();
        runs + RUN_GAP * face.len().saturating_sub(1) as f32
    }

    /// `face` drawn left-aligned from `x`, centred in the band `y`..`y + h`, cut at `w`.
    pub fn draw_face(&self, face: &Face, x: f32, y: f32, w: f32, h: f32) {
        let mut at = x;
        for r in face {
            let font = self.run_font(r.tone);
            let rw = self.width(&r.text, font);
            if at + rw > x + w + 1.0 {
                break;
            }
            let colour = if r.tone == Tone::Dim { GREY } else { WHITE };
            self.text(&r.text, font, rect(at, y, rw + 2.0, h), colour);
            at += rw + RUN_GAP;
        }
    }

    fn run_font(&self, tone: Tone) -> &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat {
        let fonts = &self.gfx.fonts;
        match tone {
            Tone::Bright => &fonts.osd,
            Tone::Dim => &fonts.body,
            Tone::Glyph => &fonts.icon_small,
        }
    }

    pub fn studio_showing(&self) -> bool {
        PAGES.get(self.page) == Some(&Page::Studio)
    }

    pub fn draw_studio(&self) {
        let fonts = &self.gfx.fonts;
        self.draw_title("Studio", None, None);
        // The two views, as chips beside the title.
        let mut x = cl() + self.width("Studio", &fonts.title) + 12.0;
        for (view, label) in [(View::Shape, "Shape"), (View::Modules, "Modules")] {
            let w = self.width(label, &fonts.label) + 22.0;
            let style = if self.studio.view == view { Style::Tint(GREEN) } else { Style::Plain };
            self.pill_button(Hit::Studio(StudioHit::View(view)), rect(x, 10.0, w, 22.0), None, label, style);
            x += w + 6.0;
        }
        match (self.studio.view, &self.studio.field) {
            (View::Modules, Some((k, t))) => self.draw_studio_field(*k, t),
            (View::Modules, None) => self.draw_modules_view(),
            (View::Shape, _) => self.draw_shape_view(),
        }
    }

    fn draw_shape_view(&self) {
        let s = &self.settings;
        let fonts = &self.gfx.fonts;
        self.draw_preview();

        let label = |text: &str, x: f32, cy: f32| self.text(text, &fonts.osd, rect(x, cy - 10.0, 60.0, 20.0), WHITE);
        let stepper = |less: StudioHit, more: StudioHit, x: f32, cy: f32, value: &str| {
            self.round_button(Hit::Studio(less), x + 11.0, cy, 11.0, "\u{E738}", CHIP);
            self.text_at(value, &fonts.osd, rect(x + 24.0, cy - 10.0, 48.0, 20.0), WHITE, Align::Centre);
            self.round_button(Hit::Studio(more), x + 24.0 + 48.0 + 13.0, cy, 11.0, "\u{E710}", CHIP);
        };
        let signed = |v: i32| if v > 0 { format!("+{v}") } else { v.to_string() };
        // After the Height stepper, whatever the panel's width leaves.
        let third = cl() + 334.0;
        let (row1, row2) = (100.0, 130.0);

        label("Width", cl(), row1);
        stepper(StudioHit::Width(false), StudioHit::Width(true), cl() + 56.0, row1, &signed(s.bar_width));
        label("Height", cl() + 168.0, row1);
        stepper(StudioHit::Height(false), StudioHit::Height(true), cl() + 224.0, row1, &signed(s.bar_height));
        let shape = Shape::LABELS[s.shape.index()];
        self.pill_button(Hit::Studio(StudioHit::Shape), rect(third, row1 - 11.0, cr() - third, 22.0), Some(Icon::Glyph("\u{F158}")), shape, Style::Plain);

        label("Corners", cl(), row2);
        let corner = if s.corner < 0 { crate::shape::Roundness::LABELS[s.roundness.index()].to_string() } else { s.corner.to_string() };
        stepper(StudioHit::Corner(false), StudioHit::Corner(true), cl() + 56.0, row2, &corner);
        let preset = if s.corner < 0 { Style::Ghost } else { Style::Plain };
        self.pill_button(Hit::Studio(StudioHit::Preset), rect(cl() + 168.0, row2 - 11.0, 140.0, 22.0), None, "Use the preset", preset);
        self.text("Ears", &fonts.osd, rect(third, row2 - 10.0, 60.0, 20.0), WHITE);
        self.toggle_switch(Hit::Studio(StudioHit::Ears), rect(cr() - 36.0, row2 - 9.0, 36.0, 18.0), s.ears, GREEN, "\u{E73E}");
    }

    /// The resting notch at its true size, hanging from a strip that stands for the screen's
    /// top edge.
    fn draw_preview(&self) {
        let area = rect(cl(), PREVIEW_TOP, cr() - cl(), PREVIEW_H);
        self.fill(area, 10.0, rgba(255, 255, 255, 0.07));
        let s = &self.settings;
        let sun = s.shape == Shape::Sun;
        let (w, h) = if sun {
            if self.mascot_shown() { crate::shape::SUN_MASCOT } else { crate::shape::SUN_IDLE }
        } else {
            self.bar_size(false).unwrap_or((crate::draw::BAR_MIN_W, crate::draw::bar_h()))
        };
        let r = corner_radius(s.roundness, s.corner, w, h);
        let (rx, ry) = if sun { (w / 2.0, h) } else { (r, r) };
        let e = if s.ears { ear_radius(h) } else { 0.0 };
        let o = Outline { x: CX - w / 2.0, w, h, rx, ry, e, y: 0.0, top: 0.0, sq: (0.0, 0.0) };
        let moved = Matrix3x2::translation(self.canvas.off_x.get(), PREVIEW_TOP) * self.canvas.base.get();
        unsafe {
            self.gfx.dc.PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_ALIASED);
            self.gfx.dc.SetTransform(&moved);
            if let Ok(path) = o.path(&self.gfx.dc, true) {
                self.brush.SetColor(&self.a(rgba(0, 0, 0, 1.0)));
                self.gfx.dc.FillGeometry(&path, &self.brush, None);
            }
        }
        // Hits stay off: the preview isn't clickable.
        let hits = self.canvas.hits_on.replace(false);
        if !sun {
            self.draw_bar(false);
        }
        self.canvas.hits_on.set(hits);
        unsafe {
            self.gfx.dc.SetTransform(&(Matrix3x2::translation(self.canvas.off_x.get(), 0.0) * self.canvas.base.get()));
            self.gfx.dc.PopAxisAlignedClip();
        }
        if sun {
            let note = "The half-sun has no bar, so modules don't show on it";
            self.text_at(note, &self.gfx.fonts.small, rect(CX + w / 2.0 + 12.0, PREVIEW_TOP, cr() - CX - w / 2.0 - 20.0, PREVIEW_H), GREY, Align::Left);
        }
    }

    fn draw_modules_view(&self) {
        let fonts = &self.gfx.fonts;
        let col_w = (cr() - cl() - 16.0) / 2.0;
        for (i, k) in Kind::ALL.into_iter().enumerate() {
            let x = cl() + (i % 2) as f32 * (col_w + 16.0);
            let y = ROW_TOP + (i / 2) as f32 * ROW_H;
            let slot = self.modules.slot(k);
            let on = self.modules.get(k);

            // The slot chip at the right, and the module's own buttons before it.
            let chip = rect(x + col_w - 50.0, y + 6.0, 50.0, 22.0);
            let style = if slot.is_some() { Style::Tint(GREEN) } else { Style::Plain };
            self.pill_button(Hit::Studio(StudioHit::Slot(k)), chip, None, Slot::label(slot), style);
            let mut right = chip.left - 6.0;
            if let Some(m) = on {
                if k == Kind::Stopwatch {
                    let running = m.ticking();
                    self.round_button(Hit::Studio(StudioHit::WatchReset), right - 11.0, y + 17.0, 11.0, "\u{E72C}", CHIP);
                    let play = if running { "\u{E769}" } else { "\u{E768}" };
                    self.round_button(Hit::Studio(StudioHit::Watch), right - 37.0, y + 17.0, 11.0, play, CHIP);
                    right -= 54.0;
                } else if m.field().is_some() {
                    let glyph = if k == Kind::Calendar { "\u{E71B}" } else { "\u{E707}" };
                    self.round_button(Hit::Studio(StudioHit::Edit(k)), right - 11.0, y + 17.0, 11.0, glyph, CHIP);
                    right -= 28.0;
                }
            }

            let colour = if slot.is_some() { WHITE } else { GREY };
            self.text(k.name(), &fonts.osd, rect(x, y + 1.0, right - x, 18.0), colour);
            let line = rect(x, y + 17.0, right - x, 16.0);
            match on {
                Some(m) => match m.note() {
                    Some(note) => self.text(&note, &fonts.small, line, GREY),
                    None => self.draw_face(&m.face(), x, y + 17.0, right - x, 16.0),
                },
                None => self.text(k.hint(), &fonts.small, line, with_alpha(GREY, 0.8)),
            }
        }
        let tip = "Left or right end of the bar";
        self.text(tip, &fonts.small, rect(cl() + col_w + 16.0, ROW_TOP + 2.0 * ROW_H + 9.0, col_w, 16.0), with_alpha(GREY, 0.7));
    }

    fn draw_studio_field(&self, k: Kind, t: &TextLine) {
        let fonts = &self.gfx.fonts;
        let ask = self.modules.get(k).and_then(|m| m.field()).map_or("", |f| f.0);
        self.text(&format!("{} \u{B7} {ask}", k.name()), &fonts.body, rect(cl(), 40.0, cr() - cl(), 20.0), GREY);
        let field = rect(cl(), 66.0, cr() - cl(), 28.0);
        let active = self.focused;
        let bg = if self.hot(Hit::Studio(StudioHit::Field)) && !active { rgba(255, 255, 255, 0.1) } else { rgba(255, 255, 255, 0.07) };
        self.fill(field, 14.0, bg);
        if active {
            let edge = rect(field.left + 0.75, field.top + 0.75, field.right - field.left - 1.5, field.bottom - field.top - 1.5);
            self.outline(edge, 13.25, with_alpha(GREEN, 0.8), 1.5);
        }
        self.hit(Hit::Studio(StudioHit::Field), field);
        let placeholder = if k == Kind::Calendar { "https://… .ics" } else { "Lyon" };
        self.draw_text_line(t, rect(field.left + 12.0, field.top, field.right - field.left - 24.0, 28.0), &fonts.body, placeholder, active);
        let note = if k == Kind::Calendar { "Kept on this PC only, never logged" } else { "Looked up on Open-Meteo, which needs no key" };
        self.text(note, &fonts.small, rect(cl(), 104.0, 220.0, 16.0), with_alpha(GREY, 0.8));
        self.pill_button(Hit::Studio(StudioHit::Save), rect(cr() - 64.0, 100.0, 64.0, 24.0), None, "Save", Style::Tint(GREEN));
        self.pill_button(Hit::Studio(StudioHit::Cancel), rect(cr() - 140.0, 100.0, 70.0, 24.0), None, "Cancel", Style::Plain);
    }

    pub fn studio_click(&mut self, h: StudioHit) {
        match h {
            StudioHit::View(v) => {
                self.studio.view = v;
                if v == View::Shape {
                    self.close_studio_field();
                }
            }
            StudioHit::Width(more) => self.set_bar_width(self.settings.bar_width + if more { BAR_WIDTH_STEP } else { -BAR_WIDTH_STEP }),
            StudioHit::Height(more) => self.set_bar_height(self.settings.bar_height + if more { BAR_HEIGHT_STEP } else { -BAR_HEIGHT_STEP }),
            StudioHit::Corner(more) => {
                // From the preset, start at the radius it gives the bar now.
                let now = match self.settings.corner {
                    -1 => {
                        let (w, h) = self.bar_size(false).unwrap_or((crate::draw::BAR_MIN_W, crate::draw::bar_h()));
                        corner_radius(self.settings.roundness, -1, w, h).round() as i32
                    }
                    c => c,
                };
                self.set_corner((now + if more { 1 } else { -1 }).clamp(0, CORNER_MAX));
            }
            StudioHit::Preset => self.set_corner(-1),
            StudioHit::Shape => {
                self.settings.shape = self.settings.shape.next();
                self.settings.save();
                self.retarget();
            }
            StudioHit::Ears => {
                self.settings.ears = !self.settings.ears;
                self.settings.save();
                self.retarget();
            }
            StudioHit::Slot(k) => {
                let slot = Slot::next(self.modules.slot(k));
                self.modules.set(k, slot, &mut self.settings.prefs);
                self.save_modules();
                self.retarget();
                // A calendar or the weather with nothing typed in yet asks for it straight away.
                if slot.is_some() && self.modules.get(k).and_then(|m| m.field()).is_some_and(|f| f.1.is_empty()) {
                    self.open_studio_field(k);
                }
            }
            StudioHit::Watch | StudioHit::WatchReset => {
                if let Some(w) = self.modules.get_mut(Kind::Stopwatch).and_then(|m| m.stopwatch()) {
                    if h == StudioHit::Watch {
                        w.toggle();
                    } else {
                        w.reset();
                    }
                }
                self.modules.poll();
                self.save_modules();
                self.retarget();
            }
            StudioHit::Edit(k) => self.open_studio_field(k),
            StudioHit::Field => {
                let caret = self.cursor().map(|c| c.0).and_then(|x| self.studio_caret_at(x));
                if let Some((_, t)) = self.studio.field.as_mut() {
                    t.caret = caret.unwrap_or(t.caret);
                    t.touch();
                }
                self.request_focus();
            }
            StudioHit::Save => self.save_studio_field(),
            StudioHit::Cancel => self.close_studio_field(),
        }
        self.dirty = true;
    }

    fn studio_caret_at(&self, x: f32) -> Option<usize> {
        let (_, t) = self.studio.field.as_ref()?;
        Some(self.text_caret_at(t, cl() + 12.0, &self.gfx.fonts.body, x))
    }

    fn open_studio_field(&mut self, k: Kind) {
        let Some((_, now)) = self.modules.get(k).and_then(|m| m.field()) else { return };
        self.studio.view = View::Modules;
        self.studio.field = Some((k, TextLine::new(now, MAX_FIELD)));
        self.request_focus();
    }

    pub fn close_studio_field(&mut self) {
        if self.studio.field.take().is_some() {
            self.release_focus();
        }
    }

    fn save_studio_field(&mut self) {
        let Some((k, t)) = self.studio.field.take() else { return };
        if let Some(m) = self.modules.get_mut(k) {
            m.set_field(t.text.trim().to_string());
        }
        self.save_modules();
        self.release_focus();
        // Fetch now rather than at the next tick.
        if self.modules.poll() {
            self.retarget();
        }
    }

    /// Keep the modules that are on, their slots and their own settings in settings.txt.
    pub fn save_modules(&mut self) {
        self.settings.modules = self.modules.list();
        self.modules.save(&mut self.settings.prefs);
        self.settings.save();
    }

    /// WM_CHAR while the field has the keyboard.
    pub fn studio_char(&mut self, ch: u16) {
        if !self.studio_showing() {
            self.release_focus();
            return;
        }
        if let Some((_, t)) = self.studio.field.as_mut() {
            t.char(ch);
        }
    }

    /// WM_KEYDOWN while the field has the keyboard. True if handled.
    pub fn studio_key(&mut self, vk: u16) -> bool {
        if !self.studio_showing() {
            self.release_focus();
            return false;
        }
        let vk = VIRTUAL_KEY(vk);
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        // AltGr arrives as Ctrl+Alt and types characters of its own.
        let ctrl = down(VK_CONTROL) && !down(VK_MENU);
        match vk {
            VK_ESCAPE => self.close_studio_field(),
            VK_RETURN => self.save_studio_field(),
            _ if (ctrl && vk == VK_V) || (down(VK_SHIFT) && vk == VK_INSERT) => {
                if let Some(text) = clipboard_text(self.hwnd)
                    && let Some((_, t)) = self.studio.field.as_mut()
                {
                    t.paste(&text);
                }
            }
            _ => return self.studio.field.as_mut().is_some_and(|(_, t)| t.key(vk, ctrl)),
        }
        true
    }

    /// The studio's Height stepper: the bar's height, springing to it.
    pub fn set_bar_height(&mut self, h: i32) {
        let h = crate::settings::tidy_height(h);
        if h == self.settings.bar_height {
            return;
        }
        self.settings.bar_height = h;
        self.settings.save();
        crate::draw::set_taller(h);
        self.retarget();
        self.dirty = true;
    }

    /// The studio's Corners stepper: the bar's corner radius, or -1 for the tray's preset.
    pub fn set_corner(&mut self, c: i32) {
        let c = c.clamp(-1, CORNER_MAX);
        if c == self.settings.corner {
            return;
        }
        self.settings.corner = c;
        self.settings.save();
        self.retarget();
        self.dirty = true;
    }

    /// The tray's "Notch studio…": open the panel on the Studio page, and give the pointer a
    /// moment to get there before it closes again.
    pub fn open_studio(&mut self) {
        self.show_page(Page::Studio);
        self.studio.held = Some(Instant::now());
        self.hover = true;
        self.retarget();
        self.collapse_check();
    }

    /// Still waiting for the pointer after being opened from the tray.
    pub fn studio_held(&self) -> bool {
        self.studio.held.is_some_and(|t| t.elapsed() < HOLD)
    }
}
