//! Hand-drawn icons and small widgets that make the interface friendlier.
//!
//! Every icon is painted procedurally with egui's painter: original work
//! (no icon fonts or third-party assets), crisp at any UI scale, and
//! automatically consistent with the theme colors.
//!
//! Brush icons show a cross-section of the surface: the clay profile after
//! the brush, with a dashed line for the surface before it where that helps
//! explain the effect (Smooth, Flatten, Pinch…).

use egui::{Color32, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};
use oxy_sculpt::BrushKind;

/// The drawn silver-and-gold pictures.
#[path = "icon_art.rs"]
mod art;
/// The silver-and-gold icon style (Midnight Meadow) and the line versions of
/// the newer icons.
#[path = "chrome_icons.rs"]
mod chrome;
pub use art::ON_GOLD;
pub use chrome::{Ink, chrome_icons, set_chrome_icons};

/// The Theme window's Icons choice, explained.
pub const ICON_STYLE_TIP: &str = "How the icons are drawn: sculpted silver with gold details (each brush shows what it does to a piece of clay), or the earlier painted icons: flat line icons and clay brush balls in the Brush icons color.";

pub const ACCENT: Color32 = Color32::from_rgb(0xE0, 0x7A, 0x4F);
pub const MASK_BLUE: Color32 = Color32::from_rgb(110, 150, 255);
#[allow(dead_code)]
const PAINT_TEAL: Color32 = Color32::from_rgb(70, 180, 160);
const GROUP_AMBER: Color32 = Color32::from_rgb(230, 160, 60);
const CLAY_TOP: Color32 = Color32::from_rgb(0xD9, 0x9A, 0x78);
const CLAY_BOTTOM: Color32 = Color32::from_rgb(0x7A, 0x45, 0x30);
const CLAY_EDGE: Color32 = Color32::from_rgb(0xF2, 0xC2, 0xA4);

/// The lit side of the clay in painted icons (the cube, sphere and figure
/// tiles, brush cross-sections), in the brush icons' clay color.
fn clay_top() -> Color32 {
    brush_clay().map_or(CLAY_TOP, |[r, g, b]| lerp_color(Color32::from_rgb(r, g, b), Color32::WHITE, 0.22))
}

/// The shadowed side of the clay in painted icons.
fn clay_bottom() -> Color32 {
    brush_clay().map_or(CLAY_BOTTOM, |[r, g, b]| lerp_color(Color32::from_rgb(r, g, b), Color32::BLACK, 0.55))
}

/// The clay's lit edge in painted icons.
fn clay_edge() -> Color32 {
    brush_clay().map_or(CLAY_EDGE, |[r, g, b]| lerp_color(Color32::from_rgb(r, g, b), Color32::WHITE, 0.55))
}
#[allow(dead_code)]
const GHOST: Color32 = Color32::from_gray(150);

pub(crate) fn preview_tint_checkbox(ui: &mut Ui, enabled: &mut bool) {
    ui.switch(enabled, "Preview tint")
        .on_hover_text("Tint primitive, Tube and OxySpheres previews blue. Turn off to see their viewport material.");
}

/// Say what a control the app draws itself is, for screen readers and for an
/// agent (`agent_screen`). `on` is for the ones that toggle.
pub fn named(response: &egui::Response, on: Option<bool>, name: &str) {
    response.widget_info(|| match on {
        Some(on) => egui::WidgetInfo::selected(Role::Button, response.enabled(), on, name),
        None => egui::WidgetInfo::labeled(Role::Button, response.enabled(), name),
    });
}

/// The same for a surface worked by dragging: a bar, a curve, a canvas.
pub fn named_area(response: &egui::Response, name: &str) {
    response.widget_info(|| egui::WidgetInfo::labeled(Role::Unknown, response.enabled(), name));
}

/// One-line explanation of each brush, shown in tooltips.
pub fn brush_description(k: BrushKind) -> &'static str {
    match k {
        BrushKind::Draw => "Raises the surface into a soft bump. Alt carves in.",
        BrushKind::Clay => "Builds up flat-topped layers of clay. Alt removes clay.",
        BrushKind::ClayStrips => "Lays down square strips of clay, like a flat tool.",
        BrushKind::Smooth => "Evens out bumps and noise. Hold Shift with any brush.",
        BrushKind::Inflate => "Puffs the surface outward along its normals. Alt deflates.",
        BrushKind::Flatten => "Pushes the surface toward a flat plane.",
        BrushKind::Amplify => {
            "Exaggerates existing bumps and recesses. Alt reduces that contrast without smoothing the form away."
        }
        BrushKind::SceneProject => {
            "Projects the surface onto other visible pieces in the scene. Alt projects along the surface normal instead of the view."
        }
        BrushKind::Pinch => "Pulls the surface together to sharpen edges and ridges.",
        BrushKind::Crease => "Cuts a sharp groove, for wrinkles and folds. Alt raises a ridge.",
        BrushKind::Layer => "Raises an even plateau of fixed height, however often you go over it.",
        BrushKind::Grab => "Drag to move a whole region of the surface. Alt moves it along the surface normal.",
        BrushKind::SnakeHook => {
            "Pulls out long shapes like horns and tentacles. Alt pulls straight out along the normal."
        }
        BrushKind::TopoMove => "Moves only the connected surface under the brush; nearby separate parts stay put.",
        BrushKind::Polish => "Flattens small bumps without shrinking the form.",
        BrushKind::PlanarTrim => "Cuts the surface down to a plane. Alt fills up to it.",
        BrushKind::Noise => "Adds procedural surface noise. Adjust the noise scale below.",
        BrushKind::SharpCrease => {
            "Cuts a crisp V-shaped crease along the stroke, for hard folds, seams and panel lines. Alt raises a sharp ridge."
        }
        BrushKind::KelvinGrab => {
            "Pulls the surface and its surroundings elastically. Alt pulls along the surface normal."
        }
        BrushKind::KelvinTwist => "Drag sideways to twist around the contact normal. Alt reverses the twist.",
        BrushKind::KelvinScale => {
            "Drag up to expand or down to contract around the contact. Alt reverses the response."
        }
        BrushKind::CurveMove => {
            "Draw a curve along a part (an arm, a tail), then drag its points: the mesh around it bends and stretches to follow. Masked areas stay put."
        }
        BrushKind::Mask => "Paints a mask that protects areas from other brushes. Alt unmasks.",
        BrushKind::Paint => "Paints color onto the surface. Hold Shift to smooth colors or Alt to erase paint.",
        BrushKind::PaintGroups => {
            "Paints face groups: each stroke makes a new group. Alt grows the group where the stroke starts."
        }
        BrushKind::InsertPrimitive => "Inserts 3D primitives onto the surface with auto-masking.",
        BrushKind::Tube => {
            "Drag a path to add a tube along it to this piece (horns, tentacles, cables). Drag its points to reshape it, Shift+drag for thickness, then Accept."
        }
        BrushKind::PlaneClip => {
            "Flattens geometry to a screen-drawn plane (Curve) or flattens inside a rectangle, lasso, circle or ellipse. Alt flips the side or region."
        }
        BrushKind::LineSplit => {
            "Adds edges along the drawn line or shape and creates a face group. Hold Alt to group the opposite side or the outside of a closed shape."
        }
        BrushKind::CutAway => {
            "Trims away one side of a screen-drawn plane and caps it (Curve), or removes faces inside a closed shape and closes the holes. Alt flips the side or region."
        }
    }
}

