# Test cases

One test case for each scenario of [scenarios.md](scenarios.md). The scenarios are the ideal behaviour; a case here says how to see that the server and its interfaces really behave that way. Ids follow the scenarios: `TC-B4` tests scenario B4, `TC-B4b-1` is its first variant.

**Status:** all groups are written (1 to 11), followed by the rule coverage table. Ids are the scenario ids with a `TC-` prefix.

## How a case reads

Every case has **Given** (the starting state, from the fixtures below), **When** (what the user or a fixture does) and **Then** (what is visible, one line each). A *Then* line is always something a tester can see: a text, a mark, a button that is on or off, a log line of a fake speaker. Waiting is by the named time limits of the scenarios (`HOLD`, `BUFFER`, ...), never by a number written in a case.

## Fixtures

### Clock

All time limits are constants (scenarios.md, Time limits). Tests run the server with them cut down (for example `HOLD` 10 s instead of 10 min) and a clock the test can move forward; a case that says "after `HOLD`" moves the clock by `HOLD`. A test must never read a constant's value from a case.

### Stations

| Name | Behaviour |
| --- | --- |
| `ST-A`, `ST-B`, `ST-C` | Send audio at once, live, with a song title when asked. |
| `ST-DOWN` | Accepts the connection and never sends audio. |
| `ST-DROP` | Sends audio; the test can cut the connection and later let it come back. |
| `ST-GONE` | A station that is in the saved memory but is not in the station list. |

The station list holds `ST-A`, `ST-B`, `ST-C`, `ST-DOWN`, `ST-DROP`. The station list can be made to fail (for S4).

**Numbered blocks.** Every fake station sends one block a second, numbered 1, 2, 3 ... from the moment the server opened its connection. A fake speaker records the block numbers it receives in its log, so a case can say exactly which audio a speaker got. With `BUFFER` of 5 s the buffer holds the 5 newest blocks.

### Speakers

| Name | Behaviour |
| --- | --- |
| `SP-1`, `SP-2` | Relay speakers, answer at once, play the stream, report their volume. |
| `SP-D` | A **direct** speaker: fetches the station itself. |
| `SP-REFUSE` | Answers, accepts the stream address, refuses the format (E2). |
| `SP-DEAD` | In the list, never answers (E3, B8). |
| `SP-BUSY` | Is already playing something else (B7, K4). |
| `SP-LOCK` | Does not allow volume changes while stopped (V2). |

The test can switch any speaker off and on, delay its answers, stop it from its own side, change its volume from its own side and start something else on it. Each fake speaker keeps a **log** of what it received (`stream`, `stop`, `volume`) so a case can say "SP-1 received a stop".

### Interfaces

`IF-1` and `IF-2` are two open interfaces. A case that does not name one uses `IF-1`. A start of the **server** is a restart of the server program; opening or reloading an interface is not.

### Memory

*Empty memory*: the server has never run. *Memory M*: the server remembers station `ST-A` and speaker `SP-1` (set by a previous run that played `ST-A` on `SP-1`).

### What is looked at (observation points)

| Name | Meaning |
| --- | --- |
| Player line 1 | The station line of the player. |
| Player line 2 | The speaker line of the player. |
| State | The state word of the player (*Stopped*, *Buffering*, *Playing*, *Paused*, *Switching*, *Reconnecting*). |
| Play/Pause, Stop | The two buttons of the player, on or off, and what the first one shows. |
| Station mark | In the station list: selected, current, bars, wave, buffering ring, *down*. |
| Speaker mark | In the speaker list: selected (row open), active (frame of the playing card, frosted glyph button), playing, *Not found*. |
| Details | The settings that open in the row of a selected speaker (and *Not found*). A station has no details bar. |
| Notice | The notice that pops up, its text, and whether it is gone after `NOTICE`. |
| Hint | The hover hint of a greyed or inactive control. |

---

## Group 1. Start (scenarios S1 to S4)

### TC-S1. First start, nothing remembered, speakers found
**Given** empty memory; `SP-1` and `SP-2` on. **When** the server starts and `IF-1` opens.
**Then**
- Player line 1 says *Select a station*; Player line 2 is empty.
- Play/Pause, Stop, volume and mute are all disabled.
- The station list shows all stations; none is marked.
- Pressing the play button of any station shows the notice N1; nothing else changes.
- The speaker list shows `SP-1` and `SP-2`; none is marked.

### TC-S2a. Server start, both remembered and available
**Given** memory M; `SP-1` on; `ST-A` in the list. **When** the server starts and `IF-1` opens.
**Then**
- Player line 1 shows `ST-A`; Player line 2 shows `SP-1`; State is *Stopped*.
- Play is enabled, Stop is disabled.
- `ST-A` is marked current; `SP-1` is marked active.
- Nothing sounds: the `SP-1` log has no `stream`, and no station connection is open.

### TC-S2a-2. No setting plays on launch
**Given** memory M, `SP-1` on. **When** the server starts. **Then** Nothing is played, whatever the saved state of the last run was (playing, paused or stopped); the `SP-1` log has no `stream` after `SEARCH`.

### TC-S2b. The remembered station is gone, the speaker is available
**Given** memory M but `ST-A` removed from the station list; `SP-1` on. **When** the server starts.
**Then**
- Player line 1 says *Select a station*; Player line 2 shows `SP-1`; Play is disabled.
- `SP-1` is marked active; no station is marked.
- Pressing a station's play button plays it on `SP-1` (A3).

### TC-S2c. The remembered speaker is gone, the station is available
**Given** memory M; `SP-1` off for the whole run. **When** the server starts and `SEARCH` passes.
**Then**
- Player line 1 shows `ST-A`; Player line 2 says *Select a speaker*; Play is disabled.
- `ST-A` is marked current; no speaker is marked.
- A station's play button shows N1.

### TC-S2c-2. The server keeps remembering the speaker
**Given** TC-S2c done. **When** `SP-1` is switched on, the server restarts, and nobody loaded any other speaker. **Then** the player shows `SP-1` as in TC-S2a.

