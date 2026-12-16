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

## Done (2026-12-16)

The code obeys rules 1 to 4, and `tests/component_rules.rs` checks rules 1 and 3. Since the baseline (commit b108f0d) the page is
22 lines shorter: CSS 28 fewer, JS 6 more, the HTML the same.

- **Settings a parent may set:** `--part_bar-fill`, `--part_art-initials`, `--part_art-shade`, `--part_button-bg`,
  `--part_button-icon`, `--speaker_row-pad`, `--speaker_row-min-h`, `--speaker_row-who-pad`, `--speaker_row-load-align`
  (and the older `--dot-slot`, `--dot-gap`).
- **Variants:** `module_meter.as_next` / `.as_volume` (was `module_next_meter` and `module_volume_meter`),
  `module_station_card.as_row` (was `module_station_row` and the library deck's rules).
- **New parts:** `part_mark` and `part_wordmark`, used by `module_brand` and `module_topbar`.
- **Scripts:** a part or module gets its element, its data and its callbacks: `toast(element, text, error)`,
  `drawHero(root, station)`, `drawNext(root, next)`, `drawVolume(root, now, hint)`, `holdToRepeat(button, press)`,
  `drawMeta(meta, now)`, `drawSubtitle(sub, text, path)`, `markSort(head, order)`, `card(station, on)`,
  `speakerRows(renderers, on)`, `settingsRow(renderer, formats, onOpen)`. What the page knows (the state, the API, the
  ids) is in the decks and the frame.
- **Bugs found on the way:** the muted volume bar was never greyed, and the locked volume buttons were not greyed either.

Still open, and allowed by the rules as they are written:

- `part_count` and `part_badge` have no file of their own: the side bar and `deck_head` style them.
- `part_ring` marks the element that holds the rings (`is_loading`, `is_finishing`, `is_fading`), and the station card's
  CSS reads those classes.
- The list row hides the artwork's shade with `.part_art::after { display: none }`, not with `--part_art-shade`, because
  the computed style would otherwise change.
