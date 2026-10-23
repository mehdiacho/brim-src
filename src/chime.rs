//! Short chimes, synthesised once into in-memory WAV files and played with `PlaySoundW`
//! (`SND_MEMORY | SND_ASYNC`), so Brim ships no sound files.

use std::sync::OnceLock;

use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::core::PCWSTR;

const RATE: u32 = 22_050;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Chime {
    /// A focus round ended: three falling notes.
    Rest,
    /// A break ended: three rising notes.
    Focus,
    /// Time for a sip: two quick high notes.
    Water,
    /// A task's start time came round.
    Task,
}

/// (frequency Hz, start s) per note.
fn notes(c: Chime) -> &'static [(f32, f32)] {
    match c {
        Chime::Rest => &[(1318.5, 0.0), (1046.5, 0.17), (784.0, 0.34)],
        Chime::Focus => &[(784.0, 0.0), (987.8, 0.14), (1318.5, 0.28)],
        Chime::Water => &[(1174.7, 0.0), (1568.0, 0.11)],
        Chime::Task => &[(880.0, 0.0), (1318.5, 0.16)],
    }
}

/// A soft bell: fundamental plus two quiet partials, 4 ms attack, exponential decay.
fn render(notes: &[(f32, f32)]) -> Vec<u8> {
    const TAIL: f32 = 0.9;
    let len = notes.iter().map(|n| n.1).fold(0.0, f32::max) + TAIL;
    let n = (len * RATE as f32) as usize;
    let mut buf = vec![0f32; n];
    for &(f, start) in notes {
        let s0 = (start * RATE as f32) as usize;
        for (i, out) in buf[s0..].iter_mut().enumerate() {
            let t = i as f32 / RATE as f32;
            let env = (t / 0.004).min(1.0) * (-t * 6.5).exp();
            let w = std::f32::consts::TAU * f * t;
            *out += env * (w.sin() + 0.28 * (2.0 * w).sin() + 0.08 * (3.0 * w).sin());
        }
    }
    let peak = buf.iter().fold(0f32, |m, s| m.max(s.abs())).max(1e-6);
    let gain = 0.32 / peak;

    let data = (n * 2) as u32;
    let mut wav = Vec::with_capacity(44 + n * 2);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    for s in buf {
        wav.extend_from_slice(&((s * gain * i16::MAX as f32) as i16).to_le_bytes());
    }
    wav
}

pub fn play(c: Chime) {
    // Async playback reads the buffer while it plays, so each one lives for the process.
    static CACHE: [OnceLock<Vec<u8>>; 4] = [const { OnceLock::new() }; 4];
    let i = c as usize;
    let wav = CACHE[i].get_or_init(|| render(notes(c)));
    unsafe {
        let _ = PlaySoundW(PCWSTR(wav.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_matches_length() {
        let wav = render(notes(Chime::Water));
        assert_eq!(&wav[..4], b"RIFF");
        let riff = u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize;
        assert_eq!(riff + 8, wav.len());
    }
}
