#!/usr/bin/env python3
"""Writes every Meadow Sculpt app icon file from the vector artwork in icon-set/app_icon.py.

The icon: a brushed silver M with a gold leaf, standing over a sculpted meadow with a winding path, purple and yellow
flowers and a teal-to-violet sky. It is redrawn as vectors from DART Meadow's own icon sheet (Dec 30, 2026). Run:

    python3 packaging/meadow/make-icon.py                 # every file below
    python3 packaging/meadow/make-icon.py --preview out.png
    python3 packaging/meadow/make-icon.py --store DIR     # Google Play's 512 px icon and 1024x500 banner, into DIR

  packaging/meadow/meadow-sculpt-{16..1024}.png, meadow-sculpt.ico   desktop window / Windows icon
  packaging/meadow/meadow-sculpt-app-icon.svg                        the whole icon as a vector
  packaging/meadow/meadow-sculpt-wordmark.png                        the icon beside "Meadow Sculpt"
  packaging/meadow/meadow-sculpt-icon.svg                            the M and leaf alone, in white
  crates/oxy-app/assets/meadow-sculpt-128.png                        in-app logo (title bar, about, menus)
  android/app/src/main/res/mipmap-*/ic_launcher{,_round}.png         launcher icons before Android 8
  android/app/src/main/res/mipmap-*/ic_launcher_{background,foreground,monochrome}.png   adaptive layers
  android/app/src/main/res/drawable-xxxhdpi/splash_icon.webp         launch splash icon (288 dp)

Adaptive layers are 108 dp with the visible 72 dp in the middle: the meadow fills the whole layer, and the M and leaf
stay inside the 66 dp safe circle. Needs numpy, Pillow and librsvg (see icon-set/svgkit.py). Afterwards run
`npm run icon` in relay/ so the connector serves the same icon.
"""
import multiprocessing
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "icon-set"))

import app_icon as art  # noqa: E402
from svgkit import Image, np, over, render, shrink, to_image  # noqa: E402
from PIL import ImageDraw, ImageFilter, ImageFont  # noqa: E402

ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))
RES = os.path.join(ROOT, "android", "app", "src", "main", "res")
ASSETS = os.path.join(ROOT, "crates", "oxy-app", "assets")
FONT = os.path.join(ASSETS, "fonts", "Inter-SemiBold.ttf")


def save_png(img, path):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    img.save(path, optimize=True)


def crisp(arr, size):
    """Down to `size`, sharpened a touch where the icon is tiny."""
    img = to_image(shrink(arr, size))
    return img.filter(ImageFilter.UnsharpMask(radius=0.8, percent=70, threshold=0)) if size <= 72 else img


def lettering(text, px, width, height, x, y, anchor="ls", shadow=True):
    """Text in the sheet's near-white, graded a little cooler toward the baseline."""
    k = 2
    font = ImageFont.truetype(FONT, px * k)
    mask = Image.new("L", (width * k, height * k), 0)
    ImageDraw.Draw(mask).text((x * k, y * k), text, font=font, fill=255, anchor=anchor)
    mask = mask.resize((width, height), Image.Resampling.LANCZOS)
    ys = np.clip((np.arange(height, dtype=np.float32) - (y - px * 0.75)) / (px * 0.8), 0, 1)[:, None, None]
    col = np.array([1.0, 1.0, 1.0]) * (1 - ys) + np.array([0.79, 0.83, 0.90]) * ys
    a = np.asarray(mask, np.float32)[..., None] / 255
    out = np.concatenate([np.broadcast_to(col, (height, width, 3)).astype(np.float32), a], -1)
    if shadow:
        soft = np.asarray(mask.filter(ImageFilter.GaussianBlur(px * 0.05)), np.float32)[..., None] / 255
        soft = np.roll(soft, max(1, int(px * 0.04)), 0) * 0.6
        dark = np.broadcast_to(np.array([0.01, 0.05, 0.1], np.float32), (height, width, 3))
        out = over(out, np.concatenate([dark, soft], -1))
    return out


def wordmark(height=520):
    icon = render(art.icon("square").text(), height)
    width = int(height * 2.75)
    out = np.zeros((height, width, 4), np.float32)
    out[:, :height] = icon
    px = int(height * 0.36)
    for i, word in enumerate(("Meadow", "Sculpt")):
        out = over(out, lettering(word, px, width, height, int(height * 1.13), int(height * (0.46 + 0.38 * i))))
    img = to_image(out)
    return img.crop((0, 0, img.getbbox()[2] + 4, height))


