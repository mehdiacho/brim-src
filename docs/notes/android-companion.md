# Brim companion for Android

Design notes for an Android app that pairs with Brim on the PC. The aim, in Mehdi's words: an Android
app that syncs with Brim, mirrors the phone's notifications and, once it's far enough along, mirrors
the screen too, so any Android phone gets the Mac/iPhone kind of continuity on Windows.

Written 2026-10-27 (session `f8f9f3cf`). Stage 1 shipped in 0.5.0. Stage 2 (replies, clipboard,
files) was built on `claude/android-stage2-270dff` on 2026-10-28 (session `1fb3b22f`, issue #40).
Stage 3 is a plan.

## Ground rules

- **Nothing leaves the LAN.** No cloud relay, no account, no telemetry. The phone and the PC talk
  to each other directly, or not at all.
- **Notification text is private.** It is encrypted on the wire, never logged (Brim's log records
  the package name and the event, never the title or text), and kept only in memory, the same as
  Windows' own notifications in Brim.
- **Off unless paired.** Brim opens no port, advertises nothing and starts no thread until the
  user pairs a phone. "Forget phone" closes it all again.
- **No copied code.** Phone Link, Nusa, KDE Connect and scrcpy are references for what is
  possible. scrcpy is Apache-2.0, so code taken from it would have to carry its licence and
  notices. The plan below doesn't need any of it.
- **No adb for users** (#58). Someone who isn't technical installs the app, scans a QR code, and
  everything works. They never turn on developer options, USB or wireless debugging, or install
  adb. adb is for our tests only (`phone-test.ps1`, emulator installs). The next section says how
  each stage keeps to that.

## For everyone: no adb, developer options or wireless debugging

Mehdi's requirement (2026-10-29, #58). Every stage is checked against it before it's built.

- **Allowed:** the app's own screens, Android's ordinary permission prompts, and the Settings pages
  Android itself links to (notification access, accessibility, "allow restricted settings").
- **Not allowed:** anything that needs developer options, USB or wireless debugging, adb, root, or
  a permission only adb can grant (`WRITE_SECURE_SETTINGS`, `pm grant` of a development
  permission, silent installs). Bundling adb inside Brim doesn't help: the phone would still need
  debugging turned on.
- **Install:** the Play Store, or an APK link the pairing QR can open. A sideloaded APK asks the
  user to allow installs from that source once. That's an ordinary prompt, but it's why a Play
  listing is the smooth path (#49).

**Stages 1 and 2, checked 2026-10-29.** Neither uses adb, and neither needs developer options.
- Pairing: the phone's own camera reads the QR code, then a TCP link on the LAN. Typing the link
  in by hand works when the camera can't.
- Notifications, battery and now playing: notification access, turned on from a Settings page the
  app opens.
- Replies: the notification's own RemoteInput.
- Clipboard: the share sheet, a quick-settings tile and a button in the app.
- Files: the share sheet.
- **One rough edge:** since Android 13, a *sideloaded* app's notification access is a "restricted
  setting". The switch stays greyed out until the user taps **Allow restricted settings** in the
  app's info page (⋮ menu). It's an ordinary Settings step, not a developer one, but the app
  should walk users through it. Apps installed from the Play Store don't get this.
- Our tests use adb to do what a user does by hand: install, open the pairing link, grant access,
  post a notification, share a file. None of it is in the app.

**Stage 3 and later.** Mirroring uses MediaProjection, and remote control uses an accessibility
service the user turns on (see Stage 3). The idea of Brim speaking the adb protocol itself is
dropped, because it needs wireless debugging.

## Pairing

1. In Brim: tray menu → **Pair a phone…**. Brim makes its long-term key if it doesn't have one yet,
   starts listening, advertises itself over mDNS, and shows a window with a QR code. The window
   also prints the address and port, for typing in by hand if the camera can't be used.
2. The QR holds a URI:

   ```
   brim://pair?v=1&h=192.168.0.10,10.5.0.2&p=47821&k=<Brim's public key>&s=<one-time secret>&n=<PC name>
   ```

   - `h`: every LAN IPv4 address of the PC, in order. The phone tries each.
   - `k`: Brim's static P-256 public key (X‖Y, 64 bytes, base64url).
   - `s`: a 16-byte random secret, base64url. It is good for one pairing and dies when the window
     closes, or after 10 minutes.
3. The phone reads the code in one of three ways:
   - **Scan the code on your PC** in the app (#64). Android's own camera prompt comes first. The
     camera is the framework's Camera2 (`Scan.kt`), and each frame's brightness goes to a QR
     decoder: ML Kit's barcode scanning with its model bundled, so it needs no Play services
     (Mehdi's pick in #49, 2026-10-30). Its native library is 3-6 MB per ABI, so the build also
     makes one APK per ABI (`app-arm64-v8a-*.apk` fits almost every phone) next to the universal one.
   - The phone's own camera app, which offers to open the `brim://pair` link that the companion
     registers for.
   - Pasting the link into the app.

   The app connects and runs the handshake in pairing mode
   with `s` as the pre-shared key. A phone without the secret can't pair. A Brim without the private key for `k`
   can't finish the handshake, so the phone knows it reached the right PC.
4. Both sides keep what they learnt:
   - Brim keeps the phone's public key, its name and a 32-byte pair key.
   - The phone keeps Brim's public key, its addresses, port and name, and the same pair key.

   Brim says "Paired with Pixel 8" in the notch.

**Reconnecting.** The phone tries the addresses it remembers first. If none answer (DHCP gave the
PC a new address), it browses mDNS for `_brim._tcp` and picks the instance whose `id` TXT record
matches the fingerprint of the key it paired with. A name alone proves nothing: the handshake does
the proving.

**Where keys live.**
- **Brim:** its private key is stored in `%LOCALAPPDATA%\Brim\companion.txt`, encrypted with
  DPAPI, so only the same Windows user can read it.
- **Phone:** in app-private storage, encrypted with a key that never leaves the Android Keystore.
  A later version can do the ECDH inside the Keystore itself (API 31+).

## Handshake and encryption

The handshake is a Noise-style key agreement, built only from what each platform already has: CNG
(`bcrypt.dll`) on Windows and `javax.crypto` on Android. That means no new crates or libraries.

- **Primitives.** P-256 ECDH, SHA-256, HKDF-SHA256 and AES-256-GCM.
- **Framing.** Every frame is a 4-byte big-endian length followed by the payload, at most 1 MiB.

Notation: `P` and `B` are the phone's and Brim's static key pairs; `e` and `f` are fresh ephemeral
pairs for the phone and for Brim.

1. Phone → Brim, plaintext JSON: `{"v":1,"mode":"pair"|"resume","id":P.pub,"e":e.pub}`.
2. Brim decides whether to go on:
   - in **pair** mode, only while the pairing window is open, with the QR secret as `psk`;
   - in **resume** mode, only if `P.pub` is a paired phone, with that phone's pair key as `psk`.

   Otherwise it closes the connection without saying why.
3. Brim → phone, plaintext JSON: `{"v":1,"e":f.pub}`.
4. Both sides compute:

   ```
   ee = DH(e, f)   es = DH(e, B)   se = DH(P, f)
   th  = SHA-256("brim-companion/1" ‖ P.pub ‖ e.pub ‖ B.pub ‖ f.pub)
   okm = HKDF-SHA256(salt = psk, ikm = ee ‖ es ‖ se, info = th, 96 bytes)
   k_up = okm[0..32]  (phone → Brim)   k_down = okm[32..64]  (Brim → phone)   pair key = okm[64..96]
   ```

   - `es` proves Brim holds `B`.
   - `se` proves the phone holds `P`.
   - `ee` gives forward secrecy.
   - `psk` binds the pairing to the QR code, and a later session to the earlier pairing.

   The pair key is only stored in pair mode.
5. From here on, every frame is AES-256-GCM sealed under the sender's key. The nonce is 4 zero
   bytes followed by a 64-bit big-endian counter, starting at 0 and kept per direction. A counter
   is never reused, because a new connection means new keys.
6. The phone's first sealed frame is `hello` and Brim answers `welcome`. If the keys don't match,
   the first frame fails to open and the connection closes.

**Why not TLS?** TLS with pinned self-signed certificates would also work. In Rust it means rustls
plus ring (both are in the cargo cache, so they're one approval away), or SChannel, which is
painful. The handshake above is about 300 lines on each side and has no dependencies. But it is
hand-rolled, so a review is worth having before release. Moving to Noise proper (`snow` in Rust,
noise-java on Android) would cost little later, because the framing stays the same.

## Transport

- **Wire.** TCP on the LAN. Brim listens on port 47821, or on any free port if that one is taken;
  the QR and the mDNS record say which. TCP rather than WebSocket: there's no browser on either end,
  so WebSocket would only add framing.
- **Keep-alive.** The phone sends `ping` every 30 s. Brim drops a connection after 75 s of
  silence, and the phone reconnects with backoff (1, 2, 5, 10, 30 s).
  - The connection lives in the NotificationListenerService's process, which Android keeps
    running while notification access is granted. So there's no foreground service and no
    persistent notification. A foreground service can come back if some phone kills it anyway.
  - Doze can delay the socket. That's acceptable for stage 1, because Wi-Fi stays up with the
    screen off on most phones.
- **Windows Firewall.** The first time Brim listens on all interfaces, Windows asks whether to allow
  Brim on private networks. Mehdi needs to say yes once. Live tests bind to 127.0.0.1 only
  (`BRIM_COMPANION_BIND`), so they never raise that dialog.
- **Bluetooth.** An RFCOMM fallback, for when there's no shared Wi-Fi, comes later. It would carry
  the same frames, so only the socket changes.

## Messages

JSON objects in sealed frames, each with a `"t"` type. Stage 2 adds one binary frame (file chunks,
below).

### Versions and capabilities

- The **handshake** stays at `v: 1`, and its plaintext JSON doesn't change. That is what lets a
  stage-1 phone and a stage-2 Brim (or the other way round) still meet.
- The **message protocol** is negotiated inside the sealed channel:
  - `hello` carries `v` (the phone's message protocol, 2 for stage 2) and `caps`, the stage-2
    features it takes: `reply`, `clip`, `file`.
  - `welcome` carries `v` and `caps` back, but only to a phone that sent `caps`. A stage-1 phone
    gets the stage-1 `welcome`, unchanged.
  - Brim's `clip` cap is there only while its **Share clipboard** switch is on. When the switch
    changes, Brim sends `caps` again.
- **Rules.** Nobody sends a message the other side didn't list. Both sides ignore a `t` they don't
  know, and a binary frame they don't expect. A stage-1 Brim (0.5.0) sends no `caps`, so a stage-2
  phone sends it no `clip` or `file` and says "Update Brim" in the share sheet.
- A later stage adds caps, not versions, wherever it can. `v` moves only if an existing message
  changes meaning.
- **Several phones** (#66, 2026-10-30) stay at `v: 2`: pairing another phone no longer forgets
  the first, and the `primary` cap says which phone is primary. A phone without the cap still
  works alongside; it just never hears about primaries.

Phone → Brim:

| `t` | Fields | Stage |
|---|---|---|
| `hello` | `name`, `model`, `app` (companion version) | 1 |
| `hello` (stage 2 adds) | `v` (2), `caps` (`["reply","clip","file"]`) | 2 |
| `notif` | `key`, `pkg`, `app`, `title`, `text`, `when` (ms), `icon` (base64 PNG, 64 px), `actions` (labels), `reply` (index of the action with a free-form RemoteInput, or -1), `sticky` | 1 (actions and reply: sent from 1, used from 2) |
| `removed` | `key` | 1 |
| `battery` | `level` (0–100), `charging` | 1 |
| `media` | `title`, `artist`, `album`, `playing`, `pos`, `dur` (seconds); no fields means nothing is playing | 1 |
| `ping` | | 1 |
| `clip` | `text` (at most 256 KiB of UTF-8): put it on the PC's clipboard | 2, only while Brim lists `clip` |
| `file` | `id` (u32), `name`, `size` (bytes, at most 2 GiB): may I send this? | 2, only if Brim lists `file` |
| *chunk* (binary) | `0x01`, `id` (u32 BE), `offset` (u64 BE), then the data (at most 256 KiB; the app sends 64 KiB) | 2 |
| `file_end` | `id`: that was all of it | 2 |
| `file_cancel` | `id`: giving up | 2 |
| `hello` (control centre adds) | `settings` in `caps` | 2, `settings` cap (#56) |
| `settings_get` | the app's screen shows Brim's settings: send them, and again after every change | 2, only if Brim lists `settings` |
| `set` | `id` (a row's id), `value` (a switch's wanted state 1/0, a choice's option index, or a slider's value) | 2, only if Brim lists `settings` |
| `make_primary` | make this phone the primary one | 2, only if Brim lists `primary` |

Brim → phone:

| `t` | Fields | Stage |
|---|---|---|
| `welcome` | `name` (PC name) | 1 |
| `dismiss` | `key`: cancel it on the phone | 1 |
| `open` | `key`: fire its content intent | 1 |
| `media_cmd` | `c`: `toggle`, `next` or `prev` | 1 |
| `pong` | | 1 |
| `welcome` (stage 2 adds) | `v` (2), `caps` (`reply`, `file`, and `clip` while Share clipboard is on); only to a phone that sent `caps` | 2 |
| `caps` | `caps`: Brim's list changed (Share clipboard switched) | 2 |
| `action` | `key`, `i`, `text` (for a reply) | 1 (used from 2) |
| `clip` | `text` (at most 256 KiB): put it on the phone's clipboard | 2, only to a phone that lists `clip` |
| `file_ok` | `id`: go ahead | 2 |
| `file_no` | `id`, `why`: refused or failed; any partial file is gone | 2 |
| `file_done` | `id`: it's on the shelf | 2 |
| `settings` | `sections`: `[{name, rows: [{k, id, label, note, …}]}]`, where `k` is `group`, `info`, `switch` (`on`), `choice` (`options`, `index`) or `slider` (`min`, `max`, `step`, `value`) | 2, after `settings_get` and after each change while the phone watches |
| `primary` | `on` (this phone is the primary), `count` (phones paired). Sent after `welcome`, and to every phone whenever either changes | 2, only to a phone that lists `primary` |

A binary frame's plaintext starts with a byte below `0x20`; a JSON frame's always starts with `{`.
Only `0x01` (a file chunk) exists.

## Stage 1: notifications, battery, status, now playing (built; not yet tried on a phone)

**Phone.**
- A `NotificationListenerService` sends `notif` for posted notifications and `removed` when they
  go. It skips:
  - ongoing and group-summary notifications;
  - the companion's own notifications;
  - silent ("ambient") ones and ones with neither title nor text;
  - later: anything the user turned off per app (a switch per app, all on at first). That isn't
    built yet.
- When Brim says `dismiss`, it calls `cancelNotification(key)`. When Brim says `open`, it sends
  the content intent. On Android 14+, starting an activity from the background needs the BAL
  opt-in, so stage 1 only promises the dismiss.
- Battery comes from the sticky `ACTION_BATTERY_CHANGED` broadcast, sent when the level changes.
- Now playing comes from `MediaSessionManager.getActiveSessions(listenerComponent)`, which the
  notification-listener permission allows. Media commands go back through the
  `MediaController`'s transport controls.

**Brim.** The module is `src/companion/`. It does nothing until a phone is paired.
- Phone notifications become ordinary `Toast`s, so they get the banner, the bubble styles, the
  notifications page and Do Not Disturb holding for free.
  - Each toast's `Activation` is `Phone(..)`.
  - Its id has the top bit set, so it can't collide with the Windows listener's ids.
- A click opens the notification on the phone. The close button dismisses it there too. When the
  phone removes one, Brim drops it.
- Battery and connection show as a pop-up like Bluetooth's: "Pixel 8 · Connected · 82%", and a
  warning at 15%.
- Phone now-playing is used when the PC has no media session of its own. It drives the live
  activity and media page as usual, with no album art in stage 1, and play/pause/next/prev go back
  to the phone.
- Tray (ids 60–69):
  - **Pair a phone…** (60);
  - a status line (61: "Pixel 8 · Connected · 82%");
  - **Forget phone** (62).

## Stage 2: replies, clipboard, files (built 2026-10-28)

- **Quick replies.** A notification's first action with a free-form `RemoteInput` maps to the
  toast's reply box (`Reply` with `Activation::Phone`), with the same emoji row as Windows
  replies. Send goes out as `action` with `text`. The phone fills the RemoteInput through
  `RemoteInput.addResultsToIntent` and sends the action's PendingIntent. This is how Wear OS and
  Android Auto reply, and it works for WhatsApp, Messages, Telegram and Signal.
  - A chat then updates its notification to show the reply. When the newest message in a
    `MessagingStyle` notification is the user's own, the phone keeps it for actions but doesn't
    send it, so Brim doesn't pop your own reply back at you.
  - The phone passes on at most 4000 characters (Brim's box stops well short of that).
- **Clipboard.** Opt-in, off by default, text only. The one switch is Brim's tray **Share
  clipboard** (Phone section, ID 63, `phone_clipboard` in settings.txt). With it off, Brim
  doesn't listen to the clipboard at all, lists no `clip` cap, and ignores `clip` from the phone.
  - **PC → phone:** `AddClipboardFormatListener` while the switch is on. Brim never sends text
    Windows marks private: `ExcludeClipboardContentFromMonitorProcessing` or
    `Clipboard Viewer Ignore` present, or `CanIncludeInClipboardHistory` /
    `CanUploadToCloudClipboard` set to 0. Password managers set these. The same text twice in a row
    goes once, and Brim's own write from the phone isn't sent back.
  - **Phone → PC:** Android 10+ lets an app read the clipboard only while it's in front, so the
    phone sends it only when asked: sharing text to **Send to PC**, the **Clipboard to PC**
    quick-settings tile (which opens an invisible activity that reads it once it has focus), or
    the app's button. Text the phone marks sensitive (`EXTRA_IS_SENSITIVE`, Android 13+) stays on
    the phone. Brim puts what arrives on the clipboard marked `CanUploadToCloudClipboard = 0`, so
    it isn't sent on to Microsoft's cloud clipboard. Then it shows "Copied to the clipboard".
  - Clipboard text is never logged on either side.
- **Files to the shelf.** **Send to PC** in the share sheet (one file or several, up to 20).
  - The app opens each file while the share's permission lasts, then sends `file`. It waits for
    `file_ok`, streams 64 KiB chunks with back-pressure (at most 8 frames queued), then sends
    `file_end` and waits for `file_done`. A small sheet shows the progress, and closing it doesn't
    stop the transfer.
  - Brim writes into `%LOCALAPPDATA%\Brim\Shelf`:
    - first a hidden `.brim-<id>-<random>.part` file, deleted if the transfer fails, is cancelled,
      or the link drops;
    - on `file_end`, if exactly `size` bytes arrived, a rename to the shelf's safe name. That means
      no path (`..\` and `C:\` can't escape), no device names, no direction overrides, at most 120
      characters, and `(2)` rather than overwriting.
    - Shell types that act when Explorer merely lists them (`.lnk`, `.url`, `.scf`, `.library-ms`,
      …) get a `_` after their extension.
    - Every file gets the Mark of the Web (`Zone.Identifier`, zone 3), so SmartScreen and
      Protected View treat it like a download.
  - **Limits:** 2 GiB a file, 4 transfers open at once, chunks in order with every offset
    checked. The sealed frames already rule out loss, reordering and replay.
  - The file then lands on the shelf like a drop: the shelf page opens and the mascot cheers.
  - Files from the PC to the phone (dragging from the shelf onto a phone tile) are left for later.

## Control centre (#56, built 2026-10-29)

The app is also the PC notch's control centre. Branch `claude/android-control-centre`, on top of
stage 2 and the settings window (#55).

- **Brim's settings from the phone.** A "Brim on your PC" card shows the same sections and rows as
  Brim's settings window, each section opening on a tap. Switches, choices (radio rows) and sliders
  (sent once on release) go out as `set`. The card shows what Brim sends back, so the PC is always
  the source of truth.
  - Brim builds the message from the settings window's own rows (`settings_app::rows`), so a new
    setting shows on the phone with no app change. Buttons and text fields are never sent or
    accepted. That keeps Forget phone, Pair, Check for updates and the feedback box on the PC.
  - Brim checks every `set` against the current rows (`companion/remote.rs`): a known id, an
    in-range option, a slider value clamped and snapped to its step. Then it applies it through the
    settings window's own command path, so the tray, the window and the phone never disagree.
  - Brim resends `settings` after every change from anywhere while the phone watches (it asked
    with `settings_get` on this connection).
- **What the phone sends.** A "This phone sends" card: switches for notifications and now playing
  (on at first, kept on the phone). Turning notifications off clears the ones Brim shows. Turning
  now playing off tells Brim nothing is playing. The battery always goes. The clipboard's switch
  is Brim's Share clipboard, under Phone.
- **Permissions.** Each permission is a switch that opens Android's own page for it, because an app
  can't grant or revoke these itself, and none needs developer options (#58):
  - notification access: this app's own switch on Android 11+. On a sideloaded install on
    Android 13+ it also explains **Allow restricted settings**, with an App info button;
  - running in the background (battery optimisation);
  - screen capture and accessibility: listed, and asked for when mirroring arrives.
- **Tested:** `remote.rs` unit tests; `fake-phone.ps1` (settings_get, set, buttons refused);
  `phone-test.ps1` on the emulator, which passed on 2026-10-30 at d1fa2ad. The app's screen asks for
  the settings, a tap opens Notch, a tap on Flared ears changes settings.txt, and Brim logs "setting
  14 changed from the phone".

## Several phones and the primary (#66, built 2026-10-30)

- Up to four phones stay paired and connected at once. Pairing a fifth forgets the oldest one that
  isn't the primary. **Forget phones** forgets them all.
- **The primary** is the first phone paired, until another is picked: the settings window's
  **Primary phone** choice (Phone section, ID 64, shown once two are paired), or **Make this the
  primary phone** in the app (`make_primary`). The pick is stored in `companion.txt`
  (`primary=<key>`).
  - Its now playing is the one shown. Another phone's shows only when the primary has none,
    playing ones first. Play/pause goes to whichever phone's music is showing.
  - Its banners go ahead of other phones' when several are waiting. Windows' own and anything
    sticky (alarms, calls) keep their place.
  - The shared clipboard goes to it, and only to it. Any phone may still send its clipboard,
    files and settings changes to the PC.
- With several phones, a toast's app line names its phone ("Chat · Pixel 8"). A toast's id hashes
  the phone's key with the notification key, so the same notification on two phones is two
  toasts.

## Stage 3: screen mirroring

**Plan update (2026-10-28).** Nothing is built. Stage 3 should arrive as a `mirror` cap on both
sides, not a new handshake version. The video goes over a second TCP connection that resumes with
the same pair key, so the notification link never waits behind a large frame. Its frames reuse the
binary-frame idea: a kind byte below `0x20`, then the access unit. Input goes back as JSON
(`tap`, `swipe`, `key`, `text`) on the main link. The first slice to build is a view-only mirror
(MediaProjection plus MediaCodec, and Media Foundation on Brim), with no input.

**The video path.**
1. `MediaProjection` gives a virtual display. Android 14+ asks for consent every session and shows
   the status-bar chip.
2. That display feeds the input `Surface` of a `MediaCodec` encoder:
   - H.264 High, or HEVC where the device has a hardware encoder;
   - 1080p or the phone's own resolution at 30–60 fps;
   - 4–8 Mbit/s, with `KEY_REPEAT_PREVIOUS_FRAME_AFTER` so a still screen costs nothing.
3. Access units go over a second TCP stream, sealed the same way, so a large frame never blocks
   the notification channel.
4. Brim decodes with Media Foundation's H.264/HEVC decoder MFT, DXVA-accelerated through an
   `IMFDXGIDeviceManager` on Brim's own D3D11 device. That puts the frames straight into D3D11
   textures, which go into a DirectComposition visual in a "Phone" window, so there's no copy
   through the CPU. The Microsoft HEVC decoder needs the "HEVC Video Extensions" from the Store,
   so H.264 is the default.

**Input back.** Brim turns its pointer events into phone coordinates and sends `tap`, `swipe`,
`key` and `text` messages.

**How scrcpy does it (as a reference only).**
- scrcpy pushes a small server jar over adb and starts it with `app_process` as the shell user.
- The shell user may capture the screen without MediaProjection's consent and inject input
  directly (`InputManager.injectInputEvent`).
- Video goes over an adb-forwarded socket, raw H.264/H.265/AV1 with a small header per packet.

The fidelity is excellent, but it needs USB debugging, or wireless debugging on Android 11+, turned
on by the user.

**Is a no-adb path realistic?** Yes, with limits.
- **Video:** MediaProjection is a public API and works on every phone from Android 5. The costs are
  the consent prompt each time and the status-bar chip. Since Android 14 the user may share a
  single app instead, which is fine.
- **Input:** an `AccessibilityService` can do it.
  - `dispatchGesture` (API 24+) does taps, swipes and long presses, and `continueStroke` (API 26+)
    makes drags continuous.
  - `performGlobalAction` gives Back, Home and Recents.
  - `ACTION_SET_TEXT` on the focused node types text. Raw key events (games, Ctrl+A) aren't
    possible.
- **The catches:**
  - Google Play only allows accessibility services that help people with disabilities. That's
    fine for a sideloaded or F-Droid build, but a Play listing would need a declared, reviewed
    use.
  - Android 13+ "restricted settings" stops a sideloaded app's accessibility service from being
    turned on until the user allows it from the app's info page.
  - Each gesture adds 20–50 ms.

  It's realistic for viewing the phone and doing taps, scrolls and typing. It isn't for games.
- **No adb power path.** Brim speaking the adb wire protocol itself (a wireless-debugging pairing
  code, then a shell-user server like scrcpy's) would give better input. It's dropped, because it
  needs wireless debugging (#58).

## Repository layout

```
companion/android/        Kotlin + Jetpack Compose app (Gradle 9.6, AGP 9.2, Kotlin 2.4,
                          compileSdk 37, minSdk 29), package app.brim.companion
  app/src/main/java/app/brim/companion/
    MainActivity.kt         pairing (scan, camera link or paste), status, the primary phone,
                            and the cards below
    Scan.kt                 Scan the code on your PC: Camera2 frames to ML Kit's QR reader
    ControlCentre.kt        the Brim-on-your-PC, This-phone-sends and Permissions cards (#56)
    Remote.kt               Brim's settings from the phone: settings_get, set, parsing
    Sync.kt                 what the phone sends (notifications, now playing)
    Link.kt                 connection: handshake, sealed frames, reconnect, mDNS fallback
    Crypto.kt               P-256, HKDF, AES-GCM (javax.crypto only)
    Pairing.kt              the brim://pair link, the stored pairing (sealed by the Keystore)
    NotifyService.kt        NotificationListenerService: notif / removed / battery / media,
                            and Brim's dismiss / open / action / media_cmd
    Wire.kt                 versions and caps, chunk frames, clipboard limits
    Clip.kt                 the shared clipboard, phone side
    Files.kt                files to Brim's shelf
    ShareActivity.kt        "Send to PC" in the share sheet
    ClipTile.kt             the Clipboard to PC tile and its invisible reader
  app/src/test/.../CryptoTest.kt, WireTest.kt
  jvm-checks/               a JUnit stand-in and run.sh, for the tests without junit
src/companion/            Brim side, off unless paired
  mod.rs                    state, settings, the server thread, messages to and from the UI
  crypto.rs                 CNG: P-256, SHA-256, HKDF, AES-GCM, DPAPI, random
  qr.rs                     a small QR encoder (byte mode, levels L and M, versions 1–15)
  pairing.rs                the pairing window
  wire.rs                   versions and caps, chunk frames, clipboard limits
  clip.rs                   the shared clipboard, PC side
  files.rs                  files from the phone into the shelf folder
  remote.rs                 Brim's settings for the phone, and checking its `set`
bench/live/fake-phone.ps1 a pwsh "phone" that pairs and sends notifications, for live tests
bench/live/phone-test.ps1 the same end to end with the real app on a phone over adb
```

**Same repo or a separate one?** The same repo for now.
- The protocol is changing, and both ends of every change land in one commit.
- `fake-phone.ps1` tests the Rust side against the same wire spec the Kotlin side implements.

Split it into its own repo (`mehdiacho/brim-companion`) when the app gets its own release
cadence, with CI signing and Play or F-Droid. At that point the protocol should be frozen as v1
and versioned in this doc.

## Building and testing (stage 1)

- **Brim side.**
  - `cargo test --release` covers the crypto, the QR encoder and the message handling.
  - `& .\bench\live\run.ps1 .\bench\live\fake-phone.ps1` (pwsh 7) runs the live test, 21 checks.
    It starts a test Brim on loopback with `BRIM_COMPANION_BIND=127.0.0.1` and
    `BRIM_COMPANION_TEST=<file>`, which opens the pairing window at start-up and writes the link
    to that file. It reads the on-screen QR back with zxing (`bench/live/qr-decode.js`), then pairs
    as a phone and checks the toast, the dismiss, `removed`, media, a refused second pairing, a
    refused wrong key, and resume (including after a restart).
- **App.** `gradlew assembleDebug testDebugUnitTest` with JDK 21 and the Android SDK. The APKs are
  `app-<abi>-debug.apk` and `app-universal-debug.apk` (#64).
  - Until junit is in the Gradle cache, `companion/android/jvm-checks/run.sh` runs CryptoTest and
    WireTest on the plain JVM. It uses the Kotlin compiler from the Gradle cache and a small JUnit
    stand-in. Run it with the sandbox off.
  - On 2026-10-27 it was built offline from the Gradle cache. The versions are pinned to what was
    cached: Compose BOM 2025.09.00, core-ktx 1.17.0, activity-compose 1.10.1, lifecycle 2.9.4.
    They can move up once downloads are fine.
  - AGP 9.2.1's aapt2 jar wasn't cached, so that build passed
    `-Pandroid.aapt2FromMavenOverride=<sdk>/build-tools/36.0.0/aapt2.exe` on the command line.
  - junit wasn't cached, so `CryptoTest` didn't run under Gradle. The same checks ran on the plain
    JVM against the compiled classes, and all of them passed. They include a handshake run from
    both ends.
- **On a phone.** `& .\bench\live\run.ps1 .\bench\live\phone-test.ps1` (pwsh 7) runs the app on a
  real phone over adb, 11 checks. The app has to be installed first.
  - A test Brim listens on loopback, and `adb reverse` carries the phone's own 127.0.0.1 to it, so
    the firewall never asks.
  - The script opens the `brim://pair` link in the app the way the camera would, grants
    notification access, posts a notification with `cmd notification post`, and closes the toast.
    Then it restarts Brim and waits for the phone to reconnect.
  - Afterwards it revokes the app's access and clears its data. The app stays installed.
  - Passed on 2026-10-27 on a Redmi Note 12 Pro (HyperOS), 11 of 11.
  - HyperOS quirks found on the way:
    - A listener granted while the app is stopped (a fresh install, or after `pm clear`) shows as
      enabled but is never bound. Granting it again while the app runs binds it.
    - HyperOS blocks `adb install` of a new package, so the APK was installed by hand.
    - `dumpsys notification` keeps removed notifications in its archive. Use
      `cmd notification list` to see live ones. There's no `cmd notification cancel`.

## Open questions

- The minimum Android version. The app targets API 29 (Android 10) for now. API 26 would be
  enough for adaptive icons, notification channels and `continueStroke`.
- Whether a Play listing is wanted at all, given the accessibility policy for stage 3.
- Forgetting one phone of several from the PC. Today the Settings window forgets them all, and
  "Forget this PC" on a phone doesn't tell Brim.
