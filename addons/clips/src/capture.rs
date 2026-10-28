//! The screen, as GPU textures: Windows.Graphics.Capture on one monitor, then the video processor
//! turns each frame into NV12 at the output size. Nothing is injected anywhere and frames never
//! come back to the CPU (except for a save's thumbnail).

use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{Interface, Result, factory};

/// NV12 frames the encoder may still be reading when the next one is drawn.
const POOL: usize = 8;

/// A D3D11 device that can run the video processor, made thread-safe for Media Foundation.
pub fn device(adapter: Option<&IDXGIAdapter>) -> Result<ID3D11Device> {
    let mut device = None;
    let kind = if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE };
    unsafe {
        D3D11CreateDevice(adapter, kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]), D3D11_SDK_VERSION, Some(&mut device), None, None)?;
        let device: ID3D11Device = device.ok_or(windows::core::Error::from(E_FAIL))?;
        device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        Ok(device)
    }
}

pub fn adapter_luid(device: &ID3D11Device) -> Option<LUID> {
    unsafe { device.cast::<IDXGIDevice>().ok()?.GetAdapter().ok()?.GetDesc().ok().map(|d| d.AdapterLuid) }
}

pub struct Capture {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    _item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    pub source: (u32, u32),
    pub out: (u32, u32),
    video: ID3D11VideoDevice,
    vcontext: ID3D11VideoContext,
    venum: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    nv12: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
    next: usize,
    /// The newest frame, as captured (BGRA), for thumbnails.
    pub last: Option<ID3D11Texture2D>,
}

/// An even size that fits `max_h` lines (or the source, if that's smaller), keeping the shape.
pub fn fit(source: (u32, u32), max_h: u32) -> (u32, u32) {
    let (w, h) = source;
    let h2 = h.min(max_h).max(2);
    let w2 = ((w as u64 * h2 as u64 / h.max(1) as u64) as u32).max(2);
    (w2 & !1, h2 & !1)
}

