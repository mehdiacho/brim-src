//! To-do list for the day. STUB: the full module replaces this file; the public API below is the
//! contract `app.rs` relies on.

use crate::app::App;
use crate::draw::{CL, GREY};
use crate::util::rect;

/// Clickable parts of the to-do page; wrapped in `Hit::Todo`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TodoHit {
    Add,
}

pub struct Task {
    pub id: u32,
    pub title: String,
}

pub struct Form {
    pub title: String,
}

pub struct Todo {
    pub tasks: Vec<Task>,
    pub form: Option<Form>,
}

impl Todo {
    pub fn load() -> Self {
        Self { tasks: Vec::new(), form: None }
    }

    /// Called when the date changes (and once at startup).
    pub fn roll(&mut self, _day: u32) {}

    /// A task whose start time has come round at `minute` (minutes after midnight): (id, title).
    /// Each is returned once (again after `later`).
    pub fn due(&mut self, _minute: u32) -> Option<(u32, String)> {
        None
    }

    /// "Later" on a task reminder: remind again in a few minutes.
    pub fn later(&mut self, _id: u32, _minute: u32) {}

    /// "Start" on a task reminder.
    pub fn start(&mut self, _id: u32) {}
}

impl App {
    pub fn draw_todo(&self) {
        self.text("To-do", &self.gfx.fonts.body, rect(CL, 60.0, 200.0, 20.0), GREY);
    }

    pub fn todo_click(&mut self, _h: TodoHit) {}

    /// WM_CHAR while the form has keyboard focus.
    pub fn todo_char(&mut self, _ch: u16) {}

    /// WM_KEYDOWN while the form has keyboard focus. True if handled.
    pub fn todo_key(&mut self, _vk: u16) -> bool {
        false
    }

    /// Mouse wheel over the page at (x, y) in DIPs. True if the list scrolled (so the page
    /// shouldn't change).
    pub fn todo_scroll(&mut self, _delta: i32, _x: f32, _y: f32) -> bool {
        false
    }
}
