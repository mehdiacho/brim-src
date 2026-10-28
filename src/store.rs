//! The add-on catalogue and installing from it. Each release carries `addons.json`, which lists
//! every add-on with its version, cost, download and SHA-256. "Add" downloads one into its folder,
//! and it's kept only if `trust::check` passes: the hash, and Brim's own signature.
//!
//! Every later start checks the installed file again (`open_verified`), so a file swapped on disk
//! after installing doesn't run either.

use std::path::{Path, PathBuf};

use brim_addon::{Value, obj, parse};

use crate::trust::{self, Held, Refusal};
use crate::util::data_dir;

pub const FEED: &str = "https://github.com/mehdiacho/brim/releases/latest/download/addons.json";
/// `BRIM_ADDONS_FEED` points Brim at a test catalogue, which may then be a file:// or loopback URL.
const FEED_VAR: &str = "BRIM_ADDONS_FEED";
const MAX_CATALOGUE: usize = 256 * 1024;
const MAX_ADDON: usize = 64 * 1024 * 1024;
/// The installed add-on's record, next to its exe.
const RECORD: &str = "installed.json";
/// The highest version of each add-on ever installed here, so an old catalogue can't bring back
/// an older (perhaps flawed) build. Kept outside the add-ons' own folders, so removing one keeps it.
const FLOOR: &str = "versions.txt";

/// An add-on as the catalogue lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Listing {
    pub id: String,
    pub name: String,
    pub version: String,
    pub icon: String,
    pub cost: String,
    pub url: String,
    pub sha256: String,
    /// Download size, bytes.
    pub size: u64,
    /// The oldest Brim it works with.
    pub min_brim: String,
}

/// What Brim recorded when it installed a download.
#[derive(Clone, Debug, PartialEq)]
pub struct Installed {
    pub id: String,
    pub name: String,
    pub version: String,
    pub icon: String,
    pub cost: String,
    pub sha256: String,
}

/// Ids are folder and file names, so they're kept to lower-case letters, digits and dashes.
pub fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    (1..=32).contains(&b.len()) && b[0].is_ascii_alphanumeric() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// The exe an add-on is installed as. Never taken from the download's URL.
pub fn exe_name(id: &str) -> String {
    format!("brim-{id}.exe")
}

fn valid_version(v: &str) -> bool {
    !v.is_empty() && v.len() <= 16 && v.split('.').all(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|c| c.is_ascii_digit()))
}

fn valid_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// Testing with a catalogue of one's own (`BRIM_ADDONS_FEED`).
fn testing() -> bool {
    std::env::var_os(FEED_VAR).is_some()
}

pub fn feed() -> String {
    std::env::var(FEED_VAR).unwrap_or_else(|_| FEED.to_string())
}

/// Where Brim may fetch from: HTTPS anywhere; and, only when testing, plain HTTP on this PC or a
/// local file. The signature is what makes a download trustworthy, but this keeps the catalogue
/// from being swapped on the wire too.
pub fn allowed_url(url: &str, testing: bool) -> bool {
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return true;
    }
    if !testing {
        return false;
    }
    if lower.starts_with("file:///") {
        return true;
    }
    let Some(rest) = lower.strip_prefix("http://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let name = if host.starts_with('[') { host.split(']').next().map(|h| format!("{h}]")).unwrap_or_default() } else { host.split(':').next().unwrap_or("").to_string() };
    matches!(name.as_str(), "127.0.0.1" | "localhost" | "[::1]")
}

/// A local file:// URL's path.
fn file_path(url: &str) -> Option<PathBuf> {
    let rest = url.get(..8).filter(|p| p.eq_ignore_ascii_case("file:///")).map(|_| &url[8..])?;
    let mut bytes = rest.bytes();
    let mut raw = Vec::new();
    while let Some(c) = bytes.next() {
        if c == b'%' {
            let hex: String = bytes.by_ref().take(2).map(char::from).collect();
            raw.push(u8::from_str_radix(&hex, 16).ok()?);
        } else {
            raw.push(c);
        }
    }
    Some(PathBuf::from(String::from_utf8(raw).ok()?.replace('/', "\\")))
}

fn fetch(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    if !allowed_url(url, testing()) {
        return Err("Not an HTTPS address".into());
    }
    if let Some(path) = file_path(url) {
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        return if bytes.len() > limit { Err("Too big".into()) } else { Ok(bytes) };
    }
    crate::feeds::get_bytes(url, limit)
}

