# Scenarios against the code

Where the code of 2026-12-14 differs from [scenarios.md](scenarios.md) and [test-cases.md](test-cases.md). Found by reading the player core (`crates/core/src/player`), the web engine and notices (`crates/web/src`) and the web page (`crates/web/assets`). Nothing was run for this list, and not every file was read.

Status column: **open** (not done), **decision** (waits for an answer), **done** (the code now follows the scenario; see the section "What was changed").

## Major conflicts

| # | Scenario | The code | Size | Status |
| --- | --- | --- | --- | --- |
| 1 | **Pause and resume** (P2, P3, R13, `HOLD`) | Pause sends a UPnP Pause to the speaker. Resume restarts the stream from the live point, so what waited in the buffer is not played. The buffer waits when full instead of dropping its oldest block. No `HOLD` timer. | Largest | decision |
| 2 | **Loading a speaker** (B4, B4a, B4b, R12) | `choose_renderer` only switches the active speaker and clears the playing state. No Stop goes to the old speaker; the stream is not moved. | Large | decision (depends on 1) |
| 3 | **Select against Load** (A1, B1, R1, R2, R6) | A click on a station called `/api/pick` and the player then showed the picked station. A click on a speaker loads it. No select for speakers, no details, settings only for the active speaker. | Large | done in the web interface |
| 4 | **One change at a time** (R14, N3, P5, P6) | A second press went over to the starting station at once (`GoingOverNow`); `HandoverUnderway` told to wait; Esc and `/api/cancel` cancelled a switch. | Medium | done in the web interface |
| 5 | **Notices and failures** (N1 to N6, R17, E1 to E3) | About 25 event texts, with success echoes. A failure is a message and clears nothing in the player. | Large | N1 and N4 done; the rest open |
| 6 | **Start-up** (S2, R10, E5) | The saved station was started unless `--no-autoplay`; a saved *paused* state was restored (`Held`). | Medium | done in the web interface; the TUI is unchanged (decision) |
| 7 | **Time limits** (`HOLD`, `BUFFER`, `GONE`, ...) | No named limits. 15 s start budget with 5 s attempts, an 8 s default lag, a 10 s reconnect backoff; no `GONE`, no `SEARCH`. | Medium | open |

## Smaller conflicts

| # | Scenario | The code | Status |
| --- | --- | --- | --- |
| 8 | N1: *Please select a speaker to play the station* | *No renderer selected: choose one, or search again* (web) | done in the web interface |
| 9 | N4: *Still looking for <name>* | *Still searching for renderers...* | done (new event `StillLookingFor`; the TUI shows it too) |
| 10 | N6: *<name> is hidden by the search or filter* | no such notice | open |
| 11 | R11: the selection is per interface | the pick was kept on the server, so all interfaces shared it | done (the selection is kept in the page) |
| 12 | K1, B10, K7: *Not found* mark after `GONE` | no such detection or mark; a background scan every 60 s | open |
| 13 | Words: "speaker" | the code and its notices say "renderer" | open (notices done, code names stay) |

## What fits already

- One player loop publishes one view to every interface (M1, M3).
- Relay and direct are a per-speaker setting; quality is saved per speaker; the speaker is saved by uuid and the station by address.
- The relay sends one endless WAV with splices inside it, which is the base for the FIFO pause (pause feeds silence and keeps filling the buffer).
- `crates/testkit` has fake UPnP devices, fake HTTP servers and an SSDP fake: a base for the fixtures of the test cases.

## Decisions that the code cannot make alone

1. **The FIFO pause** (1, 2). It needs the relay to feed silence while paused and to keep filling a buffer that drops its oldest block. The old note that a resume from the exact position makes a live radio rebuffer was about the speaker's own buffer after a UPnP Pause; the silence-feed design does not use UPnP Pause. It is the riskiest part to build.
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

Still open: items 1, 2, 7, 10, 12 and the open part of 3 and 5 in the tables above.
