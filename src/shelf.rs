//! File shelf. STUB: the full module replaces this file; the public API below is the contract
//! `app.rs` relies on.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;

use crate::app::App;
use crate::draw::{CL, GREY};
use crate::util::rect;

/// Clickable parts of the shelf page; wrapped in `Hit::Shelf`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ShelfHit {
    Clear,
}

pub struct Shelf {
    pub items: Vec<PathBuf>,
}

impl Shelf {
    pub fn load() -> Self {
        Self { items: Vec::new() }
    }
}

/// Make the notch window an OLE drop target. Called once after the window exists, on the UI
/// thread (OLE is initialised in `main`). The target posts `WM_DRAG` to the window:
/// wParam 1 when a drag enters, 0 when it leaves, 2 after a drop (items queued for
/// `App::on_shelf_drop`).
pub fn register(_hwnd: HWND) {}

/// Run a shell drag of `path` out of the notch (modal; called without the app borrowed).
pub fn drag_out(_hwnd: HWND, _path: &Path) {}

impl App {
    pub fn draw_shelf(&self) {
        self.text("Shelf", &self.gfx.fonts.body, rect(CL, 60.0, 200.0, 20.0), GREY);
    }

    pub fn shelf_click(&mut self, _h: ShelfHit) {}

    /// The pointer moved far enough with the button held on `h`: the file to drag out, if any.
    pub fn shelf_drag_begin(&mut self, _h: ShelfHit) -> Option<PathBuf> {
        None
    }

    /// After `drag_out` returns.
    pub fn shelf_after_drag(&mut self) {}

    /// `WM_DRAG` with wParam 2: take the queued drop.
    pub fn on_shelf_drop(&mut self) {}

    /// `WM_SHELF`: thumbnails decoded on the worker are ready to upload.
    pub fn on_shelf_thumbs(&mut self) {}

    pub fn shelf_scroll(&mut self, _delta: i32, _x: f32, _y: f32) -> bool {
        false
    }
}