/// Reads a catalogue, keeping the entries that make sense and dropping the rest.
pub fn parse_catalogue(text: &str, testing: bool) -> Option<Vec<Listing>> {
    let v = parse(text.trim_start_matches('\u{feff}'))?;
    let mut out: Vec<Listing> = Vec::new();
    for a in v.list("addons") {
        let s = |k| a.str(k).unwrap_or("").to_string();
        let l = Listing {
            id: s("id"),
            name: short(&s("name"), 32),
            version: s("version"),
            icon: short(&s("icon"), 2),
            cost: short(&s("cost"), 100),
            url: s("url"),
            sha256: s("sha256").to_ascii_lowercase(),
            size: a.int("size").map_or(0, |n| n.max(0) as u64),
            min_brim: a.str("min_brim").unwrap_or("0").to_string(),
        };
        let sound = valid_id(&l.id) && !l.name.is_empty() && valid_version(&l.version) && valid_version(&l.min_brim) && valid_sha(&l.sha256) && allowed_url(&l.url, testing);
        if sound && !out.iter().any(|o| o.id == l.id) {
            out.push(l);
        }
    }
    Some(out)
}

/// Fetches the catalogue. Blocking; run it on a thread of its own.
pub fn catalogue() -> Result<Vec<Listing>, String> {
    let body = fetch(&feed(), MAX_CATALOGUE)?;
    parse_catalogue(&String::from_utf8_lossy(&body), testing()).ok_or_else(|| "The catalogue didn't make sense".into())
}

fn short(s: &str, n: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(n).collect()
}

pub fn addons_root() -> PathBuf {
    data_dir().join("addons")
}

fn record_json(r: &Installed) -> String {
    obj(&[
        ("id", r.id.as_str().into()),
        ("name", r.name.as_str().into()),
        ("version", r.version.as_str().into()),
        ("icon", r.icon.as_str().into()),
        ("cost", r.cost.as_str().into()),
        ("sha256", r.sha256.as_str().into()),
    ])
    .to_json()
}

/// The record of a download installed in `dir`, if there is one and it's sound.
pub fn installed(dir: &Path) -> Option<Installed> {
    let v: Value = parse(&std::fs::read_to_string(dir.join(RECORD)).ok()?)?;
    let s = |k| v.str(k).unwrap_or("").to_string();
    let r = Installed { id: s("id"), name: s("name"), version: s("version"), icon: s("icon"), cost: s("cost"), sha256: s("sha256") };
    (valid_id(&r.id) && valid_sha(&r.sha256) && valid_version(&r.version)).then_some(r)
}

/// Every installed download, for add-ons this Brim doesn't list itself.
pub fn all_installed() -> Vec<Installed> {
    let Ok(dir) = std::fs::read_dir(addons_root()) else { return Vec::new() };
    // A record only counts in the folder named after its own id.
    dir.flatten().filter_map(|e| installed(&e.path()).filter(|r| e.file_name() == r.id.as_str())).collect()
}

fn floor(root: &Path, id: &str) -> Option<String> {
    let text = std::fs::read_to_string(root.join(FLOOR)).ok()?;
    text.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == id).map(|(_, v)| v.trim().to_string()))
}

fn raise_floor(root: &Path, id: &str, version: &str) {
    let text = std::fs::read_to_string(root.join(FLOOR)).unwrap_or_default();
    let mut lines: Vec<String> = text.lines().filter(|l| l.split_once('=').is_none_or(|(k, _)| k.trim() != id)).map(String::from).collect();
    lines.push(format!("{id}={version}"));
    let _ = std::fs::write(root.join(FLOOR), lines.join("\n") + "\n");
}

/// Whether `a` is a newer version than `b`.
pub fn newer(a: &str, b: &str) -> bool {
    crate::update::newer(a, b)
}

/// Downloads and installs `l` into `root\<id>\`, keeping it only if it passes every check.
/// Blocking. The add-on must not be running.
pub fn install(l: &Listing) -> Result<Installed, String> {
    install_into(l, &addons_root(), &fetch, trust::BRIM_CERT)
}

