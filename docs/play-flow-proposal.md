# Play flow: proposal

A simpler way from clicking Play to the renderer playing or refusing. It replaces the three nested retry loops of today's flow ([play-flow.md](play-flow.md)) and every fixed pause with four ideas:

- **A start never takes more than 15 s.** From the click to playing or to "failed" on the page, with every wait, retry and lower format included. Not a second more.
- **One routine, `wait_for`, does all the waiting.** It reads the renderer until it is in the state that is wanted, or until its limit or the 15 s run out. Nothing sleeps for a fixed time.
- **An attempt ends in one of three ways, and each has its own next step:** the renderer never took the stream (*Stuck*), took it and did not play it (*Refused*), or answered with a fault or not at all (*Error*).
- **Every speaker plays through the relay, unless the user has set it to Direct.** The program no longer tries direct play first on its own. Direct and the streaming quality are set per speaker, behind a gear icon.

It also takes over seven measures from other open-source DLNA senders, each marked where it is used; how those programs start playback is in [dlna-senders-findings.md](dlna-senders-findings.md).

Built in part: the budget, `wait_for`, the attempt and the retry rule. The speaker settings (Relay/Direct, quality, in the web page) are built too. Silence first is built, with the first song told at the next song. The live-stream flags and the messages for each step and failure are built too; the flags (example 9) still have to be tried on the Marantz and the television, as the open questions say.

![Proposed play flow](play-flow-proposal.svg)

The diagram is [play-flow-proposal.svg](play-flow-proposal.svg), with a [PNG copy](play-flow-proposal.png). Shapes and colours are the same as in the current diagram. The letters B and D are connectors: the same letter is the same point. The amber arrows loop back: to *Send Play* through the *Plays left?* check, and to *Reset*.

## Why change it

Today a start is retried at three levels, one inside the other:

1. `Play` is sent up to 3 times, 8 s each (`play_until_playing` in `crates/core/src/upnp/control.rs`).
2. On the relay, every failure steps down the format ladder, up to 5 formats (`start_pcm` in `crates/core/src/session.rs`).
3. The whole start, direct and relay, runs again: twice by hand, three times automatically (`crates/core/src/player/effects.rs`).

Between them sit fixed pauses: 1 s before a lower format, 3 s before a retry by hand, 5 s before an automatic retry, 0.3 s after a busy answer. A start by hand that fails can take 2 to 3½ minutes.

Checking today's code also found these problems, which the proposal removes:

- **Any error lowers the format, for good.** A busy renderer (fault 701), a renderer that cannot be reached or one that refuses the address all step the format down, and the lower format is remembered for that renderer (`session.rs:403`).
- **701 on the last `Play` is not retried.** It comes back as a fault, not as `DidNotStart`, so the start by hand does not try again, although 701 is the clearest sign of a renderer that is not ready yet.
- **The automatic start retries hopeless failures.** It tries three times even when the renderer does not take WAV.
- **An unreachable renderer looks like a loading one.** A failed state read counts as `Unknown`, which waits like `TRANSITIONING`, so each `Play` waits its full 8 s (`control.rs:328`).
- **A failure says nothing about why.** A renderer that never asked for the stream and one that asked and then hung up both end as `DidNotStart`, so the program cannot pick the step that helps.

## Speaker settings

Each speaker gets a gear icon that opens its settings:

| Setting | Choices | Default |
| --- | --- | --- |
| Playback | **Relay**: the stream goes through this computer as WAV. **Direct**: the speaker is given the station's own address and fetches it itself. | Relay |
| Streaming quality (relay only) | **Auto**: the best format, and 16-bit/44.1 kHz if the speaker refuses it; what works is remembered. Or a fixed format: 24/192, 24/96, 24/48, 16/48, 16/44.1. | Auto |

- **Direct is the user's choice, and is not second-guessed.** A direct start that fails is reported, with the hint to switch the speaker to Relay; it is not quietly relayed instead.
- **A fixed quality is not lowered.** If the speaker refuses it, the start fails and says so.
- The format that Auto has learned for a speaker is shown there, and can be reset.

The settings are stored with the speaker, as the learned format cap is today.

## The 15 s budget

The budget starts at the click. It is one deadline for the whole start, not a sum of limits:

