# Prompt: local USB output ("This computer")

Add a "This computer" output to the Cacofone streamer: the USB audio device on
the machine that runs the program shows up in the list of speakers, next to the
DLNA/UPnP renderers, and plays radio stations through ALSA on Linux, bit-perfect
whenever the device allows it.

Read first: `ARCHITECTURE.md`, and `docs/local-usb-output-findings.md` (the
measurements and their sources). This prompt only repeats what you need to act.
Where the two disagree, this prompt is newer: the findings page was written
before the code below existed.

## What the code already gives you (checked against the tree)

- `symphonia` 0.6.1 is already a dependency of `crates/core` (features `flac`,
  `ogg`, `mp3`, `aac`), and `MPL-2.0` is already allowed in `deny.toml`. Do not
  add a decoder and do not reopen the decoder choice.
- `stream::decode::PcmDecoder` already turns any station (FLAC, Ogg FLAC, MP3,
  AAC) into interleaved stereo `f32` at one output rate (rubato resampler; a
  stream already at that rate is not touched, so 24-bit stays exact). Chained
  songs and tags are handled there.
- `stream::live::Live` already connects, decodes, reconnects with growing waits,
  and fills a `Fifo` counted in seconds. `FormatPolicy::Native { max }` picks
  the station's own rate and depth up to `max` (`OutputFormat::native`).
- `OutputFormat::encode` writes little-endian integers, and 24-bit is 3 bytes
  per sample: that is exactly ALSA's `S24_3LE`, and 16-bit is `S16_LE`. A local
  sink can read the same `Fifo` chunks (bytes, duration, track) that the relay
  sends to a speaker; no new decode path is needed.
- Every DLNA renderer is now played an endless WAV from `PcmRelay`; the old
  FLAC rewrapper path is no longer how speakers are fed. The relay, `PcmSession`,
  lag tracking and hand-off exist for the network case only. Leave them alone.

## Chosen design: the local device answers the same actions as a speaker

Every control path goes through one function, `Soap::action(name, arguments)` in
`crates/core/src/upnp/control.rs`, shared by `AvTransport`, `RenderingControl`
and `ConnectionManager`. Today it sends SOAP over HTTP. The local device is a
`Renderer` whose `Soap` is answered in the same process by the local backend:
`SetAVTransportURI`, `Play`, `Pause`, `Stop`, `GetTransportInfo`,
`GetPositionInfo`, `Get/SetVolume`, `Get/SetMute`, `GetProtocolInfo` (about 11
actions, answered with small XML strings that the existing `field()` reader
parses). Nothing above that function changes.

Audio path: station -> `Live` (decode, resample) -> `Fifo` -> `PcmRelay` ->
loopback HTTP -> local sink (reads the WAV header, then the samples) -> ALSA. The
loopback hop costs microseconds and keeps the relay, its silence-on-gap, the
buffer meter, `FreshStart` switching, `restart()`, the lag measurement and
`SignalPath` working as they are.

Rejected: a second kind of renderer in `Player` (an enum over `Vec<Renderer>`
plus a parallel local session). It touches about 12 files and 400 to 600 lines
and copies `PcmSession`'s switch, restart, lag and signal-path logic. If the XML
round trip is disliked, the fallback is to make `AvTransport`, `RenderingControl`
and `ConnectionManager` enums with a local variant: about 100 lines in
`control.rs` instead of 45, call sites still unchanged.

### Reused unchanged

`Player` and all of `player/*` except one function in `effects.rs`;
`PcmSession`, `PcmRelay`, `LagTracker`, `Live`, `Fifo`, `PcmDecoder` (with its
resampler); `SignalPath` (it already says converted/bit-perfect and rate/depth);
`FormatCaps` (manual ceiling, saved per uuid in the config file);
`SavedRenderer {name, uuid, location}` (the location is `local:<card id>`, so no
new field and old files still load); `Command`s and `Msg`s; the CLI, TUI and web
front ends (the device is just another renderer in their list); `HandoffMode`
(`FreshStart` is forced for the local device, see rules).

### New things that do not exist today (and why each is needed)

