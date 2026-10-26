//! Time-synced lyrics from lrclib.net, fetched with WinRT `HttpClient` on a throwaway thread per
//! track and parsed from LRC. Each song can be shifted earlier or later (`nudge`).

use windows::Data::Json::{JsonArray, JsonObject, JsonValueType};
use windows::Foundation::Uri;
use windows::Web::Http::HttpClient;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{HSTRING, Result, h};

use crate::app::WM_LYRICS;
use crate::media::SHARED;
use crate::util::{log, post};

const USER_AGENT: &str = "Brim/0.1 (Windows notch; mehdiacho.tech/brim)";

#[derive(Clone, Debug)]
pub struct Lyrics {
    pub key: u64,
    /// (start seconds, text), sorted by start.
    pub lines: Vec<(f32, String)>,
    /// Seconds this song's lines are shifted by (positive: later), as remembered by `nudge`.
    pub offset: f32,
}

impl Lyrics {
    /// Index of the line being sung at `t` seconds, after the song's shift.
    pub fn line_at(&self, t: f32) -> Option<usize> {
        self.lines.partition_point(|l| l.0 + self.offset <= t).checked_sub(1)
    }
}

pub fn fetch(key: u64, title: String, artist: String, album: String, duration: f32) {
    let _ = std::thread::Builder::new().name("lyrics".into()).spawn(move || {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let lines = match query(&title, &artist, &album, duration) {
            Ok(l) => l,
            Err(e) => {
                log(format!("lyrics: {e}"));
                Vec::new()
            }
        };
        let offset = crate::nudge::offset(&artist, &title);
        log(format!("lyrics: {} synced lines for \"{title}\" ({duration:.0} s), shifted {offset:+.2} s", lines.len()));
        let mut shared = SHARED.lock().unwrap();
        if shared.media.as_ref().is_some_and(|m| m.key == key) {
            shared.lyrics = Some(Lyrics { key, lines, offset });
            drop(shared);
            post(WM_LYRICS);
        }
    });
}

fn escape(s: &str) -> Result<String> {
    Ok(Uri::EscapeComponent(&HSTRING::from(s))?.to_string_lossy())
}

fn get(client: &HttpClient, url: &str) -> Result<HSTRING> {
    client.GetStringAsync(&Uri::CreateUri(&HSTRING::from(url))?)?.join()
}

fn synced(o: &JsonObject) -> Option<Vec<(f32, String)>> {
    let v = o.GetNamedValue(h!("syncedLyrics")).ok()?;
    if v.ValueType().ok()? != JsonValueType::String {
        return None;
    }
    let lines = parse_lrc(&v.GetString().ok()?.to_string_lossy());
    (!lines.is_empty()).then_some(lines)
}

fn query(title: &str, artist: &str, album: &str, duration: f32) -> Result<Vec<(f32, String)>> {
    let client = HttpClient::new()?;
    client.DefaultRequestHeaders()?.UserAgent()?.TryParseAdd(&HSTRING::from(USER_AGENT))?;

    if duration > 0.0 {
        let url = format!(
            "https://lrclib.net/api/get?track_name={}&artist_name={}&album_name={}&duration={}",
            escape(title)?,
            escape(artist)?,
            escape(album)?,
            duration.round() as u32
        );
        if let Ok(body) = get(&client, &url) {
            if let Some(lines) = JsonObject::Parse(&body).ok().as_ref().and_then(synced) {
                return Ok(lines);
            }
        }
    }

    // The search may find several releases of the song; the one closest in length is most likely
    // timed like the one playing.
    let url = format!("https://lrclib.net/api/search?track_name={}&artist_name={}", escape(title)?, escape(artist)?);
    let results = JsonArray::Parse(&get(&client, &url)?)?;
    let mut found = Vec::new();
    for i in 0..results.Size()? {
        let Ok(o) = results.GetObjectAt(i) else { continue };
        let length = o.GetNamedNumber(h!("duration")).ok().map(|d| d as f32);
        found.push((length, synced(&o)));
    }
    let candidates: Vec<(Option<f32>, bool)> = found.iter().map(|f| (f.0, f.1.is_some())).collect();
    Ok(closest(&candidates, duration).and_then(|i| found.swap_remove(i).1).unwrap_or_default())
}