- **Every wait and every call to the renderer gets its own limit or the time left, whichever is less.** A step cannot run past the deadline, however many steps came before it.
- **A new attempt starts only if at least 5 s are left.** That is about the least an attempt needs on a quick renderer. With less, the start fails at once, instead of starting something that cannot finish.
- **When the start fails,** `Stop` is sent without waiting for its answer, and the page shows the failure.
- **Each call to the renderer** (`SetAVTransportURI`, `Play`, `Stop`, a state read) has a timeout of 1 s. A renderer on the local network answers in well under 0.5 s. A late answer to `Play` is the one exception (see *One attempt*).

An automatic start of the last station gets a new 15 s for each of its tries. The wait between its tries, for a renderer that is waking up, is not part of any start.

## `wait_for`: the one way to wait

```
wait_for(renderer, wanted, limits) -> Reached | Stopped | Stuck | Refused | Unreachable
```

It reads the transport state every 0.3 s and, on the relay, watches the renderer's connection to `stream.wav`. It keeps polling while nothing decides, and returns the first of these that becomes true:

| Returns | When | Clock starts at |
| --- | --- | --- |
| `Reached` | the renderer is in a wanted state | |
| `Stopped` | `STOPPED`, `PAUSED_PLAYBACK` or `NO_MEDIA_PRESENT` for 1 s in a row, when that is not wanted | the first such reading |
| `Stuck` | relay: no request for `stream.wav` within 3 s; direct: no `PLAYING` within 8 s; other waits: their cap | `Play` sent, or the call |
| `Refused` | the renderer hung up without reaching a wanted state | at once |
| `Refused` | not `PLAYING` 4 s after the renderer asked for the stream | its first request |
| `Unreachable` | 3 reads in a row fail: one lost answer is not a dead renderer, three are | |

Every limit is also cut short by the 15 s budget; what runs out then is the start, and it fails.

The limits are given per call: a wait for idle gives only a cap, the wait after `Play` gives all of them. Loading and buffering (`TRANSITIONING`) are not an outcome: they are what keeps the routine polling. It polls no faster than every 0.3 s: some cheap renderers slow down or drop requests when asked more often.

### Why these numbers

| Limit | Question | Why this long |
| --- | --- | --- |
| 1 s stopped | Did it ignore `Play`? | Right after `Play` some renderers still say `STOPPED` for a moment before `TRANSITIONING`. Longer than that, it has dropped the `Play`. |
| 3 s to the request | Did it even try? | A renderer that wants to play asks for the stream within 1–2 s. |
| 4 s from the request | It has the data: why is it not playing? | The relay answers at once, and sends what it holds at network speed. A capable renderer plays within 1–3 s of asking. 24/192 is 1.15 MB a second, so 4 s is more than 4 MB. |
| 1 s idle or loaded | Has it finished the last command? | Renderers stop and load in well under a second. |
| 8 s direct | Does it play the station itself? | It fetches the station from the internet, which is slower than from the relay, and this program cannot see that connection. |

They are estimates from how renderers behave in general, and they should be checked on the Marantz and the television.

### Every wait is a call to it

| Where | Waits for | Limit | Replaces |
| --- | --- | --- | --- |
| *Reset*, if the renderer is busy | idle: `STOPPED` or `NO_MEDIA_PRESENT`, after `Stop` | 1 s | `release()`: 10 × 0.3 s, and the 1 s sleep before a lower format |
| After `SetAVTransportURI` | loaded: `Play` among its allowed actions (`GetCurrentTransportActions`), or, for a renderer without that action, not `TRANSITIONING`. Already `PLAYING` is `Reached` too | 1 s | "up to 3 s" loop |
| After a busy answer (701, 705) to `Play` | loaded, as above | 1 s | 0.3 s sleep |
| After `Play` | `PLAYING` | as in the table above | 8 s per `Play` |
| Before trying again | the renderer answers and is idle | the budget; an automatic start up to 30 s, outside any start | 3 s and 5 s sleeps |

A limit is not a pause: a renderer that is ready at once is not kept waiting. A renderer that has no such state (it goes from `STOPPED` straight to `PLAYING`, say) passes a "not `TRANSITIONING`" wait at once, which is right. The allowed actions are the better signal where a renderer offers them: they say whether `Play` will be accepted now, not only that loading has ended (as Home Assistant does).

## The proposed flow

### 1. The click

`POST /api/play/{n}` becomes `Command::Switch` when the relay is already playing, and `Command::Play` otherwise. The budget starts here. The switch is not part of this proposal and stays as it is.

### 2. Relay or direct

The speaker's setting decides; nothing is tried and dropped.

**Direct:** the renderer is given the station's own address.

