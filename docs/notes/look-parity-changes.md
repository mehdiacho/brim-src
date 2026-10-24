
---

## 10. Brim changes needed

Scope: `X:\Projects\brim\src` as of commit 487d4ea, plus the uncommitted ambient-glow work that another agent has in progress (`fx.rs`, and edits to `gfx.rs`, `mascot.rs`, `draw.rs` and `app.rs`). Constants and functions are named below; line numbers will drift.

`X:\Projects\brim-todo` and `X:\Projects\brim-shelf` do not exist. The to-do and shelf code is `src\todo.rs` and `src\shelf.rs`.

Brim's own mascot is out of scope. All values are in DIPs. `EL` is Brim's expanded left edge, which equals Nusa's `x0` once the panel is 420 wide.

### 10.0 Order of work

1. Do the panel size and outline first (A1, B1–B3); every page layout depends on `EL` and `SIZE_EXPANDED`.
2. Then the shared helpers: colour constants, `pill_button`, `round_button` and the scale springs (A6, B4–B7, C).
3. Then the header and carousel (A5, B8–B9).
4. Then each page (E–H).
5. Then popups (B11–B13).

### A. `app.rs`

**A1. Size constants**

| Constant | Current | Nusa |
|---|---|---|
| `SIZE_EXPANDED` | (500, 164) | (420, 140) |
| `SIZE_LIVE` | (200, 26) | (300, 34); media only (see A4) |
| `SIZE_OSD` | (260, 34) | (320, 36) |
| `SIZE_PROMPT` | (420, 64) | (310, 60) |
| `SIZE_TOAST` | (380, 64) | (310, 60) |
| `SIZE_COLLAPSED` (new) | — | (150, 30): the non-mascot idle pill (battery + clock). `mascot::SIZE` is already 150 × 30. |
| `SIZE_PEEK` (new) | — | (160, 34): hovered, waiting for the expand delay |
| `SIZE_NUB` (new) | — | (44, 4): shown for about 1.25 s after every collapse |

Keep `SIZE_IDLE` (112, 14) only for `settings.minimal` until Nusa's minimal size is checked.

The drag swell already in `retarget()` (×1.018 width, ×1.035 height) matches Nusa's W × 1.018 / H = 144.9. Optionally add the drop bounce: `W *= 1 + 0.035p`, `H *= 1 − 0.06p`, where `p` is a spring set to damping 7.7 on drop.

**A2. Per-transition size springs** (`retarget()`)

Before calling `self.w.set()` and `self.h.set()`, call `tune()` (new, see D1) on both:

