//! Today's to-do list. A task can have a time, a start or a start and an end; when its start comes
//! round it's announced once, and "Later" brings it back a few minutes on. A new day clears the
//! finished tasks and carries the rest over. Kept in `todo.txt`.

use std::cell::Cell;
use std::time::Instant;

use windows::Win32::Foundation::{HGLOBAL, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED;
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};

use crate::app::{App, Hit, PAGES, Page};
use crate::chime::{self, Chime};
use crate::draw::{Align, CL, CR, DIM, FAINT, GREEN, GREY, Icon, RED, Style, WHITE};
use crate::util::{LAST_MINUTE, hhmm, load_pairs, rect, rgba, save_text, with_alpha};

const FILE: &str = "todo.txt";
/// Longest title, in characters.
pub const MAX_TITLE: usize = 60;
/// "Later" on a reminder brings it back this many minutes on.
pub const LATER_MIN: u32 = 5;
/// A task with a start and no end counts as under way for this long.
const OPEN_MIN: u32 = 60;
/// Digits in a full time range, hhmmhhmm.
const TIME_DIGITS: usize = 8;
const MASK: &str = "__:__-__:__";
/// Where each typed digit lands in `MASK`.
const SLOTS: [usize; TIME_DIGITS] = [0, 1, 3, 4, 6, 7, 9, 10];

const ROW_H: f32 = 21.0;
/// Rows that fit in the list.
const ROWS: usize = 4;
const LIST_TOP: f32 = 62.0;
const LIST_BOTTOM: f32 = LIST_TOP + ROW_H * ROWS as f32;
/// Seconds a scroll takes to glide to its row.
const GLIDE: f32 = 0.16;
const WHEEL_NOTCH: i32 = 120;
const BLINK_MS: u128 = 530;
const FIELD_H: f32 = 28.0;
const FIELD_PAD: f32 = 10.0;
const TIME_W: f32 = 120.0;
const BUTTONS_Y: f32 = 114.0;

/// Clickable parts of the to-do page; wrapped in `Hit::Todo`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TodoHit {
    Add,
    EditToggle,
    /// A task's checkbox, by id.
    Check(u32),
    /// A task's title in edit mode, which opens it in the form.
    Row(u32),
    Delete(u32),
    TitleField,
    TimeField,
    Cancel,
    Save,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Task {
    pub id: u32,
    pub title: String,
    /// Minutes after midnight.
    pub start: Option<u32>,
    pub end: Option<u32>,
    pub done: bool,
    /// Today's reminder has been shown.
    pub fired: bool,
    /// Minute a "Later" reminder comes back.
    pub snooze: Option<u32>,
}

impl Task {
    /// "09:00-10:30", "09:00", or empty when the task has no time.
    pub fn time_label(&self) -> String {
        match (self.start, self.end) {
            (Some(s), Some(e)) => format!("{}-{}", hhmm(s), hhmm(e)),
            (Some(s), None) => hhmm(s),
            _ => String::new(),
        }
    }

    /// The time as digits for the form's mask: hhmm or hhmmhhmm.
    fn time_digits(&self) -> String {
        [self.start, self.end].into_iter().flatten().map(|m| format!("{:02}{:02}", m / 60, m % 60)).collect()
    }

    /// `minute` falls in the task's slot: from its start to its end, or for an hour after a start
    /// with no end.
    pub fn spans(&self, minute: u32) -> bool {
        self.start.is_some_and(|s| minute >= s && minute < self.end.unwrap_or(s + OPEN_MIN))
    }

