#!/usr/bin/env python3
"""Meadow Sculpt icon generator.

The icon: a matte multi-tone velvet cloth (navy, electric blue, teal, emerald, violet) draped over a sphere (a nod to the cloth simulation), the DART Meadow logo M
in polished chrome in front of it and an orange leaf growing from the M's right shoulder, on a dark matte
frosted-glass tile. It is rendered in 3D by packaging/meadow/render/ (three.js in headless Chrome):

  NODE_PATH=<dir with puppeteer-core and three> node packaging/meadow/render/render-icon.js

which writes three 2048 px masters to packaging/meadow/render/masters/:
  full.png  the whole icon, tile included, with the desktop margin
  fg.png    cloth, M and leaf on transparent (no tile)
  bg.png    the tile surface, full bleed

This script turns them into every raster the app uses:

  packaging/meadow/meadow-sculpt-{16..1024}.png, meadow-sculpt.ico   desktop window / Windows icon
  crates/oxy-app/assets/meadow-sculpt-64.png                         in-app title-bar logo
  android/app/src/main/res/mipmap-*/ic_launcher{,_round}.png         legacy launcher icons
  android/app/src/main/res/mipmap-*/ic_launcher_{background,foreground,monochrome}.png   adaptive layers
  android/app/src/main/res/drawable-xxxhdpi/splash_icon.webp         launch splash icon (288 dp)

and writes packaging/meadow/meadow-sculpt-icon.svg, the vector of the logo M used for the monochrome
(themed) launcher layer. Sizes up to 48 px are composed from the fg layer on a full-bleed tile with a larger
subject, so they stay legible. Needs Pillow and rsvg-convert. Run: python3 packaging/meadow/make-icon.py
"""
import io
import math
import os
import subprocess

from PIL import Image, ImageChops, ImageDraw, ImageFilter

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
MEADOW = os.path.join(ROOT, "packaging", "meadow")
MASTERS = os.path.join(MEADOW, "render", "masters")
RES = os.path.join(ROOT, "android", "app", "src", "main", "res")

# The M is a hand-traced vector of the M in the DART Meadow wordmark: a wide, forward-slanted (about 12 degrees)
# geometric M with straight stems and a centre V that reaches the baseline with a flat-cut point. The outline is
# drawn from measured proportions (no font outlines are used). Units: unslanted, 0 = cap top, 186 = baseline.
# render/icon-render.html extrudes the same outline for the chrome letter.
M_UNITS = [(30, 186), (30, 0), (78, 0), (129, 121), (180, 0), (228, 0), (228, 186), (189, 186), (189, 80),
           (144, 186), (114, 186), (69, 80), (69, 186)]
M_SLANT = 0.21


def m_path(width, cx=512, cy=512):
    pts = [(x + M_SLANT * (186 - y), y) for x, y in M_UNITS]
    xs = [p[0] for p in pts]
    k = width / (max(xs) - min(xs))
    ox = (max(xs) + min(xs)) / 2
    return "M" + " L".join(f"{cx + (x - ox) * k:.1f} {cy + (y - 93) * k:.1f}" for x, y in pts) + " Z"


def m_svg(width=600, fill="#FFFFFF"):
    return ('<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">'
            f'<path d="{m_path(width)}" fill="{fill}"/></svg>')


def raster_svg(svgtext, size):
    out = subprocess.run(["rsvg-convert", "-w", str(size), "-h", str(size)], input=svgtext.encode(),
                         capture_output=True, check=True).stdout
    return Image.open(io.BytesIO(out)).convert("RGBA")


def load(name):
    return Image.open(os.path.join(MASTERS, f"{name}.png")).convert("RGBA")


def with_shadow(fg, blur=0.018, dx=0.010, dy=0.022, opacity=0.6):
    """The fg layer over a soft drop shadow of itself (the tile shadow the full render has)."""
    w, h = fg.size
    a = fg.getchannel("A").point(lambda v: int(v * opacity))
    shadow = Image.new("RGBA", fg.size, (2, 4, 12, 0))
    shadow.putalpha(a)
    shadow = shadow.filter(ImageFilter.GaussianBlur(blur * w))
    shadow = ImageChops.offset(shadow, int(dx * w), int(dy * h))
    return Image.alpha_composite(shadow, fg)


def place(layer, canvas, box_frac, centre=(0.5, 0.5), by="bbox"):
    """Scale `layer` (cropped to its content) so its bbox (or half-diagonal for by='circle') fits box_frac of a
    canvas x canvas image, centred at `centre`."""
    bb = layer.getbbox()
    crop = layer.crop(bb)
    w, h = crop.size
    if by == "circle":
        k = (box_frac * canvas / 2) / math.hypot(w / 2, h / 2)
    else:
        k = box_frac * canvas / max(w, h)
    crop = crop.resize((max(1, round(w * k)), max(1, round(h * k))), Image.LANCZOS)
    out = Image.new("RGBA", (canvas, canvas), (0, 0, 0, 0))
    out.alpha_composite(crop, (round(centre[0] * canvas - crop.width / 2), round(centre[1] * canvas - crop.height / 2)))
    return out


