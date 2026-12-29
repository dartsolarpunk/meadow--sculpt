//! The chrome-and-gold icon set (the Midnight Meadow look): every vector icon
//! of [`super::paint_icon`] painted as polished metal, the brushes as chrome
//! balls with their effect in gold, and the few icons only this set adds (the
//! play bar transport, the Live switch, Hide UI, Mirror, Levels).
//!
//! A vector icon is painted in four passes of the same shapes (see [`Pass`]):
//! a soft drop shadow, a dark keyline a little wider than the strokes, the
//! metal body, and a thin highlight nudged up and to the left, as light from
//! the upper left catches a rounded edge. Silver is the body; gold marks what
//! is active (an icon painted in a warm accent turns gold) and the small
//! details that carry meaning (an eye's pupil, a pivot dot, a lens mark).
//! Solid shapes (the start card's sphere, cube, plane and figure) reflect the
//! same studio the app icon's chrome M does: a cool sky with a bright horizon
//! band over a dark violet floor warming toward the bottom.
//!
//! All of it is drawn here, procedurally: original work, no assets.

use super::{Icon, brush_profile, bump, clay_bottom, clay_edge, clay_top, lerp_color, smoothstep};
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2, pos2, vec2};
use oxy_sculpt::BrushKind;
use std::sync::atomic::{AtomicBool, Ordering};

static CHROME: AtomicBool = AtomicBool::new(true);

/// Use the chrome-and-gold icons (`true`, the default) or the painted ones:
/// flat line icons and clay brush balls (Theme window > Colors > Icons).
pub fn set_chrome_icons(on: bool) {
    CHROME.store(on, Ordering::Relaxed);
}

/// Whether the chrome-and-gold icons are on.
pub fn chrome_icons() -> bool {
    CHROME.load(Ordering::Relaxed)
}

/// Side of a chrome brush ball texture in pixels: sharp at the shelf's 42 pt
/// rows on a 2x tablet screen.
pub(crate) const BRUSH_ICON_PX: usize = 96;

/// Which layer of an icon a paint call draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    /// The whole icon in one color (the painted style).
    Flat,
    /// The soft drop shadow under the metal.
    Shadow,
    /// The dark keyline around the strokes.
    Outline,
    /// The metal itself.
    Body,
    /// The thin light catching the upper-left edges.
    Highlight,
}

/// A metal: its shadowed, middle and lit tones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metal {
    pub dark: Color32,
    pub mid: Color32,
    pub hi: Color32,
    /// Gold reflects through the gold ramp (see [`studio`]).
    pub gold: bool,
    /// How bright, 0..1: weak and disabled icons are dimmer metal.
    pub level: f32,
}

impl Metal {
    pub const SILVER: Metal = Metal {
        dark: Color32::from_rgb(58, 60, 88),
        mid: Color32::from_rgb(206, 211, 228),
        hi: Color32::from_rgb(255, 255, 255),
        gold: false,
        level: 1.0,
    };
    pub const GOLD: Metal = Metal {
        dark: Color32::from_rgb(104, 60, 6),
        mid: Color32::from_rgb(246, 190, 58),
        hi: Color32::from_rgb(255, 244, 200),
        gold: true,
        level: 1.0,
    };

