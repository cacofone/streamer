# Audit: test cases against the code

Date: 2026-12-14. Each case of [test-cases.md](test-cases.md) is marked **met**, **partly**, **missing** or **unsure**.

**How this was done.** By reading the code and the tests, not by running the cases: there is no harness yet that runs the cases against fake speakers and stations. So **met** means the code follows the case and, for the new behaviour of this session, a unit test covers it; it does not mean the case ran. **Unsure** means I could not tell from the code.

**Count of 158 cases:** 111 met, 23 partly, 18 missing, 6 unsure.

## What is missing or partly met, by topic

- **Start-up:** *Looking for <name>...* in the player line; *No speakers found* in the player line; the single-speaker rule makes a lone speaker active by itself (S3-2, S2e-2, K2-2); *Loading stations...* and the retry when the list cannot be loaded (S4).
- **Stations:** the *down* mark (A7, E1-1, E6); removal of stations while running (A8-2 to A8-5); a play button should also select the station (A3).
- **Speakers:** a load of a speaker that does not answer, when nothing plays (B8); speaker name and next step in the failure notices (B4b, E2).
- **Playing:** *Reconnecting* and *Buffering* as state words (P8-1, P9-2, P1-1); pausing while reconnecting (P2a).
- **Volume:** the lock while stopped, its hint and N2 (V2-2, V2-3, N2).
- **Search:** Enter should select first and play on the second Enter (F2-1 to F2-3).
- **Interfaces:** notices of a press should show only on that interface (M4-2); a missed notice should not show when a device wakes (E8); *Connection lost* should disable the controls (E4-1).
- **Settings:** *Applies at the next play* (G1-1).

## Every case


### Group 1. Start (scenarios S1 to S4)

| Case | Status | Note |
| --- | --- | --- |
| TC-S1. First start, nothing remembered, speakers found | met |  |
| TC-S2a. Server start, both remembered and available | met |  |
| TC-S2a-2. No setting plays on launch | met |  |
| TC-S2b. The remembered station is gone, the speaker is available | met |  |
| TC-S2c. The remembered speaker is gone, the station is available | met |  |
| TC-S2c-2. The server keeps remembering the speaker | unsure | Not checked: depends on what the saved configuration and the speaker do at start-up. |
| TC-S2c-3. Loading another speaker replaces the memory | unsure | Not checked: depends on what the saved configuration and the speaker do at start-up. |
| TC-S2d. Both gone | met |  |
| TC-S2e-1. The remembered speaker answers within `SEARCH` | partly | N4 shows, but Player line 2 does not say *Looking for <name>...* (only the side list says Connecting). |
| TC-S2e-2. The remembered speaker answers after `SEARCH` | partly | After SEARCH N1 shows, but a speaker that answers later and is the only one is made active by the single-speaker rule (R10 says it only appears). |
| TC-S2e-3. A Load by the user wins over a late answer | unsure | Not checked: depends on what the saved configuration and the speaker do at start-up. |
| TC-S3. Start, no speakers found | partly | The speaker list says *No speakers found*, Player line 2 does not; a single speaker that answers is made active by itself. |
| TC-S3-2. A speaker that answers later appears by itself | partly | The speaker list says *No speakers found*, Player line 2 does not; a single speaker that answers is made active by itself. |
| TC-S4-1. The station list cannot be loaded, relay speaker remembered | missing | No *Loading stations...*, no empty notice with a retry when the list cannot be loaded. |
| TC-S4-2. The list loads after the retry | missing | No *Loading stations...*, no empty notice with a retry when the list cannot be loaded. |
| TC-S4-3. Direct speaker remembered | unsure | Not checked: depends on what the saved configuration and the speaker do at start-up. |

### Group 2. Stations: select and play (scenarios A1 to A9)

