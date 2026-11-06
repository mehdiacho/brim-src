# Brim handoff

Everything a new person or a new Claude account needs to pick Brim up on this PC. Read
`docs/DIRECTIONS.md` (Mehdi's directions) and `docs/CLAIMS.md` (claim issues before working) first,
then this, then `docs/roadmap.md`, then the newest entries in the work log
(`X:\ai.tools\worklog\projects\windows-notch.md`). If this file and the work log disagree, the work log
wins: it is append-only, dated and signed.

Last updated: 2026-10-24, session `ba220b5d`.

## What Brim is

A free, open-source "living notch" for Windows, in Rust on Direct2D / DirectComposition. It started
as a clean-room clone of Nusa 1.0.0 (a closed Rust notch app) and reached feature parity at 0.2.0;
since then it goes its own way. Nusa's teardown, the original spec, is at
`X:\Soft\NusaSetup\NUSA-TEARDOWN.md`, with research notes in `X:\Soft\NusaSetup\notes\` and Ghidra
output in `X:\Soft\NusaSetup\look\`. Never copy Nusa's code or art.

| What | Where |
|---|---|
| Source (private) | `X:\Projects\brim`, GitHub `mehdiacho/brim-src` |
| Working branch | `phase3` (master is fast-forwarded to it at each release) |
| Site and releases (public) | `X:\Projects\brim-public`, GitHub `mehdiacho/brim`, served at <https://mehdiacho.tech/brim/> |
| Update feed the app polls | `https://github.com/mehdiacho/brim/releases/latest/download/latest.json` |
| Feedback Worker | `feedback/` in this repo; Cloudflare Worker `brim-feedback`. Each message becomes an issue labelled `feedback` in the project's Feedback column; screenshots on branch `feedback-assets`. Its GitHub token is the Worker secret `GH_TOKEN` |
| Signing key | `%USERPROFILE%\.secrets\brim-signing.pfx` + `brim-signing.password.txt`. Never in a repo. Public cert: `packaging\Brim.cer` (`CN=Mehdi Acho`, valid to 2031-10-23) |
| User data at run time | `%LOCALAPPDATA%\Brim\` (`settings.txt`, `brim.log`, `banners.txt`, shelf, todo, water) |
| Work log | `X:\ai.tools\worklog\projects\windows-notch.md` |
| What this machine can do (gh, wrangler, mail, ...) | `X:\ai.tools\docs\capability-index.md` |

## Rules that always apply

These come from Mehdi's global instructions (`C:\Users\mehdi\.claude\CLAUDE.md`) and from decisions
made along the way.

- **Commits:** author `mehdiacho <mehdiacho@gmail.com>`, e.g.
  `git -c user.name=mehdiacho -c user.email=mehdiacho@gmail.com commit`. No `Co-Authored-By`, no
  "Generated with", no AI credit in commits, PRs or release notes.
- **Work log:** every session that does real work appends a signed, dated entry to the top of
  `## Entries` in the work log. Append only.
- **Capability index:** check it before saying something can't be done; keep it true, with a dated
  line in `X:\ai.tools\CHANGELOG.md`. Never write secret values anywhere.
- **Releases:** Mehdi asked (2026-10-24) for frequent releases; cutting a release after a feature is
  merged and checked live is authorised.
- **Testing on this PC:**
  - Back up `%LOCALAPPDATA%\Brim\settings.txt` before a test and restore it after; the scripts in
    `bench\live` do this in a `finally` block.
  - Don't pipe a test script through `Select-Object -First`, which kills it before its `finally`
    runs. Capture the output into a variable instead.
  - Use a registered test AppUserModelId (`HKCU\Software\Classes\AppUserModelId\Test.*`) for
    toasts, and remove it and its toasts afterwards.
  - Only ever post input messages to Brim's own `BrimWindow` HWND; never SendKeys to the
    foreground window.
  - Put the cursor back where it was.
  - Do Not Disturb belongs to Mehdi: ask before it needs to change. He left it off (2026-10-24).
  - Don't change real apps' notification settings without asking.
- Don't modify the registry autostart value (`HKCU\...\Run\Brim`) during tests.
- Downloads and outbound email need Mehdi's OK first.
- Restart Brim normally (`X:\Projects\brim\target\release\brim.exe`, no `BRIM_LOG`) at the end of a
  session. It runs from `target\release`, so kill it before every `cargo build --release` in the
  main checkout.

## Build, run, test

```powershell
cd X:\Projects\brim
Get-Process brim -ErrorAction SilentlyContinue | Stop-Process -Force   # the exe is locked while it runs
cargo build --release
cargo test --release            # 72 tests at 0.4.0, 73 with the width slider, 74 with timer-with-music, 78 with font and keep-out-of-the-way, 79 with moving the notch, 80 with the other edges, 81 with the corner island, 85 with the notification gaps
$env:BRIM_LOG='1'; Start-Process target\release\brim.exe; Remove-Item Env:BRIM_LOG
Get-Content $env:LOCALAPPDATA\Brim\brim.log -Tail 30
```

- It builds without warnings (the old `variant Left is never constructed` one is gone: the bar's
  battery percentage uses it).
- `BRIM_LOG` logs thread ids, an fps line every 5 s (with the click-through probe's timings), and
  notification batches (`notifications: N new, M gone`).
- The window is a fixed 640 x 190 DIP at the top centre (wider by 190 DIP to the right with the
  Split notification style). This PC is at 150% scale, so x is about 800 px.

### Live test scripts: `bench\live\`

Copied from the session scratchpad on 2026-10-24. They expect `-Exe` to point at
`X:\Projects\brim\target\release\brim.exe`, and they write their screenshots next to themselves (git
ignores `*.png` and the output folders there). Run them with Windows PowerShell 5 (`powershell
-NoProfile -ExecutionPolicy Bypass -File ...`), because the WinRT toast APIs need it.

**Always start them through `run.ps1`**: `bench\live\run.ps1 tabs-test.ps1 '-Baseline -Pages 0,2'`
(the test's own arguments as one string). It takes a machine-wide lock (`Global\BrimLiveTest`), so
a test started from another session or worktree waits for the running one to finish instead of
fighting it. While it waits it prints who holds the lock, and
`%LOCALAPPDATA%\Brim\live-test.owner` names them too. Every script that drives Brim refuses to run
without the lock. A test that crashes lets go of it by itself. New live scripts start with the same
`BRIM_LIVE_HELD` check.

The lock covers anything that kills or starts Brim or touches `settings.txt`, not only the scripts
here: benchmarks (`bench\compare.ps1`), one-off screenshot scripts in a session's scratchpad
(`run.ps1` takes any path), and restarting Mehdi's normal Brim at the end of a session. A session
never kills or starts Brim outside a script run through `run.ps1`. Builds in a worktree don't
need it (they use their own `target`), but a release build in `X:\Projects\brim` kills Brim, so
that one waits for the lock too. To restart Mehdi's Brim at the end, run
`X:\Projects\brim\bench\live\restore-brim.ps1` through `run.ps1` (it works from any worktree).

| Script | What it checks |
|---|---|
| `toast-test.ps1`, `toastclick.ps1`, `toast-click-test.ps1`, `toast-icon-test.ps1` | mirroring, clicking, buttons, icons |
| `reply-test.ps1`, `reply-read-test.ps1`, `activate.ps1`, `activator-probe\` | replies through a toast activator; `activator-probe` is a tiny COM server that logs what it receives (`cargo build --release` in it) |
| `banner-test.ps1`, `banners-brim-test.ps1` | "Hide Windows banners" |
| `history-test.ps1` | the Notifications page |
| `gaps-test.ps1` | a shortcut-only test app (activator and icon from its Start menu shortcut), removal from the notification centre, the list kept across a restart, a reply from the page with an emoji; refuses to click if anything but its own toasts arrived |
| `fake-phone.ps1 [-Exe path]` (pwsh 7; `qr-decode.js` reads the QR back) | the Android companion's Brim side on loopback: pairing window and QR, a pwsh "phone" that pairs, sends a notification, battery and media, the close button dismissing on the phone, refused pairings, and resume after a restart; shots in `bench\live\fake-phone\` |
| `phone-test.ps1 [-Exe path] [-Adb path] [-Apk path] [-Serial s]` (pwsh 7; the debug app, `app.brim.companion.debug`, on a device on adb) | the companion end to end: `adb reverse` to a loopback Brim, pairing by link, notification access, a notification shown and dismissed on the phone by the close button, reconnect after a restart, a force-stop; clears only the debug app's access and data afterwards, never the everyday app; kills Mehdi's Brim and doesn't restart it, so run it where that's handled (the gateway does); shots in `bench\live\phone\` |
| `bubble-test.ps1 -Style split\|below\|bell [-Hover x,y] [-Click x,y]` | how a new notification appears; burst contact sheets |
| `latency-test.ps1` | ms from toast sent to Brim seeing it (Brim must already run with `BRIM_LOG`) |
| `dnd-watch.ps1`, `dnd_dump.ps1`, `quiet-check.ps1` | Do Not Disturb state (read-only) |
| `reach-test.ps1`, `reachtest.ps1`, `see-test.ps1`, `button-under.ps1` | click-through resting notch, edge push, see-through |
| `font-test.ps1 [-Exe path] [-Fonts a,b] [-Pages n,...]` | the Font choice: resting bar, each page and the lyrics column in each font, one `font\<font>-sheet.png` per font |
| `aside-test.ps1 [-Exe path]` (opens `caption-under.ps1`, a fake title bar with an `HTCLOSE` square) | step aside for window buttons, the hover area beside the notch, open on click; shots in `bench\live\aside\` |
| `tabs-test.ps1 [-Exe path] [-Baseline [-Pages n,...]]` | the page tabs: hover, one click to Notifications and Shelf, wheel paging, back to Media; `-Baseline` just shoots each page |
| `width-test.ps1 [-Exe path] [-Widths n,...] [-Pages n,...]` | the width setting: for each width, the resting bar, each page, and Water's settings; shots in `bench\live\width\` |
| `move-test.ps1 [-Exe path]` | moving the notch: the triple-click hold, a drag along the top, snapping to the middle, right into the top-right corner, wrapping round the top-left corner down the left edge, upright tabs on the sides, the right and bottom edges, islands in two corners with "Islands in corners" on, opening there, and the spot kept across a restart; shots in `bench\live\move\` |
| `studio-test.ps1 [-Exe path]` | the notch studio: a custom shape (wider, taller, square-ish corners, ears) and three modules in the resting bar, the Shape view's steppers, the Modules view, the stopwatch running, weather turned on with a place typed in; shots in `bench\live\studio\` |
| `together-test.ps1 [-Exe path] [-Styles s,...] [-Shots n]` | timer with music (play music first): for each style, starts the focus timer and shoots the live notch every 2 s; shots in `bench\live\together\` |
| `addons-test.ps1 [-Exe path]` | the add-on host with the crosshair: off costs no process, switched on from Brim (`WM_ADDON_SWITCH`) it starts, draws at the screen's centre and says "Crosshair on" in the notch, restarts after being killed, ends when switched off and when Brim dies; shots `bench\live\addons-*.png` |
| `activities-test.ps1 [-Exe path] [-Shapes s,...] [-Styles s,...]` | downloads, calls and recording, faked (a growing `.crdownload` in Downloads, two made-up apps "in use" in the HKCU consent store, all removed after): each alone, all three per style, the open Sun panel and a finished download; shots in `bench\live\activities\` |

| `bar-test.ps1 [-Tag x]` | the collapsed bar under six "Notch bar" combinations, as `bar-sheet.png`; run with and without music |
| `looks.ps1`, `shapes.ps1`, `sheet.ps1` | each shape/ears/corners combination, as a contact sheet |
| `osd-test.ps1`, `seektest.ps1`, `dragtest.ps1`, `menu-test.ps1`, `hotkeytest.ps1`, `updtest.ps1` | OSDs, seek glide, shelf drag, tray menu, hide hotkey, updater |
| `burst.ps1`, `peek.ps1`, `zoom.ps1`, `frames.py` | screenshot helpers; `frames.py` picks the changed frames of a burst into a grid (needs Pillow) |

`bench\compare.ps1` and `bench\measure.ps1` are the CPU/GPU benchmark against Nusa
(`-Targets`, several rounds).

### The packaged (MSIX) build without installing it

```powershell
# stage a loose layout, register it (Developer Mode is on), run it inside the package
$stage = "$env:TEMP\brim-loose"; New-Item -ItemType Directory "$stage\Assets" -Force | Out-Null
Copy-Item target\release\brim.exe $stage; Copy-Item packaging\assets\*.png "$stage\Assets"
(Get-Content packaging\AppxManifest.xml -Raw).Replace('$VERSION$', '0.3.0.0') | Set-Content "$stage\AppxManifest.xml"
Add-AppxPackage -Register "$stage\AppxManifest.xml"
Invoke-CommandInDesktopPackage -PackageFamilyName MehdiAcho.Brim_tpestpdpkxy8m -AppId Brim -Command "$stage\brim.exe"
# afterwards
Get-AppxPackage MehdiAcho.Brim | Remove-AppxPackage
```

`Invoke-CommandInDesktopPackage` doesn't pass your environment. To log, set `BRIM_LOG` in the user
environment just for the launch and remove it straight after:
`[Environment]::SetEnvironmentVariable('BRIM_LOG','1','User')`.

## Releasing

1. Bump `version` in `Cargo.toml`, run `cargo build --release` (it updates `Cargo.lock`), and
   commit "Version x.y.z" on phase3.
2. `git branch -f master phase3; git push origin master phase3`
3. Kill Brim, then `pwsh -NoProfile -File packaging\release.ps1 -Notes "<what's new, plain English>"`.
   It builds, signs the MSIX and the portable exe with the pfx from `~\.secrets`, writes
   `SHA256SUMS.txt` and `latest.json`, and runs `gh release create v<version>` on `mehdiacho/brim`.
   It isn't marked pre-release, because the updater follows `releases/latest`.
4. Check: `Invoke-RestMethod https://github.com/mehdiacho/brim/releases/latest/download/latest.json`
   reports the new version, and its `portable.sha256` matches `dist\Brim-portable.exe`.
5. `git tag -a vX.Y.Z -m "Brim X.Y.Z" <commit>; git push origin vX.Y.Z`
6. Restart Brim, and write the work-log entry.

`packaging\ship.ps1` does steps 2–6 in one go (all but the work-log entry), after running
`cargo test --release`, and stops at the first failure. Put the notes in
`packaging\notes-<version>.txt` or pass `-Notes`.

Releases so far: 0.1.0 and 0.1.1 (2026-10-23), 0.2.0 (parity, 2026-10-24) and 0.3.0
(notifications, shapes and click-through, 2026-10-24) and 0.4.0 (lyrics view, the resting bar
and its settings, page tabs, 2026-10-26), 0.5.0 (studio, add-ons, phone, 2026-10-27) and 0.6.0
(Settings window, more Studio modules, 2026-10-29) and 0.6.1 (feedback kinds and screenshots,
clipboard history in Settings, static C runtime, 2026-10-31) and 0.7.0 (more from the paired
phone: replies, shared clipboard, files to the shelf, control centre, scan pairing, several phones,
2026-11-06).

Before shipping, run the release candidate in the clean NAS VM (`docs/NAS-TESTING.md`). That VM
is how #91 (the missing Visual C++ runtime) was caught. Cloud sessions ask for PC work through
`docs/PC-GATEWAY.md`.

## How the code is laid out

One window, one UI thread, immediate-mode drawing every frame into a DirectComposition swap chain.
Background threads (media, notifications, bluetooth, keyboard hook) post messages to the window.
Animations are damped springs (`spring.rs`, stepped at 250 Hz). Layers (live activity, open panel,
OSD) fade between each other with alpha springs. The window's shape and its click area are a
`SetWindowRgn` region rebuilt only when its key changes (`shape.rs`, `bubble::add_region`).

| Module | Job |
|---|---|
| `app.rs` | the window: state machine, messages, timers, frame loop, hover/open/close, toast flow |
| `draw.rs` | scene drawing: live pill, open panel and its pages, OSDs, toasts; `Canvas` with hit regions |
| `shape.rs` | the notch outline (pill / half-sun, flared ears, corners) and the window region |
| `bubble.rs` | the bubble that splits off for new notifications (Bell / Split / Below), and the droplet `bridge()` |
| `reach.rs` | click-through resting notch (`WM_NCHITTEST` probe), see-through, edge push, open on click, step aside for window buttons, hold Ctrl to see through, hide hotkey |
| `notifications.rs` | listener thread (change event when packaged, 3 s poll otherwise), toast XML from `wpndatabase.db`, activation, replies, DND hold |
| `banners.rs` | turns Windows' own banners off per app while Brim shows them, and restores them |
| `history.rs` | the Notifications page; kept across restarts in `history.bin` (DPAPI) |
| `apps.rs` | Start menu shortcuts: toast activators by app ID, and app icons from the shell |
| `emoji.rs` | the emoji row under a reply box, most-used first (`emoji.txt`) |
| `media.rs`, `lyrics.rs`, `nudge.rs`, `sheet.rs` | now playing (GSMTC), LRCLIB synced lyrics, the per-song timing nudge, the split lyrics view |
| `pomodoro.rs`, `water.rs`, `todo.rs`, `shelf.rs`, `chime.rs` | the panel's tools |
| `mascot.rs`, `fx.rs` | the eyes in the resting notch; ambient light and album-colour effects |
| `audio.rs`, `power.rs`, `network.rs`, `bluetooth.rs`, `hooks.rs` | sources for the OSD pop-ups |
| `tray.rs`, `menu.rs`, `ui.rs`, `feedback.rs`, `update.rs` | tray icon and Brim's own dark menu, feedback box, self-update |
| `settings.rs`, `util.rs`, `textline.rs`, `spring.rs`, `gfx.rs` | settings (`key=value`), logging/data dir/post helpers, text field, springs, D3D/D2D setup and the text formats (`gfx::Font`; research in `docs/fonts.md`) |

## Branches and worktrees (2026-10-28)

Everything up to 0.5.0 is merged into phase3. `git branch --no-merged phase3` lists only these two:

| Branch | Where | State |
|---|---|---|
| `wip/perf-pass` | local only, not pushed. The worktree `.claude\worktrees\perf-pass-8039ec` holds the same files uncommitted | Frame pacer (full / ambient ~30 fps / none) and lower idle CPU, on top of `a827f95`. Not built yet: `cargo check` fails in a worktree nested inside this checkout's Cargo workspace, so build it from a worktree outside `X:\Projects\brim`. Then `cargo test`, the live tests, and the 5 x 15 s three-way benchmark with the desktop showing (Nusa hides behind a maximised window). The plan is in the work log (`fc5a4058`, `f63c3138`). |
| `mascot-packs` | origin | Parked: downloadable SVG mascot packs. Spec in `docs/notes/mascot-pack-spec.md`. |

- `X:\Projects\windows-notch-p1` is a detached worktree at `parity-phase1`, kept for the three-way
  benchmark.
- Every other branch, local and on origin (`feat/*`, `claude/*`), is fully merged. Its worktree
  under `.claude\worktrees\` is kept only as history and can go once Mehdi agrees:
  `git worktree remove <path>; git branch -d <branch>; git push origin --delete <branch>`.
- The 2026-10-24 batch (seven `feat/*` branches in `X:\Projects\brim-wt`, off 0.3.0) never got a
  commit, because that session hit its limit. Later branches covered the same ground, and the
  batch was removed on 2026-10-28, local and origin. Its two leftover uncommitted diffs are in
  `X:\Projects\brim-wt\_abandoned\`; both are superseded (`together.rs`, the add-ons merge).

## What's next

- **The perf pass**, above.
- **For Mehdi to try by hand.** None of these has been driven by hand yet:
  - moving the notch: triple-click and hold, the edges and corners, wrap or island;
  - the Studio page and its modules;
  - Hold Ctrl and Open on click;
  - the width slider and the Font switch;
  - the three "Several at once" styles;
  - the Add-ons page and the crosshair;
  - emoji replies.
- **Android companion:**
  - Never run a phone job pinned to a commit before dcfd20f: those scripts `pm clear` the everyday app.
  - The first real pairing needs a firewall OK for private networks.
  - The newer AndroidX, junit and the Google code scanner need an OK to download.
  - Stages 2 and 3 are planned in `docs/notes/android-companion.md`.
- **Decisions waiting:**
  - Nusa's soft shadow. The options are in the work log's `2b291934` entry; (b) or (c) with NCHITTEST look best.
  - The shelf's arc layout while dragging on the Sun.
  - Whether the download row shows its rate.
  - Bundling Inter or Geist (needs a download OK).
- **Designs only, in `docs/notes/`:**
  - Studio's heavier modules (GPU, media mini, battery detail);
  - signed add-on downloads (`addons.json`);
  - clips;
  - Spotify extras.
- **HTTP chain risk.** Lyrics and the updater still use WinRT `HttpClient`, which fails on Let's
  Encrypt's newest chain (0x80072F8F). Move them to WinHTTP, as `feeds::get` was, if their hosts
  change chain.
- An opt-in usage-data switch through the feedback Worker.

## Live status

- 2026-10-24: 0.3.0 released. The seven branches above have started.
- 2026-10-26 (`f63c3138`): the batch's session ended almost at once. No branch had commits;
  `lyrics` and `multi-activity` had uncommitted work, the other five nothing. `feat/lyrics` was
  finished, merged into phase3 and tested live; not released yet. `multi-activity` still has
  ~215 uncommitted lines in `bubble.rs`.
- 2026-10-26 (`f63c3138`): the resting/live bar (battery, time, turning record), the lyric pill
  and the media-page touch-ups are on phase3 too. The live tests' `point` now makes a zero-distance
  real mouse move, because Brim closes the panel after 10 s without real input.
- 2026-10-26 (`f63c3138`): the split lyrics view is on phase3 and was tested live. It is not
  pushed or released yet. `WIN_W` is 700 now (was 640), so window DIP coordinates moved by
  +30; both live tests use the new ones.
- 2026-10-26 (`7ff9e8db`): the "Notch bar" settings (battery / clock / record) are on branch
  `feat/bar-items` off phase3, tested live with music playing (`bar-test.ps1`). Not merged into
  phase3, pushed or released yet.
- 2026-10-26 (`f63c3138`): on the same branch, `1f8ba9b` makes the bar compact (sized from its
  parts), the battery Windows-style with the bolt inside, adds the record's progress ring and puts
  the edge progress line behind `bar_rim` (off by default). Checked in `bar-sheet.png`.
  Then the lyrics are centred (pill and split column) and the lyrics button is a microphone in
  the transport row; `lyrics-view-test.ps1` clicks it at 494,129 unsplit and 281,129 split.
- 2026-10-26 (`c6f2b9eb`): page tabs replace the arrows and dots, merged into phase3
  (not pushed or released). The tab row is centred and the current tab is
  wider (its name shows), so tab positions depend on the current page; `tabs-test.ps1` works them
  out. Brim keeps one instance, so two sessions running live tests at once kill each other's Brim.
- 2026-10-26 (`f63c3138`): 0.4.0 released (`v0.4.0` at `a5fe01c`): everything above marked "not
  pushed or released" is now in it, and master and phase3 are pushed.
- 2026-10-26 (`fc968448`): the Font choice (Look → Font: Segoe Variable, Segoe UI, Bahnschrift,
  Cascadia) is on branch `feat/font` off phase3. It was tested live with `font-test.ps1`: every
  page and the lyrics view fit in each font. Not merged, pushed or released. Bundling Inter or
  Geist needs Mehdi's OK first (`docs/fonts.md`). Run the bench scripts without
  `-ExecutionPolicy Bypass`; the auto-mode classifier blocks that flag, and RemoteSigned lets them
  run anyway.
- Only one session runs Brim live tests at a time: they share `BrimWindow` and `settings.txt`, and
  overlapping backup/restore pairs save each other's test values as the real settings (it
  happened on 2026-10-26; Mehdi's real `toast_style` is `below`). `run.ps1` enforces this now.
  Sessions in other worktrees pass their own `-Exe`.

- Live tests that click: a real notification can arrive mid-test and cover the panel. Keep
  `toast_style=bell` while testing and check the panel is showing before each click, as
  `nudge-test.ps1` does. A posted button-down isn't backed by the real button, so a real mouse
  move before the button-up makes Brim drop the press; post down and up back to back.
- 2026-10-27 (cloud session "Brim repository merge and release"): the Studio, add-ons, Android
  companion, notification gaps, Sun arcs and live activities, CPU benchmark and the live-test lock
  are merged into phase3. 0.5.0 is released, and `packaging\ship.ps1` was added (`8376fd1`, also
  tagged `v0.5.0`). master = phase3 = `8376fd1`, pushed.
- 2026-10-28 (`ce45c7cc`): the site is now an interactive keynote-style demo drawn from Brim's own
  numbers (brim-public `d2e6301`, pushed).
- 2026-10-28 (`ba220b5d`): this handoff was brought up to date and the dead `brim-wt` batch was removed.
- 2026-10-28 (`ba220b5d`): Mehdi asked for builder sessions per issue group plus ONE live tester.
  Every live test now goes through the queue in `X:\Projects\brim-tests\` (its README has the
  protocol and the table of sessions): builders queue a request and the tester runs it through
  `run.ps1`. Six builders are working: reliability (#43–#47), perf (#41), studio modules (#32),
  look (#30, #51), add-ons (#35, #36) and Android stage 2 (#40). The coordinator merges and releases.
- 2026-10-29 (`ba220b5d`): merged into phase3 and pushed: Studio modules #32 (`bd521d4`; modules win
  over the mascot on the resting bar, except on the half-sun) and the Brim Settings window #55 (`a831ff2`;
  the tray menu is now Settings…, Hide, Move the notch, Pause notifications, Quit). 137 tests pass. Not
  released yet: a regression run with brim-tester comes first. Android stage 2 (`claude/android-stage2-270dff`)
  stays unmerged by Mehdi's choice while brim-android continues with #58 and #56.
- 2026-10-29 (`ba220b5d`): Brim 0.6.0 released at Mehdi's word with `ship.ps1`
  (https://github.com/mehdiacho/brim/releases/tag/v0.6.0, tag `v0.6.0`): the Settings window and more Studio modules.