**Relay** (the default): the relay checks that the renderer takes WAV, and serves `stream.wav` **at once, without waiting for the station** (as AirConnect does). The station buffer starts filling at the click. Until it holds 2 s, the renderer gets silence; then the station follows in the same stream. The renderer loads and starts while the station is still filling, so the fill does not add to the start. A station that has not filled 2 s within 10 s is down (a station is sent at real-time speed: 2 s of audio take 2 s or more after the connection, and 4 s was too short on a real one): the renderer is stopped and the start ends as *Failed: station down*.

The relay marks the stream as live, as AirConnect does: `transferMode.dlna.org: Streaming`, `contentFeatures.dlna.org` when the renderer asks for it, and in the `protocolInfo` `DLNA.ORG_OP=00` (no seeking) and flags for a stream that grows at both ends. A renderer that believes it can seek may first probe with `Range` requests, which costs time. The relay already sends most of this; what it lacks is the two live bits and the same value in the metadata (example 9).

### 3. One attempt on the renderer

One function, used by both paths:

1. **Reset** (connector D), at the start of every attempt: if the renderer is busy, send `Stop` and `wait_for(idle)`. Clear its next address (`SetNextAVTransportURI` empty): this program queues songs there for gapless play, and a renderer left with one can jump to it when the transport starts (as Jellyfin does). This is the only place `Stop` is sent before a try.
2. `SetAVTransportURI` with the address, title and logo. A fault 701 or 705 (busy, transport locked: the renderer still plays) goes back to *Reset*, once (as go2tv does for 701).
3. `wait_for(loaded)`. If it returns `Reached` because the renderer is already `PLAYING` (some start by themselves after `SetAVTransportURI`, and some of those answer `Play` with a fault), the start has succeeded and no `Play` is sent (as pulseaudio-dlna and Home Assistant do).
4. Send `Play`, at most 3 times in the attempt. **A late answer is not an error:** some renderers answer `Play` only once they play, an LG television after many seconds (go2tv allows 45 s). When the 1 s call timeout passes, the program stops waiting for the answer and goes on reading the state.
5. `wait_for(PLAYING)` with all the limits, and act on what it returns:

| `wait_for` returns | Result |
| --- | --- |
| `Reached` | Success. On the relay with quality Auto, the format is remembered. |
| `Stopped` | Send `Play` again if fewer than 3 were sent; otherwise **Refused.** |
| `Refused` | **Refused.** It cannot decode this, or the network is too slow for it. |
| `Stuck` | **Stuck.** |
| `Unreachable` | **Error.** |

A busy answer (701 or 705) to `Play` is handled like `Stopped`: `wait_for(loaded)`, then `Play` again if fewer than 3 were sent. Any other fault to `SetAVTransportURI` or `Play` is an **Error**.

### 4. After a failed attempt

*Attempt failed* only decides; the next attempt's *Reset* does the stopping. In order:

1. **Refused, relay, quality Auto, format above 16-bit/44.1 kHz, at least 5 s left:** the relay is served again at 16-bit/44.1 kHz (connector B), once, silence first as before. It is 4–6 times fewer bytes, in the format every renderer takes. There is no ladder in between, and the format is remembered only if it plays.
2. **Stuck or unreachable, tries left:** wait until the renderer answers and is idle, then try the same stream again from *Reset* (connector D). The station buffer is kept. A start by hand gets 2 attempts in all, within its 15 s and only with at least 5 s left; a renderer that hung after a bad start is often cleared by the `Stop` of *Reset*. An automatic start gets 3 tries, each with a new 15 s, and waits up to 30 s for a renderer that is waking up.
3. **Otherwise** the start has failed: `Stop` is sent and the error is shown on the page. For a speaker set to Direct, the page suggests switching it to Relay; for a fixed quality that was refused, it suggests Auto.

### 5. What the page shows

Each step is told to the page as it happens: "loading", "trying again", "trying a lower quality". When the start fails, the page says why: the station is down, the renderer did not answer, did not take the stream, or would not play it.

## How long it takes

At most 15 s for every start, against 2 to 3½ minutes today. The slowest paths, with every limit used up:

