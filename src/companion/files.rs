//! Files the phone sends from its share sheet, written into the shelf folder.
//!
//! The phone says `file` (id, name, size) and waits; Brim answers `file_ok` or `file_no`. Then come
//! binary chunk frames in order, and `file_end`. The frames are sealed with counted nonces, so
//! nothing can be dropped, reordered or replayed without the link failing; Brim still checks every
//! offset and the total against the size it was promised.
//!
//! Each transfer writes to a hidden `.part` file that is deleted if the transfer fails or the link
//! drops. Only a complete file gets its real name: made safe (no path, no device names, no
//! direction overrides), never overwriting another, with shell-link types defused and the
//! Mark of the Web, so Windows treats it like a download.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

/// Largest file the phone may send.
pub const MAX_FILE: u64 = 2 << 30;
/// Transfers open at once on one link.
pub const MAX_OPEN: usize = 4;

struct Incoming {
    name: String,
    size: u64,
    got: u64,
    file: Option<BufWriter<File>>,
    /// The `.part` file, until it's renamed or deleted.
    part: Option<PathBuf>,
}

impl Drop for Incoming {
    fn drop(&mut self) {
        self.file = None;
        if let Some(part) = self.part.take() {
            let _ = std::fs::remove_file(part);
        }
    }
}

/// The transfers in flight on one link. Dropping it deletes whatever wasn't finished.
pub struct Transfers {
    dir: PathBuf,
    open: BTreeMap<u32, Incoming>,
}

impl Transfers {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, open: BTreeMap::new() }
    }

    /// The phone wants to send `name`, `size` bytes, as transfer `id`.
    pub fn begin(&mut self, id: u32, name: &str, size: u64) -> Result<(), &'static str> {
        if self.open.contains_key(&id) {
            return Err("already sending that");
        }
        if self.open.len() >= MAX_OPEN {
            return Err("busy");
        }
        if size > MAX_FILE {
            return Err("too big");
        }
        std::fs::create_dir_all(&self.dir).map_err(|_| "can't write")?;
        let mut nonce = [0u8; 8];
        super::crypto::random(&mut nonce);
        let part = self.dir.join(format!(".brim-{id:08x}-{}.part", u64::from_ne_bytes(nonce)));
        let file = File::options().write(true).create_new(true).open(&part).map_err(|_| "can't write")?;
        self.open.insert(id, Incoming { name: name.to_string(), size, got: 0, file: Some(BufWriter::new(file)), part: Some(part) });
        Ok(())
    }

    /// One chunk. An error ends the transfer and deletes what was written.
    pub fn chunk(&mut self, id: u32, offset: u64, data: &[u8]) -> Result<(), &'static str> {
        let t = self.open.get_mut(&id).ok_or("unknown transfer")?;
        let fits = offset == t.got && t.got.checked_add(data.len() as u64).is_some_and(|end| end <= t.size);
        let wrote = fits && t.file.as_mut().is_some_and(|f| f.write_all(data).is_ok());
        if !wrote {
            self.open.remove(&id);
            return Err(if fits { "can't write" } else { "out of order" });
        }
        t.got += data.len() as u64;
        Ok(())
    }

    /// `file_end`: the file is complete; give it its name. Returns where it is.
    pub fn finish(&mut self, id: u32) -> Result<PathBuf, &'static str> {
        let mut t = self.open.remove(&id).ok_or("unknown transfer")?;
        if t.got != t.size {
            return Err("cut short");
        }
        let file = t.file.take().ok_or("can't write")?;
        file.into_inner().map_err(|_| "can't write")?.sync_all().map_err(|_| "can't write")?;
        let part = t.part.take().ok_or("can't write")?;
        let name = defuse(&crate::shelf::sanitize(&t.name));
        let path = crate::shelf::unique(&self.dir, &name, false, |p| p.exists());
        if std::fs::rename(&part, &path).is_err() {
            let _ = std::fs::remove_file(&part);
            return Err("can't write");
        }
        mark_of_the_web(&path);
        Ok(path)
    }

    /// The phone gave up on transfer `id`.
    pub fn cancel(&mut self, id: u32) {
        self.open.remove(&id);
    }
}

