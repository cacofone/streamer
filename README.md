# Cacofone Streamer

Plays music from your home media server to speakers and receivers on your network, using DLNA and UPnP. Part of [Cacofone](https://cacofone.com/streamer/).

## Layout

One Rust core, many front ends.

| Path | What |
| --- | --- |
| `crates/core` | Shared Rust core: discovery, library browsing, playback control |
| `crates/cli` | Command line interface (`streamer`) for Linux, macOS and Windows |
| `crates/tui` | Terminal UI (`streamer-tui`) for Linux, macOS and Windows |
| `apps/android` | Android app |
| `apps/ios` | iOS app |
| `apps/macos` | macOS app |
| `apps/windows` | Windows app |
| `apps/linux` | Linux desktop app |

The native apps use the core through bindings, which are not set up yet.

## Usage

```sh
streamer discover                 # search for 5 seconds, print a table of servers and renderers
streamer discover --long          # also show each device's description URL and server header
streamer discover --json          # one JSON object per line, for scripts
streamer discover --watch         # keep running, print devices as they appear and disappear
streamer discover --type renderer --interface wlp3s0 --timeout 10
```

Options: `--timeout <secs>`, `--type server|renderer|all` (repeatable; `all` lists every UPnP device, for diagnostics), `--interface <name-or-ip>` (repeatable), `--json`, `--watch`. Logs go to stderr (`-v`, `-vv`), so stdout stays clean for scripts.

```sh
streamer stations                          # list the stations of stations/wiim-custom-stations-flac.m3u
streamer play 3 --device wiim              # play station 3 on the renderer whose name contains "wiim"
streamer play "munich vinyl" -d <uuid>     # a station by name, a renderer by UUID
streamer play --device wiim                 # no station: resume; a live stream is loaded again
streamer pause -d wiim                      # play (no station) resumes
streamer stop --device wiim
streamer next -d wiim                       # also: previous
streamer seek 1:30 -d wiim                  # seconds, m:ss or h:mm:ss; not for live streams
streamer volume -d wiim                     # show; `volume 40` sets, `volume +5` / `volume -5` steps
streamer mute -d wiim                       # also: unmute
streamer status --device wiim              # state, station and stream URL (--json for scripts)
```

`--playlist <file>` uses another M3U playlist. The renderer fetches the stream itself, so it needs internet access.

```sh
streamer check                  # look at the real stream of every station: container, quality, bitrate
streamer check 7                # one station
streamer check --update         # also write what was found into the playlist
```

`check` reads the start of each stream, so the container (Ogg FLAC, plain FLAC, MP3, ...) and the format (bit depth, sample rate) come from the stream itself, not from its label. With `--update` the playlist gets the exact format in `tvg-desc` (the bitrate that was there stays, because a few seconds of listening do not measure a lossless stream well) and three attributes per station: `x-container`, `x-status` (`ok`, or why the stream could not be checked) and `x-checked` (the date).

### Renderers that cannot play a stream

`play` asks the renderer what it can play. If it supports the stream, it gets the station's own address. If it does not, the stream is served from this computer, converted: an Ogg FLAC stream is turned into plain FLAC, without changing the audio (some renderers, such as Marantz and Denon HEOS, only play plain FLAC). While this goes on, `streamer play` keeps running; press Ctrl-C to stop. The TUI does the same in the background.

The converted stream is buffered (a first-in, first-out buffer counted in seconds of audio). Nothing is sent to the renderer until 5 seconds of audio have arrived. Then the renderer gets the first 2 seconds at once and the rest at the speed it plays, so about 3 seconds stay in the buffer on this computer, where a pause or a drop of the station cannot drain them. At most 20 seconds are held. If the station drops, the relay connects again while the renderer plays what is buffered, and ends the stream if the station stays away for 30 seconds. Choose the start delay with `--buffer <seconds>` (the lead is 2 seconds or less, and the most held is four times the delay); `--buffer 0` turns the buffer off. Both `streamer play` and `streamer-tui` have it.

The TUI shows the state of this buffer as a `Buffer` meter right below the volume, the same size. It appears the moment the relay is created, while the station is still starting, and the buffer starts to fill then, before the speaker has even asked for the stream: 100% means the audio held back plus the audio sent ahead reaches the start delay, and the bar turns yellow and then red as it empties. A stream that goes straight to the speaker has no buffer of ours and shows no meter. `streamer-tui --log <file>` writes what the relay does (connections of the speaker, pauses, resumes, reconnects to the station) to a file, for finding problems.

In the TUI, `p` pauses and resumes a station. A radio stream is live: it has no position to return to, so a resume does not go on from where the pause was, it **starts the station again**. Pause stops the speaker, and the relay lets go of the station, sends nothing and throws the buffer away (the `Buffer` meter reads 0% while paused). Resume throws away what was buffered, connects to the station, waits until the buffer holds its first seconds again (the `Buffer` meter fills from 0% to 100%, while the top block says `Resuming` and keeps the station and its details on the screen), and then stops the speaker and tells it to load the stream again under a fresh address (the relay's address with a new `?start=N`, so that a speaker cannot take it for the stream it already has) and play it. That takes about the start delay (5 seconds by default, set with `--buffer`). The speaker never resumes from a pause, which some speakers do badly with a live stream.

More about how discovery works, troubleshooting and the manual test checklist: [docs/discovery.md](docs/discovery.md).

## Terminal UI

```sh
streamer-tui                     # search for renderers, choose one, pick a station
streamer-tui --device wiim       # use the renderer whose name contains "wiim" without asking
streamer-tui --ascii             # plain ASCII for the volume bar and the selection mark, for fonts that lack the Unicode ones
```

Keys: `enter` plays the selected station (on the station that is already playing it does nothing, and the status line says so), `p` pauses what plays and resumes what is paused (the key hints at the bottom say which), `s` stops, `+` and `-` change the volume, `m` mutes, `/` filters the stations, `c` checks the selected station's stream and `C` checks all of them (in the background, and the result is written into the playlist, as with `streamer check --update`), `d` chooses another renderer, `r` searches again, `q` quits. It reads the same playlist as the CLI (`--playlist <file>`).

## Install from source

```sh
mise run install-cli     # installs `streamer` to ~/.local/bin (Windows: %LOCALAPPDATA%\Programs\cacofone-streamer\bin)
mise run install-tui     # installs `streamer-tui`
```

Without mise, run `crates/cli/bin/install.sh` (macOS, Linux) or `crates\cli\bin\install.bat` (Windows). See [CONTRIBUTING.md](CONTRIBUTING.md) for the test and uninstall scripts.

## Build

```sh
cargo build
cargo run -p cacofone-streamer-cli
cargo test
```

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this project, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