| Path | Steps | Ends at |
| --- | --- | --- |
| Relay, stuck twice | *Reset* 2 s (`Stop` and idle), `SetAVTransportURI` 1 s, loaded 1 s → 4 s; `Play`, no request by 7 s; again: *Reset* 2 s, set 1 s, loaded 1 s → 11 s; `Play`, no request by 14 s | failed at 14 s |
| Relay, refused (Auto, hi-res) | → 4 s as above; `Play`; request by 7 s; not playing by 11 s; 4 s left, less than 5 | failed at 11 s |
| Relay, refused on a quick renderer | → 1 s; request at 2 s; refused at 6 s; safe format: → 7 s; request at 8 s; playing, or refused at 12 s | failed at 12 s at the latest |
| Direct | → 4 s as above; `Play`; not `PLAYING` by 12 s; 3 s left, less than 5 | failed at 12 s |

A renderer that answers quickly plays the station 2–3 s after the click, after a moment of silence.

## What the 15 s costs

- **A slow renderer cannot be waited for.** The television that today fetches the stream only after 8 s does not fit: it would need 3 s to the request to be about 9 s, which leaves no room for anything after. It fails today as well. A later step could give such a speaker its own, longer budget in its settings.
- **Silence, and less buffer, at the start.** The renderer plays silence until the station has 2 s in its buffer, and then has only those 2 s (today 5 s) to cover a station that hiccups in the first seconds. The buffer grows to its full size while playing, as today.
- **A lower format only when there is time.** On a slow renderer the refusal comes too late for the 16/44.1 step; the next start begins at whatever Auto has learned.

## What changes in the code

| Where | Change |
| --- | --- |
| `upnp/control.rs` | New `wait_for(wanted, limits, deadline)` on `AvTransport`, returning `Reached`, `Stopped`, `Stuck`, `Refused` or `Unreachable` and counting failed reads. It takes an optional view of the relay connection, and reads `GetCurrentTransportActions` where the renderer has it. `release()`, the load wait and the busy pause use it. Every call gets a 1 s timeout, cut to the deadline; for `Play` a timeout is not an error. |
| `upnp/control.rs` | `play_until_playing` becomes a loop of `Play` and `wait_for(PLAYING)`, at most 3 `Play`s. `ControlError::DidNotStart` goes. 705 is handled like 701. `PlayTiming` becomes the limits: stopped 1 s, request 3 s, playing 4 s after it, direct 8 s, idle and load 1 s. |
| `stream/wavrelay.rs` | A watch on the connection: asked, data flowing, hung up. Silence until the station buffer is ready. The stream marked as live (`DLNA.ORG_OP=00`, live flags, `contentFeatures.dlna.org` when asked). |
| `session.rs` | `start_pcm` drops the ladder loop and the 1 s sleep: the chosen format, then 16/44.1 on `Refused` when the quality is Auto. `learn_cap` only after success. `PcmOptions` prefill 2 s, load limit 10 s. `plays_directly` and the https memory (`learn_no_https`) go: Direct is a setting. |
| `player/effects.rs` | The start gets a deadline 15 s after the command. The speaker's setting picks relay or direct. `MANUAL_TRIES`, `MANUAL_RETRY_AFTER` and `AUTOSTART_RETRY_AFTER` go: one retry rule for *Stuck* and unreachable, 2 attempts by hand and 3 automatic. |
| `formats.rs`, `config.rs` | The per-speaker settings (playback, quality) are stored beside the learned cap. `lower_step` and `below` are no longer needed by the start. The runtime check that lowers the format when a renderer drops the stream during play stays. |
| Web page | A gear icon on each speaker, with the two settings and the learned format. |

## Code change examples

Sketches of the main changes, written against today's types in `crates/core`. They show the shape of each change; they have not been compiled, and names that do not exist yet are new.

### 1. Two new failures, and "busy"

`DidNotStart` splits into the two failures the flow tells apart. 701 and 705 are one case.

```rust
// upnp/control.rs
pub enum ControlError {
    // ... NotAvTransport, BadAnswer, Transport, Fault, Status as today ...
    /// The renderer never asked for the stream (relay), or never played it (direct).
    #[error("the renderer did not take the stream")]
    Stuck,
    /// The renderer took the stream and did not play it.
    #[error("the renderer would not play the stream")]
    Refused,
    // DidNotStart goes
}

impl ControlError {
    /// 701 (transition not available) and 705 (transport locked): the renderer is still busy.
    pub(crate) fn is_busy(&self) -> bool {
        matches!(self, ControlError::Fault { code: 701 | 705, .. })
    }

    /// The device did not answer in time.
    pub(crate) fn is_timeout(&self) -> bool {
        matches!(self, ControlError::Transport(DescriptionError::Timeout))
    }
}
```