### TC-S2c-3. Loading another speaker replaces the memory
**Given** TC-S2c done; `SP-2` on. **When** `SP-2` is loaded, `SP-1` is switched on, and the server restarts. **Then** the player shows `SP-2`, not `SP-1`.

### TC-S2d. Both gone
**Given** memory M; `ST-A` removed from the list; `SP-1` off. **When** the server starts. **Then** the player looks as in TC-S1: line 1 *Select a station*, line 2 empty.

### TC-S2e-1. The remembered speaker answers within `SEARCH`
**Given** memory M; `SP-1` answers after half of `SEARCH`. **When** the server starts and `IF-1` opens at once.
**Then**
- Before it answers: Player line 2 says *Looking for SP-1...* (with the real name); a station's play button shows N4.
- After it answers: Player line 2 shows `SP-1`; `SP-1` is marked active; the same state as TC-S2a.

### TC-S2e-2. The remembered speaker answers after `SEARCH`
**Given** memory M; `SP-1` answers after `SEARCH`. **When** the server starts. **Then** after `SEARCH`, Player line 2 is empty (*Select a speaker*) and a station's play button shows N1 (not N4). When `SP-1` answers it appears in the speaker list only; it is not marked active.

### TC-S2e-3. A Load by the user wins over a late answer
**Given** memory M; `SP-1` answers late, within `SEARCH`; `SP-2` on. **When** the server starts and, before `SP-1` answers, the user loads `SP-2`. **Then** `SP-2` stays active when `SP-1` answers; Player line 2 shows `SP-2`.

### TC-S3. Start, no speakers found
**Given** empty memory; every speaker off. **When** the server starts.
**Then**
- The speaker list says *No speakers found* and offers Refresh.
- Player line 2 says *No speakers found*; Play is disabled.
- A station's play button shows N1.
- Stations can be selected (highlighted).

### TC-S3-2. A speaker that answers later appears by itself
**Given** TC-S3 done. **When** `SP-1` is switched on and answers. **Then** it appears in the speaker list without a click; it is not marked active, and Player line 2 is unchanged.

### TC-S4-1. The station list cannot be loaded, relay speaker remembered
**Given** memory M; the station list fails; `SP-1` (relay) on. **When** the server starts.
**Then**
- The station list shows an empty notice that says why, with a retry.
- Player line 2 shows `SP-1`.
- Player line 1 says *Loading stations...* while the list loads; when it has failed, it stays empty (*Select a station*).

### TC-S4-2. The list loads after the retry
**Given** TC-S4-1. **When** the list is made to work and the retry is pressed. **Then** the stations appear; Player line 1 shows `ST-A` if it is in the list, as in TC-S2a.

### TC-S4-3. Direct speaker remembered
**Given** memory with speaker `SP-D` (direct) playing something; the station list fails. **When** the server starts. **Then** the player shows whatever `SP-D` reports it is doing.

---

## Group 2. Stations: select and play (scenarios A1 to A9)

### TC-A1. Select a station
**Given** state of TC-S2a. **When** the user clicks the row of `ST-B`, away from its play button.
**Then**
- `ST-B` is marked selected (the one highlighted card); the mark of the previous selection is gone.
- While a station plays, is paused or starts, Player line 1, Player line 2 and State are unchanged. While nothing plays, line 1 shows `ST-B` and Play starts it.
- No stream is sent by the click; the `SP-1` log is unchanged.

### TC-A1-2. A double-click is the same as a click
**Given** as TC-A1. **When** the user double-clicks `ST-B`. **Then** the same as TC-A1: selected, nothing plays.

### TC-A2. Select a station, no active speaker
**Given** state of TC-S1. **When** the user clicks `ST-B`. **Then** `ST-B` is marked selected and the player shows it on line 1, with no speaker on line 2; Play stays disabled; no notice appears.

### TC-A2a. Press the play button of a station, no active speaker
**Given** TC-S1. **When** the user presses the play button of `ST-B` three times, each after the notice has gone. **Then**
- The notice N1 shows each time, then is gone after `NOTICE`.
- `ST-B` is not selected and not current; the player does not change.
- No station connection is opened.

### TC-A3. Press the play button of a station, a speaker is active, nothing plays
**Given** TC-S2a. **When** the user presses the play button of `ST-B`.
**Then**
- `ST-B` is selected and current; the player shows `ST-B` and `SP-1`, State *Buffering*, a spinner, the buffer filling.
- Play/Pause is inactive, Stop is enabled; the play button of `ST-B` is busy (buffering ring).
- When `SP-1` sounds: State *Playing*, bars on `ST-B`, the wave in place of its play button, the spinner gone, Play/Pause shows Pause.

### TC-A3-2. The station does not send within `STATION_START`
**Given** TC-S2a with `ST-DOWN` in the list. **When** the user presses the play button of `ST-DOWN` and `STATION_START` passes. **Then** the failure of TC-E1 follows.

### TC-A4-1. Press another station while one plays
**Given** `ST-A` playing on `SP-1`. **When** the user presses the play button of `ST-B`.
**Then**
- Player line 1 shows `ST-B` at once; `ST-B` is selected and current; State *Switching*.
- `ST-A` sounds on until `ST-B` is ready; then the sound is `ST-B` and `ST-A` stops (the `SP-1` log shows the new stream, no second speaker involved).

### TC-A4-2. Press another station while the current one is paused
**Given** `ST-A` paused on `SP-1`. **When** the user presses the play button of `ST-B`.
**Then** `ST-B` starts at once, as TC-A3; the buffer of `ST-A` is dropped; pressing play on `ST-A` afterwards is a fresh start, not a resume.

### TC-A5. The station that plays has no play button
**Given** `ST-A` playing. **Then**
- In the list `ST-A` shows the playing wave (three lines) in place of its play button.
- Clicking the wave does nothing; no notice, no pause.
- The only way to pause is Pause in the player.

