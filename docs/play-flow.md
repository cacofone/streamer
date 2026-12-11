# Play flow

What happens from clicking Play on a station until the renderer (a TV, a receiver, a speaker) plays it or refuses it, including every retry.

![Play flow](play-flow.svg)

The diagram is [play-flow.svg](play-flow.svg), with a [PNG copy](play-flow.png). Shapes: pills are the start and end states, diamonds are conditions, boxes are steps. The letters A, B and C are connectors: the same letter is the same point. Amber arrows loop back to *Send Play*.

## 1. The click

The web page sends `POST /api/play/{n}`, which becomes `Command::Play` in the player loop (`crates/core/src/player/effects.rs`).

- A start by hand is tried **twice**, and only again when the renderer took the stream and then stayed stopped (`DidNotStart`), 3 s later. Any other failure is reported at once.
- The automatic start of the last station (`AutoPlay`) is tried **three times**, 5 s apart, after any failure. A renderer that was asleep answers on the network before its player is ready.

## 2. Direct or relay

`start_station` first asks whether the renderer plays the station as it is: the playlist knows the container of the stream and the renderer lists a matching type. A station with an unknown container, or an https address on a renderer that refused https before, is never played directly.

| Path | What happens |
| --- | --- |
| Direct | The renderer is given the station address and fetches the stream itself. |
| Relay | The stream goes through this computer as one endless WAV (`stream.wav`). The renderer must say it plays WAV, or say nothing. The station buffer fills for about 5 s first. |

A relay start can fail before the renderer is touched: the renderer does not take WAV, or the station is down.

## 3. One attempt on the renderer

Both paths end in the same steps (`play_stream_meta` and `play_until_playing` in `crates/core/src/upnp/control.rs`):

1. `SetAVTransportURI` gives the renderer the address, title and logo. A fault, or no answer, fails the attempt.
2. Wait up to 3 s while the renderer is loading (`TRANSITIONING`).
3. Send `Play`, then poll the state every 0.3 s for up to 8 s.

| Answer of the renderer | Result |
| --- | --- |
| Fault 701 (busy) | Wait, send `Play` again. On the last attempt it is an error. |
| Any other fault | The attempt fails. |
| `PLAYING` | Success. |
| Stopped, paused or no media for 1.5 s | Give up this try, send `Play` again. |
| `TRANSITIONING` (loading, buffering) | Keep waiting, until the 8 s run out. |
| 8 s pass | Give up this try, send `Play` again. |

`Play` is sent at most **three** times, or **two** when a lower format is waiting. When no attempt is left, `Stop` is sent to the renderer so that it is not left loading, and the attempt has failed.

## 4. After a failed attempt

All failures meet in *Attempt failed*, and then:

1. **Direct start:** the relay is used instead (connector A). If the renderer refused an https address (fault 716), that is remembered and the address is not offered again.
2. **Relay start with a lower format left:** the relay is dropped, the program waits 1 s, remembers the lower format for this renderer and fills the buffer again (connector B). The formats go down from 24-bit/192 kHz to 16-bit/44.1 kHz.
3. **Otherwise,** if the renderer stayed stopped (`DidNotStart`), a start by hand waits 3 s and starts again from `Command::Play` (connector C), once. A second failure ends in *Failed*, and the error is shown on the page.
4. Any other error ends in *Failed* at once.

## Reading a log

Set the log level to debug and look for these lines (`streamer_core::upnp::control` and `streamer_core::stream::wavrelay`):

| Line | Meaning |
| --- | --- |
| `relay: serving url=...` | The relay is ready and the address is about to be sent. |
| `waiting for playback attempt=n state=...` | The renderer is being polled. |
| `Play refused: the renderer is busy` | Fault 701, the next attempt follows. |
| `still stopped: sending Play again` | Stopped for 1.5 s. |
| `relay: a request from the renderer` | The renderer fetched the stream. Its time after `serving` shows how slow it is. |
| `the renderer would not play this format: trying a lower one` | Connector B. |

A renderer that sits in `TRANSITIONING` for the whole 8 s and only fetches the stream afterwards (seen on a television) fails all attempts, even at the lowest format.
