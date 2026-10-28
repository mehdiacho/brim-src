//! File shelf: drop files, links or text on the notch to park them, then click one to open it or
//! drag it back out. Dropped files are kept by reference; things that only exist inside the drag
//! (browser images, mail attachments, links, snippets of text) are written into
//! `%LOCALAPPDATA%\Brim\Shelf`. The list is kept in `shelf.txt`.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::ffi::{OsString, c_void};
use std::io::Write;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows::Win32::Foundation::{HGLOBAL, HWND, LPARAM, POINT, POINTL, S_OK, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_CUSTOM,
    D2D1_EXTEND_MODE_CLAMP, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LINE_JOIN_ROUND, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    ID2D1BitmapBrush1, ID2D1Factory, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{DWRITE_LINE_METRICS, DWRITE_WORD_WRAPPING_WRAP};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDIBits, GetObjectW,
    HBITMAP,
};
use windows::Win32::System::Com::StructuredStorage::{IStorage, StgCreateDocfile};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx, DVASPECT_CONTENT, FORMATETC,
    IDataObject, IStream, STGC_DEFAULT, STGM_CREATE, STGM_READWRITE, STGM_SHARE_EXCLUSIVE, STREAM_SEEK_SET, TYMED, TYMED_HGLOBAL,
    TYMED_ISTORAGE, TYMED_ISTREAM,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE, IDropTarget,
    IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{
    BHID_DataObject, CFSTR_FILECONTENTS, CFSTR_FILEDESCRIPTORW, CFSTR_INETURLW, CLSID_DragDropHelper, DragQueryFileW, FD_ATTRIBUTES,
    FD_FILESIZE, FILEDESCRIPTORW, FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, HDROP, IDropTargetHelper,
    IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SHDoDragDrop, SHFILEOPSTRUCTW, SHFileOperationW, SIIGBF_RESIZETOFIT,
    ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL};
use windows::core::{HSTRING, Interface, PCWSTR, Ref, Result, w};
use windows_numerics::Matrix3x2;

use crate::app::{App, Hit, WM_DRAG, WM_SHELF};
use crate::draw::{Align, CHIP, cl, cr, CX, DIM, FAINT, GREY, Icon, RED, Style, WHITE};
use crate::gfx::Gfx;
use crate::shape::{Outline, SUN_DOME, Shape};
use crate::util::{self, contains, data_dir, from_wide, load_pairs, local_now, log, rect, rgba, save_text, utf16, with_alpha};

/// Clickable parts of the shelf page; wrapped in `Hit::Shelf`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ShelfHit {
    /// Empty the shelf; the first click only asks.
    Clear,
    /// A tile, by index: click to open it, drag to take it out.
    Item(u16),
    /// The remove badge on a hovered tile.
    Remove(u16),
}

/// Highlight while something is dragged over the notch.
const ACCENT: D2D1_COLOR_F = rgba(255, 184, 77, 1.0);
const TILE_W: f32 = 64.0;
const THUMB: f32 = 44.0;
/// Tiles that fit across the content column; more scroll sideways.
const VISIBLE: usize = 6;
const TILE_Y: f32 = 58.0;
const TILE_H: f32 = 82.0;
const THUMB_Y: f32 = 63.0;
/// On the half-sun, the smallest a tile gets as it tucks into the dome's corner.
const TUCK_MIN: f32 = 0.7;

/// From one tile's left edge to the next, so `VISIBLE` tiles span the content column.
fn pitch() -> f32 {
    TILE_W + (cr() - cl() - VISIBLE as f32 * TILE_W) / (VISIBLE as f32 - 1.0)
}

/// The tile strip, clipped while it scrolls.
fn strip() -> D2D_RECT_F {
    D2D_RECT_F { left: cl(), top: 52.0, right: cr(), bottom: 142.0 }
}

/// Seconds the strip takes to glide to a new scroll position.
const GLIDE: f32 = 0.22;
/// Seconds a first click on Clear waits for the second.
const CONFIRM: f32 = 3.0;
/// One notch of a mouse wheel.
const NOTCH: i32 = 120;
/// Longest file name the shelf writes, in characters.
const MAX_NAME: usize = 120;
// Lives in Win32_Storage_FileSystem, which is otherwise unneeded.
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    File,
    Folder,
    Link,
}

/// Premultiplied BGRA thumbnail pixels.
struct Image {
    pixels: Vec<u8>,
    w: u32,
    h: u32,
}

struct Tile {
    kind: Kind,
    name: String,
    /// `name` broken into two lines, measured on first draw.
    lines: RefCell<Option<(String, String)>>,
    /// Thumbnail size asked of the worker, px (0 until asked).
    asked: Cell<i32>,
    image: Option<Image>,
    /// `image` uploaded, with the device context it belongs to.
    brush: Option<(usize, ID2D1BitmapBrush1)>,
}

impl Tile {
    fn new(path: &Path, folder: bool) -> Self {
        let link = !folder && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("url"));
        let kind = if folder {
            Kind::Folder
        } else if link {
            Kind::Link
        } else {
            Kind::File
        };
        let name = if link { path.file_stem() } else { path.file_name() };
        let name = name.map_or_else(|| path.to_string_lossy(), |n| n.to_string_lossy()).into_owned();
        Self { kind, name, lines: RefCell::new(None), asked: Cell::new(0), image: None, brush: None }
    }

    fn glyph(&self) -> &'static str {
        match self.kind {
            Kind::File => "\u{E7C3}",
            Kind::Folder => "\u{E8B7}",
            Kind::Link => "\u{E71B}",
        }
    }
}

pub struct Shelf {
    pub items: Vec<PathBuf>,
    tiles: HashMap<PathBuf, Tile>,
    /// First tile in view, and (position, time) the strip glides from since it last changed.
    scroll: usize,
    glide: (f32, Instant),
    /// Wheel travel not yet turned into a whole tile.
    wheel: i32,
    /// When Clear was first clicked.
    confirm: Option<Instant>,
    /// Requests to the thumbnail thread, started on first use.
    worker: OnceCell<Sender<(PathBuf, i32)>>,
    /// Dashed stroke for the empty drop zone, with the factory it was made from.
    dash: RefCell<Option<(ID2D1Factory, ID2D1StrokeStyle)>>,
}

impl Shelf {
    fn new() -> Self {
        Self {
            items: Vec::new(),
            tiles: HashMap::new(),
            scroll: 0,
            glide: (0.0, Instant::now()),
            wheel: 0,
            confirm: None,
            worker: OnceCell::new(),
            dash: RefCell::new(None),
        }
    }

    pub fn load() -> Self {
        let saved = parse(load_pairs("shelf.txt"));
        let mut s = Self::new();
        for p in &saved {
            match std::fs::metadata(p) {
                Ok(meta) => {
                    s.push(p.clone(), meta.is_dir());
                }
                // A drive or share that isn't there yet (a NAS reconnecting after login, a USB
                // stick unplugged) keeps its items; only files known to be deleted are dropped.
                Err(_) if !gone(p) => {
                    s.push(p.clone(), p.extension().is_none());
                }
                Err(_) => {}
            }
        }
        if s.items.len() != saved.len() {
            s.save();
        }
        s
    }

    fn save(&self) {
        if cfg!(test) {
            return;
        }
        save_text("shelf.txt", &serialize(&self.items));
    }

    /// Add `path` unless it's already on the shelf. True if it was added.
    fn push(&mut self, path: PathBuf, folder: bool) -> bool {
        if self.items.len() >= u16::MAX as usize || self.items.iter().any(|p| same_path(p, &path)) {
            return false;
        }
        self.tiles.insert(path.clone(), Tile::new(&path, folder));
        self.items.push(path);
        true
    }

    fn max_scroll(&self) -> usize {
        self.items.len().saturating_sub(VISIBLE)
    }

    fn scroll_to(&mut self, first: usize) {
        let first = first.min(self.max_scroll());
        if first != self.scroll {
            self.glide = (self.strip_pos(), Instant::now());
            self.scroll = first;
        }
    }

