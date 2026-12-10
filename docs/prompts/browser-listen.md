# Prompt: listen in the browser ("This device")

Let a person open the streamer's web page on a phone (or any other browser), choose
a station, and hear it on that device's own speaker or headphones. The server
sends the station's own audio, unchanged where possible, so the quality is the
station's, not a copy decoded and re-encoded on the server.

This is a separate piece of work from `local-usb-output.md`. It does not touch the
player, the relay or the renderers, and the two can be built in either order.

## Why it is not "the quality the server selected"

The server's quality ceiling (`FormatCaps`, `LADDER`, the manual limit) exists to
fit what a speaker takes, and the relay decodes and re-sends everything as an
endless WAV. A browser is not a speaker on that list. For the browser the goal is
the station's own format (FLAC stays FLAC, MP3 stays MP3), and the ceiling does not
apply. What the phone then does is outside our control: its audio system usually
runs at a fixed rate (often 48 kHz), so a 96 or 192 kHz station is resampled there
and the result is not bit-perfect. The page must not claim otherwise. The best we
can do is to hand the browser the original samples.

## What the code has today (checked against the tree)

- `crates/web` is an axum server (`server.rs`, `router()`); the page is static
  files in `assets/` (`index.html`, `js/player.js`, `stations.js`, `speakers.js`,
  `state.js`). There is no `<audio>` element and no Web Audio code anywhere.
- The routes that change anything are `POST` and need the `REQUEST_HEADER` check
  (`send()`); a `GET` route has no such check. `POST /api/play/{index}` plays
  station number `index` on the chosen speaker.
- The server listens on `127.0.0.1:8080` by default. A phone can only reach it when
  it is started with `--listen 0.0.0.0:8080` (or another LAN address). Nothing is
  asked of the person or checked about who connects.
- The stream the relay serves (`/stream.wav`) exists only while a speaker session
  runs, on the address facing that speaker, as HTTP/1.0 with `Accept-Ranges: none`.
  It is not an endpoint for browsers and this work does not reuse it.
- `stream::StreamClient::get(url)` fetches any station (http and https, redirects).
- `stream::probe` recognises the container (`Container::PlainFlac`, `OggFlac`,
  `OggVorbis`, `OggOpus`, `Mp3`, `Aac`, `Wav`, `Unknown`) and has `mime_types()`.
- `stream::FlacRewrapper` turns an Ogg FLAC stream into plain FLAC without touching
  the samples (`new`, `push(&[u8]) -> Vec<u8>`, `restart`, `info`). Plain FLAC is
  what browsers play. `tests/flac_rewrap.rs` has fixtures, including a chained
  stream.
- `Station` has the container the playlist recorded (`station.container`), but the
  real answer comes from probing the first bytes of the live stream.

## Design

One new `GET` route in the web server, `/listen/{index}`, that answers with the
station's audio as a never-ending response:

1. Look the station up by its number in the playlist, exactly as `/api/play/{index}`
   does. Never take a URL from the request (the server must not become a proxy for
   any address).
2. Fetch it with `StreamClient`, read the first bytes, and decide by container:
   - plain FLAC, MP3, AAC: pass the bytes through unchanged;
   - Ogg FLAC: pass through `FlacRewrapper` and send plain FLAC;
   - Ogg Vorbis and Opus: pass through unchanged as `audio/ogg`;
   - WAV, unknown: answer `415` with a short reason in the body.
3. `Content-Type` from the container, `Cache-Control: no-cache`, no length (chunked),
   no ICY metadata asked from the station.
4. Stop reading the station as soon as the browser disconnects; no listener, no
   upstream connection. Limit the number of listeners at once (default 4) and answer
   `429` above it.
5. If the browser reads more slowly than the station sends, drop the connection after
   a few seconds of no progress instead of buffering without limit. The page
   reconnects.

Where the code goes: the web crate shows and asks, it does not decide (see
`ARCHITECTURE.md`). The rule "which container becomes which bytes and which type"
goes in `core`, in a new `stream::listen` module (layer 0, next to `stream::flac`),
as a function that takes a station URL and returns the content type and a stream of
chunks. `crates/web/src/listen.rs` only turns that into an axum response, enforces
the listener limit and ends it when the client goes. Add the module to `LAYERS`
if the layer test asks.