1. `Renderer::modes: Option<Arc<[OutputFormat]>>`: the exact (rate, depth) modes
   the device opens, read from the probe. `None` for every UPnP speaker. Needed
   because `FormatCaps` is a rectangle (one maximum rate, one maximum depth) and
   cannot say "24-bit only at 48 and 96 kHz". It is also the marker for "local"
   (`Renderer::is_local()`, one line).
2. `FormatPolicy::Native { max, modes }` and `OutputFormat::native_in(rate, bits,
   max, modes)`: the rule that picks what a station is decoded to. The station's
   own format if the device has that mode (a 16-bit station at a rate where only
   a 24-bit mode exists counts as taken: the sink pads it with zeros, lossless);
   otherwise the fallback rule under the decisions. `OutputFormat::native` stays as it
   is for speakers.
3. `upnp::LocalControl`: a trait of one method, `action(&self, name, args) ->
   Pin<Box<dyn Future<Output = Result<Vec<u8>, ControlError>> + Send>>`, written
   by hand (no `async-trait` dependency). `Soap` holds an `Option<Arc<dyn
   LocalControl>>`. It lives in `upnp` so that layer 1 does not use a higher layer.
4. New module `local` (Linux only), in a new layer between `upnp` and `renderer`:
   `LAYERS` in `tests/layers.rs` gets one entry.
5. The device identity: uuid `local-<usb id>` (for example `local-1234-5678`),
   address `127.0.0.1` (the relay must bind to it), location `local:<card id>`.

### Rules the local handler must keep (each one has a reason in the code)

- `GetProtocolInfo` answers `audio/wav` only: then `plays_directly` is false
  without any change, and `prepare()` is satisfied.
- Force `HandoffMode::FreshStart` and `direct = false` for a renderer that
  `is_local()` (about 5 lines in `Renderer::prepare`). A format change means the
  device is reopened, which is a short gap, the same as a speaker's fresh start.
  `SetNextAVTransportURI` answers with a fault so that nothing waits for it.
- Never learn a ceiling from a failure: pass a throwaway `FormatCaps::new()` as
  the session's `Learning` caps for a local renderer, and set `lower = None` in
  `start_pcm` when `modes` is set. The saved ceiling is read as usual (`step_for`),
  so the manual ceiling works; a device that is busy fails with its error and
  does not lower anything.
- Volume: the device has 16 steps, the player 100 and steps of 1. A change request
  that rounds to the current hardware step must still move one step in the
  requested direction, or six key presses do nothing. Mute stores the level and
  sets 0 (the device has no mute switch).
- Pause stops writing and drops what is queued in ALSA; resume goes through
  `session.restart()`, which already stops and reconnects from live. That is the
  live-radio rule, with no new code.
- `GetPositionInfo` reports `RelTime` from frames played minus `snd_pcm_delay`,
  in whole seconds (`parse_clock` drops fractions, and `LagTracker` uses whole
  seconds). `DEFAULT_LAG` (8 s) is shown until five readings exist: harmless for
  a local device, but check that the screen does not mislead.
- Clock drift needs no new code: it is the same problem as for a speaker. The
  relay sends silence when `Live` runs dry and the station waits when the `Fifo`
  is full. Open question 2 below is therefore closed unless a hardware test shows
  an audible problem.

### Size of the change

Existing code, about 175 lines in about 13 files (nothing in `player/mod.rs`,
`messages.rs`, `playback.rs`, `signal.rs`, `config.rs`, `cli`, `tui` or `web`):

| File | Change | Lines |
|---|---|---|
| `core/Cargo.toml` | `alsa` dependency in a Linux-only target table | +3 |
| `core/src/upnp/control.rs` | `Soap` local variant and dispatch in `action()`, `AvTransport::local`, `RenderingControl::local`, `ConnectionManager::local` | +45 |
| `core/src/upnp/mod.rs` | export `LocalControl` | +2 |
| `core/src/renderer.rs` | field `modes`, `is_local()`; `renderers_of` sets `None` | +8 |
| `core/src/session.rs` | `prepare()` forces FreshStart/no direct; `start_pcm` no step-down and throwaway caps for local; pass `modes` to `load`, `live_config`, `PcmSession` | +30 |
| `core/src/stream/live.rs` | `FormatPolicy::Native` gains `modes`; `format_for` uses `native_in` | +12 |
| `core/src/stream/pcm.rs` | `OutputFormat::native_in` and its tests | +25 |
| `core/src/player/effects.rs` | `Scan` appends `local::devices()`; `Connect` routes a `local:` location to `local::find()` | +20 |
| `core/src/lib.rs`, `core/tests/layers.rs` | `pub mod local` (cfg linux), one layer entry | +3 |
| test fixtures (`player/tests.rs`, `effects/tests.rs`, `tui/app/tests.rs`) | `modes: None` in three `Renderer { .. }` literals | +3 |
| `.github/workflows/ci.yml`, `README.md`, `ARCHITECTURE.md` | apt step, docs | +25 |