    /// Scroll position in tiles, easing towards `scroll`.
    fn strip_pos(&self) -> f32 {
        let t = (self.glide.1.elapsed().as_secs_f32() / GLIDE).min(1.0);
        let ease = 1.0 - (1.0 - t).powi(3);
        self.glide.0 + (self.scroll as f32 - self.glide.0) * ease
    }

    fn confirming(&self) -> bool {
        self.confirm.is_some_and(|t| t.elapsed().as_secs_f32() < CONFIRM)
    }

    /// Take item `i` off the shelf, binning its file if the shelf made it.
    fn remove(&mut self, i: usize) {
        if i >= self.items.len() {
            return;
        }
        let path = self.items.remove(i);
        self.tiles.remove(&path);
        discard(&[path]);
        self.changed();
    }

    fn clear(&mut self) {
        let items = std::mem::take(&mut self.items);
        self.tiles.clear();
        discard(&items);
        self.changed();
    }

    /// Forget items whose file has gone (moved away or deleted elsewhere). True if any went.
    /// Items on a drive or share that can't be reached right now are kept.
    fn prune(&mut self) -> bool {
        let before = self.items.len();
        let tiles = &mut self.tiles;
        self.items.retain(|p| {
            let keep = !gone(p);
            if !keep {
                tiles.remove(p);
            }
            keep
        });
        self.items.len() != before
    }

    fn changed(&mut self) {
        self.scroll_to(self.scroll);
        self.save();
    }

    fn request(&self, path: &Path, px: i32) {
        let _ = self.worker.get_or_init(spawn_worker).send((path.to_path_buf(), px));
    }
}

/// Paths dropped on the notch, waiting for `App::on_shelf_drop`.
static DROPPED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

struct Thumb {
    path: PathBuf,
    image: Option<Image>,
}

/// Thumbnails decoded on the worker, waiting for `App::on_shelf_thumbs`.
static THUMBS: Mutex<Vec<Thumb>> = Mutex::new(Vec::new());

thread_local! {
    static TARGET: RefCell<Option<IDropTarget>> = const { RefCell::new(None) };
}

/// Make the notch window an OLE drop target. Called once after the window exists, on the UI
/// thread (OLE is initialised in `main`). The target posts `WM_DRAG` to the window:
/// wParam 1 when a drag enters, 0 when it leaves, 2 after a drop (items queued for
/// `App::on_shelf_drop`).
pub fn register(hwnd: HWND) {
    let helper = unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) }.ok();
    let target: IDropTarget = DropTarget { hwnd, helper, offer: Cell::new(None) }.into();
    match unsafe { RegisterDragDrop(hwnd, &target) } {
        Ok(()) => TARGET.with(|t| *t.borrow_mut() = Some(target)),
        Err(e) => log(format!("shelf: drop target: {e}")),
    }
}

/// Set while `drag_out` runs, so the notch doesn't offer to take back what's being dragged off it.
static OUTGOING: AtomicBool = AtomicBool::new(false);

/// Run a shell drag of `path` out of the notch (modal; called without the app borrowed).
pub fn drag_out(hwnd: HWND, path: &Path) {
    OUTGOING.store(true, Ordering::Relaxed);
    let run = || -> Result<()> {
        unsafe {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
            let data: IDataObject = item.BindToHandler(None, &BHID_DataObject)?;
            SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)?;
        }
        Ok(())
    };
    let done = run();
    OUTGOING.store(false, Ordering::Relaxed);
    if let Err(e) = done {
        log(format!("shelf: drag out: {e}"));
    }
}

/// What a drag carries that the shelf can take.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Offer {
    /// Real files and folders (`CF_HDROP`).
    Files,
    /// Files that only exist inside the drag (`FileGroupDescriptorW` + `FileContents`).
    Virtual,
    /// A bare link (`UniformResourceLocatorW`).
    Link,
    /// Plain text.
    Text,
}

/// The drop effect to report for a drag allowing `allowed`. Never a move for real files: the
/// shelf only keeps a reference, so the source must not delete them.
fn choose(allowed: DROPEFFECT, offer: Option<Offer>) -> DROPEFFECT {
    match offer {
        None => DROPEFFECT_NONE,
        Some(_) if allowed.contains(DROPEFFECT_COPY) => DROPEFFECT_COPY,
        Some(_) if allowed.contains(DROPEFFECT_LINK) => DROPEFFECT_LINK,
        Some(o) if o != Offer::Files && allowed.contains(DROPEFFECT_MOVE) => DROPEFFECT_MOVE,
        Some(_) => DROPEFFECT_NONE,
    }
}

struct Formats {
    descriptor: u16,
    contents: u16,
    url: u16,
}

fn formats() -> &'static Formats {
    static F: OnceLock<Formats> = OnceLock::new();
    F.get_or_init(|| unsafe {
        Formats {
            descriptor: RegisterClipboardFormatW(CFSTR_FILEDESCRIPTORW) as u16,
            contents: RegisterClipboardFormatW(CFSTR_FILECONTENTS) as u16,
            url: RegisterClipboardFormatW(CFSTR_INETURLW) as u16,
        }
    })
}

fn etc(cf: u16, index: i32, tymed: TYMED) -> FORMATETC {
    FORMATETC { cfFormat: cf, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: index, tymed: tymed.0 as u32 }
}

/// Everything `data` offers that the shelf can take, best first.
fn offers(data: &IDataObject) -> Vec<Offer> {
    let f = formats();
    [(CF_HDROP.0, Offer::Files), (f.descriptor, Offer::Virtual), (f.url, Offer::Link), (CF_UNICODETEXT.0, Offer::Text)]
        .into_iter()
        .filter(|(cf, _)| *cf != 0 && unsafe { data.QueryGetData(&etc(*cf, -1, TYMED_HGLOBAL)) } == S_OK)
        .map(|(_, o)| o)
        .collect()
}

/// Read a drop into shelf paths, trying each offered format in turn until one gives something.
fn read_drop(data: &IDataObject) -> Vec<PathBuf> {
    for offer in offers(data) {
        let got = unsafe {
            match offer {
                Offer::Files => read_files(data),
                Offer::Virtual => read_virtual(data),
                Offer::Link => read_link(data),
                Offer::Text => read_text(data),
            }
        };
        if !got.is_empty() {
            return got;
        }
    }
    Vec::new()
}

#[windows_core::implement(IDropTarget)]
struct DropTarget {
    hwnd: HWND,
    /// Draws the drag image over the notch.
    helper: Option<IDropTargetHelper>,
    /// What the drag in progress carries, from `DragEnter`.
    offer: Cell<Option<Offer>>,
}

impl DropTarget {
    fn post(&self, state: usize) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_DRAG, WPARAM(state), LPARAM(0));
        }
    }
}

/// Replace the allowed effects in `effect` with the one the shelf answers, and return it.
unsafe fn answer(effect: *mut DROPEFFECT, offer: Option<Offer>) -> DROPEFFECT {
    if effect.is_null() {
        return DROPEFFECT_NONE;
    }
    unsafe {
        *effect = choose(*effect, offer);
        *effect
    }
}

fn point(pt: &POINTL) -> POINT {
    POINT { x: pt.x, y: pt.y }
}

