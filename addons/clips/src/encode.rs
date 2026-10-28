//! H.264 from NV12 textures with a Media Foundation encoder. The GPU's own encoder (an async
//! hardware MFT fed D3D surfaces) when there is one; otherwise Microsoft's software encoder, fed
//! frames read back to memory, which costs CPU and is said so in the add-on's status.

use std::sync::Arc;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{Interface, Result};

use crate::ring::{SECOND, Sample};

/// A hardware H.264 encoder on this PC: how to make it, its name and the GPU it runs on.
pub struct Found {
    pub activate: IMFActivate,
    pub name: String,
    pub luid: Option<LUID>,
}

/// The GPUs' H.264 encoders that take NV12, best first.
pub fn hardware() -> Vec<Found> {
    let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 };
    let output = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
    let mut list = std::ptr::null_mut();
    let mut n = 0;
    let mut found = Vec::new();
    unsafe {
        if MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER, Some(&input), Some(&output), &mut list, &mut n).is_err() || list.is_null() {
            return found;
        }
        for i in 0..n as usize {
            // Each entry is ours to release, and the list itself is freed below.
            let Some(activate) = std::ptr::read(list.add(i)) else { continue };
            let name = attribute_string(&activate, &MFT_FRIENDLY_NAME_Attribute).unwrap_or_else(|| "the GPU's encoder".into());
            let luid = activate.GetUINT64(&MFT_ENUM_ADAPTER_LUID).ok().map(|v| LUID { LowPart: v as u32, HighPart: (v >> 32) as i32 });
            found.push(Found { activate, name, luid });
        }
        CoTaskMemFree(Some(list as _));
    }
    found
}

unsafe fn attribute_string(a: &IMFAttributes, key: &windows::core::GUID) -> Option<String> {
    let mut s = windows::core::PWSTR::null();
    let mut len = 0;
    unsafe {
        a.GetAllocatedString(key, &mut s, &mut len).ok()?;
        let out = s.to_string().ok();
        CoTaskMemFree(Some(s.0 as _));
        out
    }
}

/// Reads an NV12 texture back to memory, for the software encoder.
struct Readback {
    staging: ID3D11Texture2D,
    context: ID3D11DeviceContext,
}

pub struct Encoder {
    mft: IMFTransform,
    /// The hardware encoder's events (need input, have output); None for the software one.
    events: Option<IMFMediaEventGenerator>,
    /// How many frames the hardware encoder has asked for and not been given.
    wanted: u32,
    /// Outputs the hardware encoder says are ready.
    ready: u32,
    readback: Option<Readback>,
    _manager: Option<IMFDXGIDeviceManager>,
    w: u32,
    h: u32,
    fps: u32,
    pub name: String,
}

fn pack(hi: u32, lo: u32) -> u64 {
    (hi as u64) << 32 | lo as u64
}

fn video_type(subtype: windows::core::GUID, w: u32, h: u32, fps: u32) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        Ok(t)
    }
}