pub fn install_into(l: &Listing, root: &Path, get: &dyn Fn(&str, usize) -> Result<Vec<u8>, String>, pin: &[u8]) -> Result<Installed, String> {
    if !valid_id(&l.id) {
        return Err("Its name isn't allowed".into());
    }
    if newer(&l.min_brim, env!("CARGO_PKG_VERSION")) {
        return Err(format!("Needs Brim {} or newer", l.min_brim));
    }
    if floor(root, &l.id).is_some_and(|f| newer(&f, &l.version)) {
        return Err("It's older than one already installed here".into());
    }
    let bytes = get(&l.url, MAX_ADDON).map_err(|e| format!("Couldn't download it: {e}"))?;
    let dir = root.join(&l.id);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't make its folder: {e}"))?;
    let tmp = dir.join("download.tmp");
    let _ = std::fs::remove_file(&tmp);
    std::fs::write(&tmp, &bytes).map_err(|e| format!("Couldn't save it: {e}"))?;
    drop(bytes);
    let checked = Held::open(&tmp).and_then(|mut held| trust::check(&mut held, Some(&l.sha256), pin));
    if let Err(e) = checked {
        let _ = std::fs::remove_file(&tmp);
        crate::util::log(format!("addon {}: refused the download: {e:?}", l.id));
        return Err(e.to_string());
    }
    let exe = dir.join(exe_name(&l.id));
    // An update while the old one still runs: a running exe can be renamed, not replaced.
    let old = dir.join(format!("{}.old", exe_name(&l.id)));
    let _ = std::fs::remove_file(&old);
    if exe.exists() {
        let _ = std::fs::rename(&exe, &old);
    }
    std::fs::rename(&tmp, &exe).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Couldn't put it in place: {e}")
    })?;
    let r = Installed { id: l.id.clone(), name: l.name.clone(), version: l.version.clone(), icon: l.icon.clone(), cost: l.cost.clone(), sha256: l.sha256.clone() };
    std::fs::write(dir.join(RECORD), record_json(&r)).map_err(|e| format!("Couldn't record it: {e}"))?;
    raise_floor(root, &l.id, &l.version);
    Ok(r)
}

/// Opens an installed download for starting, checked again: the same hash as when it was
/// installed, and Brim's signature. Hold what this returns until the process has started.
pub fn open_verified(dir: &Path, r: &Installed) -> Result<Held, Refusal> {
    open_verified_with(dir, r, trust::BRIM_CERT)
}