// These run inside OLE's drag loop, possibly while the app is borrowed further up the stack: they
// only queue and post.
impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let own = OUTGOING.load(Ordering::Relaxed);
        let offer = data.as_ref().filter(|_| !own).and_then(|d| offers(d).first().copied());
        self.offer.set(offer);
        let e = unsafe { answer(effect, offer) };
        if let (Some(h), Some(d)) = (&self.helper, data.as_ref()) {
            unsafe {
                let _ = h.DragEnter(self.hwnd, d, &point(pt), e);
            }
        }
        if offer.is_some() {
            self.post(1);
        }
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let e = unsafe { answer(effect, self.offer.get()) };
        if let Some(h) = &self.helper {
            unsafe {
                let _ = h.DragOver(&point(pt), e);
            }
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if let Some(h) = &self.helper {
            unsafe {
                let _ = h.DragLeave();
            }
        }
        self.offer.set(None);
        self.post(0);
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let mut e = unsafe { answer(effect, self.offer.get()) };
        // The data object is only valid during this call, so everything is read (and virtual
        // files written) right here.
        if e != DROPEFFECT_NONE
            && let Some(d) = data.as_ref()
        {
            let items = read_drop(d);
            if items.is_empty() {
                e = DROPEFFECT_NONE;
            } else {
                DROPPED.lock().unwrap().extend(items);
            }
        }
        unsafe {
            if !effect.is_null() {
                *effect = e;
            }
            if let (Some(h), Some(d)) = (&self.helper, data.as_ref()) {
                let _ = h.Drop(d, &point(pt), e);
            }
        }
        self.offer.set(None);
        self.post(2);
        Ok(())
    }
}

unsafe fn global_bytes(h: HGLOBAL) -> Vec<u8> {
    unsafe {
        let p = GlobalLock(h) as *const u8;
        if p.is_null() {
            return Vec::new();
        }
        let bytes = std::slice::from_raw_parts(p, GlobalSize(h)).to_vec();
        let _ = GlobalUnlock(h);
        bytes
    }
}

/// The bytes of clipboard format `cf` in `data`, as an HGLOBAL.
unsafe fn global(data: &IDataObject, cf: u16) -> Option<Vec<u8>> {
    unsafe {
        let mut m = data.GetData(&etc(cf, -1, TYMED_HGLOBAL)).ok()?;
        let bytes = (m.tymed == TYMED_HGLOBAL.0 as u32).then(|| global_bytes(m.u.hGlobal));
        ReleaseStgMedium(&mut m);
        bytes
    }
}

unsafe fn global_text(data: &IDataObject, cf: u16) -> Option<String> {
    let bytes = unsafe { global(data, cf) }?;
    let wide: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some(from_wide(&wide))
}

unsafe fn hdrop_paths(data: &IDataObject) -> Vec<PathBuf> {
    let mut out = Vec::new();
    unsafe {
        let Ok(mut m) = data.GetData(&etc(CF_HDROP.0, -1, TYMED_HGLOBAL)) else { return out };
        if m.tymed == TYMED_HGLOBAL.0 as u32 {
            let drop = HDROP(m.u.hGlobal.0);
            for i in 0..DragQueryFileW(drop, u32::MAX, None) {
                let mut buf = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let n = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
                if n > 0 {
                    out.push(PathBuf::from(OsString::from_wide(&buf[..n])));
                }
            }
        }
        ReleaseStgMedium(&mut m);
    }
    out
}

/// Real files are kept by reference. Ones in the temp folder are copied onto the shelf instead,
/// since whoever put them there (an archive tool extracting for the drag, say) deletes them once
/// the drop is over.
unsafe fn read_files(data: &IDataObject) -> Vec<PathBuf> {
    // %TEMP% is often a short 8.3 path while dropped paths are long ones, so check both forms.
    let temp = std::env::temp_dir();
    let temps = [std::fs::canonicalize(&temp).map(|p| plain(&p)).ok(), Some(temp)];
    let ours = shelf_dir();
    let paths = unsafe { hdrop_paths(data) };
    paths
        .into_iter()
        .map(|p| {
            let fleeting = temps.iter().flatten().any(|t| is_inside(&p, t)) && !is_inside(&p, &ours);
            if fleeting { keep_copy(&p).unwrap_or(p) } else { p }
        })
        .collect()
}

/// `path` without the `\\?\` prefix `canonicalize` puts on drive paths.
fn plain(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

fn keep_copy(src: &Path) -> Option<PathBuf> {
    let dir = shelf_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let name = sanitize(&src.file_name()?.to_string_lossy());
    let dst = unique(&dir, &name, src.is_dir(), |p| p.exists());
    // A link is skipped by `copy_tree`, leaving nothing to keep.
    match copy_tree(src, &dst) {
        Ok(()) if dst.exists() => Some(dst),
        _ => {
            remove_path(&dst);
            None
        }
    }
}

/// Copy a file or a folder's contents, skipping links so a junction loop can't recurse forever.
fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(src)?;
    if meta.is_symlink() {
        return Ok(());
    }
    if !meta.is_dir() {
        return std::fs::copy(src, dst).map(|_| ());
    }
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        copy_tree(&entry.path(), &dst.join(entry.file_name()))?;
    }
    Ok(())
}

fn remove_path(p: &Path) {
    let _ = if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
}

/// One entry of a `FILEGROUPDESCRIPTORW`.
#[derive(Clone, PartialEq, Debug)]
struct Entry {
    /// Relative path; nested entries use backslashes ("Folder\\a.txt").
    name: String,
    folder: bool,
    size: Option<u64>,
}

/// Entries of a `FILEGROUPDESCRIPTORW` (a count, then packed descriptors), as many as `bytes` holds.
fn parse_group(bytes: &[u8]) -> Vec<Entry> {
    let Some(count) = bytes.get(..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize) else { return Vec::new() };
    let size = size_of::<FILEDESCRIPTORW>();
    (0..count)
        .map_while(|i| {
            let chunk = bytes.get(4 + i * size..4 + (i + 1) * size)?;
            // Packed, so it's copied out whole and its fields read by value.
            let d: FILEDESCRIPTORW = unsafe { std::ptr::read_unaligned(chunk.as_ptr().cast()) };
            let (flags, attrs, name) = (d.dwFlags, d.dwFileAttributes, d.cFileName);
            let (high, low) = (d.nFileSizeHigh, d.nFileSizeLow);
            Some(Entry {
                name: from_wide(&name),
                folder: flags & FD_ATTRIBUTES.0 as u32 != 0 && attrs & FILE_ATTRIBUTE_DIRECTORY != 0,
                size: (flags & FD_FILESIZE.0 as u32 != 0).then_some((high as u64) << 32 | low as u64),
            })
        })
        .collect()
}

/// Where each virtual entry lands under `dir`, and the shelf item it belongs to (its top-level
/// folder, or itself). Every path component is sanitised, so nothing can climb out of `dir`, and
/// top-level names are made unique against `taken` and each other.
fn plan(entries: &[Entry], dir: &Path, taken: impl Fn(&Path) -> bool) -> Vec<(PathBuf, PathBuf)> {
    let mut tops: Vec<(String, PathBuf)> = Vec::new();
    let mut claimed: Vec<PathBuf> = Vec::new();
    let mut out = Vec::new();
    for e in entries {
        let mut parts: Vec<String> = e.name.split(['\\', '/']).filter(|p| !p.trim().is_empty()).map(sanitize).collect();
        if parts.is_empty() {
            parts.push(sanitize(""));
        }
        let nested = e.folder || parts.len() > 1;
        let key = parts[0].to_lowercase();
        let known = tops.iter().find(|t| nested && t.0 == key).map(|t| t.1.clone());
        let top = match known {
            Some(t) => t,
            None => {
                let t = unique(dir, &parts[0], nested, |p| taken(p) || claimed.iter().any(|c| same_path(c, p)));
                claimed.push(t.clone());
                if nested {
                    tops.push((key, t.clone()));
                }
                t
            }
        };
        let mut path = top.clone();
        path.extend(&parts[1..]);
        out.push((path, top));
    }
    out
}