impl Encoder {
    /// An encoder for `w`×`h` NV12 at `fps`, `bitrate` bits a second, constant rate, a keyframe
    /// every second and no B-frames. `hardware` is one from `hardware()` on the same GPU as
    /// `device`; None for the software encoder.
    pub fn new(device: &ID3D11Device, w: u32, h: u32, fps: u32, bitrate: u32, hardware: Option<&Found>) -> Result<Encoder> {
        unsafe {
            let (mft, name, manager) = match hardware {
                Some(f) => {
                    let mft: IMFTransform = f.activate.ActivateObject()?;
                    mft.GetAttributes()?.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                    let mut token = 0;
                    let mut manager = None;
                    MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
                    let manager = manager.ok_or(windows::core::Error::from(E_FAIL))?;
                    manager.ResetDevice(device, token)?;
                    mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
                    (mft, f.name.clone(), Some(manager))
                }
                None => {
                    let mft: IMFTransform = windows::Win32::System::Com::CoCreateInstance(&CLSID_MSH264EncoderMFT, None, windows::Win32::System::Com::CLSCTX_INPROC_SERVER)?;
                    (mft, "the software encoder".to_string(), None)
                }
            };
            // The rate and GOP go in before the types, as some encoders only read them then.
            if let Ok(codec) = mft.cast::<ICodecAPI>() {
                let _ = codec.SetValue(&CODECAPI_AVEncCommonRateControlMode, &VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32));
                let _ = codec.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(bitrate));
                let _ = codec.SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(fps));
                let _ = codec.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &VARIANT::from(0u32));
                let _ = codec.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
            }
            let out = video_type(MFVideoFormat_H264, w, h, fps)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            mft.SetOutputType(0, &out, 0)?;
            mft.SetInputType(0, &video_type(MFVideoFormat_NV12, w, h, fps)?, 0)?;
            let readback = match manager {
                Some(_) => None,
                None => {
                    let desc = D3D11_TEXTURE2D_DESC {
                        Width: w,
                        Height: h,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12,
                        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_STAGING,
                        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                        ..Default::default()
                    };
                    let mut staging = None;
                    device.CreateTexture2D(&desc, None, Some(&mut staging))?;
                    Some(Readback { staging: staging.ok_or(windows::core::Error::from(E_FAIL))?, context: device.GetImmediateContext()? })
                }
            };
            let events = if manager.is_some() { Some(mft.cast::<IMFMediaEventGenerator>()?) } else { None };
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(Encoder { mft, events, wanted: 0, ready: 0, readback, _manager: manager, w, h, fps, name })
        }
    }

    pub fn hardware(&self) -> bool {
        self.readback.is_none()
    }

    /// The H.264 type the encoder is putting out, for the file's track.
    pub fn output_type(&self) -> Result<IMFMediaType> {
        unsafe { self.mft.GetOutputCurrentType(0) }
    }

    /// Hands it a frame at `pts`. False when the encoder is still busy and the frame was dropped.
    pub fn feed(&mut self, nv12: &ID3D11Texture2D, pts: i64) -> Result<bool> {
        self.poll()?;
        let dur = SECOND / self.fps as i64;
        unsafe {
            let sample = MFCreateSample()?;
            match &self.readback {
                None => {
                    if self.wanted == 0 {
                        return Ok(false);
                    }
                    let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, nv12, 0, false)?;
                    if let Ok(b2) = buffer.cast::<IMF2DBuffer>() {
                        let len = b2.GetContiguousLength()?;
                        buffer.SetCurrentLength(len)?;
                    }
                    sample.AddBuffer(&buffer)?;
                }
                Some(r) => sample.AddBuffer(&self.read(r, nv12)?)?,
            }
            sample.SetSampleTime(pts)?;
            sample.SetSampleDuration(dur)?;
            match self.mft.ProcessInput(0, &sample, 0) {
                Ok(()) => {}
                // The software encoder wants its output taken first.
                Err(e) if e.code() == MF_E_NOTACCEPTING => return Ok(false),
                Err(e) => return Err(e),
            }
            if self.events.is_some() {
                self.wanted -= 1;
            }
        }
        Ok(true)
    }

    /// Copies an NV12 texture into a memory buffer, rows packed.
    unsafe fn read(&self, r: &Readback, nv12: &ID3D11Texture2D) -> Result<IMFMediaBuffer> {
        let (w, h) = (self.w as usize, self.h as usize);
        let size = w * h * 3 / 2;
        unsafe {
            r.context.CopyResource(&r.staging, nv12);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            r.context.Map(&r.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let buffer = MFCreateMemoryBuffer(size as u32)?;
            let mut dst = std::ptr::null_mut();
            buffer.Lock(&mut dst, None, None)?;
            let pitch = map.RowPitch as usize;
            let src = map.pData as *const u8;
            // The chroma plane follows the luma plane's `h` rows.
            for row in 0..h + h / 2 {
                std::ptr::copy_nonoverlapping(src.add(row * pitch), dst.add(row * w), w);
            }
            buffer.Unlock()?;
            r.context.Unmap(&r.staging, 0);
            buffer.SetCurrentLength(size as u32)?;
            Ok(buffer)
        }
    }

    /// Counts the hardware encoder's requests and ready outputs, without waiting.
    fn poll(&mut self) -> Result<()> {
        let Some(events) = &self.events else { return Ok(()) };
        unsafe {
            while let Ok(e) = events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                let t = MF_EVENT_TYPE(e.GetType()? as i32);
                if t == METransformNeedInput {
                    self.wanted += 1;
                } else if t == METransformHaveOutput {
                    self.ready += 1;
                }
            }
        }
        Ok(())
    }

    /// Passes on every encoded frame that's ready.
    pub fn drain(&mut self, out: &mut impl FnMut(Sample)) -> Result<()> {
        self.poll()?;
        loop {
            if self.events.is_some() {
                if self.ready == 0 {
                    return Ok(());
                }
                self.ready -= 1;
            }
            match self.take()? {
                Some(s) => out(s),
                None if self.events.is_none() => return Ok(()),
                None => {}
            }
        }
    }

    /// One frame out of the encoder, or None when it has nothing (or changed its type).
    fn take(&mut self) -> Result<Option<Sample>> {
        unsafe {
            let info = self.mft.GetOutputStreamInfo(0)?;
            let provides = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
            let given = if provides {
                None
            } else {
                let s = MFCreateSample()?;
                s.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(self.w * self.h * 3 / 2))?)?;
                Some(s)
            };
            let mut buf = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: std::mem::ManuallyDrop::new(given), dwStatus: 0, pEvents: std::mem::ManuallyDrop::new(None) }];
            let mut status = 0;
            let done = self.mft.ProcessOutput(0, &mut buf, &mut status);
            let [mut b] = buf;
            let sample = std::mem::ManuallyDrop::take(&mut b.pSample);
            std::mem::ManuallyDrop::drop(&mut b.pEvents);
            match done {
                Ok(()) => {}
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    // The encoder settled its output (often adding the sequence header): take it.
                    let t = self.mft.GetOutputAvailableType(0, 0)?;
                    self.mft.SetOutputType(0, &t, 0)?;
                    return Ok(None);
                }
                Err(e) => return Err(e),
            }
            let Some(sample) = sample else { return Ok(None) };
            let pts = sample.GetSampleTime().unwrap_or(0);
            let dur = sample.GetSampleDuration().unwrap_or(SECOND / self.fps as i64);
            let key = sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
            let buffer = sample.ConvertToContiguousBuffer()?;
            let mut p = std::ptr::null_mut();
            let mut len = 0;
            buffer.Lock(&mut p, None, Some(&mut len))?;
            let data: Arc<[u8]> = std::slice::from_raw_parts(p, len as usize).into();
            buffer.Unlock()?;
            Ok(Some(Sample { pts, dur, key, data }))
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            if let Ok(shutdown) = self.mft.cast::<IMFShutdown>() {
                let _ = shutdown.Shutdown();
            }
        }
    }
}