    /// Its reminder should show at `minute`: a "Later" that has come back, or a start that has
    /// come round and not been announced.
    fn due(&self, minute: u32) -> bool {
        !self.done
            && match self.snooze {
                Some(at) => minute >= at,
                None => !self.fired && self.spans(minute),
            }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Field {
    Title,
    Time,
}

/// The add/edit form, shown in place of the list.
pub struct Form {
    /// The task being edited; `None` for a new one.
    pub editing: Option<u32>,
    pub title: String,
    /// Caret in `title`, in characters.
    pub caret: usize,
    /// Digits typed into the time mask, up to eight (hhmmhhmm).
    pub time: String,
    pub field: Field,
    /// First half of a surrogate pair from `WM_CHAR`.
    high: Option<u16>,
    /// Last edit, so the caret stays solid while typing.
    since: Instant,
    /// How far the title is scrolled left to keep the caret in view, DIPs.
    shift: Cell<f32>,
    /// A save was refused, so every problem shows, even in a field still being typed in.
    pub insist: bool,
}

impl Form {
    pub fn new(task: Option<&Task>) -> Self {
        let (title, time) = task.map_or_else(Default::default, |t| (t.title.clone(), t.time_digits()));
        Self {
            editing: task.map(|t| t.id),
            caret: title.chars().count(),
            title,
            time,
            field: Field::Title,
            high: None,
            since: Instant::now(),
            shift: Cell::new(0.0),
            insist: false,
        }
    }

    /// There's a title, and the time is either empty or complete and valid.
    pub fn valid(&self) -> bool {
        !self.title.trim().is_empty() && parse_time(&self.time).is_some()
    }

    /// Why the time can't be saved as typed. An unfinished time only counts once you're no
    /// longer `typing` it, so the field doesn't go red mid-entry.
    pub fn time_error(&self, typing: bool) -> Option<&'static str> {
        let typing = typing && !self.insist;
        time_problem(&self.time).or_else(|| (!typing && parse_time(&self.time).is_none()).then_some("Finish the time, or clear it"))
    }

    /// One UTF-16 unit from `WM_CHAR`. Control characters (Backspace, Enter, Esc, Tab, Ctrl+key)
    /// are left to `key`.
    pub fn char(&mut self, unit: u16) {
        let c = match unit {
            0xD800..=0xDBFF => {
                self.high = Some(unit);
                return;
            }
            0xDC00..=0xDFFF => self.high.take().and_then(|h| char::decode_utf16([h, unit]).next()?.ok()),
            _ => {
                self.high = None;
                char::from_u32(unit as u32)
            }
        };
        let Some(c) = c.filter(|c| !c.is_control()) else { return };
        match self.field {
            Field::Title => self.insert(&c.to_string()),
            Field::Time => self.type_time(c),
        }
        self.since = Instant::now();
    }

    /// An editing key. True if it did something here.
    pub fn key(&mut self, vk: VIRTUAL_KEY, ctrl: bool) -> bool {
        let n = self.title.chars().count();
        let handled = match (self.field, vk) {
            (_, VK_TAB) => {
                self.field = if self.field == Field::Title { Field::Time } else { Field::Title };
                true
            }
            (Field::Time, VK_BACK) if ctrl => {
                self.time.clear();
                true
            }
            (Field::Time, VK_BACK) => {
                self.time.pop();
                true
            }
            (Field::Time, VK_DELETE) => {
                self.time.clear();
                true
            }
            (Field::Time, VK_LEFT | VK_RIGHT | VK_HOME | VK_END) => true,
            (Field::Title, VK_BACK) => {
                let from = if ctrl { self.word_left() } else { self.caret.saturating_sub(1) };
                self.cut(from, self.caret);
                true
            }
            (Field::Title, VK_DELETE) => {
                let to = if ctrl { self.word_right() } else { (self.caret + 1).min(n) };
                self.cut(self.caret, to);
                true
            }
            (Field::Title, VK_LEFT) => {
                self.caret = if ctrl { self.word_left() } else { self.caret.saturating_sub(1) };
                true
            }
            (Field::Title, VK_RIGHT) => {
                self.caret = if ctrl { self.word_right() } else { (self.caret + 1).min(n) };
                true
            }
            (Field::Title, VK_HOME) => {
                self.caret = 0;
                true
            }
            (Field::Title, VK_END) => {
                self.caret = n;
                true
            }
            _ => false,
        };
        if handled {
            self.since = Instant::now();
        }
        handled
    }

    /// Paste the first line of `text` that isn't blank, trimmed, into the active field.
    pub fn paste(&mut self, text: &str) {
        let line = text.split(['\r', '\n']).map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
        match self.field {
            Field::Title => self.insert(line),
            Field::Time => line.chars().for_each(|c| self.type_time(c)),
        }
        self.since = Instant::now();
    }

    fn insert(&mut self, s: &str) {
        let room = MAX_TITLE.saturating_sub(self.title.chars().count());
        let s: String = s.chars().map(|c| if c == '\t' { ' ' } else { c }).filter(|c| !c.is_control()).take(room).collect();
        let at = self.byte_at(self.caret);
        self.title.insert_str(at, &s);
        self.caret += s.chars().count();
    }

    /// Remove the characters between two caret positions.
    fn cut(&mut self, from: usize, to: usize) {
        if from < to {
            let (a, b) = (self.byte_at(from), self.byte_at(to));
            self.title.replace_range(a..b, "");
            self.caret = from;
        }
    }

    fn byte_at(&self, caret: usize) -> usize {
        self.title.char_indices().nth(caret).map_or(self.title.len(), |(i, _)| i)
    }

    /// Start of the word before the caret.
    fn word_left(&self) -> usize {
        let chars: Vec<char> = self.title.chars().take(self.caret).collect();
        let mut i = chars.len();
        while i > 0 && chars[i - 1].is_whitespace() {
            i -= 1;
        }
        while i > 0 && !chars[i - 1].is_whitespace() {
            i -= 1;
        }
        i
    }

    /// Start of the next word after the caret.
    fn word_right(&self) -> usize {
        let chars: Vec<char> = self.title.chars().collect();
        let mut i = self.caret.min(chars.len());
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        i
    }

    fn type_time(&mut self, c: char) {
        let n = self.time.len();
        match c {
            '0'..='9' if n < TIME_DIGITS => self.time.push(c),
            // A separator straight after one hour digit means a single-digit hour: "9:" is 09.
            ':' | '.' if n % 4 == 1 => self.time.insert(n - 1, '0'),
            _ => {}
        }
    }

    fn before_caret(&self) -> String {
        self.title.chars().take(self.caret).collect()
    }
}

/// Start and end (minutes after midnight) from the digits typed into the time mask: none at all,
/// hhmm for a start, or hhmmhhmm for a start and an end. `None` while it isn't a usable time.
pub fn parse_time(digits: &str) -> Option<(Option<u32>, Option<u32>)> {
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let clock = |s: &str| {
        let (h, m) = (s[..2].parse::<u32>().ok()?, s[2..4].parse::<u32>().ok()?);
        (h < 24 && m < 60).then_some(h * 60 + m)
    };
    match digits.len() {
        0 => Some((None, None)),
        4 => Some((Some(clock(digits)?), None)),
        TIME_DIGITS => {
            let (s, e) = (clock(&digits[..4])?, clock(&digits[4..])?);
            (e > s).then_some((Some(s), Some(e)))
        }
        _ => None,
    }
}

/// A definite mistake in the digits typed so far (an unfinished time isn't one).
pub fn time_problem(digits: &str) -> Option<&'static str> {
    const HOURS: &str = "Hours run from 00 to 23";
    let d: Vec<u32> = digits.chars().filter_map(|c| c.to_digit(10)).collect();
    for (i, &v) in d.iter().enumerate() {
        match i % 4 {
            0 if v > 2 => return Some(HOURS),
            1 if d[i - 1] * 10 + v > 23 => return Some(HOURS),
            2 if v > 5 => return Some("Minutes run from 00 to 59"),
            _ => {}
        }
    }
    (d.len() == TIME_DIGITS && parse_time(digits).is_none()).then_some("The end has to be after the start")
}

/// The time mask with `digits` filled in, split into the part typed so far (with the separator
/// that follows it) and the part still to type: "093" gives ("09:3", "_-__:__").
pub fn mask(digits: &str) -> (String, String) {
    let mut full: Vec<char> = MASK.chars().collect();
    for (slot, c) in SLOTS.iter().zip(digits.chars()) {
        full[*slot] = c;
    }
    let split = match digits.len().min(TIME_DIGITS) {
        0 => 0,
        TIME_DIGITS => full.len(),
        n => SLOTS[n - 1] + 1 + (n % 2 == 0) as usize,
    };
    let (typed, rest) = full.split_at(split);
    (typed.iter().collect(), rest.iter().collect())
}

