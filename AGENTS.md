# Brim

Read `docs/HANDOFF.md` first: where everything lives, the rules, build/test/release steps, live test
scripts (`bench/live`), and the work in flight. Then `docs/roadmap.md` and the newest entries in
`X:\ai.tools\worklog\projects\windows-notch.md` (the work log outranks your own recollection).

- Commit as `mehdiacho <mehdiacho@gmail.com>` with no AI attribution of any kind.
- Brim runs from `target\release\brim.exe`: kill it before `cargo build --release`, restart it
  normally (no `BRIM_LOG`) when done.
- Back up and restore `%LOCALAPPDATA%\Brim\settings.txt` around live tests; post input only to
  Brim's own `BrimWindow`; Do Not Disturb and other apps' notification settings are Mehdi's.
- Match the surrounding code: short plain-English doc comments, settings in `settings.rs`, tray items
  in `tray.rs`, springs for every animation.
- Never copy Nusa's code or art; its teardown (`X:\Soft\NusaSetup\NUSA-TEARDOWN.md`) is a spec only.
