# What Mehdi has asked for

Mehdi's directions for Brim, in his words where possible: things he said in one chat that every
session, agent and account must follow afterwards. Many sessions run in the cloud and can't see his
PC, the work log on `X:` or other chats, so **this file and the GitHub issues are the shared memory.**

- **Order:** newest first. Each entry is dated and names the session that heard it.
- **Append only:** if a direction changes, add a new entry that says so; don't rewrite an old one.
- **Adding to it:** when Mehdi tells you something that should outlive your session (a decision, a
  preference, a "from now on"), add an entry here in the same commit as your work, or with a small
  commit of its own on `phase3`. One-off task details belong in the issue instead.
- **Questions waiting on him** are in #49.

## Standing rules (as of 2026-10-30)

These hold until an entry below changes them.

- **Issues are the roadmap.** Work comes from the open issues on `mehdiacho/brim-src` and the
  Brim Dev project (number 4). Claim an issue before you start, and release it when you stop
  (`docs/CLAIMS.md`).
- **Commits:**
  - Author `mehdiacho <mehdiacho@gmail.com>`.
  - No AI attribution anywhere: no `Co-Authored-By`, no "Generated with", none in PRs or release
    notes.
- **Never copy Nusa's code or art.** Its teardown is a spec only.
- **Secrets never go in a repo, issue, comment or log.**
  - The signing key lives only on Mehdi's PC (`~\.secrets\brim-signing.pfx`).
  - Say where a secret lives, never its value.
- **Ask Mehdi first:**
  - before downloads and new crates or packages;
  - before outbound email;
  - before anything that changes his accounts or settings.
- **Releases:**
  - Frequent releases are authorised once a feature is merged and checked live.
  - The PC release script is `packaging\ship.ps1`.
  - The coordinator session (`ba220b5d`) merges into `phase3` and ships.
- **Live tests run on Mehdi's PC only, one at a time**, through the `X:\Projects\brim-tests` queue
  and the tester session.
  - Builders queue a request; they never start, kill or poke a running Brim.
  - A cloud session (or one on another Claude account) can't reach the PC directly. It asks the
    **PC gateway** instead: a GitHub issue labelled `pc-request`, usually filed with `tools/pc.sh`.
    The gateway can do a Windows build and `cargo test`, run a live test in the NAS VM or on the
    PC, or hand any other PC-side task to a Claude agent there. See `docs/PC-GATEWAY.md`.
- **Mehdi's own setup is off limits in tests:**
  - his Do Not Disturb and other apps' notification settings;
  - the registry autostart value;
  - his foreground window: post input only to `BrimWindow`.
  - Restore `settings.txt` after every test. His real `toast_style` is `below`.

## Entries

### 2026-10-31 · `ba220b5d` (coordinator, desktop): Android stage 2 merged

