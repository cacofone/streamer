#!/usr/bin/env python3
"""Click flows of the web page: what a click, a key or a drag does, taken before and after a change of the scripts.

The pictures of visual.py show how the page looks; they never click. This one does what a user does (clicks, keys,
typing, holding, dragging) in headless Chrome, and after every step writes down what can be seen of the result:

  * the requests the page sends to the player (POSTs; the page gets no answer, as in visual.py),
  * the page itself (every element, its classes, attributes, inline style and text),
  * what the page keeps (localStorage, the focused element, the variables on <html>).

    python3 flows.py capture DIR [--no-build]       takes every flow, writes DIR/flows.json (+ DIR/dom/*.html.gz)
    python3 flows.py compare DIR_A DIR_B            exit 0 when every step of every flow is the same

It uses the names of the page as they are now (part_, module_, deck_, frame_), so it runs on any commit since the
renaming. To take the "before" of a change: check the old commit out in a worktree, copy visual.py and flows.py there,
and capture. Two things that are not the same from one load to the next are left out of the page: the classes that say
a logo has loaded, and the number of times a held button repeats (a hold is written as one request or many).
"""

import argparse
import base64
import gzip
import hashlib
import json
import pathlib
import shutil
import socket
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
# the page, the fixed states and the Chrome flags are the ones of visual.py
from visual import CHROME, DESKTOP, PHONE, STATES, STREAMER, Page, free_port, injection, settled  # noqa: E402

NAMES = "new"
RECORD = """(() => {
  window.__posts = [];
  const before = window.fetch;
  window.fetch = (url, options) => {
    if (options && options.method === "POST") window.__posts.push([String(url), String(options.body || "")]);
    return before(url, options);
  };
})();"""

SNAPSHOT = """(() => {
  const body = document.body.cloneNode(true);
  // a logo that has loaded is marked by the page when the picture arrives: that moment is not the same every time
  for (const e of body.querySelectorAll("[class]")) {
    e.setAttribute("class", e.getAttribute("class").split(/\\s+/).filter((c) => c && c !== "is_loaded" && c !== "is_with_logo").join(" "));
  }
  const active = document.activeElement;
  return JSON.stringify({
    dom: body.outerHTML,
    html_style: document.documentElement.getAttribute("style") || "",
    theme: document.documentElement.dataset.theme || "",
    storage: Object.fromEntries(Object.entries(localStorage).sort()),
    active: active ? (active.id || active.tagName) : "",
    scroll: [document.querySelector(".frame_main").scrollTop],
    posts: window.__posts.splice(0),
  });
})()"""

CENTER = """(() => {
  const e = document.querySelector(%s);
  if (!e) return null;
  e.scrollIntoView({ block: "center", inline: "center" });
  const r = e.getBoundingClientRect();
  return [r.x + r.width / 2, r.y + r.height / 2, r.width, r.height];
})()"""


# --------------------------------------------------------------------------------------------------------- flows
# (name, window, state, theme, layout, steps). A step is (kind, ...): click SEL | key K | type SEL TEXT | wait SECONDS |
# down SEL | up | hold SEL SECONDS | drag SEL FROM TO | js CODE | snap.   A snapshot is taken after every step.
FLOWS = []


def flow(name, state="playing", size=DESKTOP, theme="dark", layout="list", storage=None, steps=()):
    FLOWS.append({"name": name, "state": state, "size": size, "theme": theme, "layout": layout,
                  "storage": storage or {}, "steps": list(steps)})


CARD = ".module_station_card"
flow("start_playing_list", steps=[("snap",)])
flow("start_playing_grid", layout="grid", steps=[("snap",)])
flow("start_loading", state="loading", steps=[("snap",), ("wait", 0.4), ("snap",)])
flow("start_error", state="error", steps=[("snap",)])
flow("start_checking", state="checking", steps=[("snap",)])

flow("pick_a_card_then_play", layout="grid", steps=[
    ("click", f"{CARD}:nth-child(3)"), ("click", f"{CARD}:nth-child(5)"),
    ("click", f"{CARD}:nth-child(5) .module_station_card__play"), ("wait", 0.2)])
flow("pick_is_let_go", layout="grid", steps=[
    ("click", f"{CARD}:nth-child(2)"), ("click", f"{CARD}:nth-child(4)"), ("wait", 5.4)])
flow("play_from_the_row", steps=[
    ("click", f"{CARD}:nth-child(2) .module_station_card__row_play"), ("click", f"{CARD}:nth-child(2)")])
flow("play_the_hero", steps=[("click", "#deck_head__hero_play")])

flow("layout_grid_list_grid", steps=[
    ("click", "#deck_library__view_grid"), ("click", "#deck_library__view_list"), ("click", "#deck_library__view_grid")])