### TC-A6-1. Press play on the current station when it is paused
**Given** `ST-A` paused on `SP-1`. **Then** `ST-A` shows its play button again. **When** the user presses it. **Then** the state is *Playing* with no rebuffering (TC-P3).

### TC-A6-2. Press play on the current station when it is stopped
**Given** `ST-A` current, state *Stopped* (after Stop). **When** the user presses the play button of `ST-A`. **Then** a fresh start: *Buffering*, then *Playing*.

### TC-A6-3. Press play on the current station after a restore
**Given** TC-S2a. **When** the user presses the play button of `ST-A`. **Then** the same fresh start as TC-A6-2.

### TC-A7. Select a station that is marked down
**Given** `ST-DOWN` marked *down* (after a failed play). **When** the user selects it. **Then** its card says *Station is down*; it can be selected; its play button is clickable and tries again (a new start, TC-E1 if it fails again).

### TC-A8-1. Hidden by a search
**Given** `ST-A` playing and selected. **When** the user types a search that excludes `ST-A`. **Then** `ST-A` has no mark in the list (it is not shown); the player still shows `ST-A` and plays on; the selection is not cleared (it shows again when the search is cleared).

### TC-A8-2. Removed for good while playing
**Given** `ST-A` playing. **When** `ST-A` is removed from the station list. **Then** a notice says why; the selection is cleared; the player still shows `ST-A` and it plays on.

### TC-A8-3. Removed for good while paused
**Given** `ST-A` paused. **When** `ST-A` is removed. **Then** the player still shows `ST-A`, State *Paused*; Play resumes it.

### TC-A8-4. Removed while playing, then stopped
**Given** TC-A8-2. **When** the user presses Stop. **Then** the station is cleared as current: Player line 1 says *Select a station*; line 2 keeps the speaker; Play is disabled (the look of TC-S2b).

### TC-A8-5. Removed while paused, then `HOLD` passes
**Given** TC-A8-3. **When** `HOLD` passes. **Then** State *Stopped* and the station line empties as in TC-A8-4.

### TC-A9-1. Click the station icon in the player
**Given** `ST-C` is current; the list is scrolled so that `ST-C` is out of view; `ST-A` is selected. **When** the user clicks the station icon in the player. **Then** the list scrolls to `ST-C` and selects it (`ST-A` is no longer marked).

### TC-A9-2. Click elsewhere in the player
**Given** as TC-A9-1. **When** the user clicks the station name, and then the speaker line. **Then** nothing scrolls, nothing is selected.

### TC-A9-3. The current station is hidden by the search
**Given** as TC-A9-1 with a search that excludes `ST-C`. **When** the user clicks the station icon. **Then** nothing changes in the list and the notice N6 says `ST-C` is hidden by the search or filter.

---

## Group 3. Speakers: select and load (scenarios B1 to B10)

### TC-B1. Select a speaker
**Given** state of TC-S2a, `SP-2` on. **When** the user clicks the row of `SP-2`, away from its load button.
**Then**
- `SP-2` is marked selected; its row unfolds and its settings show (Relay or Direct, quality); no model or address is shown.
- The player is unchanged (line 2 still `SP-1`); nothing plays or stops; no log line on either speaker.

### TC-B2. Load a speaker, no station is current
**Given** TC-S1 (no station). **When** the user presses the load button of `SP-1`.
**Then**
- `SP-1` is selected and active (its button is a frosted glyph button with no text; its row has the frame of the playing card).
- Player line 2 shows `SP-1`; line 1 says *Select a station*; Play and Stop are disabled.
- The play button of a station now starts that station on `SP-1` (A3), no notice.


### TC-B2-2. Loading does not open the row; a direct speaker shows no buffer
**Given** TC-S1. **When** the user presses the load button of `SP-1`. **Then** the row of `SP-1` stays closed. **When** the user clicks the row elsewhere. **Then** it unfolds; a second click folds it. **When** `SP-1` is set to Direct and a station plays. **Then** the player shows no buffer line and no bar.

### TC-B3. Load a speaker, a station is current, nothing plays
**Given** state of TC-S2c (`ST-A` current, no active speaker), `SP-2` on. **When** the user loads `SP-2`. **Then** the player shows `ST-A` and `SP-2`; Play is enabled; nothing starts (no `stream` in the `SP-2` log).

### TC-B4-1. Load another speaker while the station plays (relay to relay)
**Given** `ST-A` playing on `SP-1`; `SP-2` on. **When** the user loads `SP-2`.
**Then**
- The `SP-1` log shows a `stop` at once.
- `SP-2` is active and selected from the click; Player line 2 shows `SP-2`; State *Buffering*, then *Playing*.
- Volume and mute act on `SP-2` from the click (TC-V4).
- `SP-2` receives the buffer from its oldest remaining block: the first audio on `SP-2` is the oldest block still held, not the live edge.
- `SP-2` is marked active and playing; `SP-1` has no mark.

### TC-B4-2. Direct new speaker
**Given** `ST-A` playing on `SP-1`; `SP-D` on. **When** the user loads `SP-D`. **Then** `SP-1` is stopped; `SP-D` plays live from the station (it fetched the station itself; no stream from the server).

### TC-B4-3. Direct old speaker
**Given** `ST-A` playing on `SP-D`; `SP-2` on. **When** the user loads `SP-2`. **Then** a fresh start on `SP-2` (*Buffering*, then *Playing*); no buffer is replayed.

### TC-B4-4. Stop before the new speaker sounds
**Given** `SP-2` answers slowly; `ST-A` playing on `SP-1`. **When** the user loads `SP-2` and presses Stop before `SP-2` sounds. **Then** nothing plays; `ST-A` stays current; `SP-2` stays active; State *Stopped*.

### TC-B4-5. The new speaker does not sound within `SPEAKER_START`
**Given** `SP-DEAD` in the list; `ST-A` playing on `SP-1`. **When** the user loads `SP-DEAD` and `SPEAKER_START` passes. **Then** TC-B4b-1 follows.

