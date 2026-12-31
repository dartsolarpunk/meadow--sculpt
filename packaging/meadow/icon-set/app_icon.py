"""The Meadow Sculpt app icon, drawn as vectors: a brushed silver M with a gold leaf over a sculpted meadow.

Redrawn from DART Meadow's own icon sheet (Dec 30, 2026). Scene units: the icon square is 0..1000; the meadow is drawn
out to -260..1260 so the same art fills Android's adaptive background layer.
"""
from svgkit import Svg, math, poly, random

SQUARE = (0, 0, 1000, 1000)
ADAPTIVE = (-250, -250, 1500, 1500)       # 108 dp layer, the middle 72 dp is the icon square

# The M, in scene units: an italic, geometric capital with square-cut feet.
M = [(290, 674), (357, 352), (448, 352), (487, 553), (605, 352), (695, 352), (634, 674), (557, 674), (596, 489),
     (493, 674), (434, 674), (398, 489), (368, 674)]
LEAF_BASE, LEAF_TIP = (690, 364), (869, 130)
LEAF_LEFT = "C 668,308 684,236 742,190 C 786,156 838,142 869,130"
LEAF_RIGHT = "C 874,192 868,254 822,312 C 788,352 738,356 690,364"
LEAF = f"M690,364 {LEAF_LEFT} {LEAF_RIGHT} Z"
LEAF_RIB = "M688,368 C 724,316 796,226 869,130"

BLEED, EAST = 1300, 2600


def lit(s, d, fill, rim, rim_op=0.8, rim_w=16, shade="#0c2f38", shade_op=0.55, shadow=26, clip=None):
    """A sculpted form: a soft shadow behind it, its fill, a lit upper edge and a shaded lower one, inside its outline."""
    c = s.clip(d)
    outer = f' clip-path="{clip}"' if clip else ""
    s.add(f"<g{outer}>")
    if shadow:
        s.add(f'<path d="{d}" fill="#04161f" opacity=".6" filter="{s.blur(shadow * 0.5)}" transform="translate(0,-{shadow * 0.25})"/>')
    s.add(f'<path d="{d}" fill="{fill}"/><g clip-path="{c}">'
          f'<path d="{d}" fill="none" stroke="{shade}" stroke-width="{rim_w * 3.2}" opacity="{shade_op}" '
          f'filter="{s.blur(rim_w * 0.9)}" transform="translate(0,-{rim_w * 0.2})"/>'
          f'<path d="{d}" fill="none" stroke="{rim}" stroke-width="{rim_w}" opacity="{rim_op}" '
          f'filter="{s.blur(rim_w * 0.33)}" transform="translate(0,{rim_w * 0.42})"/></g></g>')
    return c


def blade_path(x0, y0, x1, y1, w, bend):
    """A grass blade: a sickle from a root (x0, y0), about w wide, to a point at (x1, y1); it bulges by `bend`."""
    dx, dy = x1 - x0, y1 - y0
    k = math.hypot(dx, dy) or 1
    nx, ny = -dy / k, dx / k                     # to the right of the direction of growth
    if nx * bend + ny * bend * 0.2 < 0:
        nx, ny = -nx, -ny
    q = abs(bend) * 1.5
    def at(t, off):
        return x0 + dx * t + nx * off, y0 + dy * t + ny * off
    o1, o2 = at(0.3, q + w * 0.85), at(0.72, q * 0.8 + w * 0.6)
    i1, i2 = at(0.34, q - w * 0.35), at(0.7, q * 0.6 - w * 0.3)
    m1, m2 = at(0.32, q + w * 0.25), at(0.71, q * 0.7 + w * 0.15)
    a, b = at(0, w * 0.42), at(0, -w * 0.42)
    f = lambda *p: " ".join(f"{x:.1f},{y:.1f}" for x, y in p)
    return (f"M{f(a)} C{f(o1, o2, (x1, y1))} C{f(i2, i1, b)}Z", f"M{x0:.1f},{y0:.1f} C{f(m1, m2, (x1, y1))}",
            f"M{x0:.1f},{y0:.1f} C{f(m1, m2, (x1, y1))} C{f(i2, i1, b)}Z")


def blade(s, x0, y0, x1, y1, w=17, bend=0, top="#a9c95c", mid="#4d8a48", root="#1c5a50"):
    d, rib, inner = blade_path(x0, y0, x1, y1, w * 1.25, bend or 0.01)
    g = s.grad([(0, top), (0.4, mid), (1, root)], x1, y1, x0, y0, units=True)
    s.add(f'<path d="{d}" fill="#06232a" opacity=".42" transform="translate(4,6)"/><path d="{d}" fill="{g}"/>'
          f'<path d="{inner}" fill="#0c3f3a" opacity=".32"/>'
          f'<path d="{d}" fill="none" stroke="#d9ee94" stroke-width="{w * 0.1:.1f}" opacity=".28"/>')