### 2. The 15 s budget

One value, handed to every step. Every wait asks it for its share.

```rust
// budget.rs (new)
use std::time::Duration;
use tokio::time::Instant;

/// The deadline of one start: 15 s after the click.
#[derive(Debug, Clone, Copy)]
pub struct Budget {
    deadline: Instant,
}

impl Budget {
    const START: Duration = Duration::from_secs(15);
    /// The least time a new attempt needs on a quick renderer.
    const FOR_AN_ATTEMPT: Duration = Duration::from_secs(5);

    pub fn start() -> Budget {
        Budget { deadline: Instant::now() + Self::START }
    }

    pub fn left(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    /// `limit`, or the time left when that is less.
    pub fn cap(&self, limit: Duration) -> Duration {
        limit.min(self.left())
    }

    pub fn is_spent(&self) -> bool {
        self.left().is_zero()
    }

    pub fn room_for_an_attempt(&self) -> bool {
        self.left() >= Self::FOR_AN_ATTEMPT
    }
}
```

### 3. A timeout per call

`Soap` keeps its 10 s default for everything else; the start passes its own, cut to the budget.

```rust
// upnp/control.rs
/// How long one call to the renderer may take during a start.
pub(crate) const CALL: Duration = Duration::from_secs(1);

impl Soap {
    async fn action(&self, name: &str, arguments: &str) -> Result<Vec<u8>, ControlError> {
        self.action_within(name, arguments, self.timeout).await
    }

    async fn action_within(
        &self,
        name: &str,
        arguments: &str,
        timeout: Duration,
    ) -> Result<Vec<u8>, ControlError> {
        let options = RequestOptions {
            total_timeout: timeout,
            max_body_bytes: MAX_RESPONSE_BYTES,
            read_error_bodies: true,
        };
        // ... the body of today's `action`, with these options ...
    }
}
```

### 4. Allowed actions, and clearing the next address

```rust
// upnp/control.rs
impl AvTransport {
    /// The actions the renderer accepts now, in lower case; `None` when it has no
    /// `GetCurrentTransportActions` (UPnP error 401, invalid action).
    pub(crate) async fn allowed_actions(
        &self,
        within: Duration,
    ) -> Result<Option<Vec<String>>, ControlError> {
        let body = "<InstanceID>0</InstanceID>";
        match self.soap.action_within("GetCurrentTransportActions", body, within).await {
            Ok(answer) => Ok(Some(
                field(&answer, "Actions")
                    .unwrap_or_default()
                    .split(',')
                    .map(|action| action.trim().to_ascii_lowercase())
                    .filter(|action| !action.is_empty())
                    .collect(),
            )),
            Err(ControlError::Fault { code: 401, .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Forgets a next address that an earlier stream left (gapless songs are queued there), so
    /// that the renderer does not jump to it when the transport starts. A renderer without
    /// `SetNextAVTransportURI` has nothing to forget: errors are ignored.
    pub(crate) async fn clear_next(&self, within: Duration) {
        let arguments = "<InstanceID>0</InstanceID><NextURI></NextURI><NextURIMetaData></NextURIMetaData>";
        let _ = self.soap.action_within("SetNextAVTransportURI", arguments, within).await;
    }
}
```

### 5. What `wait_for` sees of the relay

The relay already counts connections (`Meter::connections`) and knows whether one is open (`Meter::is_connected`). That is enough: nothing in the relay has to change for the watch.

```rust
// upnp/wait.rs (new)
/// The renderer's connection to the relay, from the first `Play` of an attempt on.
pub(crate) struct Watch {
    meter: Meter,
    before: u64,
    asked_at: Option<Instant>,
    closed_at: Option<Instant>,
}

impl Watch {
    pub(crate) fn from_now(meter: Meter) -> Watch {
        let before = meter.connections();
        Watch { meter, before, asked_at: None, closed_at: None }
    }

    /// Reads the meter: when the renderer first asked, and since when it holds no connection.
    fn look(&mut self) {
        if self.meter.connections() > self.before {
            self.asked_at.get_or_insert_with(Instant::now);
            if self.meter.is_connected() {
                self.closed_at = None;
            } else {
                self.closed_at.get_or_insert_with(Instant::now);
            }
        }
    }
}
```

A renderer that probes first closes a connection and opens the next one at once. So a hang-up counts only after 1 s without a new connection.

### 6. `wait_for`