/// "45 min", "2 h", "1 h 30 min".
fn duration(mins: u32) -> String {
    match (mins / 60, mins % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// Horizontal scroll for a one-line field that keeps the caret (`at` DIPs into text `full` wide)
/// inside `avail`, moving as little as it can.
fn keep_in_view(shift: f32, at: f32, full: f32, avail: f32) -> f32 {
    let mut s = shift;
    if at - s > avail {
        s = at - avail;
    }
    if at < s {
        s = at;
    }
    s.min((full - avail).max(0.0)).max(0.0)
}

/// One `task=` line: id|start|end|done|fired|snooze|title, the title last so it may hold '|'.
fn task_line(t: &Task) -> String {
    let opt = |m: Option<u32>| m.map_or(String::new(), |m| m.to_string());
    format!("{}|{}|{}|{}|{}|{}|{}", t.id, opt(t.start), opt(t.end), t.done as u8, t.fired as u8, opt(t.snooze), t.title)
}

fn parse_task(v: &str) -> Option<Task> {
    let mut f = v.splitn(7, '|');
    let id = f.next()?.trim().parse().ok()?;
    let minute = |s: &str| s.trim().parse::<u32>().ok().filter(|m| *m < 24 * 60);
    let start = minute(f.next()?);
    let end = minute(f.next()?).filter(|e| start.is_some_and(|s| *e > s));
    let done = f.next()?.trim() == "1";
    let fired = f.next()?.trim() == "1";
    let snooze = f.next()?.trim().parse().ok();
    let title: String = f.next()?.chars().filter(|c| !c.is_control()).take(MAX_TITLE).collect();
    let title = title.trim().to_string();
    (!title.is_empty()).then_some(Task { id, title, start, end, done, fired, snooze })
}

pub struct Todo {
    pub tasks: Vec<Task>,
    pub form: Option<Form>,
    /// Day the list belongs to (yyyymmdd).
    pub day: u32,
    /// Id for the next task added.
    pub next: u32,
    /// The task you said you're on ("Start" on its reminder).
    pub active: Option<u32>,
    /// Rows show a delete button, and clicking a title opens it in the form.
    pub edit_mode: bool,
    /// First row in view.
    pub scroll: usize,
    /// Where the list was when the last scroll began, and when, for the glide.
    glide: Option<(f32, Instant)>,
    /// Wheel travel not yet turned into whole rows.
    wheel: i32,
}

impl Todo {
    fn empty() -> Self {
        Self { tasks: Vec::new(), form: None, day: 0, next: 1, active: None, edit_mode: false, scroll: 0, glide: None, wheel: 0 }
    }

    pub fn load() -> Self {
        Self::from_pairs(&load_pairs(FILE))
    }

    /// Rebuild the list from `todo.txt`'s pairs, skipping junk lines and bad values.
    pub fn from_pairs(pairs: &[(String, String)]) -> Self {
        let mut t = Self::empty();
        for (k, v) in pairs {
            match k.as_str() {
                "day" => t.day = v.parse().unwrap_or(0),
                "next" => t.next = v.parse().unwrap_or(1),
                "active" => t.active = v.parse().ok(),
                "task" => {
                    if let Some(task) = parse_task(v)
                        && !t.tasks.iter().any(|x| x.id == task.id)
                    {
                        t.tasks.push(task);
                    }
                }
                _ => {}
            }
        }
        let after = t.tasks.iter().map(|x| x.id.saturating_add(1)).max().unwrap_or(1);
        t.next = t.next.max(after).max(1);
        if t.active.is_some_and(|id| !t.tasks.iter().any(|x| x.id == id && !x.done)) {
            t.active = None;
        }
        t.sort();
        t
    }

    /// The contents of `todo.txt`.
    pub fn to_text(&self) -> String {
        let mut s = format!("day={}\nnext={}\n", self.day, self.next);
        if let Some(id) = self.active {
            s += &format!("active={id}\n");
        }
        for t in &self.tasks {
            s += &format!("task={}\n", task_line(t));
        }
        s
    }

    pub fn save(&self) {
        if cfg!(test) {
            return;
        }
        save_text(FILE, &self.to_text());
    }

    /// Called when the date changes (and once at startup): a new day drops the finished tasks,
    /// carries the rest over and re-arms their reminders.
    pub fn roll(&mut self, day: u32) {
        if self.day == day {
            return;
        }
        self.day = day;
        self.tasks.retain(|t| !t.done);
        for t in &mut self.tasks {
            t.fired = false;
            t.snooze = None;
        }
        self.active = None;
        self.changed();
    }

    /// A task whose start time has come round at `minute` (minutes after midnight): (id, title).
    /// Each is returned once (again after `later`).
    pub fn due(&mut self, minute: u32) -> Option<(u32, String)> {
        let t = self.tasks.iter_mut().filter(|t| t.due(minute)).min_by_key(|t| t.snooze.or(t.start))?;
        t.fired = true;
        t.snooze = None;
        let found = (t.id, t.title.clone());
        self.save();
        Some(found)
    }

    /// "Later" on a task reminder: remind again in a few minutes.
    pub fn later(&mut self, id: u32, minute: u32) {
        let Some(t) = self.tasks.iter_mut().find(|t| t.id == id && !t.done) else { return };
        t.fired = true;
        // Capped at 23:59: a later minute never comes before midnight clears the snooze.
        t.snooze = Some((minute + LATER_MIN).min(LAST_MINUTE));
        self.save();
    }

    /// "Start" on a task reminder.
    pub fn start(&mut self, id: u32) {
        let Some(t) = self.tasks.iter_mut().find(|t| t.id == id && !t.done) else { return };
        t.fired = true;
        t.snooze = None;
        self.active = Some(id);
        self.reveal(id);
        self.save();
    }

    /// Tick or untick a task. True when it has just been finished.
    pub fn toggle(&mut self, id: u32) -> bool {
        let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) else { return false };
        t.done = !t.done;
        t.snooze = None;
        let done = t.done;
        if done && self.active == Some(id) {
            self.active = None;
        }
        self.changed();
        done
    }

    pub fn remove(&mut self, id: u32) {
        self.tasks.retain(|t| t.id != id);
        if self.active == Some(id) {
            self.active = None;
        }
        self.changed();
    }

    /// Add the form's task, or update the one it's editing. Its id, or `None` if the form isn't
    /// ready to save. A task that went while it was being edited (a new day drops finished ones)
    /// is left gone rather than brought back as a new one; its id is still returned so the form
    /// closes.
    pub fn commit(&mut self, form: &Form) -> Option<u32> {
        if let Some(id) = form.editing
            && !self.tasks.iter().any(|t| t.id == id)
        {
            return Some(id);
        }
        let title = form.title.trim().to_string();
        let (start, end) = parse_time(&form.time)?;
        if title.is_empty() {
            return None;
        }
        let id = match form.editing.and_then(|id| self.tasks.iter_mut().find(|t| t.id == id)) {
            Some(t) => {
                // A new time re-arms the reminder.
                if (t.start, t.end) != (start, end) {
                    t.fired = false;
                    t.snooze = None;
                }
                (t.title, t.start, t.end) = (title, start, end);
                t.id
            }
            None => {
                let id = self.next;
                self.next = self.next.saturating_add(1);
                self.tasks.push(Task { id, title, start, end, done: false, fired: false, snooze: None });
                id
            }
        };
        self.changed();
        self.reveal(id);
        Some(id)
    }

    /// (finished, total).
    pub fn progress(&self) -> (usize, usize) {
        (self.tasks.iter().filter(|t| t.done).count(), self.tasks.len())
    }

    /// The task to highlight: the one you started, or one whose slot holds `minute`.
    pub fn is_current(&self, t: &Task, minute: u32) -> bool {
        !t.done && (self.active == Some(t.id) || t.spans(minute))
    }

    /// Mouse wheel over the list (+120 a notch up): one row per notch.
    pub fn scroll_wheel(&mut self, delta: i32) {
        self.wheel += delta;
        let notches = self.wheel / WHEEL_NOTCH;
        if notches != 0 {
            self.wheel -= notches * WHEEL_NOTCH;
            let row = (self.scroll as i64 - notches as i64).clamp(0, self.max_scroll() as i64);
            self.scroll_to(row as usize);
        }
    }

    /// After any change to the list: keep it in order and the scroll in range, then save.
    fn changed(&mut self) {
        self.sort();
        self.scroll_to(self.scroll);
        if self.tasks.is_empty() {
            self.edit_mode = false;
        }
        self.save();
    }

    /// Unfinished first, timed ones by start, then untimed in the order added; finished last.
    fn sort(&mut self) {
        self.tasks.sort_by_key(|t| (t.done, t.start.is_none(), t.start, t.end, t.id));
    }

    fn overflows(&self) -> bool {
        self.tasks.len() > ROWS
    }

    fn max_scroll(&self) -> usize {
        self.tasks.len().saturating_sub(ROWS)
    }

    fn scroll_to(&mut self, row: usize) {
        let row = row.min(self.max_scroll());
        if row != self.scroll {
            self.glide = Some((self.offset(), Instant::now()));
            self.scroll = row;
        }
    }

    /// Scroll just enough to bring task `id` into view.
    fn reveal(&mut self, id: u32) {
        let Some(i) = self.tasks.iter().position(|t| t.id == id) else { return };
        if i < self.scroll {
            self.scroll_to(i);
        } else if i >= self.scroll + ROWS {
            self.scroll_to(i + 1 - ROWS);
        }
    }

    /// How far the list is scrolled, DIPs, gliding towards the current row.
    fn offset(&self) -> f32 {
        let to = self.scroll as f32 * ROW_H;
        let Some((from, at)) = self.glide else { return to };
        let k = (at.elapsed().as_secs_f32() / GLIDE).min(1.0);
        from + (to - from) * (1.0 - (1.0 - k).powi(3))
    }
}

fn title_box() -> D2D_RECT_F {
    rect(CL, 40.0, CR - CL, FIELD_H)
}

fn time_box() -> D2D_RECT_F {
    rect(CL, 76.0, TIME_W, FIELD_H)
}

/// Unicode text on the clipboard (the start of it, if it's huge).
fn clipboard_text(hwnd: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(Some(hwnd)).ok()?;
        let text = GetClipboardData(CF_UNICODETEXT.0 as u32).ok().and_then(|h| {
            let mem = HGLOBAL(h.0);
            let p = GlobalLock(mem) as *const u16;
            if p.is_null() {
                return None;
            }
            let units = std::slice::from_raw_parts(p, GlobalSize(mem) / 2);
            let units = &units[..units.len().min(1 << 16)];
            let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
            let s = String::from_utf16_lossy(&units[..end]);
            let _ = GlobalUnlock(mem);
            Some(s)
        });
        let _ = CloseClipboard();
        text
    }
}

