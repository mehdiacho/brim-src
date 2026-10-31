# Brim on Android moved

The Android app that was here (`companion/android/`) now lives in its own repository,
**`mehdiacho/brim-android`**, with its history (#83, 2026-10-31). Build, test and release it there.

What stays in `brim-src`:
- the PC side of the companion, `src/companion/`;
- the protocol both apps speak, `protocol/` (the source of truth; `brim-android` keeps a synced copy);
- the live tests: `bench/live/fake-phone.ps1` (no app needed) and `bench/live/phone-test.ps1 -Apk <path>`
  (an APK built in `brim-android`).
