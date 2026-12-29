#!/usr/bin/env python3
"""Meadow Sculpt icon generator (the Midnight Meadow icon kit).

The icon: the DART Meadow logo M in polished silver chrome with a gold leaf growing from its right shoulder, standing
over a sculpted night meadow: rolling, clay-smooth hills in teal and emerald under an indigo-violet sky with a warm
horizon glow, a winding path running back between the hills, and purple and orange flowers. Everything is rendered
procedurally here with numpy (signed distance fields, height fields and a synthetic studio for the chrome and gold to
reflect); there is no external renderer and no third-party artwork. Run:

    python3 packaging/meadow/make-icon.py            # every file below
    python3 packaging/meadow/make-icon.py --preview out.png   # one quick 768 px icon, for design work

It writes every raster the app and the packages use:

  packaging/meadow/meadow-sculpt-{16..1024}.png, meadow-sculpt.ico   desktop window / Windows icon
  packaging/meadow/meadow-sculpt-wordmark.png                        the icon plus "Meadow Sculpt"
  packaging/meadow/meadow-sculpt-icon.svg                            the logo M and leaf as a vector (white)
  crates/oxy-app/assets/meadow-sculpt-64.png, -128.png               in-app logo (title bar, splash, about)
  crates/oxy-app/assets/meadow-sculpt-wordmark.png                   in-app wordmark (start splash)
  android/app/src/main/res/mipmap-*/ic_launcher{,_round}.png         legacy launcher icons
  android/app/src/main/res/mipmap-*/ic_launcher_{background,foreground,monochrome}.png   adaptive layers
  android/app/src/main/res/drawable-xxxhdpi/splash_icon.webp         launch splash icon (288 dp)

Adaptive layers are 108 dp with the visible 72 dp in the middle, so they are rendered with their own framing: the
meadow fills the whole layer, the icon's square maps to the middle 72 dp, and the M and leaf stay inside the 66 dp
safe circle. Needs numpy and Pillow (and Inter SemiBold, which ships with the app, for the wordmark).
"""
import math
import os
import sys

import numpy as np
from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
MEADOW = os.path.join(ROOT, "packaging", "meadow")
RES = os.path.join(ROOT, "android", "app", "src", "main", "res")
ASSETS = os.path.join(ROOT, "crates", "oxy-app", "assets")
FONT = os.path.join(ASSETS, "fonts", "Inter-SemiBold.ttf")

# The M is a hand-traced vector of the M in the DART Meadow wordmark: a wide, forward-slanted (about 12 degrees)
# geometric M with straight stems and a centre V that reaches the baseline with a flat-cut point. The outline is
# drawn from measured proportions (no font outlines are used). Units: unslanted, 0 = cap top, 186 = baseline.
M_UNITS = [(30, 186), (30, 0), (78, 0), (129, 121), (180, 0), (228, 0), (228, 186), (189, 186), (189, 80),
           (144, 186), (114, 186), (69, 80), (69, 186)]
M_SLANT = 0.21

# Layout, in the icon square's units (0..1, y down).
M_CENTRE = (0.465, 0.555)
M_WIDTH = 0.50
LEAF_ANGLE = 0.62          # radians clockwise from straight up (the leaf of the earlier 3D icon)
LEAF_LEN = 0.70            # of the M's width
LEAF_HALF = 0.17           # half-width, of the M's width


def m_points(width=M_WIDTH, centre=M_CENTRE):
    """The M outline in icon units."""
    pts = [(x + M_SLANT * (186 - y), y) for x, y in M_UNITS]
    xs = [p[0] for p in pts]
    k = width / (max(xs) - min(xs))
    ox = (max(xs) + min(xs)) / 2
    return [(centre[0] + (x - ox) * k, centre[1] + (y - 93) * k) for x, y in pts]


def leaf_halfwidth(v):
    """The blade's half-width along its length (0 at the stalk, 1 at the tip), as a fraction of its widest."""
    v = np.clip(v, 0.0, 1.0)
    return np.power(np.maximum(np.sin(np.pi * v), 0.0), 0.8) * (1.0 - 0.18 * v) * (0.35 + 0.65 * np.minimum(1.0, v * 3.5))


