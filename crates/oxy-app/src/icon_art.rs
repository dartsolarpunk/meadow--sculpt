//! The drawn icon set: silver and gold on navy, made by
//! `packaging/meadow/make-icons.py` (original art; the two figures are
//! renders of the CC0 human base meshes the app ships).
//!
//! Every icon is one 192 px picture with transparency. It is scaled here to
//! exactly the pixels it covers on screen, once per size, so it stays crisp
//! from a menu row to a start card, and recolored for the few places that
//! need it: all gold (an active icon), dark ink (an icon on a gold button) or
//! a tint (a color with a meaning of its own).

use super::{Icon, cached_texture};
use crate::editor::SelectShape;
use egui::{Color32, Painter, Rect, Vec2, pos2};
use oxy_sculpt::BrushKind;

/// Side of the stored pictures, in pixels.
const NATIVE: usize = 192;
/// The pictures keep a little air around the drawing for its shadow; they are
/// drawn this much bigger than the box asked for, to look as big as line icons.
const GROW: f32 = 1.14;

/// Icons and text on a gold button.
pub const ON_GOLD: Color32 = Color32::from_rgb(34, 24, 10);

macro_rules! art {
    ($name:literal) => {
        Some(($name, include_bytes!(concat!("../assets/icons/", $name, ".webp")).as_slice()))
    };
}

/// An icon's name and picture. The arrows, the drag grip and the fold marks
/// have none: at their size plain strokes read better, so they stay painted.
pub(super) fn icon_art(icon: Icon) -> Option<(&'static str, &'static [u8])> {
    match icon {
        Icon::Undo => art!("undo"),
        Icon::Redo => art!("redo"),
        Icon::Frame => art!("frame"),
        Icon::Ortho => art!("ortho"),
        Icon::Eye => art!("eye"),
        Icon::EyeOff => art!("eye_off"),
        Icon::Mask => art!("mask"),
        Icon::Groups => art!("groups"),
        Icon::Plus => art!("plus"),
        Icon::Help => art!("help"),
        Icon::Sphere => art!("sphere"),
        Icon::Cube => art!("cube"),
        Icon::Plane => art!("plane"),
        Icon::Cylinder => art!("cylinder"),
        Icon::Cone => art!("cone"),
        Icon::Torus => art!("torus"),
        Icon::Disc => art!("disc"),
        Icon::Tube => art!("brush_tube"),
        Icon::Spheres => art!("spheres"),
        Icon::Text => art!("text"),
        Icon::HumanFemale => art!("human_female"),
        Icon::HumanMale => art!("human_male"),
        Icon::Empty => art!("empty"),
        Icon::Open => art!("open"),
        Icon::Save => art!("save"),
        Icon::Import => art!("import"),
        Icon::Export => art!("export"),
        Icon::Sculpt => art!("sculpt"),
        Icon::Smooth => art!("smooth"),
        Icon::Invert => art!("invert"),
        Icon::Orbit => art!("orbit"),
        Icon::Pan => art!("pan"),
        Icon::Zoom => art!("zoom"),
        Icon::Solo => art!("solo"),
        Icon::Shading => art!("shading"),
        Icon::PaintStroke => art!("paint_stroke"),
        Icon::Xray => art!("xray"),
        Icon::Wireframe => art!("wireframe"),
        Icon::Transform => art!("transform"),
        Icon::Lens => art!("lens"),
        Icon::Floor => art!("floor"),
        Icon::PanelRight => art!("panel_right"),
        Icon::PanelLeft => art!("panel_left"),
        Icon::ModeFaces => art!("mode_faces"),
        Icon::ModeEdges => art!("mode_edges"),
        Icon::ModePoints => art!("mode_points"),
        Icon::ModeAuto => art!("mode_auto"),
        Icon::Selection(SelectShape::Rectangle) => art!("select_rectangle"),
        Icon::Selection(SelectShape::Lasso) => art!("select_lasso"),
        Icon::Selection(SelectShape::Circle) => art!("select_circle"),
        Icon::Selection(SelectShape::Ellipse) => art!("select_ellipse"),
        Icon::Selection(SelectShape::Curve) => art!("select_curve"),
        Icon::CutLine => art!("cut_line"),
        Icon::TransportFirst => art!("first_frame"),
        Icon::TransportBack => art!("step_back"),
        Icon::Play => art!("play"),
        Icon::Pause => art!("pause"),
        Icon::TransportForward => art!("step_forward"),
        Icon::TransportLast => art!("last_frame"),
        Icon::Stop => art!("stop"),
        Icon::Loop => art!("loop"),
        Icon::Gear => art!("gear"),
        Icon::Live => art!("live"),
        Icon::HideUi => art!("hide_ui"),
        Icon::ShowUi => art!("show_ui"),
        Icon::Mirror => art!("mirror"),
        Icon::Levels => art!("levels"),
        Icon::Up
        | Icon::Down
        | Icon::Grip
        | Icon::ChevronDown
        | Icon::ChevronRight
        | Icon::ChevronUp
        | Icon::ExpandAll
        | Icon::CollapseAll => None,
    }
}

