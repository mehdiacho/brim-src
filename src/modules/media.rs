//! Now playing, small: the song and its artist from what Brim already reads for the media page
//! (`media::SHARED`), so the module adds no thread or session of its own.

use super::{Face, Module, bright, clip, dim, glyph};

/// The longest title and artist shown, in characters.
const TITLE: usize = 22;
const ARTIST: usize = 16;

#[derive(Default)]
pub struct Media {
    /// (title, artist, playing) as shown.
    now: Option<(String, String, bool)>,
}

/// What the bar shows: a note while it plays, pause bars while it's paused.
pub fn media_face(now: Option<&(String, String, bool)>) -> Face {
    let Some((title, artist, playing)) = now else { return vec![dim("Nothing playing")] };
    let mut face = vec![glyph(if *playing { "\u{EC4F}" } else { "\u{E769}" }), bright(clip(title, TITLE))];
    if !artist.trim().is_empty() {
        face.push(dim(clip(artist, ARTIST)));
    }
    face
}

impl Module for Media {
    fn poll(&mut self) -> bool {
        let now = crate::media::SHARED.lock().unwrap().media.as_ref().filter(|m| !m.title.trim().is_empty()).map(|m| (m.title.clone(), m.artist.clone(), m.playing));
        std::mem::replace(&mut self.now, now.clone()) != now
    }

    fn face(&self) -> Face {
        media_face(self.now.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_titles_are_cut() {
        let face = media_face(Some(&("A Very Long Song Title That Goes On".into(), "Someone".into(), true)));
        assert_eq!(face[1].text, "A Very Long Song Titl\u{2026}");
        assert_eq!(clip("Short", 22), "Short");
        // No space left dangling before the ellipsis.
        assert_eq!(clip("Hello there", 7), "Hello\u{2026}");
        assert_eq!(face[2].text, "Someone");
        assert_eq!(media_face(Some(&("Song".into(), " ".into(), false))).len(), 2);
        assert_eq!(media_face(None)[0].text, "Nothing playing");
    }
}
