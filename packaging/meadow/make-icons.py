#!/usr/bin/env python3
"""Writes the in-app icon set (tools, shapes, workspace, controls) from icon-set/icons.py.

    python3 packaging/meadow/make-icons.py              # crates/oxy-app/assets/icons/*.webp
    python3 packaging/meadow/make-icons.py --sheet out.png   # one picture of the whole set, for design review

Each icon is one 192 px lossless WebP with transparency; the app scales it to the exact pixels it needs
(crates/oxy-app/src/chrome_icons.rs). Needs numpy, Pillow and librsvg (see icon-set/svgkit.py).
"""
import multiprocessing
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "icon-set"))

import icons  # noqa: E402
from svgkit import Image, shrink, to_image  # noqa: E402

OUT = os.path.join(HERE, "..", "..", "crates", "oxy-app", "assets", "icons")
SIZE = 192
# On the design sheet, but nothing in the app does these: drawn for the sheet only.
SHEET_ONLY = {"flora", "layers", "erase"}


def make(job):
    kind, name = job
    return kind, name, shrink((icons.BRUSHES if kind == "brush" else icons.ICONS)[name](), SIZE)


def everything():
    jobs = [("icon", n) for n in icons.ICONS] + [("brush", n) for n in icons.BRUSHES]
    with multiprocessing.Pool() as pool:
        return pool.map(make, jobs, chunksize=1)


def sheet(path, cols=12, cell=128):
    from PIL import ImageDraw, ImageFont
    font = ImageFont.truetype(os.path.join(OUT, "..", "fonts", "Inter-Regular.ttf"), 13)
    art = everything()
    w, h = cell + 22, cell + 44
    img = Image.new("RGBA", (cols * w + 22, -(-len(art) // cols) * h + 22), (17, 24, 38, 255))
    d = ImageDraw.Draw(img)
    for i, (kind, name, a) in enumerate(art):
        x, y = 22 + i % cols * w, 22 + i // cols * h
        d.rounded_rectangle([x, y, x + cell, y + cell], 22, fill=(35, 47, 66, 255), outline=(62, 80, 105, 255), width=3)
        img.alpha_composite(to_image(shrink(a, cell - 28)), (x + 14, y + 14))
        d.text((x + cell / 2, y + cell + 6), name.replace("_", " ").capitalize(), font=font, fill=(214, 222, 232), anchor="ma")
    img.convert("RGB").save(path)


def write(job):
    kind, name, a = make(job)
    path = os.path.join(OUT, ("brush_" if kind == "brush" else "") + name + ".webp")
    a = a.copy()
    a[a[..., 3] < 1 / 255] = 0
    to_image(a).save(path, lossless=True, quality=100, method=6)
    return os.path.getsize(path)


def main():
    os.makedirs(OUT, exist_ok=True)
    jobs = [("icon", n) for n in icons.ICONS if n not in SHEET_ONLY] + [("brush", n) for n in icons.BRUSHES]
    with multiprocessing.Pool() as pool:
        total = sum(pool.imap_unordered(write, jobs, chunksize=1))
    print(f"{len(jobs)} icons, {total // 1024} KB")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--sheet":
        sheet(sys.argv[2])
    else:
        main()
