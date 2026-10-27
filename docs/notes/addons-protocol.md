# Add-on protocol, version 1

How Brim and an add-on talk. An add-on is a small program of its own, started by Brim only while
it's switched on. The code is `addons/sdk` (crate `brim-addon`, shared by Brim and every add-on);
Brim's side is `src/addons.rs`; the first add-on is `addons/crosshair`.

The messages don't depend on the pipe. Anything that can carry lines of JSON can speak them, so a
phone companion can reuse the same "show in the notch" messages (see the end).

## Lifecycle

1. The user switches an add-on on (Add-ons page, or `WM_ADDON_SWITCH` from a test).
2. Brim copies the add-on's exe into `%LOCALAPPDATA%\Brim\addons\<id>\` if it's missing or older
   there. For now the source is the build next to `brim.exe`; later, a signed release download
   (below).
3. Brim creates a named pipe with a random name, `\\.\pipe\brim-addon-<brim pid>-<id>-<random>`,
   and starts the exe **suspended**, with `--brim-pipe <name>` on its command line.
4. Brim puts the process in its job object, then lets it run. The job has
   `KILL_ON_JOB_CLOSE` and `DIE_ON_UNHANDLED_EXCEPTION`:
   - if Brim quits or crashes, every add-on ends with it;
   - a crashing add-on ends at once, with no error-report dialog left hanging.
5. The add-on opens the pipe and sends `hello`. Brim checks three things:
   - the client process is the one it started (`GetNamedPipeClientProcessId`);
   - the id matches;
   - the version is 1.

   It answers `welcome`, with `ok: false` if any check failed.
6. The two sides exchange messages until one of these happens:
   - Brim sends `quit` (switched off). The add-on should exit. Brim waits 1.5 s, then ends the
     process.
   - The pipe breaks (the add-on exited or crashed). Brim restarts it, unless it has quit 3 times
     within a minute; then the Add-ons page says so and it stays off until switched on again.
