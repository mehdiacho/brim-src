# Roadmap after 0.2.0

The order is Mehdi's call (2026-10-24): **shapes first, then notifications**. Positioning comes
after shapes because both need the same groundwork: a layout that isn't fixed to one centred pill.

Many options below start life as settings so we can see which ones people use. Some will be
dropped later.

## Done since 0.2.0

- Track progress shows as a thin strip of the album colour along the live notch's rim. It starts
  at the top-left, runs down and along the bottom, and has curved back up to the top-right when the
  track ends.
- On the open panel, the album colour washes up the lower part.
- The seek bar glides to a clicked point.
- **Clicks reach what's under the notch.** The resting notch (idle or live) lets clicks through to
  whatever is under it. For example, the close button of a window snapped to the left half is no
  longer blocked.
  - There's no hover delay. Brim asks the window under the pointer what is there
    (`WM_NCHITTEST`). If it's nothing (the desktop, an empty title bar), the notch opens at once.
    If it's something clickable (a button, page content), the notch stays click-through, so a
    slow approach to that button never opens it.
  - Pushing the pointer against the top edge of the screen always opens it at once.
  - After a click goes through, only an edge push opens it until the pointer leaves.
  - While clicks pass through, the notch turns see-through (40%) so what's beneath shows, and
    its top edge stays solid black with a pulsing blue line: the place to push to.
  - Each probe is timed. With `BRIM_LOG` set, the fps line in brim.log (every 5 s) adds the
    count, how many were clear or unanswered, and the average and slowest time. First run:
    about 0.5 ms average, 1.7 ms slowest.
  - A drag that arrives with the button held still opens the shelf.
- **Ctrl+Alt+B hides and shows Brim.** It's also a switch in the tray menu. The shortcut is
  `hotkey` in settings.txt.
