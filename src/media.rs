//! Now-playing via GlobalSystemMediaTransportControls, polled on its own MTA thread.
//!
//! Like Nusa, this polls rather than subscribing to session events: the thread wakes every second
//! (the command channel's `recv_timeout` doubles as the poll timer), reads the current session and
//! posts `WM_MEDIA` when something visible changed. Album art is decoded and colour-sampled here and
//! handed over as premultiplied pixels (`WM_ART`); lyrics are fetched on a separate thread.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Mutex;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use windows::Media::Control::*;
use windows::Media::MediaPlaybackAutoRepeatMode;
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::Result;

use crate::app::{WM_ART, WM_MEDIA};
use crate::lyrics::{self, Lyrics};
use crate::util::{log, post};

const POLL: Duration = Duration::from_secs(1);
/// Album art is decoded to this many pixels square (96 DIP at 200%).
pub const ART_PX: u32 = 192;

#[derive(Clone, Debug)]
pub struct MediaInfo {
    pub key: u64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    /// Position in seconds at `sampled`.
    pub position: f32,
    pub duration: f32,
    pub sampled: Instant,
    /// Shuffle on or off, if the player lets it be changed.
    pub shuffle: Option<bool>,
    /// Repeat: none, this track or the list, if the player lets it be changed.
    pub repeat: Option<Repeat>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Repeat {
    Off,
    Track,
    List,
}

impl MediaInfo {
    /// Position extrapolated to now while playing.
    pub fn position_now(&self) -> f32 {
        let p = if self.playing { self.position + self.sampled.elapsed().as_secs_f32() } else { self.position };
        if self.duration > 0.0 { p.min(self.duration) } else { p }
    }
}

pub struct Art {
    pub key: u64,
    pub pixels: Vec<u8>,
    pub accent: [u8; 3],
}

pub struct Shared {
    pub media: Option<MediaInfo>,
    pub art: Option<Art>,
    pub lyrics: Option<Lyrics>,
}

pub static SHARED: Mutex<Shared> = Mutex::new(Shared { media: None, art: None, lyrics: None });

#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    PlayPause,
    Next,
    Prev,
    /// Jump to this many seconds in.
    Seek(f32),
    Shuffle(bool),
    Repeat(Repeat),
}

pub fn spawn() -> Sender<Cmd> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("media".into())
        .spawn(move || {
            crate::util::log_thread("media");
            unsafe {
                let _ = RoInitialize(RO_INIT_MULTITHREADED);
            }
            if let Err(e) = run(rx) {
                log(format!("media thread: {e}"));
            }
        })
        .expect("spawn media thread");
    tx
}

