# Changelog

Newest first. Each entry says what changed on the wire and which caps it added.

## Message protocol 2, frozen 2026-10-30

The protocol becomes its own spec (`spec.md`, #82), ahead of the Android app's own repository (#65).
Nothing on the wire changed. It's frozen as stage 2, the control centre and several phones (#66) built it:

- Caps: `reply`, `clip`, `file`, `settings`, `primary`.
- Recorded as the code has it, where the design notes had drifted: the phone's `hello` has no
  `app` field, and "nothing playing" is a `media` with an empty `title`.
- `reply` is listed by both sides but doesn't gate anything yet (`caps.md`).

## Message protocol 2, 2026-10-28 and 29

Stage 2 (#40): `v` and `caps` in `hello` and `welcome`; `caps`; `clip`; files (`file`, the chunk
frame, `file_end`, `file_cancel`, `file_ok`, `file_no`, `file_done`); `action` with typed text. The
control centre (#56) added the `settings` cap: `settings_get`, `set`, `settings`. Several phones (#66)
added the `primary` cap: `make_primary`, `primary`; Brim now keeps up to 4 phones instead of one.

## Message protocol 1, 2026-10-27

Stage 1 (0.5.0): the pairing link, the handshake (`v` 1), `hello`, `welcome`, `notif`, `removed`,
`battery`, `media`, `ping`, `pong`, `dismiss`, `open`, `action`, `media_cmd`.
