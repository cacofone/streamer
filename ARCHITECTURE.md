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
| 1 | `upnp`, `check` | The language of the devices (SOAP, DIDL, the transport); checking that a station plays. |
| 0 | `stream`, `ssdp`, `playlist`, `logos` | Audio in and out, discovery on the network, the list of stations, the logos. Each stands on its own. |

When a new module is added, it goes in a layer in `tests/layers.rs`; the test fails until it does.

## Where a new thing goes

- **A kind of stream or a format** (a codec, a container, a rate): `stream`.
- **What a device says or wants** (a new message, a quirk of one kind of device): `upnp` for the wording, `renderer` for what is done about it, `session` for what is learned per device.
- **A setting that is saved**: `config`.
- **A rule about what happens when** (switching, retrying, resuming): `player`, as a state change and a command.
- **A number or a name a person reads** (a format as text, a duration): once, in `core`, and the front ends call it. A front end that builds its own text for the same thing is a bug waiting.
- **How something looks**: the front end.

## Tests

- A unit test sits next to the code it tests.
- A test that needs a device uses `testkit`; no test needs a real one, and none touches the network outside the computer.
- A test that names a product or a station says `Speaker` and `Example Radio`: the code does not know brands, and its tests do not either.

## Known weak spots

These are decided and not yet done, in the order they matter:

1. What a renderer is learned to take (`session.rs`) is kept in a process-wide static. It should be owned by the player and handed in.
2. The quality text (`24-bit / 192 kHz`) is built in several places; it should be one type with one `Display`.
3. Every module of `core` is public. The front ends should see a smaller, curated surface.
4. Some errors are plain strings; they should be types.
