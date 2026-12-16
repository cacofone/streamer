#!/usr/bin/env python3
"""The rename map of the web page: every class, id and icon of the page, old name to new name.

This file is the one place the map is kept. Running it:

    python3 rename_map.py            writes rename_map.json (read by visual.py) and ../../../docs/web-rename-map.md
    python3 rename_map.py --check    also checks that every class and id the page uses is in the map (exit 1 if not)
    python3 rename_map.py --done OLD ...   marks entries as done (the renaming has been made in the code)

Naming (see docs/web-rename-map.md): part_ / module_ / deck_ / frame_ / util_ for what a thing is, `owner__piece` for a
piece inside one component, is_ for a state, as_ for a variant or a size.
"""
import json
import pathlib
import re
import sys

HERE = pathlib.Path(__file__).resolve().parent
ASSETS = HERE.parent / "assets"
DOC = HERE.parent.parent.parent / "docs" / "web-rename-map.md"
JSON = HERE / "rename_map.json"

# (kind, old, new, note). kind: class | id | icon. A note says where the name is more than a plain rename.
ROWS = []


def cls(old, new, note=""):
    ROWS.append(("class", old, new, note))


def ident(old, new, note=""):
    ROWS.append(("id", old, new, note))


# ---------------------------------------------------------------------------------------------------- frame
cls("shell", "frame_shell", "the grid of the four decks")
cls("main", "frame_main", "the scrolling page: glow, head deck, library deck. JS: querySelector('.main') x2 in main.js")
cls("glow", "frame_glow")
cls("scrim", "part_scrim")
cls("over", "as_over", "scrim that stands over a sheet (settings)")
ident("scrim", "frame_shell__side_scrim")
ident("sheet-scrim", "frame_shell__filter_scrim")
ident("settings-scrim", "frame_shell__settings_scrim")
ident("glow", "frame_glow")

# ---------------------------------------------------------------------------------------------------- parts
cls("btn-frost", "part_button_frost")
cls("btn-orange", "part_button_orange")
cls("pill-btn", "part_button_pill")
cls("solid", "as_solid", "variant of part_button_pill")
cls("sm", "as_small")
cls("lg", "as_large")
cls("chip", "part_chip", "built in sheet.js chip()")
cls("bar", "part_bar", "its fill is the <i> inside: selector `.bar i` becomes `.part_bar__fill` (the <i>s get the class)")
cls("vol-bar", "module_volume_meter__bar", "a part_bar inside the volume meter")
cls("art", "part_art")
cls("initials", "part_art__initials", "stations.js setArt()")
cls("logo", "part_mark OR part_art__logo", "TWO uses: <svg class=logo> (brand mark, 2x in index.html) -> part_mark; "
    "<img class=logo> (station picture, stations.js:76) -> part_art__logo. Split when renaming.")
cls("loaded", "is_loaded", "station logo image has loaded (stations.js:78)")
cls("has-logo", "is_with_logo", "on part_art when the logo shows (stations.js:79)")
cls("spinner", "part_spinner")
cls("bars", "part_eq", "the three animated <i> bars; BARS constant in stations.js")
cls("eq", "module_station_card__eq", "card's position wrapper for the part_eq (also has part_button_orange)")
cls("row-eq", "module_station_row__eq")
cls("ring", "part_ring", "ring.js uses querySelectorAll('.ring') x3")
cls("row-ring", "module_station_row__ring", "also carries part_ring")
cls("spin", "is_spinning", "ring.js: classList.toggle('spin')")
cls("dot", "module_speaker_row__dot OR module_now_playing__separator",
    "TWO uses: status light in speaker row (speakers.js:121) -> module_speaker_row__dot; the '.' separator in the meta line (player.js:156) -> "
    "module_now_playing__separator. Split when renaming.")
cls("count", "part_count", "number at the right of a nav item")
cls("chev", "part_chevron", "player.js:81")
cls("toast", "part_toast")
cls("show", "is_shown", "toast; player.js:223 builds 'toast show' + ' error'")
cls("error", "is_error")
cls("path", "part_path_marker", "player.js:112 and :153")
cls("bit-perfect", "as_bit_perfect", "DYNAMIC: path.kind from the server is the class; JS must turn 'bit-perfect' into as_bit_perfect")
cls("converted", "as_converted", "DYNAMIC, see bit-perfect")
cls("direct", "as_direct", "DYNAMIC, see bit-perfect")
cls("muted", "util_muted", "<span class=muted>: text in the muted colour")
cls("only-small", "util_only_small", "shown on a phone only")

