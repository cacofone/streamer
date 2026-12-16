#!/usr/bin/env python3
"""Before/after screenshots of the web page, to show that a refactor changed nothing: the pictures must be bit-identical.

    python3 visual.py capture DIR [--names old|new] [--only TEXT] [--no-build]
    python3 visual.py compare DIR_A DIR_B          exit 0 when every picture is identical, 1 when not
    python3 visual.py selftest                     capture twice from the same code and compare: proves the method is stable

How it stays the same from run to run:
  * its own streamer-web (own port, own empty config), never the one that runs on 8080; the page, the
    stylesheet and the scripts, and the station list with its logos, come from that real server, so the picture shows
    what the build serves;
  * the state of the player (speakers, what plays, the meters, notices) is fixed: the page gets a stand-in for
    EventSource that delivers one fixed state, and its POST requests are swallowed;
  * animations and transitions are switched off, the theme, layout, sort and filters are set before the page starts,
    one viewport size per picture, scale 1, no font smoothing that depends on the screen;
  * headless Chrome draws it, over its debugging protocol (only the `websockets` package is needed, and Pillow, numpy).

`--names new` translates the selectors that the scenes use (the old names written in this file) with rename_map.json, so
the same scenes run on the page after the renaming. The scenes call `openSheet()`, `openSide()` and `openSettings(i)`
of the page's scripts, which the renaming leaves alone.
"""
import argparse
import base64
import gzip
import hashlib
import json
import pathlib
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request

import numpy as np
from PIL import Image
from websockets.sync.client import connect

HERE = pathlib.Path(__file__).resolve().parent
STREAMER = HERE.parent.parent.parent
CHROME = "google-chrome"

# ------------------------------------------------------------------------------------------------------ the fixed states
SPEAKERS = [
    {"index": 0, "name": "Kitchen Speaker", "model": "Example Mini Receiver", "address": "192.0.2.10", "active": False,
     "playback": "direct", "quality": None, "learned": None, "local": False, "offered": [0, 1, 2, 3, 4], "not_found": False},
    {"index": 1, "name": "Living Room", "model": "Example Stereo Receiver", "address": "192.0.2.11", "active": False,
     "playback": "relay", "quality": 2, "learned": "24-bit / 48 kHz", "local": False, "offered": [0, 1, 2, 3, 4], "not_found": False},
]
FORMATS = ["24-bit / 192 kHz", "24-bit / 96 kHz", "24-bit / 48 kHz", "16-bit / 48 kHz", "16-bit / 44.1 kHz"]


def active(index):
    return [{**s, "active": s["index"] == index} for s in SPEAKERS]


def now(**over):
    base = {"phase": "none", "state": None, "title": None, "quality": None,
            "container": None, "sent": None, "path": None, "stream": None, "logo": None, "track": None, "volume": None,
            "muted": False, "buffer": None, "fullness": None, "next": None, "pause_action": "pause", "can_cancel": False,
            "volume_locked": False, "starved": False, "reconnecting": False, "paused_because": None}
    base.update(over)
    return base


def state(**over):
    base = {"renderers": [], "formats": FORMATS, "search": "idle", "connecting_to": None, "now": now(),
            "playing_url": None, "picked_url": None, "down_urls": [], "removed": None, "checking": None, "stations_rev": 0, "host": "living-room-pi", "notice": None,
            "selected": None}
    base.update(over)
    return base


PLAYING_URL = "https://stream.munichvinylradio.de/listen/mvr/stream192k.flac"
PLAYING = now(phase="state", state="playing", title="Munich Vinyl Radio", quality="24-bit/192 kHz",
              container="Ogg FLAC", path={"kind": "bit-perfect", "detail": None}, stream=PLAYING_URL,
              logo="/logos/85f29a31ef02dd7b.jpg", volume=60, buffer=100, fullness=82,
              track={"headline": "Pink Floyd - Wish You Were Here", "details": "Wish You Were Here (1975)"})
