#!/usr/bin/env python3
"""A catalog of the web page's parts, modules, decks and frames, drawn by the page's own CSS and scripts.

    python3 components.py [PORT]        then open http://127.0.0.1:PORT/   (default 18090)

Needs nothing but Python. It reads `crates/web/assets` on every request, so an edit shows after a reload, and it joins the
files the way build.rs does (the CSS: tokens, base, utils, parts, modules, decks, frame; the script: state, parts, modules,
decks, frame, start), so a new file is in the catalog without being listed here.

  /               the catalog (components.html): parts and modules built one by one, with the page's own functions
  /app?...        the real page (assets/index.html) fed a fixed, made-up state, for the decks and the frames:
                    state=none|pick|playing|paused|loading|error   what the player shows
                    layout=list|grid, theme=dark|light, open=side|filter|settings|speakers, outline=1 (frames and decks outlined)

Nothing is sent to a speaker: the page's requests are answered with an empty answer, and the state is made up here.
"""
import json
import os
import pathlib
import re
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

HERE = pathlib.Path(__file__).resolve().parent
ASSETS = HERE.parent / "assets"
FOLDERS = ["utils", "parts", "modules", "decks", "frame"]
JS_FOLDERS = ["parts", "modules", "decks", "frame"]


def joined(kind, first, folders, last):
    files = [ASSETS / kind / name for name in first]
    for folder in folders:
        files += sorted((ASSETS / kind / folder).glob(f"*.{kind}"))
    files += [ASSETS / kind / name for name in last]
    return files


def css():
    return "\n".join(p.read_text() for p in joined("css", ["tokens.css", "base.css"], FOLDERS, []))


def js(with_start):
    return "\n".join(p.read_text() for p in joined("js", ["state.js"], JS_FOLDERS, ["start.js"] if with_start else []))


# ------------------------------------------------------------------------------------------------ the made-up state
SPEAKERS = [
    {"index": 0, "name": "Kitchen Speaker", "model": "Example Mini Receiver", "address": "192.0.2.10", "active": False,
     "playback": "direct", "quality": None, "learned": None, "offered": [0, 1, 2, 3, 4]},
    {"index": 1, "name": "Living Room", "model": "Example Stereo Receiver", "address": "192.0.2.11", "active": False,
     "playback": "relay", "quality": 2, "learned": "24-bit / 48 kHz", "offered": [0, 1, 2, 3, 4]},
    {"index": 2, "name": "Garage", "model": "Example Portable", "address": "192.0.2.12", "active": False,
     "playback": "relay", "quality": None, "learned": None, "offered": [2, 3, 4], "not_found": True},
]
FORMATS = ["24-bit / 192 kHz", "24-bit / 96 kHz", "24-bit / 48 kHz", "16-bit / 48 kHz", "16-bit / 44.1 kHz"]
URL = "https://example.org/listen/vinyl.flac"


def now(**over):
    base = {"phase": "none", "state": None, "title": None, "quality": None, "container": None, "sent": None, "path": None,
            "stream": None, "logo": None, "track": None, "volume": None, "muted": False, "buffer": None, "fullness": None,
            "next": None, "pause_action": "pause", "can_cancel": False}
    return {**base, **over}


PLAYING = now(phase="state", state="playing", title="Munich Vinyl Radio", quality="24-bit/192 kHz", container="Ogg FLAC",
              path={"kind": "bit-perfect", "detail": None}, stream=URL, volume=60, buffer=100, fullness=82,
              sent={"same": True}, track={"headline": "Pink Floyd - Wish You Were Here", "details": "Wish You Were Here (1975)"})


