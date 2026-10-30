# Brim on Android: the phone's own notch

Design notes for #57: a notch on the phone itself, around the camera cutout, with Brim's live
activities, and two-way sync with Brim on the PC. Written 2026-10-30 (session `0584cd7c`), before
any of it is built, and updated the same day with Mehdi's answers (`docs/DIRECTIONS.md`, #49).
The companion's pairing, wire format and stages 1–3 are in
`docs/notes/android-companion.md`; this note builds on them. Where the notes disagree, that note
wins for the wire, and this note for the phone's notch.

Every Android claim below links to the official docs it was checked against on 2026-10-30. Anything
not found in those docs is marked **unverified** and needs a check on a phone.

## Why, and what counts as done

Mehdi's direction (2026-10-29, `docs/DIRECTIONS.md`): Brim becomes a two-way system. The phone gets
its own notch with Windows' capabilities, and phone and PC sync both ways. The app is also the PC
notch's control centre (#56), and nobody needs adb, developer options or wireless debugging (#58).

- **Goals:**
  - an always-on pill around the camera cutout, on an unrooted phone, from the Play Store or an APK;
  - live activities in it: the phone's own (music, timers, calls) and the PC's (music, focus timer,
    calls, downloads, recordings);
  - a tap opens it into a panel with controls, the way hovering opens the PC notch;
  - the PC shows the phone's live activities too, beyond today's notifications, battery and music.
- **Non-goals for now:** the shelf as a drop target on the phone, lyrics, the mascot, add-ons,
  moving the notch along the edge. See "What maps to Android" below.