7. Removing an add-on stops it and deletes `%LOCALAPPDATA%\Brim\addons\<id>\`, including its
   settings. Nothing else on the PC is touched: no registry, no services, no startup entries.

An add-on that's off has no process, no thread and no pipe. Brim's only cost for it is one entry
in a static list.

## Transport and framing

- A byte-mode, duplex, overlapped named pipe with one instance, created with
  `FILE_FLAG_FIRST_PIPE_INSTANCE` and `PIPE_REJECT_REMOTE_CLIENTS`. The default security
  descriptor lets only this user (and SYSTEM and admins) open it, and the random name is only on
  the add-on's command line.
- One message per line: a UTF-8 JSON object, then `\n`. A trailing `\r` is ignored.
- Lines are at most 512 KiB. A longer line ends the connection.
- Unknown message types and unknown fields are ignored, so either side can add things without a
  version bump.
- Strings are cut to display lengths on Brim's side (text 80 characters, button labels 14, setting
  labels 48, choices 24).

## Messages

Every message has `"type"`. `hello` and `welcome` also carry `"v": 1`.

### Add-on → Brim

| type | fields | what Brim does |
|---|---|---|
| `hello` | `v`, `id`, `version` | must be the first line |
| `status` | `text` | shows it under the add-on's name on the Add-ons page |
| `show` | `text`, `detail`?, `icon`?, `color`?, `image`?, `actions`? | a short notice in the notch (below) |
| `indicator` | `on`, `color`? | a dot in the resting notch while `on` (e.g. recording); red by default. The dot is drawn only when a clips add-on needs it (not yet) |
| `options` | `items`: list of settings (below) | the add-on's settings, listed under it on the Add-ons page; each message replaces the last list |

`show` in detail:
- `icon`: one Segoe Fluent Icons glyph (e.g. `"\ue710"`); the add-on's own icon if left out.
- `color`: `"#rrggbb"`, the icon's tint and the second button's colour.
- `image`: base64 of a PNG or JPEG (a thumbnail). Brim crops it to a square and scales it to
  96 px. It replaces the icon.
- `actions`: up to two buttons, `[{"id": "open", "label": "Open"}]`. A click sends `action` back.
- Notices less than 250 ms apart are dropped, not queued.

Brim shows `show` as one of its reminders: it waits behind another reminder already on screen,
and it goes after a few seconds (or after a click if it has buttons).

A setting in `options.items`:

| field | for | meaning |
|---|---|---|
| `id` | all | sent back in `set` / `action` |
| `kind` | all | `toggle`, `choice`, `slider` or `action` |
| `label` | all | row text |
| `icon` | all | a glyph, optional |
| `value` | toggle: bool; choice: index; slider: number | current value |
| `choices` | choice | list of labels (16 at most) |
| `min`, `max`, `step` | slider | whole numbers |

### Brim → add-on

| type | fields | meaning |
|---|---|---|
| `welcome` | `v`, `ok`, `brim` (Brim's version), `dir` | `dir` is the add-on's own folder, for its settings |
| `set` | `id`, `value` | a setting was changed on the Add-ons page (bool for toggles, number otherwise) |
| `action` | `id` | a notice's button or an `action` setting was clicked |
| `quit` | | exit now; the pipe closing means the same |

## Example

```
→ {"v":1,"type":"hello","id":"crosshair","version":"0.1.0"}
← {"v":1,"type":"welcome","ok":true,"brim":"0.4.0","dir":"C:\\Users\\me\\AppData\\Local\\Brim\\addons\\crosshair"}
→ {"type":"options","items":[{"id":"shape","kind":"choice","label":"Shape","choices":["Cross","Dot"],"value":0}]}
→ {"type":"status","text":"Using the usual look"}
→ {"type":"show","icon":"\ue710","text":"Crosshair on","detail":"valorant.exe"}
← {"type":"set","id":"shape","value":1}
← {"type":"quit"}
```

## Writing an add-on

1. Make a crate under `addons/`, add it to the workspace in the root `Cargo.toml`, and depend on
   `brim-addon`.
2. In `main`, call `Client::connect(id, version)`. It returns None when the exe wasn't started by
   Brim; just exit then.
3. Use `client.listen(...)` for messages from Brim, plus `client.show`, `client.status` and
   `client.send` for the rest.
4. Add an `Entry` to `CATALOG` in `src/addons.rs`: id, name, exe, glyph, and a plain-English cost.

Rules:
- Keep it small, with no work while idle. The cost line is a promise.
- Never inject into or open another process for writing.

## Installing from releases (designed, not wired up)

- Each release would carry `addons.json` next to `latest.json`. For each add-on it lists:
  - `id`, `name`, `version`, `cost`;
  - `url` (a release asset `brim-<id>-<version>.exe`);
  - `sha256`;
  - `min_brim`.
- "Add" would download into `%LOCALAPPDATA%\Brim\addons\<id>\download.tmp` with the updater's
  existing HTTP code. Before anything runs, it checks:
  1. the SHA-256 against `addons.json`;
  2. the Authenticode signature with `WinVerifyTrust`;
  3. that the signer is the release certificate (`CN=Mehdi Acho`, the thumbprint pinned in Brim).

  Only then is it renamed into place. A failed check deletes the file.
- `addons.json` comes over HTTPS from the same GitHub release as the update feed. Signing the exe
  is what makes it trustworthy, not the URL.
- Updates: the update check compares versions. A new add-on is fetched the same way and swapped in
  the next time the add-on starts.
- `packaging/release.ps1` would sign each `brim-*.exe` with the same pfx and upload them with
  `addons.json`.
- Local builds (next to `brim.exe`) stay allowed unsigned. That's the developer path.

## Reuse by the Android companion

The phone shouldn't get its own path into the notch. The simplest shape is a **companion add-on**:
a PC-side exe in this workspace, started like any add-on, that talks to the phone over the LAN and
relays to Brim with `show` (a notification, with the app's icon as `image` and Reply / Dismiss as
`actions`), `indicator` (e.g. a call in progress) and `status`. Then:
- it costs nothing while off;
- it can't crash the notch;
- it appears on the Add-ons page like the rest.

If the companion ends up as a separate app instead, the same JSON lines can go over a well-known
pipe. That pipe would need its own pairing step, since the random name and the process-id check
are what keep strangers out today.

## Limits of version 1

- One pipe instance per add-on, and only add-ons Brim started can connect.
- `show` uses the reminder layout: an icon or thumbnail, a title, a detail line and up to two
  buttons. Richer layouts (progress, live activities) would be new message types.
- The Add-ons page is a menu. It refreshes each time it opens, not while it's open.