/// A brush's name and picture: what it does to a piece of silver clay, in gold.
fn brush_art(k: BrushKind) -> (&'static str, &'static [u8]) {
    let art = match k {
        BrushKind::Draw => art!("brush_draw"),
        BrushKind::Clay => art!("brush_clay"),
        BrushKind::ClayStrips => art!("brush_clay_strips"),
        BrushKind::Smooth => art!("brush_smooth"),
        BrushKind::Inflate => art!("brush_inflate"),
        BrushKind::Flatten => art!("brush_flatten"),
        BrushKind::Amplify => art!("brush_amplify"),
        BrushKind::SceneProject => art!("brush_scene_project"),
        BrushKind::Pinch => art!("brush_pinch"),
        BrushKind::Crease => art!("brush_crease"),
        BrushKind::Layer => art!("brush_layer"),
        BrushKind::Grab => art!("brush_grab"),
        BrushKind::SnakeHook => art!("brush_snake_hook"),
        BrushKind::TopoMove => art!("brush_topo_move"),
        BrushKind::KelvinGrab => art!("brush_kelvin_grab"),
        BrushKind::KelvinTwist => art!("brush_kelvin_twist"),
        BrushKind::KelvinScale => art!("brush_kelvin_scale"),
        BrushKind::CurveMove => art!("brush_curve_move"),
        BrushKind::Mask => art!("brush_mask"),
        BrushKind::Paint => art!("brush_paint"),
        BrushKind::PaintGroups => art!("brush_paint_groups"),
        BrushKind::Polish => art!("brush_polish"),
        BrushKind::PlanarTrim => art!("brush_planar_trim"),
        BrushKind::Noise => art!("brush_noise"),
        BrushKind::SharpCrease => art!("brush_sharp_crease"),
        BrushKind::InsertPrimitive => art!("brush_insert_primitive"),
        BrushKind::Tube => art!("brush_tube"),
        BrushKind::PlaneClip => art!("brush_plane_clip"),
        BrushKind::LineSplit => art!("brush_line_split"),
        BrushKind::CutAway => art!("brush_cut_away"),
    };
    art.unwrap_or(("", &[]))
}

/// How a picture is recolored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Look {
    /// As drawn: silver with its details in gold.
    Natural,
    /// All gold.
    Gold,
    /// Dark, for a gold button.
    Ink,
    /// Shades of one color (kept to 16 steps a channel, so few textures).
    Tint(u8, u8, u8),
}

