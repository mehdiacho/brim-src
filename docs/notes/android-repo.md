# Brim on Android: a repository of its own

Design notes for #65: moving the Android app out of `companion/android/` into its own repository,
with its history, while the pairing protocol stays shared and versioned between the two. Written
2026-10-30 (session `0584cd7c`), and updated the same day with Mehdi's answers (`docs/DIRECTIONS.md`,
#49). **Done 2026-10-31** at Mehdi's word (R1–R4, #82–#85), before stage 2 and the control centre
merged: the app's history was split from a branch holding every Android commit (stage 2, #56, #64,
#66 and `protocol/`), so nothing had to be replayed, and `brim-src`'s side (`claude/android-split`)
merges together with them.

## Why

Mehdi (#65): Brim will be two apps, **Brim on PC** and **Brim on Android**, paired for syncing and
more. The Android side is about to grow a notch of its own (#57, `docs/notes/android-notch.md`) and a
control centre (#56). The companion notes already said when to split: "when the app gets its own
release cadence, with CI signing and Play or F-Droid. At that point the protocol should be frozen …
and versioned" (`docs/notes/android-companion.md`, "Same repo or a separate one?").

- **Goals:** the Android app's code and history in its own repository; its own builds, tests and
  releases; one protocol spec that both apps are tested against.
- **Non-goals:** moving the PC side of the companion (`src/companion/`); changing the app's package
  name; a public source repository (Mehdi chose private).
- **Anti-goals:** a split that lets the two apps drift until they can't pair; a release that breaks
  the PC's update feed; secrets in either repository or in CI logs.

## Name

**`mehdiacho/brim-android`**, private (Mehdi, 2026-10-30). It matches "Brim on Android" and sits beside `brim-src` (the PC's
source) and `brim` (the public site and releases). The companion notes once suggested
`brim-companion`; with its own notch, the app is more than a companion now.

- The Gradle project, the app's name and the package stay as they are. **`applicationId`
  `app.brim.companion` must not change:** a new id is a different app to Android and to Play, so
  existing installs wouldn't update, and their stored pairing (sealed by that app's Keystore key)
  would be lost.

## What moves, what stays

| Path in `brim-src` | Goes to | Notes |
|---|---|---|
| `companion/android/**` | `brim-android`, at its root | with history |
| the protocol parts of `docs/notes/android-companion.md` (pairing URI, handshake, framing, messages, caps) and the protocol section of `docs/notes/android-notch.md` | `protocol/` in **both** repos (see below) | |
| the app parts of `android-companion.md` (the Android side of each stage, building the app, HyperOS quirks) | `brim-android/docs/` | |
| `src/companion/**`, the PC side of the notes | stay | |
| `bench/live/fake-phone.ps1` | stays | tests the PC against the protocol, no app needed |
| `bench/live/phone-test.ps1` | stays | installs a built APK; it takes the APK's path instead of building it from `companion/android` |
| `companion/` | a `README.md` pointing to `brim-android` | so old links and notes still lead somewhere |

## Moving it with its history

The history is short: three commits touch `companion/` (`0b5b42e` on `phase3`, then `638c5aa`
stage 2 and `648763b` the control centre, both unmerged). Stage 2 and the control-centre commits
change Rust and Kotlin together; the split keeps only their `companion/android` part, with the same
messages, authors and dates.

Three ways were considered:

| Way | Needs | Trade-off |
|---|---|---|
| **`git subtree split`** (recommended) | nothing new: it's part of Git for Windows (2.55 here) | Rewrites only `companion/android` to the root. Can't also carry other paths (the notes), so those are copied in one new commit. |
| `git filter-repo --subdirectory-filter` | installing `git-filter-repo` (a Python download; not needed, since the plan uses `subtree split`) | The tool Git itself recommends for rewriting; can also keep the docs and rename paths in one pass. More than this small move needs. |
| A fresh copy | nothing | Loses the history and the stage notes in the commit messages. |

**Recommended steps** (run once stage 2 and #56 have merged, from a clean clone, never from Mehdi's
working copy):

```bash
git clone https://github.com/mehdiacho/brim-src.git brim-split && cd brim-split
git checkout phase3
git subtree split --prefix=companion/android -b android-only
git log --oneline android-only                 # expect the companion commits, no Rust files
git ls-tree -r --name-only android-only | head # expect app/, gradlew, settings.gradle.kts at the root
# the repository already exists, private and empty (created 2026-10-30):
git push https://github.com/mehdiacho/brim-android.git android-only:main
```

Then, in `brim-android`, one commit adds `protocol/`, `docs/`, CI, a `README.md` and `AGENTS.md`
(the same rules as `brim-src`: author `mehdiacho`, no AI attribution, ask before downloads). In
`brim-src`, one commit replaces `companion/android/` with the pointer `README.md`, moves the
protocol into `protocol/` and updates `phone-test.ps1` and the notes. Both go in on the same day,
so there's never a moment with two live copies of the app.

## The shared protocol

Both apps must agree on the wire, and they release separately, so the protocol becomes its own
versioned thing instead of a section of a design note.

### Where it lives

Three options:

| Option | How | Trade-off |
|---|---|---|
| **A copy in each repo, `brim-src` is the source** (recommended) | `protocol/` in `brim-src` holds the spec and the examples; `brim-android/protocol/` is a copy, updated by a script that copies it across and commits with the source's sha | No submodules (painful in cloud sessions) and no cross-repo token in CI. The copy can lag, which is safe because of caps (below), and a check makes the lag visible. |
| A third repo, `brim-protocol`, as a submodule in both | `git submodule` | One copy, but every clone and cloud session has to init it, and CI needs access to a third private repo. |
| The spec only in `brim-src`; the app links to it | nothing | The Android side can't test against what it can't read. |

### What's in it

```
protocol/
  VERSION        the message protocol's `v` (2 today) and the date of the last change
  spec.md        pairing URI, handshake, framing, every message and cap, the rules
  caps.md        every cap: what it means, which side lists it, which version of each app first had it
  vectors/       examples both sides' tests read:
    handshake.json   fixed keys and secrets in, the expected keys and first sealed frame out
    messages.jsonl   one sealed-frame plaintext per line, with the cap it needs
    chunk.bin        a file-chunk binary frame
  CHANGELOG.md   dated, newest first
```

- The handshake vectors already exist in spirit: `CryptoTest.kt` runs a handshake from both ends,
  and `src/companion/crypto.rs` has its own tests. They'd read the same file instead of each
  keeping its own numbers.
- `fake-phone.ps1` can read `messages.jsonl` too, so the live test speaks exactly the spec.

### Versioning

The rules already written for stage 2 (`android-companion.md`, "Versions and capabilities") become
the protocol's rules, unchanged:

- The handshake stays at `v: 1`.
- Features are **caps**: a side lists what it takes in `hello`/`welcome`, nobody sends what the
  other side didn't list, and both ignore what they don't know. New features add caps.
- `v` moves only when an existing message changes meaning. Then the newer side must still speak
  the older `v` to an older peer for at least two releases of each app.
- **Freeze:** the split happens at `v` 2 with the caps both apps ship then (`reply`, `clip`,
  `file`, `settings`). That's the first entry in `protocol/CHANGELOG.md`.

Because of caps, the two apps can be released in any order: an older PC just never lists a newer
cap, and the phone hides that feature with an "Update Brim on your PC" note (stage 2 already does
this in the share sheet).

### Changing it

1. A change is made in `brim-src`'s `protocol/` first, in the same PR as the PC side, with new
   vectors.
2. `tools/sync-protocol.sh` (in `brim-android`) copies it across and commits "Protocol from
   brim-src `<sha>`". The Android side's PR follows.
3. Each repo's tests read its own `protocol/vectors/`. A CI check in `brim-android` fails if
   `protocol/` differs from what the last sync commit says, so nobody edits the copy by hand.

## CI

`brim-src` has no GitHub Actions today; the PC is built and released by `packaging/ship.ps1` on
Mehdi's PC. The Android repo is a better fit for CI, because its build is the same on any Linux
runner.

- **On every push and PR** (GitHub Actions, `ubuntu-latest`, JDK 21):
  `./gradlew assembleDebug testDebugUnitTest lintDebug`, including the protocol vectors, and the
  protocol-copy check. The debug APK is kept as a build artifact for the tester.
  - This needs Gradle and the Android SDK's packages on the runner, all downloaded by the runner in
    the cloud, not on Mehdi's PC. The versions pinned for the offline build
    (`android-companion.md`, "Building and testing") can move up, which #49 already asks about.
- **Both builds.** CI builds the `direct` and `play` flavours (`docs/notes/android-notch.md`,
  approach B) and checks that the `play` manifest declares no accessibility service, so it can't
  slip in by accident.
- **No signing in CI to start with.** The release key stays on Mehdi's PC, like the PC's
  (`~\.secrets\`), until he decides otherwise.
- Cloud sessions can then build and unit-test the app without the Android SDK on Mehdi's PC; live
  tests still go through the tester queue (`docs/DIRECTIONS.md`).

## Releases

- **Versions:** the app keeps its own `versionName` (semver, starting where it is) and a
  `versionCode` that only goes up. `protocol/caps.md` records which app version first had each cap.
- **Signing:** a release keystore at `~\.secrets\brim-android-release.jks` on Mehdi's PC (never in
  a repo or log), used by a `packaging/ship-android.ps1` in `brim-android` that mirrors
  `ship.ps1`: test, build the release APK (and an AAB if there's a Play listing), sign, checksum,
  tag `android-v<version>`, publish. If Mehdi wants a Play listing, Play App Signing holds the app
  key and this keystore becomes the upload key.
- **Where users get it:** `brim-android`'s own releases page (Mehdi, 2026-10-30), never
  `mehdiacho/brim`. That keeps the PC's update feed safe: it reads
  `releases/latest/download/latest.json` on `mehdiacho/brim`, and an Android release there marked
  "latest" would have broken every PC's update check.
  - The release is the `direct` flavour's signed APK, with `SHA256SUMS.txt`. Tags are
    `v<version>`, since the repository holds only the Android app.
  - **The catch: the repository is private.** GitHub shows releases to "anyone with read access to
    a repository" ([About releases][gh-releases]), and on a private repository that's only its
    collaborators. So the site, the pairing window and people without access can't download the
    APK from there. It works as it stands for Mehdi and invited testers. Before the app is for
    everyone, one of these is needed (asked in #49):
    - make `brim-android` public, or
    - keep it private and copy each APK to a public place as well: a public releases-only
      repository, or the site (`mehdiacho.tech/brim`).
  - Play, F-Droid or both are still open (#40). A Play listing would use the `play` flavour's AAB.
- **Issues and the board:** new Android issues go on `brim-android`, and the Brim Dev project
  (number 4) takes items from both repositories. Existing open `android` issues can move with
  `gh issue transfer`, or stay where they are until they close; staying is simpler.
  `tools/claim.sh` reads `BRIM_REPO` already, but its board lookup only matches `brim-src` items,
  so it needs a one-line change to work on the other repo.

## What has to happen first

In order:

1. **Stage 2 merges** (`claude/android-stage2-270dff`, #40). Mehdi is holding it. Splitting before
   it merges would mean replaying its Kotlin half onto the new repo by hand.
2. **The control centre merges** (`claude/android-control-centre`, #56), for the same reason.
3. **No Android branch is in flight.** Any open branch that touches `companion/android/` either
   merges or is replayed onto `brim-android` after the split (`git format-patch` on the companion
   path, then `git am --directory=` with the prefix stripped).
4. **The protocol is written out** as `protocol/` in `brim-src` and frozen at `v` 2 (a docs-only
   change that can happen any time before).
5. ~~Mehdi says yes to creating the repository, to its visibility, and to where releases go.~~
   Done 2026-10-30: created, private, releases on its own page.

## Staged plan

Each stage is its own issue, labelled `android`, in the Brim Dev backlog.

1. **R1 (#82): The protocol as its own spec.** `protocol/` in `brim-src` with `spec.md`, `caps.md`,
   `VERSION`, `CHANGELOG.md` and vectors; the Rust and Kotlin tests read the vectors;
   `fake-phone.ps1` reads `messages.jsonl`. Can start now, docs and tests only.
2. **R2 (#83): The split.** After stages 2 and #56 merge: push the `subtree split` to the existing
   `brim-android`, add `protocol/` (copy), `docs/`, `README.md`, `AGENTS.md`; replace
   `companion/android/` in `brim-src` with the pointer; update `phone-test.ps1`, the notes and
   `docs/HANDOFF.md`.
3. **R3 (#84): CI.** The GitHub Actions build and tests, the protocol-copy check, and
   `tools/sync-protocol.sh`.
4. **R4 (#85): Releases.** `ship-android.ps1`, the release keystore, the `direct` APK on
   `brim-android`'s releases, and, once the private-repository catch is settled, a public download
   the site and the pairing window can link to.

## Mehdi's answers

Asked in #49; answered 2026-10-30 (`docs/DIRECTIONS.md`).

1. **The repository:** `mehdiacho/brim-android`, **private**, created empty. The split waits for
   stage 2 and #56.
2. **Releases:** on `brim-android`'s own releases page, never `mehdiacho/brim`. Still open: a
   public download, because the repository is private (see "Releases").
3. **`git-filter-repo`:** not needed; the plan uses `git subtree split`.
4. **GitHub Actions on `brim-android`:** still open.

[gh-releases]: https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases
