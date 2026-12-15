# Report: a start failed after 10 s, with no 30 s wait for the speaker

Date of the log: 2026-12-15. Written for a second reviewer, and revised after a review against the code and the log. Nothing has been changed in the code yet; this is a diagnosis and a proposal.

## 1. Summary

A click on Play (Radio Club 80 | Ballads, speaker "Living Room", relay, WAV 24/96) failed about 10.1 s after the click. The expectation was that a speaker which does not answer is waited for up to 30 s before the start is given up. That did not happen. The speaker did answer again 21 s after the click, so a 30 s wait would very probably have saved the start.

Cause: the speaker failed at 7.5 s, but the start went on waiting for the station's buffer, which did not fill within its 10 s. The start then ended as a station timeout, which is never tried again. The speaker failure was hidden behind the station one.

Changing the format does not fix this (it was tried several times by the user), so the format is not the cause.

## 2. Evidence: the log

File: `/tmp/streamer-web.log` (copy it somewhere durable before it is cleaned). Times are UTC, polling noise removed. Speaker is at 192.168.0.9:60006. Relay is at `http://192.168.0.121:49173/stream.wav`.

| Time | Event |
| --- | --- |
| 20:26:37.2 | Poll: the speaker is `STOPPED`, URI `http://127.0.0.1:8015/analoginput/analog/analog/0/tv` (it was on its analog/TV input) |
| 20:26:37.79 | `Command::Play` (a click, not an autostart) |
| 20:26:37.8955 | INFO "starting the stream", format WAV 24/96; the relay is served. The 10 s wait for the station's buffer starts here |
| 20:26:38.2 | The speaker fetches the relay URL (GStreamer curlhttpsrc), so it did take the address |
| 20:26:38.2 | `wait_for` Loaded: state `STOPPED` |
| 20:26:39.8 | The station's FLAC feed connects |
| 20:26:41.2 | Poll: `STOPPED`, URI empty |
| 20:26:42.4 | WARN "the renderer did not answer 3 reads of its state (timed out)" |
| 20:26:42.4 | INFO "the renderer did not take the stream: trying again", `left=10.39s` (inner retry) |
| 20:26:43.3 | The station feed drops after 3.5 s: "the station is gone, trying again" (1 s backoff) |
| 20:26:45.4 | WARN "the renderer did not start the stream", `Error(Transport(Timeout))`, `left=7.39s` |
| 20:26:45.8 | The station feed reconnects |
| 20:26:47.8974 | One connection to the speaker, 1.9 ms after the buffer wait ran out (37.8955 + 10 s): the `stop_in_background()` of the timeout branch. The start ends here |
| 20:26:48 – 20:26:59 | Four polls read `UNKNOWN` (the speaker is probably restarting its UPnP service) |
| 20:26:59.2 | The speaker answers again: `STOPPED`, URI empty, and stays so until the log ends (20:34) |

The connection at 47.8974 is not a poll: polls always follow a `command=Refresh` line, and there is none before it.

Not in the log: any line "player: the start failed, waiting for the speaker and trying again" (`effects.rs:450`), and any line from the wake wait. No line is written when the buffer wait times out. No ERROR or panic anywhere. SSDP discovery is clean, once a minute.

## 3. How the code behaves

Constants and files (all under `crates/core/src`):

- `budget.rs`: `Budget::START` = 15 s for one start; `FOR_AN_ATTEMPT` = 5 s, the least time a new attempt needs.
- `upnp/control.rs:103`: `CALL` = 1 s, the limit of one UPnP call.
- `upnp/wait.rs`: `FAILED_READS` = 3. Three failed state reads in a row make `wait_for` return `Outcome::Unreachable`. With a 1 s call limit plus a 0.3 s poll sleep that is about 4 s.
- `upnp/attempt.rs`: `attempt` returns `Failure::Error(Transport(Timeout))` for `Unreachable`. `attempt_with_retry(..., tries)` retries at once, without any wait, while `tries > 0` and `budget.room_for_an_attempt()`.
- `session/start.rs:182`: calls `attempt_with_retry(..., budget, 2)`: two attempts inside one 15 s budget, back to back. In parallel it waits for the station buffer: `live.wait_until_ready(budget.cap(options.load_limit))`, where `load_limit` is `limits::STATION_START` = 10 s and the prefill is 2 s.
- `session/start.rs:252 start_while_filling`: runs the attempt and the buffer wait side by side and returns only when both are done. A failed attempt does not end it: it keeps waiting for the buffer. If the buffer wait times out it returns `None`, whatever the attempt did, and the caller turns that into `StreamError::Timeout` (`start.rs:191 – 195`).
- `player/effects.rs:433 play(..., tries)`: the outer loop. `Command::Play` passes 2, `AutoPlay` passes 3 (`AUTOSTART_TRIES`). Between tries it calls `wait_until_ready(renderer, AUTOSTART_WAKE)` (30 s, polling every 0.5 s for "answers and is idle"), but only when `done < tries && start_fault(&error) != StartFault::Station`.
- `effects.rs:402 start_fault`: `PlayError::Stream(_)` becomes `StartFault::Station`; `Control(Refused)` and `Unsupported` become `Stream`; every other `Control(_)` becomes `Speaker`.