/// What an icon asked for in `c` looks like, and how strongly it shows
/// (weak and disabled colors give fainter icons).
pub(super) fn look(c: Color32) -> (Look, f32) {
    let [r, g, b, a] = c.to_srgba_unmultiplied().map(|v| v as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
    let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if lum < 0.16 {
        return (Look::Ink, a);
    }
    if sat > 0.4 && max > 0.3 {
        return if (18.0..=70.0).contains(&super::chrome::hue_degrees(r, g, b)) {
            (Look::Gold, (max / 0.85).min(1.0) * a)
        } else {
            let q = |v: f32| ((v * 15.0).round() * 17.0) as u8;
            (Look::Tint(q(r), q(g), q(b)), a)
        };
    }
    (Look::Natural, ((lum / 0.62).clamp(0.4, 1.0) * a).max(0.25 * a))
}

type Rgb = [f32; 3];

fn ramp(t: f32, stops: &[(f32, [u8; 3])]) -> Rgb {
    let at = |c: [u8; 3]| c.map(|v| v as f32 / 255.0);
    let t = t.clamp(0.0, 1.0);
    for w in stops.windows(2) {
        let ((t0, a), (t1, b)) = (w[0], w[1]);
        if t <= t1 {
            let k = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
            let (a, b) = (at(a), at(b));
            return [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * k);
        }
    }
    at(stops[stops.len() - 1].1)
}

fn recolor(c: Rgb, look: Look) -> Rgb {
    let lum = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    match look {
        Look::Natural => c,
        Look::Gold => ramp(
            lum,
            &[
                (0.0, [0x2A, 0x18, 0x06]),
                (0.25, [0x86, 0x54, 0x1A]),
                (0.5, [0xD2, 0x95, 0x3C]),
                (0.75, [0xF3, 0xC0, 0x66]),
                (1.0, [0xFF, 0xF0, 0xCC]),
            ],
        ),
        Look::Ink => ramp(lum * lum, &[(0.0, [0x14, 0x12, 0x12]), (1.0, [0x5A, 0x3E, 0x16])]),
        Look::Tint(r, g, b) => {
            let t = [r, g, b].map(|v| v as f32 / 255.0);
            if lum < 0.6 { t.map(|v| v * (0.2 + 0.8 * lum / 0.6)) } else { t.map(|v| v + (1.0 - v) * (lum - 0.6)) }
        }
    }
}

/// Averages of the source pixels under each of `out` pixels along one axis:
/// the first source pixel and the weight of each from there.
fn coverage(source: usize, out: usize) -> Vec<(usize, Vec<f32>)> {
    let step = source as f32 / out as f32;
    (0..out)
        .map(|i| {
            let (from, to) = (i as f32 * step, (i + 1) as f32 * step);
            let first = from.floor() as usize;
            let last = (to.ceil() as usize).clamp(first + 1, source);
            let weights =
                (first..last).map(|p| ((to.min(p as f32 + 1.0) - from.max(p as f32)).max(0.0)) / step).collect();
            (first, weights)
        })
        .collect()
}

/// Decode a picture, recolor it and scale it down to `px` pixels a side.
fn picture(bytes: &[u8], px: usize, look: Look) -> egui::ColorImage {
    let empty = || egui::ColorImage::filled([px.max(1); 2], Color32::TRANSPARENT);
    let Ok(img) = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP) else { return empty() };
    let img = img.into_rgba8();
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 || px == 0 {
        return empty();
    }
    // Premultiplied, so clear pixels don't darken the edges.
    let source: Vec<[f32; 4]> = img
        .pixels()
        .map(|p| {
            let a = p.0[3] as f32 / 255.0;
            let c = recolor([p.0[0], p.0[1], p.0[2]].map(|v| v as f32 / 255.0), look);
            [c[0] * a, c[1] * a, c[2] * a, a]
        })
        .collect();
    let sum = |mut at: [f32; 4], p: [f32; 4], k: f32| {
        for (a, v) in at.iter_mut().zip(p) {
            *a += v * k;
        }
        at
    };
    let (across, down) = (coverage(w, px), coverage(h, px));
    let mut rows = Vec::with_capacity(px * h);
    for y in 0..h {
        for (first, weights) in &across {
            rows.push(weights.iter().enumerate().fold([0.0; 4], |t, (i, k)| sum(t, source[y * w + first + i], *k)));
        }
    }
    let mut out = Vec::with_capacity(px * px);
    for (first, weights) in &down {
        for x in 0..px {
            let p = weights.iter().enumerate().fold([0.0; 4], |t, (i, k)| sum(t, rows[(first + i) * px + x], *k));
            let [r, g, b, a] = p.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
            out.push(Color32::from_rgba_premultiplied(r, g, b, a));
        }
    }
    egui::ColorImage::new([px, px], out)
}

/// Draw a picture centered in `rect`, on whole pixels.
fn paint(p: &Painter, rect: Rect, name: &'static str, bytes: &'static [u8], look: Look, level: f32) {
    if level <= 0.0 || !rect.is_positive() {
        return;
    }
    let ppp = p.pixels_per_point().max(0.1);
    let side = rect.width().min(rect.height());
    let px = ((side * ppp).round() as usize).clamp(6, NATIVE);
    let tex = cached_texture(p.ctx(), ("icon_art", name, look, px), || picture(bytes, px, look));
    let size = if side * ppp > NATIVE as f32 { side } else { px as f32 / ppp };
    let min = rect.center() - Vec2::splat(size * 0.5);
    let min = pos2((min.x * ppp).round() / ppp, (min.y * ppp).round() / ppp);
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    p.image(tex.id(), Rect::from_min_size(min, Vec2::splat(size)), uv, Color32::WHITE.gamma_multiply(level.min(1.0)));
}

/// Paint an icon for the color `c` (see [`look`]). False: it has no picture.
pub(super) fn paint_icon_art(p: &Painter, rect: Rect, icon: Icon, c: Color32) -> bool {
    let Some((name, bytes)) = icon_art(icon) else { return false };
    let (look, level) = look(c);
    paint(p, rect.scale_from_center(GROW), name, bytes, look, level);
    true
}

/// Paint a brush's picture; `ink` for one on a gold button.
pub(super) fn paint_brush_art(p: &Painter, rect: Rect, k: BrushKind, ink: bool) {
    let (name, bytes) = brush_art(k);
    paint(p, rect, name, bytes, if ink { Look::Ink } else { Look::Natural }, 1.0);
}