# ---------------------------------------------------------------------------------------------------- side deck
cls("side", "deck_side", "also gets is_open (side.js)")
cls("open", "is_open", "drawer of the side deck; side.js")
cls("brand", "module_brand")
cls("brand-id", "module_brand__id")
cls("brand-name", "module_brand__name")
cls("group", "module_nav_group", "titled block of the side deck")
cls("nav", "module_nav_item")
cls("lbl", "module_nav_item__label")
cls("speakers", "module_speaker_list")
cls("speaker", "module_speaker_row", "the <button> in the list and the <li> hold it; li.active")
cls("who", "module_speaker_row__who")
cls("names", "module_speaker_row__names")
cls("limit", "module_playback_limit")
cls("limit-text", "module_playback_limit__text")
cls("set", "is_set", "the limit row when a limit is set")
cls("active", "is_active", "speaker row, nav item")
cls("seg", "module_segmented_switch")
cls("theme", "as_theme", "the segmented switch of the theme")
ident("side", "deck_side")
ident("close-side", "deck_side__close")
ident("nav-count", "deck_side__stations_count")
ident("check-all", "deck_side__check_all")
ident("checking", "deck_side__check_progress")
ident("refresh-speakers", "deck_side__refresh_speakers")
ident("search-status", "deck_side__search_status")
ident("speakers", "deck_side__speakers")

# ---------------------------------------------------------------------------------------------------- head deck
cls("head", "deck_head")
cls("topbar", "module_topbar")
cls("topbar-text", "module_topbar__text")
cls("topbar-name", "module_topbar__name")
cls("topbar-sub", "module_topbar__sub")
cls("hero", "module_hero")
cls("hero-art", "module_hero__art", "also carries part_art")
cls("hero-text", "module_hero__text")
cls("hero-sub", "module_hero__sub")
cls("eyebrow", "module_hero__eyebrow")
cls("pending", "is_pending", "hero while it loads")
cls("tools", "deck_head__tools")
cls("tools-row", "deck_head__tools_row")
cls("search", "module_search_field")
cls("filter-btn", "deck_head__filter_button", "also carries part_button_frost as_large; holds the badge")
ident("open-side", "deck_head__open_side")
ident("topbar-sub", "deck_head__topbar_sub")
ident("hero", "deck_head__hero")
ident("hero-art", "deck_head__hero_art")
ident("hero-eyebrow", "deck_head__hero_eyebrow")
ident("hero-title", "deck_head__hero_title")
ident("hero-sub", "deck_head__hero_sub")
ident("hero-play", "deck_head__hero_play")
ident("filter", "deck_head__search_input")
ident("open-filter", "deck_head__open_filter")
ident("filter-badge", "deck_head__filter_badge", "the <b> becomes part_badge")

# ---------------------------------------------------------------------------------------------------- library deck
cls("content", "deck_library", "JS: querySelector('.content') in main.js")
cls("callout", "module_callout")
cls("pick-list", "module_callout__list")
cls("heading", "module_stations_heading")
cls("grid", "deck_library__grid", "the container of cards or rows")
cls("list", "as_list", "on the grid: list layout")
cls("list-head", "module_sort_header")
cls("sort", "module_sort_header__sort", "main.js, sheet.js: '#list-head .sort'")
cls("arrow", "module_sort_header__arrow", "sheet.js:23")
cls("stuck", "is_stuck", "main.js IntersectionObserver")
cls("list-sentinel", "module_sort_header__sentinel")
cls("no-results", "module_empty_notice")
cls("card", "module_station_card", "also the row in list layout; stations.js: '.card[data-index]'")
cls("meta", "module_station_card__meta")
cls("name", "module_station_card__name")
cls("sub", "module_station_card__sub")
cls("res", "is_resolution", "tabular numbers on the format text")
cls("hi", "is_hi_res", "stations.js:131")
cls("play", "module_station_card__play", "also carries part_button_orange")
cls("row-play", "module_station_row__play", "also carries part_button_frost")
cls("cell", "module_station_row__cell")
cls("c-info", "module_station_row__info", "DYNAMIC: stations.js cell('c-info', ...)")
cls("c-format", "module_station_row__format", "DYNAMIC, see c-info")
cls("c-quality", "module_station_row__quality", "DYNAMIC, see c-info")
cls("c-kbps", "module_station_row__kbps", "DYNAMIC, see c-info")
cls("picked", "is_picked", "stations.js:160-161")
cls("loading", "is_loading", "card with a loading station; ring.js. Also a state kind of the buffer line (see state)")
cls("finishing", "is_finishing", "ring.js")
cls("fade", "is_fading", "ring.js")
ident("pick", "deck_library__pick")
ident("pick-list", "deck_library__pick_list")
ident("count", "deck_library__count")
ident("view-grid", "deck_library__view_grid")
ident("view-list", "deck_library__view_list")
ident("list-sentinel", "deck_library__list_sentinel")
ident("list-head", "deck_library__list_head")
ident("grid", "deck_library__grid")
ident("empty", "deck_library__empty")