/// Shell files that act when Explorer merely lists or previews them (a `.url` or `.scf` icon
/// on a remote share leaks the user's NTLM hash; a `.lnk` runs anything) keep their name but lose
/// their type: "x.lnk" becomes "x.lnk_".
fn defuse(name: &str) -> String {
    const LIVE: [&str; 8] = ["lnk", "url", "scf", "pif", "library-ms", "searchconnector-ms", "settingcontent-ms", "website"];
    let live = name.rsplit_once('.').is_some_and(|(_, ext)| LIVE.iter().any(|l| ext.eq_ignore_ascii_case(l)));
    if live { format!("{name}_") } else { name.to_string() }
}

/// Tag the file as from outside this PC (zone 3, as a browser download), so SmartScreen and
/// Office's Protected View look at it before it runs or opens.
fn mark_of_the_web(path: &Path) {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let _ = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("brim-files-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn a_file_arrives_whole() {
        let dir = temp("whole");
        let mut t = Transfers::new(dir.clone());
        t.begin(7, "photo.jpg", 5).unwrap();
        t.chunk(7, 0, b"hel").unwrap();
        t.chunk(7, 3, b"lo").unwrap();
        let path = t.finish(7).unwrap();
        assert_eq!(path, dir.join("photo.jpg"));
        assert_eq!(std::fs::read(&path).unwrap(), b"hello");
        assert_eq!(names(&dir), ["photo.jpg"]);
        // The same name again doesn't overwrite it.
        t.begin(8, "photo.jpg", 0).unwrap();
        assert_eq!(t.finish(8).unwrap(), dir.join("photo (2).jpg"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_cannot_escape_the_folder() {
        let dir = temp("escape");
        let mut t = Transfers::new(dir.clone());
        for (id, name) in ["..\\..\\evil.exe", "../../evil.exe", "C:\\Windows\\win.ini", "CON", "a\u{202E}gpj.exe", "x.lnk", "  ...  ", ""].iter().enumerate() {
            t.begin(id as u32, name, 1).unwrap();
            t.chunk(id as u32, 0, b"x").unwrap();
            let path = t.finish(id as u32).unwrap();
            assert_eq!(path.parent(), Some(dir.as_path()), "{name}");
        }
        let got = names(&dir);
        assert!(got.iter().all(|n| !n.contains(['\\', '/', ':']) && !n.ends_with(".lnk") && !n.contains('\u{202E}')), "{got:?}");
        assert!(got.contains(&"_CON".to_string()) && got.contains(&"x.lnk_".to_string()), "{got:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_transfers_leave_nothing() {
        let dir = temp("bad");
        let mut t = Transfers::new(dir.clone());
        assert_eq!(t.begin(1, "big", MAX_FILE + 1), Err("too big"));
        // More than promised.
        t.begin(1, "a", 2).unwrap();
        assert_eq!(t.chunk(1, 0, b"abc"), Err("out of order"));
        // A gap.
        t.begin(2, "b", 4).unwrap();
        t.chunk(2, 0, b"ab").unwrap();
        assert_eq!(t.chunk(2, 3, b"c"), Err("out of order"));
        // Cut short.
        t.begin(3, "c", 4).unwrap();
        t.chunk(3, 0, b"ab").unwrap();
        assert_eq!(t.finish(3), Err("cut short"));
        // Cancelled, and one left open when the link drops.
        t.begin(4, "d", 4).unwrap();
        t.cancel(4);
        t.begin(5, "e", 4).unwrap();
        t.chunk(5, 0, b"ab").unwrap();
        assert_eq!(t.chunk(9, 0, b"x"), Err("unknown transfer"));
        drop(t);
        assert!(names(&dir).is_empty(), "{:?}", names(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_few_at_once() {
        let dir = temp("busy");
        let mut t = Transfers::new(dir.clone());
        for id in 0..MAX_OPEN as u32 {
            t.begin(id, "f", 1).unwrap();
        }
        assert_eq!(t.begin(99, "f", 1), Err("busy"));
        assert_eq!(t.begin(0, "f", 1), Err("already sending that"));
        drop(t);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shell_links_are_defused() {
        assert_eq!(defuse("x.LNK"), "x.LNK_");
        assert_eq!(defuse("x.library-ms"), "x.library-ms_");
        assert_eq!(defuse("photo.jpg"), "photo.jpg");
        assert_eq!(defuse("lnk"), "lnk");
    }
}