impl App {
    pub fn draw_todo(&self) {
        match &self.todo.form {
            Some(f) => self.draw_todo_form(f),
            None => self.draw_todo_list(),
        }
    }

    fn draw_todo_list(&self) {
        let todo = &self.todo;
        let fonts = &self.gfx.fonts;
        let (done, total) = todo.progress();

        let edit = rect(CR - 54.0, 37.0, 54.0, 22.0);
        let toggle = Hit::Todo(TodoHit::EditToggle);
        match (todo.edit_mode, total) {
            (true, _) => self.pill_button(toggle, edit, None, "Done", Style::Tint(GREEN)),
            (false, 0) => self.pill_button(toggle, edit, None, "Edit", Style::Ghost),
            _ => self.pill_button(toggle, edit, None, "Edit", Style::Plain),
        }
        let add = rect(edit.left - 68.0, 37.0, 62.0, 22.0);
        self.pill_button(Hit::Todo(TodoHit::Add), add, Some(Icon::Glyph("\u{E710}")), "Add", Style::Plain);

        if total == 0 {
            let (cx, cy) = (CL + 22.0, 98.0);
            self.ring(cx, cy, 17.0, 1.5, DIM);
            self.icon(Icon::Glyph("\u{E73E}"), cx, cy, 12.0, GREY);
            self.text("Nothing planned yet", &fonts.title, rect(CL + 52.0, cy - 21.0, 300.0, 22.0), WHITE);
            let hint = "Add a task, and give it a time if you'd like a nudge when it starts.";
            self.text(hint, &fonts.small, rect(CL + 52.0, cy + 2.0, CR - CL - 52.0, 16.0), GREY);
            return;
        }

        let summary = match (done, total) {
            (1, 1) => "All done".to_string(),
            (d, n) if d == n => format!("All {n} done"),
            (d, n) => format!("{d} of {n} done"),
        };
        self.text(&summary, &fonts.body, rect(CL, 38.0, 150.0, 20.0), GREY);
        let (bx, bw) = (CL + self.width(&summary, &fonts.body) + 10.0, 64.0);
        self.fill(rect(bx, 46.0, bw, 4.0), 2.0, DIM);
        if done > 0 {
            self.fill(rect(bx, 46.0, (bw * done as f32 / total as f32).max(4.0), 4.0), 2.0, GREEN);
        }

        let right = if todo.overflows() { CR - 9.0 } else { CR };
        let off = todo.offset();
        let minute = self.now.1;
        let list = rect(CL, LIST_TOP, CR - CL, LIST_BOTTOM - LIST_TOP);
        unsafe { self.gfx.dc.PushAxisAlignedClip(&list, D2D1_ANTIALIAS_MODE_ALIASED) };
        for (i, task) in todo.tasks.iter().enumerate() {
            let y = LIST_TOP + i as f32 * ROW_H - off;
            if y + ROW_H <= LIST_TOP || y >= LIST_BOTTOM {
                continue;
            }
            // Rows cut by the clip mid-glide draw, but only whole rows take clicks.
            let whole = y >= LIST_TOP - 0.5 && y + ROW_H <= LIST_BOTTOM + 0.5;
            self.draw_task(task, y, right, whole, minute);
        }
        unsafe { self.gfx.dc.PopAxisAlignedClip() };

        if todo.overflows() {
            let h = LIST_BOTTOM - LIST_TOP;
            let thumb = (h * ROWS as f32 / total as f32).max(12.0);
            let along = (off / (todo.max_scroll() as f32 * ROW_H)).clamp(0.0, 1.0);
            self.fill(rect(CR - 3.0, LIST_TOP + 2.0, 3.0, h - 4.0), 1.5, FAINT);
            self.fill(rect(CR - 3.0, LIST_TOP + 2.0 + (h - 4.0 - thumb) * along, 3.0, thumb), 1.5, DIM);
        }
    }

