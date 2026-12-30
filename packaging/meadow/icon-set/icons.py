"""The Meadow Sculpt icon set: tools, shapes, workspace and controls in silver clay and gold.

Redrawn from DART Meadow's own icon sheet (Dec 30, 2026); icons for features the sheet doesn't show are drawn to match.
Each entry of ICONS and BRUSHES is a function returning RGBA art; flat parts are SVG on a 0..100 canvas, sculpted parts
are ray marched (clay.py) or drawn from the app's CC0 base meshes (bodies.py). make-icons.py writes the files.
"""
import bodies
import clay
from clay import BLU, GLD, GRN, INKM, SIL, SLT, TEA, VIO, box, capsule, length, march, rot, slab, smax, smin
from svgkit import Svg, from_image, math, np, over, poly, random, render, to_image, Image

N = 384            # working size; masters are saved smaller
ICONS, BRUSHES = {}, {}


def icon(name):
    return lambda f: ICONS.setdefault(name, f)


def brush(name):
    return lambda f: BRUSHES.setdefault(name, f)


# ------------------------------------------------------------------------------------------------ flat metal

TONES = {
    "silver": ("#f6f9fb", "#c6cfd9", "#8f9cad", "#ffffff", "#3c495c"),
    "steel": ("#c3ccd8", "#93a0b1", "#647286", "#e6ecf2", "#2c3849"),
    "dim": ("#8d9aac", "#66748a", "#48566b", "#b9c4d2", "#222d3d"),
    "gold": ("#ffdf9c", "#eab04f", "#bf7f2b", "#fff3d2", "#6b4110"),
    "dark": ("#46546a", "#2c384b", "#1c2535", "#74839a", "#0b111b"),
    "teal": ("#bfe0df", "#7fb0b4", "#4c7f88", "#e9f8f6", "#1f454d"),
    "violet": ("#e3c8fb", "#ab7edb", "#7348a3", "#f6e9ff", "#3c2260"),
    "green": ("#cfe99a", "#7db557", "#417c43", "#f0fccf", "#1d4526"),
    "blue": ("#c4dcff", "#6d9cec", "#3a63b4", "#eef5ff", "#16306a"),
}


class V(Svg):
    """A 100 x 100 canvas with metal shapes and strokes."""

    def __init__(self):
        super().__init__((0, 0, 100, 100))

    def ink(self, tone, y0=8, y1=92):
        a, b, c, _, _ = TONES[tone]
        return self.grad([(0, a), (0.5, b), (1, c)], 30, y0, 70, y1, units=True)

    def shadow(self, d, extra="", dy=2.2, o=0.55, sd=1.6):
        self.add(f'<path d="{d}" transform="translate(.8,{dy})" fill="#050a12" opacity="{o}" filter="{self.blur(sd)}" {extra}/>')

    def shape(self, d, tone="silver", y0=8, y1=92, edge=1.0, shadow=True, fill=None, extra=""):
        """A solid piece of metal: gradient body, bright upper-left edge, shaded lower-right edge."""
        _, _, _, hi, lo = TONES[tone]
        c = self.clip(d, extra)
        if shadow:
            self.shadow(d, extra)
        self.add(f'<path d="{d}" fill="{fill or self.ink(tone, y0, y1)}" stroke="{lo}" stroke-width=".9" stroke-opacity=".75" stroke-linejoin="round" {extra}/>'
                 f'<g clip-path="{c}" fill="none"><path d="{d}" stroke="{lo}" stroke-width="{3.4 * edge}" opacity=".5" transform="translate({-.7 * edge},{-.9 * edge})" filter="{self.blur(.8 * edge)}"/>'
                 f'<path d="{d}" stroke="{hi}" stroke-width="{2.2 * edge}" opacity=".95" transform="translate({.55 * edge},{.75 * edge})" filter="{self.blur(.35 * edge)}"/></g>')

    def line(self, d, w=6, tone="silver", y0=8, y1=92, shadow=True, cap="round", dash=None, join="round"):
        """A bent wire of metal."""
        _, _, _, hi, lo = TONES[tone]
        s = f'fill="none" stroke-linecap="{cap}" stroke-linejoin="{join}"' + (f' stroke-dasharray="{dash}"' if dash else "")
        if shadow:
            self.add(f'<path d="{d}" {s} stroke="#050a12" stroke-width="{w + .6}" opacity=".55" transform="translate(.8,2.2)" filter="{self.blur(1.4)}"/>')
        self.add(f'<path d="{d}" {s} stroke="{lo}" stroke-width="{w + 1.1}" opacity=".8"/>'
                 f'<path d="{d}" {s} stroke="{self.ink(tone, y0, y1)}" stroke-width="{w}"/>'
                 f'<path d="{d}" {s} stroke="{hi}" stroke-width="{w * .26:.2f}" opacity=".8" transform="translate({-w * .15:.2f},{-w * .2:.2f})"/>')

    def dot(self, x, y, r, tone="gold"):
        self.shape(f"M{x - r},{y}a{r},{r} 0 1 0 {2 * r},0a{r},{r} 0 1 0 {-2 * r},0Z", tone, y - r, y + r, edge=min(1.0, r / 6))

    def group(self, t):
        self.add(f'<g transform="{t}">')

    def end(self):
        self.add("</g>")

    def art(self):
        return render(self.text(), N)


def vec(fn):
    v = V()
    fn(v)
    return v.art()


def drop(img, dx=2, dy=6, sd=6, o=0.5):
    """A soft shadow under a sculpted form."""
    a = Image.fromarray((img[..., 3] * 255).astype(np.uint8))
    from PIL import ImageFilter
    s = np.asarray(a.filter(ImageFilter.GaussianBlur(sd)), np.float32) / 255
    s = np.roll(np.roll(s, dy, 0), dx, 1) * o
    sh = np.zeros_like(img)
    sh[..., :3] = (0.02, 0.04, 0.07)
    sh[..., 3] = s
    return over(img, sh)


def put(*layers):
    """Stack layers, the first at the bottom."""
    out = layers[0]
    for l in layers[1:]:
        out = over(l, out)
    return out


def sculpt(field, view=2.5, **kw):
    return drop(march(field, N, view, **kw))