fn run(rx: mpsc::Receiver<Cmd>) -> Result<()> {
    let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.join()?;
    let mut last: Option<MediaInfo> = None;
    let mut art_key = 0u64;
    let mut art_tries = 0u32;

    loop {
        match rx.recv_timeout(POLL) {
            Ok(cmd) => {
                // When the paired phone's track is the one showing, the buttons drive the phone.
                let phone = last.as_ref().is_some_and(|l| crate::companion::media().is_some_and(|m| m.key == l.key));
                if phone {
                    crate::companion::media_command(cmd);
                } else if let Ok(s) = mgr.GetCurrentSession() {
                    let op = match cmd {
                        Cmd::PlayPause => s.TryTogglePlayPauseAsync(),
                        Cmd::Next => s.TrySkipNextAsync(),
                        Cmd::Prev => s.TrySkipPreviousAsync(),
                        Cmd::Seek(secs) => s.TryChangePlaybackPositionAsync((secs.max(0.0) as f64 * 1e7) as i64),
                        Cmd::Shuffle(on) => s.TryChangeShuffleActiveAsync(on),
                        Cmd::Repeat(r) => s.TryChangeAutoRepeatModeAsync(match r {
                            Repeat::Off => MediaPlaybackAutoRepeatMode::None,
                            Repeat::Track => MediaPlaybackAutoRepeatMode::Track,
                            Repeat::List => MediaPlaybackAutoRepeatMode::List,
                        }),
                    };
                    let _ = op.and_then(|op| op.join());
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }

        let (info, props) = match read(&mgr) {
            Ok(Some((i, p))) => (Some(i), Some(p)),
            Ok(None) => (None, None),
            Err(e) => {
                log(format!("media read: {e}"));
                (None, None)
            }
        };
        // The paired phone's now playing stands in when the PC has none.
        let info = info.or_else(crate::companion::media);

        if changed(last.as_ref(), info.as_ref()) {
            let new_track = info.as_ref().map(|i| i.key) != last.as_ref().map(|i| i.key);
            SHARED.lock().unwrap().media = info.clone();
            post(WM_MEDIA);
            if new_track {
                art_tries = 0;
                if let Some(i) = &info {
                    lyrics::fetch(i.key, i.title.clone(), i.artist.clone(), i.album.clone(), i.duration);
                }
            }
        }

        // Players often publish the thumbnail a beat after the title, so retry a few polls.
        if let (Some(i), Some(p)) = (&info, &props) {
            if i.key != art_key && art_tries < 5 {
                art_tries += 1;
                if let Ok(art) = thumbnail(p).and_then(|bytes| decode(&bytes, i.key)) {
                    art_key = i.key;
                    SHARED.lock().unwrap().art = Some(art);
                    post(WM_ART);
                }
            }
        }
        last = info;
    }
}

fn changed(a: Option<&MediaInfo>, b: Option<&MediaInfo>) -> bool {
    match (a, b) {
        (None, None) => false,
        (Some(a), Some(b)) => {
            a.key != b.key
                || a.playing != b.playing
                || (a.duration - b.duration).abs() > 0.5
                || (a.position_now() - b.position_now()).abs() > 1.5
                || a.shuffle != b.shuffle
                || a.repeat != b.repeat
        }
        _ => true,
    }
}

fn track_key(title: &str, artist: &str) -> u64 {
    let mut h = DefaultHasher::new();
    (title, artist).hash(&mut h);
    h.finish()
}

fn read(
    mgr: &GlobalSystemMediaTransportControlsSessionManager,
) -> Result<Option<(MediaInfo, GlobalSystemMediaTransportControlsSessionMediaProperties)>> {
    let Ok(session) = mgr.GetCurrentSession() else { return Ok(None) };
    let props = session.TryGetMediaPropertiesAsync()?.join()?;
    let title = props.Title()?.to_string_lossy();
    if title.is_empty() {
        return Ok(None);
    }
    let artist = props.Artist()?.to_string_lossy();
    let album = props.AlbumTitle()?.to_string_lossy();
    let playback = session.GetPlaybackInfo()?;
    let playing = playback.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
    // Players that can't change these say so in their controls; then there's no button.
    let controls = playback.Controls()?;
    let shuffle = if controls.IsShuffleEnabled()? { playback.IsShuffleActive().and_then(|v| v.Value()).ok() } else { None };
    let repeat = if controls.IsRepeatEnabled()? {
        playback.AutoRepeatMode().and_then(|v| v.Value()).ok().map(|m| match m {
            MediaPlaybackAutoRepeatMode::Track => Repeat::Track,
            MediaPlaybackAutoRepeatMode::List => Repeat::List,
            _ => Repeat::Off,
        })
    } else {
        None
    };

    let tl = session.GetTimelineProperties()?;
    let duration = (tl.EndTime()?.Duration - tl.StartTime()?.Duration) as f32 / 1e7;
    let mut position = tl.Position()?.Duration as f32 / 1e7;
    if playing {
        // Position is as of LastUpdatedTime; bring it forward to now.
        let now = unsafe { GetSystemTimeAsFileTime() };
        let now = ((now.dwHighDateTime as i64) << 32) | now.dwLowDateTime as i64;
        let updated = tl.LastUpdatedTime()?.UniversalTime;
        if updated > 0 && now > updated {
            position += (now - updated) as f32 / 1e7;
        }
    }

    let info = MediaInfo {
        key: track_key(&title, &artist),
        title,
        artist,
        album,
        playing,
        position: position.max(0.0),
        duration: duration.max(0.0),
        sampled: Instant::now(),
        shuffle,
        repeat,
    };
    Ok(Some((info, props)))
}

fn thumbnail(props: &GlobalSystemMediaTransportControlsSessionMediaProperties) -> Result<Vec<u8>> {
    read_all(&props.Thumbnail()?)
}

/// Every byte behind a stream reference (album art, an app's logo).
pub fn read_all(r: &IRandomAccessStreamReference) -> Result<Vec<u8>> {
    let stream = r.OpenReadAsync()?.join()?;
    let size = stream.Size()? as u32;
    let reader = DataReader::CreateDataReader(&stream)?;
    reader.LoadAsync(size)?.join()?;
    let mut buf = vec![0u8; size as usize];
    reader.ReadBytes(&mut buf)?;
    Ok(buf)
}

fn decode(bytes: &[u8], key: u64) -> Result<Art> {
    let pixels = square_pixels(bytes, ART_PX)?;
    let accent = accent(&pixels);
    Ok(Art { key, pixels, accent })
}

/// Decode, centre-crop to square, scale to `px` and convert to premultiplied BGRA.
pub fn square_pixels(bytes: &[u8], px: u32) -> Result<Vec<u8>> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let decoder = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        let side = w.min(h).max(1);
        let clip = wic.CreateBitmapClipper()?;
        let crop = WICRect { X: ((w - side) / 2) as i32, Y: ((h - side) / 2) as i32, Width: side as i32, Height: side as i32 };
        clip.Initialize(&frame, &crop)?;
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&clip, px, px, WICBitmapInterpolationModeFant)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&scaler, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        let mut pixels = vec![0u8; (px * px * 4) as usize];
        conv.CopyPixels(std::ptr::null(), px * 4, &mut pixels)?;
        Ok(pixels)
    }
}

/// Saturation-weighted mean colour, lifted so it reads on black.
fn accent(bgra: &[u8]) -> [u8; 3] {
    let (mut r, mut g, mut b, mut wsum) = (0f32, 0f32, 0f32, 0f32);
    for px in bgra.chunks_exact(4).step_by(7) {
        let (pb, pg, pr) = (px[0] as f32, px[1] as f32, px[2] as f32);
        let max = pr.max(pg).max(pb);
        let min = pr.min(pg).min(pb);
        let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
        let w = 0.05 + sat * sat * (max / 255.0);
        r += pr * w;
        g += pg * w;
        b += pb * w;
        wsum += w;
    }
    if wsum == 0.0 {
        return [255, 255, 255];
    }
    let (mut r, mut g, mut b) = (r / wsum, g / wsum, b / wsum);
    let max = r.max(g).max(b).max(1.0);
    if max < 200.0 {
        let k = 200.0 / max;
        r *= k;
        g *= k;
        b *= k;
    }
    [r.min(255.0) as u8, g.min(255.0) as u8, b.min(255.0) as u8]
}