So on paper: a click gets two tries, with a 30 s wait for the speaker between them, each try with its own 15 s budget. But a speaker failure reaches `play` only if the station's buffer filled; otherwise the station timeout wins.

## 4. What happened

1. The inner pair of attempts ran as designed: attempt 1 was declared unreachable at about 4.5 s, attempt 2 (started at once) at about 7.5 s. Both hit the speaker while it was not answering. Back to back is the wrong strategy for a speaker that is restarting: the second attempt was spent in the same dead window, and the speaker came back only about 21 s after the click.
2. The attempt's failure was held by `start_while_filling`, which went on waiting for the buffer.
3. The station did not fill either. Its first connection lasted 3.5 s (39.8 – 43.3) without reaching the 2 s prefill; the second had about 2.1 s left before the deadline and did not make it.
4. At 47.9 the buffer wait ran out, the start returned `StreamError::Timeout`, `start_fault` gave `Station`, and `play` skipped both the retry and the 30 s wait ("a station that is down is not tried again"). The page got `StartFailed` about 10.1 s after the click.

The classification was not wrong as such: the station really did not fill in time. The fault is that the speaker failure, which happened first and does not depend on the station, was thrown away.

## 5. Hypotheses that were ruled out

- The error from the speaker mapped to `Stream` rather than `Speaker`: no, `Transport(Timeout)` falls under `Control(_)`, and it never reached `play` anyway.
- The outer retry ran but its INFO line was filtered: no, other INFO lines are in the same file, and the start ended at 47.9 with no retry.
- The click went through another path than `play` (a Switch): no, the log says `command=Play(Station {...`.

## 6. Open questions

- Why the station's first connection did not deliver 2 s of audio in 3.5 s, and why it dropped. Possibly it sent little or no audio and was cut by the 1.5 s silence limit; the log cannot say. This is separate from the speaker problem, but it means real station failures will still happen with this station.
- Why the speaker stopped answering: it had been on its analog/TV input, so waking it from that input may be what takes 20 s.
- Whether the speaker would have played the stream after it came back.

## 7. Proposed solution (not implemented)

Order of work: B, then A, then C. B is the fix for this case; A on its own would not have saved it, because the start would still have waited for the buffer and ended as a station timeout.

B. **A speaker failure wins.** In `start_while_filling`, once the attempt has failed, return its failure at once and stop waiting for the buffer. The relay sends silence first, so a speaker failure never depends on the station. The station is judged only while the speaker is still starting or after it played. A station that is really down still fails on the next try, as `Station`. This also makes a speaker failure show sooner.

A. **Do not retry back to back against an unreachable speaker.** Add a variant `Failure::Unreachable` for `Outcome::Unreachable`, instead of `Error(Transport(Timeout))` (a timeout of `set_stream_meta_within` gives that same error and means something else). In `attempt_with_retry`, return `Unreachable` at once, and let the outer loop in `play` do the 30 s wait and the new 15 s budget, which is what the design document already says (`docs/play-flow-proposal.md`, section 4, point 2: "wait until the renderer answers and is idle, then try the same stream again"). One place for the wait. The inner `tries` of 2 then only matters for `Stuck` and other control errors.

C. **Log the outcome of every start**: one INFO line in `play` with the attempt number, the `StartFault` and the error text; one DEBUG line in `start.rs` when the buffer wait times out; one DEBUG line when `wait_until_ready` starts and ends (how long the speaker took to come back).

D. **Do not change** the 15 s budget or the 30 s wake limit: the data point here (back after 21 s) fits inside 30 s. The worst case from click to failure becomes 15 + 30 + 15 = 60 s; the page shows "trying again" through `Msg::Retrying` meanwhile.

Tests to add:

1. A speaker failure while the buffer is still filling gives the speaker failure, not `StreamError::Timeout` (the case of this log).
2. An `Unreachable` first attempt does not start a second attempt until the outer wait has seen the speaker answer.
3. A speaker that answers again after 20 s (paused clock) ends in a started stream; the fake station must fill as well, or the test fails for the wrong reason.
4. A speaker that never comes back fails after about 15 + 30 + 15 s, with the speaker fault.

## 8. What is known and what is not

Known (from the log and the code): the speaker stopped answering right after it took the address; both inner attempts failed by 7.5 s; the station did not fill within 10 s; the start ended at 10.1 s as a station timeout, which hid the speaker failure and skipped the 30 s wait; the speaker answered again at about 21 s; no format change helps.

Not known: why the station's feed was slow and dropped; why the speaker stopped answering; whether it would have played after it came back.

Reproduction suggestion: switch the speaker to its analog input, click Play, and watch the log with the lines from proposal C added.
