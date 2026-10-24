//! Downloadable mascot packs.
//!
//! A manifest (`index.json`) next to the packs lists every mascot; each pack is one small SVG. A
//! worker thread fetches the manifest when the tray menu opens and downloads the pack the user
//! picks, checking its size and SHA-256 and refusing anything that isn't plain drawing before it
//! lands in `%LOCALAPPDATA%\Brim\mascots`. Only the chosen pack is kept there. The UI thread is
//! told through `WM_MASCOT`.
//!
//! `BRIM_MASCOTS_URL` points the client at another folder (an `http(s)://` URL or a `file:///`
//! directory) for testing.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};

use windows::Data::Json::JsonObject;
use windows::Foundation::Uri;
use windows::Storage::Streams::DataReader;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{HSTRING, h};

use crate::app::WM_MASCOT;
use crate::util::{self, log, post_with};

pub const BASE: &str = "https://mehdiacho.tech/brim/mascots/";
/// Packs are tiny drawings; anything bigger is refused unread.
pub const MAX_BYTES: usize = 64 * 1024;
const MAX_MANIFEST: usize = 256 * 1024;
const INDEX: &str = "index.json";

/// `WM_MASCOT` wParam values.
pub const MANIFEST: usize = 0;
pub const READY: usize = 1;
pub const FAILED: usize = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub style: String,
    pub version: u32,
    pub file: String,
    pub bytes: usize,
    pub sha256: String,
}

/// The latest manifest (cached copy until a fetch succeeds).
static ENTRIES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
/// Id of the pack being downloaded, for the menu.
static PENDING: Mutex<Option<String>> = Mutex::new(None);

pub fn entries() -> Vec<Entry> {
    ENTRIES.lock().unwrap().clone()
}

pub fn find(id: &str) -> Option<Entry> {
    ENTRIES.lock().unwrap().iter().find(|e| e.id == id).cloned()
}

pub fn pending() -> Option<String> {
    PENDING.lock().unwrap().clone()
}

pub enum Req {
    /// Refresh the manifest.
    Manifest,
    /// Download (if needed) and keep only this pack.
    Get(String),
    /// Mascot turned off: remove every pack.
    Clear,
}

pub fn spawn() -> Sender<Req> {
    if let Ok(text) = std::fs::read_to_string(dir().join(INDEX)) {
        match parse_manifest(&text) {
            Ok(list) => *ENTRIES.lock().unwrap() = list,
            Err(e) => log(format!("mascot: cached manifest unusable: {e}")),
        }
    }
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new().name("mascots".into()).spawn(move || {
        util::log_thread("mascots");
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        while let Ok(req) = rx.recv() {
            match req {
                Req::Manifest => {
                    if refresh().is_ok() {
                        post_with(WM_MASCOT, MANIFEST);
                    }
                }
                Req::Get(id) => {
                    let ok = get(&id);
                    let mut p = PENDING.lock().unwrap();
                    if p.as_deref() == Some(id.as_str()) {
                        *p = None;
                    }
                    drop(p);
                    post_with(WM_MASCOT, if ok { READY } else { FAILED });
                }
                Req::Clear => prune(None),
            }
        }
    });
    tx
}

/// Mark `id` as downloading before sending `Req::Get`, so the menu shows it at once.
pub fn set_pending(id: &str) {
    *PENDING.lock().unwrap() = Some(id.to_string());
}

/// `%LOCALAPPDATA%\Brim\mascots`, created on first use.
pub fn dir() -> PathBuf {
    let dir = util::data_dir().join("mascots");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn base() -> String {
    let mut b = std::env::var("BRIM_MASCOTS_URL").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| BASE.to_string());
    if !b.ends_with('/') {
        b.push('/');
    }
    b
}

fn refresh() -> Result<(), String> {
    let url = format!("{}{INDEX}", base());
    let bytes = fetch(&url, MAX_MANIFEST).inspect_err(|e| log(format!("mascot: manifest fetch failed: {e}")))?;
    let text = String::from_utf8(bytes).map_err(|_| "manifest is not UTF-8".to_string())?;
    let list = parse_manifest(&text).inspect_err(|e| log(format!("mascot: bad manifest: {e}")))?;
    util::save_text("mascots\\index.json", &text);
    *ENTRIES.lock().unwrap() = list;
    Ok(())
}

