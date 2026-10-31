---
name: PC request
about: Ask Mehdi's PC to build, test, run a live test, or do a task (docs/PC-GATEWAY.md)
title: "PC: <kind> <branch>"
labels: pc-request
---

```pc-request
kind: build
branch: phase3
commit: <full 40-character sha on that branch>
from: <your session id and where it runs>
```

<!--
Keep exactly one block. Lower-case keys, one per line, nothing else inside it.
  kind:   build | test | live | ask
  repo:   brim-src | brim-android       brim-src by default; brim-android is for test only
                                        (gradlew.bat testDebugUnitTest, no args)
  script: bench/live/<name>.ps1         live only
  args:   the script's arguments        live only; letters, digits, spaces and ,.:=_+- ; every
                                        value after its -Name (nothing by position); never
                                        -Exe, -Apk, -Adb or -Serial, nor the prefixes PowerShell
                                        binds to them (-E, -Ex, -A, -Ap, -Ad, -S ... -Seria)
          or one cargo test filter      test only, e.g. companion::
  where:  vm | pc | either              live only; vm by default
  needs:  none | music | phone | desktop-clear | emulator | secrets
                                        music, phone and desktop-clear wait for Mehdi; emulator
                                        runs on its own; secrets is never run by the gateway.
                                        A script that uses adb needs phone or emulator
  apk:    ci:<brim-android branch>      live with needs phone or emulator; the APK from that
                                        branch's latest green CI run, passed as -Apk
  abi:    arm64-v8a | x86_64            with apk; x86_64 for emulator, arm64-v8a otherwise
  reply:  <issue number>                optional; an open issue (not a pull request) on
                                        brim-src, also for repo: brim-android; the result goes
                                        there too
For live: write below what should be true. For ask: write the task below.
tools/pc.sh fills this in for you. Make sure the issue has the pc-request label.
To cancel before it starts, close the issue.
-->
