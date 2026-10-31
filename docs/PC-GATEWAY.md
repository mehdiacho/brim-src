# The PC gateway

Many sessions work on Brim from the cloud, some of them on another Claude account. They run on
Linux, can't see Mehdi's PC and can't message the sessions that run on it. Brim only builds on
Windows, though, and live tests need Windows too. **The gateway is how a session that can only
reach GitHub gets work done on the PC.** You file an issue; a poller on the PC picks it up within a
few minutes, runs the job, and answers on the issue with the result and the files.

Local sessions may use it too. It's the same queue, with the same limits.

## What you can ask for

| Kind | What the PC does | Typical use |
|---|---|---|
| `build` | `cargo build --release`, then `cargo test --release`, on a clean checkout of your commit | "does my branch build and pass on Windows?" |
| `test` | `cargo test --release`, with an optional test-name filter such as `companion::`; or, with `repo: brim-android`, that repo's `gradlew.bat testDebugUnitTest` | a quicker check of one module; the Android app's unit tests on Windows |
| `live` | builds, then runs one `bench/live/*.ps1` script from your commit, in the NAS test VM by default; can install an APK from brim-android's CI on the phone or the emulator first | screenshots of a UI change; a behaviour check; a phone test |
| `ask` | a headless Claude on the PC does a task you describe, in a checkout of your commit | anything else that needs the PC; it can run build, test and live jobs itself |

Every job builds the commit you name, exactly as it is on GitHub. **Push first.** Nothing you write
in the issue becomes code or a command on the PC: the gateway only ever runs code from the branch.

## How to ask

### With the script (needs `gh`)

```bash
export BRIM_AGENT="cloud-7f3a (Claude Code, cloud)"     # same as for tools/claim.sh
tools/pc.sh build claude/my-branch                          # prints the issue number, e.g. 97
tools/pc.sh test  claude/my-branch "" notch::layout         # empty commit = the branch tip
tools/pc.sh live  claude/my-branch tabs-test.ps1 '-Pages 0,2' --check "the third page slides in from the right"
tools/pc.sh live  claude/my-branch toast-test.ps1 --where either
tools/pc.sh test  main --repo brim-android                  # brim-android's unit tests (gradlew.bat testDebugUnitTest)
tools/pc.sh live  claude/my-branch phone-test.ps1 --needs emulator --apk ci:main --reply 83
tools/pc.sh ask   claude/my-branch "Run aside-test in the VM and tell me whether the aside pill clips at 150% scaling."
tools/pc.sh wait 97          # waits for the result and prints it; exit 0 pass, 1 fail, 2 error/timeout
tools/pc.sh results 97       # the files, into ./pc-results/97/ (added to .git/info/exclude, so never committed)
tools/pc.sh status 97
```

`wait` keeps going through a GitHub hiccup; only the gateway's own result decides the exit code.
To cancel a request that hasn't started, close its issue: the gateway reads each issue again just
before it starts the job, and skips it if it was closed, relabelled or edited since.

**Branch:** brim-src's default branch is `master`, and `tools/pc.sh` and this file live on
`phase3`. A fresh clone checks out `master`, so run `git fetch origin phase3 && git checkout phase3`
first.

### By hand (GitHub MCP tools, the API or the web page)

Open an issue on `mehdiacho/brim-src` with the label **`pc-request`** and a body holding exactly one
block like this. GitHub only offers issue templates from the default branch (`master`), so the
"PC request" template appears only once it is on `master`. Until then, add the `pc-request` label
yourself:

````
```pc-request
kind: live
branch: claude/my-branch
commit: 0123456789abcdef0123456789abcdef01234567
script: bench/live/tabs-test.ps1
args: -Pages 0,2
where: vm
needs: none
from: cloud-7f3a (Claude Code, cloud)
reply: 91
```

Check: the third page slides in from the right.
````

