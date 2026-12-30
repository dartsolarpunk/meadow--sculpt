//! The silver-and-gold interface icons (the Midnight Meadow look). Nearly
//! every icon is a drawn picture (see [`super::art`]); the few small marks
//! that read better as plain strokes (arrows, the drag grip, fold marks) are
//! painted here as metal, in four passes of the same shapes (see [`Pass`]): a
//! soft drop shadow, a dark keyline a little wider than the strokes, the
//! metal body, and a thin highlight nudged up and to the left, as light from
//! the upper left catches a rounded edge.
//!
//! The painted style (flat lines, clay brush balls) is drawn from the same
//! shapes, procedurally: original work, no assets.

use super::{Icon, clay_bottom, clay_edge, clay_top, lerp_color};
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2, pos2, vec2};
use std::sync::atomic::{AtomicBool, Ordering};

static CHROME: AtomicBool = AtomicBool::new(true);

/// Use the silver-and-gold icons (`true`, the default) or the painted ones:
/// flat line icons and clay brush balls (Theme window > Colors > Icons).
pub fn set_chrome_icons(on: bool) {
    CHROME.store(on, Ordering::Relaxed);
}

/// Whether the silver-and-gold icons are on.
pub fn chrome_icons() -> bool {
    CHROME.load(Ordering::Relaxed)
}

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
    /// Whether this is gold (its accents are then its own lit tone).
    pub gold: bool,
    /// How bright, 0..1: weak and disabled icons are dimmer metal.
    pub level: f32,
}