fn bump(x: f32, w: f32) -> f32 {
    (-(x / w) * (x / w)).exp()
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Surface height after the brush at `x` in -1..1 (0 = untouched; ~±0.8 max).
pub fn brush_profile(k: BrushKind, x: f32) -> f32 {
    let a = x.abs();
    match k {
        BrushKind::Draw => 0.55 * bump(x, 0.42),
        BrushKind::Clay => 0.42 * (1.7 * bump(x, 0.55)).min(1.0),
        BrushKind::ClayStrips => 0.32 * smoothstep(0.62, 0.5, a) + 0.14 * smoothstep(0.32, 0.24, a),
        BrushKind::Smooth => 0.06 * (x * 9.0).sin() * bump(x, 0.7),
        BrushKind::Inflate => 0.62 * (1.0 - (x / 0.72).powi(2)).max(0.0).sqrt(),
        BrushKind::Flatten | BrushKind::PlanarTrim => (0.6 * bump(x, 0.5)).min(0.28),
        // A taller, sharper bump than Flatten's ghost: detail pushed further out.
        BrushKind::Amplify => 0.85 * bump(x, 0.38),
        // A soft mound pulled down onto a flat target underneath.
        BrushKind::SceneProject => 0.22 * bump(x, 0.55) + 0.12 * smoothstep(0.7, 0.35, a),
        BrushKind::Pinch => 0.6 * (-a / 0.13).exp(),
        BrushKind::Crease => -0.45 * (1.0 - a / 0.3).max(0.0) + 0.1 * bump(a - 0.42, 0.16),
        // A narrow V with straight walls and a crisp shoulder.
        BrushKind::SharpCrease => -0.6 * (1.0 - a / 0.16).max(0.0) + 0.06 * bump(a - 0.24, 0.08),
        BrushKind::Layer => 0.3 * smoothstep(0.62, 0.52, a),
        BrushKind::Grab => 0.55 * bump(x - 0.3, 0.38),
        BrushKind::SnakeHook => 0.85 * bump(x - 0.1, 0.13) + 0.1 * bump(x, 0.5),
        BrushKind::TopoMove => {
            0.28 * smoothstep(0.3, 0.2, (x + 0.5).abs()) + 0.5 * smoothstep(0.3, 0.2, (x - 0.45).abs())
        }
        BrushKind::KelvinGrab => 0.52 * bump(x - 0.25, 0.35) - 0.14 * bump(x + 0.42, 0.25),
        BrushKind::KelvinTwist => 0.38 * (x * 3.8).sin() * bump(x, 0.62),
        BrushKind::KelvinScale => 0.46 * bump(x, 0.28) - 0.18 * bump(a - 0.55, 0.22),
        BrushKind::CurveMove => 0.5 * bump(x - 0.35, 0.3) + 0.22 * bump(x + 0.15, 0.45),
        BrushKind::Polish => 0.32 * bump(x, 0.6),
        BrushKind::Noise => {
            (0.1 * ((x * 13.0).sin() + 0.6 * (x * 29.0 + 1.0).sin() + 0.4 * (x * 47.0 + 2.0).sin()) + 0.08)
                * bump(x, 0.6)
        }
        BrushKind::Mask => 0.18 * bump(x, 0.8),
        // Paint leaves the shape alone: the same gentle surface, wider.
        BrushKind::Paint => 0.14 * bump(x, 1.1),
        // Flat, like Paint: groups don't change the shape.
        BrushKind::PaintGroups => 0.12 * bump(x, 1.2),
        BrushKind::InsertPrimitive => 0.65 * bump(x, 0.35),
        // A tube rising out of the surface and curling over.
        BrushKind::Tube => 0.5 * bump(x + 0.2, 0.18) + 0.35 * bump(x - 0.25, 0.22),
        BrushKind::PlaneClip => 0.38 * (x + 0.5).clamp(0.0, 1.0),
        BrushKind::LineSplit => 0.48 * bump(x - 0.2, 0.3) - 0.2 * bump(x + 0.4, 0.25),
        BrushKind::CutAway => {
            if x > 0.05 {
                0.42
            } else {
                -0.25 * bump(x + 0.4, 0.35)
            }
        }
    }
}

/// Surface before the brush, drawn dashed where it explains the effect.
#[allow(dead_code)]
fn brush_ghost(k: BrushKind, x: f32) -> Option<f32> {
    match k {
        BrushKind::Smooth => Some(0.26 * (x * 9.0).sin() * bump(x, 0.7)),
        BrushKind::Flatten | BrushKind::PlanarTrim => Some(0.6 * bump(x, 0.5)),
        BrushKind::Amplify => Some(0.45 * bump(x, 0.45)),
        BrushKind::SceneProject => Some(0.55 * bump(x, 0.5)),
        BrushKind::Pinch => Some(0.38 * bump(x, 0.42)),
        BrushKind::Grab => Some(0.55 * bump(x + 0.3, 0.38)),
        BrushKind::KelvinGrab => Some(0.48 * bump(x + 0.25, 0.35)),
        BrushKind::KelvinTwist => Some(0.0),
        BrushKind::KelvinScale => Some(0.25 * bump(x, 0.5)),
        BrushKind::TopoMove => Some(0.28 * smoothstep(0.3, 0.2, (x - 0.45).abs())),
        BrushKind::Polish => Some(0.32 * bump(x, 0.6) + 0.07 * (x * 15.0).sin() * bump(x, 0.6)),
        _ => None,
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

fn arrow(p: &Painter, from: Pos2, to: Pos2, stroke: Stroke) {
    p.line_segment([from, to], stroke);
    let d = (to - from).normalized() * 4.0;
    let n = vec2(-d.y, d.x);
    p.line_segment([to, to - d + n * 0.8], stroke);
    p.line_segment([to, to - d - n * 0.8], stroke);
}

/// Paint a brush icon (surface cross-section) into `rect`.
#[allow(dead_code)]
pub fn paint_brush_icon(p: &Painter, rect: Rect, k: BrushKind) {
    // Neutral gray behind the clay profile. The old 0x26, 0x28, 0x2D well was blue.
    p.rect_filled(rect, rounding(5.0), Color32::from_gray(41));
    let r = rect.shrink(3.0);
    let base = r.top() + r.height() * 0.68;
    let amp = r.height() * 0.55;
    let to_x = |x: f32| r.left() + (x + 1.0) * 0.5 * r.width();
    const N: usize = 40;
    let xs: Vec<f32> = (0..=N).map(|i| i as f32 / N as f32 * 2.0 - 1.0).collect();

    // Clay body: a strip of quads from the surface down to the bottom.
    let mut mesh = egui::Mesh::default();
    for &x in &xs {
        let y = base - brush_profile(k, x) * amp;
        let tint = match k {
            BrushKind::Mask => Some(MASK_BLUE),
            BrushKind::Paint => Some(PAINT_TEAL),
            BrushKind::PaintGroups => Some(GROUP_AMBER),
            _ => None,
        };
        let (top, bottom) = match tint.filter(|_| x.abs() < 0.45) {
            Some(t) => (t, lerp_color(t, clay_bottom(), 0.6)),
            None => (clay_top(), clay_bottom()),
        };
        mesh.colored_vertex(pos2(to_x(x), y), top);
        mesh.colored_vertex(pos2(to_x(x), r.bottom()), bottom);
    }
    for i in 0..N as u32 {
        let (a, b, c, d) = (2 * i, 2 * i + 1, 2 * i + 2, 2 * i + 3);
        mesh.add_triangle(a, b, c);
        mesh.add_triangle(b, d, c);
    }
    p.add(Shape::mesh(mesh));
    let surface: Vec<Pos2> = xs.iter().map(|&x| pos2(to_x(x), base - brush_profile(k, x) * amp)).collect();
    p.add(Shape::line(surface, Stroke::new(1.2, clay_edge())));

    if brush_ghost(k, 0.0).is_some() {
        let ghost: Vec<Pos2> =
            xs.iter().filter_map(|&x| brush_ghost(k, x).map(|y| pos2(to_x(x), base - y * amp))).collect();
        p.extend(Shape::dashed_line(&ghost, Stroke::new(1.0, GHOST), 2.5, 2.0));
    }

    let s = Stroke::new(1.4, Color32::WHITE);
    let at = |x: f32, h: f32| pos2(to_x(x), base - h * amp);
    match k {
        BrushKind::Grab => arrow(p, at(-0.55, 0.75), at(0.05, 0.75), s),
        BrushKind::KelvinGrab => arrow(p, at(-0.45, 0.72), at(0.15, 0.72), s),
        BrushKind::KelvinTwist => {
            let pts: Vec<Pos2> = (0..=8)
                .map(|i| {
                    let a = 0.2 + 0.6 * (i as f32 / 8.0);
                    pos2(to_x(0.35 * a.cos()), base - (0.55 + 0.25 * a.sin()) * amp)
                })
                .collect();
            p.add(Shape::line(pts, s));
            arrow(p, at(0.2, 0.72), at(0.3, 0.82), s);
        }
        BrushKind::KelvinScale => {
            arrow(p, at(0.0, 0.55), at(0.0, 0.85), s);
            arrow(p, at(0.0, 0.25), at(0.0, -0.05), s);
        }
        BrushKind::TopoMove => arrow(p, at(0.45, 0.62), at(0.45, 0.9), s),
        BrushKind::SnakeHook => {
            let pts: Vec<Pos2> =
                (0..=8).map(|i| i as f32 / 8.0).map(|t| at(0.3 + 0.35 * t, 0.35 + 0.55 * t.sqrt())).collect();
            p.add(Shape::line(pts, s));
            arrow(p, at(0.6, 0.83), at(0.68, 0.95), s);
        }
        BrushKind::Inflate => {
            for (x0, x1, h0, h1) in [(-0.45, -0.75, 0.55, 0.8), (0.45, 0.75, 0.55, 0.8), (0.0, 0.0, 0.7, 1.0)] {
                arrow(p, at(x0, h0), at(x1, h1), Stroke::new(1.2, Color32::WHITE));
            }
        }
        BrushKind::PlanarTrim => {
            p.line_segment([at(-1.0, 0.28), at(1.0, 0.28)], Stroke::new(1.4, ACCENT));
        }
        BrushKind::PlaneClip => {
            p.line_segment([at(-0.8, -0.1), at(0.8, 0.5)], Stroke::new(1.4, ACCENT));
        }
        BrushKind::LineSplit => {
            p.line_segment([at(-0.8, -0.2), at(0.8, 0.6)], Stroke::new(1.4, Color32::from_rgb(100, 220, 120)));
        }
        BrushKind::CutAway => {
            p.line_segment([at(-0.8, -0.2), at(0.8, 0.6)], Stroke::new(1.4, Color32::from_rgb(240, 100, 100)));
        }
        BrushKind::CurveMove => {
            // The curve through the part, with its control points.
            let pts: Vec<Pos2> =
                (0..=12).map(|i| i as f32 / 12.0).map(|t| at(-0.7 + 1.2 * t, 0.15 + 0.6 * t * t)).collect();
            p.add(Shape::line(pts, Stroke::new(1.4, ACCENT)));
            for t in [0.0f32, 0.5, 1.0] {
                p.circle_filled(at(-0.7 + 1.2 * t, 0.15 + 0.6 * t * t), 2.2, Color32::WHITE);
            }
        }
        _ => {}
    }
}

/// Generic interface icons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Undo,
    Redo,
    Frame,
    Ortho,
    Eye,
    EyeOff,
    Mask,
    Groups,
    Plus,
    Up,
    Down,
    Help,
    Sphere,
    Cube,
    Plane,
    Cylinder,
    Cone,
    Torus,
    Disc,
    Tube,
    /// OxySpheres: balls that run into each other.
    Spheres,
    Text,
    /// A standing figure (the human base meshes).
    HumanFemale,
    HumanMale,
    /// An empty frame: a scene with no pieces.
    Empty,
    Open,
    Import,
    Save,
    Export,
    /// A sculpting tool (the Sculpt workspace).
    Sculpt,
    /// The on-screen Smooth and Invert keys.
    Smooth,
    Invert,
    Orbit,
    Pan,
    Zoom,
    Solo,
    Shading,
    PaintStroke,
    Xray,
    Wireframe,
    Transform,
    /// Perspective lens (focal length).
    Lens,
    /// A floor grid seen in perspective.
    Floor,
    /// A window with a side panel on the right (show / hide the settings panel).
    PanelRight,
    /// The same with the panel on the left.
    PanelLeft,
    /// Poly Edit element modes (#275): a grid of faces with one filled,
    /// with one edge thick, with its corners as dots, and both together
    /// (Auto: what's under the pointer decides).
    ModeFaces,
    ModeEdges,
    ModePoints,
    ModeAuto,
    Selection(crate::editor::SelectShape),
    CutLine,
    /// Drag handle grip (two vertical columns of dots).
    Grip,
    ChevronDown,
    ChevronRight,
    ChevronUp,
    ExpandAll,
    CollapseAll,
    /// Play bar transport (the physics & animation timeline): first frame,
    /// step back, play, pause, step forward, last frame, stop, loop.
    TransportFirst,
    TransportBack,
    Play,
    Pause,
    TransportForward,
    TransportLast,
    Stop,
    Loop,
    /// Settings (the play bar's physics & animation settings).
    Gear,
    /// The Live switch: a dot sending out waves on both sides.
    Live,
    /// Hide UI (corner brackets pointing out around an open eye) and Show UI
    /// (brackets pointing in around a closed one).
    HideUi,
    ShowUi,
    /// Mirror (symmetry): a dashed axis between a filled half and its outline.
    Mirror,
    /// Subdivision levels: three stacked layers.
    Levels,
}

impl Icon {
    /// Every icon (each selection shape once), for the icon-set coverage test
    /// and the contact sheet. [`Icon::index`] keeps it complete: a new variant
    /// doesn't compile until it has an index, and the test checks every index
    /// is listed here.
    pub const ALL: [Icon; 71] = {
        use crate::editor::SelectShape;
        [
            Icon::Undo,
            Icon::Redo,
            Icon::Frame,
            Icon::Ortho,
            Icon::Eye,
            Icon::EyeOff,
            Icon::Mask,
            Icon::Groups,
            Icon::Plus,
            Icon::Up,
            Icon::Down,
            Icon::Help,
            Icon::Sphere,
            Icon::Cube,
            Icon::Plane,
            Icon::HumanFemale,
            Icon::HumanMale,
            Icon::Empty,
            Icon::Open,
            Icon::Import,
            Icon::Orbit,
            Icon::Pan,
            Icon::Zoom,
            Icon::Solo,
            Icon::Shading,
            Icon::PaintStroke,
            Icon::Xray,
            Icon::Wireframe,
            Icon::Transform,
            Icon::Lens,
            Icon::Floor,
            Icon::PanelRight,
            Icon::PanelLeft,
            Icon::ModeFaces,
            Icon::ModeEdges,
            Icon::ModePoints,
            Icon::ModeAuto,
            Icon::Selection(SelectShape::Rectangle),
            Icon::CutLine,
            Icon::Grip,
            Icon::ChevronDown,
            Icon::ChevronRight,
            Icon::ChevronUp,
            Icon::ExpandAll,
            Icon::CollapseAll,
            Icon::TransportFirst,
            Icon::TransportBack,
            Icon::Play,
            Icon::Pause,
            Icon::TransportForward,
            Icon::TransportLast,
            Icon::Stop,
            Icon::Loop,
            Icon::Gear,
            Icon::Live,
            Icon::HideUi,
            Icon::ShowUi,
            Icon::Mirror,
            Icon::Levels,
            Icon::Cylinder,
            Icon::Cone,
            Icon::Torus,
            Icon::Disc,
            Icon::Tube,
            Icon::Spheres,
            Icon::Text,
            Icon::Save,
            Icon::Export,
            Icon::Sculpt,
            Icon::Smooth,
            Icon::Invert,
        ]
    };

    /// The icon's place in [`Icon::ALL`] (every selection shape shares one).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn index(self) -> usize {
        match self {
            Icon::Undo => 0,
            Icon::Redo => 1,
            Icon::Frame => 2,
            Icon::Ortho => 3,
            Icon::Eye => 4,
            Icon::EyeOff => 5,
            Icon::Mask => 6,
            Icon::Groups => 7,
            Icon::Plus => 8,
            Icon::Up => 9,
            Icon::Down => 10,
            Icon::Help => 11,
            Icon::Sphere => 12,
            Icon::Cube => 13,
            Icon::Plane => 14,
            Icon::HumanFemale => 15,
            Icon::HumanMale => 16,
            Icon::Empty => 17,
            Icon::Open => 18,
            Icon::Import => 19,
            Icon::Orbit => 20,
            Icon::Pan => 21,
            Icon::Zoom => 22,
            Icon::Solo => 23,
            Icon::Shading => 24,
            Icon::PaintStroke => 25,
            Icon::Xray => 26,
            Icon::Wireframe => 27,
            Icon::Transform => 28,
            Icon::Lens => 29,
            Icon::Floor => 30,
            Icon::PanelRight => 31,
            Icon::PanelLeft => 32,
            Icon::ModeFaces => 33,
            Icon::ModeEdges => 34,
            Icon::ModePoints => 35,
            Icon::ModeAuto => 36,
            Icon::Selection(_) => 37,
            Icon::CutLine => 38,
            Icon::Grip => 39,
            Icon::ChevronDown => 40,
            Icon::ChevronRight => 41,
            Icon::ChevronUp => 42,
            Icon::ExpandAll => 43,
            Icon::CollapseAll => 44,
            Icon::TransportFirst => 45,
            Icon::TransportBack => 46,
            Icon::Play => 47,
            Icon::Pause => 48,
            Icon::TransportForward => 49,
            Icon::TransportLast => 50,
            Icon::Stop => 51,
            Icon::Loop => 52,
            Icon::Gear => 53,
            Icon::Live => 54,
            Icon::HideUi => 55,
            Icon::ShowUi => 56,
            Icon::Mirror => 57,
            Icon::Levels => 58,
            Icon::Cylinder => 59,
            Icon::Cone => 60,
            Icon::Torus => 61,
            Icon::Disc => 62,
            Icon::Tube => 63,
            Icon::Spheres => 64,
            Icon::Text => 65,
            Icon::Save => 66,
            Icon::Export => 67,
            Icon::Sculpt => 68,
            Icon::Smooth => 69,
            Icon::Invert => 70,
        }
    }
}

/// Paint an icon into `rect` with color `c`: in the silver-and-gold icon
/// style (the default, see [`chrome_icons`]) as its drawn picture, silver for
/// `c` near the text color, all gold for a warm accent, dark for
/// [`ON_GOLD`], fainter for weak or disabled colors; in the painted style as
/// flat lines in `c`.
pub fn paint_icon(p: &Painter, rect: Rect, icon: Icon, c: Color32) {
    if chrome_icons() {
        chrome::paint_chrome_icon(p, rect, icon, c);
    } else {
        paint_icon_ink(p, rect, icon, &Ink::flat(c));
    }
}

/// Paint one pass of an icon (see [`Ink`]): the whole icon in the painted
/// style, or its shadow, outline, metal body or highlight in the chrome one.
pub(crate) fn paint_icon_ink(p: &Painter, rect: Rect, icon: Icon, ink: &Ink) {
    let c = ink.c;
    let ctr = rect.center();
    let r = rect.width().min(rect.height()) * 0.5;
    let s = ink.stroke((r * 0.14).max(1.3));
    let arc = |from: f32, to: f32, rad: f32| -> Vec<Pos2> {
        (0..=16)
            .map(|i| {
                let t = from + (to - from) * i as f32 / 16.0;
                ctr + vec2(t.cos(), -t.sin()) * rad
            })
            .collect()
    };
    use std::f32::consts::PI;
    match icon {
        Icon::Undo | Icon::Redo => {
            // Arc over the top ending in a downward arrowhead: on the left for
            // undo (counter-clockwise, "go back"), mirrored for redo.
            let mirror = if icon == Icon::Undo { 1.0 } else { -1.0 };
            let pts: Vec<Pos2> = arc(-0.35 * PI, 1.0 * PI, r * 0.6)
                .into_iter()
                .map(|q| pos2(ctr.x + (q.x - ctr.x) * mirror, q.y + r * 0.12))
                .collect();
            let tip = pts[pts.len() - 1];
            p.add(Shape::line(pts, s));
            let h = r * 0.35;
            p.line_segment([tip, tip + vec2(-h, -h)], s);
            p.line_segment([tip, tip + vec2(h, -h)], s);
        }
        Icon::Frame => {
            let b = Rect::from_center_size(ctr, Vec2::splat(r * 1.5));
            let l = r * 0.45;
            for (corner, dx, dy) in [
                (b.left_top(), 1.0, 1.0),
                (b.right_top(), -1.0, 1.0),
                (b.left_bottom(), 1.0, -1.0),
                (b.right_bottom(), -1.0, -1.0),
            ] {
                p.line_segment([corner, corner + vec2(dx * l, 0.0)], s);
                p.line_segment([corner, corner + vec2(0.0, dy * l)], s);
            }
            p.circle_filled(ctr, r * 0.16, ink.accent);
        }
        Icon::Ortho | Icon::Cube => {
            // Isometric cube: three faces.
            let h = r * 0.78;
            let top = ctr + vec2(0.0, -h);
            let lt = ctr + vec2(-h * 0.87, -h * 0.5);
            let rt = ctr + vec2(h * 0.87, -h * 0.5);
            let lb = ctr + vec2(-h * 0.87, h * 0.5);
            let rb = ctr + vec2(h * 0.87, h * 0.5);
            let bot = ctr + vec2(0.0, h);
            if icon == Icon::Cube {
                let f = |k: f32| ink.body(k);
                p.add(Shape::convex_polygon(vec![top, rt, ctr, lt], f(1.0), Stroke::NONE));
                p.add(Shape::convex_polygon(vec![lt, ctr, bot, lb], f(0.65), Stroke::NONE));
                p.add(Shape::convex_polygon(vec![ctr, rt, rb, bot], f(0.3), Stroke::NONE));
            } else {
                p.add(Shape::closed_line(vec![top, rt, rb, bot, lb, lt], s));
                p.line_segment([lt, ctr], s);
                p.line_segment([rt, ctr], s);
                p.line_segment([ctr, bot], s);
            }
        }
        Icon::Eye | Icon::EyeOff => {
            let w = r * 0.9;
            let mut upper = arc(0.2 * PI, 0.8 * PI, w * 1.25);
            for q in &mut upper {
                q.y += w * 0.72;
            }
            let lower: Vec<Pos2> = upper.iter().map(|q| pos2(q.x, 2.0 * ctr.y - q.y)).collect();
            p.add(Shape::line(upper, s));
            p.add(Shape::line(lower, s));
            p.circle_filled(ctr, r * 0.28, ink.accent);
            if icon == Icon::EyeOff {
                p.line_segment([ctr + vec2(-r * 0.8, r * 0.8), ctr + vec2(r * 0.8, -r * 0.8)], s);
            }
        }
        Icon::Mask => {
            p.circle_stroke(ctr, r * 0.7, s);
            let half: Vec<Pos2> = arc(0.5 * PI, 1.5 * PI, r * 0.7);
            p.add(Shape::convex_polygon(half, ink.fixed(MASK_BLUE), Stroke::NONE));
        }
        Icon::Groups => {
            let q = r * 0.62;
            let colors = [
                Color32::from_rgb(0xE0, 0x7A, 0x4F),
                Color32::from_rgb(0x6F, 0xB5, 0x8E),
                Color32::from_rgb(0x6E, 0x96, 0xE0),
                Color32::from_rgb(0xD6, 0xC0, 0x5A),
            ];
            for (i, col) in colors.iter().enumerate() {
                let o = vec2(if i % 2 == 0 { -q } else { 0.08 * r }, if i < 2 { -q } else { 0.08 * r });
                p.rect_filled(Rect::from_min_size(ctr + o, Vec2::splat(q * 0.92)), 1.5, ink.fixed(*col));
            }
        }
        Icon::Plus => {
            let l = r * 0.6;
            p.line_segment([ctr - vec2(l, 0.0), ctr + vec2(l, 0.0)], s);
            p.line_segment([ctr - vec2(0.0, l), ctr + vec2(0.0, l)], s);
        }
        Icon::Up | Icon::Down => {
            let d = if icon == Icon::Up { -1.0 } else { 1.0 };
            let l = r * 0.5;
            p.add(Shape::line(
                vec![ctr + vec2(-l, -d * l * 0.5), ctr + vec2(0.0, d * l * 0.5), ctr + vec2(l, -d * l * 0.5)],
                s,
            ));
        }
        Icon::ChevronDown => {
            let l = r * 0.55;
            p.add(Shape::line(vec![ctr + vec2(-l, -l * 0.4), ctr + vec2(0.0, l * 0.5), ctr + vec2(l, -l * 0.4)], s));
        }
        Icon::ChevronRight => {
            let l = r * 0.55;
            p.add(Shape::line(vec![ctr + vec2(-l * 0.4, -l), ctr + vec2(l * 0.5, 0.0), ctr + vec2(-l * 0.4, l)], s));
        }
        Icon::ChevronUp => {
            let l = r * 0.55;
            p.add(Shape::line(vec![ctr + vec2(-l, l * 0.4), ctr + vec2(0.0, -l * 0.5), ctr + vec2(l, l * 0.4)], s));
        }
        Icon::ExpandAll => {
            let l = r * 0.48;
            let dy = r * 0.32;
            for y_off in [-dy, dy] {
                p.add(Shape::line(
                    vec![
                        ctr + vec2(-l, y_off - l * 0.35),
                        ctr + vec2(0.0, y_off + l * 0.45),
                        ctr + vec2(l, y_off - l * 0.35),
                    ],
                    s,
                ));
            }
        }
        Icon::CollapseAll => {
            let l = r * 0.48;
            let dx = r * 0.32;
            for x_off in [-dx, dx] {
                p.add(Shape::line(
                    vec![
                        ctr + vec2(x_off - l * 0.35, -l),
                        ctr + vec2(x_off + l * 0.45, 0.0),
                        ctr + vec2(x_off - l * 0.35, l),
                    ],
                    s,
                ));
            }
        }
        Icon::Help => {
            p.circle_stroke(ctr, r * 0.75, s);
            p.text(ctr, egui::Align2::CENTER_CENTER, "?", egui::FontId::proportional(r * 1.1), c);
        }
        Icon::CutLine => {
            p.line_segment([ctr + vec2(-0.73, 0.58) * r, ctr + vec2(0.73, -0.58) * r], s);
        }
        Icon::Selection(shape) => {
            use crate::editor::SelectShape::*;
            let polygon = |points: &[(f32, f32)]| points.iter().map(|&(x, y)| ctr + vec2(x, y) * r).collect::<Vec<_>>();
            match shape {
                Rectangle => {
                    p.rect_stroke(Rect::from_center_size(ctr, vec2(1.45, 1.05) * r), 0.0, s, egui::StrokeKind::Middle);
                }
                Circle => {
                    p.circle_stroke(ctr, r * 0.63, s);
                }
                Ellipse => {
                    p.add(Shape::ellipse_stroke(ctr, vec2(0.77, 0.44) * r, s));
                }
                Lasso => {
                    let point = |x, y| ctr + vec2(x, y) * r;
                    let knot = point(0.33, 0.28);
                    let bend = point(-0.72, -0.03);
                    for points in [
                        [knot, point(1.24, -0.32), point(-0.39, -1.03), bend],
                        [bend, point(-1.03, 0.65), point(-0.12, 0.62), knot],
                        [knot, point(0.4, 0.53), point(0.57, 0.38), point(0.75, 0.74)],
                    ] {
                        p.add(egui::epaint::CubicBezierShape::from_points_stroke(
                            points,
                            false,
                            Color32::TRANSPARENT,
                            s,
                        ));
                    }
                }
                Curve => {
                    let pts = polygon(&[(-0.75, 0.5), (-0.25, -0.5), (0.29, 0.2), (0.72, -0.38)]);
                    p.add(egui::epaint::CubicBezierShape::from_points_stroke(
                        [pts[0], pts[1], pts[2], pts[3]],
                        false,
                        Color32::TRANSPARENT,
                        s,
                    ));
                    for i in [0, 3] {
                        p.circle_filled(pts[i], 1.6, ink.accent);
                    }
                }
            }
        }
        Icon::Sphere => {
            // Shaded clay ball: concentric circles from dark rim to a lit spot.
            let rad = r * 0.85;
            for i in 0..12 {
                let t = i as f32 / 11.0;
                let off = vec2(-0.3, -0.3) * rad * t;
                p.circle_filled(ctr + off, rad * (1.0 - 0.75 * t), ink.body(t));
            }
        }
        Icon::HumanFemale | Icon::HumanMale => {
            // A clay figure: head, body, arms and legs.
            let fill = ink.body(0.7);
            let limb = Stroke::new(r * 0.22, fill);
            p.circle_filled(ctr + vec2(0.0, -r * 0.68), r * 0.2, fill);
            p.line_segment([ctr + vec2(0.0, -r * 0.42), ctr + vec2(0.0, r * 0.12)], Stroke::new(r * 0.34, fill));
            p.line_segment([ctr + vec2(-r * 0.12, -r * 0.36), ctr + vec2(-r * 0.5, r * 0.15)], limb);
            p.line_segment([ctr + vec2(r * 0.12, -r * 0.36), ctr + vec2(r * 0.5, r * 0.15)], limb);
            p.line_segment([ctr + vec2(-r * 0.09, r * 0.12), ctr + vec2(-r * 0.2, r * 0.9)], limb);
            p.line_segment([ctr + vec2(r * 0.09, r * 0.12), ctr + vec2(r * 0.2, r * 0.9)], limb);
        }
        Icon::Empty => {
            // An empty frame: a scene with nothing in it yet.
            let frame = Rect::from_center_size(ctr, vec2(r * 1.55, r * 1.25));
            p.rect_stroke(frame, r * 0.18, s, egui::StrokeKind::Middle);
        }
        Icon::Plane => {
            let w = r * 0.95;
            let pts = vec![
                ctr + vec2(-w * 0.5, -w * 0.35),
                ctr + vec2(w, -w * 0.35),
                ctr + vec2(w * 0.5, w * 0.35),
                ctr + vec2(-w, w * 0.35),
            ];
            p.add(Shape::convex_polygon(pts, ink.body(0.7), Stroke::new(1.0 * ink.width + ink.extra, ink.edge())));
        }
        Icon::Open => {
            let b = Rect::from_center_size(ctr + vec2(0.0, r * 0.1), vec2(r * 1.6, r * 1.1));
            p.add(Shape::closed_line(
                vec![
                    b.left_top(),
                    b.left_top() + vec2(r * 0.5, 0.0),
                    b.left_top() + vec2(r * 0.65, r * 0.2),
                    b.right_top() + vec2(0.0, r * 0.2),
                    b.right_bottom(),
                    b.left_bottom(),
                ],
                s,
            ));
        }
        Icon::Orbit => {
            // Two curved arrows chasing each other around a dot.
            for (from, to) in [(0.15 * PI, 0.85 * PI), (1.15 * PI, 1.85 * PI)] {
                let pts = arc(from, to, r * 0.7);
                let tip = pts[pts.len() - 1];
                let prev = pts[pts.len() - 3];
                p.add(Shape::line(pts, s));
                let d = (tip - prev).normalized() * r * 0.35;
                let n = vec2(-d.y, d.x);
                p.line_segment([tip, tip - d + n * 0.8], s);
                p.line_segment([tip, tip - d - n * 0.8], s);
            }
            p.circle_filled(ctr, r * 0.14, ink.accent);
        }
        Icon::Pan => {
            // An open hand: grab the view and slide it.
            let at = |x: f32, y: f32| ctr + vec2(x, y) * r;
            let finger = Stroke::new(r * 0.2, c);
            for (x, top) in [(-0.33, -0.5), (-0.08, -0.78), (0.17, -0.72), (0.42, -0.42)] {
                p.line_segment([at(x, top), at(x, 0.2)], finger);
                p.circle_filled(at(x, top), r * 0.1, c);
            }
            p.line_segment([at(-0.76, 0.02), at(-0.3, 0.48)], finger);
            p.circle_filled(at(-0.76, 0.02), r * 0.1, c);
            p.add(Shape::convex_polygon(
                vec![at(-0.43, 0.1), at(0.52, 0.1), at(0.5, 0.5), at(0.3, 0.84), at(-0.16, 0.84), at(-0.4, 0.5)],
                c,
                Stroke::NONE,
            ));
        }
        Icon::Transform => {
            // Four arrows out from the middle: move, turn and scale a piece.
            let l = r * 0.92;
            for d in [vec2(1.0, 0.0), vec2(-1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, -1.0)] {
                arrow(p, ctr + d * r * 0.2, ctr + d * l, s);
            }
            p.circle_filled(ctr, r * 0.17, ink.accent);
        }
        Icon::Zoom => {
            let lens = ctr + vec2(-r * 0.18, -r * 0.18);
            p.circle_stroke(lens, r * 0.5, s);
            p.line_segment(
                [lens + vec2(r * 0.36, r * 0.36), ctr + vec2(r * 0.8, r * 0.8)],
                Stroke::new(s.width * 1.6, c),
            );
        }
        Icon::Xray => {
            let size = Vec2::splat(r * 1.05);
            let back = Rect::from_center_size(ctr + vec2(r * 0.29, -r * 0.29), size);
            let front = Rect::from_center_size(ctr + vec2(-r * 0.29, r * 0.29), size);
            p.rect_stroke(back, 1.0, s, egui::StrokeKind::Inside);
            p.rect_filled(front, 1.0, c.gamma_multiply(0.18));
            p.rect_stroke(front, 1.0, s, egui::StrokeKind::Inside);
        }
        Icon::PaintStroke => {
            let point = |x, y| ctr + vec2(x * r, y * r);
            p.add(Shape::closed_line(
                vec![point(-0.25, 0.05), point(0.49, -0.72), point(0.73, -0.48), point(-0.04, 0.27)],
                s,
            ));
            p.add(Shape::line(
                vec![
                    point(-0.27, 0.06),
                    point(-0.57, 0.24),
                    point(-0.72, 0.69),
                    point(-0.32, 0.59),
                    point(-0.04, 0.27),
                ],
                s,
            ));
        }
        Icon::Shading => {
            // A ball with a shaded hollow: ambient occlusion and cavity.
            p.circle_stroke(ctr, r * 0.75, s);
            p.circle_filled(ctr + vec2(r * 0.18, r * 0.2), r * 0.36, c.gamma_multiply(0.55));
            p.circle_filled(ctr + vec2(-r * 0.3, -r * 0.32), r * 0.12, ink.accent);
        }
        Icon::Wireframe => {
            // Isometric cube with visible wireframe edges.
            let h = r * 0.75;
            let w = h * 0.866;
            let top = ctr + vec2(0.0, -h);
            let bot = ctr + vec2(0.0, h);
            let top_l = ctr + vec2(-w, -h * 0.5);
            let top_r = ctr + vec2(w, -h * 0.5);
            let bot_l = ctr + vec2(-w, h * 0.5);
            let bot_r = ctr + vec2(w, h * 0.5);
            p.add(Shape::closed_line(vec![top, top_r, bot_r, bot, bot_l, top_l], s));
            p.line_segment([ctr, top], s);
            p.line_segment([ctr, bot_l], s);
            p.line_segment([ctr, bot_r], s);
        }
        Icon::Solo => {
            p.circle_filled(ctr, r * 0.38, ink.accent);
            for i in 0..3 {
                let a = PI * 0.5 + i as f32 * PI * 2.0 / 3.0;
                p.circle_stroke(
                    ctr + vec2(a.cos(), -a.sin()) * r * 0.78,
                    r * 0.16,
                    Stroke::new(1.0, c.gamma_multiply(0.5)),
                );
            }
        }
        Icon::Import => {
            let b = Rect::from_center_size(ctr + vec2(0.0, r * 0.45), vec2(r * 1.5, r * 0.6));
            p.add(Shape::line(vec![b.left_top(), b.left_bottom(), b.right_bottom(), b.right_top()], s));
            arrow(p, ctr + vec2(0.0, -r * 0.85), ctr + vec2(0.0, r * 0.35), s);
        }
        Icon::Lens => {
            // A lens barrel: two rings and a focal-length index mark.
            p.circle_stroke(ctr, r * 0.62, s);
            p.circle_stroke(ctr, r * 0.28, s);
            p.line_segment([ctr + vec2(0.0, -r * 0.62), ctr + vec2(0.0, -r * 0.95)], Stroke::new(s.width, ink.accent));
        }
        Icon::Floor => {
            // A grid on the ground, receding: a trapezoid narrower at the back,
            // with lines running back and across.
            let (back, front) = (ctr.y - r * 0.45, ctr.y + r * 0.6);
            let (bw, fw) = (r * 0.55, r * 0.95);
            let at = |u: f32, v: f32| {
                let y = back + (front - back) * v;
                let half = bw + (fw - bw) * v;
                pos2(ctr.x + half * u, y)
            };
            p.add(Shape::closed_line(vec![at(-1.0, 0.0), at(1.0, 0.0), at(1.0, 1.0), at(-1.0, 1.0)], s));
            let thin = Stroke::new(s.width * 0.75, c);
            for u in [-1.0 / 3.0, 1.0 / 3.0] {
                p.line_segment([at(u, 0.0), at(u, 1.0)], thin);
            }
            for v in [0.42, 0.72] {
                p.line_segment([at(-1.0, v), at(1.0, v)], thin);
            }
        }
        Icon::ModeFaces | Icon::ModeEdges | Icon::ModePoints | Icon::ModeAuto => {
            // A 2×2 grid of quads, seen a little from above.
            let thin = Stroke::new(s.width * 0.6, c.gamma_multiply(0.55));
            let at = |u: f32, v: f32| ctr + vec2((u - 0.5) * 1.5 * r + (v - 0.5) * 0.25 * r, (v - 0.5) * 1.3 * r);
            for k in 0..3 {
                let t = k as f32 / 2.0;
                p.line_segment([at(t, 0.0), at(t, 1.0)], thin);
                p.line_segment([at(0.0, t), at(1.0, t)], thin);
            }
            if matches!(icon, Icon::ModeFaces | Icon::ModeAuto) {
                let quad = vec![at(0.5, 0.0), at(1.0, 0.0), at(1.0, 0.5), at(0.5, 0.5)];
                p.add(Shape::convex_polygon(quad, c.gamma_multiply(0.85), Stroke::NONE));
            }
            if icon == Icon::ModeEdges {
                p.line_segment([at(0.0, 0.5), at(1.0, 0.5)], Stroke::new(s.width * 1.6, c));
            }
            if matches!(icon, Icon::ModePoints | Icon::ModeAuto) {
                for (u, v) in [
                    (0.0, 0.0),
                    (0.5, 0.0),
                    (1.0, 0.0),
                    (0.0, 0.5),
                    (0.5, 0.5),
                    (1.0, 0.5),
                    (0.0, 1.0),
                    (0.5, 1.0),
                    (1.0, 1.0),
                ] {
                    p.circle_filled(at(u, v), s.width * 1.1, c);
                }
            }
        }
        Icon::PanelRight | Icon::PanelLeft => {
            // A window outline with a filled strip down one side: the panel.
            let frame = Rect::from_center_size(ctr, vec2(r * 1.6, r * 1.3));
            p.rect_stroke(frame, r * 0.15, s, egui::StrokeKind::Middle);
            let x = if icon == Icon::PanelRight { frame.right() - r * 0.55 } else { frame.left() + r * 0.55 };
            p.line_segment([pos2(x, frame.top()), pos2(x, frame.bottom())], s);
            let strip = if icon == Icon::PanelRight {
                Rect::from_x_y_ranges(x..=frame.right(), frame.y_range())
            } else {
                Rect::from_x_y_ranges(frame.left()..=x, frame.y_range())
            };
            p.rect_filled(strip.shrink(s.width), r * 0.08, c.gamma_multiply(0.45));
        }
        Icon::Grip => {
            let dx = r * 0.35;
            let dy = r * 0.5;
            let dot_r = (r * 0.15).clamp(1.0, 2.0);
            for x in [-dx, dx] {
                for y in [-dy, 0.0, dy] {
                    p.circle_filled(pos2(ctr.x + x, ctr.y + y), dot_r, c);
                }
            }
        }
        Icon::TransportFirst
        | Icon::TransportBack
        | Icon::Play
        | Icon::Pause
        | Icon::TransportForward
        | Icon::TransportLast
        | Icon::Stop
        | Icon::Loop
        | Icon::Gear
        | Icon::Live
        | Icon::HideUi
        | Icon::ShowUi
        | Icon::Mirror
        | Icon::Levels
        | Icon::Cylinder
        | Icon::Cone
        | Icon::Torus
        | Icon::Disc
        | Icon::Tube
        | Icon::Spheres
        | Icon::Text
        | Icon::Save
        | Icon::Export
        | Icon::Sculpt
        | Icon::Smooth
        | Icon::Invert => chrome::paint_extra_icon(p, rect, icon, ink),
    }
}

/// Drag handle with grip dots for reordering items (e.g. pieces in the scene).
pub fn drag_handle(ui: &mut Ui, tooltip: &str) -> Response {
    let size = vec2(14.0, ui.spacing().interact_size.y.max(22.0));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(Role::Button, true, tooltip));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let fg = if response.hovered() || response.dragged() {
            v.text_color()
        } else {
            v.weak_text_color().linear_multiply(0.55)
        };
        paint_icon(ui.painter(), rect.shrink(1.0), Icon::Grip, fg);
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    } else if response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    crate::tips::hover(response, tooltip)
}

