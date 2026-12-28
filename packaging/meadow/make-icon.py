#!/usr/bin/env python3
"""Meadow Sculpt icon generator.

The mark: a steel-blue clay sphere with the DART Meadow wordmark "M" carved into it and a single gold leaf sprouting from the M's
right shoulder, on a dark graphite tile (the Dark Meadow theme). Writes the master SVG
(packaging/meadow/meadow-sculpt-icon.svg) and every raster the app uses:

  packaging/meadow/meadow-sculpt-{16..1024}.png, meadow-sculpt.ico   desktop window / Windows icon
  crates/oxy-app/assets/meadow-sculpt-64.png                         in-app title-bar logo
  android/app/src/main/res/mipmap-*/ic_launcher{,_round}.png         legacy launcher icons
  android/app/src/main/res/mipmap-*/ic_launcher_{background,foreground,monochrome}.png   adaptive layers
  android/app/src/main/res/drawable-xxxhdpi/splash_icon.webp         launch splash icon (288 dp)

Needs rsvg-convert (librsvg) and Pillow. Run from anywhere: python3 packaging/meadow/make-icon.py
"""
import io
import os
import subprocess

from PIL import Image

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
MEADOW = os.path.join(ROOT, "packaging", "meadow")
RES = os.path.join(ROOT, "android", "app", "src", "main", "res")

DEFS_TEMPLATE = """<defs>
  <linearGradient id="tile" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0" stop-color="#2B3038"/><stop offset="0.55" stop-color="#16191E"/><stop offset="1" stop-color="#0C0E11"/>
  </linearGradient>
  <linearGradient id="edge" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0" stop-color="#FFFFFF" stop-opacity="0.22"/><stop offset="0.35" stop-color="#FFFFFF" stop-opacity="0.04"/>
    <stop offset="1" stop-color="#FFFFFF" stop-opacity="0.02"/>
  </linearGradient>
  <radialGradient id="sphere" cx="0.5" cy="0.5" r="0.5" fx="0.36" fy="0.3">
    <stop offset="0" stop-color="#DCE8F3"/><stop offset="0.28" stop-color="#9DB8D2"/>
    <stop offset="0.7" stop-color="#4F6E8E"/><stop offset="1" stop-color="#1E2C3B"/>
  </radialGradient>
  <radialGradient id="rim" cx="0.5" cy="0.5" r="0.5" fx="0.62" fy="0.78">
    <stop offset="0.78" stop-color="#7FA3C7" stop-opacity="0"/><stop offset="1" stop-color="#9FC0E0" stop-opacity="0.35"/>
  </radialGradient>
  <linearGradient id="gold" x1="0" y1="0" x2="1" y2="1">
    <stop offset="0" stop-color="#FCD34D"/><stop offset="0.5" stop-color="#F59E0B"/><stop offset="1" stop-color="#B45309"/>
  </linearGradient>
  <filter id="shadow" x="-30%" y="-30%" width="160%" height="160%">
    <feGaussianBlur in="SourceAlpha" stdDeviation="14"/><feOffset dy="14"/>
    <feComponentTransfer><feFuncA type="linear" slope="0.55"/></feComponentTransfer>
    <feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge>
  </filter>
  <linearGradient id="inlay" x1="0" y1="0" x2="0" y2="1">
    <stop offset="0" stop-color="#F2F6FA"/><stop offset="1" stop-color="#B9C7D5"/>
  </linearGradient>
  <mask id="mono" maskUnits="userSpaceOnUse" x="0" y="0" width="1024" height="1024">
    <rect width="1024" height="1024" fill="#000"/>
    <circle cx="512" cy="560" r="250" fill="#fff"/>
    <path d="{M}" fill="#000" stroke="#000" stroke-width="18" stroke-linejoin="miter"/>
    <path d="{LEAF}" stroke="#000" stroke-width="44" stroke-linejoin="round" fill="#000"/>
    <path d="{LEAF}" fill="#fff"/>
  </mask>
</defs>"""