- **Anti-goals** (a failure even if it works):
  - anything that needs adb, root, developer options or a permission only adb can grant (#58);
  - a notch that costs noticeable battery, or keeps the phone awake;
  - a notch that gets in the way: one that covers status icons, steals taps from the status bar,
    or stays on top of a full-screen video;
  - text from notifications or calls leaving the phone unencrypted, or being logged.

## Three ways to draw it

### A. An app overlay (`SYSTEM_ALERT_WINDOW`) — recommended

The app adds a window of type `TYPE_APPLICATION_OVERLAY`, sized to the pill, at the top of the
screen around the cutout.

- **What the docs say:**
  - The window type is "displayed above all activity windows … but below critical system windows
    like the status bar or IME", and "the system may change the position, size, or visibility of
    these windows at anytime" ([`TYPE_APPLICATION_OVERLAY`][lp-overlay]).
  - It needs `SYSTEM_ALERT_WINDOW`. On API 23+ "the app user must explicitly grant this permission
    … through a permission management screen", reached with
    `Settings.ACTION_MANAGE_OVERLAY_PERMISSION` and checked with `Settings.canDrawOverlays()`. The
    docs also say "very few apps should use this permission" ([`SYSTEM_ALERT_WINDOW`][perm-saw]).
  - A process with such a window gets its importance raised "to reduce the chance of the
    low-memory-killer killing" it ([`TYPE_APPLICATION_OVERLAY`][lp-overlay]).
  - To reach into the cutout the window uses `LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS` (API 30): "the
    window extends under cutouts on the all edges of the display in both portrait and landscape,
    regardless of whether the window is hiding the system bars" ([cutout mode][lp-cutout-always]).
  - A service can host the window: `WINDOW_SERVICE` "must only be obtained from a visual context
    such as Activity or a Context created with `createWindowContext(int, Bundle)`" (API 30)
    ([`Context.getSystemService`][ctx-sysservice], [`createWindowContext`][ctx-windowctx]). So the
    notch can live in the existing `NotificationListenerService`, which Android already keeps
    running, with no foreground service of its own.
- **Touch.** Since Android 12, touches that pass *through* a `TYPE_APPLICATION_OVERLAY` with
  `FLAG_NOT_TOUCHABLE` to another app are blocked, and these windows "aren't trusted"
  ([untrusted touch events][a12-touch]). The notch avoids the problem by never passing touches
  through: its window is exactly the pill (or the open panel) and takes its own taps. Everything
  outside the window goes to whatever is underneath as usual.
- **The catch: it sits under the status bar.** The status bar is above the overlay, so the resting
  pill shows *behind* the status icons and the status bar takes taps in its own strip.
  **Unverified, needs a phone:** whether a tap on a pill that sits entirely inside the status bar's
  height reaches the pill or opens the shade. The design assumes the shade wins, and so:
  - the resting pill is a thin, black ring around the punch-hole, drawn to merge with it, inside
    the status bar's height; it shows state (colour, a tiny progress arc, an icon beside the hole)
    but isn't the tap target;
  - while something is live, the pill grows *down*, past the status bar's bottom edge, and that
    lower lip is the tap target; a tap opens the panel; a swipe down on it does the same;
  - the open panel is an ordinary touchable overlay below the status bar.
- **Apps can hide it.** An app with `HIDE_OVERLAY_WINDOWS` can call `setHideOverlayWindows(true)`
  (API 31) to "prevent non-system overlay windows from being drawn on top of" its window
  ([`Window.setHideOverlayWindows`][win-hide], [`HIDE_OVERLAY_WINDOWS`][perm-hide]). Banking and
  password apps do this, so the notch disappears over them. That's fine: it should.
- **Play policy.** No declaration form: `SYSTEM_ALERT_WINDOW` isn't on Play's list of permissions
  that need one, and the policy only asks apps to "direct users to the system settings page for
  approval of special permissions (for example, `SYSTEM_ALERT_WINDOW`)"
  ([Play: permissions and APIs][play-perms]). The usual rules still apply: the overlay must do
  what the listing says and nothing deceptive.
- **Without Play.** Overlay permission isn't one of the "restricted settings" that Android 13+
  greys out for sideloaded apps (Google lists accessibility as the example,
  [restricted settings][restricted]), so a sideloaded APK gets the same one-switch path.
  **Unverified:** whether any OEM adds overlay to its own restricted list.

### B. An accessibility-service overlay — an opt-in mode, outside Play

An `AccessibilityService` can add a `TYPE_ACCESSIBILITY_OVERLAY` window, or since API 34 attach a
`SurfaceControl` with `attachAccessibilityOverlayToDisplay`, for "general service UI"
([AccessibilityService: drawing accessibility overlays][asi-overlay],
[`attachAccessibilityOverlayToDisplay`][asi-attach]).

- **Better:** accessibility windows are trusted, so touches work the way they do for any app
  ([untrusted touch events][a12-touch]). Such overlays are commonly drawn above the status bar,
  which would let the resting pill take taps. **Unverified:** the reference describes them as
  drawn "on top of existing screen contents" but says nothing about z-order against the status bar
  ([AccessibilityService][asi-overlay]). Check on each phone in the matrix.
- **Worse:**
  - **Play policy.** Only apps whose primary purpose is helping people with disabilities may
    declare themselves accessibility tools; "launchers" and "assistants" are named as not
    qualifying. Any other app needs the non-tool declaration: an in-app "prominent disclosure"
    shown during normal use, with affirmative consent, separate from other disclosures, plus a
    video of the disclosure and the feature ([Play: AccessibilityService API][play-a11y]). A notch
    is cosmetic, so a reviewer may well refuse it, and "deceptive or undeclared uses may lead to app
    suspension or developer account termination". That risk lands on Mehdi's developer account.
  - **Sideloaded installs.** Accessibility is the example Google gives of a restricted setting:
    the switch stays grey until the user taps **⋮ → Allow restricted settings** on the app's info
    page ([restricted settings][restricted]). It's an ordinary Settings step (#58 allows it), but a
    scary one.
  - **It reads the screen.** The service can introspect the windows a user can touch. Even if Brim
    never uses that, the permission prompt says so, and users are right to be wary.
  - **Battery.** "Using `typeAllMask` can be resource intensive because it forces the system to
    notify your application of every accessibility event" ([accessibility service][a11y-guide]).
    The notch would ask for no event types at all.
- **Mehdi's answer (2026-10-30): build it, as an opt-in mode outside Play.** The plan for it:
  - **Two builds** from one source, as Gradle product flavours: `direct` (the APK on
    `brim-android`'s releases) declares the accessibility service; `play` (if a listing ever
    happens) doesn't declare it at all, so the Play build never carries it and needs no
    accessibility declaration. My call: flavours rather than a runtime switch, because Play reviews
    what the manifest declares, not what's switched on.
  - **One service, `BrimAccessibility`**, shared later with stage 3's remote control
    (`docs/notes/android-companion.md`). For the notch it asks for no event types, so it costs no
    more than approach A. It adds its overlay with `TYPE_ACCESSIBILITY_OVERLAY` from the service's
    own context, or `attachAccessibilityOverlayToDisplay` on API 34+.
  - **Off by default.** The notch's settings have an "Above the status bar" switch. Turning it on
    shows Brim's own disclosure screen first (what the service can see, that Brim reads nothing,
    a clear Agree / Not now), then walks through Android's Accessibility page, and on a sideloaded
    install the **Allow restricted settings** step before it. Play's disclosure rules don't bind a
    build outside Play, but they're the right bar anyway ([Play: AccessibilityService
    API][play-a11y]).
  - **What changes when it's on:** the resting pill can sit above the status bar and take taps
    itself, so the live pill doesn't need to grow below the status bar to be tapped.
  - Turning the service off, or Android turning it off (it does after a crash or an update on some
    phones, **unverified**), falls back to approach A without a gap.