static MEADOW_STYLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Turn the Midnight Meadow controls on or off (set by `apply_theme`).
pub fn set_meadow_style(on: bool) {
    MEADOW_STYLE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether controls are drawn in silver and gold on navy: gold buttons for
/// what is chosen, switches for checkboxes, sculpted slider handles.
pub fn meadow_style() -> bool {
    MEADOW_STYLE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether fingers use this interface (the Touch layout's row height).
pub fn touch_sized(ui: &Ui) -> bool {
    ui.spacing().interact_size.y >= TOUCH_ROW
}

/// Row height from which an interface counts as one for fingers.
pub const TOUCH_ROW: f32 = 27.0;

/// A polished gold face: lit from above, with a bright line along the top edge.
pub fn gold_shape(rect: Rect, corner: f32) -> Shape {
    let corner = corner.min(rect.height() * 0.5);
    let (top, bottom) = (Color32::from_rgb(0xFA, 0xD4, 0x88), Color32::from_rgb(0xCF, 0x92, 0x3A));
    let edge = [
        pos2(rect.left() + corner.max(2.0), rect.top() + 0.75),
        pos2(rect.right() - corner.max(2.0), rect.top() + 0.75),
    ];
    Shape::Vec(vec![
        gradient_shape(rect, corner, top, bottom),
        Shape::line_segment(edge, Stroke::new(1.0, Color32::from_white_alpha(90))),
        Shape::rect_stroke(
            rect,
            corner,
            Stroke::new(1.0, Color32::from_rgb(0x9A, 0x66, 0x22)),
            egui::StrokeKind::Inside,
        ),
    ])
}

/// A button for one choice of a few (Raise or Carve, Move or Rotate, X, Y or
/// Z): gold with dark text while chosen in Midnight Meadow, the theme's
/// selected look elsewhere. `style` sets its text and size.
pub fn choice_button(
    ui: &mut Ui,
    on: bool,
    text: egui::RichText,
    style: impl FnOnce(egui::Button<'static>) -> egui::Button<'static>,
) -> Response {
    if !(on && meadow_style()) {
        return ui.add(style(egui::Button::selectable(on, text)));
    }
    let face = ui.painter().add(Shape::Noop);
    let button = egui::Button::selectable(true, text.color(ON_GOLD));
    let response = ui.add(style(button).fill(Color32::TRANSPARENT).stroke(Stroke::NONE));
    let corner = ui.visuals().widgets.inactive.corner_radius.nw as f32;
    ui.painter().set(face, gold_shape(response.rect, corner));
    response
}

/// An on/off switch with its label: a checkbox to everything but the eye.
/// Themes other than Midnight Meadow keep the plain checkbox.
pub struct Switch<'a> {
    on: &'a mut bool,
    text: egui::WidgetText,
}

impl<'a> Switch<'a> {
    pub fn new(on: &'a mut bool, text: impl Into<egui::WidgetText>) -> Self {
        Self { on, text: text.into() }
    }
}

impl egui::Widget for Switch<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let Switch { on, text } = self;
        if !meadow_style() {
            return ui.add(egui::Checkbox::new(on, text));
        }
        let row = ui.spacing().interact_size.y;
        let h = (row * 0.6).clamp(13.0, 17.0);
        let track = vec2((h * 1.75).round(), h);
        let label = text.text().to_owned();
        let gap = if label.is_empty() { 0.0 } else { 6.0 };
        let room = ui.available_width() - track.x - gap;
        let galley = (!label.is_empty()).then(|| text.into_galley(ui, None, room, egui::TextStyle::Button));
        let text_size = galley.as_ref().map_or(Vec2::ZERO, |g| g.size());
        let size = vec2(track.x + gap + text_size.x, text_size.y.max(row));
        let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
        if response.clicked() {
            *on = !*on;
            response.mark_changed();
        }
        let enabled = ui.is_enabled();
        response.widget_info(|| egui::WidgetInfo::selected(Role::CheckBox, enabled, *on, &label));
        if ui.is_rect_visible(rect) {
            let at = ui.ctx().animate_bool_responsive(response.id, *on);
            let v = ui.visuals();
            let p = ui.painter();
            let track = Rect::from_min_size(pos2(rect.left(), rect.center().y - h * 0.5), track);
            if at > 0.5 {
                p.add(gold_shape(track, h * 0.5));
            } else {
                let edge = if response.hovered() {
                    v.widgets.hovered.bg_stroke
                } else {
                    Stroke::new(1.0, v.window_stroke.color)
                };
                p.rect(track, h * 0.5, v.extreme_bg_color, edge, egui::StrokeKind::Inside);
            }
            // A silver knob: a soft shadow, the ball, and the light on its upper left.
            let r = h * 0.5 - 2.0;
            let knob = pos2(track.left() + h * 0.5 + at * (track.width() - h), track.center().y);
            let silver = lerp_color(Color32::from_rgb(134, 148, 168), Color32::from_rgb(232, 238, 245), at);
            p.circle_filled(knob + vec2(0.0, 0.8), r + 0.6, Color32::from_black_alpha(90));
            p.circle_filled(knob, r, silver);
            p.circle_filled(knob + vec2(-r, -r) * 0.28, r * 0.42, Color32::from_white_alpha(110));
            if response.has_focus() {
                p.rect_stroke(track.expand(2.0), h, v.selection.stroke, egui::StrokeKind::Outside);
            }
            if let Some(galley) = galley {
                let min = pos2(track.right() + gap, rect.center().y - galley.size().y * 0.5);
                p.galley(min, galley, v.text_color());
            }
        }
        response
    }
}

/// `ui.switch(&mut on, "Label")`, in place of `ui.checkbox`.
pub trait SwitchExt {
    fn switch(&mut self, on: &mut bool, text: impl Into<egui::WidgetText>) -> Response;
}

impl SwitchExt for Ui {
    fn switch(&mut self, on: &mut bool, text: impl Into<egui::WidgetText>) -> Response {
        self.add(Switch::new(on, text))
    }
}

/// Square icon button with hover highlight, tooltip and screen-reader label.
pub fn icon_button(ui: &mut Ui, icon: Icon, selected: bool, enabled: bool, tooltip: &str) -> Response {
    let size = Vec2::splat(ui.spacing().interact_size.y.max(26.0));
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| egui::WidgetInfo::selected(Role::Button, enabled, selected, tooltip));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let accent = v.selection.stroke.color;
        let (selected_bg, selected_stroke) = selected_look(v, 0.45);
        let bg = if selected {
            selected_bg
        } else if response.hovered() && enabled {
            v.widgets.hovered.weak_bg_fill
        } else {
            Color32::TRANSPARENT
        };
        let stroke = if selected && studio_style() { selected_stroke } else { Stroke::NONE };
        if meadow_style() {
            // Quiet: the icon itself turns gold, on a faint plate.
            let bg = if selected { accent.gamma_multiply(0.16) } else { bg };
            ui.painter().rect_filled(rect, 7.0, bg);
        } else if metal_style() && enabled && (selected || response.hovered()) {
            if selected {
                accent_glow(ui.painter(), rect, 6.0, accent);
            }
            metal_surface(ui.painter(), rect, 6.0, if selected { selected_bg } else { bg });
            ui.painter().rect_stroke(rect, 6.0, stroke, egui::StrokeKind::Inside);
        } else {
            ui.painter().rect(rect, 6.0, bg, stroke, egui::StrokeKind::Inside);
        }
        let fg = if !enabled {
            v.weak_text_color().linear_multiply(0.5)
        } else if selected && studio_style() {
            accent
        } else if selected {
            Color32::WHITE
        } else {
            v.text_color()
        };
        paint_icon(ui.painter(), rect.shrink(ICON_INSET), icon, fg);
    }
    crate::tips::hover(response, tooltip)
}

