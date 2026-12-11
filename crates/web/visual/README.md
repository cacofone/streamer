# Visual check for the web page

Proves that a change of the page's code (a renaming, a split of the stylesheet) did not change what the page looks like:
the pictures before and after must be **bit-identical**.

| File | What |
|---|---|
| `rename_map.py` | The rename map: every class, id and icon, old to new. Writes `rename_map.json` and `docs/web-rename-map.md`. `--check` fails when the page uses a name the map lacks. |
| `visual.py` | `capture`, `compare`, `selftest` (see the top of the file for how it keeps the pictures the same). |
| `baseline/` | The 32 pictures of the page **before** any renaming (taken from commit 4f7fdb6), each with `<scene>.styles.json.gz` (the computed style of every element), `manifest.json` (hashes) and `all.css`. |

## Needs

`google-chrome`, `cargo`, and Python with `websockets`, `Pillow` and `numpy`. It starts its own `streamer-web` on a free port
(never the one on 8080) and its own headless Chrome.

## The loop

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
that moves (animations are off on purpose).
