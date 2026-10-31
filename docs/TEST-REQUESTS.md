# Test requests from cloud sessions

> **Closed for new requests (2026-10-31, `ba220b5d`).** File PC work as a gateway issue with
> `tools/pc.sh` instead (`docs/PC-GATEWAY.md`). The items below were filed as gateway requests:
> 1 → #106, 2 → #107, 3 → #108 (waits for Mehdi's phone), 4 → #109 (needs the release keystore, by
> hand), 5 → #110 (waits for Mehdi's phone), 6 → #111 (the Settings check in the VM is still by
> hand), 7 → #112 and #113. Results are posted on those issues and on the issue each item reports to.

Cloud sessions can't run anything on Mehdi's PC, so they list here what needs running there. The
tester session (or the relay the coordinator is setting up, 2026-10-31) picks these up, runs them
through the `X:\Projects\brim-tests` queue, and reports on the named issue. When a request is done,
move it to **Done** with the date, the result and a link to the report.

Each request says: the branch and commit, the exact commands, what passing looks like, and where to
report. Commands are run from a checkout of that branch, never from Mehdi's working copy.

## Open

### 1. Rust protocol tests (#82, #83)

- **Branch:** `brim-src` `claude/android-split` (or `claude/protocol-spec`, 7aa6828).
- **Run:** `cargo test --release companion::` (or the whole `cargo test --release`).
- **Passes when:** `crypto::tests::handshake_matches_the_protocol_vectors` and
  `wire::tests::chunk_matches_the_protocol_vector` pass. They run Brim's real CNG handshake against
  `protocol/vectors/handshake.json` and `chunk.bin`, which the app's tests already pass against in
  `brim-android`'s CI. They compile for Windows; they've never run.
- **Report on:** #82.

### 2. The fake phone against the spec's examples (#82)

- **Branch:** `brim-src` `claude/android-split`.
- **Run:** `& .\bench\live\run.ps1 .\bench\live\fake-phone.ps1` (pwsh 7), with a release build of that
  branch.
- **Passes when:** every check passes, including the new one, "every example phone message (…) is taken
  and the link stays up". It sends the phone-side examples in `protocol/vectors/messages.jsonl`
  (`notif`, `removed`, `battery`, two `media`, `ping`, `settings_get`) to a live test Brim.
- **Report on:** #82.

### 3. The app from brim-android's CI on a real phone (#83)

- **APK:** the `debug-apks` artifact of the newest green run on `mehdiacho/brim-android`
  (Actions → CI), `app-arm64-v8a-debug.apk` for Mehdi's phone.
- **Brim:** a release build of `brim-src` `claude/android-split`.
- **Run:** `& .\bench\live\run.ps1 .\bench\live\phone-test.ps1 '-Apk <path to the APK>'`.
- **Passes when:** the same checks pass as with the app built from `companion/android` before the
  split: pairing, a notification shown and dismissed, the control centre, a reconnect after a
  restart. This is the first run of an APK built outside Mehdi's PC.
- **Report on:** #83.

### 4. The Android release script, dry run (#85)

- **Repo:** `mehdiacho/brim-android` `main`.
- **Needs first:** a release keystore at `~\.secrets\brim-android-release.jks` and its password in
  `~\.secrets\brim-android-release.password.txt` (Mehdi). Never print or commit either.
- **Run:** not a full release yet. Up to the signing step: `.\gradlew.bat testDebugUnitTest
  assembleRelease`, then `apksigner sign` and `apksigner verify` on one APK as the script does.
- **Passes when:** a signed, verified APK; nothing secret in the output.
- **Report on:** #85.

### 5. The phone notch spike on the Redmi (#77)

- **APK:** the `debug-apks` artifact of the newest green CI run on `mehdiacho/brim-android` branch
  `claude/notch-spike`, `app-arm64-v8a-debug.apk`. It must be a **debug** build: the spike is only
  in those.
- **Run:** `& .\bench\live\run.ps1 .\bench\live\notch-spike-test.ps1 '-Apk <path> -LockScreen -Accessibility'`.
  No PC Brim is needed. It puts back everything it changes on the phone.
- **Answers it collects:** whether the ring shows around the camera hole; whether a tap on the
  ring inside the status bar reaches the app or opens the shade; whether a tap on the lip below it
  does; the lock screen; whether the accessibility overlay sits above the status bar and takes a tap
  there. Screenshots and the app's log go to `bench\live\notch-spike\`.
- **By hand afterwards** (the script prints how): full-screen video, HyperOS's pop-up-window
  permission if the ring didn't show, and a night's battery.
- **Report on:** #77, with the answers block the script prints and the screenshots.

### 6. Focus timer lengths of your own (#102)

- **Branch:** `brim-src` `claude/timer-durations`.
- **Run:** `cargo test --release` (the timer's six tests ran here outside Brim; with Brim they also
  check that every Settings row's key is known). Then, in the NAS VM: open Settings → Live
  activities → Focus timer, set Focus to 10 and Rounds to 2, and check the Focus page reads 10:00 and
  "round 1 of 2", that `settings.txt` gets `focus_min=10` and `focus_rounds=2`, and that a restart
  keeps them.
- **Report on:** #102.

### 7. Left and Right switch pages (#99)

- **Branch:** `brim-src` `claude/arrow-pages`.
- **Run:** `cargo test --release` (`hooks::tests::only_bare_left_and_right_page`), then in the NAS VM
  only: `bench\vm\vm-run.ps1 tabs-test.ps1 '-Arrows' -Exe <that branch's brim.exe>`. It refuses to
  run outside the VM, since real key presses reach the app in front.
- **Passes when:** "arrow checks: all passed" (Right to the next page, Left back, Left wrapping round,
  and nothing with the panel closed).
- **Report on:** #99.

## Done

(none yet)