def masked(img, d):
    m = render(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path d="{d}" fill="#fff"/></svg>', N)[..., 3]
    out = img.copy()
    out[..., 3] *= m
    return out


# ------------------------------------------------------------------------------------------------ props: tools, hands, arrows

def at(x, y, ang=0, k=1.0):
    return f"translate({x},{y}) rotate({ang}) scale({k})"


def paint_brush(v, x, y, ang=45, k=1.0, handle="silver", tip="gold"):
    """A round brush: its bristle tip at (x, y), the handle leaning by `ang`."""
    v.group(at(x, y, ang, k))
    v.shape("M-5.4,-26 L-3.6,-54 Q-3,-60 0,-60 Q3,-60 3.6,-54 L5.4,-26Z", handle, -60, -26)
    v.shape("M-5.6,-26 H5.6 L5.4,-20.5 H-5.4Z", "dark", -26, -20)
    v.shape("M-5.4,-20 H5.4 C9.6,-14 6.6,-6.5 0,0.6 C-6.6,-6.5 -9.6,-14 -5.4,-20Z", tip, -20, 0)
    v.end()


def arrow(v, x0, y0, x1, y1, w=7, tone="gold", head=2.1):
    """A solid arrow from (x0, y0) to its point at (x1, y1)."""
    a = math.atan2(y1 - y0, x1 - x0)
    L = math.hypot(x1 - x0, y1 - y0)
    h = w * head
    hl = h * 0.82
    c, s = math.cos(a), math.sin(a)
    pts = [(0, -w / 2), (L - hl, -w / 2), (L - hl, -h / 2), (L, 0), (L - hl, h / 2), (L - hl, w / 2), (0, w / 2)]
    pts = [(x0 + px * c - py * s, y0 + px * s + py * c) for px, py in pts]
    v.shape(poly(pts), tone, min(y0, y1) - 6, max(y0, y1) + 6, edge=min(1, w / 7))


def head(v, x, y, ang, k=1.0, tone="gold"):
    """An arrowhead with its point at (x, y), pointing along `ang` degrees (0 is right)."""
    v.group(at(x, y, ang, k))
    v.shape("M0,0 L-13,-9 V9Z", tone, -9, 9)
    v.end()


def sparkle(v, x, y, r, tone="gold"):
    q = r * 0.17
    glow = v.radial([(0, "#ffd98a", .75), (0.4, "#ffc35a", .25), (1, "#ffb84a", 0)], x, y, r * 1.05, units=True)
    v.add(f'<circle cx="{x}" cy="{y}" r="{r * 1.05}" fill="{glow}"/>')
    v.shape(f"M{x},{y - r} Q{x + q},{y - q} {x + r * .8},{y} Q{x + q},{y + q} {x},{y + r} Q{x - q},{y + q} {x - r * .8},{y} Q{x - q},{y - q} {x},{y - r}Z",
            tone, y - r, y + r, edge=.6)
    v.add(f'<circle cx="{x}" cy="{y}" r="{r * .16}" fill="#fff7e0"/>')


def pointing_hand(v, x, y, k=1.0, ang=0, tone="gold"):
    """A hand with one finger out; the fingertip is at (x, y)."""
    v.group(at(x, y, ang, k))
    d = ("M-1,2 C-2,-3 4,-6 7.5,-1 L18,17 C18.6,12 26,11 28,15 C30,11 36.5,11.4 38,16 C40.4,13.2 46,14.6 46.6,20 "
         "L48.6,37 C49.4,46 45,52 36,54.4 C28,56.4 22,54 16,48 L2,36.6 C-2.4,32.6 1.6,26.6 7,28.8 L13.4,32 Z")
    v.shape(d, tone, -4, 54)
    lo = TONES[tone][4]
    for q in ("M18,17 L20.6,25", "M28,15.4 L29.6,23.6", "M38,16.4 L39,24"):
        v.add(f'<path d="{q}" fill="none" stroke="{lo}" stroke-width="1.5" stroke-linecap="round" opacity=".65"/>')
    v.end()


def pinching_hand(v, x, y, k=1.0, tone="gold"):
    """A hand coming in from the right, thumb and finger meeting at (x, y)."""
    v.group(at(x, y, 0, k))
    back = "M-3,0 C-6,-8 -2,-22 6,-31 C12,-38 18,-41 26,-41 L48,-41 V-11 C40,-10 36,-4 30,1 C25,5 20,9 14,8.6 C11,8.4 10.4,4 12.4,0 C16,-6 22,-10 20.6,-15 C15,-17 10,-12 7.6,-6 C6,-1 4,2 1.4,2.6 C-1,3 -2.4,2 -3,0Z"
    v.shape(back, tone, -41, 8)
    lo = TONES[tone][4]
    v.add(f'<path d="M6,-31 C1,-24 0,-18 1,-13 M20.6,-15 C24,-17 27,-20 28,-24" fill="none" stroke="{lo}" stroke-width="1.5" stroke-linecap="round" opacity=".6"/>')
    v.end()


def wavy_grid(v, pull=(50, 60), amount=7, tone="dim", n=4, box_=(8, 14, 84, 74), w=1.7):
    """A mesh of thin wires bent toward a point."""
    x0, y0, bw, bh = box_

    def bend(x, y):
        dx, dy = pull[0] - x, pull[1] - y
        f = amount * math.exp(-(dx * dx + dy * dy) / 500)
        r = math.hypot(dx, dy) or 1
        return x + dx / r * f, y + dy / r * f
    ds = []
    for i in range(1, n + 1):
        for vert in (0, 1):
            pts = []
            for j in range(25):
                t, u = j / 24, i / (n + 1)
                p = (x0 + bw * u, y0 + bh * t) if vert else (x0 + bw * t, y0 + bh * u)
                pts.append(bend(*p))
            ds.append(poly(pts, False))
    v.line(" ".join(ds), w, tone, shadow=False)


# ------------------------------------------------------------------------------------------------ sculpted parts

g = lambda r, s: np.exp(-(r / s) ** 2)                                        # noqa: E731
up = lambda e0, e1, x: (lambda t: t * t * (3 - 2 * t))(np.clip((x - e0) / (e1 - e0), 0, 1))   # noqa: E731
CAM = dict(elev=30, azim=-24)


def block(height, view=2.35, gold=None, hx=0.86, hz=0.72, base=-0.5, centre=(0, -0.05, 0), **kw):
    """A slab of clay with the brush's effect on it; `gold(x, z)` marks where the brush added its form."""
    f = slab(height, hx, hz, base)
    mat = None
    if gold is not None:
        mat = lambda x, y, z: np.where(gold(x, z) & (y > height(x, z) - 0.05), GLD, SIL)   # noqa: E731
    kw = {**CAM, **kw}
    return sculpt(f, view, centre=centre, material=mat, **kw)


def stone(seed=3, n=11, r=0.8, k=0.09):
    """A facetted lump: planes spread over the sphere (jittered), rounded where they meet."""
    rnd = np.random.default_rng(seed)
    i = np.arange(n) + 0.5
    y, a = 1 - 2 * i / n, math.pi * (1 + 5 ** 0.5) * i
    s = np.sqrt(1 - y * y)
    d = np.stack([np.cos(a) * s, y, np.sin(a) * s], -1) + rnd.normal(size=(n, 3)) * 0.13
    d /= np.linalg.norm(d, axis=1, keepdims=True)
    o = r * (0.84 + 0.12 * rnd.random(n))

    def f(x, y, z):
        v = length(x, y, z) - r * 1.18
        for (a, b, c), q in zip(d, o):
            v = smax(v, a * x + b * y + c * z - q, k)
        return v
    return f


# ================================================================================================ BRUSHES

@brush("draw")
def _():
    ridge = lambda x, z: 0.42 * g(z - 0.3 * np.sin(2.3 * x), 0.2) * up(0.8, 0.3, np.abs(x))   # noqa: E731
    return block(ridge, gold=lambda x, z: ridge(x, z) > 0.15, view=2.15)


@brush("clay")
def _():
    # The sheet's Sculpt / Clay: a scoop worked into a block, and the brush in it.
    h = lambda x, z: 0.62 * up(0.1, -0.75, x) * up(-1.2, 0.0, 0.7 - np.abs(z)) - 0.34 * g(length(x + 0.02, z * 0.9 - 0.1), 0.42) + 0.1 * up(0.3, 0.8, x)   # noqa: E731
    a = block(h, view=2.3, azim=-14, elev=26, centre=(0, 0.12, 0))
    return put(a, vec(lambda v: paint_brush(v, 47, 64, 42, 1.02)))


@brush("clay_strips")
def _():
    strips = [(10, -0.4, 0.0), (-12, 0.36, 0.06), (24, 0.0, 0.15)]

    def f(x, y, z):
        d = slab(lambda a, b: 0 * a, 0.86, 0.72, -0.5)(x, y, z)
        for ang, o, h in strips:
            a, b = rot(x, z, ang)
            d = np.minimum(d, box(a, y - 0.05 - h, b - o, 0.68, 0.085, 0.19, 0.045))
        return d

    def mat(x, y, z):
        return np.where(y > 0.02, GLD, SIL)
    return sculpt(f, 2.15, centre=(0, -0.05, 0), material=mat, **CAM)


@brush("smooth")
def _():
    # Two soft waves, one laid over the other, and a drop of gold.
    wave = lambda x: 0.26 * np.cos(2.1 * (x + 0.72)) - 0.02    # noqa: E731
    lower = slab(lambda x, z: wave(x) * 0.95 - 0.05, 0.86, 0.5, -0.62)

    def f(x, y, z):
        top = smax(np.abs((y - wave(x) - 0.12) * 0.8) - 0.09, box(x, y, z + 0.16, 0.86, 2, 0.34, 0.03), 0.03)
        return np.minimum(lower(x, y, z), top)
    a = sculpt(f, 2.3, elev=18, azim=-12, centre=(0, -0.02, 0))

    def d(v):
        v.shape("M66,10 C74,24 80,31 80,39 A14,14 0 0 1 52,39 C52,31 58,24 66,10Z", "gold", 10, 53)
        v.add('<path d="M58.5,36 C58.5,31 61,27 63.6,23" fill="none" stroke="#fff6de" stroke-width="2.6" stroke-linecap="round" opacity=".85"/>')
    return put(a, vec(d))


@brush("inflate")
def _():
    def f(x, y, z):
        return smin(slab(lambda a, b: 0 * a, 0.86, 0.72, -0.5)(x, y, z), length(x, y - 0.2, z) - 0.46, 0.14)
    a = sculpt(f, 2.35, centre=(0, 0.06, 0), material=lambda x, y, z: np.where(length(x, y - 0.2, z) < 0.475, GLD, SIL) * (y > 0.06), **CAM)

    def d(v):
        arrow(v, 50, 21, 50, 4, 6)
        arrow(v, 27, 33, 13, 22, 6)
        arrow(v, 73, 33, 87, 22, 6)
    return put(a, vec(d))


def trowel(v, x, y, ang, k=1.0):
    """A palette knife, its working edge centred on (x, y)."""
    v.group(at(x, y, ang, k))
    v.shape("M-4,-34 L-4.8,-54 Q-5,-62 0,-62 Q5,-62 4.8,-54 L4,-34Z", "gold", -62, -34)
    v.shape("M-2.6,-34 H2.6 L3.6,-27 L15,-17 L12,3 L-12,3 L-15,-17 L-3.6,-27Z", "silver", -34, 3)
    v.end()


@brush("flatten")
def _():
    def f(x, y, z):
        d = smin(length(x + 0.3, y + 0.1, z) - 0.5, length(x - 0.42, (y + 0.32) * 1.2, z) - 0.42, 0.22)
        d = smin(d, length(x + 0.05, (y + 0.34) * 1.25, z - 0.3) - 0.42, 0.2)
        a, b = rot(x + 0.05, y, 38)
        return smax(smax(d, b - 0.2, 0.03), -(y + 0.62), 0.05)
    a = sculpt(f, 2.2, elev=22, azim=-10, centre=(0, 0, 0))
    return put(a, vec(lambda v: trowel(v, 45, 57, 42, 1.0)))


@brush("amplify")
def _():
    h = lambda x, z: 0.55 * g(length(x + 0.42, z), 0.24) + 0.55 * g(length(x - 0.46, z), 0.24) - 0.42 * g(length(x, z), 0.26)   # noqa: E731
    a = block(h, gold=lambda x, z: h(x, z) > 0.27, centre=(0, 0.02, 0))
    return put(a, vec(lambda v: (arrow(v, 29, 22, 29, 4, 6), arrow(v, 73, 27, 73, 9, 6), arrow(v, 50, 30, 50, 47, 6))))


@brush("scene_project")
def _():
    # A sheet settling onto a sphere: it takes the shape of what is under it.
    ball = lambda x, y, z: length(x, y + 0.34, z) - 0.42    # noqa: E731

    def f(x, y, z):
        h = np.maximum(-0.02 - 0.55 * up(0.3, 0.95, length(x, z)), np.sqrt(np.maximum(0.5 ** 2 - x * x - z * z, 0)) - 0.34)
        sheet = smax(np.abs(y - h) * 0.55 - 0.03, box(x, y, z, 0.86, 2, 0.72, 0.1), 0.03)
        return np.minimum(ball(x, y, z), sheet)
    a = sculpt(f, 2.35, elev=24, azim=-22, centre=(0, -0.12, 0), material=lambda x, y, z: np.where(ball(x, y, z) < 0.02, GLD, SIL))
    return put(a, vec(lambda v: (arrow(v, 25, 8, 25, 26, 6), arrow(v, 50, 4, 50, 22, 6), arrow(v, 75, 8, 75, 26, 6))))


@brush("pinch")
def _():
    def d(v):
        wavy_grid(v, (35, 68), 9, "steel", 4, (4, 16, 78, 78), 1.9)
        pinching_hand(v, 38, 62, 1.12)
    knob = march(lambda x, y, z: length(x, y, z) - 0.8 - 0.05 * np.sin(9 * x) * np.sin(9 * y + 1) * np.sin(9 * z), N, 12.5, centre=(1.9, 2.45, 0))
    return put(vec(d), knob)


def knife(v, x, y, ang, k=1.0):
    """A pointed carving blade with its tip at (x, y)."""
    v.group(at(x, y, ang, k))
    v.shape("M-5,-42 L-5.4,-60 Q-5,-67 0,-67 Q5,-67 5.4,-60 L5,-42Z", "gold", -67, -42)
    v.shape("M-4,-41.5 H4 L6.4,-24 L0,0 L-6.4,-24Z", "silver", -42, 0)
    v.add('<path d="M0,-38 V-3" stroke="#5d6b7f" stroke-width="1.6" opacity=".8"/>')
    v.end()


@brush("crease")
def _():
    def f(x, y, z):
        h = 0.62 - 1.05 * up(-0.95, 0.2, x) + 0.42 * up(0.16, 0.62, x) - 0.34 * up(0.6, 0.95, x)
        h = h - 0.12 * np.abs(z)
        return smax(box(x, y - 0.6, z, 0.86, 1.2, 0.5, 0.04), (y - h) * 0.62, 0.02)
    a = sculpt(f, 2.3, elev=26, azim=-16, centre=(0, 0.06, 0))
    return put(a, vec(lambda v: knife(v, 48, 72, 40, 0.98)))


@brush("layer")
def _():
    # One even layer, with a second begun on top.
    r = lambda x, z: length(x, z * 1.05)    # noqa: E731

    def f(x, y, z):
        d = slab(lambda a, b: 0 * a, 0.86, 0.72, -0.5)(x, y, z)
        d1 = smax(r(x, z) - 0.62, np.abs(y - 0.06) - 0.09, 0.03)
        d2 = smax(r(x, z) - 0.36, np.abs(y - 0.24) - 0.09, 0.03)
        return np.minimum(d, np.minimum(d1, d2))
    return sculpt(f, 2.15, centre=(0, -0.05, 0), material=lambda x, y, z: np.where(y > 0.152, GLD, SIL), **CAM)


@brush("grab")
def _():
    def d(v):
        v.line("M30,14 V88 M54,14 V88 M78,10 V50 M12,30 H90 M12,54 H90 M12,78 H50", 1.8, "dim", shadow=False)
        arrow(v, 40, 34, 40, 10, 6.4)
        arrow(v, 32, 42, 8, 42, 6.4)
        arrow(v, 48, 42, 72, 42, 6.4)
        arrow(v, 40, 50, 40, 74, 6.4)
        pointing_hand(v, 48, 50, 0.92)
    return vec(d)


@brush("snake_hook")
def _():
    pts = [(-0.5, -0.25, 0), (-0.46, 0.2, 0), (-0.2, 0.52, 0), (0.18, 0.6, 0), (0.46, 0.4, 0), (0.42, 0.12, 0), (0.2, 0.1, 0)]
    rad = [0.34, 0.27, 0.21, 0.165, 0.125, 0.085, 0.045]

    def horn(x, y, z):
        d = np.full_like(x, 9.0)
        for i in range(len(pts) - 1):
            d = smin(d, capsule(x, y, z, pts[i], pts[i + 1], rad[i], rad[i + 1]), 0.05)
        return d
    base = slab(lambda a, b: 0 * a, 0.86, 0.6, -0.55)
    f = lambda x, y, z: smin(base(x, y + 0.12, z), horn(x, y, z), 0.24)    # noqa: E731
    return sculpt(f, 2.3, elev=20, azim=-14, centre=(0, 0.05, 0), material=lambda x, y, z: np.where((x > 0.1) & (y > -0.02) | (y > 0.52), GLD, SIL))


@brush("topo_move")
def _():
    # Two fingers side by side: one moves, its neighbour stays.
    def f(x, y, z):
        d = slab(lambda a, b: 0 * a, 0.86, 0.55, -0.5)(x, y + 0.14, z)
        d = smin(d, capsule(x, y, z, (-0.4, -0.2, 0), (-0.4, 0.42, 0), 0.2), 0.08)
        return smin(d, capsule(x, y, z, (0.06, -0.2, 0), (0.3, 0.4, 0), 0.2), 0.08)
    a = sculpt(f, 2.3, elev=20, azim=-14, centre=(0, 0.0, 0), material=lambda x, y, z: np.where((x > -0.13) & (y > -0.05), GLD, SIL))
    return put(a, vec(lambda v: arrow(v, 72, 20, 95, 20, 6.4)))


@brush("kelvin_grab")
def _():
    # An elastic pull: the whole neighbourhood follows, in rings.
    r = lambda x, z: length(x, z)    # noqa: E731
    h = lambda x, z: 0.5 * g(r(x, z), 0.3) + 0.05 * np.cos(17 * r(x, z)) * up(0.25, 0.5, r(x, z))    # noqa: E731
    a = block(h, gold=lambda x, z: h(x, z) > 0.2, centre=(0, 0.04, 0))
    return put(a, vec(lambda v: arrow(v, 50, 27, 50, 3, 7)))


@brush("kelvin_twist")
def _():
    def h(x, z):
        r = length(x, z)
        a = np.arctan2(z, x) + 3.6 * np.exp(-r * 1.8)
        return (0.13 * np.cos(3 * a) + 0.06) * up(0.86, 0.45, r) * up(0.0, 0.18, r) + 0.1 * g(r, 0.2)
    a = block(h, gold=lambda x, z: h(x, z) > 0.09, centre=(0, 0.02, 0))

    def d(v):
        v.line("M24,30 C28,10 66,4 78,22", 6, "gold", 6, 32)
        head(v, 85, 35, 62, 1.15)
    return put(a, vec(d))


@brush("kelvin_scale")
def _():
    f0 = slab(lambda a, b: 0.36 * up(0.62, 0.3, length(a, b)), 0.86, 0.72, -0.5)
    a = sculpt(f0, 2.35, centre=(0, -0.02, 0), material=lambda x, y, z: np.where((length(x, z) < 0.45) & (y > 0.2), GLD, SIL), **CAM)
    return put(a, vec(lambda v: (arrow(v, 32, 24, 14, 10, 6), arrow(v, 68, 24, 86, 10, 6), arrow(v, 24, 58, 5, 68, 6), arrow(v, 76, 58, 95, 68, 6))))


@brush("curve_move")
def _():
    f = lambda x, y, z: box(x, y - 0.3 * np.cos(2.0 * x) + 0.12, z, 0.92, 0.15, 0.42, 0.06) * 0.8    # noqa: E731
    a = sculpt(f, 2.3, elev=26, azim=-16, centre=(0, 0.06, 0))

    def d(v):
        v.line("M10,55 C28,14 66,8 90,44", 4.4, "gold")
        for x, y in ((10, 55), (46, 24), (90, 44)):
            v.dot(x, y, 6.6, "silver")
    return put(a, vec(d))


def mask_face(v=None):
    """The sheet's mask: a face, half meshed, with the eyes masked out."""
    def f(x, y, z):
        d = length(x * 1.12, (y - 0.02) * (0.98 + 0.1 * (y < 0)), z * 1.25) - 0.93
        nose = capsule(x, y, z, (0, 0.22, 0.66), (0, -0.16, 0.78), 0.07, 0.12)
        d = smin(d, nose, 0.12)
        brow = length((np.abs(x) - 0.36) * 0.8, (y - 0.12) * 1.5, z - 0.72) - 0.3
        return smax(d, -brow, 0.16) * 0.8
    lum = march(f, N, 2.2, elev=4, azim=0, lines=lambda x, y, z: np.where(np.abs(x) < 0.012, 0.8, 0.0))

    def d(v):
        eyes = "M22,48 C26,38 40,38 45,49 C40,58 27,58 22,48Z M78,48 C74,38 60,38 55,49 C60,58 73,58 78,48Z"
        band = "M9,44 C14,28 38,26 50,40 C62,26 86,28 91,44 C92,62 66,72 50,57 C34,72 8,62 9,44Z"
        c = v.clip(band + " M50,8 V96 H4 V8Z")
        net = []
        for t in np.linspace(-1, 1, 11):
            net.append(f"M{50 + 42 * t:.1f},4 C{50 + 50 * t:.1f},34 {50 + 50 * t:.1f},66 {50 + 40 * t:.1f},98")
        for y in range(10, 98, 9):
            s = (y - 50) * 0.16
            net.append(f"M4,{y - s:.1f} Q50,{y + s:.1f} 96,{y - s:.1f}")
        half = v.clip("M0,0 H50 V46 H0Z")
        line = f'<path d="{" ".join(net)}" fill="none" stroke="#1d2838" stroke-width="1.5" opacity=".85"/>'
        v.add(f'<g clip-path="{half}">{line}</g><g clip-path="{v.clip(band)}">{line}</g>')
        v.add(f'<path d="{band}" fill="none" stroke="#1d2838" stroke-width="2"/><path d="{eyes}" fill="#141d2b" stroke="#0c1320" stroke-width="1"/>')
    over_ = vec(d)
    over_[..., 3] *= lum[..., 3]
    return put(drop(lum), over_)


@brush("mask")
def _():
    return mask_face()


@brush("paint")
def _():
    # A ball half washed in meadow colours.
    def mat(x, y, z):
        w = y + 0.16 * np.sin(5 * x + 1) + 0.12 * np.sin(9 * x)
        m = np.where(w > 0.32, VIO, np.where(w > 0.02, TEA, np.where(w > -0.24, GLD, SIL)))
        return m
    a = sculpt(lambda x, y, z: length(x + 0.12, y + 0.14, z) - 0.84, 2.3, elev=10, azim=0, material=mat, gloss=0.8)
    return put(a, vec(lambda v: paint_brush(v, 53, 52, 40, 1.0, "silver", "violet")))


@brush("paint_groups")
def _():
    f = stone(8, 13, 0.92, 0.12)
    return sculpt(f, 2.25, elev=16, azim=-20, material=lambda x, y, z: np.where(x + 0.2 * y > 0, np.where(y - 0.2 * x > 0, GLD, VIO), np.where(y - 0.2 * x > 0, TEA, GRN)),
                  lines=lambda x, y, z: np.maximum(np.abs(x + 0.2 * y) < 0.022, np.abs(y - 0.2 * x) < 0.022) * 0.9)


@brush("polish")
def _():
    a = sculpt(stone(4, 12, 0.8, 0.03), 2.2, elev=18, azim=-24, centre=(0.1, -0.12, 0), gloss=1.0)
    return put(a, vec(lambda v: sparkle(v, 73, 28, 25)))


@brush("planar_trim")
def _():
    n = np.array([0.34, 0.88, 0.33])
    n = n / np.linalg.norm(n)
    d0 = lambda x, y, z: n[0] * x + n[1] * y + n[2] * z - 0.16    # noqa: E731
    body = lambda x, y, z: length(x, y + 0.1, z) - 0.8    # noqa: E731
    a = sculpt(lambda x, y, z: smax(body(x, y, z), d0(x, y, z), 0.015), 2.3, elev=26, azim=-16, material=lambda x, y, z: np.where(d0(x, y, z) > -0.02, GLD, SIL), centre=(0, 0.02, 0))

    return put(a, vec(lambda v: (arrow(v, 36, 9, 72, 17, 6),)))


@brush("noise")
def _():
    h = lambda x, z: 0.12 * (np.sin(8 * x + 2 * z) * np.sin(7 * z - x) + 0.7 * np.sin(13 * x + 1) * np.sin(12 * z + 2 * x)) + 0.06    # noqa: E731
    return block(h, gold=lambda x, z: h(x, z) > 0.12, view=2.15)


@brush("sharp_crease")
def _():
    c = lambda x: 0.24 * np.sin(2.2 * x)    # noqa: E731
    h = lambda x, z: -0.3 * np.clip(1 - np.abs(z - c(x)) / 0.26, 0, 1) + 0.1 * np.exp(-((np.abs(z - c(x)) - 0.3) / 0.1) ** 2)    # noqa: E731
    return block(h, gold=lambda x, z: np.abs(z - c(x)) < 0.1, centre=(0, -0.12, 0), view=2.15, elev=44, azim=-34, slack=0.6, steps=150)


@brush("insert_primitive")
def _():
    def f(x, y, z):
        d = slab(lambda a, b: 0 * a, 0.86, 0.72, -0.5)(x, y, z)
        d = np.minimum(d, box(x + 0.38, y - 0.24, z + 0.1, 0.27, 0.27, 0.27, 0.04))
        return np.minimum(d, length(x - 0.4, y - 0.26, z + 0.02) - 0.3)
    a = sculpt(f, 2.35, centre=(0, 0.02, 0), material=lambda x, y, z: np.where((x > 0.05) & (y > 0.02), GLD, SIL), **CAM)
    return put(a, vec(lambda v: (v.line("M50,5 V27 M39,16 H61", 6.4, "gold"),)))


@brush("tube")
def _():
    P = [(-0.72, -0.5, 0), (-0.6, 0.1, 0.1), (-0.2, 0.42, 0), (0.2, 0.1, -0.1), (0.34, -0.3, 0), (0.7, -0.2, 0.1), (0.74, 0.4, 0)]
    fine = []
    for i in range(len(P) - 1):
        p0, p1, p2, p3 = (np.array(P[max(0, min(len(P) - 1, i + o))]) for o in (-1, 0, 1, 2))
        for t in np.linspace(0, 1, 5)[:-1]:
            fine.append(0.5 * (2 * p1 + (p2 - p0) * t + (2 * p0 - 5 * p1 + 4 * p2 - p3) * t * t + (3 * p1 - p0 - 3 * p2 + p3) * t ** 3))
    fine.append(np.array(P[-1]))

    def f(x, y, z):
        d = np.full_like(x, 9.0)
        for a, b in zip(fine, fine[1:]):
            d = smin(d, capsule(x, y, z, a, b, 0.17), 0.02)
        return d
    a = sculpt(f, 2.2, elev=12, azim=0)

    def d(v):
        for x, y in ((17, 72), (84, 33)):
            v.dot(x, y, 9.5, "gold")
    return put(a, vec(d))


@brush("plane_clip")
def _():
    # The part above the cutting plane is gone; only its outline is left.
    cut = lambda x, y, z: y - 0.55 * x - 0.02    # noqa: E731
    f = lambda x, y, z: smax(box(x, y, z, 0.62, 0.62, 0.62, 0.05), cut(x, y, z) * 0.87, 0.01)    # noqa: E731
    a = sculpt(f, 2.35, elev=26, azim=-30, material=lambda x, y, z: np.where(cut(x, y, z) > -0.03, GLD, SIL))
    return put(vec(lambda v: v.line("M22,60 V31 L58,12 L88,23 V28", 3, "dim", dash="5 5.4")), a, vec(lambda v: v.line("M3,71 L97,21", 4.4, "gold", dash="9 7")))


@brush("line_split")
def _():
    f = lambda x, y, z: np.minimum(box(x + 0.5, y, z, 0.36, 0.6, 0.5, 0.06), box(x - 0.5, y, z, 0.36, 0.6, 0.5, 0.06))    # noqa: E731
    a = sculpt(f, 2.45, elev=24, azim=-20, material=lambda x, y, z: np.where(x > 0, TEA, SIL))
    return put(a, vec(lambda v: v.line("M53,5 V95", 4.6, "gold", dash="9 7.5")))


@brush("cut_away")
def _():
    f = lambda x, y, z: smax(box(x, y, z, 0.8, 0.52, 0.52, 0.06), 0.62 - length(x - 0.62, y - 0.36), 0.02)    # noqa: E731
    a = sculpt(f, 2.35, elev=22, azim=-20, centre=(0, 0.02, 0), material=lambda x, y, z: np.where(0.66 - length(x - 0.62, y - 0.36) > 0, GLD, SIL))
    return put(a, vec(lambda v: v.line("M46,24 C44,10 60,4 74,7 C94,12 97,34 86,52", 4.2, "gold", dash="8 7")))


# ================================================================================================ SHAPES

@icon("sphere")
def _():
    def lines(x, y, z):
        a, b = rot(y, z, 24)
        lon = np.arctan2(x, b)
        r = np.sqrt(np.maximum(1 - (a / 0.86) ** 2, 1e-3))
        m = np.abs((lon / (math.pi / 6) + 0.5) % 1 - 0.5) * (math.pi / 6) * r
        lat = np.arcsin(np.clip(a / 0.86, -1, 1))
        n = np.abs((lat / 0.5 + 0.5) % 1 - 0.5) * 0.5
        return 1 - up(0.012, 0.034, np.minimum(m, n))
    return sculpt(lambda x, y, z: length(x, y, z) - 0.86, 2.0, elev=0, azim=0, lines=lines)


@icon("cube")
def _():
    return sculpt(lambda x, y, z: box(x, y, z, 0.58, 0.58, 0.58, 0.05), 2.12, elev=33, azim=-45, light=(-0.35, 0.9, 0.5), gloss=0.8)


def plane_grid(n=4, y=0.0):
    def lines(x, yy, z):
        m = [np.abs(((c / 1.44 + 0.5) * n + 0.5) % 1 - 0.5) * 1.44 / n for c in (x, z)]
        return 1 - up(0.01, 0.035, np.minimum(*m))
    return lines


@icon("plane")
def _():
    return sculpt(lambda x, y, z: box(x, y, z, 0.72, 0.03, 0.72, 0.02), 2.12, elev=34, azim=-45, lines=plane_grid())


@icon("cylinder")
def _():
    f = lambda x, y, z: smax(length(x, z) - 0.62, np.abs(y) - 0.72, 0.05)    # noqa: E731
    return sculpt(f, 2.1, elev=24, azim=0, light=(-0.7, 0.62, 0.5))


@icon("cone")
def _():
    f = lambda x, y, z: smax((length(x, z) - 0.42 * (0.78 - y)) * 0.9, -(y + 0.72), 0.05)    # noqa: E731
    return sculpt(f, 2.1, elev=18, azim=0)


@icon("torus")
def _():
    return sculpt(lambda x, y, z: length(length(x, z) - 0.6, y) - 0.27, 2.1, elev=38, azim=0)


@icon("human_male")
def _():
    a = bodies.torso("male", N, 0.60, 0.745, 2)
    a = masked(a, "M0,30 H100 V72 L92,88 L84,88 L74,64 L73,85 Q50,92 27,85 L26,64 L16,88 L8,88 L0,72Z M34,0 H66 V32 H34Z")
    head_ = march(lambda x, y, z: length(x * 1.34, y, z * 1.2) - 0.8, N, 6.9, elev=4, azim=0, centre=(0, -2.3, 0))
    return put(drop(put(a, head_)))


@icon("human_female")
def _():
    # A dressmaker's form: no head, arms or detail.
    a = bodies.torso("female", N, 0.54, 0.655, 9)
    return drop(masked(a, "M41,3 Q50,6 59,3 L60,12 C68,13 77,14 78,22 C79,28 74,31 70,34 L68,48 L78,72 L73,95 H53 L50,86 L47,95 H27 L22,72 L32,48 L30,34 C26,31 21,28 22,22 C23,14 32,13 40,12Z"))


@icon("flora")
def _():
    def d(v):
        v.shape("M20,84 C30,68 70,68 80,84Z", "silver", 66, 86)
        v.line("M50,76 C50,60 42,50 30,42 M50,78 C49,58 56,44 66,32", 6, "teal", 30, 80)
        v.shape("M10,30 C28,28 42,34 42,52 C42,56 41,58 40,60 C24,60 14,48 10,30Z", "teal", 28, 60)
        v.shape("M88,10 C92,34 80,54 58,54 C54,34 64,14 88,10Z", "gold", 10, 54)
        v.add('<path d="M16,34 C26,40 33,47 39,58 M82,16 C72,26 64,38 59,52" fill="none" stroke="#2b3a4c" stroke-width="2.2" opacity=".65" stroke-linecap="round"/>')
    return vec(d)


@icon("empty")
def _():
    def d(v):
        v.line("M12,26 V22 Q12,12 22,12 H26 M37,12 H46 M56,12 H64 M74,12 H78 Q88,12 88,22 V26 M88,37 V45 M88,56 V64 M88,74 V78 Q88,88 78,88 H74 M64,88 H56 M46,88 H37 M26,88 H22 Q12,88 12,78 V74 M12,64 V56 M12,45 V37", 5, "steel")
        v.line("M50,32 V68 M32,50 H68", 7, "silver")
    return vec(d)


# ================================================================================================ WORKSPACE

@icon("mirror")
def _():
    def d(v):
        v.shape("M8,14 L37,30 V70 L8,86Z", "silver", 14, 86, edge=1.3)
        v.shape("M92,14 L63,30 V70 L92,86Z", "silver", 14, 86, edge=1.3)
        v.line("M50,7 V93", 5, "gold", dash="7.5 9.6")
    return vec(d)


def sheets(lines_top, mats=(SIL, SIL, SIL)):
    def f(x, y, z):
        return np.minimum.reduce([box(x, y - o, z, 0.66, 0.025, 0.66, 0.02) for o in (0.34, 0.0, -0.34)])
    lum = [1.0, 0.72, 0.55]

    def lines(x, y, z):
        base = np.where(y > 0.2, 0.0, np.where(y > -0.17, 0.3, 0.5))
        return np.maximum(base, lines_top(x, y, z)) if lines_top else base
    return sculpt(f, 2.12, elev=30, azim=-45, lines=lines, ao=0.8)


@icon("levels")
def _():
    grid = plane_grid(4)
    coarse = plane_grid(2)
    return sheets(lambda x, y, z: np.where(y > 0.2, grid(x * 1.09, y, z * 1.09), np.where(y > -0.17, coarse(x * 1.09, y, z * 1.09) * 0.8, 0)))


@icon("layers")
def _():
    return sheets(None)


@icon("wireframe")
def _():
    def d(v):
        c = (50, 50)
        ring = lambda r, n, o, sq=1.0, cy=50: [(c[0] + r * math.sin(math.radians(o + 360 * i / n)), cy - sq * r * math.cos(math.radians(o + 360 * i / n))) for i in range(n)]   # noqa: E731
        out = ring(43, 8, 0)
        v.shape(poly(out), "dark", 6, 94, edge=.6)
        a, b = (36, 34), (64, 34)
        e, f_ = (31, 62), (69, 62)
        L = []
        seg = lambda p, q: L.append(f"M{p[0]:.1f},{p[1]:.1f}L{q[0]:.1f},{q[1]:.1f}")    # noqa: E731
        for p, q in ((a, b), (a, e), (b, f_), (e, f_), (out[0], a), (out[0], b), (out[7], a), (out[1], b), (out[6], a), (out[2], b), (out[6], e), (out[2], f_),
                     (out[5], e), (out[3], f_), (out[4], e), (out[4], f_)):
            seg(p, q)
        v.line(" ".join(L), 3, "steel", shadow=False)
        v.line(poly(out), 4, "silver", shadow=False)
    return vec(d)


@icon("shading")
def _():
    return sculpt(lambda x, y, z: length(x, y, z) - 0.86, 2.0, elev=0, azim=0, gloss=0.9)


@icon("floor")
def _():
    def d(v):
        n = 4
        L = []
        P = lambda u, w: (50 + (u - .5) * (58 + 34 * w), 26 + 50 * (w ** 1.15))    # noqa: E731
        for i in range(n + 1):
            a, b, c, e = P(i / n, 0), P(i / n, 1), P(0, i / n), P(1, i / n)
            L.append(f"M{a[0]:.1f},{a[1]:.1f}L{b[0]:.1f},{b[1]:.1f}M{c[0]:.1f},{c[1]:.1f}L{e[0]:.1f},{e[1]:.1f}")
        v.line(" ".join(L), 3.4, "silver", 14, 96)
    return vec(d)


def brackets(v, inset=10, leg=20, r=9, w=6, tone="silver", inward=False):
    a, b = inset, 100 - inset
    if inward:
        q = a + leg
        p = 100 - q
        v.line(f"M{a},{q} H{q - r + 4} Q{q},{q} {q},{q - r + 4} V{a} M{b},{q} H{p + r - 4} Q{p},{q} {p},{q - r + 4} V{a} "
               f"M{a},{p} H{q - r + 4} Q{q},{p} {q},{p + r - 4} V{b} M{b},{p} H{p + r - 4} Q{p},{p} {p},{p + r - 4} V{b}", w, tone)
    else:
        v.line(f"M{a},{a + leg} V{a + r} Q{a},{a} {a + r},{a} H{a + leg} M{b - leg},{a} H{b - r} Q{b},{a} {b},{a + r} V{a + leg} "
               f"M{b},{b - leg} V{b - r} Q{b},{b} {b - r},{b} H{b - leg} M{a + leg},{b} H{a + r} Q{a},{b} {a},{b - r} V{b - leg}", w, tone)


@icon("frame")
def _():
    lump = march(stone(5, 9, 0.86, 0.16), N, 3.1, elev=22, azim=-30, gloss=0.8)
    return put(vec(brackets), drop(lump, sd=4))


@icon("undo")
def _():
    return vec(lambda v: v.shape("M42,10 V28 C70,28 90,46 90,86 C82,66 68,57 42,58 V76 L7,43Z", "silver", 10, 86, edge=1.2))


@icon("redo")
def _():
    return vec(lambda v: v.shape("M58,10 V28 C30,28 10,46 10,86 C18,66 32,57 58,58 V76 L93,43Z", "silver", 10, 86, edge=1.2))


@icon("import")
def _():
    def d(v):
        v.line("M24,36 V22 Q24,12 34,12 H62 L86,34 V80 Q86,90 76,90 H34 Q24,90 24,80 V72", 6, "steel")
        v.line("M62,13 V34 H85", 5, "steel", shadow=False)
        arrow(v, 4, 54, 64, 54, 9.5)
    return vec(d)


@icon("export")
def _():
    def d(v):
        v.line("M36,24 H24 Q12,24 12,36 V78 Q12,90 24,90 H70 Q82,90 82,78 V68", 6.4, "steel")
        v.shape("M66,6 L96,32 L66,58 V44 C50,43 40,52 34,70 C32,42 44,22 66,20Z", "silver", 6, 70, edge=1.2)
    return vec(d)


@icon("save")
def _():
    def d(v):
        v.shape("M14,22 Q14,12 24,12 H70 L88,30 V78 Q88,88 78,88 H24 Q14,88 14,78Z", "silver", 12, 88)
        v.shape("M32,12 H64 V34 H32Z", "dark", 10, 36, edge=.7, shadow=False)
        v.shape("M50,16 H58 V30 H50Z", "gold", 14, 32, edge=.5, shadow=False)
        v.shape("M28,54 H74 V88 H28Z", "dark", 50, 90, edge=.7, shadow=False)
        v.line("M36,65 H66 M36,76 H58", 4, "steel", shadow=False)
    return vec(d)


@icon("open")
def _():
    def d(v):
        v.shape("M8,24 Q8,17 15,17 H36 L45,27 H82 Q89,27 89,34 V46 H8Z", "steel", 16, 50)
        v.shape("M8,84 L21,44 Q23,38 30,38 H92 Q98,38 96,45 L85,79 Q83,86 76,86 H12 Q7,86 8,84Z", "gold", 36, 88)
    return vec(d)


@icon("mask")
def _():
    return mask_face()


@icon("smooth")
def _():
    return BRUSHES["smooth"]()


@icon("sculpt")
def _():
    return BRUSHES["clay"]()


@icon("invert")
def _():
    # Raised turns into carved: an arrow bites into the block, another folds over it.
    def f(x, y, z):
        h = 0.5 - 1.05 * up(-0.8, 0.95, x)
        return smax(box(x, y + 0.1, z, 0.84, 0.72, 0.42, 0.04), (y - h) * 0.72, 0.03)
    a = sculpt(f, 2.3, elev=18, azim=-10, centre=(0.0, 0.12, 0))

    def d(v):
        arrow(v, 62, 38, 31, 72, 8.5, "dark", 2.4)
        v.line("M42,13 H70 Q80,13 80,23 V38", 8, "gold", 8, 70)
        head(v, 80, 62, 90, 1.5)
    return put(a, vec(d))


@icon("erase")
def _():
    h = lambda x, z: 0.02 - 0.42 * up(0.62, 0.3, np.abs(x + 0.05))    # noqa: E731
    a = sculpt(slab(h, 0.88, 0.45, -0.7), 2.3, elev=18, azim=-10, centre=(0, 0.12, 0))

    def d(v):
        v.group(at(44, 66, 40))
        v.shape("M-13,-58 Q-13,-62 -9,-62 H9 Q13,-62 13,-58 V-20 H-13Z", "silver", -62, -20)
        v.shape("M-13,-19 H13 V-4 Q13,0 9,0 H-9 Q-13,0 -13,-4Z", "gold", -20, 0)
        v.end()
    return put(a, vec(d))


# ---- view and navigation

@icon("ortho")
def _():
    def d(v):
        v.shape("M50,8 L87,29 V71 L50,92 L13,71 V29Z", "dark", 8, 92, edge=.6)
        v.line("M50,50 V91 M50,50 L14,29.5 M50,50 L86,29.5", 4.6, "steel", shadow=False)
        v.line("M50,8 L87,29 V71 L50,92 L13,71 V29Z", 5.4, "silver", shadow=False)
    return vec(d)


def eye(v, open_=True):
    lid = "M5,50 C20,24 80,24 95,50 C80,76 20,76 5,50Z"
    v.shape(lid, "dark", 26, 76, edge=.6)
    v.line(lid, 6, "silver", 20, 80, shadow=False)
    v.dot(50, 50, 14.5, "gold" if open_ else "steel")
    v.add('<circle cx="50" cy="50" r="6" fill="#141c29"/><circle cx="45.4" cy="45" r="2.8" fill="#fff" opacity=".9"/>')
    if not open_:
        v.line("M18,86 L82,14", 9.5, "dark", shadow=False)
        v.line("M18,86 L82,14", 6, "silver", shadow=False)


@icon("eye")
def _():
    return vec(eye)


@icon("eye_off")
def _():
    return vec(lambda v: eye(v, False))


@icon("groups")
def _():
    def d(v):
        for x, y, t in ((9, 9, "gold"), (53, 9, "teal"), (9, 53, "violet"), (53, 53, "green")):
            v.shape(f"M{x + 7},{y} H{x + 31} Q{x + 38},{y} {x + 38},{y + 7} V{y + 31} Q{x + 38},{y + 38} {x + 31},{y + 38} H{x + 7} Q{x},{y + 38} {x},{y + 31} V{y + 7} Q{x},{y} {x + 7},{y}Z", t, y - 2, y + 40)
    return vec(d)


@icon("help")
def _():
    def d(v):
        v.shape("M50,7 A43,43 0 1 1 49.9,7Z", "dark", 7, 93, edge=.6)
        v.line("M50,8 A42,42 0 1 1 49.9,8Z", 5.4, "silver", shadow=False)
        v.line("M36,40 C36,22 65,22 65,39 C65,50 50,50 50,61", 7.4, "gold", 24, 78, shadow=False)
        v.dot(50, 74, 4.8, "gold")
    return vec(d)


@icon("disc")
def _():
    f = lambda x, y, z: smax(length(x, z) - 0.8, np.abs(y) - 0.11, 0.06)    # noqa: E731
    return sculpt(f, 2.0, elev=40, azim=0, light=(-0.7, 0.62, 0.5))


@icon("spheres")
def _():
    def f(x, y, z):
        a = length(x + 0.34, y + 0.3, z) - 0.46
        b = length(x - 0.3, y - 0.16, z) - 0.33
        c = length(x - 0.58, y - 0.62, z) - 0.2
        return smin(smin(a, b, 0.12), c, 0.1)
    return sculpt(f, 2.0, elev=0, azim=0)


@icon("text")
def _():
    f = lambda x, y, z: smin(box(x, y - 0.56, z, 0.62, 0.17, 0.16, 0.07), box(x, y + 0.1, z, 0.17, 0.74, 0.16, 0.07), 0.04)    # noqa: E731
    return sculpt(f, 2.0, elev=8, azim=-24)


@icon("plus")
def _():
    return vec(lambda v: v.line("M50,17 V83 M17,50 H83", 10.5, "silver"))


@icon("orbit")
def _():
    def d(v):
        v.line("M15,56 C12,30 34,12 58,17 C66,19 72,22 77,28", 7.4, "silver", 8, 60)
        head(v, 90, 42, 52, 1.6, "silver")
        v.line("M85,44 C88,70 66,88 42,83 C34,81 28,78 23,72", 7.4, "silver", 40, 92)
        head(v, 10, 58, 232, 1.6, "silver")
        v.dot(50, 50, 10, "gold")
    return vec(d)


@icon("pan")
def _():
    # An open hand: take hold of the view and slide it.
    def d(v):
        v.shape("M29,52 V23 C29,14 41,14 41,23 V14 C41,5 53,5 53,14 V18 C53,9 65,9 65,18 V27 C65,19 76,19 76,28 V62 C76,82 66,94 50,94 C38,94 31,89 25,79 L9,54 C5,47 14,40 20,46Z", "silver", 6, 94, edge=1.1)
        v.add('<path d="M41,24 V46 M53,19 V45 M65,27 V47" stroke="#3c495c" stroke-width="2.6" stroke-linecap="round" opacity=".7"/>')
    return vec(d)


@icon("zoom")
def _():
    def d(v):
        v.line("M64,64 L88,88", 13, "gold", 55, 95)
        v.shape("M40,8 A32,32 0 1 1 39.9,8Z", "dark", 8, 72, edge=.6)
        v.line("M40,10 A30,30 0 1 1 39.9,10Z", 7.4, "silver", 4, 78, shadow=False)
        v.add('<path d="M22,36 C24,27 31,21 40,20" fill="none" stroke="#dfe7ef" stroke-width="4" stroke-linecap="round" opacity=".65"/>')
    return vec(d)


@icon("solo")
def _():
    def d(v):
        for x, y in ((17, 24), (83, 24), (17, 80), (83, 80)):
            v.dot(x, y, 10.5, "dim")
        v.dot(50, 51, 26, "gold")
    return vec(d)


@icon("transform")
def _():
    def d(v):
        q = "M50,4 L65,22 H55.5 V44.5 H78 V35 L96,50 L78,65 V55.5 H55.5 V78 H65 L50,96 L35,78 H44.5 V55.5 H22 V65 L4,50 L22,35 V44.5 H44.5 V22 H35Z"
        v.shape(q, "silver", 4, 96, edge=1.1)
        v.dot(50, 50, 8.5, "gold")
    return vec(d)


@icon("lens")
def _():
    def d(v):
        v.shape("M50,12 A40,40 0 1 1 49.9,12Z", "steel", 12, 92)
        v.shape("M50,22 A30,30 0 1 1 49.9,22Z", "dark", 22, 82, edge=.8, shadow=False)
        v.shape("M50,32 A20,20 0 1 1 49.9,32Z", "blue", 32, 72, shadow=False)
        v.add('<path d="M37,49 C38,42 43,38 49,37.4" fill="none" stroke="#fff" stroke-width="4" stroke-linecap="round" opacity=".85"/>')
        v.shape("M44,3 H56 L53,18 H47Z", "gold", 2, 20, edge=.8)
    return vec(d)


@icon("xray")
def _():
    # A solid seen through: the front is glass, what's inside shows.
    ball = march(lambda x, y, z: length(x, y, z) - 0.8, N, 4.2, elev=0, azim=0, material=lambda x, y, z: np.full_like(x, GLD, dtype=int))

    def back(v):
        v.shape("M50,7 L89,28 V72 L50,93 L11,72 V28Z", "dark", 7, 93, edge=.6)
        v.line("M50,93 V52 M12,28 L50,50 L88,28", 2.6, "dim", shadow=False, dash="4 5")

    def front(v):
        v.add('<path d="M50,7 L89,28 V72 L50,93 L11,72 V28Z" fill="#b9cbe0" opacity=".16"/>')
        v.line("M50,7 L89,28 V72 L50,93 L11,72 V28Z", 5, "silver", shadow=False)
    return put(vec(back), ball, vec(front))


@icon("paint_stroke")
def _():
    return vec(lambda v: paint_brush(v, 14, 88, 45, 1.72))


def panel(v, right):
    v.group("" if right else "translate(100,0) scale(-1,1)")
    v.shape("M8,24 Q8,14 18,14 H82 Q92,14 92,24 V76 Q92,86 82,86 H18 Q8,86 8,76Z", "dark", 14, 86, edge=.6)
    v.shape("M62,15 H82 Q91,15 91,24 V76 Q91,85 82,85 H62Z", "gold", 14, 86, shadow=False)
    v.line("M9,24 Q9,15 18,15 H82 Q91,15 91,24 V76 Q91,85 82,85 H18 Q9,85 9,76Z", 5.4, "silver", shadow=False)
    v.end()


@icon("panel_right")
def _():
    return vec(lambda v: panel(v, True))


@icon("panel_left")
def _():
    return vec(lambda v: panel(v, False))


def quads(v, faces=False, edges=False, points=False):
    P = lambda i, j: (12 + 34 * i + 8 * (1 - j / 2), 14 + 36 * j)    # noqa: E731
    if faces:
        v.shape(poly([P(1, 0), P(2, 0), P(2, 1), P(1, 1)]), "gold", 10, 54)
    L = []
    for k in range(3):
        a, b, c, e = P(k, 0), P(k, 2), P(0, k), P(2, k)
        L.append(f"M{a[0]},{a[1]}L{b[0]},{b[1]}M{c[0]},{c[1]}L{e[0]},{e[1]}")
    v.line(" ".join(L), 3.4, "steel", shadow=not faces)
    if edges:
        a, b = P(0, 1), P(2, 1)
        v.line(f"M{a[0]},{a[1]}L{b[0]},{b[1]}", 9, "gold")
    if points:
        for i in range(3):
            for j in range(3):
                v.dot(*P(i, j), 7.2, "silver" if faces and (i, j) not in ((1, 0), (2, 0), (1, 1), (2, 1)) else "gold")


@icon("mode_faces")
def _():
    return vec(lambda v: quads(v, faces=True))


@icon("mode_edges")
def _():
    return vec(lambda v: quads(v, edges=True))


@icon("mode_points")
def _():
    return vec(lambda v: quads(v, points=True))


@icon("mode_auto")
def _():
    return vec(lambda v: quads(v, faces=True, points=True))


# ---- selection

@icon("select_rectangle")
def _():
    def d(v):
        v.line("M12,22 H88 V78 H12Z", 6, "silver", dash="13.4 10", cap="butt")
        for x, y in ((12, 22), (88, 22), (12, 78), (88, 78)):
            v.dot(x, y, 7, "gold")
    return vec(d)


@icon("select_circle")
def _():
    return vec(lambda v: (v.line("M50,12 A38,38 0 1 1 49.9,12Z", 6, "silver", dash="14 9.9", cap="butt"), v.dot(50, 50, 7.5, "gold")))


@icon("select_ellipse")
def _():
    return vec(lambda v: (v.line("M50,24 A43,26 0 1 1 49.9,24Z", 6, "silver", dash="13 8.9", cap="butt"), v.dot(50, 50, 7.5, "gold")))


@icon("select_lasso")
def _():
    def d(v):
        v.line("M62,66 C96,58 98,18 58,12 C20,8 2,36 14,54 C22,66 44,70 62,66", 6, "silver", dash="13 8", cap="butt")
        v.line("M56,66 C60,76 66,80 78,90", 6.4, "gold")
        v.dot(60, 66, 8, "gold")
    return vec(d)


@icon("select_curve")
def _():
    def d(v):
        v.line("M12,76 C26,10 58,96 88,26", 6.6, "silver")
        v.dot(12, 76, 8.5, "gold")
        v.dot(88, 26, 8.5, "gold")
    return vec(d)


@icon("cut_line")
def _():
    def d(v):
        v.line("M14,80 L86,20", 6.4, "silver", dash="13 9", cap="butt")
        v.dot(14, 80, 8, "gold")
        v.dot(86, 20, 8, "gold")
    return vec(d)


# ---- the play bar

def tri(x, w):
    return f"M{x},20 Q{x},12 {x + 7},16 L{x + w - 3},46 Q{x + w + 1},50 {x + w - 3},54 L{x + 7},84 Q{x},88 {x},80Z"


def bar(x, w=13):
    return f"M{x + 3},14 H{x + w - 3} Q{x + w},14 {x + w},17 V83 Q{x + w},86 {x + w - 3},86 H{x + 3} Q{x},86 {x},83 V17 Q{x},14 {x + 3},14Z"


def flipped(fn):
    def d(v):
        v.group("translate(100,0) scale(-1,1)")
        fn(v)
        v.end()
    return d


@icon("play")
def _():
    return vec(lambda v: v.shape(tri(20, 68), "gold", 12, 88, edge=1.2))


@icon("pause")
def _():
    return vec(lambda v: (v.shape(bar(22, 20), "gold", 12, 88), v.shape(bar(58, 20), "gold", 12, 88)))


FWD = lambda v: (v.shape(tri(12, 52), "silver", 12, 88), v.shape(bar(73, 14), "silver", 12, 88))    # noqa: E731
LAST = lambda v: (v.shape(tri(3, 40), "silver", 12, 88), v.shape(tri(42, 40), "silver", 12, 88), v.shape(bar(84, 12), "silver", 12, 88))    # noqa: E731


@icon("step_forward")
def _():
    return vec(FWD)


@icon("step_back")
def _():
    return vec(flipped(FWD))


@icon("last_frame")
def _():
    return vec(LAST)


@icon("first_frame")
def _():
    return vec(flipped(LAST))


@icon("stop")
def _():
    return vec(lambda v: v.shape("M19,26 Q19,19 26,19 H74 Q81,19 81,26 V74 Q81,81 74,81 H26 Q19,81 19,74Z", "silver", 18, 82, edge=1.2))


@icon("loop")
def _():
    def d(v):
        v.line("M20,54 V46 Q20,28 38,28 H70", 8, "silver", 18, 60)
        head(v, 90, 28, 0, 1.5, "silver")
        v.line("M80,46 V54 Q80,72 62,72 H30", 8, "silver", 40, 84)
        head(v, 10, 72, 180, 1.5, "silver")
    return vec(d)


@icon("gear")
def _():
    def d(v):
        pts = []
        for i in range(8):
            for a, r in ((-15, 33), (-10, 44), (10, 44), (15, 33)):
                t = math.radians(i * 45 + a)
                pts.append((50 + r * math.cos(t), 50 + r * math.sin(t)))
        v.shape(poly(pts), "silver", 6, 94, edge=1.1)
        v.shape("M50,33 A17,17 0 1 1 49.9,33Z", "dark", 33, 67, edge=.6, shadow=False)
        v.dot(50, 50, 8.5, "gold")
    return vec(d)


@icon("live")
def _():
    def d(v):
        v.line("M30,28 C18,40 18,60 30,72 M70,28 C82,40 82,60 70,72", 6.6, "silver")
        v.line("M17,14 C-3,34 -3,66 17,86 M83,14 C103,34 103,66 83,86", 6.6, "steel")
        v.dot(50, 50, 12.5, "gold")
    return vec(d)


def small_eye(v, open_):
    v.group("translate(50,50) scale(.56) translate(-50,-50)")
    eye(v, open_)
    v.end()


@icon("hide_ui")
def _():
    return vec(lambda v: (brackets(v, 8, 20, 8, 6.4), small_eye(v, True)))


@icon("show_ui")
def _():
    return vec(lambda v: (brackets(v, 8, 18, 8, 6.4, inward=True), small_eye(v, False)))


# ---- controls

@icon("handle")
def _():
    """The slider's sculpted handle: a lump of clay wrapped in its mesh."""
    def f(x, y, z):
        return smin(length((x + 0.22) * 1.05, y + 0.06, z) - 0.62, length((x - 0.34) * 1.15, (y - 0.08) * 0.92, z) - 0.62, 0.16)

    def lines(x, y, z):
        a = np.abs(((x + 0.18 * y) * 3.1 + 0.5) % 1 - 0.5) / 3.1
        b = np.abs(((y - 0.22 * x) * 3.1 + 0.5) % 1 - 0.5) / 3.1
        return (1 - up(0.012, 0.04, np.minimum(a, b))) * 0.8
    return sculpt(f, 2.1, elev=0, azim=0, lines=lines)
