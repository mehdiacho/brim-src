# Fonts for Brim

Research for the Font choice (tray menu → Look → Font), 2026-10-26, session `fc968448`.

What the notch needs: text that reads well at 9.5–16 DIP (14–24 px at this PC's 150%) in light grey
on near-black, and digits that are clear and the same width, because the clock, timers and seek
times change every second and shouldn't make the bar twitch.

## What is on this PC

Checked in `C:\Windows\Fonts`, the per-user folder `%LOCALAPPDATA%\Microsoft\Windows\Fonts` (empty),
the Office cloud-font cache (`%LOCALAPPDATA%\Microsoft\FontCache\4\CloudFonts`, empty) and the
registry's font lists.

| Font | Here? | Notes |
|---|---|---|
| Segoe UI Variable (Text, Small, Display) | yes, `SegUIVar.ttf` | Windows 11's own UI font. Variable weight plus optical sizes: Text for small text, Display for big. Tabular digits by default. Brim's font until now. Not on Windows 10. |
| Segoe UI | yes | The Windows 10 UI font. A little wider and rounder than the Variable cut at small sizes, with every weight. Tabular digits. |
| Bahnschrift | yes, `bahnschrift.ttf` | Microsoft's DIN, variable weight and width, since Windows 10 1709. Narrow and technical, very clear digits; reads like a car dashboard. |
| Cascadia Mono / Code | yes | Windows Terminal's monospace, on Windows 11. Every glyph the same width, so timers never move; wide, so Brim draws it at 90 % size. Mono has no ligatures, which suits UI text. |
| Calibri, Candara, Corbel | yes | Office-era ClearType fonts. Calibri is fine but small for its size and only regular/bold. Candara and Corbel use old-style (dropping) digits by default, bad for a clock. Not shortlisted. |
| Verdana, Tahoma | yes | Built for tiny screen text and very legible, but wide and dated-looking; the bar and the pages' fixed columns would overflow. Not shortlisted. |
| Aptos | **no** | Office's new default. It is a cloud font: Office downloads it on demand, so it isn't on a plain Windows 11 and isn't here. |
| Selawik | no | Microsoft's open Segoe stand-in; nothing to gain over the real Segoe. |
| Inter, Noto Sans | installed by **Alienware Command Center**, not Windows | Registered from `C:\Program Files\Alienware\...\AWCC.Resources\Fonts`. Only the static "Inter 18pt" cut in Thin/Light/Regular/Medium/Bold (no SemiBold), and they disappear if AWCC is removed. Brim can't count on them, here or anywhere else. |

## Freely licensed (OFL 1.1) fonts worth bundling

All are under the SIL Open Font License 1.1, which allows bundling inside an app and shipping it,
as long as the font isn't sold on its own and the licence text goes with it. Sizes are the single
variable TTF (upright only; Brim needs no italics), from Google Fonts' `ofl/` folder.

| Font | Licence | Size | Why |
|---|---|---|---|
| **Inter** (rsms/inter, v4.1) | OFL 1.1 | 857 KB (`Inter[opsz,wght].ttf`) | Made for screens at small sizes; tall x-height; `tnum` tabular digits and optical sizes. The closest thing to SF Pro, so it suits a "Dynamic Island" look. The biggest file. |
| **Geist** (vercel/geist-font, v1.8.2) | OFL 1.1 | 165 KB (`Geist[wght].ttf`) | Tight, modern grotesque; tabular digits. Geist Mono (168 KB) is a good timer face too. |
| Manrope | OFL 1.1 | 161 KB (`Manrope[wght].ttf`) | Rounder and friendlier, geometric; fine at 12+, a bit soft at 9.5. |
| IBM Plex Sans | OFL 1.1 | 525 KB (`IBMPlexSans[wdth,wght].ttf`) | Very legible, with a mechanical character; slightly wide. |
| Atkinson Hyperlegible Next | OFL 1.1 | 112 KB | Designed for low vision; every letter distinct. Plain, but the most readable at 9.5. |
| JetBrains Mono | OFL 1.1 | 183 KB | Monospace alternative to Cascadia with a taller x-height. |

Bundling would be: put the TTF and its `OFL.txt` in the repo, embed them with `include_bytes!`,
and load them through a DirectWrite in-memory font collection (`IDWriteFactory5::CreateInMemoryFontFileLoader`,
Windows 10 1703+), so nothing is installed system-wide. **Not done: downloading a font needs
Mehdi's OK.** Inter plus Geist would add about 1 MB to the 3 MB exe.

## Shortlist

In the menu now (ship with Windows 11, no download):

1. **Segoe Variable** (default): Segoe UI Variable Text / Display. Unchanged look.
2. **Segoe UI**: the classic cut, a touch wider and heavier at small sizes.
3. **Bahnschrift**: narrow DIN, the most distinctive of the built-ins and great digits.
4. **Cascadia**: Cascadia Mono at 90 %, for people who like monospace and timers that never move.

Proposed, with Mehdi's OK to download and bundle:

5. **Inter**: the best small-size screen font there is, and the Apple-like look.
6. **Geist**: modern, compact and small to ship.

## How it works

- `gfx::Font` names the choice; `settings.font` stores it as `font=segoe_variable|segoe_ui|bahnschrift|cascadia`.
- `Gfx::set_font` makes every text format again. The app then forgets its cached text widths, the
  song title's layout and the lyrics column's lines, so the bar re-sizes to its contents straight
  away; no restart.
- If the chosen family isn't installed (Segoe UI Variable on Windows 10), Brim uses Segoe UI.
- The icons stay Segoe Fluent Icons. The tray menu and the feedback box keep Segoe UI Variable.