flow("sort_every_column_three_times", steps=[
    s for button in ("name", "songs", "format", "quality", "bitrate")
    for s in [("click", f'#deck_library__list_head [data-sort="{button}"]')] * 3])
flow("sort_by_name_in_the_grid", layout="grid", steps=[("click", '#deck_library__list_head [data-sort="name"]')])

flow("filter_sheet_open_choose_clear_close", steps=[
    ("click", "#deck_head__open_filter"), ("click", "#deck_filter_sheet__type_chips .part_button:nth-child(1)"),
    ("click", "#deck_filter_sheet__type_chips .part_button:nth-child(3)"), ("click", "#deck_filter_sheet__type_chips .part_button:nth-child(1)"),
    ("click", "#deck_filter_sheet__clear"), ("click", "#deck_filter_sheet__done")])
flow("filter_sheet_close_by_x_scrim_escape", steps=[
    ("click", "#deck_head__open_filter"), ("click", "#deck_filter_sheet__close"),
    ("click", "#deck_head__open_filter"), ("js", "closeSheet()"),
    ("click", "#deck_head__open_filter"), ("key", "Escape")])
flow("filter_sheet_on_the_phone", size=PHONE, steps=[
    ("click", "#deck_head__open_filter"), ("click", "#deck_filter_sheet__sort_chips .part_button:nth-child(2)"),
    ("click", "#frame_shell__filter_scrim")])
flow("filter_sheet_with_a_saved_choice", storage={"types": '["Jazz","Classical"]', "sort": '{"column":"bitrate","dir":"desc"}'},
     steps=[("click", "#deck_head__open_filter"), ("click", "#deck_filter_sheet__clear")])

flow("settings_sheet_choose_every_button", steps=[
    ("click", "#deck_side__speakers > li:nth-child(2) .module_speaker_row"),
    ("click", "#deck_side__speakers > li:nth-child(2) [aria-label^='Settings for']"),
    ("click", "#deck_settings_sheet__playback_chips .part_button:nth-child(2)"),
    ("click", "#deck_settings_sheet__playback_chips .part_button:nth-child(1)"),
    ("click", "#deck_settings_sheet__quality_chips .part_button:nth-child(2)"),
    ("click", "#deck_settings_sheet__close")])
flow("settings_sheet_close_by_scrim_and_escape", steps=[
    ("js", "openSettings(0)"), ("click", "#frame_shell__settings_scrim"), ("js", "openSettings(1)"), ("key", "Escape")])

flow("side_drawer_on_the_phone", state="pick", size=PHONE, steps=[
    ("click", "#deck_head__open_side"), ("click", "#deck_side__close"),
    ("click", "#deck_head__open_side"), ("click", "#frame_shell__side_scrim"),
    ("click", "#deck_head__open_side"), ("key", "Escape")])
flow("side_buttons", steps=[("click", "#deck_side__check_all"), ("click", "#deck_side__refresh_speakers")])
flow("speaker_rows_are_clicked", steps=[
    ("click", "#deck_side__speakers > li:nth-child(1) .module_speaker_row"), ("click", "#deck_side__speakers > li:nth-child(2) .module_speaker_row")])

flow("player_buttons", steps=[
    ("click", "#deck_player__pause"), ("click", "#deck_player__stop"), ("click", "#deck_player__mute")])
flow("player_buttons_while_loading", state="loading", steps=[("click", "#deck_player__stop"), ("key", "Escape")])
flow("volume_buttons_tap_and_hold", steps=[
    ("click", "#deck_player__volume_up"), ("click", "#deck_player__volume_down"),
    ("hold", "#deck_player__volume_up", 0.7), ("hold", "#deck_player__volume_down", 0.7)])
flow("volume_drag", steps=[("drag", "#deck_player__volume_hit", 0.2, 0.8), ("drag", "#deck_player__volume_hit", 0.9, 0.1)])
flow("volume_drag_muted", state="paused_muted", steps=[("drag", "#deck_player__volume_hit", 0.5, 0.6)])

flow("keys", steps=[("key", k) for k in ("p", "s", "+", "=", "-", "m", "/", "Escape", "x")])
flow("keys_while_typing", steps=[("click", "#deck_head__search_input"), ("key", "p"), ("wait", 0.6), ("key", "m"), ("wait", 0.6),
                                  ("key", "Escape"), ("wait", 0.6)])
flow("search_type_enter_escape", steps=[
    ("type", "#deck_head__search_input", "radio club"), ("wait", 0.5), ("key", "Enter"), ("click", "#deck_head__search_input"),
    ("type", "#deck_head__search_input", "zzzzzz"), ("wait", 0.5), ("key", "Escape"), ("wait", 0.5)])
flow("search_with_escape_while_loading", state="loading", steps=[
    ("type", "#deck_head__search_input", "jazz"), ("wait", 0.5), ("key", "Escape")])

