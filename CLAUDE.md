# Brim

Read these first, in this order:
1. `docs/DIRECTIONS.md`: what Mehdi has asked for, dated, and the standing rules. Cloud sessions
   can't see his PC or other chats, so this is the shared memory. Add to it when he tells you
   something that should outlive your session.
2. `docs/CLAIMS.md`: claim an issue before you work on it, and release it when you stop
   (`tools/claim.sh`). Never work on an issue someone else holds.
3. `docs/HANDOFF.md`: where everything lives, build, test and release steps, and the live test
   scripts (`bench/live`). Then `docs/roadmap.md`.

The work is the open issues on `mehdiacho/brim-src` and the Brim Dev project (number 4). On Mehdi's
PC, also read the newest entries in `X:\ai.tools\worklog\projects\windows-notch.md`; the work log
outranks your own recollection.

- **Commits:** author `mehdiacho <mehdiacho@gmail.com>`, with no AI attribution of any kind.
- **Live tests run only on Mehdi's PC**, one at a time, through the `X:\Projects\brim-tests` queue.
  A cloud session writes the test and asks for it on the issue.
- **On the PC:**
  - Brim runs from `target\release\brim.exe`. Kill it before `cargo build --release`, and when
    you're done restart it normally, without `BRIM_LOG`.
  - Back up and restore `%LOCALAPPDATA%\Brim\settings.txt` around live tests.
  - Post input only to Brim's own `BrimWindow`.
  - Do Not Disturb and other apps' notification settings belong to Mehdi.
- **Match the surrounding code:**
  - short plain-English doc comments;
  - settings in `settings.rs`, and tray items in `tray.rs`;
  - springs for every animation.
- **Never copy Nusa's code or art.** Its teardown (`X:\Soft\NusaSetup\NUSA-TEARDOWN.md`) is a spec
  only.
