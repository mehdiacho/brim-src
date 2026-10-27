# Clips add-on: design (not built)

Save the last 30 seconds of the screen with a hotkey, the way a console's "record that" works. This
is a design only: it was too big to build alongside the add-on host and the crosshair. The host
already has everything clips needs from Brim:
- `indicator` draws the red dot while the buffer is recording;
- `show` with an `image` thumbnail and an "Open" button appears when a clip is saved;
- `options` provides the settings rows.

## Shape

`addons/clips`, exe `brim-clips.exe`, started by Brim only while switched on, like the crosshair.
- Catalog cost line: "About 150 MB of memory and a little GPU while on (the last 30 s, kept in
  memory)".
- The cost depends on resolution and bitrate. The page shows the real figure, because Brim measures
  the add-on's private memory.

## Pipeline

1. **Capture**: Windows.Graphics.Capture.
   - `GraphicsCaptureItem` for the monitor the foreground window is on, via
     `IGraphicsCaptureItemInterop::CreateForMonitor`.
   - A `Direct3D11CaptureFramePool` (free-threaded, 2 buffers, BGRA8) on a D3D11 device created
     with `D3D11_CREATE_DEVICE_VIDEO_SUPPORT`.
   - `IsBorderRequired = false` (Windows 11) and `IsCursorCaptureEnabled` as a setting.
   - No injection and no game hooks, so it's anti-cheat safe. It captures what the compositor
     shows; exclusive full-screen games are shown through flip-model anyway on Windows 11.
2. **Convert**: an `ID3D11VideoProcessor` blit, BGRA to NV12, on the GPU. It's also scaled down
   when the output size is smaller than the screen (1080p default).
3. **Encode**: Media Foundation H.264, hardware encoder (NVENC, QSV or AMF through their MFTs).
   - `MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT)`.
   - Fed D3D11 surfaces through an `IMFDXGIDeviceManager`, so frames never come back to the CPU.
   - Rate control: CBR 20 Mbps at 1080p60 (a setting: 10, 20 or 40). GOP 1 s, so a cut can start
     on any second. B-frames off, for low latency and simple muxing.
4. **Audio** (setting, on by default): WASAPI loopback on the default render device, AAC through the
   MF AAC encoder. 48 kHz stereo, 160 kbps.
5. **Ring buffer**: compressed samples in memory.
   - `VecDeque<Sample { pts, keyframe, bytes }>` for video and one for audio.
   - Dropped from the front once older than 30 s (a setting: 15, 30, 60 or 120 s), keyframe-aligned.
   - At 20 Mbps, 30 s is about 75 MB, plus audio of about 0.6 MB.
6. **Save** (hotkey, default Alt+F10, registered by the add-on with `RegisterHotKey`):
   - Snapshot the deque under a lock, starting from the first keyframe.
   - Write MP4 with an `IMFSinkWriter` in pass-through mode: the input types equal the output
     types, so it only muxes and nothing is re-encoded.
   - Saved to `Videos\Brim clips\<game> <yyyy-mm-dd hh.mm.ss>.mp4`.
7. **Thumbnail**: the frame at the save point, already on the GPU.
   - Copied to a staging texture, encoded as a 256 px JPEG with WIC, sent as `show.image`.
   - Buttons: "Open" (shell-open the file) and "Folder".

## Notch

- `indicator {on: true, color: "#ff3b30"}` while the buffer runs, so the user can tell it's
  recording.
- `show` with the thumbnail, "Clip saved" and the game name when a clip is saved.
- `status` on the Add-ons page: "Recording the last 30 s at 1080p60" or "Paused: no game in front".

## Settings (`options`)

| Setting | Kind | Values |
|---|---|---|
| Length | choice | 15, 30, 60, 120 s |
| Quality | choice | 720p30, 1080p60, native |
| Bitrate | choice | 10, 20, 40 Mbps |
| Sound | toggle | on |
| Microphone | toggle | off |
| Record only while a game is full screen | toggle | on |
| Save the last clip | action | (same as the hotkey) |

"Record only while a game is full screen" is what keeps it cheap. It reuses the crosshair's
foreground hook and full-screen check, and stops capture otherwise, so nothing runs while the user
is on the desktop.

## Risks and open questions

- **New crates**: none needed. The `windows` crate covers WGC, D3D11, Media Foundation and WASAPI.
  It only needs more features:
  - `Graphics_Capture`
  - `Graphics_DirectX_Direct3D11`
  - `Win32_Media_MediaFoundation`
  - `Win32_Graphics_Direct3D11`
  - `Win32_Media_Audio`
  - `Win32_System_WinRT_Graphics_Capture`
- **Hardware encoder availability**: fall back to the MF software H.264 encoder at 720p30, and say
  so in `status`. Never silently burn CPU.
- **HDR monitors**: capture as `R16G16B16A16Float` and tone-map in the video processor, or capture
  SDR. Start with SDR and note it.
- **DRM windows** come through black (by design).
- **Memory**: the cost line has to stay honest. Cap the ring by bytes as well as seconds.
- **The hotkey** conflicts with games that use Alt+F10 (that's the GeForce default). Make it a
  setting.

## Spike plan (about a day)

1. A console exe: capture the primary monitor for 10 s, write `test.mp4` with a hardware encode,
   and check it plays.
2. Add the ring buffer and save on a key. Measure memory and the GPU's video-encode engine in Task
   Manager.
3. Wrap it in the add-on protocol: indicator, thumbnail, options.
