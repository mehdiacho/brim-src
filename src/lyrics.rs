//! Time-synced lyrics from lrclib.net, fetched with WinRT `HttpClient` on a throwaway thread per
//! track and parsed from LRC.

use windows::Data::Json::{JsonArray, JsonObject, JsonValueType};
use windows::Foundation::Uri;
use windows::Web::Http::HttpClient;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{HSTRING, Result, h};

use crate::app::WM_LYRICS;
use crate::media::SHARED;
use crate::util::{log, post};

const USER_AGENT: &str = "Brim/0.1 (open-source Windows notch; github.com/mehdiacho/brim)";

#[derive(Clone, Debug)]
pub struct Lyrics {
    pub key: u64,
    /// (start seconds, text), sorted by start.
    pub lines: Vec<(f32, String)>,
}

impl Lyrics {
    /// Index of the line being sung at `t` seconds.
    pub fn line_at(&self, t: f32) -> Option<usize> {
        self.lines.partition_point(|l| l.0 <= t).checked_sub(1)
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
        let mut shared = SHARED.lock().unwrap();
        if shared.media.as_ref().is_some_and(|m| m.key == key) {
            shared.lyrics = Some(Lyrics { key, lines });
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

    let url = format!("https://lrclib.net/api/search?track_name={}&artist_name={}", escape(title)?, escape(artist)?);
    let results = JsonArray::Parse(&get(&client, &url)?)?;
    for i in 0..results.Size()? {
        if let Some(lines) = results.GetObjectAt(i).ok().as_ref().and_then(synced) {
            return Ok(lines);
        }
    }
    Ok(Vec::new())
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
        let ly = Lyrics { key: 0, lines: l };
        assert_eq!(ly.line_at(0.5), None);
        assert_eq!(ly.line_at(7.0), Some(1));
        assert_eq!(ly.line_at(99.0), Some(3));
    }
}