    fn draw_task(&self, task: &Task, y: f32, right: f32, live: bool, minute: u32) {
        let todo = &self.todo;
        let fonts = &self.gfx.fonts;
        let cy = y + ROW_H / 2.0;
        let now = todo.is_current(task, minute);
        let check = Hit::Todo(TodoHit::Check(task.id));
        let row = Hit::Todo(TodoHit::Row(task.id));
        let delete = Hit::Todo(TodoHit::Delete(task.id));

        let band = rect(CL, y + 1.0, right - CL, ROW_H - 2.0);
        if now {
            self.fill(band, 6.0, with_alpha(GREEN, 0.12));
        }
        if todo.edit_mode && self.hot(row) {
            self.fill(band, 6.0, FAINT);
        }

        let bx = CL + 10.0;
        if task.done {
            self.circle(bx, cy, 7.0, with_alpha(GREEN, if self.hot(check) { 1.0 } else { 0.8 }));
            self.icon(Icon::Glyph("\u{E73E}"), bx, cy, 5.0, WHITE);
        } else {
            let ring = if self.hot(check) { WHITE } else if now { GREEN } else { GREY };
            self.ring(bx, cy, 6.25, 1.5, ring);
        }

        // Right edge of the text; in edit mode the title and time are one target that opens the form.
        let mut tr = right;
        if todo.edit_mode {
            let dx = right - 9.0;
            self.circle(dx, cy, 8.0, with_alpha(RED, if self.hot(delete) { 1.0 } else { 0.7 }));
            self.icon(Icon::Glyph("\u{E74D}"), dx, cy, 5.0, WHITE);
            tr = dx - 16.0;
            if live {
                self.hit(row, rect(CL + 22.0, y, tr + 4.0 - CL - 22.0, ROW_H));
                self.hit(delete, rect(dx - 10.0, y, 20.0, ROW_H));
            }
        }
        let time = task.time_label();
        if !time.is_empty() {
            let w = self.width(&time, &fonts.small);
            let ink = if now { GREEN } else if task.done { with_alpha(GREY, 0.6) } else { GREY };
            self.text_at(&time, &fonts.small, rect(tr - w - 4.0, y, w + 4.0, ROW_H), ink, Align::Right);
            tr -= w + 12.0;
        } else if now {
            self.circle(tr - 5.0, cy, 3.0, GREEN);
            tr -= 16.0;
        }

        let tx = CL + 26.0;
        let ink = if task.done { with_alpha(WHITE, 0.38) } else { WHITE };
        self.text(&task.title, &fonts.body, rect(tx, y, tr - tx, ROW_H), ink);
        if task.done {
            let w = self.width(&task.title, &fonts.body).min(tr - tx);
            self.line(tx, cy + 1.0, tx + w, cy + 1.0, ink, 1.0);
        }
        if live {
            self.hit(check, rect(CL, y, 22.0, ROW_H));
        }
    }

    fn draw_todo_form(&self, f: &Form) {
        let fonts = &self.gfx.fonts;
        let blink = (f.since.elapsed().as_millis() / BLINK_MS) % 2 == 0;
        let on_title = self.focused && f.field == Field::Title;
        let on_time = self.focused && f.field == Field::Time;

        let tb = title_box();
        self.todo_field(TodoHit::TitleField, tb, on_title, f.insist && f.title.trim().is_empty());
        let (ix, iw) = (tb.left + FIELD_PAD, tb.right - tb.left - 2.0 * FIELD_PAD);
        if f.title.is_empty() {
            f.shift.set(0.0);
            self.text("What needs doing?", &fonts.body, rect(ix, tb.top, iw, FIELD_H), with_alpha(WHITE, 0.35));
            if on_title && blink {
                self.todo_caret(ix, tb);
            }
        } else if on_title {
            // Drawn unclipped by DirectWrite (no ellipsis) and scrolled so the caret stays in view.
            let full = self.width(&f.title, &fonts.body);
            let at = self.width(&f.before_caret(), &fonts.body);
            // Keep room for the caret itself at the right edge.
            let shift = keep_in_view(f.shift.get(), at, full, iw - 2.0);
            f.shift.set(shift);
            unsafe { self.gfx.dc.PushAxisAlignedClip(&rect(ix - 1.0, tb.top, iw + 2.0, FIELD_H), D2D1_ANTIALIAS_MODE_ALIASED) };
            self.text(&f.title, &fonts.body, rect(ix - shift, tb.top, full + 8.0, FIELD_H), WHITE);
            if blink {
                self.todo_caret(ix + at - shift, tb);
            }
            unsafe { self.gfx.dc.PopAxisAlignedClip() };
        } else {
            f.shift.set(0.0);
            self.text(&f.title, &fonts.body, rect(ix, tb.top, iw, FIELD_H), WHITE);
        }

        let tm = time_box();
        let error = f.time_error(on_time);
        self.todo_field(TodoHit::TimeField, tm, on_time, error.is_some());
        let cy = (tm.top + tm.bottom) / 2.0;
        self.icon(Icon::Glyph("\u{E823}"), tm.left + 16.0, cy, 6.0, if error.is_some() { RED } else { GREY });
        let (typed, rest) = mask(&f.time);
        let mx = tm.left + 30.0;
        let tw = self.width(&typed, &fonts.body);
        if !typed.is_empty() {
            self.text(&typed, &fonts.body, rect(mx, tm.top, tw + 2.0, FIELD_H), WHITE);
        }
        if !rest.is_empty() {
            self.text(&rest, &fonts.body, rect(mx + tw, tm.top, tm.right - mx - tw, FIELD_H), with_alpha(WHITE, 0.3));
        }
        if on_time && blink {
            self.todo_caret(mx + tw, tm);
        }

        let hx = tm.right + 12.0;
        let hint = rect(hx, tm.top, CR - hx, FIELD_H);
        match (error, parse_time(&f.time)) {
            (Some(e), _) => self.text(e, &fonts.small, hint, RED),
            (None, Some((Some(start), end))) => {
                let mut s = format!("Reminder at {}", hhmm(start));
                if let Some(end) = end {
                    s += &format!(" · {}", duration(end - start));
                }
                self.text(&s, &fonts.small, hint, GREY);
            }
            _ => self.text("Optional. Type 0930, or 0930 1100 for a range", &fonts.small, hint, GREY),
        }

        let keys = if self.focused { "Enter saves · Esc cancels" } else { "Click a field to keep typing" };
        self.text(keys, &fonts.small, rect(CL, BUTTONS_Y, CR - CL - 186.0, FIELD_H), with_alpha(GREY, 0.8));
        let save = if f.valid() { Style::Tint(GREEN) } else { Style::Ghost };
        self.pill_button(Hit::Todo(TodoHit::Save), rect(CR - 86.0, BUTTONS_Y, 86.0, FIELD_H), Some(Icon::Glyph("\u{E73E}")), "Save", save);
        self.pill_button(Hit::Todo(TodoHit::Cancel), rect(CR - 178.0, BUTTONS_Y, 86.0, FIELD_H), None, "Cancel", Style::Plain);
    }

