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
streamer stations                          # list the stations of stations/cacofone-hifi-radio.m3u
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

`check` reads the start of each stream, so the container (Ogg FLAC, plain FLAC, MP3, ...) and the format (bit depth, sample rate) come from the stream itself, not from its label. With `--update` the playlist gets the exact format in `tvg-desc` (the bitrate that was there stays, because a few seconds of listening do not measure a lossless stream well) and these attributes per station: `x-container`, `x-status` (`ok`, or why the stream could not be checked), `x-checked` (the date) and `x-track-info` (`yes` when the stream names its songs, with an artist or a title that is not empty; `no` when it does not; left out for a kind of stream that is not looked at).

### Renderers that cannot play a stream

`play` asks the renderer what it can play. If it supports the stream, it gets the station's own address. If it does not, the stream is served from this computer, converted: an Ogg FLAC stream is turned into plain FLAC, without changing the audio (some renderers, such as Marantz and Denon HEOS, only play plain FLAC). While this goes on, `streamer play` keeps running; press Ctrl-C to stop. The TUI does the same in the background.

The converted stream is buffered (a first-in, first-out buffer counted in seconds of audio). Nothing is sent to the renderer until 5 seconds of audio have arrived. Then the renderer gets the first 2 seconds at once and the rest at the speed it plays, so about 3 seconds stay in the buffer on this computer, where a pause or a drop of the station cannot drain them. At most 20 seconds are held. If the station drops, the relay connects again while the renderer plays what is buffered, and ends the stream if the station stays away for 30 seconds. Choose the start delay with `--buffer <seconds>` (the lead is 2 seconds or less, and the most held is four times the delay); `--buffer 0` turns the buffer off. Both `streamer play` and `streamer-tui` have it.

The TUI shows the state of this buffer as a `Buffer` meter at the right end of the Stream row, and the volume is a meter of the same size at the right end of the Quality row above it (on a terminal too narrow for that row, the volume moves to the border of the block). It appears the moment the relay is created, while the station is still starting, and the buffer starts to fill then, before the speaker has even asked for the stream: 100% means the audio held back plus the audio sent ahead reaches the start delay, and the bar turns yellow and then red as it empties. A stream that goes straight to the speaker has no buffer of ours and shows no meter. `streamer-tui --log <file>` writes what the relay does (connections of the speaker, pauses, resumes, reconnects to the station) to a file, for finding problems.