fn open_verified_with(dir: &Path, r: &Installed, pin: &[u8]) -> Result<Held, Refusal> {
    let mut held = Held::open(&dir.join(exe_name(&r.id)))?;
    trust::check(&mut held, Some(&r.sha256), pin)?;
    Ok(held)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &[u8] = include_bytes!("testdata/addons/good.exe");
    const OTHER: &[u8] = include_bytes!("testdata/addons/other.exe");
    const UNSIGNED: &[u8] = include_bytes!("testdata/addons/unsigned.exe");

    fn sha(b: &[u8]) -> String {
        crate::update::sha256(b).unwrap()
    }

    fn listing(id: &str, version: &str, sha256: String) -> Listing {
        Listing { id: id.into(), name: "Test".into(), version: version.into(), icon: String::new(), cost: "nothing".into(), url: "https://example.invalid/a.exe".into(), sha256, size: 0, min_brim: "0".into() }
    }

    fn root(name: &str) -> PathBuf {
        let r = std::env::temp_dir().join(format!("brim-store-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&r);
        std::fs::create_dir_all(&r).unwrap();
        r
    }

    /// Installs `l` as if `body` were its download.
    fn add(root: &Path, l: &Listing, body: &[u8]) -> Result<Installed, String> {
        let body = body.to_vec();
        install_into(l, root, &move |_, _| Ok(body.clone()), trust::BRIM_CERT)
    }

    fn nothing_left(root: &Path, id: &str) -> bool {
        let dir = root.join(id);
        !dir.join(exe_name(id)).exists() && !dir.join("download.tmp").exists() && installed(&dir).is_none()
    }

    #[test]
    fn installs_a_signed_download_and_starts_it_checked() {
        let r = root("good");
        let got = add(&r, &listing("demo", "1.0.0", sha(GOOD)), GOOD).unwrap();
        assert_eq!(installed(&r.join("demo")), Some(got.clone()));
        assert!(open_verified(&r.join("demo"), &got).is_ok());
    }

    #[test]
    fn refuses_a_tampered_hash() {
        let r = root("hash");
        let e = add(&r, &listing("demo", "1.0.0", sha(UNSIGNED)), GOOD).unwrap_err();
        assert!(e.contains("checksum"), "{e}");
        assert!(nothing_left(&r, "demo"));
    }

    #[test]
    fn refuses_the_wrong_signer() {
        let r = root("signer");
        let e = add(&r, &listing("demo", "1.0.0", sha(OTHER)), OTHER).unwrap_err();
        assert!(e.contains("signed by Brim"), "{e}");
        assert!(nothing_left(&r, "demo"));
    }

    #[test]
    fn refuses_an_unsigned_file() {
        let r = root("unsigned");
        let e = add(&r, &listing("demo", "1.0.0", sha(UNSIGNED)), UNSIGNED).unwrap_err();
        assert!(e.contains("isn't signed"), "{e}");
        assert!(nothing_left(&r, "demo"));
    }

    #[test]
    fn refuses_to_start_a_file_swapped_after_install() {
        let r = root("swap");
        let got = add(&r, &listing("demo", "1.0.0", sha(GOOD)), GOOD).unwrap();
        let exe = r.join("demo").join(exe_name("demo"));
        std::fs::write(&exe, UNSIGNED).unwrap();
        assert!(matches!(open_verified(&r.join("demo"), &got), Err(Refusal::Hash(_))));
        // Even with its record rewritten to match, it isn't signed.
        let forged = Installed { sha256: sha(UNSIGNED), ..got };
        assert_eq!(open_verified(&r.join("demo"), &forged).err(), Some(Refusal::Unsigned));
    }

    #[test]
    fn refuses_a_downgrade() {
        let r = root("downgrade");
        add(&r, &listing("demo", "1.2.0", sha(GOOD)), GOOD).unwrap();
        std::fs::remove_dir_all(r.join("demo")).unwrap();
        let e = add(&r, &listing("demo", "1.1.9", sha(GOOD)), GOOD).unwrap_err();
        assert!(e.contains("older"), "{e}");
        // The same version again is fine (a reinstall).
        assert!(add(&r, &listing("demo", "1.2.0", sha(GOOD)), GOOD).is_ok());
    }

    #[test]
    fn refuses_one_for_a_newer_brim() {
        let r = root("min");
        let l = Listing { min_brim: "99.0".into(), ..listing("demo", "1.0.0", sha(GOOD)) };
        assert!(add(&r, &l, GOOD).unwrap_err().contains("Needs Brim"));
    }

    #[test]
    fn ids_cant_leave_the_addons_folder() {
        for bad in ["", "..", "../x", "a\\b", "a/b", "C:", "Clips", "a.exe", "-x", &"a".repeat(33), "con\u{0}"] {
            assert!(!valid_id(bad), "{bad:?}");
        }
        assert!(valid_id("clips") && valid_id("crosshair") && valid_id("a1-b2"));
        let r = root("traversal");
        assert!(add(&r, &listing("../evil", "1.0.0", sha(GOOD)), GOOD).is_err());
        assert!(!r.parent().unwrap().join("evil").exists());
    }

    #[test]
    fn reads_a_catalogue() {
        let h = "a".repeat(64);
        let text = format!(
            r#"{{"v":1,"addons":[
              {{"id":"clips","name":"Clips","version":"0.1.0","icon":"\ue714","cost":"About 150 MB","url":"https://github.com/x/clips.exe","sha256":"{h}","size":900000,"min_brim":"0.5.1"}},
              {{"id":"clips","name":"Again","version":"0.2.0","url":"https://x/y","sha256":"{h}"}},
              {{"id":"../up","name":"Bad","version":"1","url":"https://x/y","sha256":"{h}"}},
              {{"id":"plain","name":"Plain","version":"1","url":"http://example.com/y","sha256":"{h}"}},
              {{"id":"short","name":"Short","version":"1","url":"https://x/y","sha256":"abc"}},
              {{"id":"ver","name":"Ver","version":"1.x","url":"https://x/y","sha256":"{h}"}}
            ]}}"#
        );
        let got = parse_catalogue(&text, false).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].id.as_str(), got[0].icon.as_str(), got[0].size, got[0].min_brim.as_str()), ("clips", "\u{e714}", 900_000, "0.5.1"));
        assert!(parse_catalogue("not json", false).is_none());
    }

    #[test]
    fn only_https_unless_testing() {
        assert!(allowed_url("https://github.com/a", false));
        for u in ["http://github.com/a", "file:///C:/a.json", "ftp://x", "HTTP://127.0.0.1/a"] {
            assert!(!allowed_url(u, false), "{u}");
        }
        for u in ["http://127.0.0.1:8000/a.json", "http://localhost/a", "http://[::1]:9/a", "file:///C:/t/a.json"] {
            assert!(allowed_url(u, true), "{u}");
        }
        for u in ["http://127.0.0.1.evil.com/a", "http://localhost@evil.com/a", "http://evil.com/127.0.0.1", "http://evil.com#@127.0.0.1"] {
            assert!(!allowed_url(u, true), "{u}");
        }
        assert_eq!(file_path("file:///C:/Brim%20test/a.json"), Some(PathBuf::from(r"C:\Brim test\a.json")));
    }
}