### TC-B4a-1. Load another speaker while paused
**Given** `ST-A` paused on `SP-1`; `SP-2` on. **When** the user loads `SP-2`. **Then** `SP-2` is active; State stays *Paused*; the `SP-1` log shows a `stop`. **When** the user presses Play. **Then** `SP-2` plays from the oldest block in the buffer, with no new station connection.

### TC-B4a-2. Load another speaker while stopped
**Given** `ST-A` current, state *Stopped*; `SP-2` on. **When** the user loads `SP-2`. **Then** only Player line 2 changes; State stays *Stopped*; nothing starts.

### TC-B4b-1. The new speaker is at fault (does not answer)
**Given** `ST-A` playing on `SP-1`; `SP-DEAD` in the list. **When** the user loads `SP-DEAD` and `SPEAKER_START` passes.
**Then**
- The notice N5 says `SP-DEAD` did not answer.
- State is *Paused* (the old speaker was already stopped); Player line 2 is empty; `SP-DEAD` is not active (it stays selected, marked *Not found*).
- The buffer of `ST-A` is kept for `HOLD`; Play is disabled until a speaker is loaded (there is no active speaker).
- **When** the user loads `SP-1` (the old speaker) within `HOLD`. **Then** `SP-1` resumes from the buffer.
- Nothing started by itself.

### TC-B4b-2. The stream is at fault (refused format)
**Given** `ST-A` playing on `SP-1`; `SP-REFUSE` on. **When** the user loads `SP-REFUSE`. **Then** the notice N5 says it cannot play this station, with the reason and a next step; Player line 2 keeps `SP-REFUSE` (it stays active, nothing is cleared); State *Paused*; Play tries again; loading `SP-2` resumes from the buffer.

### TC-B4b-3. After `HOLD`
**Given** TC-B4b-1 or TC-B4b-2. **When** `HOLD` passes. **Then** State *Stopped*, with a reason; the buffer is gone; Play is a fresh start.

### TC-B5. Load another speaker while a station is starting
**Given** `ST-A` current, the user has pressed play and State is *Buffering* (slow station); `SP-2` on. **When** the user presses the load button of `SP-2`. **Then** the notice N3 (*Please wait, ST-A is starting*) shows; nothing else changes; `SP-2` is not active.

### TC-B5-2. Load another speaker during a station switch
**Given** State *Switching*. **When** the user loads `SP-2`. **Then** N3, nothing changes.

### TC-B6. Load the speaker that is already active
**Given** `ST-A` playing on `SP-1`. **When** the user presses the load button of `SP-1`. **Then** nothing changes; the sound is not interrupted; no log line is added.

### TC-B7. Load a speaker that plays something else
**Given** `SP-BUSY` playing a stream not from this server. **When** the user loads `SP-BUSY`. **Then** it becomes active; the player says *The speaker plays something else*, with what it plays. **When** the user presses Play with `ST-A` current. **Then** `SP-BUSY` now plays `ST-A` and the player says what was replaced.

### TC-B8. Load a speaker that does not answer any more
**Given** `SP-2` listed but off; `SP-1` active. **When** the user loads `SP-2`. **Then** the notice N5 says `SP-2` did not answer; `SP-1` stays active; `SP-2` is marked *Not found* and a speaker search runs.

### TC-B9-1. Change the settings of the selected speaker
**Given** `SP-2` selected (not active). **When** the user changes a setting of `SP-2`. **Then** the setting shows changed; the player is unchanged; `SP-2` is not loaded.

### TC-B9-2. The settings are of the selected speaker, not the active one
**Given** `SP-1` active, `SP-2` selected. **Then** the settings panel shows `SP-2`.

### TC-B10. The selected speaker is not found any more
**Given** `SP-2` selected, its details open. **When** `SP-2` is switched off and `GONE` passes. **Then** its mark and details say *Not found*; its settings can be read but not changed; a Refresh that does not find it keeps it selected. **When** `SP-2` is switched on and answers. **Then** the settings are editable again.

---

## Group 4. Play, pause, resume, stop (scenarios P1 to P10)

### TC-P1-1. Play from the player's button
**Given** TC-S2a (`ST-A` current, `SP-1` active, *Stopped*). **When** the user presses Play in the player.
**Then**
- State *Buffering*, a spinner, the buffer bar filling; Play/Pause is inactive, Stop is enabled.
- The station list shows the buffering ring on `ST-A`.
- When `SP-1` sounds: State *Playing*, the spinner is gone, Play/Pause shows Pause, bars on `ST-A`, volume enabled.

### TC-P1-2. Play from a station's play button
**Given** as TC-P1-1. **When** the user presses the play button of `ST-B`. **Then** the same as TC-P1-1 for `ST-B`.

### TC-P1-3. The hint of the inactive Play/Pause
**Given** `ST-A` is starting (*Buffering*). **When** the user hovers over the inactive Play/Pause button. **Then** a hint says *Wait until ST-A plays*.

### TC-P2-1. Pause keeps the station connection and the buffer
**Given** `ST-A` playing on `SP-1`. **When** the user presses Pause.
**Then**
- State *Paused*; Play/Pause shows Play; Stop is enabled.
- `ST-A` keeps its bars and shows its play button again; the buffer bar stays full.
- The station connection stays open and the buffer keeps filling (block numbers go on rising).
- The `SP-1` log shows silence going on and no pause command; `SP-1` is not stopped.

### TC-P2-2. The buffer is a FIFO
**Given** `ST-A` playing, `BUFFER` of 5 s; the last block sent to `SP-1` is 5 when the user pauses. **When** 2 s pass. **Then** the buffer holds blocks 3 to 7 (blocks 1 and 2 are gone); no block is sent to `SP-1` meanwhile.

### TC-P2-3. After `HOLD`
**Given** `ST-A` paused. **When** `HOLD` passes. **Then** State *Stopped* with a reason (*Stopped: no speaker played for ...*); the station connection is closed and the buffer is dropped; `ST-A` and `SP-1` stay current and active; pressing Play is a fresh start (TC-P1-1).