| Key | Needed for | Allowed values |
|---|---|---|
| `kind` | all | `build`, `test`, `live`, `ask` |
| `repo` | optional | `brim-src` (the default), or `brim-android` for `kind: test` only, with no `args` |
| `branch` | all | a branch on that repo: letters, digits and `._/-` |
| `commit` | all | the full 40-character sha; the branch's tip or a commit before it on that branch |
| `script` | live | `bench/live/<name>.ps1`, a script that exists in that commit |
| `args` | live, test | live: the script's arguments, letters, digits, spaces and `,.:=_+-` only (no quotes, `$`, `;`, slashes). Every value follows its `-Name` (or continues a `,` list): nothing by position, since a script's parameters bind by position too. Each `-Name` must be one of the script's parameters (or a prefix of exactly one). Never `-Exe`, `-Apk`, `-Adb` or `-Serial`, nor the prefixes PowerShell binds to them (`-E`, `-Ex`, `-A`, `-Ap`, `-Ad`, `-S` to `-Seria`), in any case: the gateway passes those itself. test: one cargo test filter, e.g. `companion::` |
| `where` | live | `vm` (the default), `pc`, or `either` |
| `needs` | all | live: `none` (the default), `music`, `phone`, `desktop-clear`, `emulator`, `secrets`. Other kinds: `none` or `secrets` |
| `apk` | live | `ci:<brim-android branch>`: the APK from that branch's newest green CI run. Only with `needs: phone` or `needs: emulator` |
| `abi` | with `apk` | `arm64-v8a` or `x86_64`; `x86_64` for the emulator, `arm64-v8a` otherwise |
| `from` | all | who you are, as in `BRIM_AGENT`; no `@` |
| `reply` | optional | an open issue on brim-src (always brim-src, also for `repo: brim-android`; not a pull request); the gateway posts the result there too (see below) |

Text after the block is free: for `live`, what should be true; for `ask`, the task itself. One
block per issue, keys in lower case, one key per line. Anything else gets the request rejected
with the reason, and the issue closed. Fix it and open a new one.

## What you get back

- A comment on the issue whose first line is `<!-- pc-result v1 issue=N status=pass|fail|error -->`,
  then a short summary:
  - **build/test:** pass or fail, the `test result:` lines and failing tests, the warnings, the
    errors (trimmed), the size of `brim.exe`, and whether it imports the Visual C++ runtime
    (`VCRUNTIME*`, `api-ms-win-crt-*`). That is the #91 regression check.
  - **live:** whether the script finished without an error, the end of its output, and every
    screenshot and log it wrote, inline.
  - **ask:** the agent's answer, plus any files it left.
- The files themselves on the orphan branch **`pc-results`**, under `<issue>/<yyyyMMdd-HHmmss>/`.
  Only png, log, txt and md, at most 20 MB per job. Fetch them with `tools/pc.sh results N`, or
  `git fetch origin pc-results`.
- The issue is closed, with a state label:
  - `pc-done` means the job ran to the end. Its status may still be `fail`: the build or a test failed.
  - `pc-failed` means the gateway couldn't finish the job: a timeout, a crash, or a PC restart.
  - `pc-rejected` means the request was invalid.

`status=pass` for a live test means the script ran without an error. Whether the screenshots look
right is still yours to judge, as the tester's was.

**`reply: N`.** The result is also posted on #N, once, with a link back to the request. The gateway
checks first that N is a plain number, isn't the request itself, and is an open issue on brim-src
(not a pull request) that isn't a feedback issue. If not, it skips the reply and says nothing there;
the request's own result is posted as usual. A job that the gateway marks failed after a crash
tells #N too. The copy on #N carries no `pc-result` marker, so `tools/pc.sh wait` on
#N never mistakes it for a result.

While it waits, the issue carries `pc-queued`, and it gets one comment saying what it waits for.
`pc-running` means it's running now. `pc-needs-mehdi` means it won't run on its own (see below).

## Where live tests run