# The M is a hand-traced vector of the M in the DART Meadow wordmark: a wide, forward-slanted (about 12 degrees)
# geometric M with straight stems and a centre V that reaches the baseline with a flat-cut point. The outline is
# drawn here from measured proportions (no font outlines are used). Units: unslanted, 0 = cap top, 186 = baseline.
M_UNITS = [(30, 186), (30, 0), (78, 0), (129, 121), (180, 0), (228, 0), (228, 186), (189, 186), (189, 80),
           (144, 186), (114, 186), (69, 80), (69, 186)]
M_SLANT = 0.21          # horizontal shift per unit of height (forward italic)
M_CX, M_CY = 506, 572   # centre of the M on the sphere, 1024 frame
M_WIDTH = 300           # slanted width of the M in the 1024 frame


def m_points(width=M_WIDTH, cx=M_CX, cy=M_CY):
    pts = [(x + M_SLANT * (186 - y), y) for x, y in M_UNITS]
    xs = [p[0] for p in pts]
    k = width / (max(xs) - min(xs))
    ox = (max(xs) + min(xs)) / 2
    return [(cx + (x - ox) * k, cy + (y - 93) * k) for x, y in pts]


def m_path(**kw):
    return "M" + " L".join(f"{x:.1f} {y:.1f}" for x, y in m_points(**kw)) + " Z"


M = m_path()
# The gold leaf grows from the M's top-right corner (its right shoulder).
_TR = m_points()[5]
_LEAF_BASE = (652, 470)
_dx, _dy = _TR[0] - 6 - _LEAF_BASE[0], _TR[1] + 8 - _LEAF_BASE[1]
LEAF_T = f"translate({_dx:.1f} {_dy:.1f})"
LEAF = "M652 470 C 640 380 690 300 800 262 C 810 370 750 440 652 470 Z"
DEFS = DEFS_TEMPLATE.replace("{M}", M).replace('d="{LEAF}"', f'transform="{LEAF_T}" d="{LEAF}"')
# Bounding centre and size of the mark (sphere + leaf) in the 1024 frame.
MARK_CX, MARK_CY, MARK_SIZE = 533, 536, 560


def mark(bold=False):
    """The full-colour mark in the 1024 frame. bold enlarges the M and deepens its cut for 16-32 px renders."""
    m = m_path(width=336, cy=574) if bold else M
    wall = 26 if bold else 16
    return f"""
<g filter="url(#shadow)"><circle cx="512" cy="560" r="250" fill="url(#sphere)"/></g>
<circle cx="512" cy="560" r="250" fill="url(#rim)"/>
<path d="{m}" transform="translate(0,6)" fill="#14202C" fill-opacity="0.8" stroke="#14202C" stroke-opacity="0.8"
      stroke-width="{wall}" stroke-linejoin="miter"/>
<path d="{m}" fill="url(#inlay)" fill-opacity="0.95"/>
<g filter="url(#shadow)" transform="{LEAF_T}">
  <path d="{LEAF}" fill="url(#gold)"/>
  <path d="M652 470 C 690 410 730 360 780 290" stroke="#92400E" stroke-opacity="0.6" stroke-width="8"
        stroke-linecap="round" fill="none"/>
</g>"""


def placed(body, size):
    """Centre the mark in the 1024 frame, scaled so its extent is `size` px."""
    k = size / MARK_SIZE
    return f'<g transform="translate(512 512) scale({k:.5f}) translate({-MARK_CX} {-MARK_CY})">{body}</g>'


