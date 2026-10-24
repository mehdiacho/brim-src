# Roadmap after 0.2.0

The order is a suggestion. Notifications come first because they're the daily annoyance. Shapes and
positioning come next because they need the same thing underneath: a layout that isn't hard-wired
to one centred pill.

## 1. Notifications that replace Windows' own

**The problem:** every notification shows twice, once in the notch and once as a Windows banner.

**What Windows allows** (checked on this PC, 2026-10-24):
- No public API lets one app stop another app's banner before it appears. The listener Brim uses
  (`UserNotificationListener`) only sees notifications after Windows has shown them.
- With **Do Not Disturb** on, Windows shows no banners, but notifications still go to the
  notification centre, where the listener can read them. So the clean route is:
  - A setting, "Brim shows notifications", that turns Do Not Disturb on, and Brim shows them
    instead.
  - Still to check: that the listener really keeps receiving under Do Not Disturb, and whether
    Brim can switch it on itself (the `FocusSessionManager` API on Windows 11) or has to ask you to.
- **The other route** is to turn banners off per app in Windows Settings. This is finer-grained,
  but it's set by hand for each app.

**Actions:**
- Windows keeps every toast's full definition in its notification database:
  - the click argument
  - the buttons
  - reply boxes
- Brim can read that database. WhatsApp's toasts have a click argument (`action=Click…`), buttons,
  and a reply box.
- WhatsApp registers a toast activator (a COM class named in its manifest). Brim can call it
  exactly as Windows does, which gives:
  - Clicking a notification in the notch opens the right chat.
  - The buttons work.
  - A reply typed in the notch is sent.
- Apps without an activator fall back to just opening the app.

**History:** Brim keeps its own list. Hovering the notch shows a slim, faded stack you can scroll;
click one to act on it.

**Speed:** Brim polls every 3 s to match Nusa. The packaged (MSIX) build can switch to the
listener's change event, so notifications arrive instantly.

## 2. Lyrics

- **Source:** Nusa gets its lyrics from **LRCLIB**. Its binary has the `lrclib.net/api/search`
  URL and a credit line. Brim uses LRCLIB too: it does an exact lookup by title, artist, album
  and duration first, then falls back to search.
- **Spotify's own lyrics** come from Musixmatch, through a private Spotify endpoint that needs your
  Spotify web login cookie. That goes against Spotify's terms and breaks whenever Spotify changes
  it, so it's not worth building on. Musixmatch's official API charges for synced lyrics.
- **Timing:** it already comes from Spotify itself (the playback position Windows reports). When
  lyrics drift, it's because the LRCLIB file was timed against a different release of the song.
  Fixes:
  - In the search fallback, pick the result whose duration is closest.
  - Add a small per-song nudge (±0.5 s steps) that Brim remembers.

## 3. Shapes

- **The shapes:**
  - The current pill.
  - Nusa's shape, with flared top corners (the checklist in `NusaSetup\NUSA-LOOK.md`).
  - A half-sun: a semicircle hanging from the top edge.
- **Each shape describes its own content slots** instead of the pages assuming a rectangle:
  - straight lines for the pill
  - arcs for the half-sun
- **Text on an arc:** DirectWrite gives each glyph's advance, so a title can be laid glyph by
  glyph along the curve, each glyph rotated to the tangent.
- **Notch studio** (later): design a shape and pick what it shows. Possible modules besides
  today's:
  - calendar next-up
  - weather
  - CPU/GPU/RAM
  - network speed
  - clipboard history
  - timers and stopwatches
  - stocks or crypto tickers
  - smart-home toggles
  - a quick-launch dock
  - meeting mute status

## 4. More than one thing at once

Today a running focus timer and music share one pill, and the countdown can be mistaken for the
track. Pick the style in settings:
- **Split:** the pill splits into two bubbles, music in the main one and the timer in a small one
  beside it (like Apple's).
- **Stacked:** a second, thinner layer under the pill for the other activity.
- **Rotate:** they take turns every few seconds.

Music keeps the progress glow either way; the timer gets its own colour ring.

## 5. Position anywhere along the edge

1. Hold the notch for about 2 s after a triple-click to enter move mode.
2. Drag it along any screen edge. It turns to face the edge it's on: on the left or right edges
   the layout runs vertically, and on the bottom edge it flips.
3. In a corner it becomes a floating island, like a punch-hole camera, instead of a notch.

This needs the slot-based layout from section 3, so it comes after shapes.

## Now in 0.2.x

- The album colour fills the live pill from the left as track progress.
- On the open panel, the album colour washes up the lower part.
- The seek bar glides to a clicked point.