def stem(s, d, w=13, top="#8cbf4d", root="#2b6f47", y0=0, y1=1000):
    g = s.grad([(0, top), (1, root)], 0, y0, 0, y1, units=True)
    s.add(f'<path d="{d}" fill="none" stroke="#06232a" stroke-width="{w}" opacity=".4" stroke-linecap="round" transform="translate(5,4)"/>'
          f'<path d="{d}" fill="none" stroke="{g}" stroke-width="{w}" stroke-linecap="round"/>'
          f'<path d="{d}" fill="none" stroke="#d8f08e" stroke-width="{w * 0.22:.1f}" opacity=".55" stroke-linecap="round" transform="translate({-w * 0.22:.1f},0)"/>')


PURPLE = ("#c9a4ea", "#a276d2", "#74499f", "#432a70")
YELLOW = ("#ffd98a", "#f3b54a", "#d48a26", "#8e540f")


def flower(s, cx, cy, r, colours=PURPLE, n=7, rot=0.0, heart=("#ffd676", "#e89a2c", "#b0651a")):
    """Rounded, sculpted petals around a domed heart."""
    hi, c, lo, edge = colours
    g = s.radial([(0, hi), (0.5, c), (1, lo)], 0.5, 0.36, 0.72, 0.42, 0.24)
    s.add(f'<g transform="translate({cx},{cy})"><g opacity=".5" filter="{s.blur(r * 0.07)}" transform="translate({r * 0.07:.1f},{r * 0.12:.1f})">')
    W = r * 0.236
    petal = (f"M0,{-r * 0.12:.1f} C{-W * 0.75:.1f},{-r * 0.3:.1f} {-W * 1.12:.1f},{-r * 0.5:.1f} {-W * 1.06:.1f},{-r * 0.72:.1f} "
             f"C{-W:.1f},{-r * 0.93:.1f} {-W * 0.5:.1f},{-r:.1f} 0,{-r:.1f} C{W * 0.5:.1f},{-r:.1f} {W:.1f},{-r * 0.93:.1f} {W * 1.06:.1f},{-r * 0.72:.1f} "
             f"C{W * 1.12:.1f},{-r * 0.5:.1f} {W * 0.75:.1f},{-r * 0.3:.1f} 0,{-r * 0.12:.1f}Z")
    turns = [rot + 360 * i / n for i in range(n)]
    for t in turns:
        s.add(f'<path d="{petal}" fill="#04161f" transform="rotate({t:.1f})"/>')
    s.add("</g>")
    for t in turns[1:] + turns[:1]:
        s.add(f'<g transform="rotate({t:.1f})"><path d="{petal}" fill="{g}" stroke="{edge}" stroke-width="{r * 0.03:.1f}" stroke-opacity=".6"/>'
              f'<path d="M0,{-r * 0.34:.1f}L0,{-r * 0.62:.1f}" stroke="{lo}" stroke-width="{r * 0.03:.1f}" opacity=".35" stroke-linecap="round"/></g>')
    # Light from the upper left: a soft sheen over the petals that face it.
    sheen = s.radial([(0, "#ffffff", 0.34), (0.6, "#ffffff", 0.05), (1, "#ffffff", 0)], 0.3, 0.26, 0.55)
    for t in turns:
        s.add(f'<path d="{petal}" fill="{sheen}" transform="rotate({t:.1f}) scale(.94)"/>')
    hg = s.radial([(0, heart[0]), (0.55, heart[1]), (1, heart[2])], 0.5, 0.5, 0.55, 0.36, 0.3)
    s.add(f'<circle r="{r * 0.31:.1f}" fill="{lo}" opacity=".55"/><circle r="{r * 0.27:.1f}" fill="{hg}"/>')
    rnd = random.Random(int(cx * 7 + cy))
    for _ in range(9):
        a, q = rnd.random() * 6.28, r * 0.2 * rnd.random() ** 0.5
        s.add(f'<circle cx="{q * math.cos(a):.1f}" cy="{q * math.sin(a):.1f}" r="{r * 0.022:.1f}" fill="#8a4c10" opacity=".28"/>')
    s.add("</g>")


def bud(s, x, y, w, h, tilt, colours=PURPLE, green=False):
    """A closed bud: a pointed drop with two folded petals."""
    hi, c, lo, edge = ("#b7dc62", "#6fae48", "#36793f", "#1c5038") if green else colours
    g = s.grad([(0, hi), (0.5, c), (1, lo)], 0, 0, 1, 0.6)
    d = f"M0,{h / 2} C{-w * 0.75},{h * 0.36} {-w * 0.5},{-h * 0.2} 0,{-h / 2} C{w * 0.5},{-h * 0.2} {w * 0.75},{h * 0.36} 0,{h / 2}Z"
    fold = f"M{-w * 0.1},{h * 0.44} C{-w * 0.2},{h * 0.1} {-w * 0.02},{-h * 0.2} 0,{-h * 0.44}"
    s.add(f'<g transform="translate({x},{y}) rotate({tilt})"><path d="{d}" fill="#04161f" opacity=".45" transform="translate(5,5)"/>'
          f'<path d="{d}" fill="{g}" stroke="{edge}" stroke-width="2" stroke-opacity=".6"/><path d="{fold}" fill="none" stroke="{edge}" stroke-width="2.6" opacity=".75"/>'
          f'<path d="{fold}" fill="none" stroke="{hi}" stroke-width="2.4" opacity=".7" transform="translate({-w * 0.17},0)"/></g>')


