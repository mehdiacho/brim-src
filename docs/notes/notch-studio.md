# Notch studio

Roadmap §1: a place to design the notch's shape and pick what it shows. Written 2026-10-27
(session `23194920`), before building it.

## How it opens

A **Studio page in the open panel**, the last tab (after Notifications, so saved page numbers keep
their pages), plus a tray item, "Notch studio…", that opens the panel on it and holds it open
for a few seconds while the pointer gets there.

Why a page and not a window of its own:
- The notch is already the canvas. A page needs no second window, no focus or z-order juggling,
  and it moves with the notch to any edge.
- The open panel hides the resting bar it edits, so the page draws a **true-size preview** of the
  resting bar (its outline and what it shows) at its top. Every change shows there at once, and
  the real bar springs to it when the panel closes.
- The page is small (500 × ~100 DIPs of room), so it has two views, picked by two chips beside
  the title: **Shape** and **Modules**.

## Shape controls

Built on what `shape.rs` and the tray already have; nothing about the outline's maths changes.

| Control | Setting | Range |
|---|---|---|
| Shape | `shape` (Pill / Half-sun) | as today |
| Width | `bar_width` (the tray's slider) | -20 … +60 DIPs, step 10 |
| Height | `bar_height` (new) | -6 … +10 DIPs on the bar's 26, step 2 |
| Corners | `corner` (new): a radius in DIPs, or the `Roundness` preset | Preset, 0 … 18, step 1 (half the bar's height at most) |
| Ears | `ears` | on / off |

- `corner` is -1 for "use the preset" (Soft / Round / Full, the tray's Corners choice). A number is
  the bar's corner radius; bigger outlines (the open panel, popups) grow it the way Round grows
  (14 → 32), so a square bar gives a squarish panel too. Picking a preset in the tray clears it.
- Height moves the bar's height (`draw::bar_h()`), and with it the live notch and the timer row
  under it. The open panel and the popups keep their sizes.
- The half-sun has no bar, so modules don't show on it (it shows the mascot and the art). The
  Shape view says so.
- Every control is a stepper or a chip; each click saves and retargets the springs, so the notch
  morphs to it like any other change.

## Modules

A module is something small the bar can show beside the battery and the clock.

```rust
pub trait Module {
    /// Called once a second, and only while it's on and Brim isn't hidden. True when what it
    /// shows changed, which is the only time the notch redraws for it.
    fn poll(&mut self) -> bool;
    /// What it shows now: runs of text, each bright or dim.
    fn face(&self) -> Face;
    /// The widest it will be, so a number ticking over doesn't make the bar breathe.
    fn room(&self) -> Face { self.face() }
    /// Its own settings, as `key=value` pairs saved in settings.txt (`mod.<kind>.<key>=`).
    fn save(&self, prefs: &mut Prefs) {}
}
```

- `Kind` (an enum) names each module, makes it (`Kind::make(&Prefs) -> Box<dyn Module>`) and gives
  its name. The order of `Kind::ALL` is the Modules view's order.
- **Slots.** Each module is Off, Left (before the battery) or Right (after the clock, before the
  record). Saved as `modules=stopwatch:right,system:left`. Within a slot they keep that order.
- **Size.** The bar measures `room()` (glyph runs in the icon font, text in the body font) and
  sizes itself from it, like the battery and the clock. The module draws its `face()` in that
  space, left-aligned.
- **Modules win over the mascot** (Mehdi, 2026-10-29). While any module is on, the resting bar
  shows the modules and the mascot stays hidden; the mascot shows only when none is on. The
  half-sun keeps its mascot, since modules don't draw there.
- **Off costs nothing.** An off module has no object at all: `Modules` holds a
  `Box<dyn Module>` only for the ones on, made when turned on and dropped when turned off. No
  timer, thread or handle is left behind.
- **No idle redraws.** Modules never animate. They're polled from the existing 1 s tick and set
  `dirty` only when their text changes (the stopwatch shows whole seconds, CPU and network
  round to a step). Brim's `CONTINUOUS` switch is still on in this branch; with it off (the
  performance work), the modules add at most one frame a second, and none while nothing changes.
- **Network fetches** (calendar, weather) run on a throwaway thread, like the lyrics, and leave
  their result in the module's inbox, which its next `poll` picks up. They start only while
  their module is on, and dropping the module drops the inbox.

### First modules

| Module | Shows | Source |
|---|---|---|
| Stopwatch | `12:34` (h:mm:ss past an hour); start/pause and reset on the Modules view | `Instant`; elapsed and start time saved, so it survives a restart |
| CPU & RAM | `CPU 12%  RAM 48%` | `GetSystemTimes` deltas; `GlobalMemoryStatusEx` |
| Network | `↓1.2M ↑80K` per second | `GetIfTable2`, hardware interfaces that are up, octet deltas |
| Calendar | `in 12m Standup`, `14:00 Review`, `Now Standup` | an iCal (.ics) link the user pastes: Google's or Outlook's "secret address", no sign-in. Fetched every 15 min |
| Weather | `12° Rain` | Open-Meteo, which needs no key: its geocoder turns a typed place into a spot once, then the forecast is fetched every 30 min |

- **Calendar without a sign-in.** Windows' own appointment store
  (`AppointmentManager`) is empty for most people now (the new Outlook doesn't fill it) and needs
  the package's `appointments` capability, so an iCal link is the way. The parser handles folded
  lines, `TZID` (read as local time), `Z` times, all-day events (skipped: next-up is about timed
  ones), cancelled events, `RRULE` (DAILY, WEEKLY with BYDAY, MONTHLY by day or nth weekday,
  YEARLY; INTERVAL, COUNT, UNTIL), `EXDATE` and moved occurrences (`RECURRENCE-ID`). It looks a
  week ahead.
- **Weather** exists key-free (Open-Meteo, free for non-commercial use, attribution in the about
  text). No location permission: the place is typed once on the Modules view.
- The calendar link and the place are typed in a field on the Modules view (the to-do form's
  `TextLine`), and kept in settings.txt. The link is a secret: it is never logged.

### More modules (2026-10-28, session `15b0c8e6`, issue #32)

Each lives in its own file under `src/modules/`. None needs a sign-in or the network. The Modules
view now has two pages of six, with a "1 of 2" chip beside the view chips.

| Module | Shows | Source | Held while on |
|---|---|---|---|
| GPU | `GPU 12%  VRAM 2.1G` | `GPU Engine(*)\Utilization Percentage` (PDH): each engine's load summed over its processes, and the busiest engine wins, as in Task Manager. Memory from `GPU Adapter Memory(*)\Dedicated Usage` on the fullest card (DXGI's `QueryVideoMemoryInfo` counts only Brim's own) | one PDH query, closed on drop |
| Battery | `82%  3h 12m left  8W`, `82%  40m to full  15W`, `100% Full` | `GetSystemPowerStatus` for the charge, the plug and Windows' time-left estimate; the `Windows.Devices.Power` battery report for the rate and the capacities (time to full) | nothing |
| Now playing | a note (or pause bars), the title (22 characters) and the artist (16) | `media::SHARED`, which the media thread already fills | nothing |
| Microphone | `Live Teams`, `Muted Teams`, `Idle` | the app from `capture::NOW` (the consent store, already watched); Windows' mute of the default communications mic through `IAudioEndpointVolume`, asked only while something listens | nothing |
| Clipboard | a clipboard glyph and how many copies are kept | `AddClipboardFormatListener` on Brim's window, added when it's turned on and removed when it's off | up to 20 copies, in memory only |
| Dock | up to six shell icons | paths or `shell:` names typed in the studio, `;` between them; icons through `IShellItemImageFactory`, made once per path | the icon brushes, dropped with it |

- **Meeting mute has no general API.** Teams, Zoom, Meet and Discord keep their own mute inside
  the app; only Windows' endpoint mute can be read. A mic muted inside the call app shows as
  "Live", and the studio says so.
- **Clipboard privacy.** Off by default, like every module. Text only, never written to disk or
  logged. It skips copies carrying `ExcludeClipboardContentFromMonitorProcessing` or
  `Clipboard Viewer Ignore`, or `CanIncludeInClipboardHistory` = 0, which is what password
  managers set. Entries are zeroed before they're freed: when they fall off the end, on Clear,
  and when the module is turned off. The bar shows only the count. The studio lists the newest
  four, and a click puts one back on the clipboard. Keeping the list across restarts would need
  Mehdi's OK (DPAPI, like `history.bin`).
- **The dock** can't launch anything yet: clickable modules are #1, which waits on Mehdi.

### Later (stubs)

| Module | What it needs |
|---|---|
| Tickers | a free quote source without a key (most need one), a symbol list field; fetched every few minutes only while on |
| Smart-home toggles | Home Assistant's REST API: a URL and a long-lived token (a secret, so DPAPI-protected), and buttons, which wait on clickable modules (#1) |

## What changes where

- `settings.rs`: `bar_height`, `corner`, `modules` (slots), and `prefs` (the `mod.*` lines).
- `modules.rs`: the trait, `Kind`, `Modules`, stopwatch, CPU & RAM, network; `modules/*.rs` the
  later ones.
- `feeds.rs`: the calendar (iCal parse and next-up) and the weather (Open-Meteo), with their
  fetch threads.
- `studio.rs`: the Studio page (both views, the field, the clicks) and the preview.
- `draw.rs`: `BarPart::Module(i)` in the bar, `bar_h()`.
- `shape.rs`: the corner radius from `corner` or the preset.
- `tray.rs`: "Notch studio…" (id 40).