/// A brush's picture as a texture for tiles that take one.
pub(super) fn brush_picture_texture(ctx: &egui::Context, k: BrushKind) -> egui::TextureHandle {
    let px = ((52.0 * ctx.pixels_per_point()).round() as usize).clamp(48, NATIVE);
    let (name, bytes) = brush_art(k);
    cached_texture(ctx, ("brush_art", name, px), || picture(bytes, px, Look::Natural))
}

/// The slider's sculpted handle, in silver and gold, `side` points big.
pub(super) fn handle_texture(ctx: &egui::Context, side: f32) -> egui::TextureHandle {
    let px = ((side * ctx.pixels_per_point()).round() as usize).clamp(12, NATIVE);
    cached_texture(ctx, ("icon_art", "handle", px), || {
        picture(include_bytes!("../assets/icons/handle.webp"), px, Look::Natural)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opaque(img: &egui::ColorImage) -> usize {
        img.pixels.iter().filter(|p| p.a() > 128).count()
    }

    #[test]
    fn every_icon_with_art_decodes_and_scales() {
        let mut seen = std::collections::HashMap::new();
        for icon in Icon::ALL {
            let Some((name, bytes)) = icon_art(icon) else { continue };
            assert_eq!(seen.insert(name, icon), None, "{icon:?} shares its picture");
            let img = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP).expect(name);
            assert_eq!((img.width() as usize, img.height() as usize), (NATIVE, NATIVE), "{name}");
            for px in [16, 27, 64] {
                let img = picture(bytes, px, Look::Natural);
                assert_eq!(img.size, [px, px]);
                let share = opaque(&img) as f32 / (px * px) as f32;
                assert!((0.05..0.98).contains(&share), "{name} at {px} px covers {share}");
            }
        }
        for shape in SelectShape::ALL {
            assert!(icon_art(Icon::Selection(shape)).is_some_and(|(_, b)| opaque(&picture(b, 24, Look::Gold)) > 10));
        }
        assert!(seen.len() > 55, "{} icons have art", seen.len());
        // Only what is better as plain strokes is painted.
        let painted: Vec<Icon> = Icon::ALL.into_iter().filter(|i| icon_art(*i).is_none()).collect();
        assert_eq!(painted.len(), 8, "{painted:?}");
    }

    #[test]
    fn every_brush_has_its_own_picture() {
        let small: Vec<_> = BrushKind::ALL.iter().map(|k| picture(brush_art(*k).1, 32, Look::Natural)).collect();
        for (i, k) in BrushKind::ALL.iter().enumerate() {
            assert!(opaque(&small[i]) > 200, "{k:?}");
            assert_eq!(small[i].pixels[0].a(), 0, "{k:?}: corners are clear");
            for j in i + 1..small.len() {
                // Told apart at the size of a toolbar button, not only pixel for pixel.
                let diff: u32 = small[i]
                    .pixels
                    .iter()
                    .zip(&small[j].pixels)
                    .map(|(a, b)| a.r().abs_diff(b.r()) as u32 + a.g().abs_diff(b.g()) as u32)
                    .sum();
                assert!(diff / 1024 > 8, "{k:?} looks like {:?} ({})", BrushKind::ALL[j], diff / 1024);
            }
        }
    }

    #[test]
    fn the_color_asked_for_picks_the_look() {
        assert_eq!(look(Color32::from_rgb(0xEB, 0xB0, 0x50)).0, Look::Gold, "the gold accent");
        assert_eq!(look(ON_GOLD), (Look::Ink, 1.0), "dark on a gold button");
        let (text, full) = look(Color32::from_rgb(222, 229, 238));
        assert_eq!((text, full), (Look::Natural, 1.0));
        let (weak, faint) = look(Color32::from_rgb(222, 229, 238).gamma_multiply(0.4));
        assert!(weak == Look::Natural && faint < 0.6, "disabled icons are faint: {faint}");
        assert!(matches!(look(crate::widgets::MASK_BLUE).0, Look::Tint(r, _, b) if b > r));
        // Ink is dark all over, gold is warm all over.
        let bytes = icon_art(Icon::Cube).unwrap().1;
        assert!(picture(bytes, 24, Look::Ink).pixels.iter().all(|p| p.r() < 110));
        assert!(picture(bytes, 24, Look::Gold).pixels.iter().all(|p| p.r() >= p.b()));
    }

    #[test]
    fn scaling_keeps_the_light() {
        let w: Vec<f32> = coverage(192, 27).iter().map(|(_, w)| w.iter().sum()).collect();
        assert!(w.iter().all(|s| (s - 1.0).abs() < 1e-3), "{w:?}");
        assert_eq!(coverage(4, 2), vec![(0, vec![0.5, 0.5]), (2, vec![0.5, 0.5])]);
    }
}