FAR_L = f"M-{BLEED},560 C-700,430 -300,430 0,464 C98,450 230,474 332,520 C392,548 470,640 520,720 L520,{BLEED} L-{BLEED},{BLEED}Z"
FAR_R = f"M470,720 C560,640 640,560 742,506 C830,466 930,452 1000,466 C1200,440 1400,420 {EAST},460 L{EAST},{BLEED} L470,{BLEED}Z"
NEAR_L = (f"M-{BLEED},560 C-500,560 -200,630 0,622 C96,606 200,620 262,664 C344,722 440,770 498,806 "
          "C530,828 512,856 452,874 C388,894 330,930 306,1000 "
          f"C290,1050 270,1160 250,{BLEED} L-{BLEED},{BLEED}Z")
NEAR_R = (f"M{EAST},540 C1300,520 1140,580 1000,570 C912,560 820,582 728,630 C640,676 524,706 498,738 "
          "C500,766 580,782 632,812 C676,838 668,874 624,906 C584,934 560,966 562,1000 "
          f"C566,1060 610,1180 640,{BLEED} L{EAST},{BLEED}Z")
ROAD = (f"M560,694 C500,706 440,728 424,768 C440,800 520,820 516,858 C500,896 380,890 300,1000 C250,1090 230,1180 180,{BLEED} "
        f"L690,{BLEED} C640,1160 570,1100 566,1000 C566,960 610,930 650,890 C690,846 650,810 600,790 C540,770 500,756 500,736 C520,716 556,706 560,694Z")
ROCK = (f"M700,{BLEED} C716,1120 736,1040 760,988 C790,922 836,868 902,862 C950,856 962,808 1000,788 C1100,740 1260,760 {EAST},700 "
        f"L{EAST},{BLEED}Z")


def flecks(s, clip, seed, n, box, colour="#d3ec8f", size=(16, 44), slope=lambda x: 0.35, op=0.5):
    """Short carved strokes: where the sculptor's loop tool lifted the clay."""
    rnd = random.Random(seed)
    s.add(f'<g clip-path="{clip}" fill="none" stroke-linecap="round">')
    for _ in range(n):
        x, y = box[0] + rnd.random() * box[2], box[1] + rnd.random() * box[3]
        L = size[0] + rnd.random() * (size[1] - size[0])
        a = math.atan(slope(x)) + (rnd.random() - 0.5) * 0.3
        dx, dy = L * math.cos(a), L * math.sin(a)
        w = 2 + rnd.random() * 4
        s.add(f'<path d="M{x:.0f},{y:.0f}q{dx * 0.5 - dy * 0.12:.1f},{dy * 0.5 + dx * 0.12:.1f} {dx:.1f},{dy:.1f}" stroke="{colour}" stroke-width="{w:.1f}" opacity="{op * (0.4 + 0.6 * rnd.random()):.2f}"/>')
    s.add("</g>")


def tuft(s, x, y, k=1.0, n=5, **kw):
    """A small fan of short blades."""
    for i in range(n):
        t = (i - (n - 1) / 2) / max(1, (n - 1) / 2)
        x0, x1, y1 = x + t * 15 * k, x + t * 46 * k, y - (50 - 22 * abs(t)) * k
        d, _, _ = blade_path(x0, y, x1, y1, 9 * k, -t * 6 * k or 0.01)
        s.add(f'<path d="{d}" fill="{s.grad([(0, kw["top"]), (0.6, "#7fae52"), (1, "#4f8a48", 0.2)], x1, y1, x0, y, units=True)}"/>')