    /// A text field's box: green edge while typing in it, red when what's in it won't do.
    fn todo_field(&self, h: TodoHit, r: D2D_RECT_F, active: bool, error: bool) {
        let hit = Hit::Todo(h);
        let bg = if self.hot(hit) && !active { rgba(255, 255, 255, 0.1) } else { rgba(255, 255, 255, 0.07) };
        self.fill(r, 8.0, bg);
        let edge = if error {
            Some(RED)
        } else if active {
            Some(with_alpha(GREEN, 0.8))
        } else {
            None
        };
        if let Some(c) = edge {
            self.outline(rect(r.left + 0.75, r.top + 0.75, r.right - r.left - 1.5, r.bottom - r.top - 1.5), 7.5, c, 1.5);
        }
        self.hit(hit, r);
    }

    fn todo_caret(&self, x: f32, field: D2D_RECT_F) {
        self.fill(rect(x, field.top + 7.0, 1.5, FIELD_H - 14.0), 0.0, WHITE);
    }

    /// The to-do page is the one on screen.
    fn todo_showing(&self) -> bool {
        PAGES.get(self.page) == Some(&Page::Todo)
    }

    /// Pointer x in window DIPs.
    fn pointer_x(&self) -> Option<f32> {
        let (mut pt, mut wr) = (POINT::default(), RECT::default());
        unsafe {
            GetCursorPos(&mut pt).ok()?;
            GetWindowRect(self.hwnd, &mut wr).ok()?;
        }
        Some((pt.x - wr.left) as f32 / self.gfx.scale)
    }

    /// The caret position in the title nearest window x `x`, as last drawn.
    fn title_caret_at(&self, x: f32) -> Option<usize> {
        let f = self.todo.form.as_ref()?;
        let target = x - (title_box().left + FIELD_PAD) + f.shift.get();
        let mut prefix = String::new();
        let mut best = (0, (self.width(&prefix, &self.gfx.fonts.body) - target).abs());
        for (i, c) in f.title.chars().enumerate() {
            prefix.push(c);
            let d = (self.width(&prefix, &self.gfx.fonts.body) - target).abs();
            if d < best.1 {
                best = (i + 1, d);
            }
        }
        Some(best.0)
    }

    fn open_todo_form(&mut self, id: Option<u32>) {
        let task = id.and_then(|id| self.todo.tasks.iter().find(|t| t.id == id));
        if id.is_some() && task.is_none() {
            return;
        }
        self.todo.form = Some(Form::new(task));
        self.request_focus();
    }

    pub fn close_todo_form(&mut self) {
        self.todo.form = None;
        self.release_focus();
    }

    fn save_todo_form(&mut self) {
        let Some(f) = self.todo.form.take() else { return };
        if self.todo.commit(&f).is_some() {
            self.release_focus();
        } else {
            self.todo.form = Some(Form { insist: true, ..f });
        }
    }

    pub fn todo_click(&mut self, h: TodoHit) {
        match h {
            TodoHit::Add => self.open_todo_form(None),
            TodoHit::EditToggle => self.todo.edit_mode = !self.todo.edit_mode && !self.todo.tasks.is_empty(),
            TodoHit::Check(id) => {
                if self.todo.toggle(id) {
                    chime::play(Chime::Task);
                    self.mascot.cheer();
                }
            }
            TodoHit::Row(id) => self.open_todo_form(Some(id)),
            TodoHit::Delete(id) => self.todo.remove(id),
            TodoHit::TitleField | TodoHit::TimeField if self.todo.form.is_some() => {
                let caret = if h == TodoHit::TitleField { self.pointer_x().and_then(|x| self.title_caret_at(x)) } else { None };
                if let Some(f) = self.todo.form.as_mut() {
                    if h == TodoHit::TitleField {
                        f.field = Field::Title;
                        f.caret = caret.unwrap_or(f.caret);
                    } else {
                        f.field = Field::Time;
                    }
                    f.since = Instant::now();
                }
                self.request_focus();
            }
            TodoHit::TitleField | TodoHit::TimeField => {}
            TodoHit::Cancel => self.close_todo_form(),
            TodoHit::Save => self.save_todo_form(),
        }
        self.dirty = true;
    }

    /// WM_CHAR while the form has keyboard focus.
    pub fn todo_char(&mut self, ch: u16) {
        // Typing into a form that isn't on screen would go unseen.
        if !self.todo_showing() {
            self.release_focus();
            return;
        }
        if let Some(f) = self.todo.form.as_mut() {
            f.char(ch);
        }
    }

    /// WM_KEYDOWN while the form has keyboard focus. True if handled.
    pub fn todo_key(&mut self, vk: u16) -> bool {
        if !self.todo_showing() {
            self.release_focus();
            return false;
        }
        let vk = VIRTUAL_KEY(vk);
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        // AltGr arrives as Ctrl+Alt and types characters of its own (AltGr+V is '@' on some layouts).
        let ctrl = down(VK_CONTROL) && !down(VK_MENU);
        match vk {
            VK_ESCAPE => self.close_todo_form(),
            VK_RETURN => self.save_todo_form(),
            _ if (ctrl && vk == VK_V) || (down(VK_SHIFT) && vk == VK_INSERT) => {
                if let Some(text) = clipboard_text(self.hwnd)
                    && let Some(f) = self.todo.form.as_mut()
                {
                    f.paste(&text);
                }
            }
            _ => return self.todo.form.as_mut().is_some_and(|f| f.key(vk, ctrl)),
        }
        true
    }

