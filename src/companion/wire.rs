//! What rides in the sealed frames besides plain JSON: the message protocol's version, what each
//! side can do, and the binary frames that carry file chunks.
//!
//! The handshake stays at `v: 1`, so a stage-1 phone and a stage-2 Brim still meet. Stage 2 is
//! negotiated inside the sealed channel instead: the phone's `hello` and Brim's `welcome` each
//! carry `v` (the message protocol, 2 here) and `caps`, the stage-2 features that side will take.
//! Nobody sends a message the other side didn't list, and both sides ignore types they don't know.
//!
//! Later features add caps, not versions. `primary` (#66, several phones at once) carries which
//! phone is primary: `primary` from Brim, `make_primary` from the phone.

/// The message protocol this Brim speaks.
pub const VERSION: u32 = 2;

/// The first byte of a binary frame. JSON frames always start with `{`.
pub const CHUNK: u8 = 0x01;
/// A chunk's header: the kind byte, the transfer id (u32) and the offset (u64), big-endian.
pub const CHUNK_HEADER: usize = 1 + 4 + 8;
/// The phone sends 64 KiB at a time; anything over this is refused.
pub const CHUNK_MAX: usize = 256 * 1024;
/// Longest clipboard text either way, in UTF-8 bytes.
pub const CLIP_MAX: usize = 256 * 1024;

/// What Brim takes, for `welcome` and `caps`. `clip` only while "Share clipboard" is on; `settings`
/// is Brim's settings from the phone (`remote.rs`); `primary` is which paired phone is primary.
pub fn caps(clip: bool) -> String {
    let mut caps = vec!["\"reply\"", "\"file\"", "\"settings\"", "\"primary\""];
    if clip {
        caps.push("\"clip\"");
    }
    format!("[{}]", caps.join(","))
}

/// A file chunk as a frame's plain text. Only the phone sends them, so far.
#[cfg(test)]
pub fn chunk(id: u32, offset: u64, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(CHUNK_HEADER + data.len());
    out.push(CHUNK);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&offset.to_be_bytes());
    out.extend_from_slice(data);
    out
}

/// (transfer id, offset, data) from a chunk frame, or None if it isn't a well-formed one.
pub fn parse_chunk(frame: &[u8]) -> Option<(u32, u64, &[u8])> {
    if frame.len() < CHUNK_HEADER || frame[0] != CHUNK || frame.len() - CHUNK_HEADER > CHUNK_MAX {
        return None;
    }
    let id = u32::from_be_bytes(frame[1..5].try_into().ok()?);
    let offset = u64::from_be_bytes(frame[5..13].try_into().ok()?);
    Some((id, offset, &frame[CHUNK_HEADER..]))
}

/// Clipboard text short enough to send, cut at a character boundary if it isn't.
pub fn clip_text(text: &str) -> Option<&str> {
    if text.trim().is_empty() {
        return None;
    }
    if text.len() <= CLIP_MAX {
        return Some(text);
    }
    let mut end = CLIP_MAX;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Some(&text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small deterministic generator, so the round-trip test needs no new crates.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    #[test]
    fn chunks_round_trip() {
        let mut r = Rng(0x9E37_79B9_7F4A_7C15);
        for _ in 0..2000 {
            let id = r.next() as u32;
            let offset = r.next();
            let len = (r.next() % 3000) as usize;
            let data: Vec<u8> = (0..len).map(|_| r.next() as u8).collect();
            let frame = chunk(id, offset, &data);
            assert_eq!(parse_chunk(&frame), Some((id, offset, data.as_slice())));
        }
    }

    #[test]
    fn chunk_matches_the_protocol_vector() {
        // `protocol/vectors/chunk.bin`, which the app's WireTest reads too.
        let vector = include_bytes!("../../protocol/vectors/chunk.bin");
        assert_eq!(chunk(0x0102_0304, 0x0506_0708_090A_0B0C, b"hi"), vector);
        assert_eq!(parse_chunk(vector), Some((0x0102_0304, 0x0506_0708_090A_0B0C, &b"hi"[..])));
    }

    #[test]
    fn bad_chunks_are_refused() {
        let mut r = Rng(42);
        for _ in 0..2000 {
            let len = (r.next() % 40) as usize;
            let frame: Vec<u8> = (0..len).map(|_| r.next() as u8).collect();
            if let Some((_, _, data)) = parse_chunk(&frame) {
                assert_eq!(frame[0], CHUNK);
                assert_eq!(data.len(), frame.len() - CHUNK_HEADER);
            }
        }
        assert_eq!(parse_chunk(&[CHUNK; 12]), None);
        assert_eq!(parse_chunk(b"{\"t\":\"ping\"}"), None);
        assert!(parse_chunk(&chunk(1, 0, &vec![0; CHUNK_MAX])).is_some());
        assert_eq!(parse_chunk(&chunk(1, 0, &vec![0; CHUNK_MAX + 1])), None);
    }

    #[test]
    fn clip_text_is_cut_on_a_character() {
        assert_eq!(clip_text("  \n"), None);
        assert_eq!(clip_text("hello"), Some("hello"));
        let long = "é".repeat(CLIP_MAX);
        let cut = clip_text(&long).unwrap();
        assert!(cut.len() <= CLIP_MAX && cut.chars().all(|c| c == 'é'));
    }

    #[test]
    fn clip_is_listed_only_when_on() {
        assert_eq!(caps(false), "[\"reply\",\"file\",\"settings\",\"primary\"]");
        assert!(caps(true).contains("\"clip\""));
    }
}
