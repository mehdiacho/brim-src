# Brim mascot packs (runtime contract)

## Pack file
One SVG per mascot, viewBox `0 0 124 22` (the collapsed pill, DIPs). D2D's SVG subset only:
no filters, text, CSS, `<style>`, animation, clipPath or masks. Gradients, paths, circles,
rects and `opacity` are fine.

Required top-level groups, by id:
- `idle`: eyes open. It contains `<g id="look">`, which Brim translates by the gaze offset
  (±2 DIP x, ±1.5 DIP y) through its `transform` attribute every frame.
- `blink`: eyes shut. Shown for 0.13 s, every 3.7 s with jitter (existing `blinking()`).
- `sleep`: dozing. Shown after 120 s without input.
- `happy`: shown for 2.5 s after `cheer()`.

Brim shows exactly one group at a time by setting `display` to `inline` or `none`. It draws
the document into the pill at (CX − 62, 0) with the pill's height, scaled by h/22.

## Manifest
`https://mehdiacho.tech/brim/mascots/index.json`, served from the public repo
(`mehdiacho/brim`, folder `mascots/`):

```json
{ "v": 1, "mascots": [
  { "id": "dot", "name": "Dot", "style": "Minimal", "version": 1,
    "file": "dot-1.svg", "bytes": 1234, "sha256": "…" }
] }
```

## Client
- The tray submenu "Mascot" offers Off plus every manifest entry; downloaded ones are ticked.
  The manifest is fetched when the menu opens (cached copy if offline).
- Choosing one downloads `file` via the existing WinRT HttpClient (update.rs pattern),
  checks the byte count and sha256, and stores it as `%LOCALAPPDATA%\Brim\mascots\<file>`.
  Only the chosen pack is on disk; choosing another deletes the old file.
- settings.txt `mascot=<id>` (empty = off). The old `mascot=1/0` maps to off.
- The SVG is parsed with `ID2D1DeviceContext5::CreateSvgDocument` from an `SHCreateMemStream`,
  recreated on device loss. Parse failure → mascot off and a log line.
- Pack text is untrusted: cap the file at 64 KB, refuse anything with `<image`, `href=` to
  non-`#` targets, or `<script`.