STATES = {
    "none": state(),
    "pick": state(renderers=SPEAKERS),
    "playing": state(renderers=active(1), now=PLAYING, playing_url=PLAYING_URL),
    "paused_muted": state(
        renderers=active(0), playing_url=PLAYING_URL,
        now={**PLAYING, "state": "paused", "pause_action": "resume", "muted": True, "volume": 30, "fullness": 41,
             "path": {"kind": "converted", "detail": "rate and depth"}}),
    "loading": state(
        renderers=active(1), playing_url=PLAYING_URL,
        now={**PLAYING, "can_cancel": True,
             "next": {"name": "Radio Club 80 | Classics", "buffer": 45, "plays_in": 3}}),
    "error": state(renderers=active(1), now=PLAYING, playing_url=PLAYING_URL,
                   notice={"id": 1, "text": "The speaker did not answer: connection timed out", "error": True,
                           "echo": False}),
    "checking": state(renderers=active(1), now=PLAYING, playing_url=PLAYING_URL, checking=[12, 120]),
}

# ------------------------------------------------------------------------------------------------------ the scenes
# Selectors are written with the OLD names; `--names new` translates them.
DESKTOP, TABLET, PHONE = (1440, 900), (900, 1000), (390, 844)
SCENES = []


def scene(name, size, state_key, theme="dark", layout="list", actions=(), storage=None):
    SCENES.append({"name": name, "size": size, "state": state_key, "theme": theme, "layout": layout,
                   "actions": list(actions), "storage": storage or {}})


for key in ("none", "pick", "playing", "paused_muted", "loading", "error", "checking"):
    scene(f"desktop_dark_list_{key}", DESKTOP, key)
for key in ("none", "playing", "loading"):
    scene(f"desktop_dark_grid_{key}", DESKTOP, key, layout="grid")
scene("desktop_light_list_playing", DESKTOP, "playing", theme="light")
scene("desktop_light_grid_playing", DESKTOP, "playing", theme="light", layout="grid")
scene("desktop_light_list_loading", DESKTOP, "loading", theme="light")
scene("tablet_dark_list_playing", TABLET, "playing")
scene("tablet_dark_grid_playing", TABLET, "playing", layout="grid")
scene("phone_dark_list_playing", PHONE, "playing")
scene("phone_dark_grid_playing", PHONE, "playing", layout="grid")
scene("phone_dark_grid_loading", PHONE, "loading", layout="grid")
scene("phone_light_list_playing", PHONE, "playing", theme="light")
scene("phone_dark_list_side_open", PHONE, "pick", actions=[("js", "openSide()")])
scene("desktop_dark_list_filter_sheet", DESKTOP, "playing", actions=[("js", "openSheet()")])
scene("desktop_light_list_filter_sheet", DESKTOP, "playing", theme="light", actions=[("js", "openSheet()")])
scene("desktop_dark_list_filter_sheet_with_types", DESKTOP, "playing",
      storage={"types": '["Jazz","Classical"]', "sort": '{"column":"bitrate","dir":"desc"}'},
      actions=[("js", "openSheet()")])
scene("desktop_dark_list_settings_sheet", DESKTOP, "playing", actions=[("js", "openSettings(1)")])
scene("desktop_light_list_settings_sheet_direct", DESKTOP, "playing", theme="light", actions=[("js", "openSettings(0)")])
scene("phone_dark_list_filter_sheet", PHONE, "playing", actions=[("js", "openSheet()")])
scene("desktop_dark_list_search_typed", DESKTOP, "playing", actions=[("type", "#filter", "radio club")])
scene("desktop_dark_list_search_nothing", DESKTOP, "playing", actions=[("type", "#filter", "zzzzzz")])
scene("desktop_dark_list_scrolled_header_stuck", DESKTOP, "playing", actions=[("scroll", ".main", 900)])
scene("desktop_dark_grid_hover_card", DESKTOP, "playing", layout="grid", actions=[("hover", ".card")])
scene("desktop_dark_list_hover_row", DESKTOP, "playing", actions=[("hover", ".card")])
scene("desktop_dark_list_sorted_by_name", DESKTOP, "playing", storage={"sort": '{"column":"name","dir":"asc"}'})

# ------------------------------------------------------------------------------------------------------ names
_MAP = None