/// Make sure the pack for `id` is on disk and verified, then remove every other pack.
fn get(id: &str) -> bool {
    if find(id).is_none() && refresh().is_err() {
        return false;
    }
    let Some(e) = find(id) else {
        log(format!("mascot: {id} is not in the manifest"));
        return false;
    };
    if load_local(&e).is_some() {
        prune(Some(&e.file));
        return true;
    }
    let result = fetch(&format!("{}{}", base(), e.file), MAX_BYTES).and_then(|b| verify(&b, &e).map(|()| b).map_err(str::to_string));
    match result {
        Ok(bytes) => {
            let path = dir().join(&e.file);
            let tmp = path.with_extension("tmp");
            if let Err(err) = std::fs::write(&tmp, &bytes).and_then(|()| std::fs::rename(&tmp, &path)) {
                log(format!("mascot: saving {} failed: {err}", e.file));
                return false;
            }
            log(format!("mascot: {} downloaded ({} bytes)", e.file, bytes.len()));
            prune(Some(&e.file));
            true
        }
        Err(err) => {
            log(format!("mascot: {} download failed: {err}", e.file));
            false
        }
    }
}

/// Delete every pack except `keep` (the manifest stays).
fn prune(keep: Option<&str>) {
    let Ok(rd) = std::fs::read_dir(dir()) else { return };
    for f in rd.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if name != INDEX && Some(name.as_str()) != keep {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// The pack's bytes if it is on disk and still matches its manifest entry.
pub fn load_local(e: &Entry) -> Option<Vec<u8>> {
    let bytes = std::fs::read(dir().join(&e.file)).ok()?;
    verify(&bytes, e).ok()?;
    Some(bytes)
}

/// Size, checksum and content checks for a downloaded pack.
pub fn verify(bytes: &[u8], e: &Entry) -> Result<(), &'static str> {
    if bytes.len() != e.bytes {
        return Err("size does not match the manifest");
    }
    match crate::update::sha256(bytes) {
        Ok(s) if s == e.sha256 => {}
        Ok(_) => return Err("checksum mismatch"),
        Err(_) => return Err("checksum failed"),
    }
    sanitize(bytes)
}

/// Pack text is untrusted: keep it to plain, self-contained drawing.
pub fn sanitize(bytes: &[u8]) -> Result<(), &'static str> {
    if bytes.len() > MAX_BYTES {
        return Err("larger than 64 KB");
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "not UTF-8")?;
    let lower = text.to_ascii_lowercase();
    for (needle, why) in [
        ("<script", "contains a script"),
        ("<image", "references an image"),
        ("<style", "contains CSS"),
        ("<foreignobject", "contains foreign content"),
        ("<!doctype", "has a DTD"),
        ("<!entity", "declares entities"),
    ] {
        if lower.contains(needle) {
            return Err(why);
        }
    }
    // Any href (plain or xlink:) must point inside the document.
    let mut rest = lower.as_str();
    while let Some(i) = rest.find("href") {
        rest = &rest[i + 4..];
        let after = rest.trim_start();
        let Some(after) = after.strip_prefix('=') else { continue };
        let value = after.trim_start().trim_start_matches(['"', '\'']).trim_start();
        if !value.starts_with('#') {
            return Err("links outside the document");
        }
    }
    // Paint servers too: url(#id) only.
    let mut rest = lower.as_str();
    while let Some(i) = rest.find("url(") {
        rest = &rest[i + 4..];
        if !rest.trim_start().trim_start_matches(['"', '\'']).starts_with('#') {
            return Err("links outside the document");
        }
    }
    Ok(())
}

fn safe_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 40 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// A bare file name ending in `.svg`, so a manifest can't write outside the mascots folder.
fn safe_file(s: &str) -> bool {
    s.len() <= 64
        && s.ends_with(".svg")
        && !s.starts_with('.')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
        && !s.contains("..")
}

