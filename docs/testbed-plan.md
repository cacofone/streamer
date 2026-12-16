# Plan: streamline the interface, add speaker and station(s), build the test environment

Status: plan, nothing built. Written 2026-12-16, reworked the same day.

## Three concerns, one rule

1. The interface is not streamlined yet.
2. Two features are wanted: **add speaker** and **add station(s)**.
3. A full test environment (Docker, mock speakers, coverage, scenarios) is wanted.

Rule over all of it: **no new code unless an existing piece cannot be reused,
and every new interface piece is built once and used in every place.** The
feature work must end with fewer lines and fewer modules than it started with
(see the memory notes: fewer lines AND consistent; core has no wording;
one concern per function).

The order matters: streamline first, then add the features on the cleaned base,
and use the test environment (coverage) to prove what can be deleted.

## What the code shows today (2026-12-16)

- The speaker list was drawn twice (sidebar and mobile panel); since
  2026-12-16 both use `module_speaker_list` and `module_speaker_row`.
- One sheet pattern already exists: `module_sheet` (filter sheet, speaker
  settings sheet). New dialogs must use it, not a new component.
- Parts exist (`part_button`, chips, `part_toast`), and the page has a naming
  map and a visual regression tool (`crates/web/visual/`) that checks the page
  is unchanged after a refactor.
- Stations are M3U playlists chosen by the user, parsed defensively in
  `core/src/playlist.rs`.
- Discovery is SSDP only (`core/src/ssdp/`), no fixed addresses.
- `crates/testkit` already has `fake-upnp` (presets, hostile presets,
  `--no-multicast`, request recording). `docs/scenarios.md`,
  `docs/test-cases.md`, `docs/coverage-gaps.html` already exist.

## Workstream A: streamline (first)

A1. **Inventory the duplicates.** List every place the same thing is drawn in
    two formats (speaker list is one; check station card vs station row,
    chips, sheets, empty notices). Output: a table of "same data, N modules".
    The visual tool is the safety net.
A2. **One speaker list module, variants by class** (`as_compact`, `as_row`),
    used by sidebar and mobile panel. Delete the second module and its CSS.
A3. **One sheet pattern for forms.** Settle how a sheet with an input and a
    primary button looks (needed by both new features), reusing
    `module_sheet`, `part_button` and an input part. If an input part does not
    exist (search field exists), extract it from `module_search_field` rather
    than write a new one.
A4. Rule going forward: before a new module, the author names the existing
    module it was compared with and why it does not fit.

Done when: `visual.py compare` shows the page unchanged, JS and CSS line
counts are lower, and no data type has two modules.

## Workstream B: add speaker and add station(s) (on the cleaned base)

Both features are "give the app something it does not find by itself", so they
share one entry pattern and one sheet.

- **Entry:** one "Add" action per list (Speakers, Stations), same place, same
  icon, same sheet component (A3). No new navigation.
- **Add speaker:** IP with optional port; the app tries the known description
  paths; a full URL is an advanced fallback. Saved in config and probed again
  on every refresh; when it does not answer it stays, greyed as "not
  reachable" (the existing "not found" state, not a new one). "Forget" lives in
  that speaker's settings sheet. CLI: `--speaker IP[:port]`, repeatable, not
  saved (used by the test environment). Core change: a fixed-address probe
  beside SSDP, feeding the same device list, so nothing downstream changes.
- **Add station(s):** to decide (see below). Core change: reuse the playlist
  parser; the new part is only where the list is stored and merged.
- Same two actions in the TUI, same core calls. Wording stays in web and tui,
  never in core.

### Decisions needed from the user

Speaker:
1. Saved and kept (recommended) or one-off.
2. IP with optional port (recommended) or full URL only.

Station(s) (not yet discussed):
3. What can be added: a stream URL (one station), an M3U/PLS file or URL
   (many), or both in one box that detects which.
4. Where added stations live: a user playlist next to the shipped
   `stations/`, merged into the list, marked as the user's own and removable.
5. Does the app check the stream before adding (reuse `check.rs`, which the
   CLI already has) and show what it found (format, rate)?

## Workstream C: test environment

Goal: instrumented app in Docker against mock speakers and a fake station,
driving every feature, producing data on:

| Question | Source |
|---|---|
| Which code is used or unused | `cargo llvm-cov` report, merged across scenarios |
| Does it behave correctly | Assertions per scenario: mocks report what they received; loopback capture checked bit for bit |
| What needs improvement | Per scenario: time to first audio, rebuffer count, gaps at splices, bytes sent vs consumed, memory, warnings and errors in the log |

Coverage shows what ran, not what is dead. Red code means "check this".

Parts, all extending what exists:
1. **Fake station**: container serving a looping tone over HTTP in FLAC
   16/44.1, 24/96, 24/192, chained Ogg with tags, ICY.
2. **Mock speakers**: extend `fake-upnp`, run twice. Direct accepts anything;
   relay refuses what the Marantz refused (raw L24, ICY). Both fetch the URL
   on `Play` and expose what they received at `/state`. Check first what
   `fake-upnp` already does on `Play`.
3. **Local USB output** (implemented): `snd-aloop` loopback card, restricted to
   the Px7 S3 modes (S16 at 44.1/48 kHz; S24_3LE at 48/96 kHz); capture and
   compare samples. Local only, needs the module on the host; cannot show real
   clock drift.
4. **Compose** with the instrumented build; the app must exit cleanly or
   coverage data is lost. Speakers are passed with `--speaker` (needs B).
5. **Scenarios**: Playwright for the web UI, API for the rest, `tmux` for the
   TUI; start from `docs/scenarios.md`; list reviewed and approved before any
   script is written. The add-speaker and add-station flows become scenarios.
6. **Report**: one command, merged coverage HTML, pass/fail table, measurements.
   Unused dependencies: `cargo-udeps` or `cargo-machete`.

## Order (agreed with the user, 2026-12-16)

- [ ] 1. Streamline the interface: inventory duplicates (read only), merge the
      two speaker lists, settle the shared sheet and "Add" pattern; verify with
      the visual tool.
      - [x] Speaker lists merged (2026-12-16): the player panel now uses the
        side bar's row (`speakerRows(renderers, pick)`); 42 lines added, 73
        removed. Checked by measuring every row in the browser before and after.
      - [ ] `crates/web/visual/visual.py` no longer runs with the current page
        (the cards are drawn in chunks per frame, and the tool's settle check
        times out in Chrome 159), and it has no scene for the phone speaker
        panel. Fix it before the next refactor, or the safety net is missing.
      - [ ] Inventory of other duplicates (station card vs row, chips, sheets).
- [ ] 2. Add speaker: spec, core probe and `--speaker` first (unblocks Docker),
      then web and TUI.
- [ ] 3. Minimal test environment: one mock speaker, fake station, compose,
      first coverage run, a handful of scenarios.
- [ ] 4. Add station(s): decide the three open questions, then build; add its
      scenarios.
- [ ] 5. Rest of the test environment: USB loopback, TUI scenarios, full
      report; then delete what coverage shows unused and fix what the
      measurements flag.