def translate(selector, names):
    """A selector written with the old names, in the names the page has: `old` (as it is) or `new` (after the renaming)."""
    global _MAP
    if names == "old":
        return selector
    if _MAP is None:
        data = json.loads((HERE / "rename_map.json").read_text())["entries"]
        _MAP = {(e["kind"], e["old"]): e["new"] for e in data}

    def one(match):
        prefix, name = match.group(1), match.group(2)
        kind = "class" if prefix == "." else "id"
        new = _MAP.get((kind, prefix + name))
        if new is None and prefix == "#":
            new = _MAP.get(("icon", prefix + name))
        if new is None or " OR " in new:
            raise SystemExit(f"selector {selector!r}: no single new name for {prefix}{name} in rename_map.json")
        return new

    return re.sub(r"([.#])([A-Za-z][\w-]*)", one, selector)


# ------------------------------------------------------------------------------------------------------ chrome
class Page:
    """One tab of headless Chrome, driven over the debugging protocol."""

    def __init__(self, port):
        for _ in range(100):
            try:
                tabs = json.load(urllib.request.urlopen(f"http://127.0.0.1:{port}/json/list"))
                tab = next(t for t in tabs if t["type"] == "page")
                break
            except Exception:
                time.sleep(0.1)
        else:
            raise SystemExit("Chrome did not start")
        self.ws = connect(tab["webSocketDebuggerUrl"], max_size=None, open_timeout=20)
        self.id = 0
        self.events = []
        self.send("Page.enable")
        self.send("Runtime.enable")

    def send(self, method, **params):
        self.id += 1
        mine = self.id
        self.ws.send(json.dumps({"id": mine, "method": method, "params": params}))
        while True:
            message = json.loads(self.ws.recv(timeout=60))
            if message.get("id") == mine:
                if "error" in message:
                    raise RuntimeError(f"{method}: {message['error']}")
                return message.get("result", {})
            if "method" in message:
                self.events.append(message["method"])

    def js(self, expression, wait=False):
        result = self.send("Runtime.evaluate", expression=expression, returnByValue=True, awaitPromise=wait)
        if "exceptionDetails" in result:
            raise RuntimeError(f"page script failed: {result['exceptionDetails'].get('text')} in {expression[:80]}"
                               f" ({result['exceptionDetails'].get('exception', {}).get('description', '')[:200]})")
        return result["result"].get("value")

    def wait_event(self, name, seconds=30):
        end = time.time() + seconds
        while time.time() < end:
            if name in self.events:
                return True
            try:
                message = json.loads(self.ws.recv(timeout=1))
            except TimeoutError:
                continue
            if "method" in message:
                self.events.append(message["method"])
        return False


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


FREEZE = ("*,*::before,*::after{animation:none!important;transition:none!important;scroll-behavior:auto!important;"
          "caret-color:transparent!important}")


def injection(scene_, view):
    storage = {"theme": scene_["theme"], "layout": scene_["layout"], **scene_["storage"]}
    return f"""(() => {{
  try {{ localStorage.clear(); for (const [k, v] of Object.entries({json.dumps(storage)})) localStorage.setItem(k, v); }} catch (e) {{}}
  window.EventSource = class {{ constructor() {{ setTimeout(() => this.onmessage && this.onmessage({{ data: {json.dumps(json.dumps(view))} }}), 0); }} close() {{}} }};
  const realFetch = window.fetch.bind(window);
  window.fetch = (url, options) => (options && options.method === "POST") ? Promise.resolve(new Response(null, {{ status: 204 }})) : realFetch(url, options);
  document.addEventListener("DOMContentLoaded", () => {{ const s = document.createElement("style"); s.textContent = {json.dumps(FREEZE)}; document.documentElement.appendChild(s); }});
}})();"""


def settled(page, names):
    """Waits until the page has drawn all it will: every station, every logo, the fonts, and nothing moves for a while."""
    grid, count = translate("#grid", names), translate("#count", names)
    check = f"""(() => {{
      const g = document.querySelector({json.dumps(grid)}), c = document.querySelector({json.dumps(count)});
      if (!g || !c || document.readyState !== "complete" || document.fonts.status !== "loaded") return "wait";
      const n = parseInt(c.textContent) || 0;
      if (g.children.length !== n) return "wait";
      // pictures that wait below the fold (lazy) are not waited for: only those that are in view
      for (const i of document.images) {{
        const r = i.getBoundingClientRect();
        if (!i.complete && r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth) return "wait";
      }}
      return JSON.stringify([n, document.body.scrollHeight, g.getBoundingClientRect().height]);
    }})()"""
    last, stable = None, 0
    end = time.time() + 30
    while time.time() < end:
        value = page.js(check)
        if value != "wait" and value == last:
            stable += 1
            if stable >= 4:
                return
        else:
            stable = 0
        last = value
        time.sleep(0.15)
    raise SystemExit(f"the page did not settle: last={last!r} state={page.js(f'[document.readyState, document.fonts.status, document.querySelectorAll({json.dumps(grid + " > *")}).length, document.querySelector({json.dumps(count)}).textContent, [...document.images].filter(i=>!i.complete).length]')}")