    /// The metal for an icon asked for in `c`: gold for a warm, saturated
    /// color (the gold accent marks what is active), a tinted metal for any
    /// other strong color, silver otherwise, as bright as `c` is.
    pub fn of(c: Color32) -> Metal {
        let [r, g, b, a] = c.to_srgba_unmultiplied().map(|v| v as f32 / 255.0);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
        let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let level = ((lum / 0.7).clamp(0.3, 1.0) * (0.35 + 0.65 * a)).clamp(0.25, 1.0);
        if sat > 0.4 && max > 0.3 {
            let hue = hue_degrees(r, g, b);
            if (18.0..=70.0).contains(&hue) {
                return Metal::GOLD.scaled((max / 0.85).clamp(0.35, 1.0) * (0.35 + 0.65 * a));
            }
            let rgb = Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8);
            return Metal {
                dark: lerp_color(rgb, Color32::BLACK, 0.62),
                mid: lerp_color(rgb, Color32::WHITE, 0.2),
                hi: lerp_color(rgb, Color32::WHITE, 0.8),
                gold: false,
                level,
            };
        }
        Metal::SILVER.scaled(level)
    }

    /// The same metal at `k` of its brightness.
    pub fn scaled(self, k: f32) -> Metal {
        let s = |c: Color32| lerp_color(Color32::BLACK, c, k.clamp(0.0, 1.0));
        Metal { dark: s(self.dark), mid: s(self.mid), hi: s(self.hi), level: k, ..self }
    }

    /// A tone along dark (0), middle (0.5) and lit (1).
    pub fn at(&self, t: f32) -> Color32 {
        let t = t.clamp(0.0, 1.0);
        if t < 0.5 { lerp_color(self.dark, self.mid, t * 2.0) } else { lerp_color(self.mid, self.hi, (t - 0.5) * 2.0) }
    }

    /// The gold that goes with this metal (its accents), as bright.
    fn accent(&self) -> Metal {
        if self.gold { Metal { mid: Metal::GOLD.hi, ..*self } } else { Metal::GOLD.scaled(self.level) }
    }
}

fn hue_degrees(r: f32, g: f32, b: f32) -> f32 {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    if d <= 0.0 {
        return 0.0;
    }
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h * 60.0
}

/// How one pass of an icon is painted.
#[derive(Clone, Copy, Debug)]
pub struct Ink {
    pub pass: Pass,
    /// Strokes and plain fills.
    pub c: Color32,
    /// The small details that carry meaning (gold in the chrome set).
    pub accent: Color32,
    /// Stroke width multiplier and extra width in points.
    pub width: f32,
    pub extra: f32,
    /// The metal solid shapes are made of.
    pub metal: Metal,
}

impl Ink {
    /// The painted style: everything in `c`.
    pub fn flat(c: Color32) -> Ink {
        Ink { pass: Pass::Flat, c, accent: c, width: 1.0, extra: 0.0, metal: Metal::SILVER }
    }

    pub(crate) fn stroke(&self, w: f32) -> Stroke {
        Stroke::new(w * self.width + self.extra, self.c)
    }

    /// A solid shape's tone `t` (0 shadowed .. 1 lit): clay when painted, metal in the body pass.
    pub(crate) fn body(&self, t: f32) -> Color32 {
        match self.pass {
            Pass::Flat => lerp_color(clay_bottom(), clay_top(), t),
            Pass::Body => self.metal.at(0.12 + 0.88 * t),
            Pass::Highlight => Color32::TRANSPARENT,
            Pass::Shadow | Pass::Outline => self.c,
        }
    }

    /// A solid shape's lit edge.
    pub(crate) fn edge(&self) -> Color32 {
        match self.pass {
            Pass::Flat => clay_edge(),
            Pass::Body => self.metal.hi,
            Pass::Highlight => Color32::TRANSPARENT,
            Pass::Shadow | Pass::Outline => self.c,
        }
    }

    /// A color that means something of its own (the mask's blue, group colors): kept, but shadowed and outlined.
    pub(crate) fn fixed(&self, col: Color32) -> Color32 {
        match self.pass {
            Pass::Flat | Pass::Body => col,
            Pass::Highlight => Color32::TRANSPARENT,
            Pass::Shadow | Pass::Outline => self.c,
        }
    }
}

