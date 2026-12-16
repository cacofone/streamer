# Web components: the rules

The page is built from four levels: **part → module → deck → frame**. The names say the level
(`docs/web-rename-map.md`); these rules say who may use whom.

## The rules

1. **Down only.** A level may use any level below it, never one above. Skipping is fine: a deck may hold
   a bare part, a frame may hold a part (a scrim).
2. **A part holds no component.** A module may hold other modules, as long as no module holds itself
   through another.
3. **Only the owner knows.** Ids belong to decks (`deck_x__…`). A part or a module never looks up an
   id, never reads the app's state (`view`, `selectedUrl`, …) and never calls the API (`send`, `fetch`).
   It gets its element, its data and its callbacks from the caller.
4. **A parent sets, never reaches in.** A parent changes a child only through the child's own settings
   (a custom property such as `--part_button-size`, or an `as_*` variant the child defines). It never writes
   rules against the child's pieces (`.module_x__piece`), and a child never styles its parent or a sibling.
5. **Fixing a rule must not add lines.** The page code ends up shorter. A change that adds a line or two
   (callbacks passed in) goes in together with one that saves them.

A test checks rules 1 and 3: no `module_`, `deck_` or `frame_` in `css/parts` or `js/parts`; no
`deck_` or `frame_` (and no `#id`) in `css/modules` or `js/modules`; no `byId(`, `view`, `send(` or
`fetch(` in `js/parts` or `js/modules`.

## Where the code breaks them today (2026-12-16)

Line counts are estimates: `−` is shorter. The page today: 1222 lines of deck, module and part JS and deck CSS.

### CSS

| File | Breaks | Fix | Lines |
|---|---|---|---|
| `module_volume_meter.css` | R1, R4: `.deck_player__meters`, 6 × `#deck_player__…` | piece classes (`__down`, `__up`); line 3 joins line 9 | −1 |
| `module_volume_meter.css:11` | **dead rule**: `.is_muted .module_volume_meter` never matches | `.module_volume_meter.is_muted .part_bar` | 0 |
| `module_meter`, `module_next_meter`, `module_volume_meter` (.css) | R4: two modules style a third one's pieces | one module `module_meter` with `as_next` / `as_volume` | −4 |
| `module_next_meter.css`, `module_volume_meter.css` | R4: colour `.part_bar__fill` | `part_bar` takes `--part_bar-fill` | 0 |
| `module_transport.css` | R1: `#deck_player__stop`, `#deck_player__pause` | `.part_button:not(.as_brand)` / `.as_brand` (line 2 already does) | 0 |
| `module_now_playing.css` | R1: 2 × `#deck_player__title` | a `__name` piece class | 0 |
| `module_brand.css` | R4: styles `module_topbar__name` and `.module_topbar .part_mark` | the topbar holds a `module_brand` (R2 allows it) | 0 |
| `deck_library.css` | R4: 20 rules on `module_station_card__…` / `module_station_row__…` / `part_art__initials` | the list look becomes the card's own `as_row`; `module_station_row.css` merges into it | −3 to −5 |
| `deck_player.css` | R4: `module_now_playing__art/__text`, `part_art__initials` (wide screen) | the player is its only home: the wide look becomes the module's default, the phone look the variant; `part_art` takes `--part_art-initials` | −2 to −3 |
| `deck_player_speakers.css` | R4: `module_speaker_row__who/__load`; `module_speaker_list__none` is in the deck file | settings on `module_speaker_list` (it already has `--dot-slot`, `--dot-gap`); move `__none` | 0 to +1 |
| `frame_shell.css` | R4: `.frame_shell .deck_player { padding }` | into the wide-screen block that `deck_player.css` already has | −3 |

CSS total: about **−13 to −16**.

### JS

| File | Breaks | Fix | Lines |
|---|---|---|---|
| `part_toast.js` | R1, R3: `#deck_player__notice`, the global `noticeTimer`, the app's echo policy | `toast(element, text, error)` keeps its timer on the element; the policy moves to `deck_player.js`; `noticeTimer` leaves `state.js` | −2 |
| `part_ring.js` | R1, R3: reads `view`, loops `#deck_library__grid`, sets the card's state classes | `loadingNow` + `markLoading` move to `deck_library.js`; the part drives only its rings | 0 |
| `module_hero.js` | R1, R3: `fetch("/api/featured")`, global `featured`, 5 ids, `#frame_glow` | `drawHero(root, station)`; fetch and glow to `deck_head` | −1 |
| `module_next_meter.js` | R1: 5 ids | `drawNext(root, next)`, pieces by class | 0 |
| `module_volume_meter.js` | R1, R3: 6 ids, `view`, `send`, `showNotice` | `sendVolume` to `deck_player`; `holdToRepeat(button, action)` repeats while `action()` returns true (drops the second `volume_locked` check) | −2 |
| `module_sort_header.js` | R1, R3: `#deck_library__list_head`, global `sort`, `localStorage`, `loadStations`; `SORTS` belongs to the filter sheet | `markSort(root, sort)`; `sortBy` and `SORTS` to the decks | 0 |
| `module_speaker_list.js` | R1, R3: `#deck_side__speakers`, global `selectedSpeaker` | root and selected name passed in | 0 |
| `module_speaker_row.js` | R3: sets `selectedSpeaker`, `send`, `closeSide` | `onSelect` / `onLoad` callbacks next to the existing `pick` | +2 |
| `module_playback_limit.js` | R3: `view.formats`, 2 × `send`, `openSettings` | `choosePlayback` / `chooseQuality` (6 lines) become the chips' own `() => send(…)` in `deck_settings_sheet`; formats and `onOpen` passed in | −5 |
| `module_station_card.js` | R3: `view`, `selectedUrl`, `send` in its click | `onPlay` / `onSelect` from `deck_library` | +1 |

JS total: about **−7**. The gallery (`visual/components.html`) calls `card`, `settingsRow`,
`speakerRows`, `showNotice`, `markSort` and `setRing` (13 places) and must follow the new arguments.
It gets simpler, because it no longer has to fake the globals.

### All together

- About **−20 lines** of CSS and JS, across about 25 files.
- One real bug fixed: the muted volume bar was never greyed.
- The check of rules 1 and 3 adds about 25 lines of test to `tests/css_tokens.rs`. It is test code, not page code.
- Work: about half a day. The CSS rows go file by file, each on its own. The JS rows each change one
  function's arguments and its callers.
- Order: CSS first (one file at a time, each checked in the gallery), then JS part by part, then the test.