def background(s, wide=False):
    """Sky, far hills, the winding road, the near hills, the rock and everything that grows on them."""
    B = EAST
    s.add(f'<rect x="-{BLEED}" y="-{BLEED}" width="{2 * B}" height="{2 * B}" fill="{s.grad([(0, "#2c5568"), (0.35, "#2a4a68"), (0.75, "#243f5e"), (1, "#1f3a55")], 0, -250, 0, 700, units=True)}"/>')
    for c, x, y, r, o in (("#33756f", 190, 130, 620, 0.8), ("#40307a", 1060, 400, 540, 0.9), ("#2b4d74", 560, 330, 420, 0.4)):
        g = s.radial([(0, c, o), (0.45, c, o * 0.55), (1, c, 0)], x, y, r, units=True)
        s.add(f'<rect x="-{BLEED}" y="-{BLEED}" width="{2 * B}" height="{2 * B}" fill="{g}"/>')
    # Far hills, with long combed grooves.
    far = s.grad([(0, "#2f8590"), (0.35, "#1f6170"), (1, "#123f50")], 0, 450, 0, 780, units=True)
    far2 = s.grad([(0, "#34828f"), (0.35, "#215f73"), (1, "#123f50")], 0, 450, 0, 760, units=True)
    for d, f, lines in ((FAR_R, far2, [(20, .34), (52, .28), (88, .22), (128, .18), (172, .14)]),
                        (FAR_L, far, [(20, .34), (50, .28), (84, .24), (122, .18), (166, .14)])):
        c = lit(s, d, f, "#63b4ba", 0.4, 9, shade_op=0.35, shadow=20)
        s.add(f'<g clip-path="{c}" fill="none" stroke-linecap="round">')
        for k, (dy, o) in enumerate(lines):
            dash = f'{150 + 70 * k} {40 + 30 * k} {60 + 20 * k} {90 + 10 * k}'
            s.add(f'<path d="{d}" stroke="#0c3543" stroke-width="7" opacity="{o * .8:.2f}" stroke-dasharray="{dash}" transform="translate(0,{dy})" filter="{s.blur(1.6)}"/>'
                  f'<path d="{d}" stroke="#6cc3c4" stroke-width="3" opacity="{o * .7:.2f}" stroke-dasharray="{dash}" transform="translate(4,{dy + 6})" filter="{s.blur(.8)}"/>')
        s.add("</g>")
    # The hollow the road comes out of.
    hollow = s.radial([(0, "#2c6b4f"), (0.5, "#17504b", 0.95), (1, "#123f50", 0)], 520, 760, 260, units=True)
    s.add(f'<ellipse cx="500" cy="770" rx="300" ry="130" fill="{hollow}"/>')
    # Road: packed clay with the marks of the loop tool along it.
    road = s.grad([(0, "#96604a"), (0.35, "#b47c58"), (0.7, "#a06a4a"), (1, "#80503a")], 0, 700, 0, 1000, units=True)
    c = s.clip(ROAD)
    s.add(f'<path d="{ROAD}" fill="{road}"/><g clip-path="{c}" fill="none" stroke-linecap="round">')
    mid = [((560, 700), (500, 716), (446, 742), (450, 768)), ((450, 768), (470, 800), (590, 806), (590, 858)),
           ((590, 858), (586, 908), (440, 920), (400, 1010)), ((400, 1010), (370, 1090), (400, 1180), (390, 1300))]
    rnd = random.Random(12)
    for i in range(-5, 6):
        t = i / 5 + (rnd.random() - .5) * .12
        segs = []
        for a, b, c1, d1 in mid:
            pts = []
            for (px, py), wide in zip((a, b, c1, d1), (0, 0, 0, 0)):
                w = 14 + max(0.0, (py - 700)) * 0.36
                pts.append((px + t * w, py + t * 5))
            segs.append(pts)
        d = f"M{segs[0][0][0]:.0f},{segs[0][0][1]:.0f}" + "".join(
            f"C{q[1][0]:.0f},{q[1][1]:.0f} {q[2][0]:.0f},{q[2][1]:.0f} {q[3][0]:.0f},{q[3][1]:.0f}" for q in segs)
        dash = f'{260 + rnd.random() * 420:.0f} {24 + rnd.random() * 50:.0f} {160 + rnd.random() * 220:.0f} {24 + rnd.random() * 40:.0f}'
        w = 4 + rnd.random() * 6
        s.add(f'<path d="{d}" stroke="#6b3a27" stroke-width="{w + 3:.1f}" opacity=".4" stroke-dasharray="{dash}" filter="{s.blur(1.8)}" transform="translate(5,3)"/>'
              f'<path d="{d}" stroke="#e3b28a" stroke-width="{w * .72:.1f}" opacity=".62" stroke-dasharray="{dash}" filter="{s.blur(.7)}"/>')
    s.add(f'<path d="{ROAD}" stroke="#3a1c14" stroke-width="34" opacity=".55" filter="{s.blur(11)}"/></g>')
    # Near hills.
    gl = s.grad([(0, "#84a848"), (0.18, "#5f8f42"), (0.5, "#386f42"), (0.8, "#23594e"), (1, "#1a4d55")], 0, 610, 0, 1010, units=True)
    gr = s.grad([(0, "#8cb04a"), (0.2, "#669644"), (0.58, "#3b7444"), (0.88, "#23594e"), (1, "#1a4d55")], 0, 570, 0, 1010, units=True)
    # Slim plants stand behind the near hills' crests.
    for a in ((150, 640, 88, 432, 14, 10), (118, 640, 22, 498, 22, 22), (140, 640, 66, 480, 18, 14), (172, 640, 236, 520, 20, -22),
              (196, 650, 240, 566, 16, -14), (214, 655, 262, 594, 14, -10), (96, 640, 44, 560, 14, 12)):
        blade(s, *a)
    stem(s, "M126,640 C126,560 138,480 162,376", 13, y0=376, y1=640)
    stem(s, "M118,640 C124,560 116,490 96,420", 11, y0=420, y1=640)
    stem(s, "M136,640 C144,560 166,480 214,452", 11, y0=452, y1=640)
    bud(s, 78, 388, 46, 92, -24, green=True)
    bud(s, 232, 432, 40, 76, 58)
    flower(s, 194, 300, 84, PURPLE, 7, 0)
    for a in ((888, 590, 846, 500, 18, 16), (836, 600, 750, 462, 19, 26), (806, 606, 748, 536, 15, 16), (770, 616, 706, 560, 13, 12),
              (906, 580, 972, 418, 21, -28), (926, 578, 972, 486, 16, -14), (862, 592, 808, 494, 14, 14), (880, 590, 880, 498, 15, 0)):
        blade(s, *a)
    stem(s, "M872,590 C872,530 862,480 840,446", 12, y0=440, y1=590)
    stem(s, "M900,585 C896,520 896,460 906,396", 13, y0=390, y1=585)
    bud(s, 826, 424, 38, 62, -24)
    bud(s, 902, 360, 42, 90, -4)
    if wide:
        for a in ((-430, 670, -520, 480, 22, 22), (-410, 670, -430, 430, 20, 12), (-380, 670, -300, 500, 22, -24), (-350, 675, -262, 560, 16, -14),
                  (1330, 586, 1250, 420, 20, 22), (1360, 586, 1360, 380, 20, 6), (1390, 586, 1480, 430, 21, -24), (1420, 590, 1530, 500, 16, -14)):
            blade(s, *a)
        stem(s, "M-402,660 C-404,560 -396,470 -388,390", 12, y0=390, y1=660)
        bud(s, -386, 356, 40, 84, 6)
    cl = lit(s, NEAR_L, gl, "#c6da7c", 0.62, 11, shadow=34)
    flecks(s, cl, 5, 46, (-240, 640, 700, 330), slope=lambda x: 0.55 if x > 200 else 0.1)
    flecks(s, cl, 6, 34, (-240, 660, 700, 330), "#14483f", slope=lambda x: 0.55 if x > 200 else 0.1, op=0.45)
    cr = lit(s, NEAR_R, gr, "#cbde80", 0.62, 11, shadow=34)
    flecks(s, cr, 8, 46, (520, 600, 760, 380), slope=lambda x: -0.5 if x < 880 else 0.05)
    flecks(s, cr, 9, 34, (520, 620, 760, 380), "#14483f", slope=lambda x: -0.5 if x < 880 else 0.05, op=0.45)
    tuft(s, 432, 856, 1.1, 5, top="#c3e067")
    tuft(s, 598, 754, 1.1, 5, top="#c3e067")
    tuft(s, 640, 984, 1.05, 5, top="#a8d272")
    # The rock pool: combed stone in blue.
    gk = s.grad([(0, "#3f8fa6"), (0.3, "#2e6a90"), (0.75, "#2a4a7c"), (1, "#22386a")], 0, 780, 0, 1010, units=True)
    # Orange-yellow flowers on the right, purple ones on the left.
    for a in ((862, 860, 806, 716, 21, 20), (900, 850, 960, 738, 21, -26), (780, 880, 694, 810, 20, 16), (800, 880, 816, 780, 17, -6),
              (736, 960, 684, 858, 20, 22), (724, 966, 670, 900, 16, 14), (752, 950, 736, 850, 15, 4)):
        blade(s, *a, root="#1b5b58")
    stem(s, "M872,866 C872,820 876,770 874,700", 12, y0=690, y1=870)
    stem(s, "M778,884 C780,850 772,810 764,778", 11, y0=770, y1=890)
    flower(s, 874, 658, 66, YELLOW, 7, 354, ("#ffc85a", "#e08a1e", "#a8560e"))
    flower(s, 740, 737, 54, YELLOW, 7, 14, ("#ffc85a", "#e08a1e", "#a8560e"))
    kc = lit(s, ROCK, gk, "#8fd6de", 0.7, 13, shade="#101f4a", shadow=26)
    s.add(f'<g clip-path="{kc}" fill="none">')
    for k in range(1, 9):
        s.add(f'<path d="{ROCK}" stroke="#152a57" stroke-width="6" opacity=".5" transform="translate({k * 17},{k * 25})"/>'
              f'<path d="{ROCK}" stroke="#7fc0dc" stroke-width="2.4" opacity=".38" transform="translate({k * 17 + 2},{k * 25 + 5})"/>')
    s.add("</g>")
    stem(s, "M130,1010 C134,930 132,860 128,790", 13, root="#23697a", y0=780, y1=1000)
    stem(s, "M306,950 C300,910 306,880 312,850", 9, y0=840, y1=950)
    flower(s, 142, 732, 72, PURPLE, 7, 6)
    flower(s, 312, 814, 51, PURPLE, 7, 0)
    for a in ((98, 1016, 26, 792, 36, 26), (158, 1016, 238, 794, 35, -34), (232, 1016, 268, 862, 26, -22), (262, 1016, 334, 880, 22, -26),
              (50, 1016, -30, 850, 30, 26)):
        blade(s, *a, mid="#3f8f58", root="#256f86")
    # Below the icon's square (seen only while a launcher slides its layers about): a last bank of clay.
    bank = f"M-{BLEED},1030 C-300,1000 0,1012 130,1014 C220,1012 270,1006 300,1020 C290,1090 270,1190 250,{BLEED} L-{BLEED},{BLEED}Z"
    lit(s, bank, "#1f5a58", "#6fae8a", 0.5, 10, shadow=0)


