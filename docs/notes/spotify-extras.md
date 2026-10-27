# Spotify extras: notes

Mehdi asked for Spotify's queue, repeat modes and library. Which parts need Spotify's Web API (and
so a sign-in), and which go through Windows' media controls (GSMTC) like the rest of the media
page?

## Repeat and shuffle: through GSMTC, no sign-in (built into core Brim)

GSMTC has both:
- reading: `PlaybackInfo.IsShuffleActive`, `PlaybackInfo.AutoRepeatMode` (none, track or list);
- whether they can be changed: `PlaybackInfo.Controls.IsShuffleEnabled`, `IsRepeatEnabled`;
- changing: `Session.TryChangeShuffleActiveAsync(bool)`, `TryChangeAutoRepeatModeAsync(mode)`.

They're now in core Brim (`media.rs`, `Hit::Shuffle` / `Hit::Repeat`). The media page shows:
- shuffle before Prev;
- repeat after Next (it cycles off, list, track; a "1" glyph for track);
- both only when the player says they can be changed.

The lyrics switch moves out one place when repeat is shown. Like play and pause, a click flips the
icon at once, and the next poll confirms it.

Whether Spotify's desktop app reports these through GSMTC depends on its version. Players that
report `IsShuffleEnabled = false` simply get no buttons. Tested so far: built and unit-tested only.
Check with Spotify playing (see "Open").

## Queue, reordering and library: Web API with a sign-in (an add-on)

None of these exist in GSMTC. They need the Spotify Web API:

| Feature | Endpoint | Scope |
|---|---|---|
| See the queue | `GET /v1/me/player/queue` | `user-read-playback-state` |
| Add to the queue | `POST /v1/me/player/queue?uri=` | `user-modify-playback-state` |
| Reorder the queue | not in the API; only "add next" exists | |
| Like the current song | `PUT /v1/me/tracks?ids=` | `user-library-modify` |
| Library / playlists | `GET /v1/me/tracks`, `GET /v1/me/playlists` | `user-library-read`, `playlist-read-private` |
| Play a playlist | `PUT /v1/me/player/play` with `context_uri` | `user-modify-playback-state` |

Shape:
- A **`spotify` add-on** (`addons/spotify`, off by default), so the sign-in, the token and the
  network calls stay out of Brim:
  - sign-in: authorization code with PKCE, no client secret;
  - the redirect goes to a loopback port (`http://127.0.0.1:<port>/callback`) that the add-on
    listens on for the one request;
  - the refresh token is kept in its own folder, encrypted with DPAPI (`CryptProtectData`).
- Modifying the player needs **Spotify Premium**. On a free account the add-on says so in
  `status`, and the read-only parts (queue, library) still work.
- Spotify's developer terms require registering an app (a client id). That's Mehdi's account and
  decision.
- Showing the queue and library needs a richer panel than `show` (a list you can scroll and
  click). That's a new message type for protocol version 2, e.g. `panel` with rows, and an
  `action` for each row. Until then the add-on can offer "Like this song" and "Add to queue…" as
  `show` buttons when a track starts.
- Reordering isn't possible through the API at all. The closest is removing and adding again,
  which also isn't offered. Say so instead of faking it.

## Open

- Live check of shuffle and repeat with Spotify, and with a browser tab (YouTube Music in Edge
  reports them).
- Whether the buttons fit in the narrower Sun shape (the media page there is the same layout, so
  probably).
