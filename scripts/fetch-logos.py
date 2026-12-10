#!/usr/bin/env python3
"""Fetch the station logos of a playlist once, as 600x600 JPEGs, so the web page never loads a
logo from another site. A 160 px copy for the page goes in <LOGO_DIR>/small.

Usage: fetch-logos.py [PLAYLIST] [LOGO_DIR] [--size N] [--force]
Defaults: stations/cacofone-hifi-radio.m3u and stations/logos (what streamer-web reads).

A logo is kept as <hash>.jpg, the 64-bit FNV-1a hash of its address in the playlist (the same
name streamer-web works out). Stations without a logo, or whose logo cannot be fetched, are left
out: the page shows its placeholder for them. Needs Pillow (pip install pillow).
"""
import argparse
import io
import re
import sys
import urllib.request
from pathlib import Path

from PIL import Image, ImageOps


def logo_file(url: str) -> str:
    h = 0xCBF29CE484222325
    for b in url.encode():
        h = ((h ^ b) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return f"{h:016x}.jpg"


def logos(playlist: Path):
    seen = []
    for line in playlist.read_text(encoding="utf-8").splitlines():
        if line.startswith("#EXTINF"):
            m = re.search(r'tvg-logo="([^"]+)"', line)
            if m and m.group(1).strip() not in seen:
                seen.append(m.group(1).strip())
    return seen


def square(data: bytes, size: int) -> bytes:
    image = Image.open(io.BytesIO(data))
    image = ImageOps.exif_transpose(image)
    if image.mode in ("RGBA", "LA", "P"):
        image = image.convert("RGBA")
        flat = Image.new("RGB", image.size, (255, 255, 255))
        flat.paste(image, mask=image.getchannel("A"))
        image = flat
    else:
        image = image.convert("RGB")
    # the cards show a square: crop the middle, then scale to the size
    image = ImageOps.fit(image, (size, size), Image.LANCZOS)
    out = io.BytesIO()
    image.save(out, "JPEG", quality=88, optimize=True)
    return out.getvalue()


def shrink(full: bytes, size: int) -> bytes:
    image = Image.open(io.BytesIO(full)).resize((size, size), Image.LANCZOS)
    out = io.BytesIO()
    image.save(out, "JPEG", quality=90, optimize=True)
    return out.getvalue()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("playlist", nargs="?", default="stations/cacofone-hifi-radio.m3u")
    ap.add_argument("logo_dir", nargs="?", default="stations/logos")
    ap.add_argument("--size", type=int, default=600)
    ap.add_argument("--small", type=int, default=160, help="size of the copy the web page loads")
    ap.add_argument("--force", action="store_true", help="fetch the ones that exist again")
    args = ap.parse_args()

    out = Path(args.logo_dir)
    out.mkdir(parents=True, exist_ok=True)
    (out / "small").mkdir(exist_ok=True)
    urls = logos(Path(args.playlist))
    done = failed = skipped = 0
    for url in urls:
        target = out / logo_file(url)
        small = out / "small" / target.name
        if target.exists() and not args.force:
            if not small.exists():  # a logo fetched before the small copies existed
                small.write_bytes(shrink(target.read_bytes(), args.small))
            skipped += 1
            continue
        try:
            request = urllib.request.Request(url, headers={"User-Agent": "cacofone-streamer-logo-fetch"})
            with urllib.request.urlopen(request, timeout=20) as response:
                data = response.read(10_000_000)
            full = square(data, args.size)
            target.write_bytes(full)
            small.write_bytes(shrink(full, args.small))
            done += 1
        except Exception as error:  # one bad logo must not stop the rest
            failed += 1
            print(f"failed: {url}: {error}", file=sys.stderr)
    print(f"{len(urls)} logos: {done} fetched, {skipped} already there, {failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