| Case | Status | Note |
| --- | --- | --- |
| TC-A1. Select a station | met |  |
| TC-A1-2. A double-click is the same as a click | met |  |
| TC-A2. Select a station, no active speaker | met |  |
| TC-A2a. Press the play button of a station, no active speaker | met |  |
| TC-A3. Press the play button of a station, a speaker is active, nothing plays | partly | The station is current but not marked selected after its play button. |
| TC-A3-2. The station does not send within `STATION_START` | met |  |
| TC-A4-1. Press another station while one plays | met |  |
| TC-A4-2. Press another station while the current one is paused | met | The hold is cleared when the new station starts (checked in `playback.rs`). |
| TC-A5. The station that plays has no play button | met |  |
| TC-A6-1. Press play on the current station when it is paused | met |  |
| TC-A6-2. Press play on the current station when it is stopped | met |  |
| TC-A6-3. Press play on the current station after a restore | met |  |
| TC-A7. Select a station that is marked down | missing | No *down* mark in the station list or its details. |
| TC-A8-1. Hidden by a search | met |  |
| TC-A8-2. Removed for good while playing | missing | Stations cannot be removed while the server runs (the playlist is read at start). |
| TC-A8-3. Removed for good while paused | missing | Stations cannot be removed while the server runs (the playlist is read at start). |
| TC-A8-4. Removed while playing, then stopped | missing | Stations cannot be removed while the server runs (the playlist is read at start). |
| TC-A8-5. Removed while paused, then `HOLD` passes | missing | Stations cannot be removed while the server runs (the playlist is read at start). |
| TC-A9-1. Click the station icon in the player | met |  |
| TC-A9-2. Click elsewhere in the player | met |  |
| TC-A9-3. The current station is hidden by the search | met |  |

### Group 3. Speakers: select and load (scenarios B1 to B10)

| Case | Status | Note |
| --- | --- | --- |
| TC-B1. Select a speaker | met |  |
| TC-B2. Load a speaker, no station is current | met |  |
| TC-B3. Load a speaker, a station is current, nothing plays | met |  |
| TC-B4-1. Load another speaker while the station plays (relay to relay) | met |  |
| TC-B4-2. Direct new speaker | met |  |
| TC-B4-3. Direct old speaker | met |  |
| TC-B4-4. Stop before the new speaker sounds | met |  |
| TC-B4-5. The new speaker does not sound within `SPEAKER_START` | met |  |
| TC-B4a-1. Load another speaker while paused | met |  |
| TC-B4a-2. Load another speaker while stopped | met |  |
| TC-B4b-1. The new speaker is at fault (does not answer) | partly | The notice says *The speaker did not answer: <reason>* without the speaker name; no next step. |
| TC-B4b-2. The stream is at fault (refused format) | partly | The notice says *The speaker did not answer: <reason>* without the speaker name; no next step. |
| TC-B4b-3. After `HOLD` | met |  |
| TC-B5. Load another speaker while a station is starting | met |  |
| TC-B5-2. Load another speaker during a station switch | met |  |
| TC-B6. Load the speaker that is already active | met |  |
| TC-B7. Load a speaker that plays something else | partly | Shows the foreign stream, but not what it plays. |
| TC-B8. Load a speaker that does not answer any more | missing | Loading a speaker that is off, with nothing playing, gives no notice and no *Not found* mark until it fails on a play. |
| TC-B9-1. Change the settings of the selected speaker | met |  |
| TC-B9-2. The settings are of the selected speaker, not the active one | met |  |
| TC-B10. The selected speaker is not found any more | met |  |

### Group 4. Play, pause, resume, stop (scenarios P1 to P10)