/// The passes of a chrome icon in `rect` for color `c`, with the offset of each.
pub fn chrome_passes(rect: Rect, c: Color32) -> [(Ink, Vec2); 4] {
    let metal = Metal::of(c);
    let gold = metal.accent();
    let k = (rect.width().min(rect.height()) / 18.0).clamp(0.7, 1.8);
    let shadow = Color32::from_black_alpha((150.0 * metal.level.max(0.5)) as u8);
    let sheen = |m: Color32| Color32::from_rgba_unmultiplied(m.r(), m.g(), m.b(), (120.0 * metal.level) as u8);
    [
        (Ink { pass: Pass::Shadow, c: shadow, accent: shadow, width: 1.0, extra: 1.3 * k, metal }, vec2(0.0, 1.0 * k)),
        (Ink { pass: Pass::Outline, c: metal.dark, accent: gold.dark, width: 1.0, extra: 1.25 * k, metal }, Vec2::ZERO),
        (Ink { pass: Pass::Body, c: metal.mid, accent: gold.mid, width: 1.0, extra: 0.0, metal }, Vec2::ZERO),
        (
            Ink { pass: Pass::Highlight, c: sheen(metal.hi), accent: sheen(gold.hi), width: 0.4, extra: 0.0, metal },
            vec2(-0.3, -0.45) * k,
        ),
    ]
}

/// Paint `icon` as chrome (see the module docs).
pub(crate) fn paint_chrome_icon(p: &Painter, rect: Rect, icon: Icon, c: Color32) {
    if icon == Icon::Sphere {
        let rad = rect.width().min(rect.height()) * 0.5 * 0.85;
        let metal = Metal::of(c);
        p.circle_filled(rect.center() + vec2(0.0, rad * 0.08), rad * 1.04, Color32::from_black_alpha(120));
        chrome_ball(p, rect.center(), rad, metal);
        return;
    }
    for (ink, off) in chrome_passes(rect, c) {
        super::paint_icon_ink(p, rect.translate(off), icon, &ink);
    }
}

/// The studio the metal reflects, by the height `e` of the reflected ray (-1
/// floor, 0 horizon, 1 ceiling), in sRGB: silver, or graded through gold.
pub fn studio(e: f32, gold: bool) -> [f32; 3] {
    const SKY: [(f32, [u8; 3]); 5] = [
        (0.0, [0xF6, 0xF8, 0xFF]),
        (0.06, [0xD2, 0xDB, 0xF2]),
        (0.3, [0x8A, 0x98, 0xC8]),
        (0.7, [0x46, 0x51, 0x8E]),
        (1.0, [0x2A, 0x2F, 0x66]),
    ];
    const FLOOR: [(f32, [u8; 3]); 5] = [
        (0.0, [0x3A, 0x2D, 0x5C]),
        (0.04, [0x12, 0x0D, 0x24]),
        (0.3, [0x34, 0x20, 0x5E]),
        (0.7, [0x8E, 0x44, 0x86]),
        (1.0, [0xE3, 0x89, 0x5A]),
    ];
    const GOLD: [(f32, [u8; 3]); 6] = [
        (0.0, [0x2A, 0x16, 0x04]),
        (0.2, [0x7A, 0x45, 0x08]),
        (0.42, [0xD1, 0x8A, 0x12]),
        (0.62, [0xF5, 0xBE, 0x2E]),
        (0.82, [0xFF, 0xE2, 0x7A]),
        (1.0, [0xFF, 0xF6, 0xD0]),
    ];
    let c = if e >= 0.0 { ramp(e, &SKY) } else { ramp(-e, &FLOOR) };
    if gold {
        let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        ramp((y * 1.1).clamp(0.0, 1.0), &GOLD)
    } else {
        c
    }
}

fn ramp(t: f32, stops: &[(f32, [u8; 3])]) -> [f32; 3] {
    let f = |c: [u8; 3]| c.map(|v| v as f32 / 255.0);
    let t = t.clamp(0.0, 1.0);
    for w in stops.windows(2) {
        let ((t0, c0), (t1, c1)) = (w[0], w[1]);
        if t <= t1 {
            let k = ((t - t0) / (t1 - t0).max(1e-6)).clamp(0.0, 1.0);
            let (a, b) = (f(c0), f(c1));
            return [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k];
        }
    }
    f(stops[stops.len() - 1].1)
}