def mark(s, shadow=True):
    """The silver M and its gold leaf."""
    d = poly(M)
    c = s.clip(d)
    if shadow:
        s.add(f'<path d="{d}" fill="#020c16" opacity=".62" filter="{s.blur(13)}" transform="translate(12,20)"/>'
              f'<path d="{LEAF}" fill="#020c16" opacity=".5" filter="{s.blur(10)}" transform="translate(9,14)"/>')
    s.add(f'<path d="{d}" fill="#6d7688" transform="translate(3,4)" stroke="#5a6376" stroke-width="3" stroke-linejoin="round"/>')
    body = s.grad([(0, "#f4f5f8"), (0.3, "#e6e8ee"), (0.62, "#c6ccd8"), (0.86, "#a7b0c1"), (1, "#b4bccb")], 380, 345, 440, 690, units=True)
    s.add(f'<path d="{d}" fill="{body}" stroke="{body}" stroke-width="3" stroke-linejoin="round"/><g clip-path="{c}">')
    s.add(f'<path d="{d}" fill="none" stroke="#ffffff" stroke-width="6" opacity=".95" transform="translate(1.5,2)" filter="{s.blur(1)}"/>'
          f'<path d="{d}" fill="none" stroke="#5c6780" stroke-width="6" opacity=".45" transform="translate(-2,-2.5)" filter="{s.blur(2)}"/></g>')
    # Leaf: two folded halves around the rib, a warm matte gold.
    cl = s.clip(LEAF)
    left = f"M690,364 {LEAF_LEFT} C 796,226 724,316 688,368Z"
    s.add(f'<path d="{LEAF}" fill="#8a5210" transform="translate(4,5)"/>'
          f'<path d="{LEAF}" fill="{s.grad([(0, "#ffe09a"), (0.5, "#f4c062"), (1, "#d3943a")], 780, 180, 830, 350, units=True)}"/>'
          f'<path d="{left}" fill="{s.grad([(0, "#edb656"), (0.6, "#d89c3c"), (1, "#b47a28")], 700, 190, 790, 290, units=True)}"/>'
          f'<g clip-path="{cl}" fill="none" stroke-linecap="round">')
    # Faint, uneven veins and a little mottling: carved clay, not a drawing of a leaf.
    for d1, w in (("M716,326 q40,-2 74,-40", 5), ("M742,292 q44,-2 86,-52", 5), ("M772,250 q36,-4 70,-44", 4), ("M802,212 q24,-4 44,-30", 4),
                  ("M722,316 q-18,-24 -12,-60", 5), ("M752,276 q-18,-24 -4,-62", 5), ("M788,230 q-12,-18 0,-46", 4)):
        s.add(f'<path d="{d1}" stroke="#a5661a" stroke-width="{w}" opacity=".32" filter="{s.blur(1.6)}"/>'
              f'<path d="{d1}" stroke="#ffe9b4" stroke-width="{w * .7}" opacity=".45" transform="translate(1,4)" filter="{s.blur(1.4)}"/>')
    rnd = random.Random(4)
    for _ in range(26):
        t = 0.12 + rnd.random() * 0.7
        q = (rnd.random() - 0.5) * 110 * math.sin(math.pi * min(1, t + .12))
        x, y = 690 + 179 * t + q * 0.79, 364 - 234 * t + q * 0.61
        s.add(f'<ellipse cx="{x:.0f}" cy="{y:.0f}" rx="{6 + rnd.random() * 10:.0f}" ry="{3 + rnd.random() * 4:.0f}" fill="{"#fff0c4" if rnd.random() < .5 else "#a9681a"}" '
              f'opacity=".2" filter="{s.blur(2.5)}" transform="rotate(-50 {x:.0f} {y:.0f})"/>')
    s.add(f'<path d="{LEAF}" stroke="#fff1c2" stroke-width="8" opacity=".85" transform="translate(3,4)" filter="{s.blur(1.6)}"/>'
          f'<path d="{LEAF}" stroke="#8a4f0c" stroke-width="8" opacity=".5" transform="translate(-3,-4)" filter="{s.blur(2.6)}"/>'
          f'<path d="{LEAF_RIB}" stroke="#8a5212" stroke-width="5" opacity=".75"/><path d="{LEAF_RIB}" stroke="#ffe7a6" stroke-width="4" opacity=".8" transform="translate(4,2)"/></g>')


