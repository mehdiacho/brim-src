# Caps

What each side lists in `hello` (phone) and `welcome`/`caps` (Brim). A side never sends a message
whose cap the other side didn't list. "First in" is the first build of each app to list it.

| Cap | Means | Listed by | First in | Gates |
|---|---|---|---|---|
| `reply` | Typed replies to notifications | both | phone stage 2; Brim stage 2 | Nothing yet: `action` with `text` is sent to any phone, and Brim offers a reply box for any `notif` whose `reply` is 0 or more. Kept so a later change can rely on it. |
| `clip` | A shared clipboard | phone always; Brim only while **Share clipboard** is on, re-announced with `caps` when it changes | phone stage 2; Brim stage 2 | `clip` both ways |
| `file` | Files from the phone to the shelf | both | phone stage 2; Brim stage 2 | `file`, `file_end`, `file_cancel`, the chunk frame, `file_ok`, `file_no`, `file_done` |
| `settings` | Brim's settings, changed from the phone (#56) | both | control centre (#56) | `settings_get`, `set`, `settings` |
| `primary` | Several phones at once, one of them primary (#66) | both | #66 | `make_primary`, `primary` |

A stage-1 phone and a stage-1 Brim (0.5.0) list no caps at all.

**First releases.** Every cap above first ships in Brim on Android **0.1** (the app's first release
from `brim-android`) and in the first Brim on PC release that carries stage 2, which isn't out yet.
At each release, put the version of either app that first lists a new cap in the "First in" column.