### C. Notifications and Live Updates — the fallback

No overlay at all. Brim's live activities become ongoing notifications, and on new enough phones,
Live Updates: promoted notifications that show "as a chip in the status bar", at the top of the
shade and on the lock screen ([Live Updates][live]).

- **Requirements** ([Live Updates][live]): `POST_PROMOTED_NOTIFICATIONS` (added in API 36.1,
  protection level `normal|appops` ([`POST_PROMOTED_NOTIFICATIONS`][perm-promoted])) on top of
  `POST_NOTIFICATIONS` (a runtime prompt since Android 13, [notification permission][notif-perm]);
  `setRequestPromotedOngoing(true)`, `setOngoing(true)`, a title, no custom `RemoteViews`, not
  colourised. The chip's text comes from `setShortCriticalText` or a chronometer; it shows in full
  only under 7 characters.
- **Allowed uses are narrow:** "ongoing, user-initiated, and time-sensitive" activities with "a
  distinct start and end": calls, navigation, workouts, deliveries the user started. Not allowed:
  "chat messages, alerts", "quick access to app features", "ambient information or activities
  triggered by other parties" ([Live Updates][live]). So a PC call, a timer the user started, or a
  recording fit; notifications and "now playing" don't (media already has its own MediaStyle
  notification).
- **Where it fits:** a phone whose user said no to the overlay, phones the overlay misbehaves on,
  and the lock screen, where an overlay doesn't show. It's also the only place where the PC's live
  activities can reach the phone without any special permission.
- **HyperOS and One UI** have their own island-like surfaces for notifications. **Unverified:**
  whether either has a public API. The design doesn't depend on them.

### The choice

**A by default, B as an opt-in mode in the build outside Play, and C as the fallback and for the
lock screen** (Mehdi, 2026-10-30). A gets an always-on pill from one ordinary Settings switch, with
no Play declaration and no access to the screen's content. Its one weakness, sitting under the
status bar, is designed around: the resting ring shows state, and the live pill's lower lip takes
the taps. B lifts the notch above the status bar for people who choose it, and never ships in a
Play build. C covers the people who say no to the overlay, and carries the PC's live activities to
the lock screen.