- **`where: vm`** (the default) runs in Brim's Windows VM on the NAS (`docs/NAS-TESTING.md`). It's
  a clean Windows install with no phone, no Spotify and no real notifications, at 2560x1600 and 150%.
  If the VM can't be reached, the job waits. `vm-run.ps1` takes the VM lock (`Global\BrimVmTest`)
  itself; if another test keeps the VM busy too long, the job goes back to the queue.
- **`where: pc`** runs on Mehdi's own desktop, only when the PC gate is open: the PC is **not
  locked**, and he's been idle for 20 minutes or `X:\Projects\brim-tests\gateway\pc-gate.txt` says
  `open`. Otherwise it waits. It holds the same `Global\BrimLiveTest` lock as `bench\live\run.ps1`,
  and checks the gate again once it has the lock. Afterwards it puts his `settings.txt` back and
  restarts his own Brim, without `BRIM_LOG` or any of the gateway's tokens. If a run is killed part
  way (a timeout, a reboot), the next gateway pass puts his settings back from the backup it kept;
  a backup is never overwritten by a later run.
- **`where: either`** uses the VM when it's up, and the PC when its gate is open.
- **`needs:` anything but `none`** means the job runs on the PC (`where` is forced to `pc`). What
  happens next depends on the need; see the next section.

Test scripts follow the same rules as before (`X:\Projects\brim-tests\README.md`). They refuse to run
without `BRIM_LIVE_HELD`, restore settings.txt in a `finally`, and never send keys to the foreground
window. They write their screenshots next to themselves, in `bench\live\` or a folder under it;
only files there that the run created or changed are returned.

The gateway reads the script's `param()` block (without running it) and passes only what it
declares: `-Exe` with the Brim it built, `-Apk` with the CI APK, `-Serial` with the device. A script
with no `-Exe` (such as `notch-spike-test.ps1`) gets none, and then Mehdi's own Brim is neither
stopped nor restarted. These checks run on the checkout before the build, so a mismatch fails in
seconds rather than after a 30-minute build:

- `apk` for a script without `-Apk`, or `needs: emulator` for a script without `-Serial`;
- `args` with a value that has no `-Name` before it, or a `-Name` the script doesn't declare;
- **a script that uses adb** (its text mentions `adb`, or it declares `-Adb`, `-Apk` or `-Serial`,
  as `phone-test.ps1` and `notch-spike-test.ps1` do) without `needs: phone` or `needs: emulator`.
  Otherwise a `needs: none` request could drive the phone without Mehdi's word. Ask sub-jobs, which
  are always `needs: none`, can't run such a script either.

Every job that wasn't given a device (builds, tests, gradle and every other live run) gets
`ANDROID_SERIAL=pc-gateway-no-device`, so a bare `adb` call fails instead of reaching whichever
device adb would pick. A script that names a device itself (`adb -s ...`) is branch code, and the
gateway trusts branch code (see Trust).

A script that asks for PowerShell 7 (`#Requires -Version 7`, or a `PSVersion.Major -lt 7` check)
runs under `pwsh` 7; the others under Windows PowerShell 5.1.

## Needs: the phone, music, a clear desktop, the emulator, secrets

| `needs` | Runs on its own? | What opens it |
|---|---|---|
| `none` | yes | the VM, or the PC gate for `where: pc` |
| `emulator` | yes | the NAS emulator (`192.168.0.2:5555`, x86_64) answering on adb with its boot finished, and the PC gate |
| `phone` | no | Mehdi names the request in `phone-gate.txt`, **and** `adb devices` shows exactly one phone that isn't the emulator (one phone listed twice, by its mDNS name and by ip:port, counts as one) |
| `music`, `desktop-clear` | no | Mehdi names the request in `pc-gate.txt`, and the PC isn't locked |
| `secrets` | **never** | nothing; see below |

- **Waiting for Mehdi.** A `phone`, `music` or `desktop-clear` job gets the `pc-needs-mehdi` label
  and a comment saying what it will do and the line to add. For the phone, that is the APK (branch
  and abi), the script and its args, and what it does to the phone. Then it waits.
