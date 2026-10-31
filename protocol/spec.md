# The Brim companion protocol

How Brim on PC and Brim on Android pair and talk. Both apps are tested against this file and the
examples in `vectors/`; when the code and this file disagree, one of them is a bug.

- **Handshake version:** `v` 1 (unchanged since stage 1).
- **Message protocol:** `v` 2, frozen 2026-10-30 (`VERSION`, `CHANGELOG.md`).
- **Caps:** `caps.md`.
- **Source of truth:** `protocol/` in `mehdiacho/brim-src`. Any other copy is synced from it.
- **Examples:** `vectors/`, written by `tools/protocol-vectors.mjs` (Node's built-in crypto only) from
  fixed keys. Brim's `crypto.rs` and `wire.rs` tests and the app's `ProtocolVectorsTest` check them;
  regenerate only when the protocol changes, in the same commit.

Design reasons and the history of each stage are in `docs/notes/android-companion.md`; this file is
only what goes over the wire.

## Building blocks

Only what each platform already has: CNG on Windows, `javax.crypto` on Android.

| | |
|---|---|
| Key agreement | ECDH on P-256. A shared secret is the X coordinate, 32 bytes, big-endian. |
| Public keys | X‖Y, 64 bytes, big-endian, no `04` prefix. |
| Hash | SHA-256 |
| Key derivation | HKDF-SHA256 (RFC 5869) |
| Encryption | AES-256-GCM, 12-byte nonce, 16-byte tag appended to the ciphertext |
| Text encoding of bytes | base64url without padding (decoders accept padding and the `+/` alphabet too) |

## Pairing link

Brim's pairing window shows this as a QR code and as text:

```
brim://pair?v=1&h=<hosts>&p=<port>&k=<Brim's public key>&s=<secret>&n=<PC name>
```

| Field | |
|---|---|
| `v` | `1` |
| `h` | every LAN IPv4 address of the PC, comma-separated, in order of preference |
| `p` | the TCP port (47821, or another if that was taken) |
| `k` | Brim's static public key, base64url |
| `s` | a 16-byte random secret, base64url. One pairing only; it dies when the window closes or after 10 minutes. |
| `n` | the PC's name, percent-encoded |

Brim also advertises `Brim on <PC name>._brim._tcp.local` over mDNS while it listens (not on
loopback), with TXT records `id` (the first 8 bytes of SHA-256 of its public key, as lowercase hex)
and `v` (`1`), so a paired phone can find it again after the PC's address changes. The handshake,
not the name, proves which PC answered.

## Framing

Every frame, before and after the handshake, is a 4-byte big-endian length followed by that many
bytes. A frame is at most 1 MiB; a longer length closes the connection.

## Handshake

`P`, `B`: the phone's and Brim's static key pairs. `e`, `f`: fresh ephemeral pairs for the phone and
for Brim, new for every connection.

1. **Phone → Brim**, plain JSON frame:
   `{"v":1,"mode":"pair"|"resume","id":<P.pub>,"e":<e.pub>}`
2. Brim picks the pre-shared key `psk`, or closes the connection without saying why:
   - `pair`: only while its pairing window is open; `psk` is the link's `s` (16 bytes).
   - `resume`: only if `id` is a paired phone; `psk` is that phone's 32-byte pair key.
3. **Brim → phone**, plain JSON frame: `{"v":1,"e":<f.pub>}`
4. Both compute:

   ```
   ee = DH(e, f)    es = DH(e, B)    se = DH(P, f)
   th  = SHA-256("brim-companion/1" ‖ P.pub ‖ e.pub ‖ B.pub ‖ f.pub)
   okm = HKDF-SHA256(salt = psk, ikm = ee ‖ es ‖ se, info = th, length = 96)
   k_up     = okm[0..32]    phone → Brim
   k_down   = okm[32..64]   Brim → phone
   pair key = okm[64..96]   kept by both after a pairing; the psk of every later resume
   ```

5. From here every frame is sealed with AES-256-GCM under the sender's key. The nonce is 4 zero
   bytes and then a 64-bit big-endian counter, starting at 0, kept per direction and never reused
   (each connection has new keys).
6. The phone's first sealed frame is `hello`; Brim answers `welcome`. If the keys don't match, the
   first frame fails to open and the connection closes.

`vectors/handshake.json` has a pairing and a resume worked through from fixed keys to the first
sealed frames.

## Sealed frames

A sealed frame's plain text is either a JSON object (it starts with `{`) or a binary frame (its
first byte is below `0x20`). Only one binary kind exists:

| Kind | Layout | Sent by |
|---|---|---|
| `0x01` file chunk | `0x01`, transfer `id` (u32 BE), `offset` (u64 BE), then the data: at most 256 KiB (the app sends 64 KiB) | phone |