### TC-P2-4. A direct speaker cannot hold a buffer
**Given** `ST-A` playing on `SP-D`. **When** the user presses Pause. **Then** `SP-D` is stopped; the player says *Paused: this speaker plays live again on resume*; pressing Play plays live (no old audio).

### TC-P2a-1. The station drops while paused
**Given** `ST-DROP` paused on `SP-1`. **When** the station connection is cut. **Then** State stays *Paused*; the player says *Station stopped sending*; the buffer keeps what it has. **When** the user presses Play. **Then** the blocks left are sent, then the server reconnects (TC-P8).

### TC-P2a-2. The buffer was empty
**Given** as TC-P2a-1 but the buffer is empty when the user presses Play. **Then** Play is a fresh start (TC-P1-1).

### TC-P3-1. Resume plays from the oldest remaining block
**Given** as TC-P2-2. **When** after the 2 s the user presses Play. **Then** the first block `SP-1` receives is 3, then 4, 5, ...; State is *Playing* at once, with no *Buffering*.

### TC-P3-2. A long pause
**Given** as TC-P2-2, but 100 s pass (the clock is moved; the pause is shorter than `HOLD`). **When** the user presses Play. **Then** the first block `SP-1` receives is the live block minus `BUFFER` (the oldest of the 5 newest); the listener is never more than `BUFFER` behind live.

### TC-P3-3. The pause is the same buffer, not a second one
**Given** `ST-A` playing, then paused and resumed. **Then** only one connection to the station was open throughout.

### TC-P4. Stop
**Given** `ST-A` playing on `SP-1`. **When** the user presses Stop.
**Then** the `SP-1` log shows a `stop`; State *Stopped*; `ST-A` and `SP-1` stay current and active; Play is enabled, Stop is disabled; the station connection closes.

### TC-P5-1. Switch station while playing
**Given** `ST-A` playing. **When** the user presses the play button of `ST-B` (slow to start).
**Then**
- Player line 1 shows `ST-B` at once; State *Switching*; Play/Pause is inactive; Stop is enabled.
- `ST-A` shows the wave and still sounds; the play button of `ST-B` is busy.
- When `ST-B` is ready the sound changes to `ST-B` and `ST-A` stops; State *Playing*.

### TC-P5-2. Other presses during a switch
**Given** State *Switching* (as TC-P5-1). **When** the user presses the play button of `ST-C`, and the load button of `SP-2`. **Then** each time the notice N3 shows (*Please wait, ST-B is starting*) and nothing else changes.

### TC-P5-3. Stop during a switch
**Given** State *Switching*. **When** the user presses Stop. **Then** both stations stop; `ST-B` stays current; `SP-1` stays active; State *Stopped*. There is no other way to cancel (Esc does nothing).

### TC-P6. Press another station while a switch is buffering
**Given** State *Switching*. **When** the user presses the play button of `ST-C`. **Then** N3 shows; the switch to `ST-B` is not disturbed.

### TC-P7. Stop while buffering
**Given** `ST-A` is starting (*Buffering*). **When** the user presses Stop. **Then** the start is cancelled; no stream reaches `SP-1`; `ST-A` and `SP-1` stay; State *Stopped*.

### TC-P8-1. The station drops while playing and comes back
**Given** `ST-DROP` playing on `SP-1`. **When** the connection is cut and restored within `RECONNECT`.
**Then** the buffer plays on for up to `BUFFER`; State *Reconnecting*; when the station is back it goes on with no click and State *Playing*; the notice N5 does not show.

### TC-P8-2. The station does not come back
**Given** as TC-P8-1 but the connection stays cut. **When** `RECONNECT` passes. **Then** the station failure of TC-E1 follows (*The station stopped*).

### TC-P9-1. Low buffer is shown
**Given** `ST-A` playing, the station slowed so that the buffer falls. **Then** the buffer bar and its word show *good*, *low*, *empty* as it falls; playing is not stopped while it is low.

### TC-P9-2. The buffer runs empty
**Given** as TC-P9-1 until the buffer is empty. **Then** `SP-1` goes silent and State is *Buffering* until the buffer holds enough, then *Playing*.

### TC-P9-3. Nothing arrives within `RECONNECT`
**Given** as TC-P9-2 with no audio arriving. **When** `RECONNECT` passes. **Then** TC-E1 follows.

### TC-P10-1. The song is shown
**Given** `ST-A` sends a song title and artist. **When** it plays. **Then** Player line 2 reads *SP-1 · <song> · <details>*; a line wider than its box rolls.

### TC-P10-2. No song while the station is starting, or when the station sends none
**Given** `ST-A` sends a song. **When** the user presses Play and it is still *Buffering*. **Then** no song shows. **Given** `ST-B` sends none. **Then** Player line 2 shows only the speaker name; no placeholder.

---

## Group 5. Playing and the speakers (scenarios K1 to K7)

### TC-K1-1. The playing speaker goes away (relay)
**Given** `ST-A` playing on `SP-1`. **When** `SP-1` is switched off and `GONE` passes.
**Then**
- `SP-1` is marked *Not found*; the notice N5 says `SP-1` is gone.
- Player line 2 is empty; `SP-1` is not active; `ST-A` stays current.
- State *Paused*; the buffer keeps filling for `HOLD`.
- Play is disabled; volume and mute are disabled (TC-V1); a station's play button shows N1.

### TC-K1-2. The speaker returns within `HOLD`
**Given** TC-K1-1. **When** `SP-1` is switched on. **Then** it appears in the list only (not active). **When** the user loads `SP-1`. **Then** the pause moves to it (TC-B4a-1); Play resumes from the buffer. Nothing starts by itself.

### TC-K1-3. The speaker returns after `HOLD`
**Given** TC-K1-1 and `HOLD` passed (State *Stopped*). **When** `SP-1` is loaded and the user presses Play. **Then** a fresh start, not a resume.

