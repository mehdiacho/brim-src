# Test requests from cloud sessions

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

## Done

(none yet)