# Every element's computed style (and that of its ::before and ::after), by its place in the page, so that a change that
# the pictures cannot show (a value that is the same size, a rule that wins by another order) is found as well.
STYLES_JS = """(() => {
  const out = {};
  const dump = (cs) => { const names = []; for (let i = 0; i < cs.length; i++) names.push(cs[i]); names.sort(); return names.map((n) => n + ":" + cs.getPropertyValue(n)).join(";"); };
  const walk = (el, path) => {
    if (["SCRIPT", "STYLE", "LINK", "META", "TITLE", "HEAD"].includes(el.tagName)) return;
    out[path] = dump(getComputedStyle(el));
    for (const pseudo of ["::before", "::after"]) {
      const cs = getComputedStyle(el, pseudo);
      if (cs.content && cs.content !== "none" && cs.content !== "normal") out[path + pseudo] = dump(cs);
    }
    let i = 0;
    for (const child of el.children) walk(child, path + ">" + child.tagName.toLowerCase() + i++);
  };
  walk(document.body, "body");
  return out;
})()"""


def take(page, scene_, base, names):
    width, height = scene_["size"]
    page.send("Emulation.setDeviceMetricsOverride", width=width, height=height, deviceScaleFactor=1, mobile=False)
    identifier = page.send("Page.addScriptToEvaluateOnNewDocument", source=injection(scene_, STATES[scene_["state"]]))
    page.events.clear()
    page.send("Page.navigate", url="about:blank")
    page.wait_event("Page.loadEventFired", 10)
    page.events.clear()
    page.send("Page.navigate", url=base + "/")
    if not page.wait_event("Page.loadEventFired", 30):
        raise SystemExit("the page did not load")
    settled(page, names)
    for action in scene_["actions"]:
        kind = action[0]
        if kind == "js":
            page.js(action[1])
        elif kind == "type":
            selector = translate(action[1], names)
            page.js(f"(() => {{ const e = document.querySelector({json.dumps(selector)}); e.value = {json.dumps(action[2])};"
                    f" e.dispatchEvent(new Event('input', {{ bubbles: true }})); }})()")
            time.sleep(0.5)
            settled(page, names)
        elif kind == "scroll":
            selector = translate(action[1], names)
            page.js(f"document.querySelector({json.dumps(selector)}).scrollTop = {action[2]}")
            time.sleep(0.3)
            settled(page, names)
        elif kind == "hover":
            selector = translate(action[1], names)
            box = page.js(f"(() => {{ const r = document.querySelector({json.dumps(selector)}).getBoundingClientRect();"
                          f" return [r.x + r.width / 2, r.y + r.height / 2]; }})()")
            page.send("Input.dispatchMouseEvent", type="mouseMoved", x=box[0], y=box[1])
            time.sleep(0.3)
    # a picture is decoded and resampled after it has loaded: wait for that too, or the edges of a logo differ by a pixel
    page.js("""Promise.all([...document.images].filter(i => { const r = i.getBoundingClientRect();
      return r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth; }).map(i => i.decode().catch(() => {})))""",
            wait=True)
    page.js("new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))", wait=True)
    time.sleep(0.4)
    shot = page.send("Page.captureScreenshot", format="png")
    styles = page.js(STYLES_JS)
    page.send("Page.removeScriptToEvaluateOnNewDocument", identifier=identifier["identifier"])
    return base64.b64decode(shot["data"]), styles


# ------------------------------------------------------------------------------------------------------ capture
def pixel_hash(png_bytes, path=None):
    image = Image.open(path or __import__("io").BytesIO(png_bytes)).convert("RGBA")
    return hashlib.sha256(image.tobytes()).hexdigest(), image.size