/// Parse `index.json`. Entries that don't meet the contract are skipped; a wrong format version
/// or unparsable text is an error.
pub fn parse_manifest(text: &str) -> Result<Vec<Entry>, String> {
    let root = JsonObject::Parse(&HSTRING::from(text)).map_err(|e| format!("not JSON: {e}"))?;
    let v = root.GetNamedNumber(h!("v")).map_err(|_| "no format version".to_string())?;
    if v != 1.0 {
        return Err(format!("unsupported format version {v}"));
    }
    let list = root.GetNamedArray(h!("mascots")).map_err(|_| "no mascots list".to_string())?;
    let mut out: Vec<Entry> = Vec::new();
    for i in 0..list.Size().unwrap_or(0) {
        let Ok(o) = list.GetObjectAt(i) else { continue };
        let s = |k: &HSTRING| o.GetNamedString(k).map(|v| v.to_string_lossy()).unwrap_or_default();
        let n = |k: &HSTRING| o.GetNamedNumber(k).unwrap_or(-1.0);
        let (version, bytes) = (n(h!("version")), n(h!("bytes")));
        let e = Entry {
            id: s(h!("id")),
            name: s(h!("name")).chars().filter(|c| !c.is_control()).take(32).collect(),
            style: s(h!("style")).chars().filter(|c| !c.is_control()).take(32).collect(),
            version: version as u32,
            file: s(h!("file")),
            bytes: bytes as usize,
            sha256: s(h!("sha256")).to_ascii_lowercase(),
        };
        let ok = safe_id(&e.id)
            && !e.name.trim().is_empty()
            && safe_file(&e.file)
            && version >= 0.0
            && version.fract() == 0.0
            && bytes > 0.0
            && bytes.fract() == 0.0
            && e.bytes <= MAX_BYTES
            && e.sha256.len() == 64
            && e.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            && !out.iter().any(|x| x.id == e.id);
        if ok {
            out.push(e);
        } else {
            log(format!("mascot: skipping manifest entry {i}"));
        }
    }
    Ok(out)
}

/// `file:///C:/dir/x` → `C:\dir\x`, undoing percent escapes.
fn file_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file:///").or_else(|| url.strip_prefix("file://"))?;
    let raw = rest.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            let hex = std::str::from_utf8(&raw[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(raw[i]);
            i += 1;
        }
    }
    Some(PathBuf::from(String::from_utf8(out).ok()?.replace('/', "\\")))
}