/// Room between an icon button's edge and its icon.
const ICON_INSET: f32 = 4.0;

/// Side of [`small_icon_button`]: bigger where fingers use it.
pub fn small_icon_side(ui: &Ui) -> f32 {
    if touch_sized(ui) { 26.0 } else { 22.0 }
}

/// An icon button inside a list row: as tall as the row, its icon no bigger
/// than the text beside it needs.
pub fn row_icon_button(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    let h = ui.spacing().interact_size.y;
    let (rect, response) = ui.allocate_exact_size(vec2(h.min(34.0), h), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(Role::Button, true, false, tooltip));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        if response.hovered() {
            ui.painter().rect_filled(rect.shrink(1.0), 6.0, v.widgets.hovered.weak_bg_fill);
        }
        let side = h.min(34.0) - if touch_sized(ui) { 8.0 } else { 4.0 };
        paint_icon(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(side)), icon, v.text_color());
    }
    crate::tips::hover(response, tooltip)
}

/// The name in a list row: left-aligned, cut with "…" when it is longer than
/// `width`, as tall as the row, and dragged as well as clicked.
pub fn row_name(ui: &mut Ui, name: &str, width: f32, color: Color32, selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, ui.spacing().interact_size.y), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::selected(Role::Button, true, selected, name));
    if ui.is_rect_visible(rect) {
        let text = egui::WidgetText::from(egui::RichText::new(name).color(color));
        let galley = text.into_galley(ui, Some(egui::TextWrapMode::Truncate), width - 4.0, egui::TextStyle::Button);
        let at = pos2(rect.left() + 2.0, rect.center().y - galley.size().y * 0.5);
        ui.painter().galley(at, galley, color);
    }
    response
}

