//! What Brim can find out about the apps that send notifications, beyond what the listener says.
//!
//! - **Activators on shortcuts.** Older (Win32) apps don't register their toast activator under
//!   `AppUserModelId` in the registry; they put it on their Start menu shortcut, as the
//!   `System.AppUserModel.ToastActivatorCLSID` property next to `System.AppUserModel.ID`. Brim reads
//!   those from the shortcuts in both Start menu folders, the same place Windows looks.
//! - **Icons.** An app with no logo of its own and no registered `IconUri` still has an entry in
//!   the Apps folder (`shell:AppsFolder\<AUMID>`), drawn from its shortcut or exe. Brim asks the
//!   shell for that entry's icon.
//!
//! Both are called on the notifications thread, which has COM.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{PROPERTYKEY, SIZE};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDIBits, GetObjectW, HGDIOBJ};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToGUID, PropVariantToStringAlloc};
use windows::Win32::UI::Shell::PropertiesSystem::{GPS_DEFAULT, IPropertyStore, SHGetPropertyStoreFromParsingName};
use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY};
use windows::core::{GUID, HSTRING};

/// `System.AppUserModel.*` properties live under this format id.
const AUMID_FMT: GUID = GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3);
const PKEY_AUMID: PROPERTYKEY = PROPERTYKEY { fmtid: AUMID_FMT, pid: 5 };
const PKEY_TOAST_ACTIVATOR: PROPERTYKEY = PROPERTYKEY { fmtid: AUMID_FMT, pid: 26 };
/// A miss reads the shortcuts again, but no more often than this.
const RESCAN: Duration = Duration::from_secs(60);
/// Folders deeper than this under Programs aren't searched (nobody nests shortcuts that far).
const DEPTH: usize = 4;

/// Toast activators from Start menu shortcuts, by lower-case AUMID, and when they were read.
static LINKS: Mutex<Option<(Instant, HashMap<String, GUID>)>> = Mutex::new(None);

/// The toast activator on this app's Start menu shortcut, if it has one.
pub fn shortcut_activator(aumid: &str) -> Option<GUID> {
    let key = aumid.to_lowercase();
    let mut links = LINKS.lock().unwrap();
    let stale = links.as_ref().is_none_or(|(at, _)| at.elapsed() >= RESCAN);
    if let Some((_, map)) = links.as_ref()
        && (map.contains_key(&key) || !stale)
    {
        return map.get(&key).copied();
    }
    let map = scan();
    let found = map.get(&key).copied();
    *links = Some((Instant::now(), map));
    found
}

/// Every shortcut in the user's and the machine's Start menu that carries both an AUMID and a
/// toast activator.
fn scan() -> HashMap<String, GUID> {
    let mut map = HashMap::new();
    for base in [std::env::var_os("APPDATA"), std::env::var_os("ProgramData")].into_iter().flatten() {
        let dir = PathBuf::from(base).join("Microsoft\\Windows\\Start Menu\\Programs");
        walk(&dir, DEPTH, &mut |path| {
            if let Some((aumid, clsid)) = link_activator(path) {
                map.entry(aumid.to_lowercase()).or_insert(clsid);
            }
        });
    }
    map
}

fn walk(dir: &Path, depth: usize, f: &mut impl FnMut(&Path)) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() && depth > 0 => walk(&path, depth - 1, f),
            Ok(t) if t.is_file() && path.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) => f(&path),
            _ => {}
        }
    }
}

/// A shortcut's AUMID and toast activator, when it has both.
fn link_activator(path: &Path) -> Option<(String, GUID)> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreFromParsingName(&HSTRING::from(path.as_os_str()), None, GPS_DEFAULT).ok()?;
        let mut v = store.GetValue(&PKEY_TOAST_ACTIVATOR).ok()?;
        let clsid = PropVariantToGUID(&v).ok();
        let _ = PropVariantClear(&mut v);
        let clsid = clsid.filter(|g| *g != GUID::zeroed())?;
        let mut v = store.GetValue(&PKEY_AUMID).ok()?;
        let aumid = PropVariantToStringAlloc(&v).ok().map(|p| {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            s
        });
        let _ = PropVariantClear(&mut v);
        aumid.filter(|a| !a.is_empty()).map(|a| (a, clsid))
    }
}