The page: an output entry "This device" at the top of the speakers list, handled
entirely in JavaScript. While it is chosen, a station card starts the `<audio>`
element (`src="/listen/{index}"`) instead of sending `POST /api/play/{index}`; pause,
stop and the browser's own volume act on the element, and the server's player and
speaker are left alone (a speaker can play something else at the same time, which is
a feature). Before using a station, check `audio.canPlayType(type)`; if it answers
"" show "This browser cannot play this stream" and do not start. On `error` or
`ended` try again after a short wait, at most a few times, then say so. Show what is
sent ("FLAC 24-bit / 96 kHz, as sent by the station") and, in smaller text, that the
device may play it at its own rate.

## Rules and cautions

- Station fetches are made by the server on behalf of whoever can reach the page.
  That is the same trust as the page itself, which has no sign-in. Say so in the
  README next to `--listen`, and do not make `0.0.0.0` the default.
- Do not add a login in this work. If it is wanted later it belongs to the whole
  page.
- A chained Ogg FLAC stream changes song inside one connection. Reuse what the
  rewrapper and its tests already do at a song boundary. If the sample rate or the
  bit depth changes at a boundary, end the response; the page reconnects and the
  browser gets a clean header.
- Browser support is not something to assume. Plain FLAC, MP3 and AAC are widely
  supported; Ogg Vorbis and Opus are not on every phone. Test on the real phone
  and write down what played and what did not in the findings, do not guess.
- The page must keep working when `/listen` is unreachable or the browser has no
  audio support: the entry is simply not offered.

## Size of the change (estimate, to be checked as you go)

| Where | Change | Lines |
|---|---|---|
| `core/src/stream/listen.rs` (new) | container to bytes and type, uses `StreamClient`, `probe`, `FlacRewrapper` | +130 |
| `core/src/stream/mod.rs` | `pub mod listen`, one line in the docs list | +3 |
| `web/src/listen.rs` (new) | the route, listener limit, response, client gone | +90 |
| `web/src/server.rs` | `.route("/listen/{index}", get(listen))`, state for the limit | +8 |
| `web/assets/js` (`player.js`, `stations.js`, `speakers.js`, `state.js`) | the "This device" entry, the `<audio>` element, error text | +90 |
| `web/assets/index.html`, a stylesheet part | the element, the entry | +10 |
| tests | core: fixtures through the new function, chained stream; web: 404, 415, 429, a body that starts with `fLaC` | +250 |
| `README.md`, `ARCHITECTURE.md` | what it does, `--listen`, the trust note | +20 |

Nothing changes in `Player`, `Command`, `Msg`, `PcmSession`, `PcmRelay`,
`Renderer`, `FormatCaps`, the CLI or the TUI.

## Open questions (ask me, with one recommendation each)

1. Where the choice lives: an entry "This device" in the speakers list
   (recommended: it matches how a person thinks about it) or a separate "listen
   here" button on each station.
2. The phone shows the station name only. Song titles need a second reader of the
   same stream and a place to publish them per listener. Recommendation: not in this
   work; make it the follow-up.
3. For a station the browser cannot play (Ogg Vorbis on some phones), a fallback is
   possible with code that already exists: decode with `Live` and send a WAV
   (`OutputFormat::wav_header`). It costs bandwidth and the browser may not take
   24-bit WAV. Recommendation: not in this work; show the message first and see how
   often it happens.

## Done when

- With the server started with `--listen 0.0.0.0:8080`, the page opened on a phone on
  the same network offers "This device", and a FLAC station, an MP3 station and an
  AAC station of the playlist play on the phone.
- For an Ogg FLAC station the response begins with `fLaC` and its samples equal what
  `FlacRewrapper` gives for the same upstream bytes (checked in a test).
- Closing the tab ends the upstream connection within a few seconds (checked with a
  connection counter in a test and by hand).
- The fifth listener gets `429`; a station the code cannot pass through gets `415`
  with a reason the page shows.
- A chained stream plays across a song change without the response ending, unless
  the format changes, in which case the page reconnects.
- The speaker output and the page's other controls behave exactly as before.
- `cargo fmt`, `cargo clippy`, `cargo deny` and `cargo test` pass, including
  `tests/layers.rs`.
