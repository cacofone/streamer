# Scenarios

How the streamer should behave, written as the user sees it. These are the **ideal** scenarios, not a description of what the code does today. Where the code differs, the code is wrong.

## Words

| Word | Meaning |
| --- | --- |
| Server | The streamer program. It holds the state (current station, active speaker, what plays), remembers it, and feeds the speakers. |
| Interface | A web page that shows the server and controls it. Several interfaces can be open at once (M1). |
| Player | The panel at the bottom of the interface's main area. |
| Station list / Speaker list | The stations of the main area, and the speakers of the side bar. |
| **Select** | Mark a station or a speaker in its list, to look at it. For a speaker its row opens and shows its settings. Selecting changes **only the list** (and, for a station while nothing plays, what the player shows, see A1). Nothing plays. |
| **Play** | Start a station. It sounds on the active speaker. Only a station can be played. |
| **Load** | Put a speaker into the player: it is where stations sound. Only a speaker can be loaded. A speaker that has been loaded is the **active** speaker: the action is Load, the state is Active. |
| Current station | The station the player shows on its first line: the one last played (it stays after Stop), or the one restored at server start (S2). |
| Active speaker | The speaker the player shows on its second line: the one that was last loaded. |
| Buffer | The station's audio held by the server: a FIFO of `BUFFER` seconds (P2). It belongs to the station, not to the speaker, so it survives a pause and a speaker move. |
| Relay / Direct | How a speaker is fed, set per speaker. **Relay** (the default): the server fetches the station and sends it on from the buffer. **Direct**: the speaker fetches the station itself; the server holds no buffer for it. |

A station is recognised by its address, a speaker by its uuid.

What each event applies to:

| Event | Station | Speaker |
| --- | --- | --- |
| Select | yes | yes |
| Play | yes | no |
| Load | no | yes |

Playing a station selects it. Loading a speaker selects it. Selecting never plays or loads.

**Two meanings of "select".** The event **Select** is what the lists do (the cursor). The words on the screen are plain language, seen from the player: an empty player says *Select a station* and *Select a speaker*, and the notice N1 says *Please select a speaker to play the station*. From the player's point of view this is right: it asks for a station and a speaker to be chosen. The scenarios use **Select**, **Play** and **Load** only for the events; the quoted screen text is kept as it is.

Playback states: **stopped** (nothing sounds: after Stop, after a restore, after `HOLD`), **buffering** (a station or a speaker is starting, nothing of it sounds yet), **playing**, **paused** (the speaker is not fed; the buffer keeps filling for at most `HOLD`), **switching** (a new station buffers while the old one sounds), **reconnecting**. A failure is not a state: it shows as a failure notice (N5), and it empties the line of what failed (R17).

## Time limits

Named constants, kept in one place in the code so they can be adjusted later. The scenarios use the names.

| Name | What it limits | Value |
| --- | --- | --- |
| `HOLD` | No speaker is fed (pause, a speaker that cannot play or is gone): after this the station connection closes, the buffer is dropped, the state is Stopped. | 10 min |
| `BUFFER` | Length of the FIFO: the most the listener is behind live, and how long a station hiccup is covered. | 5 s |
| `STATION_START` | Longest wait for a station to send audio, then a station failure (E1). | 10 s |
| `SPEAKER_START` | Longest wait for a speaker that accepted the stream to sound, then a speaker failure (E3). | 10 s |
| `RECONNECT` | Longest wait for a dropped station to come back, then a station failure (P8, E1). | 20 s |
| `SEARCH` | The speaker search at server start, for the remembered speaker (S2e). | 5 s |
| `GONE` | A speaker that stops answering is marked *Not found* (K1, K7, B10). | 30 s |
| `NOTICE` | How long a notice (N1 to N6) stays visible. | 4 s |
| `SYNC` | Longest delay before a change shows on the other interfaces, or a change made on the speaker shows on the interface (M1, K5). | 1 s |

The waits are maxima: what succeeds sooner happens sooner.

## Rules that hold in every scenario

