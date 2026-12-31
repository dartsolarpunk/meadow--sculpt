"""A small ray marcher for the icon set's sculpted objects: silver clay (and gold) forms given as distance functions,
seen from the front, a little above and to the right, lit from the upper left like everything else in the set.
"""
import numpy as np

SILVER = [(0.0, "#1f2937"), (0.2, "#4d5a6c"), (0.42, "#8492a4"), (0.62, "#aebac7"), (0.82, "#d5dde6"), (1.0, "#f7fafc")]
GOLD = [(0.0, "#4a2a08"), (0.2, "#93591a"), (0.42, "#cf9038"), (0.62, "#eeb455"), (0.82, "#fbd38a"), (1.0, "#fff0cc")]
SLATE = [(0.0, "#131b29"), (0.25, "#2a3648"), (0.5, "#46546a"), (0.75, "#6a7a91"), (1.0, "#a9b7c9")]
TEAL = [(0.0, "#0f2f38"), (0.25, "#2c6570"), (0.5, "#5b9ba3"), (0.75, "#93c6c8"), (1.0, "#dff3f1")]
VIOLET = [(0.0, "#24123f"), (0.25, "#55357f"), (0.5, "#8f63bf"), (0.75, "#bb93e0"), (1.0, "#f0e2ff")]
GREEN = [(0.0, "#12301f"), (0.25, "#2f6a3c"), (0.5, "#5b9c4c"), (0.75, "#9cc967"), (1.0, "#e6f7b8")]
BLUE = [(0.0, "#0e1f47"), (0.25, "#28498f"), (0.5, "#4f7fd0"), (0.75, "#8db4ee"), (1.0, "#e2edff")]
INK = [(0.0, "#0b111c"), (0.5, "#1c2738"), (1.0, "#4c5c74")]
RAMPS = [SILVER, GOLD, SLATE, TEAL, VIOLET, GREEN, BLUE, INK]
SIL, GLD, SLT, TEA, VIO, GRN, BLU, INKM = range(8)


def _rgb(h):
    return np.array([int(h[i:i + 2], 16) / 255 for i in (1, 3, 5)], np.float32)


def ramp(t, stops):
    t = np.clip(t, 0, 1)
    xs = [s[0] for s in stops]
    cs = np.stack([_rgb(s[1]) for s in stops])
    return np.stack([np.interp(t, xs, cs[:, k]) for k in range(3)], -1).astype(np.float32)


def smin(a, b, k):
    h = np.clip(0.5 + 0.5 * (b - a) / k, 0, 1)
    return b * (1 - h) + a * h - k * h * (1 - h)


def smax(a, b, k):
    return -smin(-a, -b, k)


def length(*v):
    return np.sqrt(sum(c * c for c in v))


def box(x, y, z, hx, hy, hz, r=0.0):
    qx, qy, qz = np.abs(x) - hx + r, np.abs(y) - hy + r, np.abs(z) - hz + r
    return length(np.maximum(qx, 0), np.maximum(qy, 0), np.maximum(qz, 0)) + np.minimum(np.maximum(qx, np.maximum(qy, qz)), 0) - r


def capsule(x, y, z, a, b, ra, rb=None):
    rb = ra if rb is None else rb
    ab = [b[i] - a[i] for i in range(3)]
    t = np.clip(((x - a[0]) * ab[0] + (y - a[1]) * ab[1] + (z - a[2]) * ab[2]) / sum(c * c for c in ab), 0, 1)
    return length(x - a[0] - ab[0] * t, y - a[1] - ab[1] * t, z - a[2] - ab[2] * t) - (ra + (rb - ra) * t)


def rot(u, v, deg):
    c, s = np.cos(np.radians(deg)), np.sin(np.radians(deg))
    return c * u - s * v, s * u + c * v