# ---------------------------------------------------------------------------------------------------- sheets
cls("sheet", "module_sheet", "both sheets")
cls("sheet-head", "module_sheet__head")
cls("sheet-foot", "module_sheet__foot")
cls("sheet-note", "module_sheet__note")
cls("sheet-done", "module_sheet__done")
cls("chips", "module_chip_group")
ident("sheet", "deck_filter_sheet")
ident("sheet-close", "deck_filter_sheet__close")
ident("type-chips", "deck_filter_sheet__type_chips")
ident("sort-chips", "deck_filter_sheet__sort_chips")
ident("sheet-clear", "deck_filter_sheet__clear")
ident("sheet-done", "deck_filter_sheet__done")
ident("settings", "deck_settings_sheet")
ident("settings-title", "deck_settings_sheet__title")
ident("settings-close", "deck_settings_sheet__close")
ident("settings-about", "deck_settings_sheet__about")
ident("playback-chips", "deck_settings_sheet__playback_chips")
ident("playback-note", "deck_settings_sheet__playback_note")
ident("playback-title", "deck_settings_sheet__playback_title")
ident("quality-part", "deck_settings_sheet__quality_part")
ident("quality-chips", "deck_settings_sheet__quality_chips")
ident("quality-note", "deck_settings_sheet__quality_note")
ident("forget-format", "deck_settings_sheet__forget_format")

# ---------------------------------------------------------------------------------------------------- player deck
cls("player", "deck_player")
cls("center", "deck_player__center")
cls("right", "deck_player__right")
cls("meters", "deck_player__meters")
cls("np", "module_now_playing")
cls("np-art", "module_now_playing__art", "also carries part_art")
cls("np-text", "module_now_playing__text")
cls("np-title", "module_now_playing__title")
cls("np-sub", "module_now_playing__sub")
cls("np-meta", "module_now_playing__meta")
cls("meta-text", "module_now_playing__meta_text", "player.js:101")
cls("roll", "module_now_playing__roll", "player.js:103,161")
cls("tx", "module_now_playing__tx", "player.js:159")
cls("scrolls", "is_scrolling", "player.js:136")
cls("transport", "module_transport")
cls("line", "module_buffer_line")
cls("line-val", "module_buffer_line__value")
cls("state", "module_buffer_line__state", "player.js:42 builds 'state ' + kind")
cls("playing", "is_playing", "DYNAMIC: renderer state word is the class (player.js:42); ALSO card/station marker (markPlaying)")
cls("paused", "is_paused", "DYNAMIC, see playing")
cls("stopped", "is_stopped", "DYNAMIC, see playing")
cls("resuming", "is_resuming", "DYNAMIC, see playing")
cls("is-playing", "is_playing", "on <body>: connect.js:11; cards.css `body:not(.is-playing) .bars i`")
cls("next", "module_next_meter")
cls("idle", "is_idle", "next meter when nothing loads")
cls("volume", "module_volume_meter")
cls("vol-hit", "module_volume_meter__hit")
cls("muted-on", "is_muted", "volume meter muted state")
cls("m-label", "module_meter__label", "shared by both meters")
cls("m-name", "module_meter__name")
cls("m-val", "module_meter__value")
cls("m-act", "module_meter__actions")
cls("u", "module_meter__unit", "the <span class=u> in m-val")
cls("n", "module_meter__number", "the <span class=n> in m-val")
cls("good", "is_good", "DYNAMIC: player.js:212 level word is the class of the buffer bar fill")
cls("low", "is_low", "DYNAMIC, see good")
cls("empty", "is_empty", "DYNAMIC, see good (not the #empty id)")
ident("player", "deck_player")
ident("np-art", "deck_player__art")
ident("spinner", "deck_player__spinner")
ident("title", "deck_player__title", "CSS uses #title")
ident("subtitle", "deck_player__subtitle")
ident("meta", "deck_player__meta")
ident("stop", "deck_player__stop", "CSS uses #stop")
ident("pause", "deck_player__pause", "CSS uses #pause")
ident("state", "deck_player__state")
ident("buffer-fill", "deck_player__buffer_fill")
ident("buffer-val", "deck_player__buffer_value")
ident("next", "deck_player__next")
ident("next-name", "deck_player__next_name")
ident("next-num", "deck_player__next_number")
ident("next-unit", "deck_player__next_unit")
ident("next-fill", "deck_player__next_fill")
ident("cancel", "deck_player__cancel")
ident("volume", "deck_player__volume")
ident("mute", "deck_player__mute")
ident("volume-hit", "deck_player__volume_hit")
ident("volume-fill", "deck_player__volume_fill")
ident("volume-val", "deck_player__volume_value")
ident("volume-down", "deck_player__volume_down", "CSS uses #volume-down")
ident("volume-up", "deck_player__volume_up", "CSS uses #volume-up")
ident("notice", "deck_player__notice", "the toast")