def state(key):
    def with_active(index):
        return [{**s, "active": s["index"] == index} for s in SPEAKERS]

    base = {"renderers": [], "formats": FORMATS, "search": "idle", "connecting_to": None, "now": now(), "playing_url": None,
            "picked_url": None, "down_urls": [], "checking": None, "stations_rev": 0, "host": "living-room-pi", "notice": None,
            "selected": None, "removed": None}
    if key == "pick":
        base["renderers"] = SPEAKERS
    elif key == "playing":
        base.update(renderers=with_active(1), now=PLAYING, playing_url=URL)
    elif key == "paused":
        base.update(renderers=with_active(0), playing_url=URL, now={**PLAYING, "state": "paused", "pause_action": "resume", "muted": True,
                    "volume": 30, "fullness": 41, "path": {"kind": "converted", "detail": "rate and depth"}, "sent": {"same": False, "resolution": "16-bit / 44.1 kHz"}})
    elif key == "loading":
        base.update(renderers=with_active(1), playing_url=URL,
                    now={**PLAYING, "next": {"name": "Radio Club 80 | Classics", "buffer": 45, "plays_in": 3}})
    elif key == "error":
        base.update(renderers=with_active(1), now=PLAYING, playing_url=URL,
                    notice={"id": 1, "text": "The speaker did not answer: connection timed out", "error": True, "echo": False})
    return base


NAMES = ["Munich Vinyl Radio", "Radio Club 80 | Classics", "Jazz Cellar", "Deep Space One", "Alpine Folk", "Night Train FM",
         "Baroque Hour", "Harbour Blues", "Retro Wave 84", "Piano Room", "Sunday Classics", "Lo-Fi Kitchen"]
FORMATS_OF = [("24-bit/192 kHz", "Ogg FLAC", 5580, True), ("16-bit/44.1 kHz", "MP3", 320, False), ("24-bit/96 kHz", "FLAC", 2800, True),
              ("16-bit/48 kHz", "AAC", 256, False)]


def stations():
    rows = []
    for i, name in enumerate(NAMES):
        fmt, box, kbps, hi = FORMATS_OF[i % len(FORMATS_OF)]
        rows.append({"index": i, "name": name, "url": f"https://example.org/{i}", "logo": None, "format": fmt, "rate": f"~{kbps} kbps",
                     "container": box, "songs": "yes" if i % 3 == 0 else "no", "kbps": kbps, "hi_res": hi, "tags": ["Jazz"] if i % 4 == 2 else ["Rock"]})
    return rows


# ------------------------------------------------------------------------------------------------ what the page is given
OUTLINE = """
.frame_shell { outline: 3px solid #4da3ff; outline-offset: -3px; }
.frame_main { outline: 3px solid #35d19a; outline-offset: -6px; }
.frame_glow { outline: 3px solid #b784ff; outline-offset: -9px; }
.deck_side { outline: 3px solid #ff9b3d; outline-offset: -3px; }
.deck_head { outline: 3px solid #ffd93d; outline-offset: -3px; }
.deck_library { outline: 3px solid #ff6fb1; outline-offset: -3px; }
.deck_player { outline: 3px solid #ff5a5a; outline-offset: -3px; }
#deck_filter_sheet, #deck_settings_sheet { outline: 3px solid #3de0e0; outline-offset: -3px; }
"""

OPEN = {"side": "openSide()", "filter": "openSheet()", "settings": "openSettings(1)", "speakers": "toggleSpeakers()"}


def app_page(query):
    q = {k: v[0] for k, v in parse_qs(query).items()}
    html = (ASSETS / "index.html").read_text()
    head = (f'<script>localStorage.setItem("layout",{json.dumps(q.get("layout", "list"))});'
            f'localStorage.setItem("theme",{json.dumps(q.get("theme", "dark"))});localStorage.removeItem("sort");localStorage.removeItem("types");</script>')
    if q.get("probe"):
        # records, frame by frame, where the landmarks of the page are, and when --sbw changes
        head += ("<script>window.__log=[];const L=['.deck_side','.module_topbar','.deck_head','.module_hero','.deck_head__tools','#deck_library__pick','.module_stations_heading','#deck_library__list_head','#deck_library__grid','.module_station_card','.deck_player','#deck_player__pause','#deck_player__title'];"
                 "let n=0;(function f(){const row=[Math.round(performance.now()),n++];for(const s of L){const e=document.querySelector(s);const r=e&&e.getBoundingClientRect();"
                 "row.push(!r?null:(getComputedStyle(e).visibility==='hidden'||r.height===0&&r.width===0)?'-':[Math.round(r.x),Math.round(r.y),Math.round(r.width),Math.round(r.height)].join(','))}"
                 "__log.push(row);if(n<150)requestAnimationFrame(f)})();window.__L=L;</script>")
    if q.get("outline"):
        head += f"<style>{OUTLINE}</style>"
    tail = ""
    if q.get("open") in OPEN:
        # after the first state has been drawn
        tail = f'<script>const wait = setInterval(() => {{ if (typeof view !== "undefined" && view) {{ clearInterval(wait); setTimeout(() => {OPEN[q["open"]]}, 200); }} }}, 100);</script>'
    html = html.replace("{{ first|tojson }}", json.dumps({"state": state(q.get("state", "none")), "featured": stations()[0]})).replace("<script>{{ script }}</script>", '<script src="/js/all.js"></script>')
    return html.replace("</head>", head + "</head>").replace("</body>", tail + "</body>")