def leaf_frame(width=M_WIDTH, centre=M_CENTRE):
    """Where the leaf grows (the M's top-right corner, its right shoulder), its axis, length and half-width."""
    sx, sy = m_points(width, centre)[5]
    base = (sx - 0.02 * width, sy + 0.035 * width)
    axis = (math.sin(LEAF_ANGLE), -math.cos(LEAF_ANGLE))
    return base, axis, LEAF_LEN * width, LEAF_HALF * width


def leaf_outline(n=48):
    (bx, by), (ax, ay), length, half = leaf_frame()
    nx, ny = -ay, ax
    right, left = [], []
    for i in range(n + 1):
        v = i / n
        w = half * float(leaf_halfwidth(v))
        cx, cy = bx + ax * v * length, by + ay * v * length
        right.append((cx + nx * w, cy + ny * w))
        left.append((cx - nx * w, cy - ny * w))
    return right + left[::-1]


# ---------------------------------------------------------------------------------------------------- helpers

def smoothstep(e0, e1, x):
    t = np.clip((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def hexc(h):
    h = h.lstrip("#")
    return np.array([int(h[i:i + 2], 16) / 255.0 for i in (0, 2, 4)], np.float32)


def lin(c):
    """sRGB (0..1) to linear light."""
    c = np.asarray(c, np.float32)
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4).astype(np.float32)


def L(h):
    return lin(hexc(h))


def to_srgb8(c):
    c = np.clip(c, 0.0, 1.0)
    s = np.where(c <= 0.0031308, c * 12.92, 1.055 * np.power(c, 1 / 2.4) - 0.055)
    return (s * 255.0 + 0.5).astype(np.uint8)


def ramp(t, stops):
    """Piecewise-linear colour ramp: stops = [(t, linear rgb), ...] ascending in t."""
    t = np.asarray(t, np.float32)
    out = np.empty(t.shape + (3,), np.float32)
    out[...] = stops[0][1]
    for (t0, c0), (t1, c1) in zip(stops, stops[1:]):
        k = np.clip((t - t0) / max(t1 - t0, 1e-6), 0.0, 1.0)[..., None]
        out = np.where((t >= t0)[..., None], c0 + (c1 - c0) * k, out)
    return out


def poly_sdf(X, Y, pts):
    """Signed distance (negative inside) from each (X, Y) to the closed polygon `pts`."""
    d = np.full(X.shape, np.inf, np.float32)
    s = np.ones(X.shape, np.float32)
    n = len(pts)
    for i in range(n):
        ax, ay = pts[i]
        bx, by = pts[(i + 1) % n]
        ex, ey = bx - ax, by - ay
        wx, wy = X - ax, Y - ay
        t = np.clip((wx * ex + wy * ey) / (ex * ex + ey * ey), 0.0, 1.0)
        dx, dy = wx - ex * t, wy - ey * t
        d = np.minimum(d, dx * dx + dy * dy)
        c1 = Y >= ay
        c2 = Y < by
        c3 = ex * wy > ey * wx
        flip = (c1 & c2 & c3) | (~c1 & ~c2 & ~c3)
        s = np.where(flip, -s, s)
    return s * np.sqrt(d)


def grid(size, frame):
    """Icon-unit coordinates of each pixel centre. `frame` = (left, top, span) of the image in icon units."""
    left, top, span = frame
    a = (np.arange(size, dtype=np.float32) + 0.5) / size * span
    return np.meshgrid(left + a, top + a)


def normals_from_height(H, px):
    gy, gx = np.gradient(H, px)
    n = np.stack([-gx, -gy, np.ones_like(H)], -1)
    return n / np.linalg.norm(n, axis=-1, keepdims=True)


LIGHT = np.array([-0.5, -0.62, 0.6], np.float32)
LIGHT /= np.linalg.norm(LIGHT)
HALF = LIGHT + np.array([0, 0, 1], np.float32)
HALF /= np.linalg.norm(HALF)


def environment(e, tint="silver"):
    """The studio the metal reflects, by the reflected ray's height `e` (-1 floor .. 1 ceiling): a cool sky with a
    bright horizon band over a dark violet floor (silver), or the same graded through gold."""
    sky = ramp(e, [(0.0, L("#F6F8FF")), (0.06, L("#D2DBF2")), (0.3, L("#8A98C8")), (0.7, L("#46518E")),
                   (1.0, L("#2A2F66"))])
    floor = ramp(-e, [(0.0, L("#3A2D5C")), (0.04, L("#120D24")), (0.3, L("#34205E")), (0.7, L("#8E4486")),
                      (1.0, L("#E3895A"))])
    c = np.where((e >= 0)[..., None], sky, floor)
    if tint == "gold":
        y = c @ np.array([0.2126, 0.7152, 0.0722], np.float32)
        c = ramp(np.clip(y * 1.2, 0, 1), [(0.0, L("#2A1604")), (0.06, L("#7A4508")), (0.2, L("#D18A12")),
                                         (0.45, L("#F5BE2E")), (0.75, L("#FFE27A")), (1.0, L("#FFF6D0"))])
    return c


def metal_shade(n, tint):
    """Shade unit normals `n` (x right, y down, z to the viewer) as polished metal."""
    rz = 2 * n[..., 2] * n[..., 2] - 1
    ry = 2 * n[..., 2] * n[..., 1]
    e = np.clip(-ry / np.maximum(np.sqrt(ry * ry + rz * rz), 1e-4), -1, 1)
    c = environment(e, tint)
    spec = np.power(np.clip(n @ HALF, 0, 1), 90)[..., None]
    warm = np.array([1.0, 0.9, 0.7] if tint == "gold" else [1.0, 1.0, 1.0], np.float32)
    return c + spec * 1.6 * warm


def dome(img, X, Y, px, cx, cy, r, base, hi, glow=0.0):
    """Composite a shaded dome (a sculpted bead: a petal, a flower's heart) of radius r at (cx, cy) into img."""
    h, w = X.shape
    x0 = max(0, int((cx - r - X[0, 0]) / px) - 2)
    x1 = min(w, int((cx + r - X[0, 0]) / px) + 3)
    y0 = max(0, int((cy - r - Y[0, 0]) / px) - 2)
    y1 = min(h, int((cy + r - Y[0, 0]) / px) + 3)
    if x0 >= x1 or y0 >= y1:
        return
    xs, ys = X[y0:y1, x0:x1], Y[y0:y1, x0:x1]
    dx, dy = (xs - cx) / r, (ys - cy) / r
    rr = dx * dx + dy * dy
    a = np.clip((1.0 - np.sqrt(rr)) * r / px + 0.5, 0, 1)[..., None]
    nz = np.sqrt(np.clip(1 - rr, 0, 1))
    n = np.stack([dx * 0.8, dy * 0.8, nz + 0.25], -1)
    n /= np.linalg.norm(n, axis=-1, keepdims=True)
    diff = np.clip(n @ LIGHT, 0, 1)[..., None]
    spec = np.power(np.clip(n @ HALF, 0, 1), 40)[..., None]
    rim = np.power(1 - np.clip(n[..., 2], 0, 1), 2.5)[..., None]
    col = base * (0.3 + 0.95 * diff) + hi * spec * 0.9 + hi * rim * 0.3 + glow
    img[y0:y1, x0:x1] = img[y0:y1, x0:x1] * (1 - a) + col * a


def rand(seed):
    s = [seed]

    def r():
        s[0] = (s[0] * 16807) % 2147483647
        return s[0] / 2147483647

    return r


# ---------------------------------------------------------------------------------------------------- the meadow

def hill_top(i, X):
    """The crest line of hill layer `i` (0 = farthest), y as a function of x."""
    t = 2 * np.pi
    return [
        lambda: 0.600 + 0.030 * np.sin(t * (1.15 * X + 0.08)) + 0.014 * np.sin(t * (2.9 * X + 0.6)),
        lambda: 0.665 + 0.040 * np.sin(t * (0.85 * X + 0.55)) + 0.012 * np.sin(t * (2.3 * X + 0.1)),
        lambda: 0.765 + 0.045 * np.sin(t * (0.62 * X + 0.12)) + 0.012 * np.sin(t * (1.9 * X + 0.4)),
        lambda: 0.885 + 0.040 * np.sin(t * (0.55 * X + 0.70)) + 0.010 * np.sin(t * (2.2 * X + 0.9)),
    ][i]()


HILLS = [  # (crest, body, foot) in sRGB: far violet-blue, teal, emerald, deep green in front
    ("#7480FF", "#3536B0", "#16144F"),
    ("#2FE6C0", "#0B947F", "#063D45"),
    ("#4CF08A", "#11A653", "#06462B"),
    ("#25CF6E", "#0B7E40", "#032515"),
]


def path_centre(Y):
    """The winding path: its centre x and half-width at height y (it narrows as it runs back toward the far hills)."""
    t = np.clip((1.08 - Y) / (1.08 - 0.645), 0.0, 1.0)
    xc = 0.30 + 0.44 * t + 0.17 * np.sin(5.4 * t + 0.25) * (1 - 0.6 * t)
    half = 0.11 * np.power(1 - t, 1.45) + 0.005
    return xc, half, t


def render_scene(size, frame):
    """The full-bleed meadow (sky, glow, hills, path, flowers) in linear RGB."""
    X, Y = grid(size, frame)
    px = frame[2] / size
    # Sky: indigo-black overhead through violet to a warm magenta-orange glow along the horizon.
    sky_t = np.clip((Y + 0.15) / 0.8, 0, 1)
    img = ramp(sky_t, [(0.0, L("#05031A")), (0.35, L("#160C46")), (0.6, L("#3A1C7C")), (0.8, L("#A43C96")),
                       (0.92, L("#FF7E3E")), (1.0, L("#FFC266"))])
    # a violet-gold halo behind the M so the chrome stands off the sky
    hx, hy = M_CENTRE[0] + 0.03, M_CENTRE[1] - 0.10
    halo = np.exp(-((X - hx) ** 2 + ((Y - hy) * 1.15) ** 2) / (2 * 0.19 ** 2))
    img += halo[..., None] * L("#8E5BFF") * 0.30
    img += np.power(halo, 4)[..., None] * L("#FFD58A") * 0.20
    r = rand(11)
    for _ in range(90):
        sx, sy, s = -0.3 + 1.6 * r(), -0.3 + 0.85 * r(), 0.0014 + 0.0035 * r() ** 3
        b = 0.4 + 0.9 * r()
        if sy > 0.52:
            continue
        x0, x1 = sx - 6 * s, sx + 6 * s
        cols = (X[0] >= x0) & (X[0] <= x1)
        rows = (Y[:, 0] >= sy - 6 * s) & (Y[:, 0] <= sy + 6 * s)
        if not cols.any() or not rows.any():
            continue
        sub = np.ix_(rows, cols)
        d2 = (X[sub] - sx) ** 2 + (Y[sub] - sy) ** 2
        img[sub] += (np.exp(-d2 / (2 * s * s)) * b)[..., None] * L("#F0E8FF")

    for i, (crest, body, foot) in enumerate(HILLS):
        top = hill_top(i, X)
        d = Y - top
        inside = np.clip(d / px + 0.5, 0, 1)
        depth = 0.06 + 0.03 * i
        # A sculpted height field: a rounded crest and gentle clay-stroke ripples across the slope.
        H = 0.05 * np.sqrt(smoothstep(0, depth, d) + 1e-6)
        H += 0.0022 * np.sin(38 * X + 9 * Y + i) * np.sin(21 * Y - 7 * X) * smoothstep(0.0, 0.05, d)
        on_path = None
        if i >= 1:
            xc, half, pt = path_centre(Y)
            pd = np.abs(X - xc) / half
            on_path = (1 - smoothstep(0.85, 1.05, pd)) * smoothstep(0.0, 0.012, d) * (pt < 0.995)
            H -= 0.010 * on_path * (1 - 0.6 * pt)
        n = normals_from_height(H, px)
        diff = np.clip(n @ LIGHT, 0, 1)[..., None]
        g = smoothstep(0, 0.2, d)[..., None]
        f = smoothstep(0.08, 0.3, d)[..., None]
        base = (L(crest) * (1 - g) + L(body) * g) * (1 - f) + L(foot) * f
        col = base * (0.14 + 1.1 * diff)
        rim = (1 - smoothstep(0.0, 0.016, d)) * smoothstep(-0.002, 0.002, d)
        col += rim[..., None] * L("#FFB35A") * (0.55 - 0.1 * i)
        col += np.power(np.clip(n @ HALF, 0, 1), 30)[..., None] * 0.16
        if on_path is not None:
            pc = ramp(pt, [(0.0, L("#F6DDA8")), (0.55, L("#E0AE6E")), (1.0, L("#B87ACF"))])
            pcol = pc * (0.4 + 0.75 * diff)
            pcol = pcol * (1 - 0.35 * smoothstep(0.65, 0.95, pd))[..., None]
            m = on_path[..., None]
            col = col * (1 - m) + pcol * m
        img = img * (1 - inside[..., None]) + col * inside[..., None]
        flowers(img, X, Y, px, i)
        if i + 1 < len(HILLS):
            # a soft contact shadow just above the next hill's crest
            nd = Y - hill_top(i + 1, X)
            sh = smoothstep(-0.05, 0.0, nd) * (nd < 0) * (d > 0)
            img *= (1 - 0.4 * sh)[..., None]
    return img


def flowers(img, X, Y, px, layer):
    if layer == 0:
        return
    r = rand(101 + layer * 31)
    count = [0, 14, 20, 26][layer]
    scale = [0, 0.010, 0.016, 0.026][layer]
    purple = (L("#8E3CF4"), L("#E7C8FF"), L("#FFD45C"))
    orange = (L("#FF6A12"), L("#FFE0A6"), L("#6E1B66"))
    for k in range(count):
        x = -0.3 + 1.6 * r()
        top = float(hill_top(layer, np.array([x], np.float32))[0])
        y = top + (0.012 + 0.08 * r()) * (1 + layer * 0.35)
        xc, half, _ = path_centre(np.array([y], np.float32))
        if abs(x - float(xc[0])) < float(half[0]) * 1.2:
            continue
        s = scale * (0.75 + 0.5 * r()) * (1 + (y - top) * 2)
        base, hi, heart = purple if (k + layer) % 3 else orange
        spin = r() * 6.3
        for p in range(5):
            a = spin + 2 * math.pi * p / 5
            dome(img, X, Y, px, x + math.cos(a) * s * 0.6, y + math.sin(a) * s * 0.5, s * 0.48, base, hi)
        dome(img, X, Y, px, x, y, s * 0.32, heart, L("#FFF4D0"), glow=0.02)


# ---------------------------------------------------------------------------------------------------- the mark

def render_mark(size, frame):
    """The chrome M and the gold leaf as premultiplied linear RGB plus alpha."""
    X, Y = grid(size, frame)
    px = frame[2] / size

    # ---- chrome M: a rounded bevel from the outline in; the face is gently convex top to bottom so the bright
    # horizon band of the studio runs across it, the classic polished-chrome read.
    d = poly_sdf(X, Y, m_points())
    bevel = 0.036 * M_WIDTH
    t = np.clip(-d / bevel, 0, 1)
    H = bevel * 0.8 * (1 - (1 - t) ** 2)
    n = normals_from_height(H, px)
    span = 0.37 * M_WIDTH
    face = smoothstep(0.85, 1.0, t)
    tilt = np.clip((Y - M_CENTRE[1]) / span, -1.2, 1.2) * 0.55 * face
    n = n + np.stack([np.zeros_like(Y), tilt, np.zeros_like(Y)], -1)
    n /= np.linalg.norm(n, axis=-1, keepdims=True)
    m_rgb = metal_shade(n, "silver")
    key = 1 - smoothstep(0.0, 2.5 * px, -d)
    m_rgb *= (1 - 0.8 * key)[..., None]
    # a fine gold line where the bevel meets the face
    inner = np.exp(-((-d - bevel) / (1.1 * px + 0.0015)) ** 2) * 0.45
    m_rgb = m_rgb * (1 - inner)[..., None] + inner[..., None] * L("#FFC94A") * 1.4
    m_a = np.clip(-d / px + 0.5, 0, 1)
    rgb = m_rgb * m_a[..., None]
    alpha = m_a.copy()

    # ---- gold leaf: two halves folded along a midrib, curling a little toward the tip
    (bx, by), (ax, ay), length, half = leaf_frame()
    nx, ny = -ay, ax
    lx, ly = X - bx, Y - by
    v = (lx * ax + ly * ay) / length
    u_abs = lx * nx + ly * ny
    w = half * leaf_halfwidth(v)
    inside = (v > 0) & (v < 1)
    ld = np.where(inside, np.abs(u_abs) - w, 1.0)
    la = np.clip(-ld / px + 0.5, 0, 1) * inside
    u = u_abs / np.maximum(w, 1e-6)
    side = np.sign(u)
    tilt = 0.42 * side * (1 - 0.5 * np.abs(u) ** 3)
    curl = -0.4 * (v - 0.45)
    edge = smoothstep(0.7, 1.0, np.abs(u)) * side * 0.5
    lnx = (tilt + edge) * nx + curl * ax
    lny = (tilt + edge) * ny + curl * ay
    ln = np.stack([lnx, lny, np.ones_like(X)], -1)
    ln /= np.linalg.norm(ln, axis=-1, keepdims=True)
    l_rgb = metal_shade(ln, "gold")
    rib = np.exp(-(u_abs / (0.9 * px + 0.05 * half)) ** 2) * (v < 0.96)
    veins = np.clip(np.sin((v * 6.0 - np.abs(u) * 1.6) * np.pi), 0, 1) ** 30 * (np.abs(u) < 0.85) * 0.3
    l_rgb *= (1 - 0.5 * rib - veins)[..., None]
    lkey = 1 - smoothstep(0.0, 2.0 * px, -ld)
    l_rgb *= (1 - 0.65 * lkey)[..., None]
    rgb = rgb * (1 - la[..., None]) + l_rgb * la[..., None]
    alpha = alpha * (1 - la) + la
    return rgb, alpha


def to_image(rgb, alpha=None):
    if alpha is None:
        return Image.fromarray(np.dstack([to_srgb8(rgb), np.full(rgb.shape[:2], 255, np.uint8)]), "RGBA")
    c = rgb / np.maximum(alpha, 1e-4)[..., None]
    return Image.fromarray(np.dstack([to_srgb8(c), (np.clip(alpha, 0, 1) * 255 + 0.5).astype(np.uint8)]), "RGBA")


def with_shadow(fg, blur=0.010, dx=0.007, dy=0.014, opacity=0.75):
    """`fg` over a soft drop shadow of itself."""
    w, h = fg.size
    a = fg.getchannel("A").point(lambda v: int(v * opacity))
    shadow = Image.new("RGBA", fg.size, (6, 3, 18, 0))
    shadow.putalpha(a)
    shadow = shadow.filter(ImageFilter.GaussianBlur(blur * w))
    shadow = ImageChops.offset(shadow, int(dx * w), int(dy * h))
    return Image.alpha_composite(shadow, fg)


def rounded_mask(size, inset, radius, shape="square"):
    m = Image.new("L", (size, size), 0)
    d = ImageDraw.Draw(m)
    if shape == "circle":
        d.ellipse([inset, inset, size - 1 - inset, size - 1 - inset], fill=255)
    else:
        d.rounded_rectangle([inset, inset, size - 1 - inset, size - 1 - inset], radius=radius, fill=255)
    return m


def tile_icon(size, scene, mark, inset_frac, shape="square"):
    """The scene cut to a rounded tile (or circle) with a polished rim, the mark on it; built at 1024 and resized."""
    S = 1024
    inset = round(inset_frac * S)
    inner = S - 2 * inset
    tile = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    tile.alpha_composite(scene.resize((inner, inner), Image.LANCZOS), (inset, inset))
    tile.alpha_composite(mark.resize((inner, inner), Image.LANCZOS), (inset, inset))
    radius = round(0.225 * inner)
    mask = rounded_mask(S, inset, radius, shape)
    rim = Image.new("RGBA", (S, S), (255, 232, 190, 0))
    inner_mask = rounded_mask(S, inset + 5, round(0.225 * (inner - 10)), shape)
    edge = ImageChops.subtract(mask, inner_mask)
    grad = Image.linear_gradient("L").resize((S, S)).point(lambda v: int(20 + (255 - v) * 0.4))
    rim.putalpha(ImageChops.multiply(edge, grad))
    tile = Image.alpha_composite(tile, rim)
    tile.putalpha(ImageChops.multiply(tile.getchannel("A"), mask))
    out = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    if inset > 0:
        sh = Image.new("RGBA", (S, S), (4, 2, 14, 0))
        sh.putalpha(mask.point(lambda v: int(v * 0.55)))
        sh = ImageChops.offset(sh.filter(ImageFilter.GaussianBlur(inset * 0.35)), 0, round(inset * 0.25))
        out = Image.alpha_composite(out, sh)
    out = Image.alpha_composite(out, tile)
    out = out.resize((size, size), Image.LANCZOS)
    if size <= 64:
        out = out.filter(ImageFilter.UnsharpMask(radius=1, percent=60, threshold=1))
    return out


def mark_svg():
    """The logo M and the leaf as a vector, white on transparent, in a 1024 box."""
    def path(pts):
        return "M" + " L".join(f"{x * 1024:.1f} {y * 1024:.1f}" for x, y in pts) + " Z"
    return ('<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">'
            f'<path d="{path(m_points())}" fill="#FFFFFF"/><path d="{path(leaf_outline())}" fill="#FFFFFF"/></svg>')


def mono_layer(size, frame):
    """The monochrome (themed) launcher layer: the M and leaf silhouette, white on transparent."""
    S = size * 4
    img = Image.new("L", (S, S), 0)
    d = ImageDraw.Draw(img)
    left, top, span = frame

    def tr(pts):
        return [((x - left) / span * S, (y - top) / span * S) for x, y in pts]

    d.polygon(tr(m_points()), fill=255)
    d.polygon(tr(leaf_outline()), fill=255)
    out = Image.new("RGBA", (size, size), (255, 255, 255, 0))
    out.putalpha(img.resize((size, size), Image.LANCZOS))
    return out


def wordmark(icon, height=520):
    """The icon and "Meadow Sculpt": chrome lettering with "Sculpt" in gold, on transparent."""
    font = ImageFont.truetype(FONT, int(height * 0.40))
    words = [("Meadow ", "silver"), ("Sculpt", "gold")]
    pad = int(height * 0.08)
    ic = icon.resize((height - 2 * pad, height - 2 * pad), Image.LANCZOS)
    widths = [font.getlength(w) for w, _ in words]
    W = int(height + sum(widths) + pad * 2)
    out = Image.new("RGBA", (W, height), (0, 0, 0, 0))
    out.alpha_composite(ic, (pad, pad))
    asc, desc = font.getmetrics()
    ty = (height - (asc + desc)) // 2 + int(height * 0.03)
    x = height + pad // 2
    rows = (np.arange(height, dtype=np.float32) - ty - asc * 0.2) / (asc * 0.8)
    for (text, tint), w in zip(words, widths):
        mask = Image.new("L", (W, height), 0)
        ImageDraw.Draw(mask).text((x, ty), text, font=font, fill=255)
        # the studio graded down the letters, its bright horizon band just above the middle
        e = np.clip(0.45 - rows, -1, 1) * 1.8
        col = to_srgb8(environment(np.repeat(e[:, None], W, 1), tint))
        fill = Image.fromarray(np.dstack([col, np.zeros((height, W), np.uint8)]), "RGBA")
        fill.putalpha(mask)
        shadow = Image.new("RGBA", (W, height), (6, 3, 18, 0))
        shadow.putalpha(mask.point(lambda v: int(v * 0.7)).filter(ImageFilter.GaussianBlur(height * 0.012)))
        out = Image.alpha_composite(out, ImageChops.offset(shadow, 0, int(height * 0.014)))
        out = Image.alpha_composite(out, fill)
        x += w
    return out


def save_png(img, path):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    img.save(path, optimize=True)


def render_layers(size, frame):
    scene = to_image(render_scene(size, frame))
    mark = to_image(*render_mark(size, frame))
    return scene, mark


def preview(out):
    scene, mark = render_layers(768, (0.0, 0.0, 1.0))
    tile_icon(768, scene, with_shadow(mark), 0.0625).save(out)


def main():
    M = 2048
    scene, mark = render_layers(M, (0.0, 0.0, 1.0))
    mark_sh = with_shadow(mark)

    with open(os.path.join(MEADOW, "meadow-sculpt-icon.svg"), "w") as f:
        f.write(mark_svg() + "\n")

    # Desktop sizes and the Windows .ico: a tile with a margin from 64 px up, full bleed below.
    sizes = [16, 24, 32, 48, 64, 128, 256, 512, 1024]
    imgs = {}
    for s in sizes:
        imgs[s] = tile_icon(s, scene, mark_sh, 0.0 if s <= 48 else 0.0625)
        save_png(imgs[s], os.path.join(MEADOW, f"meadow-sculpt-{s}.png"))
    ico = [16, 24, 32, 48, 64, 128, 256]
    imgs[256].save(os.path.join(MEADOW, "meadow-sculpt.ico"), sizes=[(s, s) for s in ico],
                   append_images=[imgs[s] for s in ico if s != 256])
    # In-app logos: the full-bleed tile (the app rounds its corners itself) and the wordmark.
    save_png(tile_icon(64, scene, mark_sh, 0.0), os.path.join(ASSETS, "meadow-sculpt-64.png"))
    save_png(tile_icon(128, scene, mark_sh, 0.0), os.path.join(ASSETS, "meadow-sculpt-128.png"))
    wm = wordmark(tile_icon(1024, scene, mark_sh, 0.0))
    save_png(wm, os.path.join(MEADOW, "meadow-sculpt-wordmark.png"))
    save_png(wm.resize((round(wm.width * 128 / wm.height), 128), Image.LANCZOS),
             os.path.join(ASSETS, "meadow-sculpt-wordmark.png"))

    # Android adaptive layers: 108 dp, the icon square mapped to the middle 72 dp.
    adaptive = (-0.25, -0.25, 1.5)
    a_scene, a_mark = render_layers(1296, adaptive)
    a_mark = with_shadow(a_mark, blur=0.007, dx=0.005, dy=0.009)
    mono = mono_layer(1296, adaptive)
    dens = {"mdpi": 1, "hdpi": 1.5, "xhdpi": 2, "xxhdpi": 3, "xxxhdpi": 4}
    for d, k in dens.items():
        folder = os.path.join(RES, f"mipmap-{d}")
        legacy = round(48 * k)
        save_png(tile_icon(legacy, scene, mark_sh, 0.04), os.path.join(folder, "ic_launcher.png"))
        save_png(tile_icon(legacy, scene, mark_sh, 0.04, "circle"), os.path.join(folder, "ic_launcher_round.png"))
        layer = round(108 * k)
        save_png(a_scene.resize((layer, layer), Image.LANCZOS), os.path.join(folder, "ic_launcher_background.png"))
        save_png(a_mark.resize((layer, layer), Image.LANCZOS), os.path.join(folder, "ic_launcher_foreground.png"))
        save_png(mono.resize((layer, layer), Image.LANCZOS), os.path.join(folder, "ic_launcher_monochrome.png"))

    # Launch splash: 288 dp at xxxhdpi (1152 px), the mark inside the 192 dp circle the Android 12+ splash keeps,
    # transparent over the Midnight Meadow backdrop colour.
    crop = mark_sh.crop(mark_sh.getbbox())
    k = (186 / 288 * 1152 / 2) / math.hypot(crop.width / 2, crop.height / 2)
    crop = crop.resize((round(crop.width * k), round(crop.height * k)), Image.LANCZOS)
    splash = Image.new("RGBA", (1152, 1152), (0, 0, 0, 0))
    splash.alpha_composite(crop, ((1152 - crop.width) // 2, (1152 - crop.height) // 2))
    splash.save(os.path.join(RES, "drawable-xxxhdpi", "splash_icon.webp"), lossless=True, quality=100)
    print("icons written")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--preview":
        preview(sys.argv[2])
    else:
        main()
