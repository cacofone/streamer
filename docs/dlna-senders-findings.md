# How open-source DLNA senders start playback

This page records how well-known open-source programs start a stream on a DLNA/UPnP renderer and serve it, read from their source code on 2026-12-11. It was written to check [play-flow-proposal.md](play-flow-proposal.md) against what others do. It is a record of what their code does, not of how well it works on real renderers.

Everything below was **read in source** unless marked otherwise. Where a file could not be read, the gap is named in *What was not read*.

## The projects

| Project | Language | What it does | Closest to this program because |
| --- | --- | --- | --- |
| [swyh-rs](https://github.com/dheijl/swyh-rs) | Rust | Streams the PC's audio as live WAV, RF64, LPCM or FLAC | Same language, same endless-WAV idea |
| [AirConnect](https://github.com/philippe44/AirConnect) (airupnp, with libraop) | C | Bridges AirPlay to UPnP renderers, live | Live stream to many renderers, Sonos included; widely used |
| [pulseaudio-dlna](https://github.com/masmu/pulseaudio-dlna) | Python | Streams PulseAudio output live | Live stream, renderer workarounds (no longer maintained) |
| [go2tv](https://github.com/alexballas/go2tv) | Go | Casts files and streams to TVs | Most error handling of the set |
| [async_upnp_client](https://github.com/StevenLooman/async_upnp_client) with Home Assistant `dlna_dmr` | Python | Control point library and media player | Most careful wait before `Play` |
| [Jellyfin](https://github.com/jellyfin/jellyfin-plugin-dlna) PlayTo (plugin, master; and v10.8.13) | C# | Media server that plays to renderers | Most recent rework of the start, with reasons in comments |

## How each one starts playback

| | Stop first | Between `SetAVTransportURI` and `Play` | After `Play` | Retries | Call timeouts |
| --- | --- | --- | --- | --- | --- |
| swyh-rs | Always (comment: fault 705, transport locked, on some devices) | Sleeps 100 ms (comment: the renderer sends a `HEAD` request first) | Nothing: no state read, answers ignored | None | 10 s per request, 4 s to connect |
| AirConnect | No | Nothing: `Play` is queued until the `SetAVTransportURI` answer arrives | Reads the state every 0.5 s for as long as it plays; no limit on `TRANSITIONING` | None | Library defaults |
| pulseaudio-dlna | No | Reads the state every 1 s for up to 10 s; sends `Play` only if `STOPPED` or unknown, not if already `PLAYING` | Nothing | None | 10 s |
| go2tv | No | Nothing | Nothing in the start (events afterwards) | `SetAVTransportURI` 2×; on 701: `Stop`, then `SetAVTransportURI` again | 20 s; **45 s for `Play`** (LG webOS answers only after probing the media); after a `Play` timeout, `PLAYING` or `TRANSITIONING` counts as success |
| Home Assistant | If `Stop` is an allowed action | Waits until `Play` is in `CurrentTransportActions`, reading every 0.25 s for up to 5 s; skips `Play` if the renderer already plays the new address | Nothing | None | up to 30 s for transport actions (comment: renderers may answer `Play` only once playback has started) |
| Jellyfin (master) | Always, then reads the state every 0.1 s until not `PLAYING` or `TRANSITIONING`, up to 3 s | Clears the next address (`SetNextAVTransportURI` empty) before `SetAVTransportURI`; 50 ms; then `Play` with errors ignored; then 1 s settle | Polls on a timer; ignores `STOPPED` for 30 s after a start | None | not in the files read |

Common ground:

- **Nobody watches for "did it start" with a limit.** No project has a watchdog for a renderer that stays loading or never fetches. AirConnect polls without limit; the others send `Play` and move on.
- **Nobody retries much.** Only go2tv retries, and only `SetAVTransportURI`. No project steps down a format.
- **Fault 701 is handled only by go2tv** (`Stop`, then set the address again). Fault 705 is named by swyh-rs and Jellyfin as the reason to `Stop` first.
- **Short fixed pauses are common**: 50 ms, 100 ms, 1 s. Home Assistant and Jellyfin (stop wait) poll instead.

## How each one serves a live stream

| | `Content-Length` | Chunked | `transferMode.dlna.org` | `contentFeatures.dlna.org` | Endless WAV header | `HEAD`, `Range` | Burst on connect |
| --- | --- | --- | --- | --- | --- | --- | --- |
| swyh-rs | Option: none, u32 max, u64 max | Option | `Streaming` | not sent | sizes `u32::MAX` (RIFF) and `u32::MAX - 36` (data); RF64 option | `HEAD`: 200, length 0; `Range` into the header: 206, past it: 200 from the start | Option `buffering_delay_msec` holds the response, so audio queues and goes out at once |
| AirConnect | Default none (HTTP/1.0, `Connection: close`); options: `INT_MAX`, chunked, a value | Option | `Streaming` | Only when the request asks (`getcontentFeatures.dlna.org`) | not read | `HEAD`: headers only; `Range`: 206 (for Chromecast) | Yes: silence up to the set latency, and on reconnect the first 2 MB again |
| pulseaudio-dlna | None; 100 GiB fake for some speakers (MP3/Ogg) | No | `Streaming` | Always | not read | `HEAD`: headers only; `Range`: 206 without `Content-Range` | No |
| go2tv | Go defaults for streams | Go defaults | yes | Only when the request asks | none | Files: full `Range`; streams: 200 | No |

`DLNA.ORG_FLAGS` sent in the `protocolInfo` of the metadata, decoded (bit names from the DLNA guidelines):

| Project | Value | Says |
| --- | --- | --- |
| AirConnect | `0d500000…`, `DLNA.ORG_OP=00` | the stream grows at both ends (live), streaming transfer, background transfer, DLNA 1.5; no seeking |
| swyh-rs (WAV) | `03700000…`, `DLNA.ORG_OP=01` | streaming, background transfer, connection stalling allowed, DLNA 1.5, the RTSP pause bit; byte seeking offered |
| swyh-rs (FLAC) | `01700000…`, `DLNA.ORG_OP=01` | as WAV without the RTSP pause bit |

The `DLNA.ORG_PN` profile: `LPCM` for `audio/L16` (swyh-rs, AirConnect), `WAV` for WAV (swyh-rs), none for WAV and FLAC (AirConnect).

Other measures for particular renderers:

- **Some speakers:** `x-rincon-mp3radio://` in front of the address so it treats the stream as radio and does not wait to fill a large buffer (AirConnect); a fake `Content-Length` (pulseaudio-dlna).
- **Some televisions:** a second, differently escaped DIDL when the first is refused (go2tv).
- **Some televisions:** `Play` may take tens of seconds to answer (go2tv).
- **Some receivers:** switch the receiver to its network input through its own web API first (pulseaudio-dlna); a wrong port in the description (swyh-rs).
- **Renderers that start by themselves** after `SetAVTransportURI` and then refuse `Play` (Home Assistant, pulseaudio-dlna, Jellyfin comments).
- **Players that reject an unknown length, or claim HTTP/1.1 and reject chunked:** the reason for the `Content-Length` and chunking options (AirConnect, swyh-rs).

## What this means for the proposal

The proposal already does more than any of these programs: none has a limit on the whole start, a watch for a renderer that never fetches, or a lower format. Seven of their measures are worth taking over:

1. **`Play` may answer late.** Home Assistant and go2tv both say renderers can answer `Play` only once playback starts, some televisions after many seconds. The proposal's 1 s call timeout must not make a late `Play` answer an *Error*: when `Play` times out, `wait_for(PLAYING)` should go on, as go2tv does.
2. **A better "loaded" signal.** Home Assistant waits until `Play` is in `CurrentTransportActions` (`GetCurrentTransportActions`). Where a renderer offers that action, it says exactly whether `Play` will be accepted, which is better than "not `TRANSITIONING`". The state remains the fallback.
3. **Do not send `Play` to a renderer that already plays.** Some start by themselves after `SetAVTransportURI`, and some answer `Play` with a fault then. Check the state before the first `Play` (pulseaudio-dlna, Home Assistant).
4. **Clear the next address before a new start.** This program uses `SetNextAVTransportURI` for gapless songs. A renderer left with a queued next address can jump to it when the transport starts (Jellyfin). *Make ready* should clear it.
5. **705 like 701.** "Transport is locked" is what a renderer that is still playing answers (swyh-rs, Jellyfin). *Make ready* sends `Stop` for it, and a 705 to `SetAVTransportURI` should lead to `Stop` and one more try, as go2tv does for 701.
6. **Say the stream is live.** AirConnect's flags declare a live, non-seekable stream (`DLNA.ORG_OP=00`, flags `0d50…`); a renderer that believes it can seek may probe with `Range` requests first. What this program's relay sends today has not been checked yet.
7. **Start the renderer before the station buffer is full.** AirConnect sends silence at once on connect, up to the set latency. The renderer can then load and start while the station is still filling, instead of after. For the 15 s budget this is the biggest possible saving, at the cost of a moment of silence before the station.

## What was not read

- LMS-uPnP (squeeze2upnp), which has more stream options (`stream_length`, `flow` mode and others); libraop's encoder (the WAV header and MIME type of AirConnect).
- pyupnpv2, which holds pulseaudio-dlna's SOAP calls, metadata and timeouts; its encoders.
- go2tv's `utils` package, which builds its `contentFeatures` and flags.
- async_upnp_client's `const.py` (the exact transport timeout) and the last part of `profiles/dlna.py`.
- Jellyfin's HTTP client and its DIDL and content-features builders.
- Not looked at: Rygel and GUPnP tools, Kodi (Platinum), VLC's DLNA output, gmrender-resurrect and upmpdcli (renderers), BubbleUPnP (not open source).