/// Virtual files are written into the shelf folder; the top-level ones become shelf items.
unsafe fn read_virtual(data: &IDataObject) -> Vec<PathBuf> {
    let f = formats();
    let Some(bytes) = (unsafe { global(data, f.descriptor) }) else { return Vec::new() };
    let entries = parse_group(&bytes);
    let dir = shelf_dir();
    if entries.is_empty() || std::fs::create_dir_all(&dir).is_err() {
        return Vec::new();
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for (i, (e, (path, top))) in entries.iter().zip(plan(&entries, &dir, |p| p.exists())).enumerate() {
        let ok = if e.folder {
            std::fs::create_dir_all(&path).is_ok()
        } else {
            path.parent().is_some_and(|p| std::fs::create_dir_all(p).is_ok())
                && unsafe { save_contents(data, f.contents, i as i32, &path, e.size) }
        };
        if ok && !out.contains(&top) {
            out.push(top);
        }
    }
    out
}

/// Write virtual file `index` of a drop to `target`. False, with nothing left behind, on failure.
unsafe fn save_contents(data: &IDataObject, cf: u16, index: i32, target: &Path, size: Option<u64>) -> bool {
    let tymed = TYMED(TYMED_HGLOBAL.0 | TYMED_ISTREAM.0 | TYMED_ISTORAGE.0);
    let Ok(mut m) = (unsafe { data.GetData(&etc(cf, index, tymed)) }) else { return false };
    let ok = unsafe {
        match TYMED(m.tymed as i32) {
            TYMED_HGLOBAL => {
                let mut bytes = global_bytes(m.u.hGlobal);
                // The block can be rounded up past the file's real size.
                if let Some(n) = size.and_then(|n| usize::try_from(n).ok())
                    && n < bytes.len()
                {
                    bytes.truncate(n);
                }
                std::fs::write(target, bytes).is_ok()
            }
            TYMED_ISTREAM => (*m.u.pstm).as_ref().is_some_and(|s| copy_stream(s, target).is_ok()),
            TYMED_ISTORAGE => (*m.u.pstg).as_ref().is_some_and(|s| copy_storage(s, target).is_ok()),
            _ => false,
        }
    };
    unsafe { ReleaseStgMedium(&mut m) };
    if !ok {
        let _ = std::fs::remove_file(target);
    }
    ok
}

unsafe fn copy_stream(stream: &IStream, target: &Path) -> std::io::Result<()> {
    let mut file = std::fs::File::create(target)?;
    let mut buf = vec![0u8; 64 * 1024];
    unsafe {
        // Some sources hand over a stream that isn't at its start.
        let _ = stream.Seek(0, STREAM_SEEK_SET, None);
        loop {
            let mut n = 0u32;
            if stream.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut n)).is_err() {
                return Err(std::io::Error::other("stream read failed"));
            }
            if n == 0 {
                return Ok(());
            }
            file.write_all(&buf[..n as usize])?;
        }
    }
}

/// Outlook hands mail messages over as structured storage; save it as a compound file (.msg).
unsafe fn copy_storage(storage: &IStorage, target: &Path) -> Result<()> {
    unsafe {
        let file = StgCreateDocfile(&HSTRING::from(target), STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, None)?;
        storage.CopyTo(None, None, &file)?;
        file.Commit(STGC_DEFAULT.0 as u32)
    }
}

unsafe fn read_link(data: &IDataObject) -> Vec<PathBuf> {
    let Some(url) = (unsafe { global_text(data, formats().url) }) else { return Vec::new() };
    let url = url.trim();
    if url.is_empty() {
        return Vec::new();
    }
    write_new(&link_name(url), url_file(url).as_bytes()).into_iter().collect()
}

/// Text becomes a note, or a link when it's nothing but a web address.
unsafe fn read_text(data: &IDataObject) -> Vec<PathBuf> {
    let Some(text) = (unsafe { global_text(data, CF_UNICODETEXT.0) }) else { return Vec::new() };
    let t = text.trim();
    if t.is_empty() {
        return Vec::new();
    }
    let made = if looks_like_url(t) {
        write_new(&link_name(t), url_file(t).as_bytes())
    } else {
        let (day, minute) = local_now();
        write_new(&note_name(day, minute), text.as_bytes())
    };
    made.into_iter().collect()
}

/// `%LOCALAPPDATA%\Brim\Shelf`, where the files the shelf makes live.
fn shelf_dir() -> PathBuf {
    data_dir().join("Shelf")
}

/// Write `bytes` to a new file in the shelf folder, named after `name`.
fn write_new(name: &str, bytes: &[u8]) -> Option<PathBuf> {
    let dir = shelf_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let path = unique(&dir, &sanitize(name), false, |p| p.exists());
    std::fs::write(&path, bytes).ok()?;
    Some(path)
}

/// Send the files among `paths` that the shelf made to the Recycle Bin. Files that were dropped
/// by reference are never touched.
fn discard(paths: &[PathBuf]) {
    if cfg!(test) {
        return;
    }
    let dir = shelf_dir();
    let ours: Vec<&PathBuf> = paths.iter().filter(|p| is_inside(p, &dir)).collect();
    if ours.is_empty() {
        return;
    }
    // A list of NUL-terminated paths, ended by an empty one.
    let mut from: Vec<u16> = Vec::new();
    for p in &ours {
        from.extend(p.as_os_str().encode_wide());
        from.push(0);
    }
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).0 as u16,
        ..Default::default()
    };
    if unsafe { SHFileOperationW(&mut op) } != 0 {
        for p in ours {
            remove_path(p);
        }
    }
}

/// A safe single file name: no separators, characters Windows forbids or direction overrides (which
/// let "photo<U+202E>gpj.exe" pass for a picture), no trailing dots or spaces, no reserved device
/// name, and at most `MAX_NAME` characters (keeping the extension).
fn sanitize(name: &str) -> String {
    const BAD: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    let bidi = |c: char| matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    let clean: String = name.chars().filter(|&c| !bidi(c)).map(|c| if c.is_control() || BAD.contains(&c) { '_' } else { c }).collect();
    let mut s = clean.trim_start().trim_end_matches([' ', '.']).to_string();
    if s.chars().count() > MAX_NAME {
        let ext = s.rfind('.').map(|i| s[i..].to_string()).filter(|e| e.chars().count() <= 16).unwrap_or_default();
        let stem: String = s[..s.len() - ext.len()].chars().take(MAX_NAME - ext.chars().count()).collect();
        s = format!("{}{ext}", stem.trim_end_matches([' ', '.']));
    }
    if s.is_empty() || s.starts_with('.') && s.trim_start_matches('.').is_empty() {
        s = "Untitled".into();
    }
    let stem = s.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = |p: &str| stem.len() == 4 && stem.starts_with(p) && matches!(stem.as_bytes()[3], b'1'..=b'9');
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT") {
        s.insert(0, '_');
    }
    s
}

/// `dir\name`, or `dir\name (2)`, `(3)`… when that's taken. Folders keep any dots in the name.
fn unique(dir: &Path, name: &str, folder: bool, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(name);
    if !taken(&first) {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 && !folder => name.split_at(i),
        _ => (name, ""),
    };
    (2u32..).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|p| !taken(p)).unwrap_or(first)
}

/// Internet shortcut contents for `url` (its first line).
fn url_file(url: &str) -> String {
    format!("[InternetShortcut]\r\nURL={}\r\n", url.lines().next().unwrap_or("").trim())
}

/// A `.url` file name for `url`, from its host: "github.com.url".
fn link_name(url: &str) -> String {
    let rest = url.split_once("://").map_or("", |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or("").split(':').next().unwrap_or("");
    let host = host.strip_prefix("www.").unwrap_or(host);
    format!("{}.url", sanitize(if host.is_empty() { "Link" } else { host }))
}

/// "Note 2026-10-23 1405.txt" for a day (yyyymmdd) and minute of the day.
fn note_name(day: u32, minute: u32) -> String {
    format!("Note {:04}-{:02}-{:02} {:02}{:02}.txt", day / 10_000, day / 100 % 100, day % 100, minute / 60 % 24, minute % 60)
}

/// A single web address and nothing else.
fn looks_like_url(text: &str) -> bool {
    let t = text.trim();
    let head = t.get(..8).unwrap_or(t).to_ascii_lowercase();
    let scheme = if head.starts_with("https://") {
        8
    } else if head.starts_with("http://") {
        7
    } else {
        return false;
    };
    t.len() > scheme && !t.contains(char::is_whitespace)
}

/// `path` is known to be deleted: it isn't there, but the drive or share it lives on is. A path
/// that can't be checked (an offline share, a missing drive, no access) isn't gone.
fn gone(path: &Path) -> bool {
    match std::fs::metadata(path) {
        Ok(_) => false,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // The root of the path: `C:\` or `\\server\share\`.
            path.ancestors().last().is_some_and(|root| root != path && root.has_root() && root.metadata().is_ok())
        }
        Err(_) => false,
    }
}