    /// Mouse wheel over the page at (x, y) in DIPs. True if the list scrolled (so the page
    /// shouldn't change).
    pub fn todo_scroll(&mut self, delta: i32, x: f32, y: f32) -> bool {
        let over = (CL..CR).contains(&x) && (LIST_TOP..LIST_BOTTOM).contains(&y);
        if self.todo.form.is_some() || !self.todo.overflows() || !over {
            self.todo.wheel = 0;
            return false;
        }
        self.todo.scroll_wheel(delta);
        self.dirty = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Split text into pairs the way `util::load_pairs` does.
    fn pairs(text: &str) -> Vec<(String, String)> {
        text.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect()
    }

    fn task(id: u32, title: &str, start: Option<u32>, end: Option<u32>) -> Task {
        Task { id, title: title.into(), start, end, done: false, fired: false, snooze: None }
    }

    fn list(tasks: Vec<Task>) -> Todo {
        let mut t = Todo::empty();
        t.day = 20261023;
        t.next = tasks.iter().map(|x| x.id + 1).max().unwrap_or(1);
        t.tasks = tasks;
        t.sort();
        t
    }

    fn typed(s: &str) -> Form {
        let mut f = Form::new(None);
        for u in s.encode_utf16() {
            f.char(u);
        }
        f
    }

    #[test]
    fn time_mask_parses_and_validates() {
        assert_eq!(parse_time(""), Some((None, None)));
        assert_eq!(parse_time("0930"), Some((Some(570), None)));
        assert_eq!(parse_time("09301030"), Some((Some(570), Some(630))));
        assert_eq!(parse_time("0000"), Some((Some(0), None)));
        assert_eq!(parse_time("23592359"), None);
        for bad in ["093", "093010", "2400", "0960", "10300930", "09300930", "09:3", "0930103011"] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }

        assert_eq!(time_problem(""), None);
        assert_eq!(time_problem("09301"), None);
        assert_eq!(time_problem("3"), Some("Hours run from 00 to 23"));
        assert_eq!(time_problem("24"), Some("Hours run from 00 to 23"));
        assert_eq!(time_problem("096"), Some("Minutes run from 00 to 59"));
        assert_eq!(time_problem("093025"), Some("Hours run from 00 to 23"));
        assert_eq!(time_problem("10000900"), Some("The end has to be after the start"));
        assert_eq!(time_problem("09001000"), None);

        assert_eq!(mask(""), (String::new(), MASK.to_string()));
        assert_eq!(mask("093"), ("09:3".to_string(), "_-__:__".to_string()));
        assert_eq!(mask("09"), ("09:".to_string(), "__-__:__".to_string()));
        assert_eq!(mask("0930"), ("09:30-".to_string(), "__:__".to_string()));
        assert_eq!(mask("09301030"), ("09:30-10:30".to_string(), String::new()));
    }

    #[test]
    fn time_field_takes_digits_in_order() {
        let mut f = Form::new(None);
        f.field = Field::Time;
        for u in "0930x1030 7".encode_utf16() {
            f.char(u);
        }
        assert_eq!(f.time, "09301030");
        assert_eq!(mask(&f.time).0, "09:30-10:30");
        assert!(f.key(VK_BACK, false));
        assert_eq!(f.time, "0930103");
        assert!(f.time_error(true).is_none());
        assert_eq!(f.time_error(false), Some("Finish the time, or clear it"));
        f.key(VK_BACK, true);
        assert_eq!(f.time, "");

        // A lone hour digit before a separator is a single-digit hour.
        f.paste("9:30 - 1:15pm\nsecond line");
        assert_eq!(f.time, "09300115");
        assert_eq!(f.time_error(true), Some("The end has to be after the start"));
        f.time.clear();
        f.paste("  9.05\n");
        assert_eq!(f.time, "0905");
        // A refused save shows an unfinished time as a mistake even while it's being typed.
        f.time = "093".into();
        assert!(f.time_error(true).is_none());
        f.insist = true;
        assert_eq!(f.time_error(true), Some("Finish the time, or clear it"));
        f.time = "0905".into();
        assert!(f.time_error(true).is_none());

        f.title = "Stretch".into();
        assert!(f.valid());
        // Paste skips blank lines and splits on a lone CR too.
        f.field = Field::Title;
        f.caret = 7;
        f.paste("\r\n   \n  Yoga\rmat\n");
        assert_eq!(f.title, "StretchYoga");
        f.title = "   ".into();
        assert!(!f.valid());
    }

    #[test]
    fn title_editing_ignores_control_chars_and_joins_surrogates() {
        // Backspace, Tab, Enter, Esc, Ctrl+V and DEL arrive as WM_CHAR too.
        let mut f = typed("Ca\u{8}\t\r\u{1B}\u{16}\u{7F}ll mum");
        assert_eq!(f.title, "Call mum");
        assert_eq!(f.caret, 8);
        // A surrogate pair makes one character; a stray low surrogate is dropped.
        f.char(0xD83D);
        f.char(0xDE00);
        f.char(0xDE00);
        assert_eq!(f.title, "Call mum\u{1F600}");
        assert_eq!(f.caret, 9);

        f.key(VK_HOME, false);
        f.key(VK_RIGHT, true);
        assert_eq!(f.caret, 5);
        f.char('A' as u16);
        assert_eq!(f.title, "Call Amum\u{1F600}");
        f.key(VK_BACK, true);
        assert_eq!(f.title, "Call mum\u{1F600}");
        f.key(VK_END, false);
        f.key(VK_BACK, false);
        f.key(VK_LEFT, false);
        f.key(VK_DELETE, false);
        assert_eq!(f.title, "Call mu");
        assert!(!f.key(VK_F5, false));

        f.title = "x".repeat(MAX_TITLE - 2);
        f.caret = 0;
        f.paste("abcdef\nghi");
        assert_eq!(f.title.chars().count(), MAX_TITLE);
        assert!(f.title.starts_with("abx"));
        assert_eq!(f.caret, 2);

        assert!(f.key(VK_TAB, false));
        assert_eq!(f.field, Field::Time);
        f.char('a' as u16);
        assert_eq!(f.time, "");
    }

    #[test]
    fn reminders_fire_once_and_come_back_later() {
        let mut t = list(vec![
            task(1, "Stand-up", Some(9 * 60), Some(9 * 60 + 15)),
            task(2, "Lunch", Some(12 * 60), None),
            task(3, "Whenever", None, None),
        ]);
        assert_eq!(t.due(8 * 60 + 59), None);
        assert_eq!(t.due(9 * 60), Some((1, "Stand-up".to_string())));
        assert_eq!(t.due(9 * 60), None);
        assert_eq!(t.due(9 * 60 + 1), None);

        // Later brings it back five minutes on, once, even past its end.
        t.later(1, 9 * 60 + 12);
        assert_eq!(t.due(9 * 60 + 16), None);
        assert_eq!(t.due(9 * 60 + 17), Some((1, "Stand-up".to_string())));
        assert_eq!(t.due(9 * 60 + 18), None);

        // No end: within the hour after its start, then not at all.
        assert_eq!(t.due(12 * 60 + 59), Some((2, "Lunch".to_string())));
        let mut missed = list(vec![task(2, "Lunch", Some(12 * 60), None)]);
        assert_eq!(missed.due(13 * 60), None);
        assert!(t.tasks.iter().all(|x| x.fired || x.start.is_none()));

        // Finished tasks and a missed window stay quiet; several due at once come one by one.
        let mut t = list(vec![
            task(1, "Done already", Some(600), None),
            task(2, "Missed", Some(500), Some(560)),
            task(3, "B", Some(605), None),
            task(4, "A", Some(600), Some(700)),
        ]);
        t.toggle(1);
        assert_eq!(t.due(610).map(|d| d.0), Some(4));
        assert_eq!(t.due(610).map(|d| d.0), Some(3));
        assert_eq!(t.due(610), None);

        // Start makes it the current one without finishing it.
        t.start(3);
        assert_eq!(t.active, Some(3));
        let three = t.tasks.iter().find(|x| x.id == 3).unwrap();
        assert!(!three.done && t.is_current(three, 0));
        t.toggle(3);
        assert_eq!(t.active, None);
    }