impl Capture {
    /// Starts capturing `monitor`, with frames scaled to `max_h` lines.
    pub fn new(device: &ID3D11Device, monitor: HMONITOR, max_h: u32, cursor: bool) -> Result<Capture> {
        unsafe {
            let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = interop.CreateForMonitor(monitor)?;
            let size = item.Size()?;
            let rt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)?.cast()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&rt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
            let session = pool.CreateCaptureSession(&item)?;
            let _ = session.SetIsBorderRequired(false);
            let _ = session.SetIsCursorCaptureEnabled(cursor);
            // Frames are taken when the encoder wants one, so nothing needs doing as they arrive.
            pool.FrameArrived(&TypedEventHandler::new(|_, _| Ok(())))?;
            session.StartCapture()?;
            let source = (size.Width.max(2) as u32, size.Height.max(2) as u32);
            let out = fit(source, max_h);
            let context = device.GetImmediateContext()?;
            let video: ID3D11VideoDevice = device.cast()?;
            let vcontext: ID3D11VideoContext = context.cast()?;
            let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputWidth: source.0,
                InputHeight: source.1,
                OutputWidth: out.0,
                OutputHeight: out.1,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
                ..Default::default()
            };
            let venum = video.CreateVideoProcessorEnumerator(&desc)?;
            let processor = video.CreateVideoProcessor(&venum, 0)?;
            // Screen content is full range RGB; the video is studio range.
            vcontext.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            let mut nv12 = Vec::new();
            for _ in 0..POOL {
                let tex_desc = D3D11_TEXTURE2D_DESC {
                    Width: out.0,
                    Height: out.1,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_NV12,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_VIDEO_ENCODER.0) as u32,
                    ..Default::default()
                };
                let mut tex = None;
                device.CreateTexture2D(&tex_desc, None, Some(&mut tex))?;
                let tex = tex.ok_or(windows::core::Error::from(E_FAIL))?;
                let view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, ..Default::default() };
                let mut view = None;
                video.CreateVideoProcessorOutputView(&tex, &venum, &view_desc, Some(&mut view))?;
                nv12.push((tex, view.ok_or(windows::core::Error::from(E_FAIL))?));
            }
            Ok(Capture { device: device.clone(), context, _item: item, pool, session, source, out, video, vcontext, venum, processor, nv12, next: 0, last: None })
        }
    }

    /// The newest captured frame turned into NV12, or None when the screen hasn't changed (or the
    /// monitor's size did, which needs a new capture).
    pub fn frame(&mut self) -> Result<Option<ID3D11Texture2D>> {
        // Only the newest frame matters; older ones waiting in the pool are skipped.
        let mut newest = None;
        while let Ok(f) = self.pool.TryGetNextFrame() {
            newest = Some(f);
        }
        let Some(frame) = newest else { return Ok(None) };
        let size: SizeInt32 = frame.ContentSize()?;
        if (size.Width as u32, size.Height as u32) != self.source {
            return Err(windows::core::Error::new(E_CHANGED_STATE, "the screen changed size"));
        }
        let surface = frame.Surface()?;
        let tex: ID3D11Texture2D = unsafe { surface.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()? };
        let (out, view) = self.nv12[self.next].clone();
        self.next = (self.next + 1) % self.nv12.len();
        unsafe {
            let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, ..Default::default() };
            let mut input = None;
            self.video.CreateVideoProcessorInputView(&tex, &self.venum, &in_desc, Some(&mut input))?;
            let stream = D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: std::mem::ManuallyDrop::new(input), ..Default::default() };
            let streams = [stream];
            let done = self.vcontext.VideoProcessorBlt(&self.processor, &view, 0, &streams);
            let [mut stream] = streams;
            std::mem::ManuallyDrop::drop(&mut stream.pInputSurface);
            done?;
            // A copy of the frame for a thumbnail: the capture's own texture goes back to its pool.
            let keep = self.last.get_or_insert_with(|| {
                let mut d = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut d);
                d.BindFlags = 0;
                d.MiscFlags = 0;
                let mut t = None;
                let _ = self.device.CreateTexture2D(&d, None, Some(&mut t));
                t.unwrap_or_else(|| tex.clone())
            });
            self.context.CopyResource(&*keep, &tex);
        }
        Ok(Some(out))
    }

    /// The newest frame as top-down BGRA pixels, scaled to `w` wide.
    pub fn thumbnail(&self, w: u32) -> Option<(Vec<u8>, u32, u32)> {
        let last = self.last.as_ref()?;
        unsafe {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            last.GetDesc(&mut d);
            let staging_desc = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0, ..d };
            let mut staging = None;
            self.device.CreateTexture2D(&staging_desc, None, Some(&mut staging)).ok()?;
            let staging = staging?;
            self.context.CopyResource(&staging, last);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map)).ok()?;
            let src = std::slice::from_raw_parts(map.pData as *const u8, map.RowPitch as usize * d.Height as usize);
            let out = scale_bgra(src, d.Width, d.Height, map.RowPitch as usize, w);
            self.context.Unmap(&staging, 0);
            Some(out)
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// Box-filters BGRA pixels down to `w` wide, keeping the shape.
pub fn scale_bgra(src: &[u8], sw: u32, sh: u32, pitch: usize, w: u32) -> (Vec<u8>, u32, u32) {
    let w = w.min(sw).max(1);
    let h = ((sh as u64 * w as u64 / sw.max(1) as u64) as u32).max(1);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let (y0, y1) = (y * sh / h, ((y + 1) * sh / h).max(y * sh / h + 1));
        for x in 0..w {
            let (x0, x1) = (x * sw / w, ((x + 1) * sw / w).max(x * sw / w + 1));
            let mut sum = [0u32; 4];
            for sy in y0..y1 {
                let row = sy as usize * pitch;
                for sx in x0..x1 {
                    let p = row + sx as usize * 4;
                    for c in 0..4 {
                        sum[c] += src[p + c] as u32;
                    }
                }
            }
            let n = (y1 - y0) * (x1 - x0);
            let o = ((y * w + x) * 4) as usize;
            for c in 0..4 {
                out[o + c] = (sum[c] / n) as u8;
            }
        }
    }
    (out, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_even_and_in_shape() {
        assert_eq!(fit((2560, 1440), 1080), (1920, 1080));
        assert_eq!(fit((1920, 1200), 720), (1152, 720));
        // A screen smaller than the target isn't scaled up.
        assert_eq!(fit((1366, 768), 1080), (1366, 768));
        assert_eq!(fit((1365, 767), 1080), (1364, 766));
    }

    #[test]
    fn scales_pixels_down() {
        // 4x2 of two colours, left half and right half.
        let mut src = Vec::new();
        for _ in 0..2 {
            src.extend_from_slice(&[10, 20, 30, 255, 10, 20, 30, 255, 200, 100, 0, 255, 200, 100, 0, 255]);
        }
        let (px, w, h) = scale_bgra(&src, 4, 2, 16, 2);
        assert_eq!((w, h), (2, 1));
        assert_eq!(&px, &[10, 20, 30, 255, 200, 100, 0, 255]);
    }
}