flow("theme_all_three", steps=[
    ("click", '[data-theme-choice="light"]'), ("click", '[data-theme-choice="system"]'),
    ("click", '[data-theme-choice="dark"]')])
flow("theme_light_start", theme="light", steps=[("click", '[data-theme-choice="dark"]')])

flow("scroll_makes_the_header_stick", steps=[
    ("js", "document.querySelector('.frame_main').scrollTop = 900"), ("wait", 0.3),
    ("js", "document.querySelector('.frame_main').scrollTop = 0"), ("wait", 0.3)])
flow("resize_changes_the_scale_and_the_scrollbar", steps=[
    ("js", "devicePixelRatio, window.dispatchEvent(new Event('resize'))")])


# ---------------------------------------------------------------------------------------------------------- run
def run_step(page, step, base):
    kind = step[0]
    if kind == "snap":
        return
    if kind == "wait":
        time.sleep(step[1])
    elif kind == "js":
        page.js(step[1])
        time.sleep(0.15)
    elif kind == "key":
        key = step[1]
        text = key if len(key) == 1 else ""
        code = {"Escape": 27, "Enter": 13}.get(key, ord(key[0]) if len(key) == 1 else 0)
        page.send("Input.dispatchKeyEvent", type="keyDown", key=key, text=text, windowsVirtualKeyCode=code)
        page.send("Input.dispatchKeyEvent", type="keyUp", key=key, windowsVirtualKeyCode=code)
        time.sleep(0.5)  # a key may start a request (the search); its answer has to be drawn before the snapshot
    elif kind == "type":
        selector = step[1]
        page.js(f"(() => {{ const e = document.querySelector({json.dumps(selector)}); e.focus(); e.value = {json.dumps(step[2])};"
                f" e.dispatchEvent(new Event('input', {{ bubbles: true }})); }})()")
        time.sleep(0.3)
    elif kind in ("click", "hold", "drag"):
        box = page.js(CENTER % json.dumps(step[1]))
        if box is None:
            raise SystemExit(f"flow step finds nothing: {step}")
        x, y, w, h = box
        time.sleep(0.05)
        if kind == "click":
            page.send("Input.dispatchMouseEvent", type="mouseMoved", x=x, y=y)
            page.send("Input.dispatchMouseEvent", type="mousePressed", x=x, y=y, button="left", clickCount=1)
            page.send("Input.dispatchMouseEvent", type="mouseReleased", x=x, y=y, button="left", clickCount=1)
        elif kind == "hold":
            page.send("Input.dispatchMouseEvent", type="mouseMoved", x=x, y=y)
            page.send("Input.dispatchMouseEvent", type="mousePressed", x=x, y=y, button="left", clickCount=1)
            time.sleep(step[2])
            page.send("Input.dispatchMouseEvent", type="mouseReleased", x=x, y=y, button="left", clickCount=1)
        else:
            left, top = x - w / 2, y - h / 2
            a, b = step[2], step[3]
            sx, ex = left + w * a, left + w * b
            page.send("Input.dispatchMouseEvent", type="mouseMoved", x=sx, y=y)
            page.send("Input.dispatchMouseEvent", type="mousePressed", x=sx, y=y, button="left", clickCount=1)
            for i in range(1, 6):
                page.send("Input.dispatchMouseEvent", type="mouseMoved", x=sx + (ex - sx) * i / 5, y=y, buttons=1)
                time.sleep(0.12)
            page.send("Input.dispatchMouseEvent", type="mouseReleased", x=ex, y=y, button="left", clickCount=1)
            time.sleep(0.3)
        time.sleep(0.25)
    else:
        raise SystemExit(f"unknown flow step {step}")


def normal_posts(posts):
    """A hold repeats every 130 ms and a drag every 80: how many times is not the same twice, so it is one or many."""
    out = []
    for url, body in posts:
        if out and out[-1][0] == url and out[-1][1] == body:
            out[-1][2] = "many"
        else:
            out.append([url, body, "once"])
    return out


