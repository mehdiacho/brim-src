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

### Later (stubs)

Each is a `Kind` to add later; none is built now.

| Module | What it needs |
|---|---|
| Clipboard history | `AddClipboardFormatListener`, a capped list kept in memory only, a page to pick from (the bar can only show the count). Privacy: skip what password managers mark `ExcludeClipboardContentFromMonitorProcessing` |
| Tickers | a free quote source without a key (most need one), a symbol list field; fetched every few minutes only while on |
| Smart-home toggles | Home Assistant's REST API: a URL and a long-lived token (a secret, so DPAPI-protected), and buttons on the Modules view |
| Quick-launch dock | a list of shortcuts with their icons (`SHGetFileInfo`), drawn on a page of its own; the bar can't hold it |
| Meeting mute | the default capture device's mute through `IAudioEndpointVolume` (already used for the volume OSD), plus a mic-in-use check from `CapabilityAccessManager\ConsentStore\microphone` |

## What changes where

- `settings.rs`: `bar_height`, `corner`, `modules` (slots), and `prefs` (the `mod.*` lines).
- `modules.rs`: the trait, `Kind`, `Modules`, stopwatch, CPU & RAM, network.
- `feeds.rs`: the calendar (iCal parse and next-up) and the weather (Open-Meteo), with their
  fetch threads.
- `studio.rs`: the Studio page (both views, the field, the clicks) and the preview.
- `draw.rs`: `BarPart::Module(i)` in the bar, `bar_h()`.
- `shape.rs`: the corner radius from `corner` or the preset.
- `tray.rs`: "Notch studio…" (id 40).