- **Mehdi said "Yes, merge #40".** Merged `claude/android-pairing-a6471b` into phase3 (042c765).
  It carries:
  - stage 2 (#40): replies, the shared clipboard, files to the shelf;
  - the control centre (#56);
  - pairing by scan, and several phones with one primary (#64, #66).
- **Not merged:** `claude/android-split` and `claude/protocol-spec` (moving the app to
  brim-android, #82-#85). They wait for their gateway tests (#106, #107).
- The phone's shared clipboard and the clipboard module now share one counted clipboard listener
  (`util::clipboard_listen`). Any new clipboard listener on the notch window must go through it.

### 2026-10-31 · `ba220b5d` (coordinator, desktop): a gateway to the PC

- **Mehdi asked for a path from the cloud sessions to the PC.** Some sessions run in the cloud,
  some on a different Claude account, so they can't message the local sessions or run anything on
  his PC. They need someone on the PC to run things and to test.
- **Built that day:** the PC gateway (`docs/PC-GATEWAY.md`, `tools/pc-gateway/`, `tools/pc.sh`).
  - Requests are GitHub issues labelled `pc-request`, since GitHub is the one place every session
    can reach.
  - A scheduled task on the PC picks them up, runs them one at a time, and answers on the issue.
    Screenshots go to the `pc-results` branch.
  - Live tests run in the NAS Windows VM by default. They run on the PC itself only while Mehdi is
    away from it.
- **When a live test needs his phone, music or a clear desktop, the gateway doesn't run it.** It
  labels the request `pc-needs-mehdi`, and he sees it there.
- **This replaces `docs/TEST-REQUESTS.md`,** the stopgap from `cloud-0184v1uV` below. Its open
  requests were moved into gateway issues.

### 2026-10-31 · `cloud-0184v1uV` (Claude Code, cloud)

- **Cloud sessions' test requests go in `docs/TEST-REQUESTS.md`** for now. Mehdi is having the PC's
  main session set up a relay so cloud sessions can hand commands to the tester session directly;
  he'll say how it works once it's built. Until then, a cloud session lists what needs running on the
  PC there (branch, commands, what passing looks like, which issue to report on) and on the issue.

### 2026-10-30 · `ba220b5d` (coordinator, desktop): Android answers

- **QR scanner (#64):** CameraX plus bundled ML Kit barcode scanning, with no Play services. He OK'd the download.
- **The phone's notch (#57):** the normal overlay ("display over other apps"), plus an opt-in mode that sits above the status bar through the accessibility service. That mode can't go on Google Play, so it's for the build installed outside the store.
- **The phone's notch shows** all three of these:
  - the PC's notifications as banners;
  - other apps' timers and calls, read from their notifications;
  - the PC's live activities on the lock screen as Live Updates.
- **Repository (#65):** `mehdiacho/brim-android`, private. Created 2026-10-30, empty until the split.
- **Android releases** go on brim-android's own releases page, never on `mehdiacho/brim`, so the PC update feed stays safe.
- **Testing:** Mehdi is using his PC, so live testing should move to something light on the NAS where possible.

### 2026-10-30 · `ba220b5d` (coordinator, desktop)

Mehdi asked for the following.

- **Feedback goes to GitHub, not email.**
  - The feedback box should let people say more: what kind of feedback it is, and screenshots.
  - Each message becomes an issue on `mehdiacho/brim-src` with the `feedback` label, in the
    project's own **Feedback** column.
  - Done the same day: the Worker in `feedback/` files them, and screenshots go to the
    `feedback-assets` branch. Triage a feedback issue by labelling it, then moving it to Backlog or
    closing it.
- **Claims:** several sessions, agents and accounts may work at once, so an issue is claimed before
  work starts and released when work stops.
  - Released means one of two things:
    - resolved: the work is done;
    - partly done: say what was done, flag what's left, and give up the claim.
  - See `docs/CLAIMS.md`.
- **Context lives on GitHub**, because cloud sessions don't have his PC or these chats. Hence this
  file. Behave by it.
- **Go heavy on the Android app.** The Android issues come first: #40, #56, #57, #58, #64, #65,
  #66, #67.

### 2026-10-29 · `ba220b5d` (coordinator, desktop)

- **Two-way Brim.**
  - The Android app should eventually have its own notch, with the same capabilities as Windows,
    plus cross-sync (#57).
  - It's also the PC notch's control centre (#56): the user can do the following from the phone.
    - Change the notch.
    - Change the sync settings.
    - Turn permissions on and off (notifications, screen mirroring, and so on); turning one on
      raises Android's own prompt.
  - Later, the same controls cover the phone's own notch.
- **No adb, developer options or wireless debugging for users** (#58). A non-technical person
  installs Brim, follows a few simple steps to pair, and everything works. adb is for our tests only.
  Bundling adb was rejected, because it would still need debugging turned on.
- **A dedicated Settings app replaced the long tray menu.** It shipped in 0.6.0 (#55).
- **Studio modules win over the mascot** on the resting bar while any module is on (#32). The
  half-sun shape keeps its mascot.
- He wanted the Android work to keep going while he was away. Stage 2 (#40) stays unmerged until he
  says so.
- 0.6.0 released at his word, before the regression run finished.

### 2026-10-28 · `ba220b5d` (coordinator, desktop)

- **The GitHub issues are the roadmap.**
  - Split the work across builder sessions.
  - Have **one** live-tester session that the builders queue tests with; the builders only build.
- **Use the skills installed under `X:\ai.tools`** where they help: superpowers, mattpocock, the
  design packs, and others.
- **Perf benchmark: "later".** Don't minimise his windows to clear the desktop for a test; wait
  until he clears it.

### 2026-10-24 and earlier (from `docs/HANDOFF.md`)

- **Releases:** frequent releases are wanted. Cut one after a feature is merged and checked live.
- **Do Not Disturb** is his; he left it off.