def take_flow(page, base, spec, dom_dir):
    scene = {"theme": spec["theme"], "layout": spec["layout"], "storage": spec["storage"]}
    width, height = spec["size"]
    page.send("Emulation.setDeviceMetricsOverride", width=width, height=height, deviceScaleFactor=1, mobile=False)
    source = injection(scene, STATES[spec["state"]]) + RECORD
    identifier = page.send("Page.addScriptToEvaluateOnNewDocument", source=source)
    page.events.clear()
    page.send("Page.navigate", url="about:blank")
    page.wait_event("Page.loadEventFired", 10)
    page.events.clear()
    page.send("Page.navigate", url=base + "/")
    if not page.wait_event("Page.loadEventFired", 30):
        raise SystemExit("the page did not load")
    settled(page, NAMES)
    log = []
    for number, step in enumerate([("snap",)] + [s for s in spec["steps"]]):
        if number:
            run_step(page, step, base)
            if step[0] in ("click", "key", "type", "hold", "drag"):
                settled(page, NAMES)  # a click may ask for the stations again: wait until they are drawn
        snap = json.loads(page.js(SNAPSHOT))
        dom = snap.pop("dom")
        digest = hashlib.sha256(dom.encode()).hexdigest()
        (dom_dir / f"{spec['name']}.{number:02d}.html.gz").write_bytes(gzip.compress(dom.encode(), mtime=0))
        snap["posts"] = normal_posts(snap["posts"])
        snap["dom_sha256"] = digest
        snap["step"] = list(step)
        log.append(snap)
    page.send("Page.removeScriptToEvaluateOnNewDocument", identifier=identifier["identifier"])
    return log


def capture(out, build):
    out = pathlib.Path(out)
    dom_dir = out / "dom"
    shutil.rmtree(dom_dir, ignore_errors=True)
    dom_dir.mkdir(parents=True, exist_ok=True)
    if build:
        subprocess.run(["cargo", "build", "-q", "-p", "cacofone-streamer-web", "--bin", "streamer-web"], cwd=STREAMER,
                       check=True)
    binary = STREAMER / "target" / "debug" / "streamer-web"
    scratch = pathlib.Path(tempfile.mkdtemp(prefix="flows-"))
    server_port, chrome_port = free_port(), free_port()
    server = subprocess.Popen(
        [str(binary), "--playlist", "stations/cacofone-hifi-radio.m3u", "--logos", "stations/logos", "--listen",
         f"127.0.0.1:{server_port}", "--config", str(scratch / "config.toml")],
        cwd=STREAMER, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    chrome = subprocess.Popen(
        [CHROME, "--headless=new", f"--remote-debugging-port={chrome_port}", f"--user-data-dir={scratch / 'profile'}",
         "--force-device-scale-factor=1", "--force-color-profile=srgb", "--font-render-hinting=none", "--disable-lcd-text",
         "--disable-gpu", "--deterministic-mode", "--no-first-run", "--no-default-browser-check", "--disable-extensions",
         "--disable-background-networking", "--mute-audio", "--no-sandbox", "--window-size=1500,1100", "about:blank"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    result = {}
    try:
        for _ in range(100):
            try:
                socket.create_connection(("127.0.0.1", server_port), 0.2).close()
                break
            except OSError:
                time.sleep(0.1)
        else:
            raise SystemExit("streamer-web did not start")
        base = f"http://127.0.0.1:{server_port}"
        page = Page(chrome_port)
        for number, spec in enumerate(FLOWS, 1):
            # noinspection PyTypeChecker
            result[spec["name"]] = take_flow(page, base, spec, dom_dir)
            print(f"  [{number}/{len(FLOWS)}] {spec['name']} ({len(result[spec['name']])} steps)", flush=True)
    finally:
        chrome.terminate()
        server.terminate()
        for process in (chrome, server):
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
        shutil.rmtree(scratch, ignore_errors=True)
    (out / "flows.json").write_text(json.dumps(result, indent=1, sort_keys=True) + "\n")
    print(f"{len(result)} flows in {out}")


def compare(dir_a, dir_b):
    a = json.loads((pathlib.Path(dir_a) / "flows.json").read_text())
    b = json.loads((pathlib.Path(dir_b) / "flows.json").read_text())
    bad = 0
    steps = 0
    for name in sorted(set(a) | set(b)):
        if name not in a or name not in b:
            print(f"ONLY IN ONE  {name}")
            bad += 1
            continue
        if len(a[name]) != len(b[name]):
            print(f"DIFFERENT    {name}: {len(a[name])} steps against {len(b[name])}")
            bad += 1
            continue
        for number, (x, y) in enumerate(zip(a[name], b[name])):
            steps += 1
            if x != y:
                keys = [k for k in x if x[k] != y.get(k)]
                print(f"DIFFERENT    {name} step {number} {x['step']}: {', '.join(keys)}")
                if "posts" in keys:
                    print(f"               posts: {x['posts']}  !=  {y['posts']}")
                bad += 1
                break
    total = len(set(a) | set(b))
    print(f"{total - bad}/{total} flows identical ({steps} steps looked at)")
    return 1 if bad else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    c = sub.add_parser("capture")
    c.add_argument("dir")
    c.add_argument("--no-build", action="store_true")
    k = sub.add_parser("compare")
    k.add_argument("a")
    k.add_argument("b")
    args = parser.parse_args()
    if args.command == "capture":
        capture(args.dir, not args.no_build)
    else:
        sys.exit(compare(args.a, args.b))


if __name__ == "__main__":
    main()