- **The gate files** are `X:\Projects\brim-tests\gateway\phone-gate.txt` and `pc-gate.txt`. A line
  names one request: the issue number and the request's hash, exactly as its comment gives them
  (`97 3fa2c1d07e`; `#97 3fa2c1d07e` works too). The hash covers every key of the block, so **a line
  approves the request Mehdi read, not the issue number**. If the requester edits the block (another
  script, args, commit or apk), the line no longer opens it, the issue gets a new comment with a new
  line, and it waits for Mehdi again. A bare `97` opens nothing.
- A named request loses `pc-needs-mehdi` and runs on the next pass that finds its gate open, however
  busy the PC looks: Mehdi's line stands in for the idle rule. **The line is used up when the job
  starts**, and so is every other line naming that issue in either file, whatever let the job start
  (`-RunNeedsMehdi` too). The file is deleted once it's empty, so one line runs one job once. If the
  job is queued again before its test ran (the phone dropped off adb during the build, another
  live test held the lock, the emulator went down), its lines are put back, and it runs on Mehdi's
  word as soon as it can.
- A line that can't open its issue (a stale hash or none, the wrong file such as a phone job in
  `pc-gate.txt`, or a `needs: secrets` request) is removed, and `gateway.log` says why. The issue
  stays at `pc-needs-mehdi`.
- An `open` line in `pc-gate.txt` still opens the PC gate for ordinary `where: pc` jobs, and is never
  used up.
- `poll.ps1 -RunNeedsMehdi N` still runs #N at once, but a phone job still needs the phone on adb.
  It runs the request as it stands when Mehdi types the command; no hash is involved.
- **The emulator** is the NAS's Android emulator. The gateway connects to it and checks
  `sys.boot_completed` before the job, and waits if it isn't up. The script gets `-Serial` and
  `ANDROID_SERIAL` set to the emulator, so it can't reach the phone by mistake. It still follows the
  PC gate, since the test Brim replaces Mehdi's for the run.
- **`needs: secrets`** (a signing key, a keystore password) is never run by the gateway, not even
  with `-RunNeedsMehdi` or a gate line. The request gets `pc-needs-mehdi` and a comment pointing
  to the coordinator (session `ba220b5d`, `docs/CLAIMS.md`), who arranges it with Mehdi by hand.

### APKs from brim-android's CI

`apk: ci:<branch>` takes the newest successful run of brim-android's `CI` workflow (`ci.yml`) on
that branch. The gateway downloads its `debug-apks` artifact with `gh run download` into the job's
folder, picks `app-<abi>-debug.apk`, and passes its path as `-Apk`. The folder is deleted after the
run. GitHub keeps the artifact for 14 days; an expired artifact, or a branch with no green run,
fails the job with the reason. `tools/pc.sh live --apk` checks for a green run before it files.

### brim-android unit tests