- **Left and Right switch pages while the panel is open** (#99), like the wheel, wrapping round.
  Only then, only with no modifier held, and not while something is being typed; the rest of the
  time the keys go to the app in front as usual.
- **A click puts a notification away**, instead of waiting for it to time out.
- **The notch's look is three separate choices** in the tray menu, which now stays open while you
  change them (`shape`, `ears`, `roundness` in settings.txt):
  - **Shape:** Pill, or Half-sun, half an oval about three times as wide as it is tall. On the
    half-sun the live activity puts the album art in the middle and the title and artist along
    the rim, each letter turned to the curve. Volume and brightness become a gauge around the rim.
  - **Flared ears:** Nusa's concave ears at the top corners, on either shape. They grow with the
    panel.
  - **Corners:** Soft, Round (Nusa's) or Full.
- Opening is one smooth grow: the outline stays round the whole way, the resting layer no longer
  flashes through, and the album art moves and grows from the live notch into its place on the
  panel.
- Minimal mode keeps the resting notch at its small size; the mascot only shows outside it.
- The tray menu stays open for switches, choices and Check for updates. Send feedback, About,
  install and Quit still close it.
- **Page tabs (2026-10-26, branch `feat/page-tabs`):** the open panel's side arrows and page dots
  are gone. A row of small icon tabs sits where the dots were, one per page (Media, Focus, Water,
  Shelf, To-do, Notifications), so any page is one click away. The current tab opens into a
  capsule with its name; on a switch the capsule slides and stretches to the new tab while the old
  one closes (a spring per tab, one for the capsule). Other tabs brighten on hover. Pages slide in
  from the side their tab is on. The wheel still pages, and still wraps from Notifications to
  Media. Mehdi picked the name-in-the-capsule version over a name tip on hover. Tested live with
  `bench\live\tabs-test.ps1`.
- **Width slider (2026-10-26, branch `feat/bar-width`):** a Width slider under Notch bar in the
  tray menu, −20 to +60 DIPs in steps of 10, dragged or stepped with the arrow keys, applied as it
  moves. The open panel grows or shrinks by that much, and every page lays out against its edges
  (`draw::cl()`/`cr()`, which replaced the `CL`/`CR` constants). The lyrics split adds its 120 on
  top, so the widest panel is 680 in the 700 window. The resting bar and the live notch only get
  wider: the extra room is shared out between their parts, since they're already as narrow as
  what they hold. The Water settings card keeps its width and takes the room from the gap.
- **Timer with music (2026-10-26, branch `feat/multi-live`):** "More than one thing at once" for
  the focus timer and music, in `together.rs`. Tray menu → Notch bar → Timer with music:
  **Stacked** (the default: a thin row under the music with the timer's ring, phase and clock),
  **Split** (the timer in its own droplet bubble beside the notch; a notification or the bell takes
  the bubble first and the timer drops under the music meanwhile) and **Take turns** (8 s each,
  the timer first, and the timer keeps the notch for its last 10 s). The song's progress no longer
  runs along the timer's edge, where it read as the countdown. The Sun shape still gives the timer
  the whole notch. Tested live with `bench\live\together-test.ps1`.
  Tested live with `bench\live\width-test.ps1` at −20, 0 and +60.
- **Font choice (2026-10-26, branch `feat/font`):** Look → Font in the tray menu picks the face
  for the notch, the open panel and the lyrics: Segoe Variable (the default, as before), Segoe UI,
  Bahnschrift, or Cascadia (Cascadia Mono, drawn at 90 % so it fits the pages' fixed columns). All
  four ship with Windows 11. It applies at once: the text formats are made again and the measured
  widths, the title layout and the lyrics lines are dropped, so the bar resizes to its contents.
  The icons stay Segoe Fluent Icons; the tray menu and the feedback box keep Segoe UI Variable.
  The research is in `docs/fonts.md`. Tested live with `bench\live\font-test.ps1`. The menu click
  itself wasn't driven, because the menu is its own window.
  - **Still to do:** bundle Inter and/or Geist (OFL 1.1, 857 KB and 165 KB) through a DirectWrite
    in-memory font collection. This waits for Mehdi's OK to download them.


## 1. Shapes

- **Still to do:**
  - Nusa's soft shadow under the open panel. It needs the window region to grow by the shadow's
    width, and that band would then catch clicks, so it waits for a decision.
  - Arc layouts for the shelf while dragging. (Done 2026-10-27: every live activity, the open
    panel as a dome with its tabs bent along it, and the update OSD. Toasts and prompts stay
    rounded panels.)
- **Notch studio** (later): design a shape and pick what it shows. Possible modules besides
  today's:
  - calendar next-up
  - weather
  - CPU/GPU/RAM
  - network speed
  - clipboard history
  - stopwatch
  - tickers
  - smart-home toggles
  - a quick-launch dock
  - meeting mute status

## 2. Notifications that replace Windows' own

**The problem:** every notification shows twice, once in the notch and once as a Windows banner.

**What Windows allows** (checked on this PC, 2026-10-24):
- No public API lets one app stop another app's banners.
- But the per-app "Show notification banners" switch in Windows Settings is a registry value
  (`ShowBanner` under `Notifications\Settings\<app>`), and Windows reads it as each notification
  arrives. Turned off, the notification skips the banner and goes straight to the notification
  centre, where Brim still reads it. Tested: the change takes effect at once, without Do Not
  Disturb.

**Done (2026-10-24): "Hide Windows banners"** in the tray menu (`banners` in settings.txt):
- Brim turns banners off for each app whose notifications it shows, and remembers what the app
  had before (`banners.txt`). An app's first notification after the switch goes on still gets a
  Windows banner; after that only Brim shows it.
- Banners come back when the switch goes off, Brim is hidden, Brim quits, or Windows signs out.
  If Brim is killed, they stay off until it next starts and tidies up.
- An app whose banners you turned off yourself is left alone, and Brim no longer pops its
  notifications up either.
- Brim holds notifications back when Windows would hold its banners (Do Not Disturb, a
  presentation, a fullscreen game); they wait in the notification centre. Calls, reminders and
  alarms still come through. Windows 11 doesn't report Do Not Disturb the old way, so Brim reads
  the shell's quiet-hours state instead. Mehdi turned DND on and off to check it (2026-10-24): a
  notification sent while it was on stayed out of the notch; the one after it showed.
  - Partly done (2026-10-27): with Do Not Disturb on "priority only", the apps you set as
    priority in Windows come through. Brim reads the list, read-only, from the
    `quiethoursprofile` blob in CloudStore (`priority_apps` in `notifications.rs`). The blob's
    format isn't documented, so Brim pulls the app IDs out as UTF-16 strings and matches the app ID
    or its package family. It's unit-tested on a made-up blob only: this PC has no priority apps
    set, and changing Mehdi's DND settings to test it is off limits.
- Alarms, reminders and calls stay up until you act on them. With banners off, Windows doesn't
  show them either, so this matters.
- A notification opened or cleared elsewhere (or a call that ended) leaves the notch too.
- The MSIX turns off registry redirection so Windows sees the change (not yet tested installed).

**Actions** (first part done 2026-10-24):
- Done:
  - Brim reads each toast's XML from Windows' notification database (`wpndatabase.db`,
    read-only through the system's `winsqlite3.dll`, so nothing is added to the exe).
  - A click on the toast does what Windows would: a protocol link opens; anything else goes to
    the app's toast activator (`ToastActivatorCLSID` in its package manifest, or
    `CustomActivator` under its AUMID in the registry), the same COM call Windows makes. An app
    without one is started.
  - Up to three buttons show under the text and work the same way. System buttons (Dismiss)
    only put the toast away.
  - A close button puts it away without opening it.
  - The app's icon shows: the toast's own logo, else the packaged app's logo, else the
    `IconUri` an unpackaged app registered.
  - Notifications queue and each gets its turn; before, all but the newest of a burst were
    dropped. They wait while the pointer is on them, and stay 8 s when they have buttons.
  - **Reply from the notch** (2026-10-24). A notification with a reply box gets a Reply
    button. It opens a text box in the notification, which takes the keyboard. Enter or Send
    hands the text to the app's activator under the box's id, the way Windows does, and Esc
    closes the box. The notification stays up while you type. A reply is only offered when
    the app has an activator, since otherwise the text would go nowhere. Other buttons send
    the boxes' default values, as in Windows.
  - Apps that registered only under `AppUserModelId` in the registry (Discord and other
    unpackaged apps) make the listener's `AppInfo` fail with "not implemented". Their
    notifications used to be dropped. Brim now takes the sender from the notification
    database and the name from the registry.
- Checked on this PC: WhatsApp, Teams, Outlook, Spotify and Edge register activators, so
  clicking their notifications in the notch opens the right place.
- Replies were tested with a stand-in activator that records what it receives. The text
  arrived exactly as typed, emoji included. Mehdi then replied to a real WhatsApp message
  from the notch, and it was sent (2026-10-24).
- **Done (2026-10-27):**
  - Win32 apps that keep their activator on a Start menu shortcut
    (`System.AppUserModel.ToastActivatorCLSID`) rather than in the registry are activated
    through it (`apps.rs`: the Start menu shortcuts are scanned once and cached by app ID).
  - Unpackaged apps with no `IconUri` get the icon the shell shows for them
    (`shell:AppsFolder\<app id>`, which covers the shortcut and the exe).
  - Acting on a notification from Brim (click, button, reply, Dismiss) takes it out of Windows'
    notification centre too, as Windows does with a clicked banner.
  - Tested live (`gaps-test.ps1`) with a test shortcut that carries a test app ID and the probe
    activator, with no registry entry: the click reached the activator, the row showed the
    shortcut's icon, and the notification left the centre.

**WhatsApp** (checked 2026-10-27, WhatsApp Desktop 2.2640.100, a WinUI app):
- Its message notifications carry a text box and a Send action (`quickReply`, with the chat's
  id), and right-click entries to turn notifications off. Nothing else: no reactions, no
  mark-as-read, no stickers, no "open this chat" other than a click on the notification.
- So the reply is plain text. **Done (2026-10-27):** an emoji button beside the reply box opens a
  row of ten under it: the ones you pick most first (`emoji.txt`, just emoji and counts), then an
  everyday set. A tap puts it in the box at the caret. Emoji draw in colour in the row and the box.
- A notification on the Notifications page that takes a reply shows a reply button on hover. It
  brings the notification back up with its box open.
- Not possible through notifications: stickers (they aren't text) and showing the chat (only the
  newest message is in the notification).
- What else could: the Android companion could read the chat's recent messages from the phone's
  notification (Android's MessagingStyle keeps a few) and reply through it, but that reply is
  text-only too. Driving WhatsApp Web from an add-on could do stickers, but automating WhatsApp
  breaks its terms, so no.

**History:** a slim, faded list on hover, scrollable; click one to act on it.
- **Done (2026-10-24):** a Notifications page in the open panel. It's the last page, so it's one
  step left of Media, and saved page numbers still point at the same pages. (Since the page tabs, it's
  the bell at the end of the row.)
  - One line per notification, newest first, up to 40: icon, app, title, as much of the body
    as fits, and how long ago ("now", "5m", "3h", "2d"). Rows fade towards the bottom of the
    list, five fit at once, and the wheel scrolls a row a notch.
  - A row under the pointer lights up and shows a × that takes it off the list. A click acts
    on it the way a click on the notification would, then takes it off.
  - Clear empties the list. It leaves Windows' notification centre alone.
  - What it holds: everything that arrives, shown or not. That includes notifications held back
    during Do Not Disturb (before, they were only in the notification centre), apps whose
    banners you turned off, and the newest 40 already in the notification centre when Brim
    starts.
  - A notification opened or cleared elsewhere leaves the list. So does one you acted on from
    the pop-up (clicked, a button, a reply), as Windows does with a clicked banner. Closing the
    pop-up with × keeps it on the list.
  - Tested with a test app ID (2026-10-24): seven sent before Brim started were listed, and one
    that arrived while DND happened to be on was held and listed. Scrolling, hover, ×, Clear,
    a click (logged as an app start) and a removal from the notification centre all behaved.
  - **Done (2026-10-27):** the list is kept across restarts in `history.bin`, encrypted for this
    Windows account (DPAPI), so it's unreadable as a file. "Keep notification history" in the tray
    menu (on by default); turning it off deletes the file, and Clear empties it. Acting on one
    from Brim also takes it out of Windows' notification centre.

**How a new one appears** (a setting, so we can see what people pick):
- **Bell:** a small bubble splits off the notch showing just a bell (and a count); click it to read.
- **Split:** the bubble shows the notification itself beside the notch.
- **Below:** the notification drops down under the notch instead of beside it.

**The split animation:** like a water droplet. The notch stretches sideways, necks in the middle,
then pinches off into two with a little bounce. It's the same animation the multi-activity split
uses (section 4).

- **Done (2026-10-24):** "New notifications" in the tray menu (`toast_style` in settings.txt):
  In the notch (the default, as before), Bell, Split and Below. The bubble is `src/bubble.rs`.
  - The split: a small bud comes out of the notch's side (or bottom, for Below), joined by a
    bridge that necks in as it moves away and pinches off just as it lands. Only then does the
    bud grow into the notification, with a slight bounce. Going back is the reverse: it shrinks
    to the bud, then is drawn in and the bridge forms again. (Growing at full size from the
    start was tried first: the neck was over within a frame and couldn't be seen.)
  - Split widens the window 190 DIP to the right only, so the notch stays at the screen's centre.
  - Under the bell, alarms, reminders and calls still show at once. The rest wait; a click on the
    bell shows them in the notch one after another, and the bell goes once they've all been seen.
  - While a notification is in the bubble, the notch doesn't open under the pointer.
  - Tested with a test app ID (2026-10-24), with burst screenshots of each split and return.
    Split and Below: the close button in the bubble highlights and works. Bell: two waited
    under a bell showing 2; a click showed both in turn.
  - The multi-activity split (section 4) reuses the bridge: `together.rs` sends the timer into a
    `bubble.rs` bubble through the same `bridge()` (checked 2026-10-27).

**Speed:** the packaged build can use the listener's change event instead of the 3 s poll.
- **Done (2026-10-24):** the notifications thread subscribes to `NotificationChanged` once it has
  access, and reads the list when it fires, plus once a minute in case an event goes missing.
  Unpackaged, the subscription fails ("Element not found") and it polls every 3 s as before. The
  banners switch now wakes the thread too, so it applies at once instead of on the next poll.
  - Measured (2026-10-24) with four test toasts sent and then removed, from send to Brim's log:
    packaged (a loose `Add-AppxPackage -Register`), 108–149 ms in and 72–117 ms out; unpackaged,
    0.8–1.6 s in and 0.4–2.9 s out.

## 3. Lyrics

- **Source:** Nusa uses **LRCLIB**, and so does Brim.
- **Spotify's own lyrics** (Musixmatch, through a private endpoint that needs your Spotify login
  cookie) are ruled out: it goes against Spotify's terms and breaks whenever Spotify changes it.
- **Timing:** it already follows Spotify's real playback position. When lyrics drift, the LRCLIB
  file was timed against a different release of the song.
- **Done (2026-10-26):**
  - The search fallback picks the synced result whose length is closest to the track's. For
    "Bohemian Rhapsody" from the film soundtrack (317 s), the first synced result was a 351 s
    Greatest Hits copy; now the 317 s one wins.
  - A per-song nudge: with the pointer on the lyric line, − and + chips fade in and shift that
    song's lines a quarter second earlier or later (up to 10 s). A click on the shift resets it.
    Brim remembers it in `lyrics-offsets.txt` (up to 500 songs).
  - Tested live on Spotify with `bench\live\nudge-test.ps1`: +, −, reset, and the shift
    remembered across a restart.
  - The lyrics view (`sheet.rs`): a button left of the transport controls widens the panel from
    500 to 620 and splits it. The player narrows into a left column (art 88 → 56), a divider
    comes in, and the lyrics scroll by on the right, centred on the sung line. That line is bold
    and white and wraps; the rest are smaller and dimmer and fade towards the top and bottom.
    A ♪ stands for the wait before the singing and for gaps. A click on a line plays from there.
    The wheel looks ahead or back and glides back to the sung line 3 s later. The timing chips
    sit in the column's top corner. One spring drives the whole morph. Remembered as
    `lyrics_view`. The window is now 700 wide (was 640) to make room.
  - Tested live with `bench\live\lyrics-view-test.ps1`.
  - The collapsed notch (200 × 26) has the battery on the left and the time in the middle. While
    music plays, a record turns at the right end with the album art as its label, and the art
    grows from that label into the open panel. Minimal mode keeps the small pill. With the
    lyrics view on, the live notch widens to 360 and shows ♪ and the sung line over the album's
    glow, or the title in the gaps.
  - In the open panel, the lyrics button sits in the bottom-right corner and the transport
    controls are back on their own. The progress bar is a thin album-coloured line with a knob,
    with the times on either side of it. The album wash stays low and rises only when the panel
    is split. The battery is a small capsule now, with a bolt beside it while charging.
  - The tray menu's "Notch bar" section chooses what the bar shows: the battery (off, icon, or
    icon and percentage), the clock (off, time, or date and time; the bar widens by 64 for the
    date) and the record with music. With nothing on, the notch falls back to the small pill;
    with the record off, the art fades in with the panel instead of growing from the label.
  - The bar is as wide as what it shows: the parts sit side by side, 8 apart, and the record
    sits in the rounded end. The battery follows Windows 11: a thin outline whose fill shows the
    charge (green while charging, red when low) with a solid white bolt inside it. A ring around
    the record fills as the song plays. The progress line along the notch edge is off by
    default now; "Progress along the edge" in the tray menu brings it back.
  - The lyric in the notch pill is centred, with its ♪ just before it, and so are the lines in
    the split view's column. The lyrics button is a microphone in the transport row, after
    Next, in the accent with a dot under it while on.
  - Still to do: pick a font.

## 4. More than one thing at once

Done for music, the focus timer, downloads, calls and screen recording, on the pill and the Sun
(2026-10-27). One layout picks a lead (music, then a call, a recording, the timer, a download),
what goes under and what goes in the bubble. On the Sun, stacked is concentric bands, split a small
half-sun bubble, and taking turns the same 8 s turns.
- **Calls and recordings** come from Windows' privacy records (the consent store's
  `LastUsedTimeStart`/`Stop` for the mic, camera and screen capture), on registry change events,
  read 1.2 s after a change so a screenshot's blink doesn't show. An app that crashes mid-call can
  leave its record "in use" until it next runs.
- **Downloads** come from the partial files browsers write into Downloads (`.crdownload`, `.part`,
  `.partial`), on the folder's change notification, looked at every 3 s only while one runs. The
  total size isn't readable anywhere (taskbar progress can only be set; Chrome's history is locked
  and written late), so it shows how much has arrived, then "Done" for 6 s.
- Each can be switched off in the tray (Notch bar → Show downloads / calls / screen recording).
The styles:
- **Split:** two bubbles with the droplet animation.
- **Stacked:** a second, thinner layer under the pill.
- **Rotate:** they take turns.

## 5. Position anywhere along the edge

1. Triple-click and hold for about 2 s to enter move mode.
2. Drag the notch along any edge. It turns to face the edge it's on.
3. In a corner it becomes a floating island, like a punch-hole camera.

All three stages were built on branch `feat/edge-move` and merged into phase3 (2026-10-27).

**Stage 1, the top edge, built on branch `feat/edge-move` (2026-10-26).** It all
lives in `edge.rs`.
- **Move mode:** triple-click an empty spot of the open panel and hold the third press for 2 s,
  or pick "Move the notch" in the tray menu. The panel closes, and the notch shows the lit rim and
  the coloured top line. A drag moves it left or right; letting go ends move mode. So does a click
  without a drag, or 8 s untouched.
- Near the middle (14 DIPs) it snaps to the middle. It never goes so far that the open panel
  (with the lyrics column, and a Split bubble's room on the right) would leave the screen.
- Saved as `notch_x` in settings.txt: the centre's distance from the middle as a fraction of the
  screen's width, so it keeps its place across resolution and scale changes.
- Live test: `bench\live\move-test.ps1`.

**Stage 2, the bottom and side edges, built on the same branch (2026-10-26).**
- In move mode, dragging the notch near another edge moves it there once the pointer is 24 DIPs
  nearer to that edge than to the current one. The edge is saved as `notch_edge`, and `notch_x`
  becomes the fraction along that edge.
- The notch turns to face its edge. On the sides the whole notch turns a quarter, panel included,
  so its text reads sideways. On the bottom only the outline flips; what it shows stays upright,
  with the tabs nearest the edge.
- Two frames, both in `edge.rs`: the edge frame (the outline, the window region, the hover area,
  the edge push) and the content frame (drawing and clicks). `Edge::matrix` and `content_matrix`
  turn them into the window.
- The top edge spans the whole screen as before. The other edges use the work area, so the notch
  sits beside the taskbar rather than over it.
- Bubbles (the Split style, and toasts beside the notch) only go with the top edge. Elsewhere
  toasts show in the notch and Split falls back to Under.
- `move-test.ps1` now also drags it to the left, right and bottom, opens it on each, restarts on
  the bottom, and drags it back to the top.

**Stage 3, the floating island in a corner, built on the same branch (2026-10-26).**
- Dragged within 96 DIPs of both sides of a corner of the work area, the notch comes off the
  edges and floats there, 10 DIPs in from both sides. It leaves the corner once the pointer is
  24 DIPs further out, onto the nearest edge. Saved as `notch_edge` = `top_left`, `top_right`,
  `bottom_left` or `bottom_right`.
- It is rounded all round (no ears), stays upright, and hugs its corner's side, so it opens
  out of the corner: downwards in the top corners, upwards in the bottom ones, like the top and
  bottom edges whose frames it uses.
- It opens when the pointer is pushed against the screen's edge beside it (in line with it), or
  by hovering as anywhere else.
- `move-test.ps1` also covers the top-left and bottom-right corners, opening them, and a restart
  in a corner.

**Flowing round corners, on branch `feat/edge-flow` (2026-10-27).** Mehdi's feedback: it stopped
short of a corner and then popped into it, and on the sides its text was sideways.
- The window is the same size on every edge and stays on the screen; the notch slides inside it,
  right into the corner. The old limit that kept the open panel 250 DIPs from the side is gone:
  opening in a corner, it grows away from it.
- In a corner it **wraps** round by default: it tucks flush into the corner, squares off the corner
  end and folds its ears away, then carries on down the next edge from the corner, following the
  pointer. Let go in a corner, it settles on its edge tucked into the corner.
- **Islands in corners** (tray toggle, `corner_island`, off by default) makes the old island
  instead. Both are spring morphs (`Mover::float` and `Mover::wrap`, critically damped, about
  0.3 s) that start from wherever the notch is, so it can be dragged in and out mid-way. In a
  corner both edges' outlines are the same, so the edge changes there without a jump.
- What the notch shows is **upright on every edge**: the content is only ever moved, never turned.
  On a side the outline stands out like a tab, as long as the content is tall and as deep as it is
  wide, and opens the same way. The Sun shape is a pill there.
- An island's gap from the screen's edge, in line with it, counts as on it, so the push that opens
  it doesn't close it again. An island reached along a side settles into its top or bottom edge's
  frame when let go.
- `move-test.ps1` was redone for this: a drag right into the top-right corner, a wrap round the
  top-left corner and down the left edge, the right edge, and islands with the toggle on.
  It doesn't open the notch in the top-right corner: there it's over a maximised window's
  buttons, where it steps aside.

## 6. More ways to keep out of the way

Built on branch `feat/keep-out-of-way` and merged into phase3 (2026-10-26). All of it lives
in `reach.rs`.
- **Open on click** (tray → "Open on": Hover / Click, `open_on` in settings.txt). With Click, the
  notch lights up with a faint white rim where it would have opened, and takes clicks there; only
  a click opens it. Where there's something to click beneath, it stays click-through and
  see-through as with Hover. It closes as before. NotchNook offers both.
- **Step aside for window buttons** (always on). Brim asks the window under the notch what is
  there (`WM_NCHITTEST`, the way Windows 11 finds the maximise button for snap layouts). If it's
  a close, maximise, minimise or help button (`HTCLOSE`, `HTMAXBUTTON`, `HTMINBUTTON`, `HTHELP`),
  the resting notch springs down to a 3 DIP line and its contents fade. The window region shrinks
  with it, so the whole button is visible and clickable. This starts 14 DIPs below the notch,
  asking about the point straight above the pointer, so it has stepped aside by the time the
  pointer reaches the button. An edge push there doesn't open the notch, since the button may be
  at the very top. It springs back once the pointer is off the button or away. Apps that draw
  their own buttons and answer `HTCLIENT` for them aren't caught; they get the usual
  click-through.
- **Hold Ctrl to see through** (tray → "Hold Ctrl to see through", `peek`, on by default). Hold
  Ctrl by itself for 150 ms with the pointer on the notch, and anything it shows, the open panel
  included, turns see-through and lets clicks through until Ctrl is let go. A click while you
  hold goes through too. Only Ctrl on its own counts: the keyboard hook clears it as soon as
  another key is pressed, so Ctrl+C or Ctrl+scrolling never flickers it. It's a switch rather
  than a choice of key, because Alt on its own opens menu bars and Shift is used for
  shift-clicking, so Ctrl is the only key that is safe, and the switch is there for anyone who
  holds Ctrl for something of their own over the notch.
- **The hover area is tight to the visible notch.** It is the outline itself
  (`Outline::contains`, ears excluded), and the window region is the same outline, so nothing
  beside the notch is ever covered. `bench\live\aside-test.ps1` checks that 3 px beside each side
  neither opens it nor belongs to Brim. The 14 DIP zone below only asks questions; it never takes
  input. One change: after a click goes through, the pointer now has to leave that zone, not just
  the notch, before hovering can open it again.
- Tested live with `bench\live\aside-test.ps1`, which uses a fake title bar of its own
  (`caption-under.ps1`): 14 checks, all passing. Hold Ctrl wasn't driven live, because pressing
  Ctrl means sending keyboard input to whatever window is in front.

## 7. Add-ons

The core Brim stays light: the notch, music, notifications, timers and the like. Heavier
features are **add-ons** you choose to install from an Add-ons page, each one saying up front
what it costs ("uses about N MB of memory while recording").

- **How they're built:** each add-on is its own small signed program, downloaded only when you
  add it and running only while it's switched on. Brim talks to it over a local pipe. So:
  - An add-on that's off costs nothing.
  - A crash in one can't take the notch down.
  - It can be removed cleanly.
- **Usage data:** we'd like to see which settings and add-ons people use. If we do, it has to be
  opt-in and anonymous, sent through the existing feedback Worker, and switchable off in the menu.

**Status (branch `claude/addons-dc8430`, not merged):**
- **Built:**
  - the add-on host (`src/addons.rs`) and protocol version 1 (`docs/notes/addons-protocol.md`,
    crate `addons/sdk`);
  - the Add-ons page (tray, "Add-ons…");
  - the crosshair add-on (`addons/crosshair`);
  - an add-on's dot in the resting notch;
  - shuffle and repeat on the media page, through Windows' media controls (`docs/notes/spotify-extras.md`).
- **Designed only:**
  - installing signed add-ons from releases (in the protocol doc);
  - clips (`docs/notes/clips-design.md`);
  - Spotify's queue and library, which need a sign-in.

**First add-on ideas:**
- **Screen and game clips:**
  - Capture with Windows Graphics Capture.
  - Encode on the graphics card through Media Foundation (NVENC, AMF or Quick Sync), so games
    barely notice.
  - A replay buffer keeps the last 30 s in memory, and a hotkey saves it as a clip.
  - Full recording on demand.
  - The notch shows a red dot while recording and the clip's thumbnail when saved; clips can go
    to the shelf.
- **Crosshair:** a click-through overlay that stays on even when Brim is hidden.
  - It works over windowed and borderless games.
  - Most "exclusive fullscreen" games on Windows 10/11 actually run with fullscreen optimisations,
    which let overlays like this show (Crosshair X works the same way).
  - It doesn't inject into the game, which keeps it clear of anti-cheat.
  - Settings: shape, colour, size, gap, outline, per-game profiles.
- **Others:**
  - an FPS and performance readout
  - a colour picker
  - screenshot and annotate
  - a clipboard history
  - Discord voice status
  - a stream deck–style button row