def monochrome():
    """The one-colour layer for themed icons: the same scene as flat shapes, white on black (white becomes the ink)."""
    s = Svg(ADAPTIVE)
    W, K = "#fff", "#000"
    s.add(f'<rect x="-250" y="-250" width="1500" height="1500" fill="{K}"/><g transform="translate(500,500) scale(.79) translate(-512,-556)">')
    frame = "M60,560 V850 Q60,960 170,960 H850 Q960,960 960,850 V560Z"

    def daisy(cx, cy, r, ink, eye, n=7, rot=0):
        W_ = r * 0.27
        for k in range(n):
            s.add(f'<ellipse cx="0" cy="{-r * .62:.1f}" rx="{W_:.1f}" ry="{r * .37:.1f}" fill="{ink}" transform="translate({cx},{cy}) rotate({rot + 360 * k / n:.1f})"/>')
        s.add(f'<circle cx="{cx}" cy="{cy}" r="{r * .42:.1f}" fill="{ink}"/><circle cx="{cx}" cy="{cy}" r="{r * .22:.1f}" fill="{eye}"/>')

    def leafy(x0, y0, x1, y1, w, bend, ink):
        s.add(f'<path d="{blade_path(x0, y0, x1, y1, w * 1.25, bend)[0]}" fill="{ink}"/>')

    # The arc of the sky, from the tall flower to the leaf.
    s.add(f'<path d="M262,262 A330,330 0 0 1 700,214" fill="none" stroke="{W}" stroke-width="30" stroke-linecap="round"/>')
    # Plants behind the crests.
    s.add(f'<g fill="none" stroke="{W}" stroke-width="20" stroke-linecap="round"><path d="M150,640 C146,540 158,450 186,360"/><path d="M140,640 C140,560 130,520 112,470"/>'
          f'<path d="M160,640 C170,560 190,510 232,480"/><path d="M880,600 C878,520 882,470 888,420"/><path d="M866,600 C860,540 846,510 822,484"/></g>')
    daisy(200, 300, 84, W, K)
    for x, y, w, h, a in ((98, 432, 58, 96, -22), (250, 462, 50, 84, 56), (890, 392, 50, 96, 2), (806, 466, 44, 74, -30)):
        s.add(f'<path transform="translate({x},{y}) rotate({a})" d="M0,{h / 2} C{-w * .75},{h * .3} {-w * .5},{-h * .2} 0,{-h / 2} C{w * .5},{-h * .2} {w * .75},{h * .3} 0,{h / 2}Z" fill="{W}"/>')
    for a in ((110, 640, 66, 520, 20, 14), (196, 660, 292, 560, 20, -22), (850, 610, 762, 520, 19, 18), (906, 600, 962, 500, 20, -18)):
        leafy(*a, W)
    c = s.clip(frame)
    s.add(f'<g clip-path="{c}">')
    far_l, far_r = "M40,560 C180,540 290,570 372,650 L372,900 L40,900Z", "M600,690 C700,580 860,540 980,560 L980,900 L560,900Z"
    near_l = "M40,640 C180,620 300,660 420,740 C520,800 560,820 540,846 C520,880 380,890 330,980 L40,980Z"
    near_r = "M980,600 C840,590 720,640 620,700 C560,730 556,752 600,772 C690,800 740,850 660,900 C620,930 600,950 590,980 L980,980Z"
    for d in (far_l, far_r):
        s.add(f'<path d="{d}" fill="{W}" opacity="1"/>')
    s.add(f'<path d="M420,722 H640 L980,980 H330Z" fill="{W}"/>')
    for d in (near_l, near_r):
        s.add(f'<path d="{d}" fill="{W}" stroke="{K}" stroke-width="22"/>')
    # Cut out of the near hills: flowers, stems, blades.
    s.add(f'<g fill="none" stroke="{K}" stroke-width="16"><path d="M172,1000 C178,900 176,840 172,800"/><path d="M880,1000 C880,880 876,800 874,740"/><path d="M780,900 C782,860 776,830 768,800"/><path d="M330,960 C318,920 322,890 326,860"/></g>')
    daisy(170, 762, 72, K, W)
    daisy(326, 832, 50, K, W)
    daisy(872, 700, 66, K, W, rot=10)
    daisy(752, 776, 50, K, W)
    for a in ((130, 990, 78, 850, 24, 18), (212, 990, 266, 862, 24, -20), (840, 960, 780, 868, 22, 16), (912, 940, 958, 830, 22, -16)):
        leafy(*a, K)
    s.add("</g>")
    # The M and leaf with a clear gap around them.
    m = poly(M)
    s.add(f'<g transform="translate(-12,-6)"><path d="{m}" fill="{K}" stroke="{K}" stroke-width="46" stroke-linejoin="round"/><path d="{LEAF}" fill="{K}" stroke="{K}" stroke-width="42" stroke-linejoin="round"/>'
          f'<path d="{m}" fill="{W}"/><path d="{LEAF}" fill="{W}"/><path d="M690,364 C 724,316 770,258 820,196" fill="none" stroke="{K}" stroke-width="13" stroke-linecap="round"/></g></g>')
    return s