New code, about 950 lines of code and 500 of tests, all in `core/src/local/`:
`mod.rs` (device list, builds the `Renderer`, about 120), `probe.rs`
(`/proc/asound` discovery, mode list, about 150), `handler.rs` (the actions and a
small state machine, about 250), `sink.rs` (loopback HTTP read, WAV header, ALSA
write thread, 16-in-24 padding, about 250), `mixer.rs` (about 80), a fake sink for
tests (about 100). Plus `upnp/local.rs` for the trait (about 40).

## Hardware facts (measured 2026-12-05 on this machine)

Headphones on USB-C, ALSA card `USB`, `hw:CARD=USB,DEV=0`, USB id 1234:5678,
full speed (12 Mbit/s). `/proc/asound` currently lists three cards
(`Generic`, `Generic_1`, `USB`), so the card number can change: find it by name
or id, never hard-code `card3`.

- Playback modes: `S16_LE` stereo at 48, 44.1, 32, 22.05, 16, 8 kHz; `S24_3LE`
  stereo at **96 and 48 kHz only**. No 24-bit at 44.1, nothing at 88.2 or 192.
- `hw:` never converts, and refuses what it does not declare, so a refusal is
  detectable. The exact ALSA error text for a refused mode was not captured:
  capture it and match on it.
- The driver limits the buffer by bytes (96 kHz gave 131072 frames, 48 kHz gave
  96000): request a size, read back what was granted.
- 16-bit audio at 48 or 96 kHz may ride in the 24-bit mode zero-padded, losslessly.
- Volume: mixer control `PCM`, playback, 0 to 15, joined. Hardware volume keeps
  the samples untouched. Software gain does not, so do not use it by default.
- Of the 120 stations: 104 play bit-perfect as they are (16/44.1: 56, 16/48: 24,
  24/48: 21, 24/96: 3). 16 need a fallback: 9 at 24/44.1, 5 at 24/192, 1 at
  16/192, 1 at 16/88.2. Re-count against the current playlist before relying on
  these numbers; the list has changed since.
- Dropouts seen with ffmpeg on one 24/44.1 stream were most likely the network
  (ffmpeg keeps no cushion). So: fill the buffer to the start delay before
  opening the device, and on a real underrun pause and refill once instead of
  stuttering.

### What is plugged in (checked 2026-12-10)

Both are connected now. The headphones is card 4, id `USB_1`, usbid `1234:5678`, full
speed, with exactly the modes measured on 2026-12-05 (`S16_LE` stereo at 48, 44.1,
32, 22.05, 16, 8 kHz; `S24_3LE` stereo at 96 and 48 kHz). It was card 3 with id
`USB` before: the number and the id both changed after a replug, which confirms
that only the usbid is stable. It also declares a mono capture mode; ignore it.

The other USB audio card is a dock: card 1, id
`USB`, usbid `17e9:6015` ("ThinkPad Hybrid USB-C with USB-A", DisplayLink), whose
`stream0` declares `S16_LE` at 48 kHz only, in a 6-channel and a 2-channel mode.
Consequences for the design:
- The ALSA id `USB` is not unique and card numbers move (the headphones were card
  3, card 3 is now `acp`). Identify a device by its `usbid` (and the bus path when
  two have the same one), never by id or number. This is why the uuid is
  `local-<usbid>`.
- A device may declare several channel counts. Always ask for 2 channels, and
  list only devices with a 2-channel playback mode.