def rounded_mask(size, inset, radius, shape="square"):
    m = Image.new("L", (size, size), 0)
    d = ImageDraw.Draw(m)
    if shape == "circle":
        d.ellipse([inset, inset, size - 1 - inset, size - 1 - inset], fill=255)
    else:
        d.rounded_rectangle([inset, inset, size - 1 - inset, size - 1 - inset], radius=radius, fill=255)
    return m


def composed(size, bg, fg_sh, inset_frac, subject_frac, shape="square"):
    """A tile cut from the bg render with the subject on it, built at 1024 and downsampled to `size`."""
    S = 1024
    inset = round(inset_frac * S)
    tile = bg.resize((S, S), Image.LANCZOS)
    mask = rounded_mask(S, inset, round(0.215 * (S - 2 * inset)), shape)
    # soft top edge highlight, like light catching the rim of the glass
    rim = Image.new("RGBA", (S, S), (255, 255, 255, 0))
    inner = rounded_mask(S, inset + 6, round(0.215 * (S - 2 * inset - 12)), shape)
    edge = ImageChops.subtract(mask, inner)
    grad = Image.linear_gradient("L").resize((S, S)).point(lambda v: int((255 - v) * 0.22))
    rim.putalpha(ImageChops.multiply(edge, grad))
    tile = Image.alpha_composite(tile, rim)
    tile.putalpha(mask)
    subj = place(fg_sh, S, subject_frac, centre=(0.5, 0.52))
    out = Image.alpha_composite(tile, subj)
    out.putalpha(ImageChops.multiply(out.getchannel("A"), mask))
    out = out.resize((size, size), Image.LANCZOS)
    if size <= 64:
        out = out.filter(ImageFilter.UnsharpMask(radius=1, percent=60, threshold=1))
    return out


def save_png(img, path):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    img.save(path, optimize=True)


def main():
    full, fg, bg = load("full"), load("fg"), load("bg")
    fg_sh = with_shadow(fg)

    with open(os.path.join(MEADOW, "meadow-sculpt-icon.svg"), "w") as f:
        f.write(m_svg() + "\n")

    # Desktop sizes and the Windows .ico. 64 px and up downsample the full render; smaller sizes use a
    # full-bleed tile and a larger subject.
    sizes = [16, 24, 32, 48, 64, 128, 256, 512, 1024]
    imgs = {}
    for s in sizes:
        if s <= 48:
            imgs[s] = composed(s, bg, fg_sh, inset_frac=0.0, subject_frac=0.86)
        else:
            img = full.resize((s, s), Image.LANCZOS)
            if s <= 128:
                img = img.filter(ImageFilter.UnsharpMask(radius=1, percent=50, threshold=1))
            imgs[s] = img
        save_png(imgs[s], os.path.join(MEADOW, f"meadow-sculpt-{s}.png"))
    ico = [16, 24, 32, 48, 64, 128, 256]
    imgs[256].save(os.path.join(MEADOW, "meadow-sculpt.ico"), sizes=[(s, s) for s in ico],
                   append_images=[imgs[s] for s in ico if s != 256])
    save_png(imgs[64], os.path.join(ROOT, "crates", "oxy-app", "assets", "meadow-sculpt-64.png"))

    # Android launcher icons.
    dens = {"mdpi": 1, "hdpi": 1.5, "xhdpi": 2, "xxhdpi": 3, "xxxhdpi": 4}
    # Adaptive layers are 108 dp: the subject (leaf tip included) stays inside the 66 dp safe circle.
    fg_layer = place(fg_sh, 1296, 66 / 108, centre=(0.5, 0.5), by="circle")
    mono = raster_svg(m_svg(width=420), 1296)          # the logo M, about 35 dp wide
    for d, k in dens.items():
        folder = os.path.join(RES, f"mipmap-{d}")
        legacy = round(48 * k)
        save_png(composed(legacy, bg, fg_sh, 0.04, 0.80), os.path.join(folder, "ic_launcher.png"))
        save_png(composed(legacy, bg, fg_sh, 0.04, 0.74, "circle"), os.path.join(folder, "ic_launcher_round.png"))
        layer = round(108 * k)
        save_png(bg.resize((layer, layer), Image.LANCZOS), os.path.join(folder, "ic_launcher_background.png"))
        save_png(fg_layer.resize((layer, layer), Image.LANCZOS), os.path.join(folder, "ic_launcher_foreground.png"))
        save_png(mono.resize((layer, layer), Image.LANCZOS), os.path.join(folder, "ic_launcher_monochrome.png"))

    # Launch splash: 288 dp at xxxhdpi (1152 px). The Android 12+ splash keeps the central 192 dp circle, so the
    # subject (half-diagonal 100 dp, its corners empty) stays inside it. Transparent, over the Dark Meadow backdrop colour.
    splash = place(fg_sh, 1152, 200 / 288, by="circle")
    splash.save(os.path.join(RES, "drawable-xxxhdpi", "splash_icon.webp"), lossless=True, quality=100)
    print("icons written")


if __name__ == "__main__":
    main()