def squircle(x=0, y=0, w=1000, r=232):
    """The icon's rounded square (corners a little fuller than a circular arc)."""
    k, e = r * 0.33, x + w
    f = y + w
    return (f"M{x + r},{y} H{e - r} C{e - k},{y} {e},{y + k} {e},{y + r} V{f - r} C{e},{f - k} {e - k},{f} {e - r},{f} "
            f"H{x + r} C{x + k},{f} {x},{f - k} {x},{f - r} V{y + r} C{x},{y + k} {x + k},{y} {x + r},{y}Z")


def rim(s, d, w=1.0):
    """Light along the inside of the icon's edge, as if it were moulded."""
    c = s.clip(d)
    s.add(f'<g clip-path="{c}" fill="none">'
          f'<path d="{d}" stroke="{s.grad([(0, "#7fc4cf", .55), (0.35, "#6ea3bd", .22), (1, "#0a1a30", .5)])}" stroke-width="{26 * w}" filter="{s.blur(7 * w)}"/>'
          f'<path d="{d}" stroke="{s.grad([(0, "#9fdbe2", .5), (0.5, "#8fc0d4", .16), (1, "#ffffff", .06)])}" stroke-width="{5 * w}"/></g>')


def icon(shape="square", pad=0.0, big=1.0):
    """The finished icon: `square` (squircle), `round` or `full` (no mask, for stores that cut their own). `big`
    enlarges the M and leaf for sizes where they would get too small to read."""
    def mark_(s):
        if big != 1.0:
            s.add(f'<g transform="translate(500,470) scale({big}) translate(-560,-400)">')
        mark(s)
        if big != 1.0:
            s.add("</g>")

    p = 1000 * pad
    s = Svg((-p, -p, 1000 + 2 * p, 1000 + 2 * p))
    if shape == "full":
        background(s)
        mark_(s)
        return s
    d = squircle() if shape == "square" else "M500,0A500,500 0 0 1 500,1000A500,500 0 0 1 500,0Z"
    if pad:
        s.add(f'<path d="{d}" fill="#000814" opacity=".55" filter="{s.blur(p * 0.3)}" transform="translate(0,{p * 0.25})"/>')
    s.add(f'<g clip-path="{s.clip(d)}">')
    if shape == "round":            # step back a little so the leaf and flowers clear the circle
        s.add('<g transform="translate(500,520) scale(.86) translate(-500,-500)">')
    background(s)
    mark_(s)
    if shape == "round":
        s.add("</g>")
    s.add("</g>")
    rim(s, d)
    return s