### TC-K1-4. A direct speaker goes away
**Given** `ST-A` playing on `SP-D`. **When** `SP-D` goes away and `GONE` passes. **Then** as TC-K1-1 but State *Stopped* (no buffer).

### TC-K2-1. A speaker is turned on
**Given** the server runs; `SP-2` off. **When** `SP-2` is switched on. **Then** it appears in the speaker list without a click; it is not selected, loaded or active; the player is unchanged.

### TC-K2-2. The remembered speaker appears after `SEARCH`
**Given** TC-S2e-2. **Then** `SP-1` only appears in the list; Player line 2 stays empty.

### TC-K2-3. A speaker that was active returns
**Given** TC-K1-2 up to the return. **Then** `SP-1` is not made active by itself.

### TC-K3-1. The speaker is stopped from outside
**Given** `ST-A` playing on `SP-1` (relay). **When** the test stops `SP-1` from its own side. **Then** no error notice; State *Paused* with *Stopped on the speaker*; `ST-A` and `SP-1` stay; pressing Play resumes from the buffer.

### TC-K3-2. Direct speaker stopped from outside
**Given** `ST-A` playing on `SP-D`. **When** the test stops `SP-D`. **Then** State *Stopped*.

### TC-K4-1. Somebody else starts something on the speaker
**Given** `ST-A` playing on `SP-1`. **When** the test starts another stream on `SP-1`. **Then** Player line 2 says *The speaker plays something else*; State *Paused*; `ST-A` stays current; Stop and Play are enabled.

### TC-K4-2. Play replaces it
**Given** TC-K4-1. **When** the user presses Play. **Then** `SP-1` plays `ST-A` again from the buffer and the other stream is gone.

### TC-K5-1. Volume changed on the speaker
**Given** `ST-A` playing on `SP-1`. **When** the test changes `SP-1`'s volume on the speaker. **Then** the player's volume shows the new value within `SYNC`.

### TC-K5-2. Mute changed on the speaker
**Given** as TC-K5-1. **When** the test mutes `SP-1` on the speaker. **Then** the player shows mute within `SYNC`.

### TC-K6. The format is refused
**Given** `SP-REFUSE` active, `ST-A` current. **When** the user presses Play. **Then** TC-E2.

### TC-K7-1. Refresh keeps the list steady
**Given** `SP-1` and `SP-2` listed. **When** the user presses Refresh. **Then** both stay in place while the search runs; the active speaker stays in the player.

### TC-K7-2. A missing speaker is marked, not removed
**Given** `SP-2` listed, then switched off. **When** `GONE` passes and the user refreshes. **Then** `SP-2` is marked *Not found* and stays in the list.

### TC-K7-3. A missing speaker answers again
**Given** TC-K7-2. **When** `SP-2` is switched on and answers. **Then** the mark goes.

### TC-K7-4. After a server restart
**Given** `SP-2` marked *Not found*. **When** the server restarts with `SP-2` still off. **Then** `SP-2` is not in the list. If it answers, it is.

### TC-K7-5. The active speaker is never dropped by a refresh
**Given** `SP-1` active and answering. **When** the user presses Refresh repeatedly. **Then** Player line 2 keeps `SP-1` all the time.

---

## Group 6. Volume and mute (scenarios V1 to V4)

### TC-V1. No active speaker
**Given** TC-S1. **Then** the volume slider, the volume buttons and mute are disabled and show no value.

### TC-V2-1. Speaker active, nothing plays
**Given** TC-S2a (`SP-1`, *Stopped*). **Then** volume and mute are enabled and show `SP-1`'s volume. **When** the user raises the volume. **Then** the `SP-1` log shows a `volume` command and the value shown is the new one.

### TC-V2-2. A speaker that locks the volume while stopped
**Given** `SP-LOCK` active, *Stopped*. **Then** the volume and mute controls are greyed out and show the volume it is locked on. **When** the user hovers over them (desktop). **Then** the hint says `SP-LOCK` does not allow volume changes while it is stopped. **When** the user clicks or touches them. **Then** the notice N2 shows, every time; the value does not change; no `volume` command reaches `SP-LOCK`.

### TC-V2-3. The lock ends when it plays
**Given** TC-V2-2. **When** the user plays a station on `SP-LOCK`. **Then** the controls work.

### TC-V3. Mute, then change the volume
**Given** `ST-A` playing on `SP-1`. **When** the user presses mute. **Then** mute shows its state (icon changed and `aria-pressed` true) and `SP-1` is muted. **When** the user changes the volume. **Then** mute is off again.

### TC-V4-1. Another station keeps the volume
**Given** `ST-A` playing on `SP-1` at volume 40. **When** the user plays `ST-B`. **Then** the volume stays 40.

### TC-V4-2. Another speaker has its own volume
**Given** `SP-1` at volume 40, `SP-2` at volume 70, `ST-A` playing on `SP-1`. **When** the user loads `SP-2`. **Then** from the click the player shows 70 and the volume controls act on `SP-2`, also while the move is buffering; no `volume` command is sent to `SP-2` unless the user changes it.

---

## Group 7. Search, filter, sort, layout (scenarios F1 to F4)

### TC-F1-1. Search while a station plays
**Given** `ST-A` playing and selected. **When** the user types a search that hides `ST-A`. **Then** playing, the current station and the selection are not touched; the player still shows `ST-A`; the list does not show it.

### TC-F1-2. The search is cleared
**Given** TC-F1-1. **When** the search is cleared. **Then** `ST-A` shows again with its current mark, bars and selection.

### TC-F2-1. Enter selects, a second Enter plays
**Given** `SP-1` active; a search whose first result is `ST-B`. **When** the user presses Enter in the field. **Then** `ST-B` is selected; nothing plays. **When** the user presses Enter again. **Then** `ST-B` plays on `SP-1`.

### TC-F2-2. No active speaker
**Given** TC-S1; a search finds `ST-B`. **When** the user presses Enter twice. **Then** after the second Enter the notice N1 shows; nothing plays.