- The dock is a second, free test fixture: a device with only one mode, where
  every station other than 16/48 must become 16/44.1 or be refused. 44.1 kHz is not
  in its list, so its fallback cannot be 16/44.1. The probe must
  check that the fallback mode exists, and otherwise use the device's best 16-bit
  mode (here 16/48). Treat 16/44.1 as the preferred fallback, not as a mode every
  device has. (the headphones does have it.)
- Save both `stream0` files as test fixtures; the headphones one is in the findings page
  and in this prompt.

## Decisions already taken (do not reopen)

- **Fallback rule for a station the device cannot take as it is** (decided
  2026-12-10, replaces "always 16/44.1"): never raise the rate; take the highest
  rate the device has that is not above the station's; keep 24 bits when the device
  has a 24-bit mode at that rate, otherwise use 16 bits. A 16-bit station at a rate
  where only a 24-bit mode exists is taken as it is (zero padding, lossless). If the
  device has no mode at or below the station's rate, use its lowest. The floor,
  16/44.1 where the device has it, is only what this rule ends in, not a rule of its
  own. On the headphones this gives: 24/192 -> 24/96, 16/192 -> 16/96, 24/176.4 -> 24/96,
  24/88.2 -> 24/48, 16/88.2 -> 16/48, 24/44.1 -> 16/44.1 (same rate, depth cut).
  On the dock (16/48 only): everything becomes 16/48. The screen says "converted"
  whenever the rule changes anything, and a conversion never lowers the device's
  stored ceiling.
- Output seam: the player writes into a buffer counted in seconds; backends read
  from it. ALSA (blocking write thread, `alsa` crate, Linux only) now; AAudio or
  other callback backends later. Device discovery sits behind a trait; Linux reads
  `/proc/asound`. Nothing in the player touches ALSA types.
- Live radio: pause then resume drops the buffer, reconnects, rebuffers (the
  start delay) and plays from the live point. Never replay or resume from the
  exact position. Show the rebuffering (spinner, buffer meter) as for a speaker.
- Volume defaults to the device's `PCM` control, never software gain.
- Bluetooth is out of scope (no controller on this machine, not lossless).
- `libasound2-dev` is **not installed** here. I install it myself with
  `sudo apt install libasound2-dev`; tell me when you need it. CI
  (`.github/workflows/ci.yml`) has no apt step yet and needs one.
- Android is a later, separate piece of work. Only keep the seam clean:
  no ALSA or `/proc` use outside Linux-only code.

## The process (what the person experiences)

Principle: hearing sound, and so knowing the speaker works, comes before quality.
A 24/192 stream that never starts is worse than a 16/44.1 stream that plays. Once
sound works, quality still matters: the ceiling is raised afterwards, never at the
cost of silence.

```
Speaker chosen
  -> Ceiling saved for it?
       no  -> play at 16/44.1 (safe; 16/48 on a device without 44.1)
       yes -> play at the ceiling (best quality it takes)
                refused -> fall back by the rule (floor 16/44.1)
  -> Sound plays
  -> Later, in the background: raise the ceiling one step, save what works
```

Rules:
- The first start on an unknown device is 16/44.1. The screen says "safe mode"
  and shows the format.
- Raising the ceiling happens after sound plays, for example at the next station
  start, one step at a time. Each step that works is saved (`learn_cap`); a
  refused step only stops the climb. It never interrupts audio that is playing.
- A refusal at the ceiling drops that station to the fallback and keeps playing, and
  the screen says "converted". It does not lower the stored ceiling.
- A known device starts at its saved ceiling, or at the one the person set by hand.
- The local USB device skips the question: its probe reads the exact mode list, so
  it goes straight to the best exact mode, and applies the fallback rule only to
  stations it cannot take. No trial and error, no wait.

Scope: this prompt builds the process for the local device. Network speakers do
the opposite today (`Renderer::start_pcm` starts at the top of `LADDER` and steps
down after each refusal, about a second each plus retries). Changing that to the
process above is a **separate follow-up**, not part of this task. Do not touch
`start_pcm` here; note in your report what the follow-up would change.

## Tasks (in this order; each step compiles and passes tests before the next)

1. The seam, no hardware: `upnp::LocalControl`, the `Soap` local variant, the three
   `::local` constructors, `Renderer::modes`/`is_local()`. Test: a fake
   `LocalControl` plus a fake sink makes a `Renderer` play a fixture station through
   a real `PcmSession` and `PcmRelay` on loopback; pause, resume, switch and stop
   work; the bytes the sink receives equal the samples (bit-perfect check).