/// Compact square icon button (e.g. for section headers).
pub fn small_icon_button(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    let size = Vec2::splat(small_icon_side(ui));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(Role::Button, true, tooltip));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let bg = if response.hovered() { v.widgets.hovered.weak_bg_fill } else { Color32::TRANSPARENT };
        ui.painter().rect(rect, 4.0, bg, Stroke::NONE, egui::StrokeKind::Inside);
        let fg = if response.hovered() { v.text_color() } else { v.weak_text_color().linear_multiply(0.75) };
        paint_icon(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(16.0)), icon, fg);
    }
    crate::tips::hover(response, tooltip)
}

/// Small vector fold/unfold chevron for tree rows.
pub fn fold_chevron(ui: &mut Ui, open: bool, tooltip: &str) -> Response {
    let size = vec2(14.0, 18.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(Role::Button, true, tooltip));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let fg = if response.hovered() { v.text_color() } else { v.weak_text_color().linear_multiply(0.65) };
        let icon = if open { Icon::ChevronDown } else { Icon::ChevronRight };
        paint_icon(ui.painter(), rect.shrink(2.0), icon, fg);
    }
    crate::tips::hover(response, tooltip)
}

/// Small arrows over the top and bottom of a scrolled area while there is
/// more that way, so a cut-off list doesn't look like the end of it.
pub fn more_arrows<R>(ui: &Ui, out: &egui::scroll_area::ScrollAreaOutput<R>) {
    let offset = out.state.clamped_offset().y;
    let below = out.content_size.y - out.inner_rect.height() - offset;
    for (more, edge, icon) in [
        (offset, out.inner_rect.top() + 8.0, Icon::ChevronUp),
        (below, out.inner_rect.bottom() - 8.0, Icon::ChevronDown),
    ] {
        if more > 8.0 {
            let center = pos2(out.inner_rect.center().x, edge);
            let pill = Rect::from_center_size(center, vec2(34.0, 16.0));
            ui.painter().rect_filled(pill, 8.0, ui.visuals().widgets.inactive.weak_bg_fill.gamma_multiply(0.95));
            paint_icon(
                ui.painter(),
                Rect::from_center_size(center, Vec2::splat(12.0)),
                icon,
                ui.visuals().text_color(),
            );
        }
    }
}

/// A text toggle chip (e.g. the X/Y/Z symmetry axes).
pub fn chip(ui: &mut Ui, on: &mut bool, text: &str, tooltip: &str) -> Response {
    // Big enough to hit easily, with a pen too.
    let side = if touch_sized(ui) { vec2(28.0, 26.0) } else { vec2(30.0, 26.0) };
    let mut r = choice_button(ui, *on, egui::RichText::new(text).strong().size(14.0), |b| b.min_size(side));
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    crate::tips::hover(r, tooltip)
}

/// A key name drawn like a keyboard key.
pub fn keycap(ui: &mut Ui, text: &str) {
    egui::Frame::new()
        .stroke(Stroke::new(1.0, ui.visuals().widgets.inactive.bg_stroke.color.gamma_multiply(1.6)))
        .fill(ui.visuals().extreme_bg_color)
        .corner_radius(rounding(4.0))
        .inner_margin(egui::Margin::symmetric(5, 1))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).small().monospace());
        });
}

/// Brush list row height and icon size (Standard layout, side shelf).
pub const BRUSH_ROW_HEIGHT: f32 = 46.0;
pub const BRUSH_ROW_ICON: f32 = 42.0;

/// One row of the brush shelf: icon, name and shortcut key.
pub fn brush_row(ui: &mut Ui, k: BrushKind, selected: bool, key: Option<&str>) -> Response {
    // Click to pick; drag to rearrange the shelf.
    // Tall enough for an icon that reads at a glance and lines up with the
    // current-brush tile above the list (same centre line).
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), BRUSH_ROW_HEIGHT), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::selected(Role::Button, true, selected, k.label()));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let (bg, stroke) = if selected {
            selected_look(v, 0.28)
        } else if response.hovered() {
            (v.widgets.hovered.weak_bg_fill, Stroke::NONE)
        } else {
            (Color32::TRANSPARENT, Stroke::NONE)
        };
        ui.painter().rect(rect, 6.0, bg, stroke, egui::StrokeKind::Inside);
        // Centred where the 58 px tile's picture is centred (29 px in).
        let icon = Rect::from_center_size(pos2(rect.left() + 29.0, rect.center().y), Vec2::splat(BRUSH_ROW_ICON));
        paint_brush(ui.painter(), icon, k);
        let text_color = if selected { Color32::WHITE } else { v.text_color() };
        ui.painter().text(
            pos2(icon.right() + 8.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            k.label(),
            egui::TextStyle::Button.resolve(ui.style()),
            text_color,
        );
        if let Some(key) = key {
            ui.painter().text(
                pos2(rect.right() - 8.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                key,
                egui::FontId::monospace(11.0),
                v.weak_text_color(),
            );
        }
    }
    crate::tips::hover(response, crate::tips::brush_tip(k, key))
}

/// Square brush icon button (compact layout's icon grid).
pub fn brush_icon_button(ui: &mut Ui, k: BrushKind, selected: bool, size: f32, key: Option<&str>) -> Response {
    brush_icon_button_sensed(ui, k, selected, size, key, Sense::click_and_drag())
}

/// [`brush_icon_button`] with a chosen sense: click only lets a drag that starts
/// on it scroll the panel around it (touch screens) instead of moving the brush.
pub fn brush_icon_button_sensed(
    ui: &mut Ui,
    k: BrushKind,
    selected: bool,
    size: f32,
    key: Option<&str>,
    sense: Sense,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), sense);
    response.widget_info(|| egui::WidgetInfo::selected(Role::Button, true, selected, k.label()));
    if ui.is_rect_visible(rect) {
        if sculptor_style() && selected {
            ui.painter().rect_filled(rect.shrink(1.0), 8.0, Color32::from_rgb(40, 42, 48));
        }
        if meadow_style() && (selected || response.hovered()) {
            ui.painter().rect_filled(rect.shrink(1.0), 6.0, ui.visuals().widgets.inactive.weak_bg_fill);
        }
        paint_brush(ui.painter(), rect.shrink(2.0), k);
        let accent = ui.visuals().selection.stroke.color;
        let stroke = if selected {
            if sculptor_style() { Stroke::new(1.0, Color32::from_rgb(72, 76, 85)) } else { Stroke::new(1.5, accent) }
        } else if response.hovered() {
            Stroke::new(1.0, Color32::from_gray(150))
        } else {
            Stroke::NONE
        };
        let corner = if sculptor_style() { 8.0 } else { 6.0 };
        ui.painter().rect_stroke(rect.shrink(1.0), corner, stroke, egui::StrokeKind::Inside);
    }
    crate::tips::hover(response, crate::tips::brush_tip(k, key))
}

/// Large clickable card with an icon, a title and a one-line subtitle.
pub fn card(ui: &mut Ui, width: f32, icon: Icon, title: &str, subtitle: &str, tooltip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 112.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(Role::Button, true, title));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let accent = v.selection.stroke.color;
        let (fill, stroke) = if response.hovered() {
            (v.widgets.hovered.weak_bg_fill, Stroke::new(1.0, accent))
        } else {
            (v.faint_bg_color, Stroke::new(1.0, v.widgets.noninteractive.bg_stroke.color))
        };
        ui.painter().rect(rect, 10.0, fill, stroke, egui::StrokeKind::Inside);
        let icon_rect = Rect::from_center_size(rect.center_top() + vec2(0.0, 36.0), Vec2::splat(44.0));
        paint_icon(ui.painter(), icon_rect, icon, v.text_color());
        ui.painter().text(
            rect.center_top() + vec2(0.0, 74.0),
            egui::Align2::CENTER_CENTER,
            title,
            egui::FontId::proportional(14.5),
            v.strong_text_color(),
        );
        ui.painter().text(
            rect.center_top() + vec2(0.0, 93.0),
            egui::Align2::CENTER_CENTER,
            subtitle,
            egui::FontId::proportional(11.0),
            v.weak_text_color(),
        );
    }
    crate::tips::hover(response, tooltip)
}

/// Button you drag on to navigate (orbit, pan, zoom), like dragging in the
/// viewport. Handy with a pen or touch screen. Read `drag_delta()`.
pub fn drag_button(ui: &mut Ui, icon: Icon, tooltip: &str) -> Response {
    let size = Vec2::splat(ui.spacing().interact_size.y.max(28.0));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(Role::Button, true, tooltip));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let accent = v.selection.stroke.color;
        let bg = if response.dragged() {
            accent.linear_multiply(0.45)
        } else if response.hovered() {
            v.widgets.hovered.weak_bg_fill
        } else {
            v.widgets.inactive.weak_bg_fill
        };
        if meadow_style() {
            let held = response.dragged() || response.hovered();
            ui.painter().rect_filled(rect, 7.0, if held { bg } else { Color32::TRANSPARENT });
        } else if metal_style() {
            if response.dragged() {
                accent_glow(ui.painter(), rect, rounding(6.0), accent);
            }
            metal_surface(ui.painter(), rect, rounding(6.0), bg);
        } else {
            ui.painter().rect_filled(rect, rounding(6.0), bg);
        }
        paint_icon(ui.painter(), rect.shrink(ICON_INSET), icon, v.text_color());
    }
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    crate::tips::hover(response, tooltip)
}

/// A brush preview: a clay ball with the brush's effect pressed into it,
/// shaded with a fixed key light. Computed on the CPU (64 px, cached).
///
/// The clay is drawn in `clay` (linear light). Brushes whose icon shows
/// something else in its own color (Mask's blue, a split line's green half)
/// keep those parts.
#[cfg(test)]
pub fn brush_preview_image(k: BrushKind, size: usize, clay: [f32; 3]) -> egui::ColorImage {
    brush_preview_image_lit(k, size, clay, false)
}

/// `brush_preview_image`, with `sheen` adding the dark metal themes' polish:
/// a tighter, brighter highlight and a cool rim light that lifts the clay's
/// silhouette off near-black panels.
pub fn brush_preview_image_lit(k: BrushKind, size: usize, clay: [f32; 3], sheen: bool) -> egui::ColorImage {
    let scale = |f: f32| clay.map(|c| (c * f).min(1.0));
    let lighter = clay.map(|c| c + (1.0 - c) * 0.35);
    let asymmetric = matches!(
        k,
        BrushKind::Grab | BrushKind::SnakeHook | BrushKind::TopoMove | BrushKind::KelvinGrab | BrushKind::KelvinTwist
    );
    let height = |x: f32, y: f32| -> f32 {
        let (u, v) = ((x + 0.05) / 1.05, (y - 0.08) / 1.05);
        if asymmetric { brush_profile(k, u) * bump(v, 0.45) } else { brush_profile(k, (u * u + v * v).sqrt()) }
    };
    let key = egui::Vec2::new(-0.45, 0.55);
    let key_z = 0.7f32;
    let kl = (key.length_sq() + key_z * key_z).sqrt();
    let mut px = Vec::with_capacity(size * size);
    for j in 0..size {
        for i in 0..size {
            let x = (i as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let y = 1.0 - (j as f32 + 0.5) / size as f32 * 2.0;
            let (sx, sy) = (x / 0.92, y / 0.92);
            let rr = sx * sx + sy * sy;
            // Anti-aliased silhouette.
            let edge = ((1.0 - rr.sqrt()) * size as f32 * 0.46).clamp(0.0, 1.0);
            if edge <= 0.0 {
                px.push(Color32::TRANSPARENT);
                continue;
            }
            let nz = (1.0 - rr.min(1.0)).sqrt();
            let e = 2.0 / size as f32;
            let amp = 0.7;
            let gx = (height(sx + e, sy) - height(sx - e, sy)) / (2.0 * e) * amp;
            let gy = (height(sx, sy + e) - height(sx, sy - e)) / (2.0 * e) * amp;
            let n = egui::Vec2::new(sx - gx * nz, sy - gy * nz);
            let nzz = nz.max(0.05);
            let nl = (n.length_sq() + nzz * nzz).sqrt();
            let (nx, ny, nz2) = (n.x / nl, n.y / nl, nzz / nl);
            let diffuse = ((nx * key.x + ny * key.y + nz2 * key_z) / kl).max(0.0);
            let half = {
                let (hx, hy, hz) = (key.x / kl, key.y / kl, key_z / kl + 1.0);
                let hl = (hx * hx + hy * hy + hz * hz).sqrt();
                ((nx * hx + ny * hy + nz2 * hz) / hl).max(0.0)
            };
            let (spec, rim) = if sheen {
                // A glossier glaze: a sharp hot spot over a broad soft sheen,
                // and a rim lit from behind and below.
                let back = ((-nx * 0.3 - ny * 0.6).max(0.0) + 0.4).min(1.0);
                (half.powf(60.0) * 0.55 + half.powf(10.0) * 0.08, (1.0 - nz2).powi(2) * 0.42 * back)
            } else {
                (half.powf(28.0) * 0.35, (1.0 - nz2).powi(3) * 0.2)
            };
            let masked = k == BrushKind::Mask && height(sx, sy) > 0.12;
            // Planar Trim shares Flatten's profile; show its cut face as freshly trimmed (lighter).
            let trimmed = k == BrushKind::PlanarTrim && height(sx, sy) > 0.275;
            let base = if masked {
                [0.18, 0.26, 0.6]
            } else if trimmed {
                lighter
            } else if k == BrushKind::PlaneClip {
                [0.72, 0.48, 0.2]
            } else if k == BrushKind::LineSplit {
                if sx > 0.0 { [0.25, 0.65, 0.45] } else { clay }
            } else if k == BrushKind::CutAway {
                if sx > 0.0 { scale(1.2) } else { scale(0.72) }
            } else {
                clay
            };
            let lin = |b: f32| b * (0.1 + diffuse * 0.95) + spec + rim * 0.5;
            let srgb = |l: f32| {
                let l = l.clamp(0.0, 1.0);
                let s = if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
                (s * 255.0 + 0.5) as u8
            };
            let a = (edge * 255.0) as u8;
            px.push(Color32::from_rgba_unmultiplied(srgb(lin(base[0])), srgb(lin(base[1])), srgb(lin(base[2])), a));
        }
    }
    egui::ColorImage::new([size, size], px)
}

/// The material's lit sphere as a round image.
pub fn material_image(m: oxy_render::MatcapPreset, size: usize) -> egui::ColorImage {
    let rgba = oxy_render::matcap::generate(m, size as u32);
    let px = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let (x, y) = ((i % size) as f32 + 0.5, (i / size) as f32 + 0.5);
            let r = ((x / size as f32 * 2.0 - 1.0).powi(2) + (y / size as f32 * 2.0 - 1.0).powi(2)).sqrt();
            let a = ((0.96 - r) * size as f32 * 0.5).clamp(0.0, 1.0);
            Color32::from_rgba_unmultiplied(c[0], c[1], c[2], (a * 255.0) as u8)
        })
        .collect();
    egui::ColorImage::new([size, size], px)
}