def capture(out, names, only, build):
    out = pathlib.Path(out)
    out.mkdir(parents=True, exist_ok=True)
    for old in list(out.glob("*.png")) + list(out.glob("*.styles.json.gz")):
        old.unlink()
    if build:
        print("building streamer-web (the page is compiled into it) ...", flush=True)
        subprocess.run(["cargo", "build", "-q", "-p", "cacofone-streamer-web", "--bin", "streamer-web"], cwd=STREAMER,
                       check=True)
    binary = STREAMER / "target" / "debug" / "streamer-web"
    scratch = pathlib.Path(tempfile.mkdtemp(prefix="visual-"))
    server_port, chrome_port = free_port(), free_port()
    server = subprocess.Popen(
        [str(binary), "--playlist", "stations/cacofone-hifi-radio.m3u", "--logos", "stations/logos", "--listen",
         f"127.0.0.1:{server_port}", "--config", str(scratch / "config.toml")],
        cwd=STREAMER, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    chrome = subprocess.Popen(
        [CHROME, "--headless=new", f"--remote-debugging-port={chrome_port}", f"--user-data-dir={scratch / 'profile'}",
         "--force-device-scale-factor=1", "--force-color-profile=srgb", "--font-render-hinting=none", "--disable-lcd-text",
         "--disable-gpu", "--deterministic-mode", "--num-raster-threads=1", "--disable-gpu-rasterization", "--disable-zero-copy", "--disable-checker-imaging", "--disable-partial-raster", "--no-first-run", "--no-default-browser-check", "--disable-extensions",
         "--disable-background-networking", "--mute-audio", "--no-sandbox", "--window-size=1500,1100", "about:blank"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    manifest = {"names": names, "scenes": {}}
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
        # the stylesheet that the server builds, kept next to the pictures: a difference in them can be traced
        (out / "all.css.txt").write_bytes(urllib.request.urlopen(base + "/css/all.css").read())
        page = Page(chrome_port)
        manifest["chrome"] = json.load(urllib.request.urlopen(f"http://127.0.0.1:{chrome_port}/json/version"))["Browser"]
        wanted = [s for s in SCENES if not only or only in s["name"]]
        for number, scene_ in enumerate(wanted, 1):
            # noinspection PyTypeChecker
            png, styles = take(page, scene_, base, names)
            (out / f"{scene_['name']}.png").write_bytes(png)
            with gzip.GzipFile(out / f"{scene_['name']}.styles.json.gz", "wb", mtime=0) as f:
                f.write(json.dumps(pack_styles(styles), sort_keys=True).encode())
            digest, size = pixel_hash(png)
            manifest["scenes"][scene_["name"]] = {"png_sha256": hashlib.sha256(png).hexdigest(), "pixels_sha256": digest,
                                                  "size": list(size)}
            print(f"  [{number}/{len(wanted)}] {scene_['name']}", flush=True)
    finally:
        chrome.terminate()
        server.terminate()
        for process in (chrome, server):
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
        shutil.rmtree(scratch, ignore_errors=True)
    (out / "manifest.json").write_text(json.dumps(manifest, indent=1) + "\n")
    print(f"{len(manifest['scenes'])} pictures in {out}")


# ------------------------------------------------------------------------------------------------------ compare
def compare(dir_a, dir_b):
    a, b = pathlib.Path(dir_a), pathlib.Path(dir_b)
    names_a = {p.name for p in a.glob("*.png")}
    names_b = {p.name for p in b.glob("*.png")}
    diff_dir = b / "_diff"
    shutil.rmtree(diff_dir, ignore_errors=True)
    identical, differing, bad = 0, [], []
    for name in sorted(names_a | names_b):
        if name not in names_a or name not in names_b:
            bad.append(f"{name}: only in {'A' if name in names_a else 'B'}")
            continue
        bytes_a, bytes_b = (a / name).read_bytes(), (b / name).read_bytes()
        if bytes_a == bytes_b:
            identical += 1
            continue
        image_a, image_b = Image.open(a / name).convert("RGBA"), Image.open(b / name).convert("RGBA")
        if image_a.size != image_b.size:
            differing.append((name, f"size {image_a.size} vs {image_b.size}"))
            continue
        pa, pb = np.asarray(image_a), np.asarray(image_b)
        changed = np.any(pa != pb, axis=2)
        count = int(changed.sum())
        if count == 0:
            differing.append((name, "same pixels, different PNG bytes (the encoder, not the page)"))
            continue
        ys, xs = np.where(changed)
        differing.append((name, f"{count} pixels differ, in x {xs.min()}-{xs.max()}, y {ys.min()}-{ys.max()}"))
        diff_dir.mkdir(exist_ok=True)
        shade = (pb * 0.35 + 255 * 0.65).astype(np.uint8)
        shade[changed] = (255, 0, 0, 255)
        Image.fromarray(shade).save(diff_dir / name)
    total = len(names_a | names_b)
    styles_ok = compare_styles(a, b, sorted(names_a & names_b))
    for line in bad:
        print("MISSING  ", line)
    for name, why in differing:
        print("DIFFERENT", name, "-", why)
    print(f"{identical}/{total} pictures bit-identical" + (f"; differences drawn in {diff_dir}" if differing else ""))
    return not bad and not differing and styles_ok


def pack_styles(styles):
    """Most elements share their computed style with many others: each distinct style is kept once."""
    unique = sorted(set(styles.values()))
    index = {text: i for i, text in enumerate(unique)}
    return {"unique": unique, "elements": {path: index[text] for path, text in styles.items()}}


def unpack_styles(packed):
    return {path: packed["unique"][i] for path, i in packed["elements"].items()}


def compare_styles(a, b, pictures):
    """The computed styles of every element, scene by scene; only where both folders have them."""
    same, different = 0, 0
    for picture in pictures:
        name = picture[:-4] + ".styles.json.gz"
        if not (a / name).exists() or not (b / name).exists():
            continue
        sa = unpack_styles(json.loads(gzip.open(a / name).read()))
        sb = unpack_styles(json.loads(gzip.open(b / name).read()))
        if sa == sb:
            same += 1
            continue
        different += 1
        shown = 0
        for path in sorted(set(sa) | set(sb)):
            if sa.get(path) == sb.get(path):
                continue
            if shown < 3:
                da = dict(x.split(":", 1) for x in sa.get(path, "").split(";") if ":" in x)
                db = dict(x.split(":", 1) for x in sb.get(path, "").split(";") if ":" in x)
                what = [f"{k}: {da.get(k)} -> {db.get(k)}" for k in sorted(set(da) | set(db)) if da.get(k) != db.get(k)][:4]
                print(f"STYLES   {picture[:-4]} {path}: {'; '.join(what) if what else 'element missing on one side'}")
            shown += 1
        print(f"STYLES   {picture[:-4]}: {shown} elements differ")
    if same or different:
        print(f"{same}/{same + different} scenes have identical computed styles for every element")
    return different == 0


def selftest(build, only=None):
    one = pathlib.Path(tempfile.mkdtemp(prefix="visual-one-"))
    two = pathlib.Path(tempfile.mkdtemp(prefix="visual-two-"))
    try:
        capture(one, "new", only, build)
        capture(two, "new", only, False)
        ok = compare(one, two)
    finally:
        if ok_keep := (not locals().get("ok", True)):
            print("kept for a look:", one, two)
        else:
            shutil.rmtree(one, ignore_errors=True)
            shutil.rmtree(two, ignore_errors=True)
    print("selftest:", "STABLE (two runs of the same code are bit-identical)" if ok else "NOT STABLE")
    return ok


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    c = sub.add_parser("capture")
    c.add_argument("dir")
    c.add_argument("--names", choices=["old", "new"], default="new", help="the names the page has: new (now the default, the renaming is made) or old")
    c.add_argument("--only")
    c.add_argument("--no-build", action="store_true")
    k = sub.add_parser("compare")
    k.add_argument("a")
    k.add_argument("b")
    t = sub.add_parser("selftest")
    t.add_argument("--no-build", action="store_true")
    t.add_argument("--only")
    args = parser.parse_args()
    if args.command == "capture":
        capture(args.dir, args.names, args.only, not args.no_build)
    elif args.command == "compare":
        sys.exit(0 if compare(args.a, args.b) else 1)
    else:
        sys.exit(0 if selftest(not args.no_build, args.only) else 1)


if __name__ == "__main__":
    main()