### TC-F2-3. The first result is the one that plays
**Given** `ST-B` is playing and is the first result. **When** the user presses Enter twice. **Then** nothing changes and no notice shows.

### TC-F2-4. A station is starting or switching
**Given** State *Buffering* or *Switching*. **When** the user presses Enter on a found station. **Then** the notice N3 shows; nothing else changes.

### TC-F3. A search without a result
**Given** `ST-A` playing. **When** the user searches for a name no station has. **Then** an empty notice shows; the player and the playing are unchanged.

### TC-F3a-1. Clear the search with Esc
**Given** a search text in the field and the field in focus. **When** the user presses Esc. **Then** the field is empty and the whole list shows; selection, current station and playing are unchanged.

### TC-F3a-2. Clear the search with the cross
**Given** as TC-F3a-1. **When** the user presses the ✕ of the field. **Then** the same.

### TC-F4. Layout, sort, filter
**Given** `ST-A` playing, `ST-B` selected. **When** the user changes between grid and list, sorts by a column, and applies a filter that still includes them. **Then** after each change the marks (current, bars, selected) are on the same stations; nothing plays or stops.

---

## Group 8. Failures (scenarios E1 to E8)

### TC-E1-1. The station is down
**Given** `SP-1` active; `ST-DOWN`. **When** the user presses the play button of `ST-DOWN` and `STATION_START` passes.
**Then**
- The notice N5 says `ST-DOWN` does not answer, with the reason.
- Player line 1 empties and `ST-DOWN` is no longer current: the look of TC-S2b (line 2 keeps `SP-1`, Play disabled).
- `ST-DOWN` is marked *down*.
- The server does not retry by itself (no new connection to `ST-DOWN` until the user presses play again).

### TC-E1-2. Try again
**Given** TC-E1-1. **When** the user presses the play button of `ST-DOWN` again. **Then** a new start (*Buffering*), and the same failure after `STATION_START`.

### TC-E1-3. A stream that stops for good
**Given** TC-P8-2 (the station did not come back within `RECONNECT`). **Then** the same as TC-E1-1 with the notice *The station stopped*.

### TC-E2-1. The speaker refuses the stream
**Given** `SP-REFUSE` active, `ST-A` current. **When** the user presses Play.
**Then**
- The notice N5 says `SP-REFUSE` cannot play this station, with the reason and a next step.
- Nothing is cleared: `ST-A` and `SP-REFUSE` stay in the player.
- State *Paused* (the buffer kept for `HOLD`); Play tries again.

### TC-E2-2. A direct speaker refuses
**Given** `SP-D` set to refuse. **Then** as TC-E2-1 but State *Stopped*.

### TC-E3-1. The speaker does not answer at all
**Given** `SP-DEAD` active. **When** the user presses Play and `SPEAKER_START` passes. **Then** the notice N5 says `SP-DEAD` did not answer; Player line 2 empties and `SP-DEAD` is not active; it is marked *Not found* and a search runs; `ST-A` stays current; the relay buffer is kept for `HOLD`.

### TC-E4-1. The server cannot be reached
**Given** `IF-1` showing `ST-A` playing. **When** the server is stopped (without a clean close). **Then** the interface shows *Connection lost*; all controls are disabled; the player does not show `ST-A` playing as if it were current.

### TC-E4-2. The server returns
**Given** TC-E4-1. **When** the server is back. **Then** the interface shows the actual state as the server holds it, with no reload.

### TC-E5-1. The server restarts
**Given** `ST-A` playing on `SP-1`. **When** the server restarts. **Then** TC-S2a: restored, *Stopped*, nothing plays.

### TC-E5-2. Relay speaker after a restart
**Given** as TC-E5-1. **Then** the `SP-1` log shows its stream ended and no new `stream` after the restart.

### TC-E6. A switch fails
**Given** `ST-A` playing; `ST-DOWN` in the list. **When** the user presses the play button of `ST-DOWN`; `STATION_START` passes.
**Then** `ST-A` keeps playing without a gap; the notice N5 says the switch failed; the current station goes back to `ST-A`; the player shows `ST-A`, State *Playing*; `ST-DOWN` is marked *down*.

### TC-E6-2. A paused old station
**Given** `ST-A` paused; the user presses the play button of `ST-DOWN` (A4, buffer dropped); it fails. **Then** nothing sounds to go back to: TC-E1-1 (the station line empties).

### TC-E7-1. The device that runs Streamer sleeps (relay)
**Given** `ST-A` playing on `SP-1`. **When** the machine sleeps and wakes. **Then** State *Stopped* with the reason (*Streamer was asleep*); `ST-A` and `SP-1` stay; Play is a fresh start.

### TC-E7-2. The device that runs Streamer sleeps (direct)
**Given** `ST-A` playing on `SP-D`, which plays on by itself. **When** the machine sleeps and wakes. **Then** the player shows what `SP-D` reports (*Playing*).

### TC-E8. The device showing an interface sleeps
**Given** `IF-1` showing `ST-A` playing; meanwhile `ST-A` is stopped from `IF-2` and a notice N1 was shown on `IF-2`. **When** `IF-1` wakes. **Then** it shows the server's actual state (*Stopped*); the missed notice is not shown.

---

## Group 9. More than one interface (scenarios M1 to M5)

### TC-M1-1. A change shows on the other interface
**Given** `IF-1` and `IF-2` open. **When** `ST-A` is played on `IF-1`. **Then** within `SYNC` `IF-2` shows the same station, speaker, state and volume.

### TC-M1-2. Loading and stopping show too
**Given** TC-M1-1. **When** `SP-2` is loaded on `IF-2`, then Stop is pressed on `IF-1`. **Then** each shows on the other within `SYNC`.

### TC-M1-3. The selection is per interface
**Given** TC-M1-1. **When** `ST-C` is selected on `IF-1`. **Then** `IF-2`'s selection is unchanged.

### TC-M2. Two presses at the same moment
**Given** `IF-1` and `IF-2`. **When** both press a different station's play button at the same moment. **Then** the later one the server handles is the current station on both; no error shows on the earlier.