/// Texture cached in egui memory under `key`, created once with `make`.
pub fn cached_texture(
    ctx: &egui::Context,
    key: impl std::hash::Hash + std::fmt::Debug,
    make: impl FnOnce() -> egui::ColorImage,
) -> egui::TextureHandle {
    let id = egui::Id::unique(("oxy_tex", key));
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return t;
    }
    let t = ctx.load_texture(format!("{id:?}"), make(), egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

/// Paint a brush's icon into `rect`, at exactly the size it has on screen.
pub fn paint_brush(p: &Painter, rect: Rect, k: BrushKind) {
    if chrome_icons() {
        art::paint_brush_art(p, rect, k, false);
    } else {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        p.image(brush_texture(p.ctx(), k).id(), rect, uv, Color32::WHITE);
    }
}

/// The current brush on the round main button: dark on polished gold in
/// Midnight Meadow, its plain icon elsewhere.
pub fn paint_main_button(p: &Painter, rect: Rect, k: BrushKind) {
    if !(meadow_style() && chrome_icons()) {
        paint_brush(p, rect, k);
        return;
    }
    let r = rect.width() * 0.5;
    for (grow, alpha) in [(3.0, 0.10), (1.5, 0.16)] {
        p.circle_filled(rect.center(), r + grow, Color32::from_rgb(0xF0, 0xB9, 0x5C).gamma_multiply(alpha));
    }
    p.add(gold_shape(rect, r));
    art::paint_brush_art(p, rect.shrink(r * 0.26), k, true);
}

/// A tall little toggle: an icon with its name under it (the shelf rail's
/// Smooth, Mask and Invert).
pub fn captioned_toggle(ui: &mut Ui, icon: Icon, label: &str, on: bool, size: Vec2) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(Role::Button, true, on, label));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let ink = if on && meadow_style() {
            ui.painter().add(gold_shape(rect, 7.0));
            ON_GOLD
        } else {
            let (bg, stroke) = if on {
                selected_look(v, 0.45)
            } else if response.hovered() {
                (v.widgets.hovered.weak_bg_fill, Stroke::NONE)
            } else {
                (Color32::TRANSPARENT, Stroke::NONE)
            };
            ui.painter().rect(rect, 7.0, bg, stroke, egui::StrokeKind::Inside);
            v.text_color()
        };
        let side = (size.y - 16.0).min(size.x - 8.0);
        let at = Rect::from_center_size(pos2(rect.center().x, rect.top() + 2.0 + side * 0.5), Vec2::splat(side));
        paint_icon(ui.painter(), at, icon, ink);
        let font = egui::FontId::proportional(9.0);
        ui.painter().text(rect.center_bottom() - vec2(0.0, 2.0), egui::Align2::CENTER_BOTTOM, label, font, ink);
    }
    response
}

/// Brush preview texture: its drawn picture in the silver-and-gold icon
/// style, the painted clay ball otherwise.
pub fn brush_texture(ctx: &egui::Context, k: BrushKind) -> egui::TextureHandle {
    if chrome_icons() {
        return art::brush_picture_texture(ctx, k);
    }
    let clay = brush_clay();
    let sheen = metal_style();
    cached_texture(ctx, ("brush", k.label(), clay, sheen), || {
        brush_preview_image_lit(k, 64, clay.map_or(CLAY_LINEAR, srgb_to_linear), sheen)
    })
}

/// Material preview texture.
pub fn material_texture(ctx: &egui::Context, m: oxy_render::MatcapPreset) -> egui::TextureHandle {
    cached_texture(ctx, ("material", m.label()), || material_image(m, 64))
}

pub enum TilePreview<'a> {
    Texture(&'a egui::TextureHandle),
    RotatedTexture(&'a egui::TextureHandle, f32),
    Color(Color32),
    Icon(Icon),
    Empty,
}

pub fn paint_rotated_texture(ui: &Ui, tex: &egui::TextureHandle, rect: Rect, rotation_deg: f32) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, Color32::BLACK);
    let mut mesh = egui::Mesh::with_texture(tex.id());
    mesh.add_rect_with_uv(rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    // Alpha UV is Y-up, while screen positions are Y-down.
    mesh.rotate(egui::emath::Rot2::from_angle(-rotation_deg.to_radians()), rect.center());
    painter.add(Shape::mesh(mesh));
}

/// A large preview tile (brush, alpha, material) with a caption; click to pick.
pub fn tile(ui: &mut Ui, preview: TilePreview<'_>, caption: &str, tooltip: &str, size: f32) -> Response {
    tile_captioned(ui, preview, Some(caption), tooltip, size, tooltip)
}

/// A [`tile`] with no caption underneath: a square (the shelf's icon rail).
/// `tooltip` names it (as the captioned tile does); `hover` is shown on hover.
pub fn tile_icon(ui: &mut Ui, preview: TilePreview<'_>, tooltip: &str, hover: &str, size: f32) -> Response {
    tile_captioned(ui, preview, None, tooltip, size, hover)
}

/// The plate and outline behind a tile's picture.
fn tile_plate(v: &egui::Visuals) -> (Color32, Stroke) {
    if meadow_style() {
        (v.widgets.inactive.weak_bg_fill, Stroke::new(1.0, v.window_stroke.color))
    } else {
        (Color32::from_gray(45), Stroke::new(1.0, Color32::from_gray(52)))
    }
}

fn tile_captioned(
    ui: &mut Ui,
    preview: TilePreview<'_>,
    caption: Option<&str>,
    tooltip: &str,
    size: f32,
    hover: &str,
) -> Response {
    let height = if caption.is_some() { size + 16.0 } else { size };
    let (rect, response) = ui.allocate_exact_size(vec2(size, height), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(Role::Button, true, tooltip));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let accent = v.selection.stroke.color;
        let img = Rect::from_min_size(rect.min, Vec2::splat(size));
        let (plate, edge) = tile_plate(v);
        let stroke = if response.hovered() { Stroke::new(1.0, accent) } else { edge };
        ui.painter().rect(img, 6.0, plate, stroke, egui::StrokeKind::Inside);
        match preview {
            TilePreview::Texture(t) => {
                ui.painter().image(
                    t.id(),
                    img.shrink(4.0),
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            TilePreview::RotatedTexture(tex, angle) => paint_rotated_texture(ui, tex, img.shrink(4.0), angle),
            TilePreview::Color(color) => {
                ui.painter().rect_filled(img.shrink(5.0), 4.0, color);
            }
            TilePreview::Icon(icon) => {
                paint_icon(
                    ui.painter(),
                    img.shrink(size * if chrome_icons() { 0.18 } else { 0.30 }),
                    icon,
                    v.text_color(),
                );
            }
            TilePreview::Empty => {
                ui.painter().text(
                    img.center(),
                    egui::Align2::CENTER_CENTER,
                    "None",
                    egui::FontId::proportional(11.0),
                    v.weak_text_color(),
                );
            }
        }
        // Small corner marker hints that the tile opens a picker.
        let c = img.right_bottom() - vec2(6.0, 6.0);
        ui.painter().add(Shape::convex_polygon(
            vec![c + vec2(0.0, -5.0), c, c + vec2(-5.0, 0.0)],
            v.weak_text_color(),
            Stroke::NONE,
        ));
        if let Some(caption) = caption {
            let text = egui::RichText::new(caption).small();
            let galley = egui::WidgetText::from(text).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                size,
                egui::TextStyle::Small,
            );
            ui.painter().galley(
                pos2(img.center().x - galley.size().x / 2.0, img.bottom() + 2.0),
                galley,
                v.text_color(),
            );
        }
    }
    crate::tips::hover(response, hover)
}

/// Clickable thumbnail used inside the picker grids.
pub fn thumb(ui: &mut Ui, tex: Option<&egui::TextureHandle>, label: &str, selected: bool, tooltip: &str) -> Response {
    thumb_sized(ui, tex, label, selected, 56.0, tooltip)
}

/// Like [`thumb`] with a chosen image size.
pub fn thumb_sized(
    ui: &mut Ui,
    tex: Option<&egui::TextureHandle>,
    label: &str,
    selected: bool,
    size: f32,
    tooltip: &str,
) -> Response {
    thumb_sized_sensed(ui, tex, label, selected, size, tooltip, Sense::click_and_drag())
}

/// [`thumb_sized`] with a chosen sense (see [`brush_icon_button_sensed`]).
pub fn thumb_sized_sensed(
    ui: &mut Ui,
    tex: Option<&egui::TextureHandle>,
    label: &str,
    selected: bool,
    size: f32,
    tooltip: &str,
    sense: Sense,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size + 14.0), sense);
    response.widget_info(|| egui::WidgetInfo::selected(Role::Button, true, selected, label));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        let accent = ui.visuals().selection.stroke.color;
        if sculptor_style() {
            let card_rect = rect.shrink2(vec2(1.0, 1.0));
            let (bg, stroke) = if selected {
                (Color32::from_rgb(40, 42, 48), Stroke::new(1.0, Color32::from_rgb(72, 76, 85)))
            } else if response.hovered() {
                (Color32::from_rgb(34, 36, 42), Stroke::new(1.0, Color32::from_rgb(58, 62, 70)))
            } else {
                (Color32::TRANSPARENT, Stroke::NONE)
            };
            ui.painter().rect(card_rect, 8.0, bg, stroke, egui::StrokeKind::Inside);
            let img = Rect::from_center_size(
                pos2(card_rect.center().x, card_rect.top() + (size - 2.0) * 0.5 + 2.0),
                Vec2::splat(size - 6.0),
            );
            if let Some(t) = tex {
                ui.painter().image(t.id(), img, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            } else {
                ui.painter().text(
                    img.center(),
                    egui::Align2::CENTER_CENTER,
                    "None",
                    egui::FontId::proportional(11.0),
                    v.weak_text_color(),
                );
            }
            let text_color = if selected {
                Color32::from_rgb(230, 232, 238)
            } else if response.hovered() {
                Color32::from_rgb(210, 214, 222)
            } else {
                Color32::from_rgb(175, 178, 186)
            };
            let galley = egui::WidgetText::from(egui::RichText::new(label).size(10.5)).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                size - 4.0,
                egui::TextStyle::Small,
            );
            ui.painter().galley(
                pos2(card_rect.center().x - galley.size().x / 2.0, card_rect.bottom() - 15.0),
                galley,
                text_color,
            );
        } else {
            let img = Rect::from_min_size(rect.min, Vec2::splat(size));
            let stroke = if selected {
                Stroke::new(1.5, accent)
            } else if response.hovered() {
                Stroke::new(1.0, Color32::from_gray(140))
            } else {
                Stroke::NONE
            };
            ui.painter().rect(img, 5.0, tile_plate(v).0, stroke, egui::StrokeKind::Inside);
            if let Some(t) = tex {
                ui.painter().image(
                    t.id(),
                    img.shrink(3.0),
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                ui.painter().text(
                    img.center(),
                    egui::Align2::CENTER_CENTER,
                    "None",
                    egui::FontId::proportional(11.0),
                    v.weak_text_color(),
                );
            }
            // A little over the tile's own width: the gap beside it is wider.
            let galley = egui::WidgetText::from(egui::RichText::new(label).size(10.0)).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                size + 6.0,
                egui::TextStyle::Small,
            );
            ui.painter().galley(
                pos2(img.center().x - galley.size().x / 2.0, img.bottom() + 1.0),
                galley,
                v.text_color(),
            );
        }
    }
    crate::tips::hover(response, tooltip)
}

/// Whether the Studio theme's drawing style is on (set by `apply_theme`):
/// quiet section headings with a divider, and selected items as a
/// dark fill with an accent outline rather than an accent-tinted fill.
/// The brush icons' clay color as packed sRGB, or `u32::MAX` for the
/// original terracotta (Theme window > Colors > Brush icons).
static BRUSH_CLAY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);

/// Set the brush icons' clay color (`None`: the original terracotta).
/// Icons in another color are separate cached textures, so a change shows
/// on the next frame.
pub fn set_brush_clay(rgb: Option<[u8; 3]>) {
    let packed = rgb.map_or(u32::MAX, |[r, g, b]| u32::from_be_bytes([0, r, g, b]));
    BRUSH_CLAY.store(packed, std::sync::atomic::Ordering::Relaxed);
}

fn brush_clay() -> Option<[u8; 3]> {
    let packed = BRUSH_CLAY.load(std::sync::atomic::Ordering::Relaxed);
    (packed != u32::MAX).then(|| {
        let [_, r, g, b] = packed.to_be_bytes();
        [r, g, b]
    })
}

/// The original terracotta clay of the brush icons, in linear light.
const CLAY_LINEAR: [f32; 3] = [0.62, 0.26, 0.15];