/// Which search result to use, given each one's (length in seconds, has synced lyrics): of those
/// with synced lyrics, the one closest in length to the track's `duration` (0 when unknown).
/// Ties, and results without a length, keep LRCLIB's order.
pub fn closest(results: &[(Option<f32>, bool)], duration: f32) -> Option<usize> {
    let gap = |length: Option<f32>| match length {
        Some(l) if duration > 0.0 => (l - duration).abs(),
        _ => f32::INFINITY,
    };
    // `min_by` keeps the first of equals.
    results.iter().enumerate().filter(|(_, r)| r.1).min_by(|a, b| gap(a.1.0).total_cmp(&gap(b.1.0))).map(|(i, _)| i)
}

/// Parse `[mm:ss.xx]text` lines; a line may carry several timestamps.
pub fn parse_lrc(text: &str) -> Vec<(f32, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut rest = line.trim_start();
        let mut stamps = Vec::new();
        while let Some(r) = rest.strip_prefix('[') {
            let Some(end) = r.find(']') else { break };
            let Some(t) = parse_stamp(&r[..end]) else { break };
            stamps.push(t);
            rest = &r[end + 1..];
        }
        let text = rest.trim();
        for t in stamps {
            out.push((t, text.to_string()));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

fn parse_stamp(s: &str) -> Option<f32> {
    let (m, sec) = s.split_once(':')?;
    Some(m.trim().parse::<f32>().ok()? * 60.0 + sec.trim().parse::<f32>().ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lrc() {
        let l = parse_lrc("[ar:x]\n[00:01.50]one\n[00:10.00][01:00.00]two\n[00:05.25]\n");
        let starts: Vec<f32> = l.iter().map(|x| x.0).collect();
        assert_eq!(starts, vec![1.5, 5.25, 10.0, 60.0]);
        assert_eq!(l[2].1, "two");
        let mut ly = Lyrics { key: 0, lines: l, offset: 0.0 };
        assert_eq!(ly.line_at(0.5), None);
        assert_eq!(ly.line_at(7.0), Some(1));
        assert_eq!(ly.line_at(99.0), Some(3));
        // Shifted later, each line starts that much later; earlier, that much sooner.
        ly.offset = 0.5;
        assert_eq!(ly.line_at(1.75), None);
        assert_eq!(ly.line_at(2.0), Some(0));
        ly.offset = -1.0;
        assert_eq!(ly.line_at(0.5), Some(0));
        assert_eq!(ly.line_at(9.0), Some(2));
    }

    /// Search results as (length, has synced lyrics), the way LRCLIB lists them.
    fn results(list: &[(Option<f32>, bool)]) -> Vec<(Option<f32>, bool)> {
        list.to_vec()
    }

    #[test]
    fn picks_the_synced_result_closest_in_length() {
        // A radio edit, the album version, a live take: the album version is closest.
        let r = results(&[(Some(201.0), true), (Some(243.0), true), (Some(262.0), true)]);
        assert_eq!(closest(&r, 245.4), Some(1));
        // Plain lyrics never win, however close.
        let r = results(&[(Some(245.0), false), (Some(250.0), true), (Some(300.0), true)]);
        assert_eq!(closest(&r, 245.0), Some(1));
        // Nothing synced: nothing to show.
        assert_eq!(closest(&results(&[(Some(245.0), false)]), 245.0), None);
        assert_eq!(closest(&[], 245.0), None);
    }

    #[test]
    fn keeps_lrclib_order_when_lengths_dont_decide() {
        // Track length unknown: the first synced result, as before.
        let r = results(&[(Some(100.0), false), (Some(300.0), true), (Some(200.0), true)]);
        assert_eq!(closest(&r, 0.0), Some(1));
        // Equally close: the earlier one.
        let r = results(&[(Some(190.0), true), (Some(210.0), true)]);
        assert_eq!(closest(&r, 200.0), Some(0));
        // A result without a length goes after any with one.
        let r = results(&[(None, true), (Some(400.0), true)]);
        assert_eq!(closest(&r, 200.0), Some(1));
        assert_eq!(closest(&results(&[(None, true)]), 200.0), Some(0));
    }
}