| Case | Status | Note |
| --- | --- | --- |
| TC-P1-1. Play from the player's button | partly | The state word reads Loading, not Buffering; the rest follows. |
| TC-P1-2. Play from a station's play button | met |  |
| TC-P1-3. The hint of the inactive Play/Pause | met |  |
| TC-P2-1. Pause keeps the station connection and the buffer | met |  |
| TC-P2-2. The buffer is a FIFO | met |  |
| TC-P2-3. After `HOLD` | met |  |
| TC-P2-4. A direct speaker cannot hold a buffer | met |  |
| TC-P2a-1. The station drops while paused | missing | Pausing while the station reconnects, and *Station stopped sending*, are not built. |
| TC-P2a-2. The buffer was empty | missing | Pausing while the station reconnects, and *Station stopped sending*, are not built. |
| TC-P3-1. Resume plays from the oldest remaining block | met |  |
| TC-P3-2. A long pause | met |  |
| TC-P3-3. The pause is the same buffer, not a second one | met |  |
| TC-P4. Stop | met |  |
| TC-P5-1. Switch station while playing | met |  |
| TC-P5-2. Other presses during a switch | met |  |
| TC-P5-3. Stop during a switch | met |  |
| TC-P6. Press another station while a switch is buffering | met |  |
| TC-P7. Stop while buffering | met |  |
| TC-P8-1. The station drops while playing and comes back | partly | The page has no *Reconnecting* state; the station does reconnect. |
| TC-P8-2. The station does not come back | met |  |
| TC-P9-1. Low buffer is shown | met |  |
| TC-P9-2. The buffer runs empty | partly | No *Buffering* state when the buffer runs empty. |
| TC-P9-3. Nothing arrives within `RECONNECT` | met |  |
| TC-P10-1. The song is shown | met |  |
| TC-P10-2. No song while the station is starting, or when the station sends none | met |  |

### Group 5. Playing and the speakers (scenarios K1 to K7)

| Case | Status | Note |
| --- | --- | --- |
| TC-K1-1. The playing speaker goes away (relay) | met |  |
| TC-K1-2. The speaker returns within `HOLD` | met |  |
| TC-K1-3. The speaker returns after `HOLD` | met |  |
| TC-K1-4. A direct speaker goes away | partly | A direct speaker that goes away is set Stopped without a notice. |
| TC-K2-1. A speaker is turned on | met |  |
| TC-K2-2. The remembered speaker appears after `SEARCH` | partly | After SEARCH N1 shows, but a speaker that answers later and is the only one is made active by the single-speaker rule (R10 says it only appears). |
| TC-K2-3. A speaker that was active returns | met |  |
| TC-K3-1. The speaker is stopped from outside | met |  |
| TC-K3-2. Direct speaker stopped from outside | partly | A direct speaker stopped from outside is not detected (it has no session). |
| TC-K4-1. Somebody else starts something on the speaker | met |  |
| TC-K4-2. Play replaces it | met |  |
| TC-K5-1. Volume changed on the speaker | met |  |
| TC-K5-2. Mute changed on the speaker | met |  |
| TC-K6. The format is refused | met |  |
| TC-K7-1. Refresh keeps the list steady | met |  |
| TC-K7-2. A missing speaker is marked, not removed | met |  |
| TC-K7-3. A missing speaker answers again | met |  |
| TC-K7-4. After a server restart | met |  |
| TC-K7-5. The active speaker is never dropped by a refresh | met |  |

### Group 6. Volume and mute (scenarios V1 to V4)

| Case | Status | Note |
| --- | --- | --- |
| TC-V1. No active speaker | met |  |
| TC-V2-1. Speaker active, nothing plays | met |  |
| TC-V2-2. A speaker that locks the volume while stopped | missing | No volume lock while stopped, no hint, no notice N2. |
| TC-V2-3. The lock ends when it plays | missing | No volume lock while stopped, no hint, no notice N2. |
| TC-V3. Mute, then change the volume | partly | Mute going off when the volume changes is not checked. |
| TC-V4-1. Another station keeps the volume | met |  |
| TC-V4-2. Another speaker has its own volume | partly | The volume shows the new speaker from the click; not checked during the move. |

### Group 7. Search, filter, sort, layout (scenarios F1 to F4)