```rust
// upnp/wait.rs
pub(crate) enum Wanted {
    Idle,
    Loaded,
    Playing,
}

pub(crate) struct Limits {
    /// `Stuck` when this passes: for the relay after `Play`, only while the renderer has not
    /// asked for the stream. An instant, not a length, so that a second `Play` does not
    /// restart the clock.
    pub stuck_at: Instant,
    /// `Stopped` after this long in STOPPED, PAUSED_PLAYBACK or NO_MEDIA_PRESENT.
    pub stopped_for: Option<Duration>,
    /// `Refused` when not PLAYING this long after the renderer asked for the stream.
    pub after_request: Option<Duration>,
}

impl Limits {
    /// Only a cap, starting now: for the waits for idle and for loaded.
    pub(crate) fn cap(budget: Budget, limit: Duration) -> Limits {
        Limits { stuck_at: Instant::now() + budget.cap(limit), stopped_for: None, after_request: None }
    }
}

pub(crate) enum Outcome {
    Reached(TransportState),
    Stopped,
    Stuck,
    Refused,
    Unreachable,
}

const POLL: Duration = Duration::from_millis(300);
const HANG_UP: Duration = Duration::from_secs(1);

impl AvTransport {
    pub(crate) async fn wait_for(
        &self,
        wanted: Wanted,
        limits: &Limits,
        mut watch: Option<&mut Watch>,
        budget: Budget,
    ) -> Outcome {
        let mut failed_reads = 0;
        let mut stopped_since: Option<Instant> = None;
        loop {
            // A spent budget ends the start; `Stuck` leads there, as no attempt fits any more.
            if budget.is_spent() {
                return Outcome::Stuck;
            }
            let state = match self.state_within(budget.cap(CALL)).await {
                Ok(state) => {
                    failed_reads = 0;
                    state
                }
                Err(_) => {
                    failed_reads += 1;
                    if failed_reads >= 3 {
                        return Outcome::Unreachable;
                    }
                    sleep(budget.cap(POLL)).await;
                    continue;
                }
            };
            if self.is_met(&wanted, &state, budget).await {
                return Outcome::Reached(state);
            }
            let now = Instant::now();
            if let Some(watch) = watch.as_deref_mut() {
                watch.look();
                if watch.closed_at.is_some_and(|at| now - at >= HANG_UP) {
                    return Outcome::Refused;
                }
                match (watch.asked_at, limits.after_request) {
                    (Some(asked), Some(limit)) if now - asked >= limit => return Outcome::Refused,
                    (Some(_), _) => {} // it has the stream: the Stuck clock no longer runs
                    (None, _) if now >= limits.stuck_at => return Outcome::Stuck,
                    (None, _) => {}
                }
            } else if now >= limits.stuck_at {
                return Outcome::Stuck;
            }
            if let Some(limit) = limits.stopped_for {
                if state.is_idle() || state == TransportState::Paused {
                    let since = *stopped_since.get_or_insert(now);
                    if now - since >= limit {
                        return Outcome::Stopped;
                    }
                } else {
                    stopped_since = None;
                }
            }
            sleep(budget.cap(POLL)).await;
        }
    }

    async fn is_met(&self, wanted: &Wanted, state: &TransportState, budget: Budget) -> bool {
        match wanted {
            Wanted::Idle => state.is_idle(),
            Wanted::Playing => *state == TransportState::Playing,
            Wanted::Loaded => {
                if *state == TransportState::Playing {
                    return true; // started by itself
                }
                match self.allowed_actions(budget.cap(CALL)).await {
                    Ok(Some(actions)) => actions.iter().any(|action| action == "play"),
                    // no such action, or no answer: the state has to do
                    _ => !state.is_transitioning(),
                }
            }
        }
    }
}
```

### 7. One attempt

*Reset*, the address, the load wait, then `Play` and the watch. It returns which of the three failures happened.