2. The format rule: `OutputFormat::native_in`, `FormatPolicy::Native { modes }`,
   `start_pcm`/`prepare` rules (FreshStart, no learning, no direct). Tests: with the
   headphones mode list, 16/44.1, 16/48, 24/48, 24/96 and 16/96 (padded) stay as they are;
   24/192 -> 24/96, 16/192 -> 16/96, 24/88.2 -> 24/48, 16/88.2 -> 16/48,
   24/44.1 -> 16/44.1. With the dock's list every station becomes 16/48.
3. Discovery and probe from `/proc/asound`, behind a trait, tested against copies of
   real `stream0` files stored as fixtures (the headphones one first). Decide what to list
   (open question 3), the id, the name.
4. ALSA sink and mixer (needs `libasound2-dev`): request the buffer and read back what
   was granted; capture and match the exact error text of a refused mode; volume
   rules above. Manual test on the headphones with the three stations from "Done
   when", reading `/proc/asound/card*/pcm0p/sub0/hw_params` while they play.
5. Wiring: `effects.rs` `Scan` and `Connect`, the saved renderer round trip, the
   manual ceiling for a local uuid. Check how the TUI and web show address
   `127.0.0.1` and decide whether to hide it for a local device (cosmetic, 3 lines).
6. Docs and CI: `ARCHITECTURE.md` (new module and layer), README, apt step in CI.

## Before you start (blockers and checks)

- `sudo apt install libasound2-dev` is needed before step 4 only (steps 1 to 3 and
  all tests build without it if the `alsa` code sits behind the Linux target table
  and the fake sink). Ask me when you reach step 4.
- Add the `alsa` crate with `cargo add` (take the current version), then run
  `cargo deny check`: its licence and its few dependencies must pass `deny.toml`.
- Spike first, in step 1, three things the plan assumes and nobody has run:
  (a) `PcmRelay::start` binds and serves on `127.0.0.1` when the "renderer" address
  is loopback; (b) `play_stream_meta` against the local handler reaches `PLAYING`
  without the 300 ms poll making the start feel slow; (c) `didl_for` and
  `logos::for_renderer` behave with the dummy `http://127.0.0.1/` URL the local
  `Soap` needs. If (a) fails, stop and tell me: the design changes.
- `StreamClient` (stream/client.rs) is the HTTP client to reuse for the sink's
  loopback read; do not add another.

## Open questions (ask me, with one recommendation each)

1. Is the cut from 24 to 16 bits (only 24/44.1 stations on the headphones) plain rounding, as `OutputFormat::encode` does for
   every speaker today, or dithered? Recommendation: plain rounding, the same as the
   speakers, so one rule for the whole program. Rates that are not a clean step to
   44.1 kHz (48, 88.2, 96, 176.4, 192) go through the resampler that already exists
   in `stream::decode`.
2. (Closed unless a hardware test shows a problem.) Clock drift is handled the same
   way as for a speaker: silence when `Live` runs dry, the station waits when the
   `Fifo` is full.
3. What is listed: recommendation is one entry per USB audio playback card (a card
   with a `usbid` file under `/proc/asound/cardN/`), named after the card, so the
   onboard analog and HDMI outputs are not offered. When the web server runs on
   another machine than the one the person sits at, "This computer" means the
   server's computer: label the entry with the host name.

## Done when

- "This computer" is chosen like any speaker and survives a restart.
- A 16/44.1 station, a 24/48 station and a 24/96 station play bit-perfect on the
  headphones and the screen says so (check `/proc/asound/card*/pcm0p/sub0/hw_params`
  while playing).
- A chained stream changes song with no gap beyond the stream's own.
- Pause then resume rebuffers from live.
- On a device with no saved ceiling, the first station plays at 16/44.1 and the
  ceiling is raised afterwards without a break in the audio.
- The local device has a manual ceiling like a speaker, and a station that the
  device refuses never lowers the stored ceiling of the device.
- `cargo fmt`, `cargo clippy`, `cargo deny` and `cargo test` pass, including
  `tests/layers.rs`, with no hardware present.