### TC-M3. Close an interface
**Given** `ST-A` playing. **When** `IF-1` is closed (or goes to another site). **Then** `ST-A` goes on playing on `SP-1`; `IF-2` sees no change.

### TC-M4-1. A failure is shared
**Given** `IF-1` and `IF-2` open. **When** a play of `ST-DOWN` fails (TC-E1-1). **Then** both interfaces show the notice N5 and the changed player.

### TC-M4-2. A notice about a press is not
**Given** TC-S1 on both. **When** the user presses a play button on `IF-1`. **Then** the notice N1 shows on `IF-1` only.

### TC-M5. The same speaker's settings
**Given** both interfaces show `SP-2`'s settings. **When** each changes a setting at nearly the same time. **Then** the last change the server received wins and both show it within `SYNC`.

---

## Group 10. Speaker settings (scenarios G1, G2)

### TC-G1-1. A setting of the active speaker while it plays
**Given** `ST-A` playing on `SP-1`. **When** the user changes its quality. **Then** the player says *Applies at the next play*; the sound is not interrupted.

### TC-G1-2. The next play applies it
**Given** TC-G1-1. **When** the user presses Stop, then Play. **Then** the new quality is used (the `SP-1` log shows the stream in the new format).

### TC-G1-3. A speaker move applies it
**Given** as TC-G1-1. **When** the user loads `SP-2` then `SP-1` again. **Then** the new quality is used.

### TC-G1-4. A resume does not
**Given** as TC-G1-1 but paused. **When** the user presses Play. **Then** the stream continues in the old format (the buffer is the same).

### TC-G2. A speaker that is not active
**Given** `SP-2` selected, not active. **When** the user changes its settings. **Then** they are saved; the player is unchanged; `SP-2` is not loaded.

---

## Group 11. Notices (N1 to N6)

All notice cases check the common rules: near the control, every time, gone after `NOTICE`, does not block the interface, does not change what is selected, current or active, does not open or point at the speaker list.

### TC-N1-1. No active speaker
**Given** TC-S1. **When** the user presses a station's play button. **Then** the notice *Please select a speaker to play the station* shows near the button and is gone after `NOTICE`.

### TC-N1-2. It repeats
**Given** TC-N1-1. **When** the user presses it again right away. **Then** the notice shows again (restarted, one at a time).

### TC-N1-3. The common rules
**Given** TC-N1-1. **Then** meanwhile the rest of the interface still works (a station can be selected); the selection, current station and active speaker are unchanged; the speaker list is not opened.

### TC-N2. Volume is locked
**Given** TC-V2-2. **Then** the notice *SP-LOCK does not allow volume changes while it is stopped* shows on a click, every time.

### TC-N3-1. A change is under way (station)
**Given** State *Buffering*. **When** the user presses another station's play button. **Then** the notice *Please wait, <name> is starting* shows with the name of the starting station; nothing changes.

### TC-N3-2. A change is under way (speaker)
**Given** State *Switching*. **When** the user presses a load button. **Then** the same notice; nothing changes.

### TC-N4-1. Still looking for the speaker
**Given** TC-S2e-1 while the search runs. **When** the user presses a station's play button. **Then** the notice *Still looking for SP-1* shows.

### TC-N4-2. After `SEARCH`
**Given** TC-S2e-2 after `SEARCH`. **When** the user presses a play button. **Then** the notice N1 shows, not N4.

### TC-N5-1. A failure
**Given** TC-E1-1. **Then** the notice shows the failure in words with the reason, near the player, and is gone after `NOTICE`; the cause of the failure stays visible in the player (the emptied line).

### TC-N5-2. A next step
**Given** TC-E2-1. **Then** the notice names a next step.

### TC-N6. The current station is hidden
**Given** TC-A9-3. **Then** the notice *<name> is hidden by the search or filter* shows; nothing changes.

---

## Rule coverage

Each rule is exercised by at least these cases.

| Rule | Cases |
| --- | --- |
| R1 Select, Play, Load are separate | TC-A1, TC-A2, TC-B1, TC-B2, TC-P1-2 |
| R2 The player shows the current station and the active speaker | TC-S1, TC-S2a-d, TC-A1, TC-B1 |
| R3 Play/Pause acts on current station and active speaker | TC-P1-1, TC-P2-1, TC-K1-1, TC-S2b, TC-S2c |
| R4 Stop enabled or disabled | TC-P4, TC-P5-3, TC-P7, TC-S2a |
| R5 A station's play button and its notices | TC-A2a, TC-A3, TC-N1-1, TC-N3-1, TC-N4-1 |
| R6 The load button, selecting by click | TC-B1, TC-B2, TC-A1, TC-A1-2 |
| R7 The two marks, bars | TC-A1, TC-P2-1, TC-A5, TC-F4 |
| R8 One speaker, one station | TC-A4-1, TC-B7, TC-K4-2, TC-M2 |
| R9 A failure is said, no endless spinning | TC-E1-1, TC-E2-1, TC-E3-1, TC-B4b-1, TC-P8-2 |
| R10 The server never decides for the user | TC-S2a-2, TC-S2c-2, TC-B3, TC-K1-2, TC-K2-3 |
| R11 All interfaces show the same | TC-M1-1, TC-M1-2, TC-M4-1 |
| R12 Loading a speaker moves the stream | TC-B4-1, TC-B4-2, TC-B4-3, TC-B4a-1, TC-B4a-2 |
| R13 Paused when the speaker stops being fed | TC-B4b-1, TC-K1-1, TC-K3-1, TC-K4-1, TC-E2-1 |
| R14 One change at a time | TC-A3, TC-P5-2, TC-P6, TC-B5, TC-F2-4 |
| R15 Hover hints on inactive controls | TC-P1-3, TC-V2-2 |
| R16 Closing an interface changes nothing | TC-M3 |
| R17 A failure clears what failed | TC-E1-1, TC-E3-1, TC-B4b-1, TC-E2-1 (nothing cleared) |