/// The app's icon from the Apps folder, premultiplied BGRA, `px` square.
pub fn icon(aumid: &str, px: u32) -> Option<Vec<u8>> {
    shell_icon(&format!("shell:AppsFolder\\{aumid}"), px)
}

/// The shell's icon for a path or a `shell:` name, premultiplied BGRA, `px` square.
pub fn shell_icon(name: &str, px: u32) -> Option<Vec<u8>> {
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(name), None).ok()?;
        let bmp = item.GetImage(SIZE { cx: px as i32, cy: px as i32 }, SIIGBF_ICONONLY).ok()?;
        let pixels = bitmap_pixels(HGDIOBJ(bmp.0), px);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        pixels
    }
}

/// A 32-bit bitmap's pixels, top row first, scaled to `px` square and premultiplied.
unsafe fn bitmap_pixels(bmp: HGDIOBJ, px: u32) -> Option<Vec<u8>> {
    unsafe {
        let mut info = BITMAP::default();
        if GetObjectW(bmp, size_of::<BITMAP>() as i32, Some(&mut info as *mut BITMAP as _)) == 0 || info.bmWidth <= 0 || info.bmHeight == 0 {
            return None;
        }
        let (w, h) = (info.bmWidth as usize, info.bmHeight.unsigned_abs() as usize);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                // Negative: top row first.
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut src = vec![0u8; w * h * 4];
        let dc = CreateCompatibleDC(None);
        let rows = GetDIBits(dc, windows::Win32::Graphics::Gdi::HBITMAP(bmp.0), 0, h as u32, Some(src.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        if rows == 0 {
            return None;
        }
        Some(square(&src, w, h, px))
    }
}

/// `src` (BGRA, `w` by `h`) sampled to `px` square and premultiplied. The shell hands out some
/// icons premultiplied and some not; a colour brighter than its alpha means not.
fn square(src: &[u8], w: usize, h: usize, px: u32) -> Vec<u8> {
    let px = px as usize;
    let straight = src.chunks_exact(4).any(|p| p[0].max(p[1]).max(p[2]) > p[3]);
    // An icon with no alpha at all is opaque.
    let opaque = src.chunks_exact(4).all(|p| p[3] == 0);
    let mut out = vec![0u8; px * px * 4];
    for y in 0..px {
        for x in 0..px {
            let s = ((y * h / px) * w + x * w / px) * 4;
            let d = (y * px + x) * 4;
            let mut p = [src[s], src[s + 1], src[s + 2], src[s + 3]];
            if opaque {
                p[3] = 255;
            } else if straight {
                let a = p[3] as u32;
                for c in &mut p[..3] {
                    *c = (*c as u32 * a / 255) as u8;
                }
            }
            out[d..d + 4].copy_from_slice(&p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_come_out_premultiplied_and_square() {
        // 2x1: half-transparent white (straight alpha), then clear.
        let src = [255, 255, 255, 128, 0, 0, 0, 0];
        let out = square(&src, 2, 1, 2);
        assert_eq!(&out[..8], &[128, 128, 128, 128, 0, 0, 0, 0]);
        assert_eq!(out.len(), 16);
        // Already premultiplied: left as it is.
        let src = [64, 64, 64, 128];
        assert_eq!(square(&src, 1, 1, 1), vec![64, 64, 64, 128]);
        // No alpha anywhere: opaque.
        assert_eq!(square(&[10, 20, 30, 0], 1, 1, 1), vec![10, 20, 30, 255]);
    }
}