/// An sRGB color in linear light, as the brush icon shading works.
fn srgb_to_linear(rgb: [u8; 3]) -> [f32; 3] {
    rgb.map(|c| {
        let s = c as f32 / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    })
}

static STUDIO_STYLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static METAL_STYLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Turn the dark metal look on or off (the Dark Meadow themes, set by `apply_theme`).
pub fn set_metal_style(on: bool) {
    METAL_STYLE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the dark metal look is on: panels and floating bars painted with a
/// soft top-lit gradient and a highlight line, brushed-metal buttons, glossier icons.
pub fn metal_style() -> bool {
    METAL_STYLE.load(std::sync::atomic::Ordering::Relaxed)
}
static SCULPTOR_STYLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_studio_style(on: bool) {
    STUDIO_STYLE.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn studio_style() -> bool {
    STUDIO_STYLE.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_sculptor_style(on: bool) {
    SCULPTOR_STYLE.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn sculptor_style() -> bool {
    SCULPTOR_STYLE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Fill `rect` (rounded by `corner`) with a vertical gradient from `top` to
/// `bottom`.
pub fn gradient_rect(p: &Painter, rect: Rect, corner: f32, top: Color32, bottom: Color32) {
    if rect.is_positive() {
        p.add(gradient_shape(rect, corner, top, bottom));
    }
}

/// A rounded rect filled with a vertical gradient, as one mesh: a fan of
/// triangles over the rounded outline, so it costs a few dozen vertices
/// however big the rect is.
pub fn gradient_shape(rect: Rect, corner: f32, top: Color32, bottom: Color32) -> Shape {
    let mut outline = Vec::new();
    egui::epaint::tessellator::path::rounded_rectangle(
        &mut outline,
        egui::epaint::RoundedRect::new(rect, egui::epaint::CornerRadiusF32::same(corner.max(0.0))),
    );
    let shade = |y: f32| {
        let t = ((y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
        lerp_color_alpha(top, bottom, t)
    };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.center(), shade(rect.center().y));
    for q in &outline {
        mesh.colored_vertex(*q, shade(q.y));
    }
    let n = outline.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    Shape::mesh(mesh)
}

fn lerp_color_alpha(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

/// The two ends of a dark metal gradient around `base`: lighter where the
/// light from above falls, darker below.
pub fn metal_ends(base: Color32) -> (Color32, Color32) {
    (lerp_color(base, Color32::from_rgb(150, 160, 176), 0.13), lerp_color(base, Color32::BLACK, 0.4))
}

/// A brushed dark-metal surface: a top-lit gradient over `base`, a thin
/// bright line along the top edge and a dark one along the bottom.
pub fn metal_surface(p: &Painter, rect: Rect, corner: f32, base: Color32) {
    let (top, bottom) = metal_ends(base);
    gradient_rect(p, rect, corner, top, bottom);
    let inset = corner.min(rect.width() * 0.5) * 0.7;
    let hi = Color32::from_white_alpha(26);
    p.line_segment(
        [pos2(rect.left() + inset, rect.top() + 0.5), pos2(rect.right() - inset, rect.top() + 0.5)],
        Stroke::new(1.0, hi),
    );
    p.line_segment(
        [pos2(rect.left() + inset, rect.bottom() - 0.5), pos2(rect.right() - inset, rect.bottom() - 0.5)],
        Stroke::new(1.0, Color32::from_black_alpha(110)),
    );
}

/// In the dark metal themes, paint the panel this `ui` fills (its clip rect)
/// as brushed metal before anything else is drawn in it. Call first thing
/// inside a panel's contents.
pub fn metal_panel(ui: &Ui) {
    if !metal_style() {
        return;
    }
    let rect = ui.clip_rect();
    let base = ui.visuals().panel_fill;
    // Tall panels get a long, gentle fall-off; bars a crisper one.
    let (top, bottom) = metal_ends(base);
    let bottom = if rect.height() > 160.0 { lerp_color(base, bottom, 0.55) } else { bottom };
    let p = ui.painter();
    gradient_rect(p, rect, 0.0, top, bottom);
    p.line_segment(
        [rect.left_top() + vec2(0.0, 0.5), rect.right_top() + vec2(0.0, 0.5)],
        Stroke::new(1.0, Color32::from_white_alpha(14)),
    );
    p.line_segment(
        [rect.left_bottom() - vec2(0.0, 0.5), rect.right_bottom() - vec2(0.0, 0.5)],
        Stroke::new(1.0, Color32::from_black_alpha(120)),
    );
}

/// A floating bar or button over the viewport: brushed metal in the dark
/// metal themes, the window fill elsewhere.
pub fn floating_surface(ui: &Ui, rect: Rect, corner: f32, hovered: bool) {
    let v = ui.visuals();
    let base = if hovered { v.widgets.hovered.weak_bg_fill } else { v.window_fill };
    let p = ui.painter();
    if metal_style() {
        metal_surface(p, rect, corner, base);
        p.rect_stroke(rect, corner, v.window_stroke, egui::StrokeKind::Inside);
    } else {
        p.rect(rect, corner, base.gamma_multiply(0.92), v.window_stroke, egui::StrokeKind::Inside);
    }
}

/// The accent glow behind a selected control in the dark metal themes.
fn accent_glow(p: &Painter, rect: Rect, corner: f32, accent: Color32) {
    for (grow, alpha) in [(3.0, 0.07), (1.5, 0.12)] {
        p.rect_filled(rect.expand(grow), corner + grow, accent.gamma_multiply(alpha));
    }
}

/// How much of the usual corner radius the Studio theme keeps: a little
/// squarer than the other themes, without going sharp.
pub const STUDIO_ROUNDING: f32 = 0.6;

/// A corner radius `r` drawn by the app itself (popups, tiles, swatches),
/// made squarer in the Studio theme to match its widgets.
pub fn rounding(r: f32) -> f32 {
    if studio_style() { r * STUDIO_ROUNDING } else { r }
}

/// A slider that, in the Studio theme, draws its handle as a solid bar with
/// no outline, and in the Sculptor theme draws a pill track with a concentric
/// circle knob. Elsewhere it is egui's slider unchanged.
pub struct Bar<'a>(pub egui::Slider<'a>);

impl egui::Widget for Bar<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        // The rail gives way so that rail, number box and label stay inside
        // the place there is, whatever the number's suffix is. What the rest
        // takes is measured once drawn and kept for the next frame.
        let asked = ui.spacing().slider_width;
        let avail = ui.available_width();
        let extras_id = ui.next_auto_id().with("bar extras");
        let known = ui.data(|d| d.get_temp::<f32>(extras_id));
        let extras = known.unwrap_or(ui.spacing().interact_size.x + ui.spacing().item_spacing.x);
        let rail_w = asked.min(avail - extras).max(36.0);
        ui.spacing_mut().slider_width = rail_w;
        let response = self.paint(ui);
        ui.spacing_mut().slider_width = asked;
        // Only ever wider: a rail that changed length with the digits would
        // move under the finger dragging it.
        let measured = response.rect.width() - rail_w;
        if known.is_none_or(|k| measured > k + 0.5) {
            ui.data_mut(|d| d.insert_temp(extras_id, measured));
            if response.rect.width() > avail + 0.5 {
                ui.ctx().request_discard("slider fitted to its row");
            }
        }
        response
    }
}

impl Bar<'_> {
    fn paint(self, ui: &mut Ui) -> Response {
        if !studio_style() && !sculptor_style() {
            return ui.add(self.0);
        }
        let layer = ui.layer_id();
        let start = ui.ctx().graphics(|g| g.get(layer).map_or(0, |l| l.next_idx().0));
        let slider = if sculptor_style() { self.0.trailing_fill(true) } else { self.0 };
        let response = ui.add(slider);
        let rail = ui.visuals().widgets.inactive.bg_fill;
        if meadow_style() {
            // Made before the shapes are locked for repainting.
            let handle = art::handle_texture(ui.ctx(), slider_handle_side(ui.spacing().slider_rail_height));
            let v = ui.visuals();
            let fade = ui.opacity();
            let look = SculptedSlider {
                groove: v.extreme_bg_color.gamma_multiply(fade),
                edge: v.window_stroke.color.gamma_multiply(fade),
                handle: handle.id(),
                fade,
            };
            ui.ctx().graphics_mut(|g| sculpted_slider(g.entry(layer), start, &look));
        } else if studio_style() {
            ui.ctx().graphics_mut(|g| solid_handle(g.entry(layer), start, rail));
        } else if sculptor_style() {
            let accent = ui.visuals().selection.stroke.color;
            ui.ctx().graphics_mut(|g| concentric_handle(g.entry(layer), start, rail, accent));
        }
        response
    }
}

/// Side of the sculpted slider handle for a rail `rail` points high.
fn slider_handle_side(rail: f32) -> f32 {
    rail.clamp(15.0, 24.0)
}

/// Colors of a [`sculpted_slider`].
struct SculptedSlider {
    groove: Color32,
    edge: Color32,
    /// The drawn handle.
    handle: egui::TextureId,
    /// Under 1 while the slider is disabled.
    fade: f32,
}

/// Repaints the slider among the shapes from `start` on (see [`Bar`]): a slim
/// groove, gold up to the value, and a sculpted silver handle.
fn sculpted_slider(list: &mut egui::layers::PaintList, start: usize, look: &SculptedSlider) {
    let (mut rail, mut handle) = (None, None);
    for (i, c) in list.all_entries().enumerate().skip(start) {
        let Shape::Rect(r) = &c.shape else { continue };
        if rail.is_none() && r.stroke.width == 0.0 && r.rect.width() > r.rect.height() {
            rail = Some((i, r.rect));
        } else if rail.is_some() && r.stroke.width > 0.0 && r.rect.height() > r.rect.width() {
            handle = Some((i, r.rect));
            break;
        }
    }
    let (Some((rail_at, rail)), Some((handle_at, handle))) = (rail, handle) else { return };
    let h = (rail.height() * 0.34).clamp(4.0, 10.0);
    let groove = Rect::from_center_size(rail.center(), vec2(rail.width(), h));
    let round = h * 0.5;
    let at = handle.center().x;
    for i in rail_at..handle_at {
        list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
            c.shape = if i == rail_at {
                let edge = Stroke::new(1.0, look.edge);
                Shape::Rect(egui::epaint::RectShape::new(groove, round, look.groove, edge, egui::StrokeKind::Inside))
            } else {
                let mut gold = groove;
                gold.max.x = at.clamp(gold.left() + 1.0, gold.right());
                let tone = |r, g, b| Color32::from_rgb(r, g, b).gamma_multiply(look.fade);
                gradient_shape(gold, round.min(gold.width() * 0.5), tone(0xF6, 0xCB, 0x78), tone(0xC0, 0x86, 0x34))
            };
        });
    }
    let knob = Rect::from_center_size(pos2(at, rail.center().y), Vec2::splat(slider_handle_side(rail.height())));
    list.mutate_shape(egui::layers::ShapeIdx(handle_at), |c| {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        c.shape = Shape::image(look.handle, knob, uv, Color32::WHITE.gamma_multiply(look.fade));
    });
}

/// Repaints the slider handle among the shapes from `start` on as a solid
/// bar with no outline (see [`Bar`]). `rail` is the rail's colour, which an
/// idle handle shares.
fn solid_handle(list: &mut egui::layers::PaintList, start: usize, rail: Color32) {
    let handle = list
        .all_entries()
        .enumerate()
        .skip(start)
        .filter_map(|(i, c)| match &c.shape {
            Shape::Rect(r) if r.stroke.width > 0.0 && r.rect.height() > r.rect.width() => Some(i),
            _ => None,
        })
        .last();
    if let Some(i) = handle {
        list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
            if let Shape::Rect(r) = &mut c.shape {
                if r.fill == rail {
                    r.fill = r.stroke.color;
                }
                r.stroke = Stroke::NONE;
            }
        });
    }
}

/// Repaints the slider as a pill-shaped track with a concentric circle handle (Sculptor theme).
fn concentric_handle(list: &mut egui::layers::PaintList, start: usize, rail_fill: Color32, accent: Color32) {
    let entries = list.all_entries();
    let mut rail_idx = None;
    let mut handle_idx = None;

    for (i, c) in entries.enumerate().skip(start) {
        match &c.shape {
            Shape::Rect(r) if r.stroke.width > 0.0 && r.rect.height() > r.rect.width() => {
                handle_idx = Some(i);
            }
            Shape::Rect(r) if r.rect.width() > r.rect.height() && rail_idx.is_none() => {
                rail_idx = Some(i);
            }
            _ => {}
        }
    }

    let Some(h_idx) = handle_idx else { return };

    // Update rail if found: pill shape, dark recessed fill, and subtle 1px border.
    if let Some(r_idx) = rail_idx {
        list.mutate_shape(egui::layers::ShapeIdx(r_idx), |c| {
            if let Shape::Rect(r) = &mut c.shape {
                r.fill = rail_fill;
                r.stroke = Stroke::new(1.0, Color32::from_rgb(60, 63, 72));
                r.corner_radius = egui::CornerRadius::same((r.rect.height() * 0.5).round().min(255.0) as u8);
            }
        });
    }

    // Update trailing fill rect between rail and handle
    if let Some(r_idx) = rail_idx {
        for i in (r_idx + 1)..h_idx {
            list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                if let Shape::Rect(r) = &mut c.shape {
                    if r.rect.height() > r.rect.width() {
                        return;
                    }
                    r.fill = accent;
                    let rad = (r.rect.height() * 0.5).round().min(255.0) as u8;
                    r.corner_radius = egui::CornerRadius { nw: rad, sw: rad, ne: 0, se: 0 };
                    r.stroke = Stroke::NONE;
                }
            });
        }
    }

    // Replace handle with concentric target knob: outer accent ring, dark gap, solid accent dot.
    list.mutate_shape(egui::layers::ShapeIdx(h_idx), |c| {
        if let Shape::Rect(r) = &mut c.shape {
            let pos = r.rect.center();
            let h = r.rect.height();
            let out_r = (h * 0.58).clamp(8.0, 14.0);
            let mid_r = out_r * 0.72;
            let inner_r = out_r * 0.44;

            let knob_shapes = vec![
                Shape::circle_filled(pos, out_r, accent),
                Shape::circle_filled(pos, mid_r, Color32::from_rgb(44, 45, 50)),
                Shape::circle_filled(pos, inner_r, accent),
            ];
            c.shape = Shape::Vec(knob_shapes);
        }
    });
}