## Placement and size

- **Where the hole is.** `Display.getCutout()` (API 29, matching `minSdk 29`) gives the
  `DisplayCutout` ([`Display.getCutout`][disp-cutout]):
  - `getBoundingRectTop()` (API 29): the hole's bounding box on the top edge;
  - `getCutoutPath()` (API 31): its exact outline, for the ring to follow a round hole or a pill;
  - `getSafeInsetTop()` (API 28): how far content must stay below it
    ([`DisplayCutout`][dc-ref]).

  The overlay's own `WindowInsets` (with cutout mode `ALWAYS`) say the same, and that's what the
  view listens to, so a rotation or a fold redraws it. The docs warn not to hard-code the status
  bar's height; read it from the insets instead ([display cutouts][cutout-guide]).
- **Size.**
  - **Resting:** the hole's box plus a 3 dp ring, centred on it. Black, so on an OLED it merges
    with the hole and draws nothing new.
  - **Live:** the pill widens to the hole plus room for an icon on the left and a short text or
    progress on the right (up to 40 % of the screen's width), and grows down to the status bar's
    height plus 8 dp, so its lip clears the status bar.
  - **Open:** a panel of up to 92 % of the width, 16 dp below the status bar, rounded the same as
    the PC's Round preset.
  - All three move on springs, like the PC (`docs/HANDOFF.md`'s rule). My call: hand-rolled, the
    same maths as `src/spring.rs`, so there's no new library; `androidx.dynamicanimation` would be
    one, and needs Mehdi's OK.
- **No cutout** (`getCutout()` returns null, or only waterfall insets): a small pill centred at the
  top, inside the status bar.
- **A corner hole, or two holes:** the ring hugs the hole that's there, and the live pill grows
  towards the screen's centre. Two holes (some Samsungs) count as one box.
- **Landscape:** the cutout moves to a long edge. Stage 1 hides the notch in landscape. Following
  the hole sideways is a later choice.
- **Full screen:** when the status bar hides (video, games), the notch hides too and comes back with
  it. **Unverified:** whether an overlay window sees the status bar's visibility in its insets on
  every OEM. If not, the fallback is to hide while the top app is in immersive mode, read from the
  same insets, or a "hide in landscape" rule.
- **Screen off, lock screen:** the notch removes its view while the screen is off, so it costs
  nothing then, and keeps it hidden on the lock screen (approach C covers that).
  **Unverified:** whether an app overlay would otherwise show over the lock screen on each OEM.

### Test matrix

The phones to try each stage on, with what's known and what to check. Mehdi's phone is the Redmi.

| | Xiaomi / Redmi (HyperOS) | Samsung (One UI) | Pixel (stock) |
|---|---|---|---|
| Phone | Redmi Note 12 Pro (Mehdi's), HyperOS | a Galaxy S or A with a punch-hole, One UI 6+ | a Pixel 7 or later, Android 15 and 16 |
| Hole | centred punch-hole | centred punch-hole; some models a wider pill | centred punch-hole |
| Overlay switch | "Display over other apps", plus a separate MIUI/HyperOS "Display pop-up windows while running in the background" (**unverified**, check) | "Appear on top" | "Display over other apps" |
| Background limits | HyperOS kills background apps hard; "Autostart" and battery saver "No restrictions" may be needed (**unverified**). The listener-not-bound quirk from stage 1 applies. | "Put unused apps to sleep" and "Sleeping apps" (**unverified** per model) | standard; App Standby buckets only |
| Restricted settings (sideloaded) | as Android; plus HyperOS blocking `adb install` of new packages (seen in stage 1, tests only) | Samsung may hide **Allow restricted settings** on some models (reported, **unverified**) | as documented |
| Live Updates | **unverified** whether HyperOS shows the chip | **unverified** whether One UI shows the chip | on Android 16 (API 36.1+) |
| Check | pill position, tap on the lip vs the shade, survives a night, battery over 24 h, full-screen video hides it | same, plus two-hole models and the Edge panel | same, plus the Live Update chip, and Android 15's edge-to-edge default |

The emulator (API 36, with a "punch hole" or "double cutout" display) is for development only;
every stage needs the Redmi before it's called done.

## Battery

| Approach | What costs power | Expected |
|---|---|---|
| A overlay | one more window for the compositor to blend; redraws only when the pill changes; no wakelocks, no polling | negligible at rest; a few frames per change |
| B accessibility | as A, plus every accessibility event the service subscribes to | as A if it subscribes to none |
| C notifications | a notification update per change | negligible |

The rules that keep it there (my calls):
- **No foreground service, no wakelock, no timer at rest.** The notch lives in the
  `NotificationListenerService`, which the companion already runs. Android 15+ restricts starting
  a foreground service from the background unless the app "currently [has] a visible overlay
  window" ([background start restrictions][fgs-bg]), so nothing should depend on one.
- **Redraw on change only.** A timer's countdown redraws at most once a second while the pill shows
  seconds, and once a minute otherwise. Springs run only while moving, through `Choreographer`.
  A music "equaliser" animation runs only while the pill is visible and the screen is on.
- **Screen off:** remove the view. **Low battery saver:** no ambient animation.
- **Measure it.** The tests record `dumpsys batterystats` for the app over a night with the notch on
  and off (adb in tests only, #58). The target is under 1 % of the battery a day attributable to
  Brim, notch included.

## The first live activities

In order. Each comes from what the companion already reads, or from Brim over the link.

1. **Music (phone).** The active `MediaSession`, which stage 1 already reads through the listener.
   - Pill: the app's icon and a small level meter.
   - Panel: title, artist, art, scrubber, play/pause/next/prev.
2. **Music (PC).** Brim's now-playing, sent over the link. The same pill with a small "PC" badge;
   the controls go back to Brim. If both play, the phone's own wins the pill, and the panel shows
   both.
3. **Timers.** Two sources:
   - **Brim's own timer and the PC's focus timer**, synced both ways: starting one on either side
     shows it on both.
   - **Other apps' timers and stopwatches**, read from their ongoing notifications. The companion
     already sees them but skips ongoing ones. One that sets a chronometer
     (`EXTRA_SHOW_CHRONOMETER`, `EXTRA_CHRONOMETER_COUNT_DOWN`, API 24) or `CATEGORY_STOPWATCH`
     (API 31) becomes a timer activity ([`Notification`][notif-ref]). No new permission. Mehdi
     OK'd reading other apps' timers and calls this way (2026-10-30).
4. **Calls.** A notification of `CATEGORY_CALL` (or `Notification.CallStyle`) becomes a call
   activity with the caller and the duration; answer and hang up fire the notification's own
   actions. No phone or call-log permission. A call on the PC (Brim's consent-store reading) shows
   on the phone as "On a call on the PC".
5. **Notifications.** Android already shows its own heads-up banner, and Brim can't stop it, so the
   phone's notch only pulses and shows the app's icon by the hole for a moment. Notifications from
   the **PC** (Windows toasts that Brim mirrors) are new to the phone, and those get the full
   banner in the notch, with dismiss, open on the PC and reply (Mehdi: yes, 2026-10-30). See the
   `notif` cap below.
6. **PC activities.** Downloads (progress), recordings (#67: time, pause, stop), and the PC's battery
   on a laptop. Downloads and recordings also fit as Live Updates (approach C).

## Two-way sync: the protocol

Today's wire (`docs/notes/android-companion.md`, "Messages") is mostly one way: the phone sends
notifications, battery and music, and Brim sends commands back. Stage 2 (on
`claude/android-stage2-270dff`, unmerged) adds the rules that make two-way growth safe:

- the handshake stays at `v: 1`;
- `hello` and `welcome` each carry `v` (the message protocol, 2 for stage 2) and `caps`;
- nobody sends a message the other side didn't list; both sides ignore an unknown `t`;
- "a later stage adds caps, not versions, wherever it can. `v` moves only if an existing message
  changes meaning."

The control-centre branch (`claude/android-control-centre`, #56) follows them with a `settings`
cap (`settings_get`, `settings`, `set`). The notch does the same: **no new version, two new caps.**

### New caps

| Cap | Who lists it | Means |
|---|---|---|
| `act` | both | "Send me your live activities, and take commands for mine." |
| `notif` | phone | "Send me the PC's notifications" (Mehdi: yes, 2026-10-30) |

Phone settings for the notch ride on #56's `settings` cap in the other direction later (the phone
as the source of rows), so they need no cap here.

### The PC's notifications on the phone

The `notif` cap turns stage 1's notification messages round, so nothing new is invented. Only to a
phone that lists `notif`, and only while the PC's Settings say to send them (a switch, on by
default once paired):

- **Brim → phone:** `notif` and `removed`, with the same fields as the phone sends. `key` is
  Brim's own toast id as a string; `pkg` is the Windows app's AUMID; `reply` is the index of the
  toast's reply box, or -1.
- **Phone → Brim:** `dismiss`, `open` (activate the toast on the PC) and `action` (`key`, `i`,
  `text` for a reply), the same as Brim sends the phone today.
- Brim never sends a phone's own notification back to it (no echo), and holds them while Windows'
  Do Not Disturb is on, the same as its own banners.
- The phone shows them in the notch only, never as Android notifications, so they don't land in
  the phone's shade twice over. **Mine to settle in N3:** whether a missed one should wait in the
  notch's panel until the phone is next unlocked.

### New messages (both directions, symmetric)

| `t` | Fields | Meaning |
|---|---|---|
| `act` | `id` (string, unique per sender), `kind`, `title`, `sub`, `icon` (base64 PNG, 48 px, optional), `state` (`run`, `pause`), plus the kind's fields | add or replace one live activity |
| `act_end` | `id` | it's over |
| `act_cmd` | `id`, `c` (one of the kind's commands) | do this to *your* activity `id` |
| `act_sync` | `ids` | the full list the sender has now; anything else from that sender is stale (sent after `welcome` and on reconnect) |

Kinds, with their extra fields and commands:

| `kind` | Fields | `c` |
|---|---|---|
| `media` | `artist`, `album`, `playing`, `pos`, `dur` (s) | `toggle`, `next`, `prev`, `seek` (`pos`) |
| `timer` | `left` (ms at send time), `total` (ms), `focus` (bool: the PC's focus timer) | `pause`, `resume`, `stop`, `add` (`ms`) |
| `stopwatch` | `run` (ms at send time) | `pause`, `resume`, `stop` |
| `call` | `who` (private), `run` (ms) | `hang_up`, `mute` |
| `download` | `pct` (0–100, or -1), `rate` (bytes/s, optional) | `open`, `cancel` |
| `record` | `run` (ms), `paused` | `pause`, `resume`, `stop` (#67) |

Rules, added to stage 2's:

- **Times are durations, not clock times.** `left` and `run` are measured when the message is sent;
  the receiver anchors them on its own monotonic clock when it arrives. Phone and PC clocks never
  have to agree, and LAN latency is a few ms.
- **No echo.** An activity belongs to its sender. The receiver shows it and sends commands back,
  and never re-sends it as its own. That's what stops a loop when both sides mirror everything.
- **Updates are coalesced.** At most one `act` per `id` a second (downloads, timers), except for a
  change of `state` or `playing`, which goes at once.
- **Unknown kinds and commands are ignored**, so a new kind is never a new version: an older
  receiver just doesn't show it.
- **Phone music:** a phone that lists `act` and talks to a Brim that lists `act` still sends music
  as stage 1's `media`, and Brim still answers with `media_cmd`. Only the PC's music uses `act`.
  That keeps the stage-1 path, which is live-tested, unchanged. (My call: the alternative, moving
  phone music onto `act`, is tidier but changes a working path for no user-visible gain.)
- **Privacy:** `who` and notification text follow the companion's rules: encrypted on the wire,
  kept in memory, never logged on either side.
- **Several phones (#66):** Brim sends its activities to every connected phone. Of the phones'
  activities, the primary phone's win the PC's pill; the rest show in the panel.

These tables move into the shared protocol spec when the repository splits (see
`docs/notes/android-repo.md`), and both sides test against the same examples.

## What maps to Android

| Windows feature | On the phone | Notes |
|---|---|---|
| Resting notch, shapes (Pill, Half-sun), width, corners | **Partly** | The phone's shape is the hole's. Width and corner choices map; Half-sun doesn't. |
| Live activities: music, focus timer, calls, recordings, downloads | **Yes** | The first activities above. |
| More than one at once (Split, Stacked, Rotate) | **Yes, later** | Stacked fits a phone best; one choice to start. |
| Notifications as banners, bubble styles, notifications page | **No, for the phone's own**; **yes for the PC's** | Android's own heads-up already does it, and can't be replaced without being a launcher or a system app. |
| Do Not Disturb holding | **No** | Android's DND is the user's, and Brim doesn't touch it (#58, `docs/DIRECTIONS.md`). |
| Quick replies | **Yes** | Already Android's own: RemoteInput. |
| Volume and brightness pop-ups | **No** | Android draws its own; replacing them needs accessibility tricks. |
| Battery, charger | **Yes** | The PC's battery, on the phone; the phone's, on the PC (stage 1). |
| Bluetooth connect pop-up | **Later** | Needs `BLUETOOTH_CONNECT`, a runtime prompt. |
| Lyrics (LRCLIB) | **Later** | Possible: same source, more network. Not first. |
| Shelf | **Partly** | The share sheet already sends files to the PC's shelf (stage 2). Dropping onto the phone's notch isn't realistic: other apps' drags rarely leave their own window. |
| To-do, water reminder | **Later** | Synced from the PC as data, if wanted. |
| Studio modules (GPU, mic, media, battery, clipboard, dock) | **Partly** | The PC's GPU and mic can show on the phone as data; the phone's clipboard can't be read in the background (stage 2). |
| Mascot | **Later** | Cosmetic; costs frames. |
| Hover to open, open on click | **Tap** | No hover on a touch screen. |
| Hold Ctrl to see through, step aside for window buttons | **No** | Replaced by hiding in full screen. |
| Ctrl+Alt+B hides Brim | **Quick-settings tile** | "Notch" on or off. |
| Position anywhere along an edge | **No** | The notch is where the hole is. |
| Add-ons (signed programs) | **No** | An Android app shouldn't run downloaded code. |
| Settings window (#55) | **The control centre** (#56) | Gains a "Phone notch" section. |

## Staged plan

Each stage is its own issue, labelled `android`, in the Brim Dev backlog. Each needs the
Redmi before it's done.

1. **N1 (#77): Notch overlay spike.** Overlay permission flow, a ring around the hole from
   `DisplayCutout`, hosted in the listener's process. Answers the unverified points: taps on the
   lip vs the shade, full screen, HyperOS's pop-up permission, a night's battery, and (cheaply,
   with a throwaway service) whether an accessibility overlay sits above the status bar on the
   Redmi. Throwaway if it shows A doesn't work.
2. **N2 (#78): The notch with the phone's own activities.** Music, timers and stopwatches, calls from
   notifications; the open panel with controls; springs; hides in full screen and landscape; a
   quick-settings tile; battery measured.
3. **N3 (#79): Two-way activities.** The `act` cap and messages on both sides, the shared examples, the
   PC's music, focus timer, downloads and recordings on the phone; the phone's timers and calls on
   the PC; the `notif` cap, so the PC's notifications show as banners in the phone's notch. Needs
   stage 2 merged.
4. **N4 (#80): The fallback.** Live Updates and ongoing notifications when the overlay is off, and on the
   lock screen; the PC's call, timer and recording as Live Updates, on the lock screen too.
5. **N5 (#81): Notch settings in the control centre.** The phone's own notch section in #56's control
   centre (on or off, size, which activities show, PC notifications), and the same switches in
   the PC's Settings app for the phone.
6. **N6 (#86): Above the status bar.** The opt-in accessibility mode (approach B) in the `direct`
   build only: product flavours, the shared `BrimAccessibility` service, the disclosure and the
   guided Settings steps, and the fallback to A. Needs N2.
7. **Later, outside this plan:** lyrics, the mascot, several activities at once, landscape.

## Mehdi's answers

Asked in #49; answered 2026-10-30 (`docs/DIRECTIONS.md`).

1. **The status bar:** the normal overlay, **plus** an opt-in mode above the status bar through the
   accessibility service, in the build outside Play only (approach B, N6).
2. **PC notifications on the phone:** yes, as banners in the notch (the `notif` cap, N3).
3. **Other apps' timers and calls,** read from their notifications: yes (N2).
4. **The PC's live activities on the lock screen** as Live Updates: yes (N4).
5. **Test phones:** still open. Until there's a Samsung or a Pixel, the matrix is the Redmi plus
   emulators, and the Samsung and Pixel columns stay unverified.

[lp-overlay]: https://developer.android.com/reference/android/view/WindowManager.LayoutParams#TYPE_APPLICATION_OVERLAY
[lp-cutout-always]: https://developer.android.com/reference/android/view/WindowManager.LayoutParams#LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
[perm-saw]: https://developer.android.com/reference/android/Manifest.permission#SYSTEM_ALERT_WINDOW
[perm-hide]: https://developer.android.com/reference/android/Manifest.permission#HIDE_OVERLAY_WINDOWS
[perm-promoted]: https://developer.android.com/reference/android/Manifest.permission#POST_PROMOTED_NOTIFICATIONS
[ctx-sysservice]: https://developer.android.com/reference/android/content/Context#getSystemService(java.lang.String)
[ctx-windowctx]: https://developer.android.com/reference/android/content/Context#createWindowContext(int,%20android.os.Bundle)
[win-hide]: https://developer.android.com/reference/android/view/Window#setHideOverlayWindows(boolean)
[a12-touch]: https://developer.android.com/about/versions/12/behavior-changes-all#untrusted-touch-events
[asi-overlay]: https://developer.android.com/reference/android/accessibilityservice/AccessibilityService
[asi-attach]: https://developer.android.com/reference/android/accessibilityservice/AccessibilityService#attachAccessibilityOverlayToDisplay(int,%20android.view.SurfaceControl)
[a11y-guide]: https://developer.android.com/guide/topics/ui/accessibility/service
[play-a11y]: https://support.google.com/googleplay/android-developer/answer/10964491
[play-perms]: https://support.google.com/googleplay/android-developer/answer/9888170
[restricted]: https://support.google.com/android/answer/12623953
[live]: https://developer.android.com/develop/ui/views/notifications/live-update
[notif-perm]: https://developer.android.com/develop/ui/views/notifications/notification-permission
[notif-ref]: https://developer.android.com/reference/android/app/Notification
[disp-cutout]: https://developer.android.com/reference/android/view/Display#getCutout()
[dc-ref]: https://developer.android.com/reference/android/view/DisplayCutout
[cutout-guide]: https://developer.android.com/develop/ui/views/layout/display-cutout
[fgs-bg]: https://developer.android.com/develop/background-work/services/fgs/restrictions-bg-start