def march(field, size=384, view=2.7, elev=28, azim=-28, centre=(0, 0, 0), steps=90, slack=0.8, contrast=1.0, ao=1.0,
          material=None, gloss=0.55, lines=None, light=(-0.52, 0.72, 0.62)):
    """Render `field(x, y, z) -> distance` to RGBA (size x size). `material(x, y, z) -> index into RAMPS`;
    `lines(x, y, z) -> 0..1` darkens the surface (engraved grid lines)."""
    n = size
    a = (np.arange(n, dtype=np.float32) + 0.5) / n * 2 - 1
    sx, sy = np.meshgrid(a * view / 2, -a * view / 2)
    e, z = np.radians(elev), np.radians(azim)
    fwd = np.array([-np.cos(e) * np.sin(z), -np.sin(e), -np.cos(e) * np.cos(z)], np.float32)
    right = np.array([np.cos(z), 0, -np.sin(z)], np.float32)
    up = np.cross(right, fwd)
    o = [centre[i] + right[i] * sx + up[i] * sy - fwd[i] * 4 for i in range(3)]
    o = [c.astype(np.float32).ravel() for c in o]
    t = np.zeros(n * n, np.float32)
    live = np.arange(n * n)
    near = np.full(n * n, 9.0, np.float32)
    done = np.zeros(n * n, bool)
    for _ in range(steps):
        p = [o[i][live] + fwd[i] * t[live] for i in range(3)]
        d = field(*p)
        near[live] = np.minimum(near[live], d)
        hit = d < 0.0015
        done[live[hit]] = True
        t[live] += np.maximum(d, 0.0008) * slack
        live = live[~hit & (t[live] < 8)]
        if not len(live):
            break
    px = view / n
    idx = np.where(done | (near < px * 0.9))[0]
    p = [o[i][idx] + fwd[i] * t[idx] for i in range(3)]
    h = px * 0.75
    nrm = np.stack([field(p[0] + h, p[1], p[2]) - field(p[0] - h, p[1], p[2]),
                    field(p[0], p[1] + h, p[2]) - field(p[0], p[1] - h, p[2]),
                    field(p[0], p[1], p[2] + h) - field(p[0], p[1], p[2] - h)], -1)
    nrm /= np.maximum(np.linalg.norm(nrm, axis=-1, keepdims=True), 1e-6)
    # Light is fixed to the viewer (upper left, in front), as on the sheet.
    L = right * light[0] + up * light[1] - fwd * light[2]
    L = L / np.linalg.norm(L)
    H = L - fwd
    H = H / np.linalg.norm(H)
    diff = np.clip(nrm @ L, 0, 1)
    sky = 0.5 + 0.5 * (nrm @ up)
    face = np.clip(-(nrm @ fwd), 0, 1)
    occ = np.zeros(len(idx), np.float32)
    for k, r in enumerate((0.05, 0.12, 0.24, 0.4)):
        occ += np.clip(r - field(p[0] + nrm[:, 0] * r, p[1] + nrm[:, 1] * r, p[2] + nrm[:, 2] * r), 0, r) / r * (0.42, 0.3, 0.2, 0.14)[k]
    occ = np.clip(1 - occ * ao, 0.12, 1)
    # A soft shadow from the key light.
    sh = np.ones(len(idx), np.float32)
    s = np.full(len(idx), 0.05, np.float32)
    for _ in range(18):
        d = field(p[0] + nrm[:, 0] * 0.02 + L[0] * s, p[1] + nrm[:, 1] * 0.02 + L[1] * s, p[2] + nrm[:, 2] * 0.02 + L[2] * s)
        sh = np.minimum(sh, np.clip(6 * d / s, 0, 1))
        s += np.clip(d, 0.03, 0.2)
    lum = (0.16 + 0.3 * sky) * occ + 0.52 * diff * (0.3 + 0.7 * sh) * (0.4 + 0.6 * occ)
    lum += gloss * np.clip(nrm @ H, 0, 1) ** 34 * 0.45 * sh
    lum += (1 - face) ** 3 * 0.2 * (0.4 + 0.6 * sky)
    lum = 0.5 + (lum - 0.5) * contrast
    if lines is not None:
        lum = lum * (1 - 0.72 * lines(*p))
    mat = np.zeros(len(idx), int) if material is None else np.asarray(material(*p), int)
    rgb = np.zeros((len(idx), 3), np.float32)
    for m in np.unique(mat):
        q = mat == m
        rgb[q] = ramp(lum[q], RAMPS[m])
    out = np.zeros((n * n, 4), np.float32)
    out[idx, :3] = rgb
    out[idx, 3] = np.where(done[idx], 1.0, np.clip(1 - near[idx] / (px * 0.9), 0, 1))
    return out.reshape(n, n, 4)


def slab(height, hx=1.0, hz=0.86, base=-0.42, r=0.09, k=0.05):
    """A block of clay whose top is the height field `height(x, z)` (0 is the untouched surface)."""
    def f(x, y, z):
        walls = box(x, y - (base + 1.2), z, hx, 1.2, hz, r)
        return smax(walls, (y - height(x, z)) * 0.72, k)
    return f