impl Metal {
    pub const SILVER: Metal = Metal {
        dark: Color32::from_rgb(40, 50, 68),
        mid: Color32::from_rgb(206, 215, 226),
        hi: Color32::from_rgb(255, 255, 255),
        gold: false,
        level: 1.0,
    };
    pub const GOLD: Metal = Metal {
        dark: Color32::from_rgb(92, 56, 18),
        mid: Color32::from_rgb(238, 180, 85),
        hi: Color32::from_rgb(255, 240, 204),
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

pub(super) fn hue_degrees(r: f32, g: f32, b: f32) -> f32 {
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

/// Paint `icon` in silver and gold (see the module docs).
pub(crate) fn paint_chrome_icon(p: &Painter, rect: Rect, icon: Icon, c: Color32) {
    if super::art::paint_icon_art(p, rect, icon, c) {
        return;
    }
    if super::art::look(c).0 == super::art::Look::Ink {
        // On a gold button: dark, with no metal of its own.
        super::paint_icon_ink(p, rect, icon, &Ink::flat(c));
        return;
    }
    for (ink, off) in chrome_passes(rect, c) {
        super::paint_icon_ink(p, rect.translate(off), icon, &ink);
    }
}

/// Line versions of the newer icons (the play bar transport, Live, Hide UI,
/// Mirror, Levels, the shapes and file icons), for the painted style.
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
        Icon::Cylinder | Icon::Cone | Icon::Disc => {
            let (w, h) = (r * 0.62, if icon == Icon::Disc { r * 0.12 } else { r * 0.6 });
            let lid = vec2(w, r * 0.24);
            let half = |sign: f32, cy: f32| -> Vec<Pos2> {
                (0..=12)
                    .map(|i| i as f32 / 12.0 * PI)
                    .map(|a| pos2(ctr.x + a.cos() * w, cy + sign * a.sin() * lid.y))
                    .collect()
            };
            p.add(Shape::line(half(1.0, ctr.y + h), s));
            if icon == Icon::Cone {
                let tip = pos2(ctr.x, ctr.y - r * 0.85);
                p.line_segment([pos2(ctr.x - w, ctr.y + h), tip], s);
                p.line_segment([pos2(ctr.x + w, ctr.y + h), tip], s);
            } else {
                p.add(Shape::ellipse_stroke(pos2(ctr.x, ctr.y - h), lid, s));
                for x in [-w, w] {
                    p.line_segment([pos2(ctr.x + x, ctr.y - h), pos2(ctr.x + x, ctr.y + h)], s);
                }
            }
        }
        Icon::Torus => {
            p.add(Shape::ellipse_stroke(ctr, vec2(r * 0.85, r * 0.55), s));
            p.add(Shape::ellipse_stroke(ctr, vec2(r * 0.34, r * 0.16), s));
        }
        Icon::Tube => {
            let pts = (0..=16).map(|i| i as f32 / 16.0 * 2.0 - 1.0);
            let pts: Vec<Pos2> = pts.map(|t| ctr + vec2(t * r * 0.8, (t * PI).sin() * r * 0.4)).collect();
            p.add(Shape::line(pts, Stroke::new(s.width * 2.4, c)));
        }
        Icon::Spheres => {
            for (x, y, rad) in [(-0.35, 0.35, 0.45), (0.25, -0.15, 0.32), (0.6, -0.62, 0.2)] {
                p.circle_stroke(ctr + vec2(x, y) * r, rad * r, s);
            }
        }
        Icon::Text => {
            p.line_segment([ctr + vec2(-0.6, -0.65) * r, ctr + vec2(0.6, -0.65) * r], s);
            p.line_segment([ctr + vec2(0.0, -0.65) * r, ctr + vec2(0.0, 0.7) * r], s);
        }
        Icon::Save | Icon::Export => {
            // A tray with an arrow into it (save) or up out of it (export).
            let up = if icon == Icon::Export { -1.0 } else { 1.0 };
            let tray = [(-0.75, 0.2), (-0.75, 0.75), (0.75, 0.75), (0.75, 0.2)];
            p.add(Shape::line(tray.iter().map(|&(x, y)| ctr + vec2(x, y) * r).collect(), s));
            let mid = ctr + vec2(0.0, -0.2) * r;
            let tip = mid + vec2(0.0, up * r * 0.5);
            p.line_segment([mid - vec2(0.0, up * r * 0.5), tip], s);
            for x in [-0.32, 0.32] {
                p.line_segment([tip, tip + vec2(x, -up * 0.32) * r], s);
            }
        }
        Icon::Sculpt => {
            p.line_segment([ctr + vec2(0.7, -0.75) * r, ctr + vec2(-0.15, 0.1) * r], Stroke::new(s.width * 1.6, c));
            fill_poly(vec![ctr + vec2(-0.02, 0.22) * r, ctr + vec2(-0.75, 0.75) * r, ctr + vec2(-0.28, -0.04) * r]);
        }
        Icon::Smooth => {
            for dy in [-0.4, 0.05, 0.5] {
                let pts = (0..=14).map(|i| i as f32 / 14.0 * 2.0 - 1.0);
                let pts: Vec<Pos2> = pts.map(|t| ctr + vec2(t * 0.8, dy + (t * PI).sin() * 0.16) * r).collect();
                p.add(Shape::line(pts, s));
            }
        }
        Icon::Invert => {
            p.circle_stroke(ctr, r * 0.72, s);
            p.add(Shape::convex_polygon(arc(-0.5 * PI, 0.5 * PI, r * 0.72, ctr), c, rim));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::MASK_BLUE;

    #[test]
    fn warm_accents_turn_gold_and_text_colors_silver() {
        assert!(Metal::of(Color32::from_rgb(0xEB, 0xB0, 0x50)).gold, "the Meadow gold accent");
        let text = Metal::of(Color32::from_rgb(222, 218, 236));
        assert!(!text.gold && text.level > 0.95, "the theme's text color is full silver");
        let weak = Metal::of(Color32::from_rgb(222, 218, 236).linear_multiply(0.5));
        assert!(weak.level < text.level, "a disabled icon is dimmer metal");
        let blue = Metal::of(MASK_BLUE);
        assert!(!blue.gold && blue.mid.b() > blue.mid.r(), "other strong colors keep their hue");
    }
}