```rust
// upnp/attempt.rs (new)
pub(crate) enum Failure {
    Stuck,
    Refused,
    Error(ControlError),
}

const LOAD: Duration = Duration::from_secs(1);
const PLAYS: u32 = 3;

pub(crate) async fn attempt(
    transport: &AvTransport,
    url: &str,
    meta: &StreamMeta<'_>,
    relay: Option<Meter>,
    budget: Budget,
) -> Result<(), Failure> {
    // Reset, and the address; a busy renderer is reset once more
    let mut busy_again = true;
    loop {
        reset(transport, budget).await;
        match transport.set_stream_meta_within(url, meta, budget.cap(CALL)).await {
            Ok(()) => break,
            Err(error) if error.is_busy() && busy_again => busy_again = false,
            Err(error) => return Err(Failure::Error(error)),
        }
    }
    match transport.wait_for(Wanted::Loaded, &Limits::cap(budget, LOAD), None, budget).await {
        Outcome::Reached(TransportState::Playing) => return Ok(()), // no Play sent
        Outcome::Unreachable => return Err(Failure::Error(ControlError::Transport(DescriptionError::Timeout))),
        _ => {} // loaded, or its second passed: Play is sent anyway
    }
    let mut watch = relay.map(Watch::from_now);
    let after_play = Limits {
        stuck_at: Instant::now() + if watch.is_some() { Duration::from_secs(3) } else { Duration::from_secs(8) },
        stopped_for: Some(Duration::from_secs(1)),
        after_request: Some(Duration::from_secs(4)),
    };
    for _ in 0..PLAYS {
        match transport.play_within(budget.cap(CALL)).await {
            Ok(()) => {}
            // some renderers answer Play only once they play: go on reading the state
            Err(error) if error.is_timeout() => {}
            Err(error) if error.is_busy() => {
                transport.wait_for(Wanted::Loaded, &Limits::cap(budget, LOAD), None, budget).await;
                continue;
            }
            Err(error) => return Err(Failure::Error(error)),
        }
        match transport.wait_for(Wanted::Playing, &after_play, watch.as_mut(), budget).await {
            Outcome::Reached(_) => return Ok(()),
            Outcome::Stopped => continue,
            Outcome::Refused => return Err(Failure::Refused),
            Outcome::Stuck => return Err(Failure::Stuck),
            Outcome::Unreachable => return Err(Failure::Error(ControlError::Transport(DescriptionError::Timeout))),
        }
    }
    // Play sent three times, and stopped each time
    Err(Failure::Refused)
}

/// Stop a busy renderer and wait until it is idle; forget a queued next address.
async fn reset(transport: &AvTransport, budget: Budget) {
    if let Ok(state) = transport.state_within(budget.cap(CALL)).await
        && !state.is_idle()
    {
        let _ = transport.stop_within(budget.cap(CALL)).await;
        transport.wait_for(Wanted::Idle, &Limits::cap(budget, LOAD), None, budget).await;
    }
    transport.clear_next(budget.cap(CALL)).await;
}
```

`release()` and `play_stream_meta` go: this function does what they did.

### 8. Silence first

The relay already sends silence when a station gives nothing for `silence_after` (2 s, in `stream/wavrelay/feed.rs`). Before the station's first audio, that limit becomes zero:

```rust
// stream/wavrelay/feed.rs, in the sending loop
let mut heard = false; // has the station sent anything on this connection yet?
// ...
Ok(Some(chunk)) => {
    heard = true;
    // ... as today ...
}
Err(_) => {
    starved += POLL;
    // before the station has sent anything, the renderer gets silence at once, so that it can
    // load and start while the station fills
    let wait = if heard { shared.options.silence_after } else { Duration::ZERO };
    if starved >= wait {
        let bytes = format.silence(Duration::from_millis(250));
        let frames = out.write(socket, &bytes).await?;
        shared.silent.fetch_add(frames, Ordering::SeqCst);
    }
}
```

### 9. Marking the stream as live

The relay already sends `transferMode.dlna.org: Streaming` and `contentFeatures.dlna.org` with `DLNA.ORG_OP=00` (`stream/wavrelay/serve.rs:78`). Its flags `0170…` say streaming, background transfer, stalling allowed and DLNA 1.5, but not that the stream is live. The metadata leaves the DLNA part of `protocolInfo` as `*` (`upnp/control/didl.rs:131`). Both get the same value, with the two live bits (the stream grows at the start and at the end) added:

```rust
// stream/wavrelay.rs (new constant), used by serve.rs and didl.rs
/// No seeking; live (s0 and sN increasing), streaming and background transfer, stalling
/// allowed, DLNA 1.5.
pub(crate) const LIVE_FEATURES: &str =
    "DLNA.ORG_OP=00;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=0d700000000000000000000000000000";

// serve.rs: "contentFeatures.dlna.org: {LIVE_FEATURES}\r\n"
// didl.rs:  protocolInfo="http-get:*:{mime}:{LIVE_FEATURES}" for the relay's stream
```

### 10. The relay start without the ladder