def adaptive_background():
    s = Svg(ADAPTIVE)
    background(s)
    return s


FG = "translate(500,500) scale(.86) translate(-548,-440)"   # M and leaf inside the 66 dp safe circle


def adaptive_foreground():
    s = Svg(ADAPTIVE)
    s.add(f'<g transform="{FG}">')
    mark(s)
    s.add("</g>")
    return s


def vector_mark():
    """The M and leaf alone, white on transparent (the connector's /icon.svg)."""
    s = Svg((0, 0, 1024, 1024))
    s.add(f'<g fill="#FFFFFF" transform="translate(512,512) scale(1.32) translate(-580,-402)"><path d="{poly(M)}"/><path d="{LEAF}"/></g>')
    return s


def banner():
    """The meadow at 1024:500, wide enough for the Google Play banner; the name goes in the sky."""
    s = Svg((-700, -300, 2560, 1250))
    background(s, wide=True)
    for x, y, r, col, rot in ((-505, 800, 66, YELLOW, 8), (-350, 740, 50, YELLOW, 20), (-190, 846, 58, PURPLE, 4), (-610, 700, 46, PURPLE, 0),
                              (1180, 680, 58, PURPLE, 10), (1090, 640, 42, YELLOW, 0), (1540, 640, 46, YELLOW, 12), (1680, 600, 36, PURPLE, 0)):
        stem(s, f"M{x},{y + r * 2.6:.0f} C{x + 4},{y + r * 1.8:.0f} {x - 4},{y + r:.0f} {x},{y + r * .7:.0f}", 11, y0=y, y1=y + r * 2.8)
        for q in (-1, 1):
            blade(s, x + 8 * q, y + r * 2.6, x + q * r * 1.1, y + r * 1.0, 17, -q * 18, root="#1b5b58")
        flower(s, x, y, r, col, 7, rot, *((("#ffc85a", "#e08a1e", "#a8560e"),) if col is YELLOW else ()))
    for x, y in ((-60, 760), (-280, 900), (-560, 910), (1040, 760), (1300, 640), (1760, 640), (1430, 660)):
        tuft(s, x, y, 1.1, 5, top="#b9d868")
    return s