In the TUI, `p` pauses and resumes a station. A radio stream is live: it has no position to return to, so a resume does not go on from where the pause was, it **starts the station again**. Pause stops the speaker, and the relay lets go of the station, sends nothing and throws the buffer away (the `Buffer` meter reads 0% while paused). Resume throws away what was buffered, connects to the station, waits until the buffer holds its first seconds again (the `Buffer` meter fills from 0% to 100%, while the top block says `Resuming` and keeps the station and its details on the screen), and then stops the speaker and tells it to load the stream again under a fresh address (the relay's address with a new `?start=N`, so that a speaker cannot take it for the stream it already has) and play it. That takes about the start delay (5 seconds by default, set with `--buffer`). The speaker never resumes from a pause, which some speakers do badly with a live stream.

### Song information

`streamer check` (and `c` in the TUI) tell whether a station names its songs: the stream's start is read, and it counts when an artist or a title that is not empty is in it. The CLI table has a `SONGS` column with `yes` and the song that was announced as an example, or `no`; the TUI station list has the columns Track Info, container, quality and bitrate: `Track Info` for a station that names its songs, a dash in the middle of the column for one that does not, and nothing for one that was not checked. After `c` the status line says what was found for that station. The song is not saved in the playlist, only the yes or no, because the song changes all the time.

Ogg FLAC stations tell what song is playing: artist, title, album, year and genre, in a Vorbis comment block at the start of every song. A stream that goes straight to a speaker is read by the speaker, which shows what it can. Converting a stream to plain FLAC drops these blocks, so the relay reads them first. Some stations send an empty tag as two quotation marks (`ARTIST=""`) or a dash; those count as no information, quotation marks around a real value are taken off, and a song that says nothing leaves the `Track` line blank. The name of a station is never shown as a song: for a converted stream the song comes from the relay alone (what the speaker reports back is only what it was told), and for a direct stream a reported title or album that is the name of any station of the playlist is left out. The TUI shows the song on the `Track` line of the top block, at the moment the song is heard, not when it arrives (the relay knows what is coming a few seconds before it plays). For a direct stream it shows what the speaker reports. The speaker is also told the song along with the station when a stream starts or resumes (title, artist and album, with the station's name as the album when the station gives none), so that a speaker that shows this information has something to show. What the song is is not changed on the speaker while it plays: DLNA has no way to do that without loading the stream again.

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
name = "Radio Paradise Main Mix"
url = "https://stream.radioparadise.com/flacm"
```

- **What is saved:** the renderer in use, whenever it is chosen (by the picker, by `--device`, or because it is the only one found). If it is found again at another address, the address is saved again.
- **The station:** the station that was last started (it is saved when it plays, not when it is chosen) is remembered with what it was doing when you left: playing, paused or stopped. A station that was playing is started again when the program starts, as soon as the renderer's state is known. A renderer that is playing, or loading something, is left alone, and the status line says that the station was not started. A station that was paused is selected and shown as paused, with nothing sent to the renderer; `p` starts it from live. A station that was stopped is only selected. A station that is no longer in the playlist is not started. A renderer that was asleep (a receiver in standby wakes with a click) answers on the network a few seconds before its player is ready, so if this automatic start fails it is tried again, up to three tries five seconds apart; pressing Enter or `s` meanwhile ends the retry. A start you make by hand is tried once more after 3 seconds when the renderer took the stream and then stayed stopped (the same sign of a sleeping renderer); any other failure is reported at once. `--no-autoplay` turns this off.
- **Starting:** the saved renderer is asked for its description at the saved address, which takes a moment ("Connecting to Living Room..."). If it does not answer, or another device has the address now, the UI says so and searches as before. `--device` always searches, and `r` searches again; use `d` after it to pick another renderer.
- **Your file is yours:** keys that the program does not know are kept when it saves, but comments are not. A file that is not valid TOML is never overwritten: the UI says it is ignoring it, and does not save until it is fixed. To forget the renderer, delete the `[renderer]` table or the file.
- **Another place:** `streamer-tui --config <FILE>` uses that file instead.

## Terminal UI

```sh
streamer-tui                     # search for renderers, choose one, pick a station
streamer-tui --device wiim       # use the renderer whose name contains "wiim" without asking
streamer-tui --ascii             # plain ASCII for the volume bar and the selection mark, for fonts that lack the Unicode ones
```

Switching: when a station plays and you start another, the new one is loaded behind it. While it loads, the top block stays exactly as it is (state, quality, stream address, song and buffer of the station that plays; only the volume is still read), until the renderer has played out the audio it was sent and the new station is the one that is heard. Under the Buffer meter of the top block, a thin line (no label, no number) shows its buffer filling in the colours of the Buffer meter (red, yellow, green), the station that plays goes on, and when the new buffer is full the renderer is switched over and the new buffer takes the place of the old one in the top block. If the new station cannot be reached, or its buffer is not full after 15 seconds, the line goes, an error is shown, and the station that played goes on. The switch itself goes the way a song change does: the renderer is given the new station as the next stream (with its name and logo), the stream that plays is ended at its next frame, and the renderer goes over by itself after it has played what it was sent, so the old station is heard for a couple of seconds more. A renderer that does not take the next stream that way is given the new address at once. The renderer is only ever given one stream at a time; the two connections are to the stations, not to the renderer.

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

**Song titles on the speaker.** A speaker shows what it was told when the stream started, and
reads no song titles from inside the stream (the Marantz does not send `Icy-MetaData`). So when
the station announces a new song, the TUI tells the speaker the new title as the track to play
next (`SetNextAVTransportURI`), and the relay ends the stream where the song starts. The speaker
goes on with the address it was given, which the relay serves from that very place, and the app
of the speaker (HEOS, for example) shows the new song. The stream is only ended for a song the
speaker was told about: if it refuses, the stream goes on and only the title is old. A speaker
that does not follow the change stops at it; `--no-song-handoff` turns this off.