| Transition | k / c |
|---|---|
| Popup (Toast / Prompt) to or from collapsed / idle / nub | 110 / 15.5 |
| Collapsed → nub | 200 / 29 |
| Anything else | 230 / 19 (today's `preset::DEFAULT`) |

**A3. Hover intent on expand**

Brim currently expands on the first `WM_MOUSEMOVE` (`mouse_move()` sets `hover = true` and then calls `retarget()`).

1. Add `const T_EXPAND: usize = 5;` and a stage enum: `Collapsed | Peek | Expanded | Nub`.
2. In `mouse_move()`:
   - From Collapsed: target `SIZE_PEEK`, `SetTimer(T_EXPAND, 250)`.
   - From Nub: wiggle (`tune((230.0, 9.0))` on `w` and `h`, then `w.v += 260.0`, `h.v += 70.0`), then `SetTimer(T_EXPAND, 160)`.
   - From the live media pill: expand at once.
3. In `on_timer(T_EXPAND)`: kill the timer. If `cursor()` is still over the pill, set `hover = true` and call `retarget()`.
4. In `mouse_leave()`, while in Peek: kill `T_EXPAND` and go back to the collapsed size.

The OSD and prompt paths are unchanged.

**A4. Immediate collapse through the nub**

1. In `mouse_leave()` and `collapse_check()`: replace the 250 ms `T_COLLAPSE` delay with an immediate check (or about 16 ms). Keep the `keep_open()` and still-over-pill re-check loop as it is.
2. In `on_timer(T_COLLAPSE)`, when collapsing: target `SIZE_NUB` with 230/19, then `SetTimer(T_UNNUB, 1250)` (new id).
3. On `T_UNNUB`: kill the timer and retarget to the idle size.
4. Clamp drawn height at ≥ 0. The 230/19 spring dips below 0 on the way to 4, and Nusa shows the same dip.

Then fix live versus collapsed:
- A running pomodoro alone must **not** select `SIZE_LIVE`. It stays at `SIZE_COLLAPSED` with a mini timer (B11).
- `live()` → `!minimal && media.is_some()`. Use a separate `pomodoro.running()` check for the mini timer.

**A5. Page carousel**

1. Replace `page_t: Spring` (0→1, `preset::CRITICAL` 420/41) and `page_dir` with `page_pos: Spring`, preset (240, 28). That preset is fitted to the live timings, not traced.
2. In `set_page(i)`: set the target to the unwrapped index nearest the current target, i.e. `target + ((i − target + 2.5).rem_euclid(5) − 2.5)`. Don't reset `x` to 0.
3. Update the `springs()` array to match.
4. Drawing changes are in B9.

**A6. Button scale springs** (new)

1. Store `scales: RefCell<Vec<(Hit, Spring)>>` (on `Canvas` or `App`).
2. Each frame in `frame()`, before stepping, set each control's target:
   - `0.92` if `press == Some((h, ..))` and `hot == Some(h)`
   - `1.08` if `hot == Some(h)`
   - `1.0` otherwise
   Then step it with the other springs.
3. Make `press` readable: add `pub fn pressed(&self, h: Hit) -> bool`.
4. Drop entries that have settled at 1.0 and were not drawn this frame.
5. Preset: unmapped. Start at (500, 16) and compare against `look\n05-pomo-hover-*.png` and `n26-pomo-press-focus.png`.
6. These springs count for `animating()`.

**A7. `update_region()`**

Today it is `CreateRoundRectRgn` of the pill. The region must now include:
- **The ears:** `x − e` to `x + w + e` along the top.
- **The shadow while it is visible:** add 36 DIP to each side and 42 DIP below when `fade > 0.01`.

`CreateRoundRectRgn` cannot express the concave ears. Use a rect region of that bounding box, or build the path with `BeginPath` / `PathToRegion`.

Open question: can you click through Nusa's shadow band? Click under the expanded Nusa panel's shadow to check. If you cannot, accept that the band eats clicks while expanded.

**A8. Timers and strings**

- `TOAST_MS` 4000 → 4500 (Nusa notification popups show for 4.5 s).
- `clock_strings()`: date picture `"ddd d MMM"` → `"ddd d MMM yyyy"` (Nusa shows "Fri 23 Oct 2026").

### B. `draw.rs`

**B1. Layout constants**

| Constant | Current | Nusa |
|---|---|---|
| `PAD` | 36 | 44 (content runs EL + 44 … ER − 44) |
| `MID_Y` | 90 | 70 (arrow centre) |
| `X0` (new alias) | — | `EL`. Every Nusa page coordinate in §5 is `EL + x`. |

**B2. `pill()`: Nusa outline**

`pill()` returns `r = (h·0.5).min(26)`. Replace it with:

```
t = clamp((h − 30) / 110, 0, 1)
r = min(14 + 18t, h/2, w/2)
e = min(10 + 12t, h − r)
```

Return `e` as well. Add `fn panel_path(x, w, h, r, e) -> ID2D1PathGeometry`, building the outline from §4.2: concave quarter-arcs centred at (x − e, e) and (x + w + e, e), and convex r arcs at the bottom.

In `draw()`, replace `self.fill(rect(x, -r, w, h + r), r, black)` with:
1. The shadow (B3).
2. `FillGeometry(panel_path, black)`.

Keep `PushAxisAlignedClip(rect(x, 0, w, h))` for content.

**B3. Shadow (new `fn draw_shadow(x, w, h, r, t)`)**

1. `fade = smoothstep((t − 0.35) / 0.65)`. Skip it if `fade ≤ 0.01`.
2. For i in 0..10:
   - `d = 3 + 3.6i`
   - Rounded rect from (x − d, −r − d) to (x + w + d, h + d + 2 + 0.5i), radius `r + d`
   - Black at alpha `(1 − i/10)^1.4 · fade · 0.075`
3. Draw it before the panel fill. `fade` is 0 at h ≤ 68.5, so the shadow never appears on the collapsed pill or on popups.

**B4. Colour constants**

These are white-alpha unless noted.

| Constant | Current | Change |
|---|---|---|
| `CHIP` | 0.11 (#1C1C1C) | **0.09** (#171717): unselected pill fill |
| `DISC` (new) | — | 0.10 (#191919): round buttons, reset, art placeholder, to-do pills |
| `SELECTED` (new) | — | 0.20 (#333333): selected chip; replaces `Style::Tint(mode colour)` on mode chips |
| `ARROW` (new) | — | 0.28 (#474747): nav and back discs, volume track, inactive water dot |
| `DIM` | 0.18 | Split it up. Tracks and toggle off → `TRACK` 0.16 (#292929). Inactive page dots → `DOT_OFF` 0.45 (#737373). |
| `GREY` | 0.6 | Keep for secondary labels |
| `MUTED` (new) | — | 0.55 (#8C8C8C): units, popup subtitles |
| `HINT` (new) | — | 0.50 (#808080): hints, axis labels, sizes |
| `DISABLED` (new) | — | 0.35 (#595959) |
| `LABEL` (new) | — | 0.92 (#EDEDED): pill labels |
| `ROW_LABEL` (new) | — | 0.85 (#D9D9D9) |
| `RED` | (255, 98, 86) | Split it up. `PLAY_RED` #FF4F4F. `BATTERY_LOW` #FF453B. `TIMER_TRACK` #FF4F4A at 0.16. The ring uses a gradient (C3). |
| `GREEN` | (92, 210, 120) | Split it up. `BATTERY_GREEN` #21FF54. `TODO_GREEN` #30C759. |

**B5. `pill_button()`**

1. **Hover.** Remove the hover colour change (`Plain` 0.11 → 0.2; `Tint` 0.62 → 0.8). Instead, scale the whole button (fill, icon and label) by its spring from A6, about its centre. Compose `Matrix3x2::scale(s) about centre × current transform` so it still works inside the sliding page. Clamp `s` to [0.85, 1.15]. Keep the hit rect unscaled.
2. **`Style::Tint(c)`:** draw solid `c` at alpha 1. Nusa's tinted pills are opaque (#FF4F4F, #0D4580, #40B854).
3. **Add `Style::Selected`** (fill `SELECTED`, label `LABEL`).
4. **Add `Style::Active { bg, fg }`**, used for:
   - To-do active pill: #0F2B17 / #30C759
   - Prompt Start: #05401A / #30FF5C
   - Save: #40B854 / #081F0D
5. **`Style::Ghost`:** fill 0.05 → `DISC`; text 0.3 → `DISABLED` 0.35.
6. **Label:** `fonts.label` (600/11.5) → 400/11.5 at 0.92 alpha.
7. **Icon and label layout:**
   - Today: icon at x0 + 7, label at x0 + 20, group centred.
   - Nusa: glyph centred at chip.left + 14, label starting at chip.left + 26, so the content is left-aligned.
   - Use Nusa's layout for pills with an icon.

**B6. `round_button()`**

1. Remove the hover alpha bump (+0.12) and the 0.85 darken. Use the scale spring instead.
2. Default fill `DISC`.
3. Glyph size: today `radius · 0.62`. Re-check it against Nusa's discs:
   - Arrow r 8.65: chevron about 9 tall.
   - Reset r 12: glyph about 14 tall.

**B7. `toggle_switch()`**

- **Off:** track `TRACK` (0.16), knob white (today it is (220, 222, 228)), glyph #8C8C8C.
- **On:** track #2699FF solid (today it is `tint` at 0.7).
- **Size:** callers pass 34 × 20 (water uses 40 × 22 today). Knob radius = 10 − 2.5.

**B8. `draw_clock_header()` and `draw_battery()`**

Replace the right-aligned group anchored at `CR` with fixed positions:

| Element | Value |
|---|---|
| Battery ring | Centre (EL + 146, 18), Ø 18.7 (radius ≈ 8.2, stroke ≈ 2) |
| Date | Starts at EL + 163, centre y 18. 400/13 in **WHITE** (today `GREY`, `body` 12.5). |
| Time | Date end + 8, bold 13 (today `fonts.osd` 600/12.5) |

In `draw_battery()`:
- **Colour:** today `GREEN` on AC, `RED` at or below `LOW`, `WHITE` otherwise. Change it to #21FF54 always, and #FF453B below 21% (`power::LOW` = 20 already fits).
- **Track:** today `DIM`. Change it to `TRACK`.
- **Charging glyph:** a white filled bolt, drawn as your own path rather than the outline glyph E945.

The same ring and clock appear in the collapsed pill (B11). Optionally morph them between the two states with the expansion spring.

**B9. `draw_expanded()`: carousel and chrome**

1. Delete the `off = (1 − t)·26·page_dir` and `alpha = t.max(0.15)` logic.
2. For each page `i` with `|offset_i| < 1`, where `offset_i = wrap(i − page_pos.x + 2.5, 5) − 2.5`:
   - Set `off_x = offset_i · 90`.
   - Set `alpha = base · (1 − |offset_i|)`.
   - Set the translation and draw that page.
   Two pages draw during a change. Register hits only for the page with `|offset| < 0.5`.
3. Titles: `draw_title()` x `CL` → `EL + 15`, rect `(x, 7, 220, 24)` (centre y 19). Back button: disc at (EL + 30, 19), r 9, `ARROW`; title at EL + 46. The second-word gap stays 4.
4. Arrows: `round_button(PageBack, EL + 17, MID_Y, 11, CHIP)` → `(EL + 21.65, 70, r 8.65, ARROW)`. The right one mirrors it at `ER − 21.65`.
5. Dots: `(dot 4, gap 6, wide 14)` and `y = h − 10` → inactive Ø 4 at `DOT_OFF`, active 15 × 4 white, pitch 8, `y = 133`. Lerp the active width between the two pages by the carousel fraction, so the pill width animates.

**B10. `draw_media()`**

Remove the "Now Playing" title; Nusa's media page has none. Always draw the full layout, disabled when nothing plays, instead of the "Nothing playing" empty state:

| Element | Current | Nusa |
|---|---|---|
| Art | `rect(CL, 40, 88, 88)`, r 12 | `rect(EL + 44, 12, 62, 62)`, r 10. Placeholder `DISC` + note glyph at 0.38. Press scale 1 − 0.08·press. |
| Title | x = art + 16, y 40 | x EL + 122, centre y 47, `fonts.title`. Title change: 9 DIP slide cross-fade. |
| Artist | y 61, `GREY` | x EL + 122, centre y 62, 0.45 |
| Lyric / album line | Present | No equivalent in Nusa's layout. Keep it or drop it (owner decision). |
| Progress | `tx … CR`, y 106, `DIM` / `WHITE` | EL + 96 → EL + 318, centre y 91, h 4 (6 when hot). Track white 0.3 × (0.35 + 0.65·hover). Fill white. |
| Elapsed | `fonts.small` under the bar | Left at EL + 44, centre y 91, new `fonts.value` 400/17. `GREY`, or `DISABLED` with no media. |
| Remaining | `fonts.small` under the bar | Right-aligned at EL + 376, centre y 91, same font and colour |
| Transport | mid ± 46, y 129, hover circle 0.14 | Centres EL + 162.5 / 210 / 257.5, y 118. No hover circle; scale spring instead. `DISABLED` with no media. |
| Lyrics toggle | — | Add at ≈ (EL + 75, 118). Off = 1.5 stroke at 0.75; on = filled. |

**B11. `draw()` and `draw_live()`: collapsed pill and live pill**

New `fn draw_collapsed()` for the 150 × 30 non-mascot pill:
- Battery ring at pill.left + 20, y 15.
- Clock centred, bold 16.
- If the pomodoro runs, a mini timer disc at pill.left + 130: #290D0D at 0.9, with a red (#FF453B / #FF4F4F) fill level.

`draw_live()`, media only, 300 × 34:
- Glyph or art at left + 20, y 17, scale 0.6, white 0.5.
- Title centred at left + 158, y 17; fallback at 0.55.
- The EQ bars can stay, in the accent colour.
- Remove the pomodoro ring and the red right-aligned clock from the live pill.

**B12. `draw_osd()`** (320 × 36)

| Element | Current | Nusa |
|---|---|---|
| Glyph | left + 8 … 36 | Centred at left + 24, y 18 |
| Label | left + 42 | left + 50 |
| Level bar | left + 42, h 4, `DIM` track | left + 50 → left + 296, h 6, r 3. Track `ARROW` (#474747), fill white. |
| Number (volume) | `osd_text` at right | Remove it; Nusa shows none |
| Value word (Caps etc.) | — | Right-aligned in left + 262 … 296. Caps "On" #21FF54; Off `MUTED`. On change, roll vertically by 12 DIP (old up and out, new up and in). Brim's OSD text "Caps Lock on" becomes label "Caps Lock" + value "On". |
| Label change | — | Slide 7 DIP while cross-fading |
| Fade-in | — | `(a − 0.35)/0.65` |
| Rubber band | — | Past the limit: shift 14·overshoot, height −22% |

**B13. `draw_prompt()` and `draw_toast()`** (310 × 60)

`draw_prompt()`:
1. **Icon.** Replace the 34 × 34 tinted tile (r 10, tint 0.22) with:
   - An icon circle at (left + 35, 30).
   - A static inner ring r ≈ 20 in a dark tint of the accent: to-do #16632F; water a dark #4DBDFF.
   - A pulse ring: radius 14 + 15e, alpha 0.8·(1 − e), period 1.35 s, `e = 1 − (1 − fmod(t, P)/P)³`.
2. **Text.**
   - Title at left + 64…70, centre y ≈ 22, 600/15 white (today `fonts.osd` at y 13).
   - Subtitle at y ≈ 40, 400/11.5, 0.55.
3. **Buttons.** Today 76 × 28 with gap 6. Change to:
   - Primary: about 53 × 31, `Style::Active` (Start #05401A / #30FF5C, bold label).
   - Secondary: about 52 × 31, white 0.15 (#262629).
   - Gap 7, right margin 12.
4. **Timer-end variant:** dismiss disc r 16 at left + 208, #4A1212, × arms 5 at stroke 2.4 in #FF5952; action pill left + 232 → 292.
5. **Fade-in:** `clamp((a − 0.4)/0.6)`.

`draw_toast()`:
- Title 600/15 and body 400/11.5 at 0.45, at left + 64.
- Optional right text right-aligned at left + 288.

**B14. `arc()` / `arc_geometry()`**

Today these only start at 12 o'clock and take a colour. Add `arc_from(cx, cy, r, start_deg, sweep_deg, width, brush)` that takes any `ID2D1Brush`, so gradient brushes can be passed. The water gauge needs start 135°, sweep 270°·frac.

### C. `gfx.rs`

**C1. Font family**

`"Segoe UI Variable Text"` / `"Segoe UI Variable Display"` → `"Segoe UI"` for all text formats (stretch normal, en-us; already set). Keep `Segoe Fluent Icons` for Brim's own glyphs.

**C2. Text formats** (`Fonts::new`)

| Field | Current | Change |
|---|---|---|
| `title` | 600/15 | Keep size and weight (family change only) |
| `body` | 400/12.5 | 400/13 |
| `small` | 400/10.5 | 400/11.5 (subtitles) |
| `label` | 600/11.5 | 400/11.5 |
| `tiny` | 400/9.5 | Keep (shelf size, settings note) |
| `osd` | 600/12.5 | Keep for lyrics. Add `clock_small` 700/13 for the header time. |
| `clock` | 600/34 | Remove. The countdown uses `big`. |
| `big` | 700/30 Display | 700/30 Segoe UI (countdown, water amount) |
| `value` (new) | — | 400/17 (media times) |
| `counter` (new) | — | 700/42 (to-do "0/1") |
| `pill_clock` (new) | — | 700/16 (collapsed clock) |
| `shelf_name` (new) | — | 600/10.5 |
| `osd_label` (new) | — | 400/10–11.5 (caps label; see §9) |

**C3. Gradients** (`Fx`)

Add these to `Fx`. The `stops()`, `linear()` and `radial()` helpers already exist.

| Brush | Stops | End points (set per frame) |
|---|---|---|
| `timer_ring` | #FF7361 → #F02642 | Ring bbox top-left → bottom-right |
| `water_ring` | #66E0FF → #0F75FF | Gauge bbox, rotated with the arc |
| `goal_chip` | #62DBFF → #127AFF | Chip left → right |

`DRAG_STOPS` already equals Nusa's shelf glow stops.

Flag for the owner: `IDLE_STOPS` and the eye `halo` in the uncommitted `gfx.rs` are Nusa's exact mascot-struct gradient stops (#1ABDFF / #2970FF / #754CFF; #8CD9FF@.55 / #59A6FF@.15 / #4C8CFF@0). Confirm that's intended, given the own-mascot rule.

**C4. Stroke style**

`round_caps` sets only the caps. Add `lineJoin: D2D1_LINE_JOIN_ROUND` to match Nusa's shared stroke style.

### D. `spring.rs`

**D1. New methods:**
- `pub fn tune(&mut self, (k, c): (f32, f32))`, which wakes a settled spring.
- `pub fn kick(&mut self, dv: f32)`.

**D2. New presets:**

| Preset | k / c | Note |
|---|---|---|
| `POPUP` | 110 / 15.5 | |
| `NUB` | 200 / 29 | |
| `WIGGLE` | 230 / 9 | |
| `PAGE` | 240 / 28 | Fitted |
| `BUTTON` | 500 / 16 | Candidate |
| `WATER_LEVEL` | 293 / 78 | |
| `VIEW_FADE` | 420 / 41 | Settings cross-fade, done by about 200 ms |

### E. `pomodoro.rs` (`draw_focus()`)

| Element | Current | Nusa |
|---|---|---|
| Title (in `draw_expanded()`) | "Focus" + "Timer" | "Pomodoro", no accent word (owner may keep Brim's wording) |
| Ring centre / r / stroke | (CL + 50, 92), r 40, stroke 6 | (EL + 80, 74), r 32, stroke 6.5 |
| Ring track | `tint` at 0.2 | #FF4F4A at 0.16 |
| Ring arc | Flat `tint` | `fx.timer_ring` gradient (C3) |
| Glow | Only while running: widths 17 / 11 at 0.06 / 0.12 as full rings | Always on, along the arc: widths 18.5 / 13.5 / 10 / 6.5 at 0.07 / 0.11 / 0.18 / 1.0, round caps |
| Centre glyph | `icon_huge` 26 | About 30–33 |
| Countdown | Left at CL + 112, y 38, `fonts.clock` 600/34 | Centred at (EL + 265, 50), `big` 700/30 |
| Sub-label | Left at tx + 2, y 84, `body` `GREY` | Centred at (EL + 265, 76), `body` 13 at 0.6 |
| Reset | (CR − 74, 62), r 16, `CHIP` | (EL + 330, 50), r 12, `DISC`, glyph rotated 40° |
| Play | `round_button` r 21 at (CR − 22, 62), `tint` | A **pill** at EL + 239, y 92, 54 × 28, r 14, solid #FF4F4F, white glyph |
| Mode chips | 3 chips 88 × 26 at y 114, pitch 94: Focus / Short break / Long break, `Style::Tint(m.color())` when selected | Two chips at y 92, h 28, r 14: Short Break (EL + 145, w 85) and Focus Time (EL + 302, w 83). `Style::Selected` when current, `Plain` otherwise. Glyph at x + 14, label at x + 26. |

- **No Long Break chip in Nusa.** Brim's automatic long break after `ROUNDS` stays as it is (behaviour decision). If you keep a Long chip, the row overflows the 44 DIP gutter.
- **`Mode::color()`:** Nusa only shows red. Use red for Focus. Break colours are an owner decision; at minimum, stop tinting the selected chip.

### F. `water.rs`

**F1. Constants**

| Constant | Current | Nusa |
|---|---|---|
| `BLUE` | (80, 170, 255) | `ACCENT` #4DBDFF (title word, text) |
| `DROP` (new) | — | #66DBFF |
| `DRINK_BG` (new) | — | #0D4580 |
| `BELL_ON` (new) | — | #2699FF |
| `GAUGE_TRACK` (new) | — | #212124 |
| `CARD_BG` (new) | — | #0F1926 |
| `CARD_DIV` (new) | — | #252E3A |
| `CHIP_TEXT` (new) | — | #051A2E |
| `SLATE` (new) | — | #666B75 |

**F2. `draw_water_main()`**

| Element | Current | Nusa |
|---|---|---|
| Title word | "Tracker" `BLUE` | `ACCENT` (Nusa's word is "Reminder"; keep Brim's word if preferred) |
| Amount | `rect(CL, 34, …)` `big` | Left at EL + 44, centre y 47, `big` |
| Unit | `body` `GREY` | 0.55, centre y 53 |
| Bell toggle | `rect(CL + 190, 44, 40, 22)` | `rect(EL + 162, 37, 34, 20)` (B7) |
| Status line | y 76, `small` `GREY` | x EL + 44, centre y 71, 0.55. Render the % in white semibold. |
| Progress | `rect(CL, 98, 230, 5)` r 2.5, `DIM` / `BLUE` | EL + 44 → EL + 196, centre y 85, h 4. Track white 0.13. Fill: live shows `SLATE` at 3%; use `BELL_ON` above that if preferred (unverified). |
| Drink | `(CL, 112, 98 × 28)` `Tint(BLUE)` | `(EL + 44, 98, 59 × 26)` `Tint(DRINK_BG)`, drop glyph `DROP` |
| Settings | `(CL + 106, 112, 104 × 28)`, gear | `(EL + 109, 98, 70 × 26)` `DISC`, sliders glyph |
| Divider | `CL + 248`, y 42 + 100, `FAINT` | EL + 206, y 36 → 120, white 0.12 |
| Sub-dots | (CR − 20 + 10i, 40), r 3 / 2.5, `WHITE` / `DIM` | About (EL + 359 + 9i, 41), Ø 4, #E5E5E5 / `ARROW` |
| Gauge | Full ring at (rx + rw/2, 92), r 38, stroke 7, `DIM` / `BLUE`, from 12 o'clock | Centre (EL + 293, 78), r 33, stroke 6. Track `GAUGE_TRACK` 270° from 135°. `fx.water_ring` arc over 270°·frac. End dot r 5.2 + glow (B14). % text centred. |
| Chart | Solid `FAINT` grid; columns white 0.05; `BLUE` bars; labels `GREY` | Dashed grid white 0.21 (reuse the shelf's `dash_style()`); columns white 0.06; labels `HINT` with "ml" on the 0 label; right panel clipped to EL + 204 … 382 |
| Level animation | — | Animate `taken` with a 293/78 spring |

**F3. `draw_water_settings()`**

| Element | Current | Nusa |
|---|---|---|
| Title | "Water settings" | "Settings" with back disc (B9) |
| Rows | `CL` x, y 52 / 87 / 122, `osd` `WHITE` | x EL + 22, centre y 51 / 81 / 111, 13 at `ROW_LABEL` |
| Steppers | `round_button` r 11, `CHIP`, at CL + 54 | r 10.65, white 0.12. Bottle: − EL + 85, value centred EL + 124, + EL + 162. Hours: − 85 / value 124 / + 162, "to" at 184, − 206 / value 244 / + 281. |
| Note | x CL + 178, `small` `GREY` | x EL + 180, `tiny`, `HINT` |
| Goal chips | 58 × 26 at CL + 54 + 64i, `Tint(BLUE)` | 49 × 24, r 12, at EL + 75 + 56i, y 69. Selected: `fx.goal_chip` with `CHIP_TEXT`. Unselected: `DISC` with text 0.91. |
| Card | `CL + 332`, y 38, h 70, r 12, `BLUE` at 0.12 | (EL + 306, 36), 92 × 62, r 11, `CARD_BG`. Number `DROP` bold ≈ 20 at y 53. "reminders" `HINT` at y 67. Divider `CARD_DIV` at y 76. "N refills" at y 89 with N bold in `DROP`. |
| Reset | 26 tall at y 114 | (EL + 306, 104), 92 × 18, r 9, `DISC`, trash glyph, left-aligned label |

**F4. View transition**

Today `View::Main ↔ Settings` swaps instantly. Add `view_t: Spring` (420/41) and cross-fade in place, drawing both views with alphas `(1 − v)` and `v`. No slide.

### G. `todo.rs`

**G1. Constants**

| Constant | Current | Nusa |
|---|---|---|
| `ROW_H` | 21 | 28 |
| `LIST_TOP` | 62 | 36 (card top 32 + 4) |
| `ROWS` | 4 | 3 |
| Green | `GREEN` (92, 210, 120) | `TODO_GREEN` #30C759 |

Add: `CARD = rect(EL + 196, 32, 180, 92)`, r 18, fill #131313.

**G2. `draw_todo_list()`: two-column layout**

Today: Add/Edit chips right-aligned at y 37, then a full-width list or empty state.

Left column:
- Counter `"{done}/{total}"` at EL + 44, centre y 50, `fonts.counter` white.
- Caption at EL + 44, y 80, `body` 0.6. Brim's own wording is fine.
- Add pill `(EL + 42, 92, 73 × 30)`, r 15. Edit pill `(EL + 120, 92, 71 × 30)`.
  - Fill `DISC` (#1A1A1A).
  - In edit mode or while the form is open: `Style::Active { #0F2B17, TODO_GREEN }`.
  - Leading glyph r 6.5 at x + 14.5.
  - Remove the "Done" tint chip and the ghost Edit.

Right column:
- Draw the list inside `CARD`, clipped to it.
- Remove the summary text and the 64-wide progress bar (Nusa's counter replaces them).

**G3. `draw_task()`**

| Element | Current | Nusa |
|---|---|---|
| Row band | `CL…right` | EL + 200 → EL + 362, r 10, `DISC` (#1A1A1A); done rows #0F2B17 |
| Edit mode | `FAINT` band on hover | Rows #181818 with a 1 px #383838 border |
| Checkbox | r 6.25 at CL + 10, `GREY` / `GREEN` | r 7 at EL + 214, outline 0.62 (#9E9E9E). Checked: filled `TODO_GREEN` + white check. |
| Title | x CL + 26 | x EL + 226, `body` white, upper line (≈ row top + 10) |
| Time | Right-aligned on the same line | Second line (≈ row top + 21), `small`, 0.62. 28-tall rows need two lines. |
| Done text | Alpha 0.38 | ×0.82 alpha, with the strike line kept |
| Delete disc | `RED` 0.7 | #E63833 |
| Scrollbar | `CR − 3` | EL + 370 → 373, r 1.5 |

**G4. `draw_todo_form()`**

Move the form inside `CARD` and keep the left column visible.

| Element | Current | Nusa |
|---|---|---|
| Title field (`title_box()`) | `rect(CL, 40, CR − CL, 28)`, bg 0.07, green edge | `rect(EL + 202, 40, 168, 26)`, r 9, #080808. Border white 0.22 (unfocused) / 0.85 (focused) at 1.5. Placeholder 0.37. |
| Time field (`time_box()`) | `rect(CL, 76, 120, 28)` | `rect(EL + 202, 69, 168, 24)`, #212124, clock glyph at left + 16 |
| Cancel | `(CR − 178, 114, 86 × 28)` | `(EL + 202, 99, 81 × 21)`, #212126 |
| Save | `(CR − 86, 114, 86 × 28)` | `(EL + 289, 99, 81 × 21)`, `Style::Active { #40B854, #081F0D }`; `Ghost` when invalid |
| Hint and keys lines | Present | Nusa has none (no room). Show errors by turning the field border red. |

**G5. Empty state**

Today: a full-width ring + "Nothing planned yet" + hint. Change it to a centred group in `CARD` at (EL + 286, 66): a 34 rounded square, r 17, #404245, with an icon in #40B854. A one-line caption below is optional.

### H. `shelf.rs`

**H1. Constants**

| Constant | Current | Nusa |
|---|---|---|
| `TILE_W` | 64 | 62 |
| `THUMB` | 44 | Keep |
| `VISIBLE` | 6 | 5 |
| `PITCH` | Computed | ≈ 68 (first tile centre at EL + 75) |
| `TILE_Y` | 58 | 27 (hover tile top) |
| `THUMB_Y` | 63 | 37 |
| `STRIP` | `CL…CR × 52…142` | EL + 41 → EL + 383 × 27 → 124 |
| `ACCENT` | Orange (255, 184, 77) | Drop it. Nusa's drag state is blue (the `fx.rs` drag glow) plus the drop-zone border in H4. |

**H2. Header**

1. Remove the "N items · Click to open, drag out to use" line and the right-side 66 × 18 Clear chip.
2. Add the Clear chip right after the title: `rect(EL + 59, 11, 39, 16)`, r 8, white 0.13. Label "Clear" at 0.8, about 10 regular, no icon.
3. When confirming: `Style::Active { #E63833 at 0.2, white }`, or keep Brim's "Sure?" text.

**H3. `draw_tile()`**

| Element | Current | Nusa |
|---|---|---|
| Hover cell | `rect(x, TILE_Y, 64, 82)`, r 10, 0.08 | About `rect(x − 2, 27, 66, 88)`, r 12, 0.08 (#141414). Also scale the tile by its spring (A6). |
| Name | Two lines, 0.85, `small` | One line with ellipsis at centre y 93, `shelf_name` 600/10.5, 0.95 |
| Size line | — | Add at centre y 106, `tiny` 400/9.5, `HINT`. Format like "2.7 MB" / "11 KB". Needs the file size in `Tile`. |
| Badge | Black r 9.5 + `round_button` r 8 (78, 78, 84), `RED` when hot, at the thumb corner | #4D4D52 r 8 with a white ×, at the hover tile's top-right corner (≈ x + 56, y 32). No colour change on hover; scale instead. |
| Dragged-out item | — | 0.3 alpha while dragging |

**H4. `draw_shelf_empty()` and the drag-over outline**

Replace the dashed `DIM` / orange zone (`rect(CL, 40, …, 100)`, r 14) and the orange drag-over outline with:
- **Zone:** `rect(EL + 44, 33, 336, 90)`, r 16.
- **Fill:** black 0.55 + white `(0.03 + 0.05·hover)`.
- **Border:** solid, white `(0.28 + 0.5·hover)`. `hover` is a drag-over spring.
- **Tray icon bounce:** `(1.5·sin + 6h − 2)`.
- **Text:** the two title texts cross-fade with a ±5 DIP slide; hint at +14, 0.45.

### I. Out of scope or other owners

- **`mascot.rs`:** the mascot art, sleep and idle switch. Nusa's only relevant facts are the switch to the mascot after about 30 s idle and the fade of its glow as the panel grows.
- **`fx.rs`:** being written by another agent. Its drag glow already uses Nusa's g3 stops. For the shelf glow alphas, ripples and cursor spot, the exact parameters are in §2.

### J. How to verify

Compare against `X:\Soft\NusaSetup\look\sbs-1…12-*.png`. Recapture Brim with the same helper scripts in `look\` (e.g. `peek.ps1`), and the same frame timings used for the `strip-*` images (expand, collapse, page change).

Targets:
- Expanded panel 630 × 210 px at 150% scale.
- Page offsets 60 / 45 / 25 / 7 DIP at 40 / 90 / 150 / 250 ms.
- Collapse reaches the 44 × 4 nub by about 450 ms.
