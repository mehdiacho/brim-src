//! The microphone, for meetings: which app is using it (Windows' privacy records, already watched
//! by `capture.rs`) and whether the default microphone is muted in Windows. There's no general
//! way to read a call app's own mute button, so a mic muted inside Teams or Zoom still shows as
//! live; the studio says so.

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eCommunications};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

use super::{Face, Module, bright, clip, dim, glyph};

/// The longest app name shown.
const APP: usize = 14;

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Idle,
    /// In use by this app; muted in Windows, if that could be read.
    InUse(String, Option<bool>),
}

#[derive(Default)]
pub struct Mic {
    state: Option<State>,
}

/// The default communications microphone's mute switch.
fn muted() -> Option<bool> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDefaultAudioEndpoint(eCapture, eCommunications).ok()?;
        let ep: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None).ok()?;
        Some(ep.GetMute().ok()?.as_bool())
    }
}

pub fn mic_face(s: &State) -> Face {
    match s {
        State::Idle => vec![glyph("\u{E720}"), dim("Idle")],
        State::InUse(app, Some(true)) => vec![glyph("\u{EC54}"), bright("Muted"), dim(clip(app, APP))],
        State::InUse(app, _) => vec![glyph("\u{E720}"), bright("Live"), dim(clip(app, APP))],
    }
}

impl Module for Mic {
    fn poll(&mut self) -> bool {
        let app = crate::capture::NOW.lock().unwrap().mic.first().map(|u| u.app.clone());
        // The device is only asked while something is listening.
        let state = match app {
            Some(app) => State::InUse(app, muted()),
            None => State::Idle,
        };
        let changed = self.state.as_ref() != Some(&state);
        self.state = Some(state);
        changed
    }

    fn face(&self) -> Face {
        mic_face(self.state.as_ref().unwrap_or(&State::Idle))
    }

    /// While nothing listens, the caveat; while something does, the face says who.
    fn note(&self) -> Option<String> {
        matches!(self.state, None | Some(State::Idle)).then(|| "Windows' mute only; a call app's own mute can't be seen".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_say_who_is_listening() {
        let words = |s: State| mic_face(&s).iter().skip(1).map(|r| r.text.clone()).collect::<Vec<_>>().join(" ");
        assert_eq!(words(State::Idle), "Idle");
        assert_eq!(words(State::InUse("Teams".into(), Some(false))), "Live Teams");
        assert_eq!(words(State::InUse("Teams".into(), None)), "Live Teams");
        assert_eq!(words(State::InUse("WindowsSoundRecorder".into(), Some(true))), "Muted WindowsSoundR\u{2026}");
    }
}