# ---------------------------------------------------------------------------------------------------- icons
for name in ["play", "pause", "stop", "search", "radio", "speaker", "vol", "mute", "minus", "plus", "gear", "filter", "grid",
             "list", "refresh", "check", "x", "monitor", "sun", "moon", "menu"]:
    ROWS.append(("icon", f"i-{name}", f"icon_{name}", "sprite <symbol id> and every <use href='#...'> and JS string"))

# Names that stay as they are: data attributes are not CSS names, and the theme attribute is the user's choice.
KEPT = ["data-index", "data-sort", "data-theme-choice", "data-theme (on <html>)", "data-url", "data-name",
        "CSS variables (--sp-1, --bg, ...)", "#mark in logo.svg", "aria-* attributes"]

SPLITS = [r for r in ROWS if " OR " in r[2]]


def build():
    entries = []
    for kind, old, new, note in ROWS:
        prefix = {"class": ".", "id": "#", "icon": "#"}[kind]
        entries.append({"kind": kind, "old": prefix + old, "new": prefix + new if " OR " not in new else new,
                        "note": note, "status": "todo"})
    # keep the status of what was marked done before
    if JSON.exists():
        before = {(e["kind"], e["old"]): e["status"] for e in json.loads(JSON.read_text())["entries"]}
        for e in entries:
            e["status"] = before.get((e["kind"], e["old"]), "todo")
    return entries


def used_names():
    """Every class, id and icon the page uses, read from its files."""
    css = "".join(p.read_text() for p in sorted((ASSETS / "css").glob("*.css")))
    css = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
    css = re.sub(r'url\([^)]*\)|"[^"]*"|\d+\.\d+', "", css)
    html = (ASSETS / "index.html").read_text()
    js = "".join(p.read_text() for p in sorted((ASSETS / "js").glob("*.js")))
    classes = set(re.findall(r"\.([a-zA-Z_][\w-]*)", css))
    for value in re.findall(r'class="([^"]*)"', html):
        classes.update(value.split())
    # JS: class names in className strings and classList calls
    for value in re.findall(r'className:\s*[`"\']([^`"\']*)', js):
        classes.update(t for t in re.split(r"[\s$]", re.sub(r"\$\{[^}]*\}", " ", value)) if re.fullmatch(r"[a-z][\w-]*", t))
    for value in re.findall(r'classList\.(?:add|remove|toggle)\("([^"]+)"', js):
        classes.add(value)
    ids = set(re.findall(r'id="([^"]+)"', html)) | {i for i in re.findall(r"#([a-zA-Z][\w-]*)", css)
                                                  if not re.fullmatch(r"[0-9a-f]{3,8}", i)}
    return classes, ids


# classes that the renaming added to bare tags or made out of two meanings; they are not rows of the map
ADDED = {"part_bar__fill", "part_eq__bar", "part_badge", "part_key_hint", "part_art__logo", "part_mark", "module_speaker_row__dot",
         "module_now_playing__separator", "util_visually_hidden"}


def check(entries):
    """After the renaming: the page uses only the new names, and none of the old ones is left."""
    classes, ids = used_names()
    new_c = {e["new"][1:] for e in entries if e["kind"] == "class" and " OR " not in e["new"]} | ADDED
    new_i = {e["new"][1:] for e in entries if e["kind"] in ("id", "icon")}
    old_c = {e["old"][1:] for e in entries if e["kind"] == "class"}
    old_i = {e["old"][1:] for e in entries if e["kind"] in ("id", "icon")}
    print(f"page uses {len(classes)} classes and {len(ids)} ids/icons; map has {len(new_c)} class names and {len(new_i)} id/icon names")
    ok = True
    unknown = sorted(classes - new_c)
    stale = sorted((classes & old_c) - new_c)
    if unknown:
        ok = False
        print("classes in the page that are not a new name of the map:", " ".join(unknown))
    if stale:
        ok = False
        print("OLD classes still in the page:", " ".join(stale))
    unknown_ids = sorted(ids - new_i)
    stale_ids = sorted((ids & old_i) - new_i)
    if unknown_ids:
        ok = False
        print("ids in the page that are not a new name of the map:", " ".join(unknown_ids))
    if stale_ids:
        ok = False
        print("OLD ids still in the page:", " ".join(stale_ids))
    return ok


