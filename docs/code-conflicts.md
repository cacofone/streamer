# Scenarios against the code

Where the code of 2026-12-14 differs from [scenarios.md](scenarios.md) and [test-cases.md](test-cases.md). Found by reading the player core (`crates/core/src/player`), the web engine and notices (`crates/web/src`) and the web page (`crates/web/assets`). Nothing was run for this list, and not every file was read.

Status column: **open** (not done), **decision** (waits for an answer), **done** (the code now follows the scenario; see the section "What was changed").

## Major conflicts

| # | Scenario | The code | Size | Status |
| --- | --- | --- | --- | --- |
| 1 | **Pause and resume** (P2, P3, R13, `HOLD`) | Pause sends a UPnP Pause to the speaker. Resume restarts the stream from the live point, so what waited in the buffer is not played. The buffer waits when full instead of dropping its oldest block. No `HOLD` timer. | Largest | done in the web interface (see below; the TUI keeps the UPnP pause) |
| 2 | **Loading a speaker** (B4, B4a, B4b, R12) | `choose_renderer` only switches the active speaker and clears the playing state. No Stop goes to the old speaker; the stream is not moved. | Large | done in the web interface (B4b: new speaker keeps the buffer's format, see below) |
| 3 | **Select against Load** (A1, B1, R1, R2, R6) | A click on a station called `/api/pick` and the player then showed the picked station. A click on a speaker loads it. No select for speakers, no details, settings only for the active speaker. | Large | done in the web interface |
| 4 | **One change at a time** (R14, N3, P5, P6) | A second press went over to the starting station at once (`GoingOverNow`); `HandoverUnderway` told to wait; Esc and `/api/cancel` cancelled a switch. | Medium | done in the web interface |
| 5 | **Notices and failures** (N1 to N6, R17, E1 to E3) | About 25 event texts, with success echoes. A failure is a message and clears nothing in the player. | Large | done for starts in the web interface (R17, E1 to E3); N6 is item 10; switch failures (E6) already leave the old station playing |
| 6 | **Start-up** (S2, R10, E5) | The saved station was started unless `--no-autoplay`; a saved *paused* state was restored (`Held`). | Medium | done in the web interface; the TUI is unchanged (decision) |
| 7 | **Time limits** (`HOLD`, `BUFFER`, `GONE`, ...) | No named limits. 15 s start budget with 5 s attempts, an 8 s default lag, a 10 s reconnect backoff; no `GONE`, no `SEARCH`. | Medium | done (see below) |

## Smaller conflicts

| # | Scenario | The code | Status |
| --- | --- | --- | --- |
| 8 | N1: *Please select a speaker to play the station* | *No renderer selected: choose one, or search again* (web) | done in the web interface |
| 9 | N4: *Still looking for <name>* | *Still searching for renderers...* | done (new event `StillLookingFor`; the TUI shows it too) |
| 10 | N6: *<name> is hidden by the search or filter* | no such notice | done in the web interface (page only) |
| 11 | R11: the selection is per interface | the pick was kept on the server, so all interfaces shared it | done (the selection is kept in the page) |
| 12 | K1, B10, K7: *Not found* mark after `GONE` | no such detection or mark; a background scan every 60 s | done in the web interface (see below) |
| 13 | Words: "speaker" | the code and its notices say "renderer" | open (notices done, code names stay) |

## What fits already

- One player loop publishes one view to every interface (M1, M3).
- Relay and direct are a per-speaker setting; quality is saved per speaker; the speaker is saved by uuid and the station by address.
- The relay sends one endless WAV with splices inside it, which is the base for the FIFO pause (pause stops the speaker and the buffer keeps filling).
- `crates/testkit` has fake UPnP devices, fake HTTP servers and an SSDP fake: a base for the fixtures of the test cases.

## Decisions that the code cannot make alone

1. **The FIFO pause** (1, 2). It needs the relay to feed silence while paused and to keep filling a buffer that drops its oldest block. The old note that a resume from the exact position makes a live radio rebuffer was about the speaker's own buffer after a UPnP Pause; the buffer design resumes by giving the speaker the stream again, so nothing of the speaker's own buffer is resumed. It is the riskiest part to build.
2. **The terminal interface (TUI)** shares the core. The scenarios cover only the web interface.

## What was changed

Verified with `cargo test --workspace` (739 passed, 0 failed at the first step), `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt`. The page lint (`npm run lint`) could not be run: npm is not installed here.

- **Start-up (S2, R10):** `streamer-web` no longer starts the saved station, and the `--no-autoplay` option is gone (README and the visual test scripts updated). The saved station is shown as the current one, stopped; Play starts it. A saved station that is no longer in the playlist is not shown. The core does this in `Player::with_saved_station(.., false)`, so the TUI gets it with its own `--no-autoplay`.
- **Select (A1, R11):** a click on a station only marks it, in the page; nothing is sent to the server and the player does not change. The `/api/pick` route and `Request::Pick` are removed. The selected mark looks like the old picked mark for now (the two marks of R7 are not told apart yet).
- **Notices:** the web notice for a play without a speaker is *Please select a speaker to play the station* (N1). A play while the remembered speaker is still looked for says *Still looking for <name>* (N4), through the new core event `Event::StillLookingFor`.
- **Tests added:** a restart without autostart shows the saved station and starts nothing, for each saved state (S2a); a saved station gone from the playlist is not shown (S2b); a play while the saved speaker is looked for gives `StillLookingFor` (N4); the two notice texts.

- **One change at a time (R14, N3):** a new core switch, `Player::with_one_change_at_a_time()`, which the web interface turns on. While a station starts or a switch is under way, another station or speaker is not accepted and the new event `ChangeUnderway` gives the notice *Please wait, <station> is starting*; Pause is ignored during a switch. The page's Play/Pause stays visible but inactive, with the hover hint *Wait until <station> plays* (R15). The cancel button, the Esc cancel and `/api/cancel` are gone from the web interface; Stop is the way out. Without the switch (the terminal interface) the old behaviour stays, so its tests are unchanged.
- **Tests added:** with the switch on, another station and another speaker wait; with it off, the newest start wins.

- **Select and load UI (A1, B1, R6):** a click on a speaker row only selects it and opens its details (model, address, settings); a separate `|>` button loads it, and the active speaker shows a filled *Active* button. A selected station shows a details line above the list; Play is still its own button. Both selections are kept in the page, per interface. The chooser that asks for a speaker still loads on a click. Checked in the browser against the real speakers on the network (nothing was loaded).

Verified again: `cargo test --workspace` 742 passed, 0 failed; clippy clean.

- **FIFO pause and speaker move (items 1 and 2; P2, P2a partly, P3, R12, R13, B4, B4a, B4b, K1, K3, K4, E2, E3):** a new switch, `Player::with_fifo_pause(Limits)`, which `streamer-web` turns on; without it (the TUI) the UPnP pause stays. Limits are named in `crates/core/src/limits.rs` (`HOLD` 10 min, `BUFFER` 5 s, `SPEAKER_START` 10 s, and `GONE` 30 s for K1); `Limits` lets tests shorten them.
  - Pause: a UPnP Pause goes to the speaker at once, so it stops within the time of one call and not after its lag (a pause that kept playing for 8 s was too late to take a phone call). `Live::pause()` makes the relay feed the connection silence, and the station buffer (`BUFFER` long) drops its oldest block when full (`Fifo::set_dropping`). Resume is always `Command::ResumeBuffered`: the speaker is stopped and given the stream again at the same address, and the relay keeps the buffer (`keep_buffer_for_next_connection`), so the speaker gets the oldest block that is left. A direct speaker: pause is Stop.
  - `HOLD`: `Player::tick` closes the session, drops the buffer, sends Stop and the state is Stopped (event `HoldExpired`).
  - R13: two reads in a row that say the speaker is stopped or plays another address give Paused with `PauseReason::StoppedOnSpeaker` / `SomethingElse`; no answer for `GONE` gives `Gone` and the speaker is no longer active (K1). The state and reason are in `Player::pause_reason()` and in the event `PausedBecause`.
  - Move: `choose_renderer` while playing sends `StopSpeaker(old)` and `MoveTo(station)`; the buffer (the same `Live`) is kept and fed to the new speaker from its oldest block once it sounds. While paused only the buffer changes owner (B4a); Play then runs `MoveTo`. A direct old speaker: fresh start; a direct new speaker: plays live. A failure (`Msg::MoveFailed`) leaves Paused with the buffer kept; a speaker fault empties the active speaker (E3), a refusal does not (E2). Stop during a move aborts it.
  - Tests added: the FIFO example at the buffer and at the relay (first sound after a resume is block 3 of 3..7), the UPnP Pause on pause and the stop and restart at the same address on resume, `HOLD` expiry, the move stops the old speaker and keeps the buffer, B4b and loading the old speaker again, K3.
  - Left open: the buffer of a move keeps the format it was decoded to, so a new speaker that cannot take that format is an E2 refusal (the best format is not lowered); E3 does not mark the speaker *Not found* or start a search (item 12); `Reconnecting` pause (P2a) and its "Station stopped sending" text are not built; the pause reaches the listener only after what the speaker has buffered itself has played; the page needs state words and texts for `PausedBecause`, `HoldExpired`, `DirectPaused`, `MoveFailed` and a Paused state with no active speaker.

Still open: items 7 (partly: `HOLD`, `BUFFER`, `SPEAKER_START`, `GONE` are named), 10, 12 and the open part of 3 and 5 in the tables above.

- **Page: Paused states (R13, K1, E3):** the view carries `paused_because` (*Stopped on the speaker*, *The speaker plays something else*, *The speaker refuses it: ...*, *The speaker failed: ...*, *The speaker is gone*; none for the user's own pause). The player shows it after the word Paused, and on a phone under the title. When the speaker is gone or failed and the buffer is kept, the player shows the station as Paused with *Select a speaker*, and Play stays usable so that it can ask for one. Not shown yet: the P2a text *Station stopped sending*, and the *Not found* mark (item 12).

- **Failures (R17, E1 to E3, N5):** a new switch, `Player::with_failure_lines()`, which the web server turns on. A start that fails now says who is at fault (`Msg::StartFailed`): the station (no stream in time: *<station> does not answer: ...*) empties the station line and the station is no longer current; the speaker (it did not answer) empties the speaker line, and the station stays current (*<speaker> did not answer: ...*); a speaker that refuses the stream (*The speaker cannot play <station>: ...*) clears nothing. The success echoes were already hidden on the page (`is_echo`). Without the switch (the terminal interface) a failed start is the old single message. Tests: one per fault with the switch on, and one for the old behaviour with it off (754 pass, clippy clean). Not done: the *down* mark of E1 in the station list, and the search that E3 starts (item 12).

- **Not found (K1, K7, B10, E3):** with `with_failure_lines` a search no longer drops a speaker it does not find: the speaker stays in the list, and is marked *Not found* once it has been missing for `GONE` (checked by the next search, so within `GONE` plus one background scan of 60 s). A speaker that fails (E3) or is gone (K1) is marked at once and the search runs again. The mark goes when a search finds it. The page shows *Not found* under the name and in the details, disables its load button, and makes its settings read only. Tests: a missed speaker stays and is marked after a shortened `GONE`, the mark goes when it answers, and a speaker failure marks it. Not done: *<name> is gone* as the exact K1 text (the notice says *Paused: the speaker is gone*); when the only speaker returns after it was lost, the single-speaker rule can make it active again by itself (K2 says it must not).

- **N6 and A9:** a click on the station icon of the player scrolls the list to the current station and selects it; when a search or filter hides it, nothing changes and the page shows *<name> is hidden by the search or filter*, on that interface only (M4). The click did not exist before. It is page code only, so there is no Rust test; checked in the browser with the player's state set by hand (found: the station is selected; hidden: the notice shows).

- **Time limits (item 7):** all nine are named in `crates/core/src/limits.rs`: `HOLD`, `BUFFER`, `SPEAKER_START`, `GONE` (before), and now `STATION_START` (10 s, the wait for a station to fill: it was already 10 s), `RECONNECT` (20 s), `SEARCH` (5 s), `NOTICE` (4 s), `SYNC` (1 s). What changed in behaviour: the wait for the remembered speaker at its saved address is 5 s (was 3 s); the state of the speaker is read every second (was 2 s); a notice on the page stays 4 s (was 3 s plus a little per letter, longer for an error); and, with `with_failure_lines`, a station that sends no audio for `RECONNECT` is a station failure (P8, E1: the station is no longer current, the buffer is dropped, the state is Stopped, *<station> does not answer: the station stopped sending*). Before, the relay tried to reconnect for ever. The 5 s search and 1 s read also apply to the terminal interface, because they are core constants. Not changed: the start budget of 15 s with attempts of 5 s (it covers the speaker as well as the station), the 8 s default lag, and the 10 s reconnect backoff between tries (it is only the pause between attempts). The silent-station give-up has no test with a real silent stream, only a test that a tick with nothing playing does nothing.

- **K2, the single speaker:** a speaker that was active and went away or failed is remembered as lost. A search that finds it again clears its *Not found* mark but does not make it active, even when it is the only speaker; loading it does. Test: the only speaker fails, is found again, stays inactive until it is loaded. This replaces the gap named under *Not found* above.

- **Volume lock (V2, N2):** with `with_failure_lines`, a speaker that refuses a volume or mute change while it is stopped is marked locked: the volume controls are greyed out, still showing the volume, with a hint, and every press shows *<name> does not allow volume changes while it is stopped* on that interface only, without sending anything. The lock ends when the speaker plays. The lock is learned from the first refused change: the controls are not greyed out before that, because nothing tells in advance that a speaker locks the volume. A new unit test covers it.

- **Notices per interface (M4):** each page names itself in a header (`x-client`); a notice about a press (N1 to N4, the already-playing and volume-lock notices) carries the interface that pressed, and only that page shows it. Failures have no target and show everywhere. The target is the interface of the last request, so two presses at the same moment can mix up whose notice it is (M2 edge). Checked with `curl`: a play with `x-client: tab-one` gave a notice with `to: tab-one`. A small unit test covers which events are press notices.

- **Settings apply at the next play (G1):** with `with_failure_lines`, changing the playback or quality of the active speaker while it plays or is paused says *Applies at the next play* (to the interface that changed it); nothing is interrupted. A change that does not change anything, or of a speaker that is not active (G2), says nothing. One unit test.

- **Load of a speaker that is off (B8):** with `with_failure_lines`, the first state read of a speaker that was just loaded counts as its answer. If it fails, the speaker is marked *Not found*, the search runs, the notice says it did not answer, and the speaker that was active before stays active. Until it answers, the new speaker is active as in V4 (its volume shows from the click). One unit test.

- **The station drops while paused (P2a, P8):** while the user's pause holds the buffer and the station has stopped sending, the player says *Station stopped sending* and stays Paused; a silent station is waited for until `HOLD` and does not fail while paused. Play with the buffer used up and the station still silent is a fresh start; Play with something left sends what is left, and the station counts as failed only after the buffer is used up and `RECONNECT` has passed with no audio. Not covered by a test, because the fake station of the integration tests does not stop sending; checked by reading only.

- **Stations removed while the server runs (A8):** the web server looks at the playlist file every two seconds and, when it changed, loads it again (`Player::replace_stations`). Stations that are gone give the notice *Removed from the station list: ...* and clear the selection of the pages that had one of them selected; the current station stays while it plays or is paused and is cleared once the speaker is stopped (also after `HOLD`). Checked with a real file edit (the list and the removed cue followed within five seconds); one unit test. A check of the streams rewrites the file, which makes a reload with an equal list that changes nothing.

- **Failure wording (B4b, E2, N5):** the failure notices now name the speaker (*<speaker> did not answer: ...*, *<speaker> cannot play <station>: ...*) and a refused stream gets the next step *Try another quality in the speaker settings*, unless the reason names one already. `Event::MoveFailed` and `Event::StreamRefused` carry the speaker's name. One unit test.

- **Page texts and states:** Player line 2 says *Looking for <name>...* while the remembered speaker is looked for and *No speakers found* when a search ends with none (S2e, S3); a station that is played with a speaker active is also selected (A3); when the server cannot be reached the page says *Connection lost*, dims the player and disables its controls, and recovers by itself (E4, checked by stopping and starting the server); the first state after the page opens or the connection returns does not show its notice (E8); the state word is *Buffering* while the buffer is used up (P9). Page code only, checked in the browser where it could be, no Rust tests; the *starved* flag of the view is not covered by a test.

- **Direct speakers (K1-4, K3-2):** a direct speaker that goes away is Stopped with the notice *<name> is gone*; a direct speaker that reports idle twice in a row is Stopped (station and speaker stay). One unit test; no real direct speaker was tried.

- **Last partly and unsure cases:** B7 names what the speaker plays; V3 unmutes before a volume change; S2c, S2e-3 and S4-3 checked against the code, with a unit test for the memory and a guard against a late answer; the server starts with no stations when the playlist cannot be loaded and reloads it when it is fixed (S4); a clock jump of more than 15 s stops a relayed station with a notice (E7). Several rest on reading and a unit test only: no real sleep, no real direct speaker, no real foreign stream was tried.

- **Sleep check with a fake speaker (E7-1):** a test with a fake speaker found that waking up left the station shown as playing, so Play did not start afresh. `Player::woke_up` now marks it Stopped the way the `HOLD` expiry does. No real speaker was played on: the question about which one to use was declined, so the real-hardware run has not been done.

- **Selecting while nothing plays (A1, A2):** the station details bar is gone. While nothing plays (empty or stopped), the station selected in a page replaces the station in that page's player; nothing is sent to the server, and Play (button or `p`) starts it. While a station plays, is paused or starts, the player is not touched. Page only; it is per interface, as the selection is. Checked in the browser without a speaker; Play on the chosen station was not tried with a speaker. The scenario text of A1 and A2 was changed to say so, the test cases were not.

- **One highlighted card:** the list highlights only the station the player shows. A selection is highlighted only while nothing plays (it then replaces the station in the player); while a station plays, is paused or starts, a click on another card changes nothing visible. Checked in the browser with a simulated playing state.

- **Sidebar right line:** the load button of a speaker is now placed in the button column of the grid (it was placed from the edge with `right: 8px`), and the count of a nav row ends on the right line instead of the centre. Measured in the browser: the count, the load button and the gear all end at the same line, 12 px inside the card; the card ends 12 px inside the sidebar.

- **Load button of a speaker:** frosted in every state like the other round buttons (it was an outline), brighter under the pointer (background 8 % to 16 % in the browser) and the accent flash when pressed; the loaded speaker brightens under the pointer too, but pressing it does nothing.

- **Speaker row unfolds with a transition:** the details and the settings of every speaker are always in the list and folded (`.module_speaker_more`); a click unfolds one and folds the others in place (the list is no longer rebuilt when the selection changes). It uses `--fade`, the speed of the other fades, and none with reduced motion. Measured in the browser: a row went from 36 to 89 px in about 0.4 s and back.

- **Active speaker row:** it has the frame of the station that plays: the same background and hairline colour (measured equal in the browser), in place of the accent-tinted frame and the lighter background.

- **Height of the unfolded part:** the settings row of a speaker is as tall as the row above it (an icon and the padding of a row: 36 px, it was 52 px); the round gear button is centred in it. Measured in the browser: head 36.3, settings 36.

- **Speaker row hover:** the background of a speaker row (and its frame) fades with `--fade`, as the station cards do (it changed at once before). Only the set durations were read in the browser (0.4 s), the fade itself was not sampled.

- **Touch screens:** the play button of a card in the grid is always shown when the device cannot hover (it appeared only on a hovered or highlighted card, and since only the station of the player is highlighted, a tap on a card while another station plays showed nothing and the button never appeared; the list always showed its button). Not tried on a real phone.