| Case | Status | Note |
| --- | --- | --- |
| TC-F1-1. Search while a station plays | met |  |
| TC-F1-2. The search is cleared | met |  |
| TC-F2-1. Enter selects, a second Enter plays | missing | Enter plays the first result at once; the scenarios want select first, play on the second Enter. |
| TC-F2-2. No active speaker | missing | Enter plays the first result at once; the scenarios want select first, play on the second Enter. |
| TC-F2-3. The first result is the one that plays | missing | Enter plays the first result at once; the scenarios want select first, play on the second Enter. |
| TC-F2-4. A station is starting or switching | met |  |
| TC-F3. A search without a result | met |  |
| TC-F3a-1. Clear the search with Esc | met |  |
| TC-F3a-2. Clear the search with the cross | met |  |
| TC-F4. Layout, sort, filter | met |  |

### Group 8. Failures (scenarios E1 to E8)

| Case | Status | Note |
| --- | --- | --- |
| TC-E1-1. The station is down | partly | The failure notice and the emptied line are right, but there is no *down* mark. |
| TC-E1-2. Try again | met |  |
| TC-E1-3. A stream that stops for good | met |  |
| TC-E2-1. The speaker refuses the stream | partly | The notice names a next step only where the reason already says one. |
| TC-E2-2. A direct speaker refuses | partly | The notice names a next step only where the reason already says one. |
| TC-E3-1. The speaker does not answer at all | met |  |
| TC-E4-1. The server cannot be reached | partly | *Reconnecting to the server...* shows in the side list only; controls are not disabled and the player is not marked as lost. |
| TC-E4-2. The server returns | met |  |
| TC-E5-1. The server restarts | met |  |
| TC-E5-2. Relay speaker after a restart | met |  |
| TC-E6. A switch fails | partly | The failure notice and the emptied line are right, but there is no *down* mark. |
| TC-E6-2. A paused old station | met |  |
| TC-E7-1. The server's computer sleeps (relay) | unsure | No detection of the computer sleeping; not checked. |
| TC-E7-2. The server's computer sleeps (direct) | unsure | No detection of the computer sleeping; not checked. |
| TC-E8. The device showing an interface sleeps | partly | A notice that was missed while the device slept is shown again when it wakes. |

### Group 9. More than one interface (scenarios M1 to M5)

| Case | Status | Note |
| --- | --- | --- |
| TC-M1-1. A change shows on the other interface | met |  |
| TC-M1-2. Loading and stopping show too | met |  |
| TC-M1-3. The selection is per interface | met |  |
| TC-M2. Two presses at the same moment | met |  |
| TC-M3. Close an interface | met |  |
| TC-M4-1. A failure is shared | met |  |
| TC-M4-2. A notice about a press is not | missing | Notices are in the shared view: every interface shows a notice caused by a press on one (the page hides the echo only). |
| TC-M5. The same speaker's settings | met |  |

### Group 10. Speaker settings (scenarios G1, G2)

| Case | Status | Note |
| --- | --- | --- |
| TC-G1-1. A setting of the active speaker while it plays | missing | No *Applies at the next play* message when a setting of the active speaker changes. |
| TC-G1-2. The next play applies it | met |  |
| TC-G1-3. A speaker move applies it | met |  |
| TC-G1-4. A resume does not | met |  |
| TC-G2. A speaker that is not active | met |  |

### Group 11. Notices (N1 to N6)

| Case | Status | Note |
| --- | --- | --- |
| TC-N1-1. No active speaker | met |  |
| TC-N1-2. It repeats | met |  |
| TC-N1-3. The common rules | met |  |
| TC-N2. Volume is locked | missing | No volume lock while stopped, no hint, no notice N2. |
| TC-N3-1. A change is under way (station) | met |  |
| TC-N3-2. A change is under way (speaker) | met |  |
| TC-N4-1. Still looking for the speaker | met |  |
| TC-N4-2. After `SEARCH` | met |  |
| TC-N5-1. A failure | met |  |
| TC-N5-2. A next step | partly | The notice names a next step only where the reason already says one. |
| TC-N6. The current station is hidden | met |  |