- **R1.** There are three events: Select (stations and speakers), Play (stations), Load (speakers). They are separate acts.
- **R2.** The player shows the **current station** and the **active speaker**, never merely selected ones. Two lines: the station, and under it the speaker. A missing one is an empty line with a hint (*Select a station*, *Select a speaker*); when both are missing only the station is asked for. The special texts of S2e, S3 and S4 replace the hint where they apply.
- **R3.** The Play/Pause button of the player acts on the current station and the active speaker. It plays when both exist and the speaker can be reached (K1), pauses while playing, and is inactive while a station or a speaker is starting (R14).
- **R4.** Stop is enabled when something is buffering, playing, switching, reconnecting or paused. It is disabled when stopped.
- **R5.** The play button of a station in the list is always clickable, except on the station that plays (A5). With an active speaker it plays that station: it becomes the current station and starts at once. Otherwise nothing starts and a notice says why: no active speaker (N1), a change is under way (N3), the remembered speaker is still being looked for (N4).
- **R6.** A speaker has a **load button**: a bar followed by a play triangle (`|>`), drawn as an outline. It loads that speaker, and loading does not open the row. Clicking the row elsewhere only selects, and opens or closes it with a short unfold (as fast as the other fades). On the active speaker the same button is a frosted round glyph button with no text, and it brightens under the pointer like every frosted button. The row shows the name and the buttons only: no model and no address; *Not found* shows when the speaker is gone. A station is selected the same way: a click anywhere on it except its play button selects it. A double-click does the same as a single click.
- **R7.** Each list shows two marks: **selected** (the cursor) and, in the station list, the current station, in the speaker list, the active speaker. A station that is playing or paused shows the bars as well (still when paused). The selected and the current/active can be the same item or two different ones. In the station list **one card is highlighted: the station the player shows** (the current station, or while nothing plays the selected one). The active speaker's row has the frame of the playing station's card.
- **R8.** One speaker plays one station at a time. Playing a station on a speaker replaces the one that sounds.
- **R9.** Every failure is said on the interface, in words, where it happened, and the interface returns to a state the user can act from. Nothing is left spinning: every wait has a time limit.
- **R10.** The server never decides for the user: it does not select, load, play or resume by itself, except to restore the current station and active speaker at server start (S2).
- **R11.** All interfaces show the same current station, active speaker, state and volume (M1). The selection is per interface.
- **R12.** Loading another speaker while a station plays **moves the stream**: the old speaker is stopped at once, and the station resumes on the new speaker from the buffer (B4). Loading a speaker while paused moves the pause; while stopped it only loads it (B4a, B3).
- **R13.** When the speaker stops being fed for any reason other than the user's Stop (it was stopped on the speaker itself, something else started on it, it refuses the stream, it failed or is gone), the state becomes **Paused**: the buffer keeps filling for `HOLD`, and the interface says why. Play resumes from the buffer (P3); if the speaker failed or is gone it is no longer active (R17), and loading a speaker moves the pause to it (B4a). Nothing resumes by itself. A **direct** speaker has no buffer: for it the state becomes Stopped.
- **R14.** **One change at a time.** While a station is starting (buffering) or switching, the player's Play/Pause is inactive and Stop is active. The play button of any other station, and the load button of any speaker, show the notice N3 and change nothing. Stop is the way out.
- **R15.** An inactive or greyed control has a hover hint that says why, e.g. *Wait until <name> plays* (the player's Play/Pause during R14), *<name> does not allow volume changes while it is stopped* (volume and mute in V2).
- **R16.** Closing or leaving an interface (closing the tab, going to another site) changes nothing on the server: what plays goes on playing.
- **R17.** **Failures.** A failure shows as a failure notice (N5) with the reason, and empties the player's line of what failed. A **station failure** (it does not answer, it stopped: E1, P8) clears the current station. A **speaker failure** (the speaker does not answer or is gone: E3, K1, B4b) clears the active speaker. A speaker that works but refuses this stream (format, address: E2) is a failure of the stream: nothing is cleared.
- **R18.** **Direct shows no buffer.** While the active speaker is set to Direct, the player shows no buffer line, no bar and nothing about a buffer: Streamer holds none.

Notation: `Player:`, `Stations:`, `Speakers:` say what each shows. *Open* marks a decision still to be made.

## State and event table

| State | Player Play/Pause | Stop | Another station's play button | The current station's play button | Load another speaker |
| --- | --- | --- | --- | --- | --- |
| Stopped | Play: fresh start (P1) | off | plays it (P1) | fresh start (P1) | only loads (B3) |
| Buffering | inactive (R14) | on (P7) | N3 | busy, not clickable | N3 |
| Playing | Pause (P2) | on | switches (P5) | none: the wave, not clickable (A5) | moves the stream (B4) |
| Paused | Play: resume (P3) | on | plays it, buffer dropped (A4) | resume (A6) | moves the pause (B4a) |
| Switching | inactive (R14) | on: both stop (P5) | N3 | new station: busy; old station: the wave | N3 |
| Reconnecting | Pause: becomes Paused (P2a) | on | plays it | the wave | moves the stream |

---

## 1. Start

Opening or reloading an interface is not a start: it shows the server's state as it is (M1). The scenarios below happen when the **server** starts (E5). What is remembered is kept by the server, not by an interface.

### S1. First start, nothing remembered, speakers found
- Player: title *Select a station*, no speaker line. Play, Stop, Volume, Mute disabled.
- Stations: all listed, nothing marked. Their play buttons answer with the notice N1 (no speaker is active).
- Speakers: all found speakers listed, nothing marked.

### S2. Server start: the player is populated with the last played station and the last active speaker
- Each one is restored **on its own**, if it is still available: the station if it is still in the station list, the speaker if it is in the speaker list. The result is one of four cases (S2a to S2d).
- Nothing plays (R10). There is no setting to play on launch.
- Available means available now. A speaker that is slow to answer is waited for during `SEARCH` (S2e).

### S2a. Both available
- Player: the station and the speaker, state *Stopped*. Play enabled, Stop disabled.
- Stations: the current station marked. Speakers: the active one marked.

### S2b. The station is gone (removed from the list while the server was off), the speaker is available
- Player: the station line is empty (*Select a station*); the speaker line shows the speaker. Play disabled.
- Speakers: the active one marked. Stations: nothing marked; their play buttons play on this speaker.

### S2c. The speaker is gone (off, moved, renamed beyond finding), the station is available
- Player: the station line shows the station; the speaker line is empty (*Select a speaker*). Play disabled.
- Stations: the current station marked; their play buttons answer with N1.
- The server keeps remembering the speaker until another one is loaded: if it is on at the next server start, it is restored.

### S2d. Both are gone
- Player: both lines empty; as the first start (S1).

### S2e. The speaker answers late
- During `SEARCH`, the speaker line shows *Looking for <name>...* (the name that was remembered), and the play buttons of the stations answer with N4. If the speaker answers within `SEARCH`, it becomes active as in S2a or S2b, unless an interface loaded a speaker meanwhile: a Load by the user always wins. If `SEARCH` ends without it, S2c or S2d applies.
- The player shows the remembered speaker only if it is in the speaker list. A remembered speaker that appears after `SEARCH` only appears in the list (K2); the player stays empty.

### S3. Start, no speakers found
- Speakers: *No speakers found*, with Refresh. A search runs; a speaker that answers appears at once.
- Stations: play buttons answer with N1 (the notice may add *No speakers found*); stations can still be selected. Player: the speaker line says *No speakers found*, Play disabled.

### S4. Start, the station list cannot be loaded
- Stations: an empty notice that says why, with a retry. Speakers work as in S1.
- The remembered speaker is **relay**: the player shows the speaker; the station line waits until the station list is loaded, and shows the remembered station only if it is in it While it waits, the station line says *Loading stations...*; if loading fails, the line stays empty.
- The remembered speaker is **direct**: the player shows whatever the speaker is doing.

---

## 2. Stations: select and play

### A1. Select a station
- By a click (or double-click) anywhere on the station except its play button (R6).
- Stations: it is marked selected (highlighted). There is no details bar: the card shows what there is. The previous selection is unmarked.
- Player: while a station plays, is paused or starts, **unchanged**. While nothing plays (empty, or stopped), the selected station **replaces** the station in the player of this interface; it does not start, Play starts it. Speakers: unchanged. Nothing plays, nothing stops.

### A2. Select a station, no active speaker
- As A1: the player shows the selected station, with no speaker (Play stays disabled).
- To get the station playing: load a speaker (B2), then press the play button of the station.

### A2a. Press the play button of a station, no active speaker
- Nothing starts and nothing changes in the player; the station is not selected or made current. The notice N1 appears, **every time** the button is pressed.

### A3. Press the play button of a station, a speaker is active, nothing plays
- The station becomes selected and current. Player: station and speaker, *Buffering*, spinner, buffer filling; Play/Pause inactive, Stop enabled. The station's play button is busy (R14). When the speaker sounds: *Playing*, bars, the wave on the station.
- No audio from the station within `STATION_START`: E1.

### A4. Press the play button of another station while one plays
- The new station becomes current and selected at once. The old one keeps sounding until the new one is ready, then the sound switches (P5).
- If the old one is paused, the new one starts at once (A3) and the paused buffer is dropped.

### A5. The station that plays
- It has no play button: it shows the playing wave (three lines), which is not clickable. The player's Pause button is the only way to pause.

### A6. Press the play button of the current station when it is paused or stopped
- A paused station shows its play button again. Paused: resumes (P3). Stopped, or restored at server start: a fresh start (P1).

### A7. Select a station that is marked down
- Allowed. The card says *Station is down*. Its play button tries; if it fails see E1.

### A8. The current or selected station is hidden by a search or filter, or removed
- Hidden by a search or filter: both stay. The player still shows the current station; the list simply shows no mark for what is hidden. Nothing is cleared.
- Removed from the station list for good: the selection is cleared and a notice says why. The current station stays while it plays or is paused. Once it is stopped (by Stop or by `HOLD`), it is cleared as current: the player looks like S2b (empty station line, the speaker stays, Play disabled).

### A9. Click the station icon in the player
- The station list scrolls to the current station and selects it. Only the station icon does this; the rest of the player, and the speaker line, do not.
- If the current station is hidden by a search or filter, nothing changes and the notice N6 says so.

---

## 3. Speakers: select and load

### B1. Select a speaker
- Speakers: the row is marked selected and opens with its settings (Relay or Direct and the quality). Player: **unchanged**. Stations: unchanged. Nothing plays or stops.
- This is the reason Select exists for speakers: to look at and configure a speaker without touching what the player does.

### B2. Load a speaker, no station is current
- The speaker becomes selected and active. Player: the speaker line is shown; title *Select a station*. Play and Stop disabled.
- Stations: their play buttons now play.

### B3. Load a speaker, a station is current, nothing plays
- Player: station and speaker. Play enabled. Nothing starts (R10).

### B4. Load another speaker while the station plays
- The old speaker is stopped at once. There is no gapless move: a short silence is by design.
- The new speaker becomes active and selected at the click. Player: the station stays, the speaker line shows the new speaker, state *Buffering*, then *Playing*. Volume and mute act on the new speaker from the click (V4).
- The station connection keeps running and the buffer keeps filling, as in a pause. When the new speaker is ready it is sent the buffer from its **oldest remaining block** (P3): the listener skips about as much audio as the move took.
- Speakers: the new one is marked active and playing; the old one loses both marks.
- The new speaker is **direct**: it fetches the station itself and plays live. The old speaker was **direct**: there is no buffer, so the new speaker is a fresh start (P1).
- Stop before the new speaker sounds: nothing plays; the station stays current and the new speaker stays active.
- The new speaker does not sound within `SPEAKER_START`: B4b.

### B4a. Load another speaker while paused or stopped
- Paused: the same move as B4, but the new speaker stays paused; Play resumes on it from the buffer (P3). Stopped: only the speaker line changes. Nothing starts (R10).

### B4b. The new speaker cannot play the stream
- In every case the state is Paused (R13) and the buffer is kept for `HOLD`. The old speaker is not restarted by itself (R10). After `HOLD`: Stopped.
- **The speaker is at fault** (it does not answer within `SPEAKER_START`, it is gone): a speaker failure (R17, E3). The speaker line empties and the speaker is no longer active (it stays selected). Loading a speaker, the old one included, moves the pause to it (B4a).
- **The stream is at fault** (format or address refused): E2. The speaker stays active; Play tries again, and loading another speaker moves the pause to it.
- A new speaker that plays something else is not a failure: B7.

### B5. Load another speaker while a station is starting or switching
- The notice N3 shows; nothing changes (R14). The speaker can be loaded once the station plays.

### B6. Load the speaker that is already active
- Nothing changes. If it plays, nothing is interrupted.

### B7. Load a speaker that plays something else (not started from here)
- It becomes active. Player shows *The speaker plays something else*. Play replaces it, and the player says what it replaced.

### B8. Load a speaker that does not answer any more
- A notice says *<name> did not answer*. The previously active speaker stays active. The speaker is marked *Not found* and the search runs again.

### B9. Change the settings of a speaker
- Settings are those of the **selected** speaker (B1). Changing them never loads the speaker and never touches the player. A setting of the active speaker applies at the next play (G1).

### B10. The selected speaker is not found any more
- It stays selected and its row stays open, marked *Not found*; its settings can be read but not changed. When it returns, it is editable again. A refresh that does not find it does not clear the selection.

---

## 4. Play, pause, resume, stop

### P1. Play (station current, speaker active)
- By the player's Play button or by the play button of a station. Player: *Buffering*, spinner, buffer filling, Play/Pause inactive, Stop enabled (R14). Stations: the station shows the buffering ring.
- When the speaker sounds: *Playing*, bars, spinner gone, the button shows Pause, volume enabled.

### P2. Pause
- The speaker is told to pause at once, so it falls silent without playing out its own buffer. The server **keeps receiving the station into the buffer**. The buffer is a fixed-length FIFO of `BUFFER` seconds: every second a new block comes in and, when it is full, the oldest block is pushed out.
- Example, with a buffer of 5 one-second blocks: at the pause it holds 5 4 3 2 1 (1 is the oldest). Two seconds later it holds 7 6 5 4 3: blocks 1 and 2 are gone.
- Player: *Paused*, the button shows Play. The current station keeps its mark, bars still, and shows its play button again (A6). The buffer bar stays full.
- After `HOLD` paused, the station connection closes and the buffer is dropped: *Stopped*, with the reason (*Stopped: no speaker played for 10 minutes*). Station and speaker stay; Play is a fresh start (P1).
- A speaker set to **direct** (it fetches the station itself) cannot do this: for it, pause means stop and resume plays live. The player says so (*Paused: this speaker plays live again on resume*).

### P2a. The station drops while paused
- The buffer stops filling and keeps what it has. Player stays *Paused* and says *Station stopped sending*. Resume plays what is left, then reconnects (P8). If the buffer is empty, resume is a fresh start (P1).

### P3. Resume
- The speaker is stopped and given the stream again at the same address, and is sent the buffer from its **oldest remaining block**: 3, 4, 5 ... in the example. That is not where it was paused: the audio that fell out of the buffer in the meantime is skipped, and the sound continues from the FIFO.
- A pause lasts at most `HOLD` (P2). The audio that fell out of the FIFO is skipped: a short pause loses its own length (2 s paused, 2 s skipped). After a longer pause the whole buffer is new: in the example, 100 s later it holds 105 104 103 102 101 and resume plays 101, that is the live edge minus the buffer length. The listener is never more than `BUFFER` behind live.
- No rebuffering: the buffer is full when it resumes (except after P2a). Player: *Playing* at once.
- The buffer is the same one that feeds the speaker; there is no separate pause buffer.

### P4. Stop
- The speaker stops. The current station and the active speaker **stay**. Player: *Stopped*, Play enabled, Stop disabled.

### P5. Switch station while playing (A4)
- The new station buffers while the old one plays on; when it is ready the sound switches. No gap is aimed for, none is promised. The old one stops. The player shows the new station at once, with *Switching* and the buffer of the new one.
- During the switch (R14): the player's Play/Pause is inactive, Stop is active. The old station shows the playing wave, not clickable. The new station's play button is busy. Every other station's play button, and every load button, show N3.
- Stop before the switch: both stop; the new station stays current. There is no other cancel.

### P6. Press another station while a switch is buffering
- The notice N3 shows; nothing changes (R14).

### P7. Stop while buffering
- Buffering is cancelled. Station and speaker stay. Player: *Stopped*.

### P8. Dropped stream while playing
- The buffer plays on for up to `BUFFER`. Player: *Reconnecting*. If the station comes back it goes on without a click. If not within `RECONNECT`: a station failure (R17, E1), with *The station stopped*.

### P9. Slow station, low buffer
- The buffer level is shown (good, low, empty), not hidden. A low buffer does not stop the playing.
- The buffer runs empty: the speaker goes silent and the state is *Buffering* until the buffer holds enough again, then *Playing*. Nothing arrives within `RECONNECT`: a station failure (R17, E1).

### P10. The song
- When the station sends the song (title, artist), the player shows it on the speaker line, after the speaker: *<speaker> · <song> · <details>*. A line too wide for its box rolls. While the station is starting, no song is shown. When the station sends none, nothing is shown in its place.

---

## 5. Playing and the speakers

### K1. The playing speaker goes away (power off, network, restart after an update)
- After `GONE` the speaker is marked *Not found*. This is a speaker failure (R17): the notice N5 says *<name> is gone*, the speaker line empties, and the speaker is no longer active. The station stays current.
- State *Paused* (R13): the buffer keeps filling for `HOLD`. A **direct** speaker: *Stopped*.
- Play is disabled; the station play buttons answer with N1; volume and mute are disabled (V1).
- When the speaker returns, it only appears in the list (K2). Loading it, or another speaker, moves the pause to it (B4a); within `HOLD`, Play then resumes from the buffer, later it is a fresh start. Nothing starts by itself.

### K2. A speaker is turned on while the server runs
- It appears in the speaker list by itself. It is not selected, loaded or made active by itself (R10), also when it is the speaker remembered at server start: that one is only waited for during `SEARCH` (S2e). A speaker that was active before it went away (K1) is not made active again by itself.

### K3. The speaker is stopped from outside (remote, its own button, another app)
- Player follows without an error: *Paused* with *Stopped on the speaker* (R13); Play resumes from the buffer. A **direct** speaker: *Stopped*. Station and speaker stay.

### K4. Somebody else starts something else on the speaker
- Player: *The speaker plays something else*, state *Paused* (R13). The station stays current, Stop enabled, Play enabled: Play replaces what the speaker plays and resumes from the buffer.

### K5. Volume or mute changed on the speaker itself
- The player's volume follows within `SYNC`.

### K6. Speaker does not support the station (format refused)
- See E2.

### K7. Refresh speakers
- The Refresh speakers button is below the speaker list; Refresh streams (checking every station) is in the Library group. The list is searched again. Speakers stay in place while searching; a missing one is marked *Not found* after `GONE`, it is not removed at once. It stays in the list, marked, while the server runs; if it answers again the mark goes. It is not listed after a server restart unless it answers. The active speaker is never dropped from the player by a refresh.

---

## 6. Volume and mute

### V1. No active speaker
- Volume and mute are disabled and show no value.

### V2. Speaker active, nothing plays
- Volume works on the speaker (it is the speaker's). Value shown.
- A speaker that does not allow volume changes while stopped: the volume and mute controls are **greyed out** and show the volume the speaker is locked on to. On a desktop a hover hint says why; on a touch screen, and on a click, the notice N2 shows (every time).

### V3. Mute, then change the volume
- Changing the volume un-mutes. Mute shows its state clearly.

### V4. Play another station, or load another speaker
- Volume belongs to the **speaker**, not to the station. Playing another station keeps it. Loading another speaker shows the volume of that speaker from the click, also during a move (B4). It is never carried over silently from one speaker to another (a loud speaker next to a quiet one).

---

## 7. Search, filter, sort, layout

### F1. Search while a station plays
- Playing, the current station and the selection are not touched. If they are outside the result, they are not marked in the list, but the player still shows the current station.

### F2. Enter in the search field
- Selects the first station found. A second Enter plays it (needs an active speaker; otherwise the notice N1 shows).
- If that station is the one playing, Enter does nothing. While a station is starting or switching, Enter shows N3 (R14).

### F3. Search without a result
- Empty notice, the player is unchanged.

### F3a. Clear the search (Esc in the field, or its ✕)
- The search is emptied and the whole list is shown. The selection, the current station and what plays stay (F1).

### F4. Change layout (grid, list), sort or filter
- Selection, current station and playing are kept; the marks follow the stations.

---

## 8. Failures

### E1. The station is down or cannot be opened
- No audio within `STATION_START`, or the station cannot be opened: a station failure (R17). The notice N5 says *<name> does not answer* (the reason in words). The station line empties and the station is no longer current: the player looks like S2b (the speaker stays, Play disabled). To try again, press the station's play button in the list.
- Stations: the station is marked *down*. The server does not retry in a loop.

### E2. The speaker refuses the stream (format, address)
- A failure of the stream, not of the speaker (R17). The notice N5 says *<name> cannot play this station*, with the reason when known and a next step (e.g. *Try another quality in the speaker settings*). Nothing is cleared: station and speaker stay.
- State *Paused*, a relay station kept in the buffer for `HOLD` (R13); a direct speaker: *Stopped*. Play tries again.

### E3. The speaker does not answer at all
- Nothing sounds within `SPEAKER_START`, or the speaker does not answer: a speaker failure (R17). The notice N5 says *<name> did not answer*. The speaker line empties and the speaker is no longer active; it is marked *Not found* and the search runs. The station stays current; a relay station is kept in the buffer for `HOLD` (R13).

### E4. The server cannot be reached by the interface
- Nothing changes on its own. When the user presses a control and the server cannot be reached, the notice *Server not reachable* shows. When the server returns, the interface shows the actual state as the server holds it.

### E5. The server restarts
- The current station and the active speaker that were saved come back (S2). Whatever played on a relay speaker has stopped; nothing starts by itself.

### E6. A failure while another station plays (a switch fails)
- The old one keeps playing. The notice N5 says the switch failed. The current station goes back to the one that plays (A4 had made the new one current at once), and the player returns to showing it. No silence.

### E7. The device that runs Streamer sleeps
- **Relay**: the stream stops. On waking: *Stopped*, with the reason; station and speaker stay; Play is a fresh start.
- **Direct**: the speaker played on by itself. On waking, the player shows what the speaker reports (e.g. *Playing*).

### E8. The device showing an interface sleeps
- On waking, the interface shows the server's actual state (M1). Notices it missed are not shown.

---

## 9. More than one interface

### M1. Two interfaces open
- Both show the same current station, active speaker, state and volume. Playing, loading and stopping in one show in the other within `SYNC`. Selecting is per interface: browsing in one does not move the selection in the other.

### M2. Two interfaces press Play at the same moment
- The later wins (R8). Both interfaces show the result; the earlier gets no error.

### M3. Close or leave an interface
- Nothing changes on the server (R16): what plays goes on playing, on the same speaker. The other interfaces see no change.

### M4. A failure or a notice with two interfaces open
- A failure (N5) changes the shared state: every interface shows it. A notice about a press (N1, N2, N3, N4, N6) shows only on the interface where it was pressed.

### M5. Two interfaces change the settings of the same speaker
- Settings belong to the server. The last change wins, and every interface shows it within `SYNC`.

---

## 10. Speaker settings

### G1. Change a setting (playback, quality) of the active speaker while it plays
- Takes effect at the next play: a fresh start (P1) or a speaker move (B4). A resume (P3) does not count: it continues the same stream. The player says *Applies at the next play*. What plays is not interrupted.

### G2. Change a setting of a speaker that is not active
- Allowed (B9). It does not load the speaker.

---

## 11. Notices

All notices follow N1's rules: near the control, every time, gone after `NOTICE`, they do not block the interface, they change nothing, they do not point at the speaker list.

### N1. A station is played and no speaker is active
- A notice pops up near the button: *Please select a speaker to play the station*. It goes away by itself after `NOTICE`, and appears again on every press. It does not block the interface, and it does not change what is selected, current or active.
- The notice only says it. It does not open the speaker list or point at it: finding a speaker is the user's job (R10).

### N2. The volume of a speaker that does not allow it is pressed
- *<name> does not allow volume changes while it is stopped*. Nothing changes; the shown value stays.

### N3. A station is played, or a speaker loaded, while a station is starting or switching
- *Please wait, <name> is starting* (the station that is starting). Nothing changes (R14).

### N4. A station is played while the remembered speaker is looked for at server start
- *Still looking for <name>* (the remembered speaker), during `SEARCH` only (S2e). After `SEARCH`, N1 applies.

### N5. A failure
- The failure in words, with the reason and, where there is one, a next step (R17; E1, E2, E3, E6, K1, P8, B4b). Near the player; same rules as N1: it goes away after `NOTICE`.

### N6. The station icon in the player is clicked while the current station is hidden
- *<name> is hidden by the search or filter* (A9). Nothing changes.

---

## Open questions

1. ~~Wording of the hints~~ Decided: the screen text stays *Select a station*, *Select a speaker* and N1 *Please select a speaker to play the station*. It is written from the player's side, where "select" means "choose", not the Select event of the lists.
2. ~~V2~~ Decided: the controls are greyed out and show the locked volume; a hover hint on a desktop, the notice N2 on a click or touch.
3. ~~Hint on a grey play button~~ Decided: the button is not grey; it answers with the notice N1 on every press. The notice does not open the speaker list.
4. ~~The look of the load button~~ Decided: `|>`, frosted; the active speaker's button is the same, with no text.
5. ~~Start-up (S2)~~ Decided: the player is restored with what is still available, each on its own; nothing plays; no setting.
6. ~~B4 / R12~~ Decided: loading another speaker while a station plays stops the old speaker and resumes the station on the new one from the buffer; no gapless move.
7. ~~One change at a time~~ Decided: R14 and N3; "newest wins" and the Esc/X cancel are dropped.
8. ~~Long pause~~ Decided: `HOLD`, 10 minutes, for a pause and for a speaker that cannot play or is gone (R13).
9. ~~Memory~~ Decided: kept by the server; opening an interface is not a restore.
10. ~~Screen text after a restore~~ Decided: *Stopped*, the same as after Stop.
11. ~~S4 waiting text~~ Decided: *Loading stations...*.
12. ~~E6 after a paused old station~~ Follows from R17: nothing sounds to go back to, so it is a station failure (E1) and the station line empties.
13. ~~Remaining review items~~ Decided: a speaker marked *Not found* stays in the list while the server runs and is not listed after a restart unless it answers (K7); an empty buffer is Buffering (P9); failures on all interfaces, notices on one (M4); settings, last write wins (M5); a resume is not the next play (G1).
14. *Later phase*: keyboard use beyond the search field, touch screens and narrow layouts. This phase covers a browser with a mouse and a basic keyboard (typing, Enter and Esc in the search field).
15. ~~Failures~~ Decided: a failure is a notice (N5), not a state; it empties the line of what failed (R17).