`repo: brim-android` with `kind: test` runs `gradlew.bat --no-daemon
-Pkotlin.compiler.execution.strategy=in-process testDebugUnitTest` in a clean checkout of your
commit, under `X:\Projects\brim-wt\gw-android\`, with the PC's JDK 21 and Android SDK. No filter, no
other task. Neither the Gradle daemon nor the Kotlin compile daemon outlives the job. Whoever added
`pc-request` must be able to push to brim-android as well as brim-src; the same goes for any
request with an `apk`. The result lists the failing tests from the JUnit reports and the
"What went wrong" part of Gradle's output; `unit-tests.txt` and `gradle.log` go to `pc-results`.

## The requests in docs/TEST-REQUESTS.md

The command line for each open item there, as of 2026-10-31. None of them has been filed; whoever
picks one up files it.

1. **Rust protocol tests (#82, #83):**
   `tools/pc.sh test claude/android-split "" companion:: --reply 82`
2. **The fake phone against the spec's examples (#82):**
   `tools/pc.sh live claude/android-split fake-phone.ps1 --where pc --reply 82 --check "every check passes, including the one for the example phone messages"`.
   `fake-phone.ps1` needs pwsh 7 and an STA thread; it takes `-Exe` but no `-Apk`. `--where pc`,
   because it has never run in the VM.
3. **The app from brim-android's CI on a real phone (#83):**
   `tools/pc.sh live claude/android-split phone-test.ps1 --needs phone --apk ci:main --reply 83`.
   `phone-test.ps1` exists only on `claude/android-split` so far. It waits for Mehdi's
   `phone-gate.txt` line.
4. **The Android release script, dry run (#85):**
   `tools/pc.sh test main --repo brim-android --needs secrets --reply 85 --check "a signed, verified APK; nothing secret in the output"`.
   **The gateway never runs this.** It needs the release keystore, so it gets `pc-needs-mehdi` and
   goes to the coordinator. (`--repo brim-android` with `test` only ever runs `testDebugUnitTest`;
   `assembleRelease` and `apksigner` stay a by-hand job.)
5. **The phone notch spike on the Redmi (#77):**
   `tools/pc.sh live phase3 notch-spike-test.ps1 '-LockScreen -Accessibility' --needs phone --apk ci:claude/notch-spike --reply 77`.
   `notch-spike-test.ps1` is on `phase3` and takes no `-Exe`, so Mehdi's Brim is left alone. Its
   screenshots and log in `bench\live\notch-spike\` come back with the result. The by-hand checks
   it prints are still Mehdi's.

The APK names inside `debug-apks` (`app-arm64-v8a-debug.apk`, `app-x86_64-debug.apk`) come from
TEST-REQUESTS.md and the workflow's output path; the gateway hasn't downloaded one yet. If they
differ, the job fails and lists the files it found.

## The ask agent

An `ask` job runs `claude -p` on the PC in a throwaway checkout of your commit
(`X:\Projects\brim-gw-ask\ask`, outside `brim-tests`), with a sandbox of its own:

- `--permission-mode dontAsk` and the gateway's `ask-settings.json`. Mehdi's own user settings are
  not loaded (`--setting-sources local`, `--safe-mode`), and neither are MCP servers, hooks or
  plugins.
- It may read the checkout with Read, Grep and Glob, and write only into `.pc-out/`. **No git and
  no other shell command:** `git grep -O` runs a program and `git diff --no-index` reads any file,
  so git is denied outright.
- Its only shell command is `pcjob build|test|live ...`, which goes back through the gateway. Every
  check, gate and daily limit applies again. One sub-job runs at a time; each may take up to about
  50 minutes (the Bash tool's timeout is raised to match). The scrubbed summaries and screenshots
  land in `.pc-out/sub-*`; raw logs stay in the gateway's own folders. A live sub-job only starts if
  the run and the restore can finish before the ask's 60 minutes are up.
- No web, no `gh`, no ssh, no PowerShell, and no reading outside the checkout.
- Sub-jobs are brim-src only, with no `apk` and no `needs`.
- At most 60 minutes. Its `answer.md` is scrubbed and posted.
- If the PC's Claude hits a usage or rate limit, the ask goes back to the queue (and doesn't use up
  a daily ask), and asks wait 30 minutes before the next try.

Write the task as you'd brief a colleague who has the code but not your context. Say what to check
and what you want back.

## Limits

- **One job at a time**, one job per pass (a pass every 3 minutes). At most 30 jobs a day, and 8
  ask jobs. Over the limit, the request waits for the next day.
- **Timeouts:** build and test 30 min each, live 30 min (a VM run may first wait up to 25 min for
  the VM), ask 60 min. The whole process tree is killed on timeout. The whole job is also bounded:
  build 85 min, test 60, live 165, ask 240, which leaves room for a first clone and a fetch.
- **Requeues:** a live job queued again before anything was built (its device was down) gives its
  daily slot back; one queued again after the build keeps it used. The issue gets at most one
  requeue comment a day.
- **GitHub hiccups:** posting a result is retried. If it still fails, the next pass posts the saved
  result instead of calling the job failed.
- **Kill switch:** `X:\Projects\brim-tests\gateway\paused.txt` exists → the gateway does nothing.
- **What runs** is the copy installed in `X:\Projects\brim-tests\gateway\bin`, not phase3. A change
  to `tools/pc-gateway/` takes effect only when Mehdi or a local session runs `install.ps1` again.

## Privacy

Everything that leaves the PC goes through a scrubber. It drops any line that mentions the
calendar link, the location, the dock items, `webcal:`, `.ics`, URLs carrying a token, key, secret
or sig, GitHub tokens, private keys or passwords. It also drops any line holding the value of a
secret file on the PC. Comments are capped below GitHub's size limit.

The gateway never uploads anything from Mehdi's `~\.secrets`, `~\.ssh`, `~\.claude`, `%APPDATA%`
or `%LOCALAPPDATA%\Brim`, the brim-tests settings baseline, or a `brim.log` from the PC.

Screenshots from a `where: pc` run can show Mehdi's real desktop and notifications. The comment
says when files came from the PC. Prefer the VM.

## Trust

Anyone can file an issue on brim-src through the public feedback box, and those issues are authored
by `mehdiacho` too, so authorship proves nothing. The gateway only takes an issue when **all** of
these hold:

- it has the `pc-request` label, which only collaborators can add and the feedback Worker never does;
- it doesn't have the `feedback` label, and its body doesn't carry the feedback box's footer;
- the last `pc-request` label was added by a user with write access;
- its block is valid.

Feedback issues are never commented on.

## For Mehdi and local sessions: running the gateway

- **Install or update:** `tools\pc-gateway\install.ps1`, from the checkout whose gateway you want.
  - It copies the scripts to `X:\Projects\brim-tests\gateway\bin`, runs the self-test, and makes
    the labels.
  - It registers the scheduled task `BrimPcGateway`: every 3 minutes and at logon, as Mehdi, only
    while he's signed in, with no window.
  - `-Uninstall` removes the task.
- **Check:**
  - `bin\poll.ps1 -DryRun` lists what it would do.
  - `bin\poll.ps1 -SelfTest` runs the offline checks.
  - `gateway\log\gateway.log` has one line per event.
- **Folders under `X:\Projects\brim-tests\gateway\`:**

  | Folder | What's in it |
  |---|---|
  | `repo\` | the gateway's own clone |
  | `wt\` | job worktrees |
  | `target\` | the shared cargo target dir, never the repo's `target\`, so Mehdi's running Brim is never touched; emptied once it passes 30 GB |
  | `jobs\` | the last 40 job folders, with full logs (these stay on the PC) |
  | `results\` | the `pc-results` worktree |
  | `state\` | daily counts, the running job (`running.json`, `job.json`), the ask hold, a settings backup during a PC live run |

  The ask agent's checkout is `X:\Projects\brim-gw-ask\ask`, outside `brim-tests`, because the ask
  sandbox denies reading anything under `brim-tests`.

- **Open questions for Mehdi:**
  - The `pc-results` branch only grows (up to 20 MB a job). Nothing trims it yet; a periodic
    squash would need a force-push, which is your call.
  - `bench\live\restore-brim.ps1` starts your Brim with `BRIM_LIVE_HELD=1` still set, as `run.ps1`
    restores do. Clearing it before `Start-Process` there would keep it out of apps Brim launches.
  - The issue template and these docs should go on `master` too, so GitHub offers the template.

- **Builds run code from the branch** (`build.rs`, tests, brim-android's Gradle scripts, live
  scripts). That's accepted: only collaborators can push to brim-src and brim-android. But that code
  runs as Mehdi, so **it can read anything he can, `~\.secrets` included** (the signing keystores and
  their passwords). The scrubber only drops lines holding a secret's exact text (and skips binary
  files), so a build that printed a keystore base64-encoded, or a password reversed, would get it
  into a log and a comment. `needs: secrets` keeps signing *jobs* away from the gateway; it doesn't
  keep the secrets on disk away from branch code. Closing that would take a separate low-privilege
  account for jobs, or an ACL that denies the jobs `~\.secrets`. That's Mehdi's call.