`vectors/chunk.bin` is a chunk with id `0x01020304`, offset `0x05060708090A0B0C` and data `hi`.

## Versions and caps

- `hello` and `welcome` carry `v`, the message protocol (2), and `caps`, what that side takes.
- Brim sends `v` and `caps` in `welcome` only to a phone that sent `caps`. A phone that sent none is
  a stage-1 phone and gets only stage-1 messages.
- **Nobody sends a message whose cap the other side didn't list.** Both sides ignore a `t` they don't
  know and a binary frame they don't expect.
- New features add caps. `v` changes only when an existing message changes meaning; the side with
  the newer `v` must then still speak the older one to an older peer for at least two releases of
  each app.

Every cap is in `caps.md`.

## Messages

Each JSON frame has a `t`. `vectors/messages.jsonl` has an example of every one, with who sends it
(`from`), the `v` it came in (`since`) and the cap it needs (`cap`).

### Phone → Brim

| `t` | Fields | Needs |
|---|---|---|
| `hello` | `name`, `model`; from `v` 2 also `v`, `caps` | first sealed frame |
| `notif` | `key`, `pkg`, `app`, `title`, `text` (at most 400 characters), `when` (ms since 1970), `icon` (base64 PNG, 64 px, or empty), `actions` (button labels), `reply` (index of the action that takes typed text, or -1), `sticky` (a call or alarm) | |
| `removed` | `key` | |
| `battery` | `level` (0–100), `charging` | |
| `media` | `title`, `artist`, `album`, `playing`, `pos`, `dur` (seconds). An empty `title` means nothing is playing. | |
| `ping` | every 30 s; Brim drops a connection after 75 s of silence | |
| `clip` | `text` (at most 256 KiB of UTF-8): put it on the PC's clipboard | `clip` |
| `file` | `id` (u32), `name`, `size` (bytes, at most 2 GiB): may I send this? | `file` |
| `file_end` | `id`: that was all of it | `file` |
| `file_cancel` | `id`: giving up | `file` |
| `settings_get` | send Brim's settings now, and again after every change | `settings` |
| `set` | `id` (a row's id), `value` (a switch's wanted state 1/0, a choice's option index, or a slider's value) | `settings` |
| `make_primary` | make this phone the primary one | `primary` |

### Brim → phone

| `t` | Fields | Needs |
|---|---|---|
| `welcome` | `name` (the PC's name); `v` and `caps` only to a phone that sent `caps` | answer to `hello` |
| `caps` | `caps`: Brim's list changed (Share clipboard was switched) | phone sent `caps` |
| `dismiss` | `key`: cancel it on the phone | |
| `open` | `key`: fire its content intent | |
| `action` | `key`, `i` (the button), `text` (the typed reply, or empty) | |
| `media_cmd` | `c`: `toggle`, `next` or `prev` | |
| `pong` | the answer to `ping` | |
| `clip` | `text` (at most 256 KiB): put it on the phone's clipboard | `clip` |
| `file_ok` | `id`: go ahead | `file` |
| `file_no` | `id`, `why`: refused or failed; any partial file is gone | `file` |
| `file_done` | `id`: it's on the shelf | `file` |
| `primary` | `on` (this phone is the primary), `count` (phones paired). Sent after `welcome`, to every phone after a new pairing, and whenever the primary changes. | `primary` |
| `settings` | `sections`: `[{name, rows}]`; each row has `k`: `group` (`label`), `info` (`label`, `note`), `switch` (`id`, `label`, `note`, `on`), `choice` (… `options`, `index`) or `slider` (… `min`, `max`, `step`, `value`). Sent after `settings_get` and after every change while that connection lasts. | `settings` |

### Files

The phone sends `file`; Brim answers `file_ok` or `file_no`. After `file_ok` the phone sends chunks in
order from offset 0, then `file_end`, and Brim answers `file_done` or `file_no`. Either `file_cancel`
or a dropped connection ends the transfer, and Brim deletes the partial file.

## Rules

- Strings are UTF-8. Unknown fields are ignored.
- Clipboard text is cut at a character boundary to fit 256 KiB, never mid-character.
- Brim keeps up to 4 paired phones, each connected at once. Pairing another one past that drops the
  oldest that isn't the primary. A newer connection from the same phone replaces its older one;
  other phones stay connected. "Forget phone" drops every pairing.
- One phone may be the primary (#66). A phone without the `primary` cap still works alongside the
  others; it just never hears which one is primary.
- Keys at rest: Brim's private key and pair keys are sealed with DPAPI; the phone's are sealed by a
  key that never leaves the Android Keystore.