/// The reflected ray's height for a normal (x right, y up, z toward the viewer).
fn reflect_height(nx: f32, ny: f32, nz: f32) -> f32 {
    let _ = nx;
    let ry = 2.0 * nz * ny;
    let rz = 2.0 * nz * nz - 1.0;
    (ry / (ry * ry + rz * rz).sqrt().max(1e-4)).clamp(-1.0, 1.0)
}

/// The key light, from the upper left and in front, and the half vector toward the viewer.
const KEY: [f32; 3] = [-0.5, 0.62, 0.6];

fn half_vector() -> [f32; 3] {
    let l = (KEY[0] * KEY[0] + KEY[1] * KEY[1] + KEY[2] * KEY[2]).sqrt();
    let h = [KEY[0] / l, KEY[1] / l, KEY[2] / l + 1.0];
    let hl = (h[0] * h[0] + h[1] * h[1] + h[2] * h[2]).sqrt();
    h.map(|v| v / hl)
}

fn to_color(c: [f32; 3], level: f32, alpha: f32) -> Color32 {
    let v = |x: f32| ((x * level).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    Color32::from_rgba_unmultiplied(v(c[0]), v(c[1]), v(c[2]), (alpha.clamp(0.0, 1.0) * 255.0) as u8)
}

/// A polished metal ball (a mesh of rings, each vertex reflecting the studio).
pub fn chrome_ball(p: &Painter, ctr: Pos2, rad: f32, metal: Metal) {
    const RINGS: usize = 10;
    const SEGS: usize = 40;
    let h = half_vector();
    let shade = |x: f32, y: f32| -> Color32 {
        let nz = (1.0 - x * x - y * y).max(0.0).sqrt();
        let base = studio(reflect_height(x, y, nz), metal.gold);
        let spec = (x * h[0] + y * h[1] + nz * h[2]).max(0.0).powf(60.0) * 0.9;
        to_color(base.map(|c| c + spec), metal.level, 1.0)
    };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(ctr, shade(0.0, 0.0));
    for i in 1..=RINGS {
        // Rings closer together toward the rim, where the reflection changes fastest.
        let t = 1.0 - (1.0 - i as f32 / RINGS as f32).powf(1.6);
        let t = t.min(0.995);
        for j in 0..SEGS {
            let a = j as f32 / SEGS as f32 * std::f32::consts::TAU;
            let (x, y) = (a.cos() * t, a.sin() * t);
            mesh.colored_vertex(ctr + vec2(x, -y) * rad, shade(x, y));
        }
    }
    for j in 0..SEGS as u32 {
        mesh.add_triangle(0, 1 + j, 1 + (j + 1) % SEGS as u32);
    }
    for i in 0..(RINGS - 1) as u32 {
        let (a, b) = (1 + i * SEGS as u32, 1 + (i + 1) * SEGS as u32);
        for j in 0..SEGS as u32 {
            let j1 = (j + 1) % SEGS as u32;
            mesh.add_triangle(a + j, b + j, b + j1);
            mesh.add_triangle(a + j, b + j1, a + j1);
        }
    }
    p.add(Shape::mesh(mesh));
    p.circle_stroke(ctr, rad, Stroke::new(1.0, lerp_color(metal.dark, Color32::BLACK, 0.3)));
}

/// The icons only the chrome set brought (the play bar transport, Live, Hide
/// UI, Mirror, Levels), drawn in either style.
pub(crate) fn paint_extra_icon(p: &Painter, rect: Rect, icon: Icon, ink: &Ink) {
    use std::f32::consts::{PI, TAU};
    let ctr = rect.center();
    let r = rect.width().min(rect.height()) * 0.5;
    let s = ink.stroke((r * 0.14).max(1.3));
    let c = ink.c;
    // Filled glyphs get the keyline and shadow as a stroke around the fill.
    let rim = if ink.extra > 0.0 { Stroke::new(ink.extra, c) } else { Stroke::NONE };
    let u = r * 0.5;
    let tri = |dir: f32, x: f32| {
        vec![
            pos2(ctr.x + x - dir * u * 0.8, ctr.y - u),
            pos2(ctr.x + x + dir * u * 0.8, ctr.y),
            pos2(ctr.x + x - dir * u * 0.8, ctr.y + u),
        ]
    };
    let fill_poly = |pts: Vec<Pos2>| p.add(Shape::convex_polygon(pts, c, rim));
    let bar = |x: f32| {
        let b = Rect::from_center_size(pos2(ctr.x + x, ctr.y), vec2(u * 0.45, u * 2.0));
        p.rect(b, 1.0, c, rim, egui::StrokeKind::Middle);
    };
    let arc = |from: f32, to: f32, rad: f32, at: Pos2| -> Vec<Pos2> {
        (0..=16).map(|i| from + (to - from) * i as f32 / 16.0).map(|t| at + vec2(t.cos(), -t.sin()) * rad).collect()
    };
    match icon {
        Icon::Play => {
            fill_poly(tri(1.0, u * 0.15));
        }
        Icon::Pause => {
            bar(-u * 0.45);
            bar(u * 0.45);
        }
        Icon::TransportBack => {
            bar(-u * 0.75);
            fill_poly(tri(-1.0, u * 0.25));
        }
        Icon::TransportForward => {
            fill_poly(tri(1.0, -u * 0.25));
            bar(u * 0.75);
        }
        Icon::TransportFirst => {
            bar(-u * 1.0);
            fill_poly(tri(-1.0, -u * 0.05));
            fill_poly(tri(-1.0, u * 0.85));
        }
        Icon::TransportLast => {
            fill_poly(tri(1.0, -u * 0.85));
            fill_poly(tri(1.0, u * 0.05));
            bar(u * 1.0);
        }
        Icon::Stop => {
            p.rect(Rect::from_center_size(ctr, Vec2::splat(u * 1.7)), 2.0, c, rim, egui::StrokeKind::Middle);
        }
        Icon::Loop => {
            let rad = u * 1.05;
            let pts: Vec<Pos2> = (0..=22)
                .map(|i| {
                    let a = 0.35 + i as f32 / 22.0 * (TAU - 0.9);
                    ctr + vec2(a.cos(), a.sin()) * rad
                })
                .collect();
            let tip = *pts.last().unwrap_or(&ctr);
            p.add(Shape::line(pts, s));
            fill_poly(vec![
                tip + vec2(-u * 0.55, -u * 0.15),
                tip + vec2(u * 0.45, -u * 0.35),
                tip + vec2(0.0, u * 0.55),
            ]);
        }
        Icon::Gear => {
            p.circle_stroke(ctr, r * 0.42, s);
            for i in 0..8 {
                let a = i as f32 / 8.0 * TAU;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([ctr + d * r * 0.5, ctr + d * r * 0.78], Stroke::new(s.width * 1.5, c));
            }
            p.circle_filled(ctr, r * 0.16, ink.accent);
        }
        Icon::Live => {
            // A dot sending out waves on both sides: live, running now.
            p.circle_filled(ctr, r * 0.2, ink.accent);
            for rad in [r * 0.5, r * 0.85] {
                p.add(Shape::line(arc(-0.28 * PI, 0.28 * PI, rad, ctr), s));
                p.add(Shape::line(arc(0.72 * PI, 1.28 * PI, rad, ctr), s));
            }
        }
        Icon::HideUi | Icon::ShowUi => {
            // Corner brackets around an eye: pointing out (go full screen) with the
            // eye open, pointing in around a closed eye to bring the panels back.
            let shown = icon == Icon::HideUi;
            let (rr, l) = (r * 0.92, r * 0.4);
            for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let (corner, leg) = if shown { (rr, -l) } else { (rr - l, l) };
                let corner = ctr + vec2(sx * corner, sy * corner);
                p.line_segment([corner, corner + vec2(sx * leg, 0.0)], s);
                p.line_segment([corner, corner + vec2(0.0, sy * leg)], s);
            }
            let (w, h) = (r * 0.48, r * 0.27);
            let lid = |sign: f32| -> Vec<Pos2> {
                (0..=10)
                    .map(|i| {
                        let t = i as f32 / 10.0 * 2.0 - 1.0;
                        ctr + vec2(t * w, sign * h * (1.0 - t * t))
                    })
                    .collect()
            };
            let thin = Stroke::new(s.width * 0.75, c);
            p.add(Shape::line(lid(-1.0), thin));
            p.add(Shape::line(lid(1.0), thin));
            p.circle_filled(ctr, r * 0.14, ink.accent);
            if !shown {
                p.line_segment([ctr + vec2(-w, h + 0.5), ctr + vec2(w, -h - 0.5)], thin);
            }
        }
        Icon::Mirror => {
            // A filled half on the left, its outline mirrored on the right, the axis between.
            let half = |sx: f32| -> Vec<Pos2> {
                vec![
                    ctr + vec2(sx * r * 0.14, -r * 0.62),
                    ctr + vec2(sx * r * 0.78, r * 0.05),
                    ctr + vec2(sx * r * 0.5, r * 0.6),
                    ctr + vec2(sx * r * 0.14, r * 0.6),
                ]
            };
            p.add(Shape::convex_polygon(half(-1.0), c, rim));
            p.add(Shape::closed_line(half(1.0), s));
            let axis = [ctr + vec2(0.0, -r * 0.92), ctr + vec2(0.0, r * 0.92)];
            p.extend(Shape::dashed_line(&axis, Stroke::new(s.width * 0.8, ink.accent), r * 0.2, r * 0.14));
        }
        Icon::Levels => {
            // Three stacked layers, the top one gold: subdivision levels.
            for (i, dy) in [0.5f32, 0.05, -0.4].into_iter().enumerate() {
                let o = ctr + vec2(0.0, dy * r);
                let pts = vec![
                    o + vec2(0.0, -r * 0.3),
                    o + vec2(r * 0.8, 0.0),
                    o + vec2(0.0, r * 0.3),
                    o + vec2(-r * 0.8, 0.0),
                ];
                if i == 2 {
                    p.add(Shape::convex_polygon(pts, ink.accent, rim));
                } else {
                    p.add(Shape::closed_line(pts, s));
                }
            }
        }
        _ => {}
    }
}