def write_doc(entries):
    tally = {"todo": 0, "done": 0}
    for e in entries:
        tally[e["status"]] += 1
    out = ["# Web page rename map", "",
           "Generated by `crates/web/visual/rename_map.py` (the one place the map is kept; edit it there, then run it). "
           "An entry is **done** when the renaming is made in the CSS, HTML and JS; `visual.py compare` showed the page "
           "unchanged (pictures and computed styles) when it was.", "",
           f"**{len(entries)} names**: {tally['done']} done, {tally['todo']} todo.", "",
           "## Naming", "",
           "| What | Pattern | Example |", "|---|---|---|",
           "| Part (atomic) | `part_<name>` | `part_chip` |",
           "| Module (compound) | `module_<name>` | `module_station_card` |",
           "| Deck (a region) | `deck_<name>` | `deck_player` |",
           "| Frame (page skeleton) | `frame_<name>` | `frame_shell` |",
           "| Utility | `util_<name>` | `util_only_small` |",
           "| A piece inside one component | `<owner>__<piece>` | `module_station_card__name` |",
           "| State | `is_<state>` | `is_active` |",
           "| Variant or size | `as_<variant>` | `as_small` |",
           "| Id (one instance) | `<deck>__<what>` | `deck_player__volume_mute` |",
           "| Sprite icon | `icon_<name>` | `icon_play` |", "",
           "Names that stay: " + ", ".join(f"`{k}`" for k in KEPT) + ".", "",
           "## Places that need more than a find and replace", "",
           "- **Two meanings, one name** (split when renaming): `.logo` (brand mark vs station picture), `.dot` (status light vs "
           "separator in the meta line).",
           "- **Classes made from data in JS** (the JS has to produce the new name, and `-` becomes `_`): "
           "`path.kind` (`bit-perfect`, `converted`, `direct`), the renderer state (`playing`, `paused`, `stopped`, `resuming`), "
           "the buffer level (`good`, `low`, `empty`), the cell kinds (`c-info`, `c-format`, `c-quality`, `c-kbps`), "
           "`toast show error`.",
           "- **Selectors in JS**: `.main`, `.content`, `.ring`, `.picked`, `.arrow`, `.card[data-index]`, `#list-head .sort`, "
           "`[aria-pressed=true]` and every `byId('...')` (94 ids).",
           "- **Selectors in CSS that use ids**: `#open-side`, `#pause`, `#stop`, `#title`, `#volume-down`, `#volume-up`, "
           "`#playback-chips`, `#quality-chips`, `#quality-part`.",
           "- **`.bar i`**: the fill is a bare `<i>`; it gets the class `part_bar__fill`.",
           "- **`kbd`, `b`, `i` are tags** that get a class (`part_key_hint`, `part_badge`, `part_bar__fill`).",
           "- **Classes added to bare tags** (the page had no class to hold on to): `part_key_hint` on `<kbd>`, `part_bar__fill` on the "
           "`<i>` of a bar, `part_eq__bar` on the three `<i>` of the equaliser, `part_badge` on the filter badge `<b>`, "
           "`part_art__logo` on the station picture.",
           "- **Dead class**: `grow` (on `.group` in index.html) has no style; drop it.",
           "- **JS function names** (`openSheet`, `drawStations`, ...) are not part of this map; `visual.py` calls "
           "`openSheet()`, `openSide()` and `openSettings(i)`.", ""]
    for title, kind in (("Classes", "class"), ("Ids", "id"), ("Sprite icons", "icon")):
        out += [f"## {title}", "", "| Old | New | Status | Note |", "|---|---|---|---|"]
        for e in entries:
            if e["kind"] == kind:
                out.append(f"| `{e['old']}` | `{e['new']}` | {e['status']} | {e['note']} |")
        out.append("")
    DOC.write_text("\n".join(out))


def main():
    args = sys.argv[1:]
    entries = build()
    if "--done" in args:
        names = set(args[args.index("--done") + 1:])
        for e in entries:
            if e["old"] in names or e["old"][1:] in names:
                e["status"] = "done"
    JSON.write_text(json.dumps({"entries": entries}, indent=1, ensure_ascii=False) + "\n")
    write_doc(entries)
    print(f"wrote {JSON.name} and {DOC} ({len(entries)} names)")
    if "--check" in args and not check(entries):
        sys.exit(1)


if __name__ == "__main__":
    main()