/// Fill and outline for a selected row or tile, with `tint` the strength of
/// the accent fill in the other themes.
pub fn selected_look(v: &egui::Visuals, tint: f32) -> (Color32, Stroke) {
    let accent = v.selection.stroke.color;
    if studio_style() {
        (v.widgets.inactive.weak_bg_fill, Stroke::new(1.0, accent))
    } else if sculptor_style() {
        (Color32::from_rgb(40, 42, 48), Stroke::new(1.0, Color32::from_rgb(72, 76, 85)))
    } else {
        (accent.linear_multiply(tint), Stroke::new(1.0, accent))
    }
}

/// Collapsible inspector section with a consistent header style.
/// `tip` is the hover (and long-press) explanation of the section.
pub fn section<R>(
    ui: &mut Ui,
    title: &str,
    tip: &str,
    default_open: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    section_with_id(ui, title, title, tip, default_open, None, add)
}

pub fn section_with_id<R>(
    ui: &mut Ui,
    id: &str,
    title: &str,
    tip: &str,
    default_open: bool,
    open: Option<bool>,
    add: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    // The layout tests open every section at once.
    #[cfg(test)]
    let open = open.or_else(|| ui.data(|d| d.get_temp::<bool>(egui::Id::unique("test_open_sections"))));
    let header = if studio_style() {
        // A thin divider, then the title small and quiet, in the same case as the Graphite style.
        let r = ui.available_rect_before_wrap();
        let y = r.top() + 1.0;
        ui.painter().hline(r.x_range(), y, ui.visuals().widgets.noninteractive.bg_stroke);
        ui.add_space(4.0);
        egui::RichText::new(title).size(12.5).strong().weak()
    } else {
        egui::RichText::new(title).strong().size(14.0)
    };
    let opened = egui::CollapsingHeader::new(header).id_salt(id).default_open(default_open).open(open).show_unindented(
        ui,
        |ui| {
            ui.add_space(2.0);
            let r = add(ui);
            ui.add_space(4.0);
            r
        },
    );
    crate::tips::hover(opened.header_response.clone(), tip);
    ui.add_space(2.0);
    opened.body_returned
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_shape(rect: Rect, fill: Color32, stroke: Stroke) -> Shape {
        Shape::Rect(egui::epaint::RectShape::new(rect, 2.0, fill, stroke, egui::StrokeKind::Inside))
    }

    fn rect_at(list: &egui::layers::PaintList, i: usize) -> egui::epaint::RectShape {
        match &list.all_entries().nth(i).unwrap().shape {
            Shape::Rect(r) => r.clone(),
            s => panic!("not a rect: {s:?}"),
        }
    }

    #[test]
    fn section_stays_open_when_its_title_changes() {
        let ctx = egui::Context::default();
        for (title, open, expected) in
            [("Alpha", None, false), ("Alpha", Some(true), true), ("Alpha: Scales", None, true)]
        {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                assert_eq!(section_with_id(ui, "Alpha", title, "", false, open, |_| ()).is_some(), expected);
            });
            output.textures_delta.clear();
        }
    }

    #[test]
    fn the_studio_slider_handle_is_a_solid_bar() {
        let rail = Color32::from_gray(38);
        let outline = Stroke::new(1.0, Color32::from_gray(190));
        let accent = Color32::from_rgb(230, 120, 40);
        let clip = Rect::EVERYTHING;
        let mut list = egui::layers::PaintList::default();
        // Something painted before the slider: never touched.
        list.add(clip, rect_shape(Rect::from_min_size(pos2(0.0, 0.0), vec2(4.0, 20.0)), rail, outline));
        let start = list.next_idx().0;
        list.add(clip, rect_shape(Rect::from_min_size(pos2(10.0, 0.0), vec2(120.0, 16.0)), rail, Stroke::NONE));
        list.add(clip, rect_shape(Rect::from_min_size(pos2(60.0, -2.0), vec2(6.0, 20.0)), rail, outline));
        list.add(clip, rect_shape(Rect::from_min_size(pos2(140.0, 0.0), vec2(40.0, 18.0)), rail, outline));
        solid_handle(&mut list, start, rail);
        // Idle: filled with the outline's colour, and no outline.
        let h = rect_at(&list, 2);
        assert_eq!(h.fill, outline.color);
        assert_eq!(h.stroke, Stroke::NONE);
        // The rail, the value box and earlier shapes are unchanged.
        assert_eq!(rect_at(&list, 1).fill, rail);
        assert_eq!(rect_at(&list, 3).stroke, outline);
        assert_eq!(rect_at(&list, 0).stroke, outline);

        // Hovered or dragged: keeps its accent fill, still with no outline.
        let mut list = egui::layers::PaintList::default();
        list.add(clip, rect_shape(Rect::from_min_size(pos2(60.0, -2.0), vec2(6.0, 20.0)), accent, outline));
        solid_handle(&mut list, 0, rail);
        assert_eq!(rect_at(&list, 0).fill, accent);
        assert_eq!(rect_at(&list, 0).stroke, Stroke::NONE);
    }

    #[test]
    fn the_sculptor_slider_handle_is_concentric() {
        let rail = Color32::from_gray(32);
        let outline = Stroke::new(1.0, Color32::from_gray(190));
        let accent = Color32::from_rgb(216, 129, 93);
        let clip = Rect::EVERYTHING;
        let mut list = egui::layers::PaintList::default();
        let start = list.next_idx().0;
        list.add(clip, rect_shape(Rect::from_min_size(pos2(10.0, 0.0), vec2(120.0, 16.0)), rail, Stroke::NONE));
        list.add(clip, rect_shape(Rect::from_min_size(pos2(10.0, 0.0), vec2(50.0, 16.0)), rail, Stroke::NONE));
        list.add(clip, rect_shape(Rect::from_min_size(pos2(60.0, -2.0), vec2(6.0, 20.0)), rail, outline));
        concentric_handle(&mut list, start, rail, accent);

        // Rail has pill rounding and stroke
        let r = rect_at(&list, 0);
        assert_eq!(r.fill, rail);
        assert_eq!(r.stroke.width, 1.0);
        assert_eq!(r.corner_radius.nw, 8);

        // Trailing fill has accent
        let fill = rect_at(&list, 1);
        assert_eq!(fill.fill, accent);

        // Handle is replaced with concentric circle shapes
        let handle_shape = &list.all_entries().nth(2).unwrap().shape;
        match handle_shape {
            Shape::Vec(shapes) => {
                assert_eq!(shapes.len(), 3);
            }
            s => panic!("expected Shape::Vec for concentric knob: {s:?}"),
        }
    }

    /// Shapes `paint` adds to a fresh painter.
    fn shapes_painted(paint: impl Fn(&Painter)) -> usize {
        let ctx = egui::Context::default();
        let mut count = 0;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let layer = ui.layer_id();
            let before = ui.ctx().graphics(|g| g.get(layer).map_or(0, |l| l.next_idx().0));
            paint(ui.painter());
            count = ui.ctx().graphics(|g| g.get(layer).map_or(0, |l| l.next_idx().0)) - before;
        });
        out.textures_delta.clear();
        count
    }

    #[test]
    fn every_icon_is_in_the_set_and_paints_in_both_styles() {
        // Icon::ALL lists every icon once, in index order.
        for (i, icon) in Icon::ALL.iter().enumerate() {
            assert_eq!(icon.index(), i, "{icon:?} is out of place in Icon::ALL");
        }
        let rect = Rect::from_min_size(pos2(10.0, 10.0), Vec2::splat(24.0));
        let text = Color32::from_rgb(224, 220, 238);
        for icon in Icon::ALL {
            let flat = shapes_painted(|p| paint_icon_ink(p, rect, icon, &Ink::flat(text)));
            assert!(flat > 0, "{icon:?} paints nothing in the painted style");
            let chrome = shapes_painted(|p| {
                for (ink, off) in chrome::chrome_passes(rect, text) {
                    paint_icon_ink(p, rect.translate(off), icon, &ink);
                }
            });
            assert!(chrome >= flat, "{icon:?}: every metal pass paints ({chrome} < {flat})");
            assert!(shapes_painted(|p| chrome::paint_chrome_icon(p, rect, icon, text)) > 0, "{icon:?} shows");
        }
        // The play bar's transport, the Live switch and the view tools all have icons.
        for icon in [Icon::Play, Icon::Pause, Icon::Stop, Icon::Loop, Icon::Live, Icon::HideUi, Icon::Mirror] {
            assert!(Icon::ALL.contains(&icon));
        }
    }

    #[test]
    fn the_sculpted_slider_has_a_slim_groove_a_gold_fill_and_a_drawn_handle() {
        let rail = Color32::from_gray(38);
        let outline = Stroke::new(1.0, Color32::from_gray(190));
        let clip = Rect::EVERYTHING;
        let look = SculptedSlider { groove: Color32::BLACK, edge: rail, handle: egui::TextureId::default(), fade: 1.0 };
        for fill in [50.0, 3.0] {
            let mut list = egui::layers::PaintList::default();
            list.add(clip, rect_shape(Rect::from_min_size(pos2(10.0, 0.0), vec2(120.0, 22.0)), rail, Stroke::NONE));
            list.add(clip, rect_shape(Rect::from_min_size(pos2(10.0, 0.0), vec2(fill, 22.0)), rail, Stroke::NONE));
            let handle = Rect::from_min_size(pos2(8.0 + fill, -1.0), vec2(6.0, 24.0));
            list.add(clip, rect_shape(handle, rail, outline));
            list.add(clip, rect_shape(Rect::from_min_size(pos2(140.0, 0.0), vec2(40.0, 18.0)), rail, outline));
            sculpted_slider(&mut list, 0, &look);
            assert!(rect_at(&list, 0).rect.height() <= 10.0, "slim");
            assert_eq!(rect_at(&list, 0).rect.width(), 120.0, "as long as it was");
            for i in [1, 2] {
                let shape = &list.all_entries().nth(i).unwrap().shape;
                assert!(matches!(shape, Shape::Mesh(_)), "{i}: {shape:?}");
            }
            let knob = list.all_entries().nth(2).unwrap().shape.visual_bounding_rect();
            assert!((knob.center().x - handle.center().x).abs() < 0.1, "{knob:?} on {handle:?}");
            assert_eq!(rect_at(&list, 3).stroke, outline, "the value box is unchanged");
        }
    }

    #[test]
    fn a_switch_is_a_checkbox_with_a_label_you_can_tap() {
        for meadow in [true, false] {
            set_meadow_style(meadow);
            let ctx = egui::Context::default();
            let mut on = false;
            let mut rect = Rect::NOTHING;
            let mut frame = |events: Vec<egui::Event>, on: &mut bool| {
                let raw = egui::RawInput { events, ..Default::default() };
                let mut out = ctx.run_ui(raw, |ui| rect = ui.switch(on, "Keep proportions").rect);
                out.textures_delta.clear();
                rect
            };
            let rect = frame(vec![], &mut on);
            assert!(rect.width() > 100.0, "the label is part of it: {rect:?}");
            let at = rect.right_center() - vec2(6.0, 0.0);
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(vec![egui::Event::PointerMoved(at)], &mut on);
            frame(vec![press(true)], &mut on);
            frame(vec![press(false)], &mut on);
            assert!(on, "meadow {meadow}");
        }
        set_meadow_style(false);
    }

    #[test]
    fn every_brush_has_help_and_a_distinct_icon() {
        let sample = |k: BrushKind| -> Vec<i32> {
            (0..=20).map(|i| (brush_profile(k, i as f32 / 10.0 - 1.0) * 1000.0) as i32).collect()
        };
        for (i, a) in BrushKind::ALL.iter().enumerate() {
            assert!(brush_description(*a).len() > 20, "{a:?}");
            for x in 0..=20 {
                let h = brush_profile(*a, x as f32 / 10.0 - 1.0);
                assert!(h.is_finite() && (-0.7..=0.95).contains(&h), "{a:?} profile out of range: {h}");
            }
            for b in &BrushKind::ALL[i + 1..] {
                // Flatten and Planar Trim share a profile; the plane line tells them apart.
                if matches!((a, b), (BrushKind::Flatten, BrushKind::PlanarTrim)) {
                    continue;
                }
                assert_ne!(sample(*a), sample(*b), "{a:?} and {b:?} icons look identical");
            }
        }
    }

    #[test]
    fn brush_icons_take_the_chosen_clay_color() {
        let center = |img: &egui::ColorImage| img.pixels[16 * 32 + 16];
        let clay = brush_preview_image(BrushKind::Draw, 32, CLAY_LINEAR);
        let blue = brush_preview_image(BrushKind::Draw, 32, srgb_to_linear([40, 90, 220]));
        assert!(center(&clay).r() > center(&clay).b(), "terracotta by default");
        assert!(center(&blue).b() > center(&blue).r(), "blue when asked");
        // Mask keeps its own blue whatever the clay.
        let mask = |c| brush_preview_image(BrushKind::Mask, 32, c);
        assert_eq!(center(&mask(CLAY_LINEAR)), center(&mask(srgb_to_linear([0, 200, 0]))));
        // The tint is kept between frames and cleared with None.
        set_brush_clay(Some([1, 2, 3]));
        assert_eq!(brush_clay(), Some([1, 2, 3]));
        set_brush_clay(None);
        assert_eq!(brush_clay(), None);
    }

    #[test]
    fn previews_are_round_and_distinct() {
        let images: Vec<_> = BrushKind::ALL.iter().map(|k| brush_preview_image(*k, 32, CLAY_LINEAR)).collect();
        for (k, img) in BrushKind::ALL.iter().zip(&images) {
            assert_eq!(img.pixels.len(), 32 * 32);
            assert_eq!(img.pixels[0].a(), 0, "{k:?}: corners are transparent");
            assert_eq!(img.pixels[16 * 32 + 16].a(), 255, "{k:?}: center is opaque");
        }
        for i in 0..images.len() {
            for j in i + 1..images.len() {
                assert!(images[i].pixels != images[j].pixels, "{:?} vs {:?}", BrushKind::ALL[i], BrushKind::ALL[j]);
            }
        }
        let m = material_image(oxy_render::MatcapPreset::Jade, 32);
        assert_eq!(m.pixels[0].a(), 0);
        assert_eq!(m.pixels[16 * 32 + 16].a(), 255);
    }
}
