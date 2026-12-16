# Visual check for the web page

Proves that a change of the page's code (a renaming, a split of the stylesheet) did not change what the page looks like:
the pictures before and after must be **bit-identical**.

| File | What |
|---|---|
| `rename_map.py` | The rename map: every class, id and icon, old to new. Writes `rename_map.json` and `docs/web-rename-map.md`. `--check` fails when the page uses a name the map lacks. |
| `visual.py` | `capture`, `compare`, `selftest` (see the top of the file for how it keeps the pictures the same). |
| `components.py` + `components.html` | A catalog of every part, module, deck and frame, drawn by the page's own CSS and scripts. `python3 components.py` then open http://127.0.0.1:18090/. Needs only Python; it joins the files the way build.rs does, so a new file shows up by itself. |
| `flows.py` | Click flows: what clicks, keys, typing, holds and drags do (the requests the page sends, the whole page after every step, what it keeps). `capture`, `compare`. |
| `baseline/` | The 32 pictures of the page **before** any renaming (taken from commit 4f7fdb6; the pictures have not changed since), each with `<scene>.styles.json.gz` (the computed style of every element), `manifest.json` (hashes) and `all.css.txt` (the style sheet as served, a copy for reading: it ends in .txt so the IDE does not look for its fonts); and `flows.json`, the hashes of the 34 click flows. The styles, `manifest.json`, `all.css.txt` and `flows.json` were taken again after the accessibility fixes (a hidden page title in a header, the headings, the sort buttons: the pictures are the same, the page has a new element and other tags); before that they matched the renamed page of commit f471931. |

## Needs

`google-chrome`, `cargo`, and Python with `websockets`, `Pillow` and `numpy`. It starts its own `streamer-web` on a free port
(never the one on 8080) and its own headless Chrome.

## The loop

The pictures are taken of a debug build, which serves the joined style sheet. A release build serves it made small by
lightningcss, which writes `rgb(0 0 0 / .35)` as `#00000059` (89/255): 9 of the 32 pictures then differ by one level in a
few pixels (checked once, nothing else differs), so the check is not run on a release build.

```bash
python3 visual.py capture /tmp/after            # builds streamer-web (the page is compiled into it), takes 32 pictures
python3 visual.py compare baseline /tmp/after   # exit 0 and "32/32 pictures bit-identical" + "32/32 scenes have identical computed styles"
```

The computed styles catch what a picture cannot show: a value that renders the same, or a rule that now wins by a different order. A difference is drawn in `/tmp/after/_diff/<scene>.png` (the changed pixels in red).

The baseline was taken before the renaming, with the old class and id names. The scenes are written with the old names too;
`capture` translates them with `rename_map.json` (`--names new`, the default now that the page has the new names; use
`--names old` to take pictures of a checkout from before the renaming).

`python3 visual.py selftest` takes everything twice from the same code and compares: it must say STABLE. If it ever does
not (a new Chrome, another machine), the baseline has to be taken again on that machine first.

## What the 32 scenes cover

Desktop 1440x900, tablet 900x1000, phone 390x844; dark and light; list and grid; no speaker, speakers to pick from, playing,
paused and muted, loading the next station (ring and Next meter), an error notice, a check that runs; the filter sheet
(with types and a sort set), the speaker settings sheet (relay and direct), the side drawer on a phone, a typed search, a
search with no result, a scrolled list with the stuck header, hover on a card and on a row, a sorted list.

What it does not cover: the real audio path, the Server-Sent Events stream (a stand-in delivers one state), and anything
that moves (animations are off on purpose). The flows cover some of that.

## The click flows

The pictures never click. `flows.py` does what a user does, in 34 flows (a pick, a play, the layout, every sort column, the
filter sheet, the settings sheet, the side drawer on a phone, every player button, volume taps, holds and drags, every
key, the search, the theme), and writes down after every step what can be seen:

* the requests the page sends to the player (a hold or a drag is written as `once` or `many`: how often is not the same twice),
* the page itself: every element, its classes, attributes, inline style and text (as a hash; the pages are kept in `dom/`),
* what the page keeps: localStorage, the focused element, the variables on `<html>`.

```bash
python3 flows.py capture /tmp/flows            # takes the 34 flows
python3 flows.py compare baseline /tmp/flows   # exit 0 and "34/34 flows identical"
```

It uses the names the page has now. To check a change of the scripts, take the "before" from the old commit: check it out in
a worktree, copy `visual.py` and `flows.py` there, capture, and compare with that.
