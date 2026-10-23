# Brim

A living notch for Windows, written in Rust on Direct2D and DirectComposition.

The notch is a black pill at the top of the screen. It grows to show what's playing, and
gives you volume, brightness, Caps Lock, keyboard layout, battery, network and Bluetooth
pop-ups, plus your notifications. Hover over it for a paged panel:

- **Now Playing:** media controls, a seek bar and synced lyrics.
- **Focus Timer:** focus, short break and long break, with chimes.
- **Water Tracker:** sips toward a daily goal, reminders in your active hours.
- **Shelf:** drop files or links on the notch to keep them handy, then drag them back out.
- **To-do:** today's tasks with optional start times and reminders.

An optional mascot can sit in the idle notch.

This repo holds the source. Builds and the download page are in the public
[`mehdiacho/brim`](https://github.com/mehdiacho/brim) repo, served at
<https://mehdiacho.tech/brim/>.

## Status

Beta. The first goal is a behavioural clone of Nusa 1.0.0 (same features, timings and cost
profile, in our own code and art), to use as a performance baseline. Optimisation comes after
that.

- Phase 1 (`parity-phase1`): the shell, media, lyrics, the OSDs and the tray.
- Phase 2 (`parity-phase2`): Bluetooth, network, battery and brightness, and mirrored
  notifications.
- Phase 3 (`parity-phase3`): the paged panel, focus timer, water tracker, to-do, file shelf,
  mascot, chimes and seeking.

## Build

Rust stable (MSVC), Windows 10 19041 or newer.

```powershell
cargo build --release              # target\release\brim.exe
cargo test --release
pwsh packaging\build.ps1           # dist\: signed MSIX, signed portable exe, .cer, checksums, latest.json
pwsh packaging\release.ps1         # build, then publish dist\ as a release on mehdiacho/brim
```

`build.rs` embeds the icon and version info with the Windows SDK's `rc.exe`, if it's installed.
`packaging\make_icons.py` redraws the icon and logos.

The signing key is a self-signed code-signing cert. The `.pfx` and its password live in
`~\.secrets`, never in this repo. `packaging\Brim.cer` is its public half, and it is
published with each release.

Set `BRIM_LOG=1` to log to `%LOCALAPPDATA%\Brim\brim.log`.

## Updates

On start (after 30 s), every 6 hours, and on **Updates → Check for updates**, Brim reads
`latest.json` from the newest release on `mehdiacho/brim`.

- **Download:** a newer build is downloaded in the background and checked against the feed's
  SHA-256. Then the notch and a tray balloon say it's ready.
- **Install:** clicking the notice, the balloon, or **Install update** swaps the portable exe
  in place and restarts it. For the MSIX, it opens App Installer instead.
- **Settings:** both are toggles under **Updates**.
  - *Download updates automatically* is on by default.
  - *Install updates automatically* is off. When on, Brim installs after two minutes without
    keyboard or mouse input.
- **Testing:** `BRIM_UPDATE_FEED` points the updater at a test feed.

## Feedback

Tray menu → **Send feedback…** posts to a Cloudflare Worker in [`feedback/`](feedback). It keeps
each message in KV (`BRIM_FEEDBACK`) and mails it to Mehdi through Email Routing on
greenforrest.app. Deploy with `npx wrangler deploy` from that folder. It allows six messages an
hour per sender.

## Privacy

- No telemetry.
- Brim makes three kinds of network call:
  - lrclib.net, for lyrics of the track that's playing;
  - github.com, for the update feed;
  - brim-feedback.mehdiacho.workers.dev, only when you send feedback. The message goes with the
    Brim version and Windows build, and nothing else.
- The low-level keyboard hook only watches for the volume keys, Caps Lock and layout-switch
  chords. Every key is passed straight on, and nothing is recorded.
- Notification mirroring uses Windows' notification-listener permission, and you can revoke
  it in Settings → Privacy.

## Credits

Lyrics come from [LRCLIB](https://lrclib.net). The behaviour target is Nusa by Rama.