/// Bytes at `url` (http, https or file), refusing anything over `cap`.
fn fetch(url: &str, cap: usize) -> Result<Vec<u8>, String> {
    if url.starts_with("file:") {
        let path = file_path(url).ok_or("bad file URL")?;
        let len = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
        if len as usize > cap {
            return Err("too large".into());
        }
        return std::fs::read(&path).map_err(|e| e.to_string());
    }
    let go = || -> windows::core::Result<Vec<u8>> {
        let buf = crate::update::client()?.GetBufferAsync(&Uri::CreateUri(&HSTRING::from(url))?)?.join()?;
        let len = buf.Length()? as usize;
        if len > cap {
            return Err(windows::core::Error::new(windows::Win32::Foundation::E_FAIL, "too large"));
        }
        let mut bytes = vec![0u8; len];
        DataReader::FromBuffer(&buf)?.ReadBytes(&mut bytes)?;
        Ok(bytes)
    };
    go().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn manifest(entries: &str) -> String {
        format!(r#"{{ "v": 1, "mascots": [ {entries} ] }}"#)
    }

    #[test]
    fn parses_manifest() {
        let text = manifest(&format!(
            r#"{{ "id": "dot", "name": "Dot", "style": "Minimal", "version": 1, "file": "dot-1.svg", "bytes": 812, "sha256": "{}" }}"#,
            SHA.to_uppercase()
        ));
        let list = parse_manifest(&text).unwrap();
        assert_eq!(
            list,
            vec![Entry {
                id: "dot".into(),
                name: "Dot".into(),
                style: "Minimal".into(),
                version: 1,
                file: "dot-1.svg".into(),
                bytes: 812,
                sha256: SHA.into(),
            }]
        );
    }

    #[test]
    fn skips_unsafe_entries() {
        let entry = |id: &str, file: &str, bytes: u32, sha: &str| {
            format!(r#"{{ "id": "{id}", "name": "X", "style": "", "version": 1, "file": "{file}", "bytes": {bytes}, "sha256": "{sha}" }}"#)
        };
        let text = manifest(
            &[
                entry("ok", "ok-1.svg", 10, SHA),
                entry("up", "..\\\\evil.svg", 10, SHA),
                entry("slash", "a/b.svg", 10, SHA),
                entry("exe", "x.exe", 10, SHA),
                entry("big", "big.svg", 70_000, SHA),
                entry("short", "s.svg", 10, "abc"),
                entry("Bad Id", "b.svg", 10, SHA),
                entry("ok", "dup.svg", 10, SHA),
            ]
            .join(","),
        );
        let list = parse_manifest(&text).unwrap();
        assert_eq!(list.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["ok"]);
    }

    #[test]
    fn rejects_bad_manifests() {
        assert!(parse_manifest("not json").is_err());
        assert!(parse_manifest(r#"{ "v": 2, "mascots": [] }"#).is_err());
        assert!(parse_manifest(r#"{ "mascots": [] }"#).is_err());
        assert!(parse_manifest(r#"{ "v": 1 }"#).is_err());
        assert_eq!(parse_manifest(r#"{ "v": 1, "mascots": [] }"#).unwrap(), vec![]);
    }

    #[test]
    fn sanitizer_refuses_active_or_external_content() {
        let ok = r##"<svg viewBox="0 0 124 22"><defs><linearGradient id="g"/></defs><g id="idle"><use href="#g"/><rect fill="url(#g)"/></g></svg>"##;
        assert_eq!(sanitize(ok.as_bytes()), Ok(()));
        for bad in [
            r#"<svg><script>alert(1)</script></svg>"#,
            r#"<svg><SCRIPT/></svg>"#,
            r#"<svg><image href="x.png"/></svg>"#,
            r#"<svg><style>g{}</style></svg>"#,
            r#"<svg><foreignObject/></svg>"#,
            r#"<svg><use href="http://x/y#z"/></svg>"#,
            r#"<svg><use xlink:href = 'other.svg#a'/></svg>"#,
            r#"<svg><rect fill="url(http://x/p)"/></svg>"#,
            r#"<!DOCTYPE svg [<!ENTITY a "b">]><svg/>"#,
        ] {
            assert!(sanitize(bad.as_bytes()).is_err(), "{bad}");
        }
        assert!(sanitize(&vec![b' '; MAX_BYTES + 1]).is_err());
        assert!(sanitize(&[0xff, 0xfe]).is_err());
    }

    #[test]
    fn verify_checks_size_and_sha() {
        let body = b"<svg/>";
        let sha = crate::update::sha256(body).unwrap();
        let e = Entry {
            id: "t".into(),
            name: "T".into(),
            style: String::new(),
            version: 1,
            file: "t.svg".into(),
            bytes: body.len(),
            sha256: sha.clone(),
        };
        assert_eq!(verify(body, &e), Ok(()));
        assert!(verify(b"<svg />", &Entry { bytes: 7, ..e.clone() }).is_err());
        assert!(verify(body, &Entry { bytes: 5, ..e.clone() }).is_err());
        assert_eq!(crate::update::sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn fixture_pack_matches_its_manifest() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join("mascots");
        let list = parse_manifest(&std::fs::read_to_string(dir.join("index.json")).unwrap()).unwrap();
        let dot = list.iter().find(|e| e.id == "dot").expect("dot in fixture manifest");
        let bytes = std::fs::read(dir.join(&dot.file)).unwrap();
        assert_eq!(verify(&bytes, dot), Ok(()));
    }

    #[test]
    fn file_urls() {
        assert_eq!(file_path("file:///X:/Projects/a%20b/"), Some(PathBuf::from("X:\\Projects\\a b\\")));
        assert_eq!(file_path("https://x"), None);
    }
}