/// A brush as a chrome ball with the brush's effect pressed into it and
/// picked out in gold (a mask in blue, paint in colors, a split's two sides
/// in two metals), lit by the same studio as the other chrome icons, with a
/// violet rim light that lifts it off dark panels.
pub fn brush_chrome_image(k: BrushKind, size: usize) -> egui::ColorImage {
    let asymmetric = matches!(
        k,
        BrushKind::Grab | BrushKind::SnakeHook | BrushKind::TopoMove | BrushKind::KelvinGrab | BrushKind::KelvinTwist
    );
    let height = |x: f32, y: f32| -> f32 {
        let (u, v) = ((x + 0.05) / 1.05, (y - 0.08) / 1.05);
        if asymmetric { brush_profile(k, u) * bump(v, 0.45) } else { brush_profile(k, (u * u + v * v).sqrt()) }
    };
    let h = half_vector();
    let peak = (0..=80).map(|i| brush_profile(k, i as f32 / 40.0 - 1.0).abs()).fold(0.05f32, f32::max);
    let group_colors = [[0.88, 0.48, 0.31], [0.44, 0.71, 0.56], [0.43, 0.59, 0.88], [0.84, 0.75, 0.35]];
    let mut px = Vec::with_capacity(size * size);
    for j in 0..size {
        for i in 0..size {
            let x = (i as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let y = 1.0 - (j as f32 + 0.5) / size as f32 * 2.0;
            let (sx, sy) = (x / 0.92, y / 0.92);
            let rr = sx * sx + sy * sy;
            let edge = ((1.0 - rr.sqrt()) * size as f32 * 0.46).clamp(0.0, 1.0);
            if edge <= 0.0 {
                px.push(Color32::TRANSPARENT);
                continue;
            }
            let nz = (1.0 - rr.min(1.0)).sqrt();
            let e = 2.0 / size as f32;
            let amp = 1.1;
            let gx = (height(sx + e, sy) - height(sx - e, sy)) / (2.0 * e) * amp;
            let gy = (height(sx, sy + e) - height(sx, sy - e)) / (2.0 * e) * amp;
            let (mx, my, mz) = (sx - gx * nz, sy - gy * nz, nz.max(0.05));
            let nl = (mx * mx + my * my + mz * mz).sqrt();
            let (nx, ny, nz2) = (mx / nl, my / nl, mz / nl);
            let refl = reflect_height(nx, ny, nz2);
            // Polished, but with enough of a diffuse sheen that the brush's form reads at
            // a glance: half studio reflection, half silver (or gold) lit by the key light.
            let kl = (KEY[0] * KEY[0] + KEY[1] * KEY[1] + KEY[2] * KEY[2]).sqrt();
            let diffuse = ((nx * KEY[0] + ny * KEY[1] + nz2 * KEY[2]) / kl).max(0.0);
            let lit = |c: [f32; 3]| c.map(|v| v * (0.1 + 0.95 * diffuse));
            let lerp3 = |a: [f32; 3], b: [f32; 3], t: f32| {
                [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
            };
            // The studio a little blurred (a small ball shows no crisp horizon), and cooler
            // below it so the gold of the effect stands out from the floor's warmth.
            let soft = |gold: bool| {
                let [a, b, c] = [-0.12, 0.0, 0.12].map(|d| studio((refl + d).clamp(-1.0, 1.0), gold));
                [0, 1, 2].map(|i| (a[i] + b[i] + c[i]) / 3.0)
            };
            let below = smoothstep(0.0, -0.35, refl) * 0.6;
            let silver = lerp3(lit([0.66, 0.68, 0.78]), lerp3(soft(false), [0.12, 0.10, 0.26], below), 0.42);
            let gold = lerp3(lit([1.0, 0.68, 0.16]), soft(true), 0.4);
            let hgt = height(sx, sy);
            // Only the heart of the effect is gold: where it's at least a third of its strongest.
            let zone = smoothstep(0.3, 0.6, hgt.abs() / peak);
            let lum = 0.2126 * silver[0] + 0.7152 * silver[1] + 0.0722 * silver[2];
            let tinted = |t: [f32; 3]| t.map(|c| (c * (0.3 + 1.3 * lum)).min(1.0));
            let base = match k {
                BrushKind::Mask if hgt > 0.12 => tinted([0.30, 0.45, 1.0]),
                BrushKind::LineSplit if sx > 0.0 => lerp3(silver, tinted([0.3, 0.9, 0.55]), 0.7),
                BrushKind::CutAway if sx > 0.0 => silver.map(|c| c * 0.5),
                // Planar Trim's cut face is bright bare metal, freshly trimmed.
                BrushKind::PlanarTrim if hgt > 0.275 => silver.map(|c| (c * 1.25 + 0.08).min(1.0)),
                BrushKind::Paint if zone > 0.05 => {
                    let a = sy.atan2(sx) / std::f32::consts::TAU + 0.5;
                    let hue = [0.0, 1.0 / 3.0, 2.0 / 3.0]
                        .map(|o: f32| (0.5 + 0.5 * ((a + o) * std::f32::consts::TAU).cos()).powf(0.8));
                    lerp3(silver, tinted(hue), zone.max(0.6))
                }
                BrushKind::PaintGroups => {
                    let q = usize::from(sx > 0.0) + 2 * usize::from(sy < 0.0);
                    lerp3(silver, tinted(group_colors[q]), 0.55)
                }
                _ => lerp3(silver, gold, zone),
            };
            let spec = (nx * h[0] + ny * h[1] + nz2 * h[2]).max(0.0).powf(70.0) * 0.9;
            let back = ((-nx * 0.3 - ny * 0.6).max(0.0) + 0.4).min(1.0);
            let rim = (1.0 - nz2).powi(2) * 0.5 * back;
            let c = [base[0] + spec + rim * 0.55, base[1] + spec + rim * 0.4, base[2] + spec + rim * 1.0];
            // A dark keyline at the silhouette so the ball reads on any panel.
            let key = smoothstep(0.86, 1.0, rr.sqrt());
            let c = c.map(|v| v * (1.0 - 0.55 * key));
            px.push(to_color(c, 1.0, edge));
        }
    }
    egui::ColorImage::new([size, size], px)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::MASK_BLUE;

    /// Writes a contact sheet of the brush icons (chrome, then painted clay) to
    /// the PNG named by `OXY_ICON_SHEET`, for design review. Skipped otherwise.
    #[test]
    fn write_brush_icon_sheet() {
        let Some(path) = std::env::var_os("OXY_ICON_SHEET") else { return };
        let (cell, cols) = (96usize, 8usize);
        let kinds = BrushKind::ALL;
        let rows = kinds.len().div_ceil(cols) * 2;
        let (w, h) = (cell * cols, cell * rows);
        let mut rgba = vec![0u8; w * h * 4];
        for px in rgba.chunks_mut(4) {
            px.copy_from_slice(&[17, 14, 34, 255]);
        }
        let painted = |k| super::super::brush_preview_image_lit(k, cell, [0.62, 0.26, 0.15], true);
        for (i, k) in kinds.iter().enumerate() {
            for (set, img) in [(0, brush_chrome_image(*k, cell)), (1, painted(*k))] {
                let (cx, cy) = ((i % cols) * cell, (i / cols + set * kinds.len().div_ceil(cols)) * cell);
                for (j, c) in img.pixels.iter().enumerate() {
                    let (x, y) = (cx + j % cell, cy + j / cell);
                    let o = (y * w + x) * 4;
                    let a = c.a() as u32;
                    for (ch, v) in [c.r(), c.g(), c.b()].into_iter().enumerate() {
                        rgba[o + ch] = ((v as u32 * 255 + rgba[o + ch] as u32 * (255 - a)) / 255) as u8;
                    }
                }
            }
        }
        let file = std::fs::File::create(path).expect("sheet file");
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.write_header().and_then(|mut wr| wr.write_image_data(&rgba)).expect("sheet written");
    }

    #[test]
    fn warm_accents_turn_gold_and_text_colors_silver() {
        assert!(Metal::of(Color32::from_rgb(0xF5, 0x9E, 0x0B)).gold, "the Meadow gold accent");
        let text = Metal::of(Color32::from_rgb(222, 218, 236));
        assert!(!text.gold && text.level > 0.95, "the theme's text color is full silver");
        let weak = Metal::of(Color32::from_rgb(222, 218, 236).linear_multiply(0.5));
        assert!(weak.level < text.level, "a disabled icon is dimmer metal");
        let blue = Metal::of(MASK_BLUE);
        assert!(!blue.gold && blue.mid.b() > blue.mid.r(), "other strong colors keep their hue");
    }

    #[test]
    fn the_studio_has_a_bright_horizon_and_a_warm_floor() {
        let horizon = studio(0.0, false);
        let floor = studio(-1.0, false);
        let ceiling = studio(1.0, false);
        assert!(horizon[1] > 0.9 && ceiling[1] < 0.3, "bright band at the horizon, deep blue above");
        assert!(floor[0] > floor[2], "the floor warms toward the bottom");
        let gold = studio(0.3, true);
        assert!(gold[0] > gold[2] + 0.2, "gold is warm");
    }
}
