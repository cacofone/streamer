# Cacofone Streamer

Plays music from your home media server to speakers and receivers on your network, using DLNA and UPnP. Part of [Cacofone](https://cacofone.com/streamer/).

## Layout

One Rust core, many front ends.

| Path | What |
| --- | --- |
| `crates/core` | Shared Rust core: discovery, library browsing, playback control, and the player that the TUI and the web interface show |
| `crates/cli` | Command line interface (`streamer`) for Linux, macOS and Windows |
| `crates/tui` | Terminal UI (`streamer-tui`) for Linux, macOS and Windows |
| `crates/web` | Web interface (`streamer-web`): the same player in a browser, at `http://127.0.0.1:8080/` (`--listen 0.0.0.0:8080` to reach it from other devices) |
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
streamer stations                          # list the stations of stations/cacofone-hifi-radio.m3u
streamer play 3 --device hifi              # play station 3 on the renderer whose name contains "hifi"
streamer play "munich vinyl" -d <uuid>     # a station by name, a renderer by UUID
streamer play --device hifi                 # no station: resume; a live stream is loaded again
streamer pause -d hifi                      # play (no station) resumes
streamer stop --device hifi
streamer next -d hifi                       # also: previous
streamer seek 1:30 -d hifi                  # seconds, m:ss or h:mm:ss; not for live streams
streamer volume -d hifi                     # show; `volume 40` sets, `volume +5` / `volume -5` steps
streamer mute -d hifi                       # also: unmute
streamer status --device hifi              # state, station and stream URL (--json for scripts)
```

`--playlist <file>` uses another M3U playlist. Every station is decoded on this computer and sent to the renderer (see below), so this computer needs internet access and has to keep running while it plays.

```sh
streamer check                  # look at the real stream of every station: container, quality, bitrate
streamer check 7                # one station
streamer check --update         # also write what was found into the playlist
```

`check` reads the start of each stream, so the container (Ogg FLAC, plain FLAC, MP3, ...) and the format (bit depth, sample rate) come from the stream itself, not from its label. With `--update` the playlist gets the exact format in `tvg-desc` (the bitrate that was there stays, because a few seconds of listening do not measure a lossless stream well) and these attributes per station: `x-container`, `x-status` (`ok`, or why the stream could not be checked), `x-checked` (the date) and `x-track-info` (`yes` when the stream names its songs, with an artist or a title that is not empty; `no` when it does not; left out for a kind of stream that is not looked at).

### How a station reaches the renderer

**Relay or direct is a setting of each speaker.** By default the stream goes through this computer. A speaker can be set to Direct (the gear button of the speaker in the web page): it is then given the station's own address with its name and logo, and fetches the stream itself, so this computer need not keep running. Nothing else is tried for it: if it will not play a station, set it back to Relay. `streamer play --direct` does the same for one start. A station played this way has no gapless switch (a switch starts the new station, with a short silence), and the renderer shows the song titles it reads from the stream itself. The streaming quality of a relay speaker is Auto (the best format, and 16-bit/44.1 kHz when the speaker does not play it) or one fixed format that is never lowered.

Every other station goes the same way, whatever the renderer can play. This computer fetches the stream, decodes it (FLAC, Ogg FLAC, MP3 and AAC-LC; HE-AAC plays its AAC-LC core at reduced bandwidth) and serves it as an endless **WAV** stream (`audio/wav`, no length in the header) at one fixed address (`http://<this computer>:49173/stream.wav`, another port if that one is taken). **A station is sent in its own format**: its own sample rate and depth, 16 or 24 bits, up to the best the renderer takes (24-bit/192 kHz); nothing is resampled. A rate that renderers do not play (22.05 or 32 kHz, say) goes up to the next one that they do, and a station that is not lossless is 16-bit. Each connection has a header of its own, so the format can change from one station to the next. (With `--handoff off` the stream is one connection, and everything is converted to 24-bit/192 kHz.) The Quality row of the TUI ends with what is sent, such as `Ogg FLAC 16-bit/48 kHz | ~1000 kbps  ⮕  PCM 16-bit/48 kHz | 1536 kbps`.

WAV is not compressed, so it costs the rate times the depth times two channels. For the 120 stations of the playlist that is: 16-bit/44.1 kHz 1.4 Mbit/s (56 stations), 16-bit/48 kHz 1.5 (24), 24-bit/44.1 kHz 2.1 (9), 24-bit/48 kHz 2.3 (21), 16-bit/88.2 kHz 2.8 (1), 24-bit/96 kHz 4.6 (3), 16-bit/192 kHz 6.1 (1) and 24-bit/192 kHz 9.2 (5). The stations themselves send FLAC, which is smaller. The renderer needs this computer to keep running while it plays. `streamer play` keeps running; press Ctrl-C to stop. The TUI does the same in the background. Quitting stops the music.

**Station, logo, song and format on the renderer's app.** A renderer shows what it was told when it was given a stream (some renderers show the name, the logo and the song from that, and some work out the format themselves). `streamer-tui --handoff <mode>` says how it is told when you switch station:
- `gapless` (the default): the renderer is given the stream again as its *next* stream (`SetNextAVTransportURI`), with the new station's name and logo, and for each new song of a station the same with the song. The connection that plays ends exactly where the new station or song begins, and the renderer takes the next one from the same address, with no gap. The next address is the very same address as before, which matters: one kind of renderer keeps the format it worked out for the stream (`PCM 24-bit 192 kHz`) only for a next stream with the same address, and shows no format for another one (tested on one renderer). A renderer that refuses a next address is not asked again: the stream then goes over inside the connection, and only what the renderer shows is old.
- `fresh`: the new station is started on the renderer as a new start of the stream, with its name, its logo and the format. A short silence at the switch (about two seconds on some renderers), because the renderer drops what it held of the old station. Songs are shown by the TUI only.
- `off`: the renderer is told `Cacofone` once and nothing else; no connection is ever ended, and a switch is gapless inside the stream.

A station is buffered before it is played: nothing is sent until `--buffer <seconds>` of audio (default 5) have arrived, and at most four times as much is held. If the station drops, the stream is not closed: the renderer is sent silence while this computer connects to the station again, with a growing wait between tries. Both `streamer play` and `streamer-tui` have `--buffer`.

The TUI shows the state of the buffer as a `Buffer` meter at the right end of the Stream row (100% means that the audio that waits on this computer plus the audio the renderer holds and has not played yet reaches the start delay; the renderer takes audio as soon as it comes, so most of it is the renderer's own, about 6 to 8 seconds on the renderers tried), and the volume is a meter of the same size at the right end of the Quality row above it (on a terminal too narrow for that row, the volume moves to the border of the block). It appears while the station is still loading. The Quality row ends with what is sent, such as `⮕  PCM 24-bit/192 kHz | 9216 kbps`. `streamer-tui --log <file>` writes what the program does (connections of the renderer, splices, the measured lag, reconnects to the station) to a file, for finding problems.

In the TUI, `p` pauses and resumes a station. A radio stream is live: it has no position to return to, so a resume **starts the station again from live**. Pause stops the renderer. Resume stops it, tells it to load the stream under a fresh address (the same address with a new `?start=N`, so that it cannot take it for the stream it has), and plays it; what waited in the buffers is dropped and the buffer fills again first (about the start delay, 5 seconds by default).

### Playing to a sound card of this computer (Linux)

A USB sound card or a pair of USB headphones that is plugged into the computer that runs Streamer is listed with the speakers, by the name the card gives itself (for example `USB Headphones`). Choose it like any speaker. The stream does not go over the network: it is decoded and written to the card through ALSA, straight to the hardware (`hw:`), so nothing is converted by the system. **A station is sent in its own format whenever the card has it**; otherwise the highest rate the card has that is not above the station's (never higher), with 24 bits only where the card has 24 bits at that rate. Volume is the card's own hardware volume control, so the samples are never changed. A mode the card refuses is reported with the error of the card, and nothing is sent to it that it was not found to have. Only one program can have a card at a time: if the system's sound server (PipeWire) has it, stop that first. Needs the ALSA library to build: `sudo apt install libasound2-dev` (Debian and Ubuntu).

### Song information

`streamer check` (and `c` in the TUI) tell whether a station names its songs: the stream's start is read, and it counts when an artist or a title that is not empty is in it. The CLI table has a `SONGS` column with `yes` and the song that was announced as an example, or `no`; the TUI station list has the columns Track Info, container, quality and bitrate: `Track Info` for a station that names its songs, a dash in the middle of the column for one that does not, and nothing for one that was not checked. After `c` the status line says what was found for that station. The song is not saved in the playlist, only the yes or no, because the song changes all the time.

Ogg FLAC stations tell what song is playing: artist, title, album, year and genre, in a Vorbis comment block at the start of every song. Decoding drops these blocks from the stream that is sent, so this program reads them while it decodes. Some stations send an empty tag as two quotation marks (`ARTIST=""`) or a dash; those count as no information, quotation marks around a real value are taken off, and a song that says nothing leaves the `Track` line blank. The name of a station is never shown as a song. The song comes from the stream that is sent, not from what the speaker reports back (that is only what it was told). The TUI shows it on the `Track` line of the top block. The speaker is told the station and its logo when playback starts and at each switch, and each new song too with `--handoff gapless` (see above).

More about how discovery works, troubleshooting and the manual test checklist: [docs/discovery.md](docs/discovery.md).

## Configuration

The terminal UI keeps the renderer and the station that you used last in a configuration file, so
that the next start finds the renderer at once instead of searching the network for a few seconds,
and plays the station again. The file is TOML, in
the folder where each system keeps the settings of a user:

| System | File |
|---|---|
| Linux and other Unix | `$XDG_CONFIG_HOME/cacofone/streamer/config.toml`, or `~/.config/cacofone/streamer/config.toml` |
| macOS | `~/Library/Application Support/cacofone/streamer/config.toml` |
| Windows | `%APPDATA%\cacofone\streamer\config.toml` |

```toml
[renderer]
name = "Living Room"
uuid = "b11196d2-cbb8-18d1-0080-000678f85ec2"
location = "http://192.168.0.9:60006/upnp/desc/aios_device/aios_device.xml"

[station]
name = "Example Radio Main Mix"
url = "https://stream.example.com/flac"
```

- **What is saved:** the renderer in use, whenever it is chosen (by the picker, by `--device`, or because it is the only one found). If it is found again at another address, the address is saved again.
- **The station:** the station that was last started (it is saved when it plays, not when it is chosen) is remembered with what it was doing when you left: playing, paused or stopped. A station that was playing is started again when the program starts, as soon as the renderer's state is known. A renderer that is playing, or loading something, is left alone, and the status line says that the station was not started. A station that was paused is selected and shown as paused, with nothing sent to the renderer; `p` starts it from live. A station that was stopped is only selected. A station that is no longer in the playlist is not started. A renderer that was asleep (a receiver in standby wakes with a click) answers on the network a few seconds before its player is ready, so if this automatic start fails it is tried again, up to three tries five seconds apart; pressing Enter or `s` meanwhile ends the retry. A start you make by hand is tried once more after 3 seconds when the renderer took the stream and then stayed stopped (the same sign of a sleeping renderer); any other failure is reported at once. `--no-autoplay` turns this off.
- **Starting:** the saved renderer is asked for its description at the saved address, which takes a moment ("Connecting to Living Room..."). If it does not answer, or another device has the address now, the UI says so and searches as before. `--device` always searches, and `r` searches again; use `d` after it to pick another renderer.
- **Your file is yours:** keys that the program does not know are kept when it saves, but comments are not. A file that is not valid TOML is never overwritten: the UI says it is ignoring it, and does not save until it is fixed. To forget the renderer, delete the `[renderer]` table or the file.
- **Another place:** `streamer-tui --config <FILE>` uses that file instead.

## Terminal UI

```sh
streamer-tui                     # search for renderers, choose one, pick a station
streamer-tui --device hifi       # use the renderer whose name contains "hifi" without asking
streamer-tui --ascii             # plain ASCII for the volume bar and the selection mark, for fonts that lack the Unicode ones
```

Switching: when a station plays and you start another, the new one is fetched and decoded behind it. While it loads, the top block stays exactly as it is (state, quality, stream address, song and buffer of the station that plays; only the volume is still read), and the bottom border of the block shows `Next`, the name of the new station, its buffer filling in the colours of the Buffer meter (red, yellow, green) and `Esc cancels`. When its buffer is full (or you press Enter on it), the stream goes over to it as `--handoff` says (gapless by default). The renderer still plays the audio it had taken in advance, about 8 seconds on the renderer tried; the TUI measures that time from the position the renderer reports (the audio sent minus the position, read at the moment the position goes up by one second, the median of the last five readings) and shows the whole block of the new station at the moment it is heard, with the border saying `plays in N s` until then. Before the first measurement, the last one on that renderer, or 8 seconds, is used. `Esc` gives the new station up and the old one plays on; so does a station that cannot be reached or does not fill in 15 seconds, with an error shown. Pressing Enter on another station while one loads gives the first up and loads the other. If the renderer reports STOPPED while a station loads, an error says so.

Keys: `enter` plays the selected station (on the station that is already playing it does nothing, and the status line says so), `p` pauses what plays and resumes what is paused (the key hints at the bottom say which), `s` stops, `+` and `-` change the volume, `m` mutes, `/` filters the stations, `c` checks the selected station's stream and `C` checks all of them (in the background, and the result is written into the playlist, as with `streamer check --update`), `d` lists the renderers found so far and chooses another (the program looks for renderers in the background after it starts and again every minute, keeps what it finds, and searches once more while the list is open), `r` searches again from scratch, `q` quits. It reads the same playlist as the CLI (`--playlist <file>`).

## Web interface

The same player in a browser: search and sort the stations, play one on a speaker of your network, and watch the player bar (state, buffer, the next station while it loads, volume). It works on a computer and on a phone.

```sh
mise run web                                 # http://127.0.0.1:8080/, from this computer only
mise run web -- --listen 0.0.0.0:8080        # also from other devices of the network (your phone)
cargo run -p cacofone-streamer-web --        # the same, without mise
```

Run it from the root of the repository: the default playlist, `stations/cacofone-hifi-radio.m3u`, is a relative path (use `--playlist <FILE>` for another one). When it listens on every address, it prints the addresses to open, such as `http://192.168.0.20:8080/ (wlp3s0)`. The assets of the page are inside the program, so a change to them needs a new build.

What you need:

- A speaker or receiver that plays DLNA/UPnP, on the same network as this computer. The page lists what it finds in the sidebar (the speaker list searches again with the refresh button).
- The computer fetches and decodes every station and serves it to the speaker at `http://<this computer>:49173/stream.wav` (see [How a station reaches the renderer](#how-a-station-reaches-the-renderer)), so its firewall has to let the speaker connect to that port, and it has to stay on while a station plays.

**There is no login.** Anyone who can open the page can control playback, so listen on `0.0.0.0` only on a network that you trust.

Options (`streamer-web --help` has the full list): `--listen <ADDRESS>`, `--device <NAME_OR_UUID>` (use this speaker without asking), `--playlist <FILE>`, `--config <FILE>` (the same file as the terminal UI, see Configuration), `--open` (open the page in the default browser), `--no-autoplay` (do not start the last station at launch), `--buffer <SECONDS>`, `--handoff gapless|fresh|off`, and `--log <FILE>` (write what the program does, for finding problems).

To check that it works:

1. Open the page. The sidebar shows the speakers that were found: pick one.
2. Pick a station (click or tap it), then press the play button that appears on it.
3. The player bar shows Loading, then Playing with the buffer filling, and the station that plays gets the moving C on its logo.
4. Try the volume (the − and + buttons, or drag the bar), pause and stop.

On a phone, open one of the printed addresses. The list is the first view; tap a station to pick it and its play button to start it. A station that is picked and not played is let go after a few seconds.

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

The wordmark font, Plus Jakarta Sans, is under the SIL Open Font License 1.1 (copyright 2020 The Plus Jakarta Sans Project Authors); its license is in [crates/web/assets/OFL-plus-jakarta-sans.txt](crates/web/assets/OFL-plus-jakarta-sans.txt).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this project, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