    #[test]
    fn a_new_day_drops_finished_tasks_and_rearms_the_rest() {
        let mut t = list(vec![task(1, "Done", Some(540), None), task(2, "Carry", Some(600), None), task(3, "Also", None, None)]);
        t.toggle(1);
        t.due(600);
        t.later(2, 600);
        t.start(3);
        t.roll(20261023);
        assert_eq!(t.tasks.len(), 3);

        t.roll(20261024);
        assert_eq!(t.day, 20261024);
        assert_eq!(t.tasks.iter().map(|x| x.id).collect::<Vec<_>>(), [2, 3]);
        assert!(t.tasks.iter().all(|x| !x.fired && x.snooze.is_none() && !x.done));
        assert_eq!(t.active, None);
        assert_eq!(t.due(600).map(|d| d.0), Some(2));
    }

    #[test]
    fn list_is_sorted_and_forms_add_and_edit() {
        let mut t = list(vec![]);
        for (title, time) in [("Untimed", ""), ("Late", "1700"), ("Early", "08000900")] {
            let mut f = Form::new(None);
            f.title = format!("  {title} ");
            f.time = time.into();
            assert!(t.commit(&f).is_some());
        }
        let titles = |t: &Todo| t.tasks.iter().map(|x| x.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&t), ["Early", "Late", "Untimed"]);
        assert_eq!(t.next, 4);
        t.toggle(3);
        assert_eq!(titles(&t), ["Late", "Untimed", "Early"]);
        assert_eq!(t.progress(), (1, 3));

        // Editing keeps the id; a new time re-arms the reminder.
        t.due(17 * 60);
        let late = t.tasks.iter().find(|x| x.id == 2).unwrap();
        let mut f = Form::new(Some(late));
        assert_eq!((f.title.as_str(), f.time.as_str(), f.caret), ("Late", "1700", 4));
        f.time = "16001630".into();
        assert_eq!(t.commit(&f), Some(2));
        let late = t.tasks.iter().find(|x| x.id == 2).unwrap();
        assert_eq!((late.start, late.end, late.fired), (Some(960), Some(990), false));

        f.time = "1600".into();
        f.title = String::new();
        assert_eq!(t.commit(&f), None);

        // The task being edited went meanwhile (finished, then dropped at midnight): saving the
        // form doesn't bring it back as a new open task.
        t.toggle(2);
        t.roll(t.day + 1);
        f.title = "Late".into();
        assert_eq!(t.commit(&f), Some(2));
        assert!(t.tasks.iter().all(|x| x.id != 2));
        assert_eq!(t.tasks.len(), 1);
        t.remove(2);
        t.remove(1);
        t.remove(3);
        assert!(t.tasks.is_empty());
    }

    #[test]
    fn wheel_scrolls_a_row_a_notch() {
        let mut t = list((1..=7).map(|i| task(i, "t", None, None)).collect());
        assert_eq!(t.max_scroll(), 3);
        t.scroll_wheel(-120);
        assert_eq!(t.scroll, 1);
        t.scroll_wheel(-60);
        assert_eq!(t.scroll, 1);
        t.scroll_wheel(-60);
        assert_eq!(t.scroll, 2);
        t.scroll_wheel(-600);
        assert_eq!(t.scroll, 3);
        t.scroll_wheel(240);
        assert_eq!(t.scroll, 1);
        // Removing rows keeps the scroll in range; adding one brings it into view.
        (1..=4).for_each(|i| t.remove(i));
        assert_eq!(t.scroll, 0);
        let mut f = Form::new(None);
        f.title = "New".into();
        for _ in 0..3 {
            t.commit(&f);
        }
        assert_eq!(t.tasks.len(), 6);
        assert_eq!(t.scroll, 2);
    }

    #[test]
    fn caret_stays_in_view() {
        assert_eq!(keep_in_view(0.0, 50.0, 100.0, 200.0), 0.0);
        assert_eq!(keep_in_view(0.0, 250.0, 250.0, 200.0), 50.0);
        assert_eq!(keep_in_view(50.0, 220.0, 250.0, 200.0), 50.0);
        assert_eq!(keep_in_view(50.0, 30.0, 250.0, 200.0), 30.0);
        // Deleting from the end pulls the text back so it doesn't leave a gap.
        assert_eq!(keep_in_view(50.0, 210.0, 210.0, 200.0), 10.0);
    }

    #[test]
    fn text_format_round_trips() {
        let mut t = list(vec![
            task(4, "Pay rent | bills = done", Some(9 * 60), Some(9 * 60 + 30)),
            task(9, "Read", None, None),
            task(2, "Gym", Some(18 * 60), None),
        ]);
        t.tasks[0].snooze = Some(1000);
        t.tasks[0].fired = true;
        t.toggle(9);
        t.active = Some(4);
        t.next = 12;
        let back = Todo::from_pairs(&pairs(&t.to_text()));
        assert_eq!(back.tasks, t.tasks);
        assert_eq!((back.day, back.next, back.active), (t.day, 12, Some(4)));

        let junk = "garbage\nday=20261023\nnext=oops\ntask=\ntask=x|1|2|0|0||Bad id\ntask=5|9999|30|0|0||Bad times\n\
                    task=6|600|500|1|0|zz|End before start\ntask=7|60||0|0||\ntask=8|60\ntask=5|1|2|0|0||Duplicate id\n\
                    active=99\nmystery=1\ntask=30|60|120|0|1|65|  Trimmed  ";
        let t = Todo::from_pairs(&pairs(junk));
        let got: Vec<(u32, &str, Option<u32>, Option<u32>, bool)> =
            t.tasks.iter().map(|x| (x.id, x.title.as_str(), x.start, x.end, x.done)).collect();
        let want = [
            (30, "Trimmed", Some(60), Some(120), false),
            (5, "Bad times", None, None, false),
            (6, "End before start", Some(600), None, true),
        ];
        assert_eq!(got, want);
        assert_eq!(t.tasks[0].snooze, Some(65));
        assert!(t.tasks[0].fired);
        assert_eq!((t.day, t.next, t.active), (20261023, 31, None));
        assert_eq!(Todo::from_pairs(&[]).next, 1);
    }
}