def store(folder):
    os.makedirs(folder, exist_ok=True)
    # Google Play rounds the corners itself, so its icon is the full square.
    full = render(art.icon("full", big=1.06).text(), 1024)
    to_image(shrink(full, 512)).convert("RGB").save(os.path.join(folder, "icon-512.png"), optimize=True)
    w, h = 1024, 500
    wide = to_image(render(art.banner().text(), w * 2, h * 2)).resize((w, h), Image.Resampling.LANCZOS)
    wide = np.asarray(wide, np.float32) / 255
    wide = over(lettering("Meadow Sculpt", 116, w, h, w // 2, 168, "ms"), wide)
    to_image(wide).convert("RGB").save(os.path.join(folder, "feature-graphic-1024x500.png"), optimize=True)


def main():
    jobs = [(art.icon("square", 0.03).text(), 2048), (art.icon("square", 0.03, big=1.3).text(), 768),
            (art.icon("full", big=1.16).text(), 512), (art.icon("round", 0.03).text(), 768),
            (art.adaptive_background().text(), 1296), (art.adaptive_foreground().text(), 1296),
            (art.monochrome().text(), 1296)]
    with multiprocessing.Pool() as pool:
        square, tiny, logo, circle, back, front, lum = pool.starmap(render, jobs, chunksize=1)
    with open(os.path.join(HERE, "meadow-sculpt-icon.svg"), "w") as f:
        f.write(art.vector_mark().text() + "\n")
    with open(os.path.join(HERE, "meadow-sculpt-app-icon.svg"), "w") as f:
        f.write(art.icon("square", 0.03).text() + "\n")

    imgs = {s: crisp(tiny if s <= 48 else square, s) for s in (16, 24, 32, 48, 64, 128, 256, 512, 1024)}
    for s, img in imgs.items():
        save_png(img, os.path.join(HERE, f"meadow-sculpt-{s}.png"))
    ico = [16, 24, 32, 48, 64, 128, 256]
    imgs[256].save(os.path.join(HERE, "meadow-sculpt.ico"), sizes=[(s, s) for s in ico],
                   append_images=[imgs[s] for s in ico if s != 256])
    # The in-app logo fills its square (the app rounds the corners); its M is larger, since it is shown small.
    save_png(crisp(logo, 128), os.path.join(ASSETS, "meadow-sculpt-128.png"))
    save_png(wordmark(), os.path.join(HERE, "meadow-sculpt-wordmark.png"))

    lum = lum[..., :1]
    mono = np.concatenate([np.ones(lum.shape[:2] + (3,), np.float32), lum], -1)
    for d, k in {"mdpi": 1, "hdpi": 1.5, "xhdpi": 2, "xxhdpi": 3, "xxxhdpi": 4}.items():
        folder = os.path.join(RES, f"mipmap-{d}")
        save_png(crisp(square, round(48 * k)), os.path.join(folder, "ic_launcher.png"))
        save_png(crisp(circle, round(48 * k)), os.path.join(folder, "ic_launcher_round.png"))
        layer = round(108 * k)
        save_png(to_image(shrink(back, layer)).convert("RGB"), os.path.join(folder, "ic_launcher_background.png"))
        save_png(to_image(shrink(front, layer)), os.path.join(folder, "ic_launcher_foreground.png"))
        save_png(to_image(shrink(mono, layer)), os.path.join(folder, "ic_launcher_monochrome.png"))

    # Launch splash: 288 dp at xxxhdpi (1152 px), the M and leaf inside the 192 dp circle that Android 12+ keeps.
    splash = art.Svg((-520, -520, 2040, 2040))
    splash.add('<g transform="translate(500,500) scale(1.62) translate(-572,-418)">')
    art.mark(splash)
    splash.add("</g>")
    to_image(render(splash.text(), 1152)).save(os.path.join(RES, "drawable-xxxhdpi", "splash_icon.webp"), lossless=True, quality=100)
    print("icons written")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--preview":
        to_image(render(art.icon("square", 0.03).text(), 768)).save(sys.argv[2])
    elif len(sys.argv) == 3 and sys.argv[1] == "--store":
        store(sys.argv[2])
    else:
        main()