def tile(inset, radius, shape="square"):
    s = 1024 - 2 * inset
    if shape == "circle":
        c, r = 512, s / 2
        return (f'<circle cx="{c}" cy="{c}" r="{r}" fill="url(#tile)"/>'
                f'<circle cx="{c}" cy="{c}" r="{r-3}" fill="none" stroke="url(#edge)" stroke-width="6"/>')
    return (f'<rect x="{inset}" y="{inset}" width="{s}" height="{s}" rx="{radius}" fill="url(#tile)"/>'
            f'<rect x="{inset+3}" y="{inset+3}" width="{s-6}" height="{s-6}" rx="{radius-3}" fill="none" '
            f'stroke="url(#edge)" stroke-width="6"/>')


def svg(*parts):
    return ('<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">'
            + DEFS + "".join(parts) + "</svg>")


def icon_svg(size_px=1024, shape="square"):
    """The tiled app icon. Small sizes fill the canvas and use a bolder, larger mark."""
    if size_px <= 32:
        return svg(tile(0, 200, shape), placed(mark(bold=True), 860))
    if size_px <= 64:
        return svg(tile(24, 210, shape), placed(mark(), 740))
    return svg(tile(64, 210, shape), placed(mark(), 660))


def raster(svgtext, size):
    out = subprocess.run(["rsvg-convert", "-w", str(size), "-h", str(size)], input=svgtext.encode(),
                         capture_output=True, check=True).stdout
    return Image.open(io.BytesIO(out)).convert("RGBA")


def save_png(img, path):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    img.save(path, optimize=True)


def main():
    master = icon_svg(1024)
    with open(os.path.join(MEADOW, "meadow-sculpt-icon.svg"), "w") as f:
        f.write(master + "\n")

    # Desktop sizes and the Windows .ico.
    sizes = [16, 24, 32, 48, 64, 128, 256, 512, 1024]
    imgs = {}
    for s in sizes:
        imgs[s] = raster(icon_svg(s), s)
        save_png(imgs[s], os.path.join(MEADOW, f"meadow-sculpt-{s}.png"))
    ico = [16, 24, 32, 48, 64, 128, 256]
    imgs[256].save(os.path.join(MEADOW, "meadow-sculpt.ico"), sizes=[(s, s) for s in ico],
                   append_images=[imgs[s] for s in ico if s != 256])
    save_png(imgs[64], os.path.join(ROOT, "crates", "oxy-app", "assets", "meadow-sculpt-64.png"))

    # Android launcher icons.
    dens = {"mdpi": 1, "hdpi": 1.5, "xhdpi": 2, "xxhdpi": 3, "xxxhdpi": 4}
    # Adaptive layers are 108 dp; the mark sits inside the 66 dp safe circle (its extent ~60 dp).
    bg = svg('<rect width="1024" height="1024" fill="url(#tile)"/>')
    fg = svg(placed(mark(), 1024 * 60 / 108))
    mono = svg(placed('<rect width="1024" height="1024" fill="#fff" mask="url(#mono)"/>', 1024 * 60 / 108))
    for d, k in dens.items():
        folder = os.path.join(RES, f"mipmap-{d}")
        legacy = round(48 * k)
        save_png(raster(icon_svg(legacy), legacy), os.path.join(folder, "ic_launcher.png"))
        save_png(raster(icon_svg(legacy, "circle"), legacy), os.path.join(folder, "ic_launcher_round.png"))
        layer = round(108 * k)
        save_png(raster(bg, layer), os.path.join(folder, "ic_launcher_background.png"))
        save_png(raster(fg, layer), os.path.join(folder, "ic_launcher_foreground.png"))
        save_png(raster(mono, layer), os.path.join(folder, "ic_launcher_monochrome.png"))

    # Launch splash: 288 dp at xxxhdpi (1152 px); the Android 12+ splash keeps the central 192 dp circle,
    # so the mark (a 132 dp box, leaf tip included) stays inside it. Transparent, over the Dark Meadow backdrop colour.
    splash = raster(svg(placed(mark(), 1024 * 132 / 288)), 1152)
    splash.save(os.path.join(RES, "drawable-xxxhdpi", "splash_icon.webp"), lossless=True, quality=100)
    print("icons written")


if __name__ == "__main__":
    main()
