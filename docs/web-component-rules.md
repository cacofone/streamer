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

## States: hover and selected

Everything that can be pressed (every `button`, and what carries `util_interactive`) has the same states, set in one
sheet (`css/frame/frame_states.css`) and nowhere else:

1. **Hover** is a fill (`--hover`), and a muted border (`--outline`) where the thing has a border (a transparent one counts).
   Everything pressable has a 1 px border, transparent at rest (one zero-specificity rule in the sheet), so hover and selected can always show
   their border; the few things that have none (the load button row of a speaker, whose list item has it) opt out. Hover applies only where a screen can hover
   (`@media (hover: hover)`), and never to a disabled thing.
2. **Selected** (`aria-pressed`, `is_active`, `is_selected`, `is_playing`, `is_picked`) is a stronger fill (`--selected`, a light accent tint)
   and a soft neutral border (`--outline-strong`) where there is a border, chosen to be quiet next to the fill. That is about 1.6 to 2.0 : 1
   against its own fill, below the 3 : 1 that WCAG 1.4.11 asks of a state indicator on its own; the state is also in `aria-pressed` and the
   class, and a selected card shows its play button and the shaded art. The search field's focus is its selected look.

   **One veil.** Every border and fill of a state is a multiple of `--veil` (12% of the text colour, in Oklab, the same in both themes):

   > The resting border and the selected tint are 1 × the veil, hover is 1.25 × as fill and border, and the selected border is 2 × the veil.

   | State | Fill | Border |
   |---|---|---|
   | Rest | none (or the control fill `--pill-bg`; a round button's 8% veil; a surface) | `--line`, 1 × |
   | Hover | `--hover`, 1.25 × | `--outline`, 1.25 × |
   | Selected | `--selected`, 1 × in the accent | `--outline-strong`, 2 × |

   A border must stand out of its own fill by at least **1.2** at rest, **1.3** on hover and **1.55** when selected, on every parent (page, surface,
   surface-2, surface-3, glass) in both themes, and the three must rise in that order. `crates/web/tests/state_contrast.rs` reads the tokens and
   fails under a floor. To make the whole page quieter or louder, change `--veil` (and the floors below some point). Nothing else may name a
   colour for a border: the toast and the callout use `--line` too (the callout's accent is in its fill).
3. **Both at once** shows the selected look with the hover fill over it, and the selected border: the selected state is never hidden.
4. **Same animation, same time.** Every hover and selected change fades with `--fade` and `ease`, whatever it changes (fill, border, text
   colour, opacity). A component sets no transition of its own for its states; the one in the sheet is the only one. A press
   keeps its own short flash (`--dur-press`), and what is not a state (the drawer, a fold, the bars) keeps its own.
   **Two times.** A fade or a state change takes `--fade` (0.6 s); a thing that moves or follows a value (the drawer, a bar) takes `--move`
   (0.25 s). The press flash (`--dur-press`), the loading ring and the loops (spinner, equaliser, marquee) keep their own.
5. A thing that wants a look of its own for a state (the brand button) writes a more specific rule for it; the rest never
   names a colour of a state.

## Done (2026-12-16)

The code obeys rules 1 to 4, and `tests/component_rules.rs` checks rules 1 and 3. Since the baseline (commit b108f0d) the page is
22 lines shorter at first: CSS 28 fewer, JS 6 more, the HTML the same.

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

Then (same day): `part_count` and `part_badge` got their own look, and the places that use them only place them;
`part_ring` shows and hides its own rings (`is_shown`) and keeps only whether it waits, which dropped its fade state and
timer; the list row turns the artwork's shade off with `--part_art-shade`. Since the baseline the page is 25 lines shorter.
