//! Writing a clip: the ring's samples go into an MP4 as they are (no re-encode), and a small JPEG
//! of the last frame goes to Brim as the notice's thumbnail.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, STREAM_SEEK_CUR, STREAM_SEEK_SET};
use windows::core::{HSTRING, Result};

use crate::ring::Sample;

/// The SPS and PPS from an Annex B keyframe, start codes included, for a track that lacks them.
pub fn parameter_sets(frame: &[u8]) -> Option<Vec<u8>> {
    let (mut sps, mut pps) = (None, None);
    for nal in nals(frame) {
        match nal.first().map(|b| b & 0x1f) {
            Some(7) if sps.is_none() => sps = Some(nal),
            Some(8) if pps.is_none() => pps = Some(nal),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for nal in [sps?, pps?] {
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(nal);
    }
    Some(out)
}

/// The NAL units of an Annex B stream, without their start codes.
fn nals(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    starts
        .iter()
        .enumerate()
        .map(|(n, &s)| {
            let mut end = starts.get(n + 1).map_or(data.len(), |&next| next - 3);
            // A four-byte start code's leading zero belongs to it, not to the unit before.
            while end > s && data[end - 1] == 0 && n + 1 < starts.len() {
                end -= 1;
            }
            &data[s..end]
        })
        .filter(|n| !n.is_empty())
        .collect()
}

/// A file name that isn't taken yet: `<stem>.mp4`, else `<stem> (2).mp4` and so on.
pub fn free_name(dir: &Path, stem: &str) -> PathBuf {
    let mut p = dir.join(format!("{stem}.mp4"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{stem} ({n}).mp4"));
        n += 1;
    }
    p
}

/// Writes `samples` (starting on a keyframe, times from 0) to an MP4 at `path`.
pub fn save(samples: &[Sample], track: &IMFMediaType, path: &Path) -> Result<()> {
    unsafe {
        let t = MFCreateMediaType()?;
        track.CopyAllItems(&t)?;
        if t.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).is_err() {
            if let Some(sets) = samples.iter().find(|s| s.key).and_then(|s| parameter_sets(&s.data)) {
                t.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &sets)?;
            }
        }
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 2)?;
        let attrs = attrs.ok_or(windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
        attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attrs)?;
        let stream = writer.AddStream(&t)?;
        // The same type in as out: the samples pass straight through.
        writer.SetInputMediaType(stream, &t, None)?;
        writer.BeginWriting()?;
        for s in samples {
            let buffer = MFCreateMemoryBuffer(s.data.len() as u32)?;
            let mut p = std::ptr::null_mut();
            buffer.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(s.data.as_ptr(), p, s.data.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(s.data.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(s.pts)?;
            sample.SetSampleDuration(s.dur)?;
            sample.SetUINT32(&MFSampleExtension_CleanPoint, s.key as u32)?;
            writer.WriteSample(stream, &sample)?;
        }
        writer.Finalize()
    }
}

/// Top-down BGRA pixels as a JPEG.
pub fn jpeg(bgra: &[u8], w: u32, h: u32) -> Result<Vec<u8>> {
    let bgr: Vec<u8> = bgra.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let (mut frame, mut props) = (None, None);
        encoder.CreateNewFrame(&mut frame, &mut props)?;
        let frame = frame.ok_or(windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
        frame.Initialize(props.as_ref())?;
        frame.SetSize(w, h)?;
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format)?;
        frame.WritePixels(h, w * 3, &bgr)?;
        frame.Commit()?;
        encoder.Commit()?;
        let mut size = 0u64;
        stream.Seek(0, STREAM_SEEK_CUR, Some(&mut size))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut out = vec![0u8; size as usize];
        let mut read = 0;
        stream.Read(out.as_mut_ptr() as _, size as u32, Some(&mut read)).ok()?;
        out.truncate(read as usize);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_parameter_sets() {
        // AUD, SPS, PPS, IDR slice, with three- and four-byte start codes.
        let frame = [0, 0, 0, 1, 0x09, 0xf0, 0, 0, 0, 1, 0x67, 1, 2, 3, 0, 0, 1, 0x68, 4, 5, 0, 0, 0, 1, 0x65, 9, 9];
        assert_eq!(parameter_sets(&frame).unwrap(), vec![0, 0, 0, 1, 0x67, 1, 2, 3, 0, 0, 0, 1, 0x68, 4, 5]);
    }

    #[test]
    fn no_parameter_sets_in_a_plain_frame() {
        assert!(parameter_sets(&[0, 0, 0, 1, 0x41, 1, 2]).is_none());
        assert!(parameter_sets(&[]).is_none());
    }

    #[test]
    fn names_dont_collide() {
        let dir = std::env::temp_dir().join(format!("brim-clips-names-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let a = free_name(&dir, "Game 2026-10-28 20.00.00");
        std::fs::write(&a, b"x").unwrap();
        let b = free_name(&dir, "Game 2026-10-28 20.00.00");
        assert!(b.ends_with("Game 2026-10-28 20.00.00 (2).mp4"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn writes_a_jpeg() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let px = vec![128u8; 16 * 9 * 4];
        let j = jpeg(&px, 16, 9).unwrap();
        assert_eq!(&j[..2], &[0xff, 0xd8]);
    }
}