def catalog_page():
    html = (HERE / "components.html").read_text()
    sprite = re.search(r'<svg width="0" height="0".*?</svg>', (ASSETS / "index.html").read_text(), re.S).group(0)
    return html.replace("<!--SPRITE-->", sprite)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send_bytes(self, body, kind, code=200):
        body = body.encode() if isinstance(body, str) else body
        self.send_response(code)
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(body)))
        self.send_header("cache-control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        self.send_bytes("{}", "application/json")

    def do_GET(self):
        url = urlparse(self.path)
        path = url.path
        if path in ("/", "/index.html"):
            return self.send_bytes(catalog_page(), "text/html; charset=utf-8")
        if path == "/app":
            return self.send_bytes(app_page(url.query), "text/html; charset=utf-8")
        if path == "/css/all.css":
            return self.send_bytes(css(), "text/css")
        if path == "/js/all.js":
            # SLOW=seconds: a script that arrives late, to see what the page looks like until then
            time.sleep(float(os.environ.get("SLOW", "0")))
            return self.send_bytes(js(True), "text/javascript")
        if path == "/js/lib.js":
            return self.send_bytes(js(False), "text/javascript")
        if path == "/api/stations":
            return self.send_bytes(json.dumps(stations()), "application/json")
        if path == "/api/types":
            return self.send_bytes(json.dumps([{"name": "Rock", "count": 8}, {"name": "Jazz", "count": 3}, {"name": "Classical", "count": 1}]), "application/json")
        if path == "/api/featured":
            return self.send_bytes(json.dumps(stations()[0]), "application/json")
        if path == "/api/events":
            return self.events()
        file = (ASSETS / path.lstrip("/")).resolve()
        if ASSETS in file.parents and file.is_file():
            kinds = {".svg": "image/svg+xml", ".png": "image/png", ".woff2": "font/woff2", ".ico": "image/x-icon", ".webmanifest": "application/json"}
            return self.send_bytes(file.read_bytes(), kinds.get(file.suffix, "text/plain"))
        self.send_bytes("not found", "text/plain", 404)

    def events(self):
        # the page that asks says which state it wants, in its own address
        referrer = parse_qs(urlparse(self.headers.get("referer", "")).query)
        key = referrer.get("state", ["playing"])[0]
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("cache-control", "no-store")
        self.end_headers()
        # one state, and then the connection is closed: the catalog has many frames, and a browser keeps six connections
        # to one address, so frames that hold theirs open starve the others. The long retry keeps the page from asking again.
        self.wfile.write(f"retry: 3600000\ndata: {json.dumps(state(key))}\n\n".encode())


class Server(ThreadingHTTPServer):
    def handle_error(self, request, client_address):
        # the browser drops a page it has already left (the catalog reloads its frames): nothing to report
        if not isinstance(sys.exc_info()[1], (BrokenPipeError, ConnectionResetError)):
            super().handle_error(request, client_address)


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 18090
    print(f"catalog on http://127.0.0.1:{port}/")
    Server(("127.0.0.1", port), Handler).serve_forever()