```rust
// session.rs
impl Renderer {
    pub async fn start_pcm(
        &self,
        station: &Station,
        settings: &SpeakerSettings,
        caps: &FormatCaps,
        budget: Budget,
        on_loading: &(dyn Fn(Arc<Live>) + Sync),
    ) -> Result<PcmSession, PlayError> {
        let (options, mime, address) = self.prepare(&settings.options()).await?;
        let mut format = settings.quality.format(caps.limit(&self.uuid));
        loop {
            // the station fills while the renderer starts: no wait for the buffer, nor for a song
            let live = Arc::new(Live::start(&station.url, live_config(&options, format)));
            on_loading(Arc::clone(&live));
            let relay = Arc::new(PcmRelay::start(address, Arc::clone(&live), options.relay).await?);
            let named = Named::of(station, options.handoff, format, mime);
            match attempt_with_retry(&self.transport, &relay, &named, budget).await {
                Ok(()) => {
                    if settings.quality == Quality::Auto {
                        caps.learn_cap(&self.uuid, format); // only what has played
                    }
                    return Ok(PcmSession::new(relay, /* ... as today ... */));
                }
                Err(Failure::Refused)
                    if settings.quality == Quality::Auto
                        && format != OutputFormat::SAFE
                        && budget.room_for_an_attempt() =>
                {
                    format = OutputFormat::SAFE; // 16-bit/44.1 kHz, once
                }
                Err(failure) => return Err(failure.into()),
            }
        }
    }
}
```

A station that does not fill in 10 s ends the start from the side: a task beside the attempt waits on `live.wait_until_ready(10 s)`, and stops the renderer when the station is down.

### 11. One retry rule

```rust
// upnp/attempt.rs
/// An attempt, and one more after a renderer that was stuck or could not be reached.
pub(crate) async fn attempt_with_retry(
    transport: &AvTransport,
    relay: &PcmRelay,
    named: &Named,
    budget: Budget,
) -> Result<(), Failure> {
    let mut tries = 2; // by hand; an automatic start has 3 starts, each with its own budget
    loop {
        let result = attempt(transport, relay.url(), &named.meta(None), Some(relay.meter()), budget).await;
        tries -= 1;
        match result {
            Err(Failure::Stuck | Failure::Error(_)) if tries > 0 && budget.room_for_an_attempt() => {
                // Reset at the start of the next attempt stops it and waits for it
                continue;
            }
            other => return other,
        }
    }
}
```

In `player/effects.rs`, `MANUAL_TRIES`, `MANUAL_RETRY_AFTER` and the `retried` helper go. The automatic start keeps its three tries, now each with `Budget::start()`, and between them waits until the renderer answers instead of sleeping 5 s.

### 12. Speaker settings

Stored beside what is learned today, in `[formats.<uuid>]` of the configuration file:

```rust
// config.rs
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Playback {
    #[default]
    Relay,
    Direct,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    /// The best format, 16/44.1 when it is refused; what works is learned.
    #[default]
    Auto,
    /// This format, never lowered.
    Fixed { rate: u32, bits: u16 },
}

pub struct SavedFormat {
    pub rate: Option<u32>, // the learned cap, as today
    pub bits: Option<u16>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub playback: Playback,
    #[serde(default, skip_serializing_if = "is_default")]
    pub quality: Quality,
    // `https` goes: Direct is the user's choice
}
```

And the choice in `player/effects.rs`, in place of `plays_directly`:

```rust
let budget = Budget::start();
match settings.playback {
    Playback::Direct => renderer.play_direct(station, budget).await, // fails with a hint to use Relay
    Playback::Relay => renderer.start_pcm(station, &settings, caps, budget, &on_loading).await,
}
```

On the page, each speaker gets a gear icon that opens the two settings and shows the learned format, with a button to forget it.

## Open questions

- **The limits.** All of them are estimates. Timing "address sent → first request → `PLAYING`" on the Marantz and the television, at 24/192 and at 16/44.1, would replace them with real numbers.
- **The format of the silence.** The WAV header goes out with the first silence, before the station is decoded, so it must name a format before the station's own is known. The format the playlist recorded at the last check of the station is the natural choice; a station that has changed would then have to be converted to it.
- **The live flags on real renderers.** The relay already says "no seeking" and "streaming"; adding the two live bits (example 9) should be tried on the Marantz and the television before it is kept, as a renderer could also treat them differently.
- **Moving existing users.** Speakers that play directly today would play through the relay after this change, until the user sets them to Direct.