/// Windows paths compare without regard to case.
fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// `path` is strictly inside `dir` (by components, ignoring case, and never via `..`).
fn is_inside(path: &Path, dir: &Path) -> bool {
    if path.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    let parts = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>();
    let (p, d) = (parts(path), parts(dir));
    p.len() > d.len() && p[..d.len()] == d[..]
}

/// `shelf.txt`: one `item=PATH` line per item, in order.
fn serialize(items: &[PathBuf]) -> String {
    items.iter().map(|p| format!("item={}\n", p.to_string_lossy())).collect()
}

fn parse(pairs: Vec<(String, String)>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for (k, v) in pairs {
        let p = PathBuf::from(v);
        if k == "item" && !p.as_os_str().is_empty() && !out.iter().any(|q| same_path(q, &p)) {
            out.push(p);
        }
    }
    out
}

/// Make 32-bit BGRA from the shell premultiplied. Its bitmaps are usually premultiplied already;
/// ones with no alpha at all are opaque, and a colour brighter than its alpha means straight alpha.
fn premultiply(px: &mut [u8]) {
    let mut any_alpha = false;
    let mut straight = false;
    for p in px.chunks_exact(4) {
        any_alpha |= p[3] != 0;
        straight |= p[0] > p[3] || p[1] > p[3] || p[2] > p[3];
    }
    for p in px.chunks_exact_mut(4) {
        if !any_alpha {
            p[3] = 255;
        } else if straight {
            let a = p[3] as u32;
            for c in &mut p[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
}

fn spawn_worker() -> Sender<(PathBuf, i32)> {
    let (tx, rx) = channel::<(PathBuf, i32)>();
    let spawned = std::thread::Builder::new().name("shelf thumbnails".into()).spawn(move || {
        util::log_thread("shelf");
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        for (path, px) in rx {
            let image = unsafe { thumbnail(&path, px) };
            THUMBS.lock().unwrap().push(Thumb { path, image });
            util::post(WM_SHELF);
        }
    });
    if let Err(e) = spawned {
        log(format!("shelf: thumbnail thread: {e}"));
    }
    tx
}

/// The shell's thumbnail (or icon) for `path`, fitted in `px` square.
unsafe fn thumbnail(path: &Path, px: i32) -> Option<Image> {
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let bmp = factory.GetImage(SIZE { cx: px, cy: px }, SIIGBF_RESIZETOFIT).ok()?;
        let image = read_bitmap(bmp);
        let _ = DeleteObject(bmp.into());
        image
    }
}

/// Top-down premultiplied BGRA pixels of a bitmap.
unsafe fn read_bitmap(bmp: HBITMAP) -> Option<Image> {
    unsafe {
        let mut info = BITMAP::default();
        if GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some(&mut info as *mut BITMAP as *mut c_void)) == 0 {
            return None;
        }
        let (w, h) = (info.bmWidth, info.bmHeight.abs());
        if !(1..=1024).contains(&w) || !(1..=1024).contains(&h) {
            return None;
        }
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let dc = CreateCompatibleDC(None);
        let lines = GetDIBits(dc, bmp, 0, h as u32, Some(pixels.as_mut_ptr().cast()), &mut bi, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        if lines != h {
            return None;
        }
        premultiply(&mut pixels);
        Some(Image { pixels, w: w as u32, h: h as u32 })
    }
}

fn upload(gfx: &Gfx, img: &Image) -> Result<ID2D1BitmapBrush1> {
    let bmp = gfx.bitmap(&img.pixels, img.w, img.h)?;
    let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
        extendModeX: D2D1_EXTEND_MODE_CLAMP,
        extendModeY: D2D1_EXTEND_MODE_CLAMP,
        interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR,
    };
    unsafe { gfx.dc.CreateBitmapBrush(&bmp, Some(&props), None) }
}

/// The part of `r` inside the tile strip, if any of it is.
fn in_strip(r: D2D_RECT_F) -> Option<D2D_RECT_F> {
    let c = D2D_RECT_F {
        left: r.left.max(strip().left),
        top: r.top.max(strip().top),
        right: r.right.min(strip().right),
        bottom: r.bottom.min(strip().bottom),
    };
    (c.right - c.left >= 1.0 && c.bottom > c.top).then_some(c)
}

impl App {
    pub fn draw_shelf(&self) {
        if self.shelf.items.is_empty() {
            return self.draw_shelf_empty();
        }
        let s = &self.shelf;
        let fonts = &self.gfx.fonts;
        let n = s.items.len();

        if self.drag_over {
            self.text("Let go to add it to the shelf", &fonts.label, rect(cl(), 36.0, 300.0, 18.0), ACCENT);
        } else {
            let count = if n == 1 { "1 item".to_string() } else { format!("{n} items") };
            let cw = self.width(&count, &fonts.label);
            self.text(&count, &fonts.label, rect(cl(), 36.0, cw + 2.0, 18.0), WHITE);
            self.text("Click to open, drag out to use", &fonts.small, rect(cl() + cw + 8.0, 36.0, 220.0, 18.0), GREY);
            let (label, style) = if s.confirming() { ("Sure?", Style::Tint(RED)) } else { ("Clear", Style::Plain) };
            // Ends above the last tile's remove badge (top at y 54.5).
            let chip = rect(cr() - 66.0, 36.0, 66.0, 18.0);
            self.pill_button(Hit::Shelf(ShelfHit::Clear), chip, Some(Icon::Glyph("\u{E74D}")), label, style);
        }

        let pos = s.strip_pos();
        unsafe { self.gfx.dc.PushAxisAlignedClip(&strip(), D2D1_ANTIALIAS_MODE_ALIASED) };
        let mut i = pos.floor().max(0.0) as usize;
        while i < n {
            let x = cl() + (i as f32 - pos) * pitch();
            if x >= strip().right {
                break;
            }
            self.draw_tile(i, x);
            i += 1;
        }
        unsafe { self.gfx.dc.PopAxisAlignedClip() };

        if n > VISIBLE {
            let (tw, ty) = (96.0, 142.5);
            let thumb = tw * VISIBLE as f32 / n as f32;
            let at = (tw - thumb) * (pos / s.max_scroll() as f32).clamp(0.0, 1.0);
            self.fill(rect(CX - tw / 2.0, ty, tw, 2.0), 1.0, FAINT);
            self.fill(rect(CX - tw / 2.0 + at, ty, thumb, 2.0), 1.0, GREY);
        }
        if self.drag_over {
            let zone = self.shelf_zone(rect(cl() - 5.0, TILE_Y - 3.0, cr() - cl() + 10.0, 88.0), 12.0);
            self.zone_stroke(&zone, ACCENT, 1.5, false);
        }
    }

    /// How far the shelf follows the half-sun's dome: 0 on the pill, 1 once the dome is open.
    /// It goes with the outline's own roundness spring, so the zone bends as the panel opens.
    fn dome(&self) -> f32 {
        if self.shape() == Shape::Sun { (self.round.x / SUN_DOME).clamp(0.0, 1.0) } else { 0.0 }
    }

    /// The rounded rectangle `r` as an outline. On the half-sun its bottom corners sweep wide
    /// like the dome's, running alongside them, so the zone is a small dome inside the panel.
    fn shelf_zone(&self, r: D2D_RECT_F, radius: f32) -> Outline {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let (pw, ph) = (crate::draw::panel_w(), crate::app::SIZE_EXPANDED.1);
        let pr = crate::shape::corner_radius(self.settings.roundness, self.settings.corner, pw, ph);
        let (drx, dry) = (pr + (pw / 2.0 - pr) * SUN_DOME, pr + (ph - pr) * SUN_DOME);
        // The dome's corner pulled in to this rectangle's side and bottom.
        let rx = (drx - (r.left - (CX - pw / 2.0))).clamp(radius, w / 2.0);
        let ry = (dry - (ph - r.bottom)).clamp(radius, h - radius);
        let k = self.dome();
        Outline {
            x: r.left,
            w,
            h: r.bottom,
            rx: radius + (rx - radius) * k,
            ry: radius + (ry - radius) * k,
            e: 0.0,
            y: r.top,
            top: radius,
            sq: (0.0, 0.0),
        }
    }

    /// Fill or stroke a zone, dashed or solid.
    fn zone_stroke(&self, o: &Outline, color: D2D1_COLOR_F, width: f32, dashed: bool) {
        let Ok(path) = o.path(&self.gfx.dc, true) else { return };
        let style = if dashed { self.dash_style() } else { None };
        unsafe {
            self.brush.SetColor(&with_alpha(color, self.canvas.alpha.get()));
            self.gfx.dc.DrawGeometry(&path, &self.brush, width, style.as_ref());
        }
    }

    fn zone_fill(&self, o: &Outline, color: D2D1_COLOR_F) {
        let Ok(path) = o.path(&self.gfx.dc, true) else { return };
        unsafe {
            self.brush.SetColor(&with_alpha(color, self.canvas.alpha.get()));
            self.gfx.dc.FillGeometry(&path, &self.brush, None);
        }
    }

    /// How big the tile at `x` is: on the half-sun the end ones shrink, top edge fixed, so their
    /// bottoms follow the dome's curve up into its corners.
    fn tile_scale(&self, x: f32) -> f32 {
        if self.dome() < 0.01 {
            return 1.0;
        }
        let zone = self.shelf_zone(rect(cl() - 5.0, TILE_Y - 3.0, cr() - cl() + 10.0, 88.0), 12.0);
        // The tile's outer edge, a little in: its name is centred, so its corners are empty.
        let outer = if x + TILE_W / 2.0 < CX { x + 8.0 } else { x + TILE_W - 8.0 };
        ((zone.bottom_at(outer) - 2.0 - TILE_Y) / TILE_H).clamp(TUCK_MIN, 1.0)
    }

    fn draw_tile(&self, i: usize, x: f32) {
        let s = &self.shelf;
        let path = &s.items[i];
        let Some(tile) = s.tiles.get(path) else { return };
        let item = Hit::Shelf(ShelfHit::Item(i as u16));
        let remove = Hit::Shelf(ShelfHit::Remove(i as u16));
        let hot = self.hot(item) || self.hot(remove);
        // Drawn full size about its top middle and scaled; hits and the badge are placed scaled.
        let s = self.tile_scale(x);
        let (ox, oy) = (x + TILE_W / 2.0, TILE_Y);
        let map = |r: D2D_RECT_F| D2D_RECT_F {
            left: ox + (r.left - ox) * s,
            top: oy + (r.top - oy) * s,
            right: ox + (r.right - ox) * s,
            bottom: oy + (r.bottom - oy) * s,
        };
        let mut base = Matrix3x2::identity();
        unsafe {
            self.gfx.dc.GetTransform(&mut base);
            if s < 1.0 {
                let scale = Matrix3x2 { M11: s, M12: 0.0, M21: 0.0, M22: s, M31: ox * (1.0 - s), M32: oy * (1.0 - s) };
                self.gfx.dc.SetTransform(&(scale * base));
            }
        }
        let cell = rect(x, TILE_Y, TILE_W, TILE_H);
        if hot {
            self.fill(cell, 10.0, rgba(255, 255, 255, 0.08));
        }
        let thumb = rect(x + (TILE_W - THUMB) / 2.0, THUMB_Y, THUMB, THUMB);
        self.draw_thumb(path, tile, thumb);

        let fonts = &self.gfx.fonts;
        let mut lines = tile.lines.borrow_mut();
        let (first, second) = lines.get_or_insert_with(|| self.split_name(&tile.name, TILE_W - 4.0));
        let ink = rgba(255, 255, 255, 0.85);
        let y = THUMB_Y + THUMB + 2.0;
        self.text_at(first, &fonts.small, rect(x, y, TILE_W, 14.0), ink, Align::Centre);
        if !second.is_empty() {
            self.text_at(second, &fonts.small, rect(x + 1.0, y + 13.0, TILE_W - 2.0, 14.0), ink, Align::Centre);
        }

        drop(lines);
        unsafe { self.gfx.dc.SetTransform(&base) };

        if let Some(r) = in_strip(map(cell)) {
            self.hit(item, r);
        }
        // The badge only exists while it's shown, so a click on an unmarked corner never removes.
        let corner = map(thumb);
        let (bx, by) = (corner.right - 1.0, corner.top + 1.0);
        if hot && bx - 9.5 >= strip().left && bx + 9.5 <= strip().right {
            self.circle(bx, by, 9.5, rgba(0, 0, 0, 1.0));
            let fill = if self.hot(remove) { RED } else { rgba(78, 78, 84, 1.0) };
            self.round_button(remove, bx, by, 8.0, "\u{E711}", fill);
        }
    }

    fn draw_thumb(&self, path: &Path, tile: &Tile, r: D2D_RECT_F) {
        let scale = self.gfx.scale;
        let px = (THUMB * scale).round() as i32;
        if tile.asked.get() != px {
            tile.asked.set(px);
            self.shelf.request(path, px);
        }
        let dev = self.gfx.dc.as_raw() as usize;
        if let (Some(img), Some((d, brush))) = (&tile.image, &tile.brush)
            && *d == dev
        {
            let k = THUMB / img.w.max(img.h) as f32;
            let (w, h) = (img.w as f32 * k, img.h as f32 * k);
            // On whole device pixels, so a thumbnail made at the right size maps 1:1.
            let snap = |v: f32| (v * scale).round() / scale;
            let dest = rect(snap(r.left + (THUMB - w) / 2.0), snap(r.top + (THUMB - h) / 2.0), w, h);
            unsafe {
                brush.SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: dest.left, M32: dest.top });
                brush.SetOpacity(self.canvas.alpha.get());
                let rr = D2D1_ROUNDED_RECT { rect: dest, radiusX: 8.0, radiusY: 8.0 };
                self.gfx.dc.FillRoundedRectangle(&rr, brush);
            }
            return;
        }
        self.fill(r, 10.0, CHIP);
        self.text_at(tile.glyph(), &self.gfx.fonts.icon_huge, r, GREY, Align::Centre);
    }

    /// `name` as two lines of `width`: the first breaks where DirectWrite would wrap it; the
    /// second is trimmed with an ellipsis when it's drawn, if it's still too long.
    fn split_name(&self, name: &str, width: f32) -> (String, String) {
        let text = utf16(name);
        let first = unsafe {
            self.gfx.dwrite.CreateTextLayout(&text, &self.gfx.fonts.small, width, 100.0).ok().and_then(|layout| {
                layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP).ok()?;
                let mut n = 0u32;
                let _ = layout.GetLineMetrics(None, &mut n);
                if n < 2 {
                    return None;
                }
                let mut lines = vec![DWRITE_LINE_METRICS::default(); n as usize];
                layout.GetLineMetrics(Some(&mut lines), &mut n).ok()?;
                Some(lines[0].length as usize)
            })
        };
        match first {
            Some(k) if k > 0 && k < text.len() => {
                (String::from_utf16_lossy(&text[..k]).trim_end().to_string(), String::from_utf16_lossy(&text[k..]).trim_start().to_string())
            }
            _ => (name.to_string(), String::new()),
        }
    }

    fn draw_shelf_empty(&self) {
        let fonts = &self.gfx.fonts;
        let zone = self.shelf_zone(rect(cl(), 40.0, cr() - cl(), 100.0), 14.0);
        let (edge, wash, ink) =
            if self.drag_over { (ACCENT, with_alpha(ACCENT, 0.1), ACCENT) } else { (DIM, rgba(255, 255, 255, 0.03), GREY) };
        self.zone_fill(&zone, wash);
        self.zone_stroke(&zone, edge, 1.5, true);
        self.text_at("\u{E896}", &fonts.icon_huge, rect(cl(), 50.0, cr() - cl(), 34.0), ink, Align::Centre);
        let (title, hint) = if self.drag_over {
            ("Let go to keep it here", "It stays on the shelf until you drag it out")
        } else {
            ("Drop files here to keep them close", "Links and snippets of text work too")
        };
        self.text_at(title, &fonts.body, rect(cl(), 88.0, cr() - cl(), 18.0), WHITE, Align::Centre);
        self.text_at(hint, &fonts.small, rect(cl(), 107.0, cr() - cl(), 16.0), GREY, Align::Centre);
    }

    /// Stroke styles belong to the factory that made them, which changes with the device.
    fn dash_style(&self) -> Option<ID2D1StrokeStyle> {
        let factory = unsafe { self.gfx.dc.GetFactory() }.ok()?;
        let mut cache = self.shelf.dash.borrow_mut();
        if let Some((f, style)) = cache.as_ref()
            && f.as_raw() == factory.as_raw()
        {
            return Some(style.clone());
        }
        let props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_FLAT,
            endCap: D2D1_CAP_STYLE_FLAT,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            dashStyle: D2D1_DASH_STYLE_CUSTOM,
            dashOffset: 0.0,
        };
        let style = unsafe { factory.CreateStrokeStyle(&props, Some(&[2.5, 3.0])) }.ok()?;
        *cache = Some((factory, style.clone()));
        Some(style)
    }

    pub fn shelf_click(&mut self, h: ShelfHit) {
        if h != ShelfHit::Clear {
            self.shelf.confirm = None;
        }
        match h {
            ShelfHit::Clear if self.shelf.confirming() => {
                self.shelf.confirm = None;
                self.shelf.clear();
            }
            ShelfHit::Clear => self.shelf.confirm = Some(Instant::now()),
            ShelfHit::Item(i) => self.open_item(i as usize),
            ShelfHit::Remove(i) => self.shelf.remove(i as usize),
        }
        self.dirty = true;
    }

    fn open_item(&mut self, i: usize) {
        let Some(path) = self.shelf.items.get(i).cloned() else { return };
        if !path.exists() {
            // Deleted: forget it. Unreachable (a drive or share that's offline): leave it be.
            if self.shelf.prune() {
                self.shelf.changed();
            }
            return;
        }
        // On its own thread: a slow handler or an error box would otherwise run a modal loop while
        // the app is borrowed, freezing the notch and losing its messages.
        let spawned = std::thread::Builder::new().name("shelf open".into()).spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            let done = ShellExecuteW(None, w!("open"), &HSTRING::from(path.as_path()), None, None, SW_SHOWNORMAL);
            if done.0 as usize <= 32 {
                log(format!("shelf: couldn't open {} ({})", path.display(), done.0 as usize));
            }
        });
        if let Err(e) = spawned {
            log(format!("shelf: open thread: {e}"));
        }
    }

    /// The pointer moved far enough with the button held on `h`: the file to drag out, if any.
    pub fn shelf_drag_begin(&mut self, h: ShelfHit) -> Option<PathBuf> {
        self.shelf.confirm = None;
        let ShelfHit::Item(i) = h else { return None };
        self.shelf.items.get(i as usize).filter(|p| p.exists()).cloned()
    }

    /// After `drag_out` returns.
    pub fn shelf_after_drag(&mut self) {
        if self.shelf.prune() {
            self.shelf.changed();
        }
        self.hot = None;
        self.dirty = true;
    }

    /// `WM_DRAG` with wParam 2: take the queued drop.
    pub fn on_shelf_drop(&mut self) {
        let dropped = std::mem::take(&mut *DROPPED.lock().unwrap());
        let mut added = false;
        for p in dropped {
            let folder = p.is_dir();
            added |= self.shelf.push(p, folder);
        }
        if added {
            self.shelf.confirm = None;
            self.shelf.save();
            self.shelf.scroll_to(usize::MAX);
            self.mascot.cheer();
        }
        self.dirty = true;
    }

    /// `WM_SHELF`: thumbnails decoded on the worker are ready to upload. Also called after the
    /// device is recreated, when every bitmap made on the old one is useless.
    pub fn on_shelf_thumbs(&mut self) {
        for t in std::mem::take(&mut *THUMBS.lock().unwrap()) {
            if let (Some(tile), Some(image)) = (self.shelf.tiles.get_mut(&t.path), t.image) {
                tile.image = Some(image);
                tile.brush = None;
            }
        }
        let dev = self.gfx.dc.as_raw() as usize;
        for tile in self.shelf.tiles.values_mut() {
            if tile.brush.as_ref().is_none_or(|b| b.0 != dev) {
                tile.brush = tile.image.as_ref().and_then(|img| upload(&self.gfx, img).ok()).map(|b| (dev, b));
            }
        }
        self.dirty = true;
    }

    /// Mouse wheel at (x, y): one tile per notch, while the tiles overflow and the pointer is on them.
    pub fn shelf_scroll(&mut self, delta: i32, x: f32, y: f32) -> bool {
        let s = &mut self.shelf;
        if s.items.len() <= VISIBLE || !contains(&strip(), x, y) {
            s.wheel = 0;
            return false;
        }
        s.wheel += delta;
        let notches = s.wheel / NOTCH;
        if notches != 0 {
            s.wheel -= notches * NOTCH;
            let first = (s.scroll as i64 - notches as i64).max(0) as usize;
            s.scroll_to(first);
            // Tiles moved under a still pointer; the next move finds what it's over.
            self.hot = None;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_on_a_reachable_drive_are_gone() {
        let dir = std::env::temp_dir();
        assert!(!gone(&dir));
        assert!(gone(&dir.join("brim-no-such-file-7f3a.txt")));
        // A drive letter that isn't there (a USB stick unplugged, a share not yet mapped).
        let missing = (b'B'..=b'Z').map(|c| PathBuf::from(format!("{}:\\", c as char))).find(|r| r.metadata().is_err());
        if let Some(root) = missing {
            assert!(!gone(&root.join("Photos").join("cat.jpg")));
        }
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(sanitize("report.pdf"), "report.pdf");
        assert_eq!(sanitize("a/b\\c:d*e?f\"g<h>i|j.txt"), "a_b_c_d_e_f_g_h_i_j.txt");
        assert_eq!(sanitize("tab\there\n.txt"), "tab_here_.txt");
        assert_eq!(sanitize("  spaced out. . "), "spaced out");
        assert_eq!(sanitize(".."), "Untitled");
        assert_eq!(sanitize(""), "Untitled");
        assert_eq!(sanitize(".gitignore"), ".gitignore");
        assert_eq!(sanitize("con.txt"), "_con.txt");
        assert_eq!(sanitize("LPT1"), "_LPT1");
        assert_eq!(sanitize("COM0.log"), "COM0.log");
        assert_eq!(sanitize("console.txt"), "console.txt");
        assert_eq!(sanitize("photo\u{202E}gpj.exe"), "photogpj.exe");
        let long = format!("{}.jpeg", "x".repeat(300));
        let cut = sanitize(&long);
        assert_eq!(cut.chars().count(), MAX_NAME);
        assert!(cut.ends_with("x.jpeg"));
    }

    #[test]
    fn names_are_numbered_when_taken() {
        let dir = Path::new(r"C:\Shelf");
        let taken = [r"C:\Shelf\photo.jpg", r"C:\Shelf\photo (2).jpg", r"C:\Shelf\My.Folder"];
        let is_taken = |p: &Path| taken.iter().any(|t| same_path(Path::new(t), p));
        assert_eq!(unique(dir, "new.txt", false, is_taken), dir.join("new.txt"));
        assert_eq!(unique(dir, "PHOTO.JPG", false, is_taken), dir.join("PHOTO (3).JPG"));
        assert_eq!(unique(dir, "My.Folder", true, is_taken), dir.join("My.Folder (2)"));
    }

    #[test]
    fn virtual_files_land_inside_the_shelf() {
        let dir = Path::new(r"C:\Shelf");
        let e = |name: &str, folder| Entry { name: name.into(), folder, size: None };
        let entries = [
            e("photo.jpg", false),
            e("photo.jpg", false),
            e("Album", true),
            e("Album\\a.png", false),
            e("album/b.png", false),
            e("..\\..\\evil.exe", false),
        ];
        let taken = |p: &Path| same_path(p, Path::new(r"C:\Shelf\photo.jpg"));
        let got = plan(&entries, dir, taken);
        let want = [
            (r"C:\Shelf\photo (2).jpg", r"C:\Shelf\photo (2).jpg"),
            (r"C:\Shelf\photo (3).jpg", r"C:\Shelf\photo (3).jpg"),
            (r"C:\Shelf\Album", r"C:\Shelf\Album"),
            (r"C:\Shelf\Album\a.png", r"C:\Shelf\Album"),
            (r"C:\Shelf\Album\b.png", r"C:\Shelf\Album"),
            (r"C:\Shelf\Untitled\Untitled\evil.exe", r"C:\Shelf\Untitled"),
        ];
        assert_eq!(got.len(), want.len());
        for ((path, top), (wp, wt)) in got.iter().zip(want) {
            assert_eq!((path.as_path(), top.as_path()), (Path::new(wp), Path::new(wt)));
            assert!(is_inside(path, dir));
        }
    }

    fn descriptor(name: &str, flags: u32, attrs: u32, size: u64) -> FILEDESCRIPTORW {
        let mut d = FILEDESCRIPTORW::default();
        let mut buf = [0u16; 260];
        for (slot, c) in buf.iter_mut().zip(name.encode_utf16()) {
            *slot = c;
        }
        d.dwFlags = flags;
        d.dwFileAttributes = attrs;
        d.nFileSizeHigh = (size >> 32) as u32;
        d.nFileSizeLow = size as u32;
        d.cFileName = buf;
        d
    }

    #[test]
    fn group_descriptors_parse() {
        let all = (FD_ATTRIBUTES.0 | FD_FILESIZE.0) as u32;
        let items =
            [descriptor("Mail.msg", all, 0x80, 5 << 32 | 7), descriptor("Folder", FD_ATTRIBUTES.0 as u32, FILE_ATTRIBUTE_DIRECTORY, 0)];
        let mut bytes = 2u32.to_le_bytes().to_vec();
        for d in &items {
            let raw = unsafe { std::slice::from_raw_parts(d as *const FILEDESCRIPTORW as *const u8, size_of::<FILEDESCRIPTORW>()) };
            bytes.extend_from_slice(raw);
        }
        let got = parse_group(&bytes);
        assert_eq!(
            got,
            [
                Entry { name: "Mail.msg".into(), folder: false, size: Some(5 << 32 | 7) },
                Entry { name: "Folder".into(), folder: true, size: None },
            ]
        );
        // A short block yields only the entries it really holds.
        assert_eq!(parse_group(&bytes[..bytes.len() - 1]).len(), 1);
        assert!(parse_group(&[1, 0]).is_empty());
    }

    #[test]
    fn links_become_shortcuts() {
        assert_eq!(url_file("https://example.com/a?b=c\r\nignored"), "[InternetShortcut]\r\nURL=https://example.com/a?b=c\r\n");
        assert_eq!(link_name("https://www.github.com/mehdiacho/brim"), "github.com.url");
        assert_eq!(link_name("http://user:pw@host.example:8080/x#y"), "host.example.url");
        assert_eq!(link_name("mailto:me@example.com"), "Link.url");
        assert_eq!(link_name("file:///C:/x"), "Link.url");
        assert!(looks_like_url("  https://example.com/x  "));
        assert!(looks_like_url("HTTP://a.b"));
        assert!(!looks_like_url("https://"));
        assert!(!looks_like_url("see https://example.com"));
        assert!(!looks_like_url("ftp://example.com"));
        assert_eq!(note_name(20261023, 14 * 60 + 5), "Note 2026-10-23 1405.txt");
    }

    #[test]
    fn list_round_trips() {
        let items: Vec<PathBuf> =
            [r"C:\Users\me\Desktop\a b.txt", r"D:\x=y\folder", r"\\server\share\file.doc", r"c:\users\ME\desktop\A B.TXT"]
                .iter()
                .map(PathBuf::from)
                .collect();
        let text = serialize(&items);
        // Split the way `load_pairs` does: at the first '=', trimmed.
        let pairs = text.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
        assert_eq!(parse(pairs), items[..3]);
    }

    #[test]
    fn alpha_is_premultiplied_once() {
        let mut straight = vec![200, 100, 50, 128, 0, 0, 0, 0];
        premultiply(&mut straight);
        assert_eq!(straight, [100, 50, 25, 128, 0, 0, 0, 0]);
        let mut already = vec![64, 32, 16, 128, 255, 255, 255, 255];
        premultiply(&mut already);
        assert_eq!(already, [64, 32, 16, 128, 255, 255, 255, 255]);
        let mut opaque = vec![10, 20, 30, 0, 40, 50, 60, 0];
        premultiply(&mut opaque);
        assert_eq!(opaque, [10, 20, 30, 255, 40, 50, 60, 255]);
    }

    #[test]
    fn verbatim_prefix_is_dropped_from_drive_paths() {
        assert_eq!(plain(Path::new(r"\\?\C:\Users\me\Temp")), Path::new(r"C:\Users\me\Temp"));
        assert_eq!(plain(Path::new(r"\\?\UNC\server\share")), Path::new(r"\\?\UNC\server\share"));
        assert_eq!(plain(Path::new(r"C:\x")), Path::new(r"C:\x"));
        assert!(is_inside(Path::new(r"C:\Users\me\Temp\7z1\a.txt"), &plain(Path::new(r"\\?\C:\Users\me\Temp"))));
    }

    #[test]
    fn only_shelf_files_count_as_ours() {
        let dir = Path::new(r"C:\Users\me\AppData\Local\Brim\Shelf");
        assert!(is_inside(Path::new(r"C:\Users\me\AppData\Local\Brim\Shelf\note.txt"), dir));
        assert!(is_inside(Path::new(r"c:\users\ME\appdata\local\brim\shelf\Album\a.png"), dir));
        assert!(!is_inside(dir, dir));
        assert!(!is_inside(Path::new(r"C:\Users\me\AppData\Local\Brim\Shelfish\x.txt"), dir));
        assert!(!is_inside(Path::new(r"C:\Users\me\AppData\Local\Brim\Shelf\..\shelf.txt"), dir));
        assert!(!is_inside(Path::new(r"C:\Users\me\Desktop\x.txt"), dir));
    }

    #[test]
    fn drops_never_move_real_files() {
        let (copy, mv, link) = (DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_LINK);
        assert_eq!(choose(copy | mv | link, Some(Offer::Files)), copy);
        assert_eq!(choose(link, Some(Offer::Files)), link);
        assert_eq!(choose(mv, Some(Offer::Files)), DROPEFFECT_NONE);
        assert_eq!(choose(mv, Some(Offer::Virtual)), mv);
        assert_eq!(choose(copy, None), DROPEFFECT_NONE);
    }

    #[test]
    fn shelf_dedupes_and_keeps_scroll_in_range() {
        let mut s = Shelf::new();
        for i in 0..8 {
            assert!(s.push(PathBuf::from(format!(r"C:\f\{i}.txt")), false));
        }
        assert!(!s.push(PathBuf::from(r"c:\F\3.TXT"), false));
        assert_eq!(s.items.len(), 8);
        s.scroll_to(usize::MAX);
        assert_eq!(s.scroll, 2);
        s.remove(0);
        s.remove(0);
        assert_eq!(s.scroll, 0);
        assert_eq!(s.tiles.len(), 6);
        let link = Tile::new(Path::new(r"C:\f\GitHub.url"), false);
        assert_eq!((link.kind, link.name.as_str()), (Kind::Link, "GitHub"));
    }
}
