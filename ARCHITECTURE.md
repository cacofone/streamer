# Architecture

This is the map of the code for someone who is about to add a feature. It says what the parts are, which way they depend on each other, and where a new thing goes. For what the program does, read the [README](README.md).

## The crates

| Crate | What it is |
|---|---|
| `crates/core` | Everything that is not a screen: finding renderers, reading playlists, fetching and decoding streams, serving them, and the player that decides what happens. |
| `crates/cli` | The command line. One command, one answer. |
| `crates/tui` | The terminal screen. |
| `crates/web` | The web server and its page (`assets/`, compiled into the program). |
| `crates/testkit` | Fake devices for tests: a renderer on the local network that answers like a real one. Used by tests only. |

**Invariant: a front end shows and asks; it does not decide.** A front end holds a `Player`, hands it what the person did, runs the commands that come back, and draws what the player says. If two front ends need the same rule, the rule belongs in `core`.

## How the player works

```
person ──► Player ──► Commands ──► Effects ──► the network
              ▲                       │
              └──────── Msg ◄─────────┘
```

- `player` is a state machine with no network in it. A call such as `play_index` changes its state and returns the `Command`s that should follow. It is tested without any device.
- `player/effects.rs` runs a command on the network (search, connect, start, switch, check, read the state) and sends back what happened as a `Msg`. `Player::on_msg` takes it from there.
- A front end runs this loop (the TUI in `runtime.rs`, the web in `engine.rs`).

**Invariant: nothing in `player` waits on the network, and nothing outside `player/effects.rs` starts a task for it.**

## The layers of the core

A module uses only modules of a layer **below** its own. `crates/core/tests/layers.rs` checks this on every test run, so a new link in the wrong direction fails the build and does not become a habit.

| Layer | Modules | What they are |
|---|---|---|
| 4 | `player` | What the program does: the state, and the commands. |
| 3 | `session`, `config` | One stream to one renderer (the relay, the format it takes); what is saved between runs. |
| 2 | `renderer` | A device that plays: finding it, asking what it plays, giving it a stream. |
| 1½ | `local` | The sound cards of this computer: reading `/proc/asound` for what a USB card plays, the sink that writes to it (ALSA on Linux), its volume control, and the handler that answers a renderer's actions in the process. |
| 1 | `upnp`, `check`, `formats` | The language of the devices (SOAP, DIDL, the transport); checking that a station plays; what each renderer is found to take. |
| 0 | `stream`, `ssdp`, `playlist`, `logos` | Audio in and out, discovery on the network, the list of stations, the logos. Each stands on its own. |

`local` sits between `upnp` and `renderer`, and `renderer` builds a device out of a card (`renderer::local_renderer`), so a sound card is a `Renderer` like a speaker: the player does not know the difference. Its SOAP actions are answered in the process (`upnp::LocalControl`), not over the network.

### Carriers: how the relay reaches the renderer

The relay (`stream/wavrelay`) makes one endless WAV and splices stations inside it. How that stream gets to the device is a **carrier** (`Carrier`, `Link`, `Io`): `HttpCarrier` serves it over TCP to a speaker, and `PipeCarrier` hands it through an in-memory pipe (`PipeHub`, address `pipe://local/stream.wav`) to a sound card of this computer, with no network in between. The relay itself does not know which one it has. A new way of reaching a device is a new carrier.

### A sound card

A local device is opened for the exact mode the format rule chooses (never a higher rate than the station's; 24 bits only where the card has 24 bits at that rate; a 16-bit station is zero-padded where the card has only 24-bit). Volume is the card's own hardware control, never a gain on the samples. Only one stream has a card at a time (a gate), and it is released before the next stream opens it. Android will bring another `Output` and `Mixer`; nothing outside the Linux-only code reads `/proc` or uses ALSA.

When a new module is added, it goes in a layer in `tests/layers.rs`; the test fails until it does.

## Where a new thing goes

- **A kind of stream or a format** (a codec, a container, a rate): `stream`.
- **What a device says or wants** (a new message, a quirk of one kind of device): `upnp` for the wording, `renderer` for what is done about it, `session` for what is learned per device.
- **A setting that is saved**: `config`.
- **Something learned about a renderer** (the best format it takes, whether it plays `https`): `formats`. The player owns one `FormatCaps`; whatever starts a stream is handed a copy. Nothing is kept in a global.
- **A rule about what happens when** (switching, retrying, resuming): `player`, as a state change and a command.
- **A number or a name a person reads** (a format as text, a duration): once, in `core`, and the front ends call it. A front end that builds its own text for the same thing is a bug waiting.
- **How something looks**: the front end.

## What is public

`pub` means that something outside the crate uses it, or may, because a public signature names it. Everything else is `pub(crate)`. The workspace lints (`[workspace.lints]` in `Cargo.toml`) enforce this: `unreachable_pub` warns on a `pub` that nothing outside can reach, `unwrap_used` on a panic where an error should be handled (tests may unwrap), and `unsafe_code` is forbidden everywhere. A module's doc examples are outside users too: if one needs an item, it is `pub`.

## Tests

- A unit test sits next to the code it tests.
- A test that needs a device uses `testkit`; no test needs a real one, and none touches the network outside the computer.
- A test that names a product or a station says `Speaker` and `Example Radio`: the code does not know brands, and its tests do not either.

## Errors

Where the code decides something from a failure, the failure is a type (`PlayError`, `ControlError`, `StreamError`, ...). At the edge, where an error becomes something a person reads (`Msg`, `Event`), it is text. That is on purpose: if a front end ever needs to react to the kind, the kind goes into the message then, not before.

## Known weak spots

None are open. When one is found, it goes here in the order it matters.

Done: what a renderer is learned to take is `formats::FormatCaps`, owned by the player. The text of a resolution is `OutputFormat::resolution` (the playlist's form), its `Display` (the screen's form) and `khz`; no front end builds its own. What a station says about its audio is `playlist::Quality`, read once from the description (`Station::quality`); front ends take its parts and parse nothing.
