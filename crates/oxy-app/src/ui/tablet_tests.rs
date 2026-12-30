//! The interface on a tablet, driven headless: the user's own screen (1280 x
//! 800 points, the Touch layout) and narrower ones. Nothing in a panel may be
//! wider than the panel, and every tool has to work with one finger.

use super::*;
use crate::touch_input::{Touches, ui_owns_press};
use serde_json::json;
use winit::event::TouchPhase;

pub(super) const TABLET: egui::Vec2 = egui::vec2(1280.0, 800.0);

/// A tablet with the app on it: frames are laid out at `size`, and fingers go
/// to the interface or the viewport the way the Android app routes them.
pub(super) struct Tablet {
    pub ed: Editor,
    pub ctx: egui::Context,
    pub size: egui::Vec2,
    /// Draw Android's file chooser too.
    chooser: bool,
    /// Pages and copied text the interface asked for.
    pub commands: Vec<egui::OutputCommand>,
    touches: Touches,
    /// Named widgets of the last frame: label, rect.
    pub nodes: Vec<(String, egui::accesskit::Role, egui::Rect)>,
    /// Which node of `nodes` each one is inside (its parents), as indices.
    parents: Vec<Option<usize>>,
}

impl Tablet {
    pub fn new(size: egui::Vec2) -> Self {
        let mut ed = Editor::for_tests();
        ed.show_welcome = false;
        ed.layout = UiLayout::Touch;
        ed.slim_touch = true;
        ed.pixels_per_point = 1.0;
        ed.inspector_width = 0.0;
        let ctx = egui::Context::default();
        apply_theme(
            &ctx,
            ThemePreset::default(),
            Default::default(),
            AccentPreset::Terracotta,
            [0xE0, 0x7A, 0x4F],
            CornerStyle::Rounded,
            SliderSize::Normal,
            None,
            false,
            1.0,
            UiLayout::Touch,
            None,
            0.0,
            0.0,
        );
        ctx.enable_accesskit();
        let mut t = Self {
            ed,
            ctx,
            size,
            chooser: false,
            commands: Vec::new(),
            touches: Touches::default(),
            nodes: Vec::new(),
            parents: Vec::new(),
        };
        t.settle();
        t
    }

    pub fn frame(&mut self, mut events: Vec<egui::Event>) {
        crate::agent_screen::before(&self.ctx, &mut self.ed, &mut events);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            events,
            ..Default::default()
        };
        let ed = &mut self.ed;
        let (mut action, mut canvas) = (None, egui::Rect::NOTHING);
        let chooser = self.chooser;
        let mut out = self.ctx.run_ui(raw, |ui| {
            (action, canvas) = draw(ui, ed);
            if chooser {
                crate::dialogs::android::ui(ui.ctx());
            }
        });
        out.textures_delta.clear();
        crate::agent_screen::after(&self.ctx, &mut self.ed, &mut out.platform_output, &mut action);
        self.commands.append(&mut out.platform_output.commands);
        let c = [canvas.min.x, canvas.min.y, canvas.width(), canvas.height()];
        self.ed.canvas_full = c;
        self.ed.canvas = c;
        if let Some(update) = out.platform_output.accesskit_update {
            let index: std::collections::HashMap<_, _> =
                update.nodes.iter().enumerate().map(|(i, (id, _))| (*id, i)).collect();
            self.parents = vec![None; update.nodes.len()];
            for (i, (_, n)) in update.nodes.iter().enumerate() {
                for child in n.children() {
                    if let Some(&c) = index.get(child) {
                        self.parents[c] = Some(i);
                    }
                }
            }
            self.nodes = update
                .nodes
                .iter()
                .map(|(_, n)| {
                    let rect = n.bounds().map_or(egui::Rect::NOTHING, |b| {
                        egui::Rect::from_min_max(
                            egui::pos2(b.x0 as f32, b.y0 as f32),
                            egui::pos2(b.x1 as f32, b.y1 as f32),
                        )
                    });
                    (n.label().or(n.value()).unwrap_or_default().to_owned(), n.role(), rect)
                })
                .collect();
        }
    }

    pub fn settle(&mut self) {
        for _ in 0..6 {
            self.frame(vec![]);
        }
    }

    /// The first widget labelled `label` that is on the screen.
    pub fn find(&self, label: &str) -> Option<egui::Rect> {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, self.size);
        self.nodes.iter().find(|(n, _, r)| n == label && screen.contains(r.center())).map(|(_, _, r)| *r)
    }

    pub fn get(&self, label: &str) -> egui::Rect {
        self.find(label).unwrap_or_else(|| {
            let names: Vec<&str> = self.nodes.iter().map(|(n, _, _)| n.as_str()).filter(|n| !n.is_empty()).collect();
            panic!("no {label:?} on screen; there is {names:?}")
        })
    }

    fn touch(&mut self, id: u64, phase: TouchPhase, p: egui::Pos2) -> Vec<egui::Event> {
        let (ctx, full) = (self.ctx.clone(), self.ed.canvas_full);
        self.touches.handle(&mut self.ed, id, phase, Vec2::new(p.x, p.y), None, |at| ui_owns_press(&ctx, at, full));
        let egui_phase = match phase {
            TouchPhase::Started => egui::TouchPhase::Start,
            TouchPhase::Moved => egui::TouchPhase::Move,
            TouchPhase::Ended => egui::TouchPhase::End,
            TouchPhase::Cancelled => egui::TouchPhase::Cancel,
        };
        let mut events = vec![egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(id),
            phase: egui_phase,
            pos: p,
            force: None,
        }];
        if id == 1 {
            events.push(egui::Event::PointerMoved(p));
            match phase {
                TouchPhase::Started => events.push(tests::primary(p, true)),
                TouchPhase::Ended => events.push(tests::primary(p, false)),
                _ => {}
            }
        }
        events
    }

    pub fn down(&mut self, id: u64, p: egui::Pos2) {
        let e = self.touch(id, TouchPhase::Started, p);
        self.frame(e);
    }

    pub fn moved(&mut self, id: u64, p: egui::Pos2) {
        let e = self.touch(id, TouchPhase::Moved, p);
        self.frame(e);
    }

    pub fn up(&mut self, id: u64, p: egui::Pos2) {
        let e = self.touch(id, TouchPhase::Ended, p);
        self.frame(e);
        self.frame(vec![egui::Event::PointerGone]);
        self.frame(vec![]);
    }

    pub fn tap(&mut self, p: egui::Pos2) {
        self.down(1, p);
        self.up(1, p);
        self.settle();
    }

    /// A tap so short, on a device so slow, that all of it reaches one frame.
    pub fn quick_tap(&mut self, p: egui::Pos2) {
        let mut e = self.touch(1, TouchPhase::Started, p);
        e.extend(self.touch(1, TouchPhase::Ended, p));
        e.push(egui::Event::PointerGone);
        self.frame(e);
        self.settle();
    }

    pub fn tap_on(&mut self, label: &str) {
        let at = self.get(label).center();
        self.tap(at);
    }

    /// One finger along `path`.
    pub fn drag(&mut self, path: &[egui::Pos2]) {
        self.down(1, path[0]);
        for pair in path.windows(2) {
            for i in 1..=8 {
                self.moved(1, pair[0] + (pair[1] - pair[0]) * (i as f32 / 8.0));
            }
        }
        self.up(1, *path.last().unwrap());
        self.settle();
    }

    pub fn canvas(&self) -> egui::Rect {
        let [x, y, w, h] = self.ed.canvas;
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
    }
}

/// Open or close every section of the settings panel, by its header.
fn open_every_section(t: &mut Tablet) {
    t.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("test_open_sections"), true));
    t.settle();
}

/// Widgets that stick out of the settings panel, sideways.
fn sticking_out(t: &Tablet) -> Vec<String> {
    let right = t.size.x;
    let left = right - t.ed.inspector_width;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, t.size);
    t.nodes
        .iter()
        .filter(|(_, _, r)| r.center().x > left && r.width() < screen.width() * 0.9)
        .filter(|(_, _, r)| r.max.x > right - 3.0 || r.min.x < left - 1.0 && r.max.x > left + 60.0)
        .map(|(n, role, r)| format!("{n:?} {role:?} {:.0}..{:.0} (panel {left:.0}..{right:.0})", r.min.x, r.max.x))
        .collect()
}

#[test]
fn nothing_in_the_settings_panel_is_wider_than_the_panel() {
    let mut bad = Vec::new();
    for (size, width) in [(TABLET, 330.0), (TABLET, 420.0), (egui::vec2(800.0, 1280.0), 300.0), (TABLET, 280.0)] {
        for kind in [BrushKind::Draw, BrushKind::Paint, BrushKind::Smooth, BrushKind::InsertPrimitive] {
            let mut t = Tablet::new(size);
            t.ed.add_primitive("cube");
            t.ed.brush_kind = kind;
            t.ed.alpha = Some(1);
            t.ed.dyntopo = true;
            t.ed.remesh_shell = true;
            t.ed.show_remesh_density = true;
            t.ed.inspector_width = width;
            t.ed.apply_imported_inspector_width = true;
            open_every_section(&mut t);
            for s in sticking_out(&t) {
                bad.push(format!("{size:?} {width} {kind:?}: {s}"));
            }
        }
    }
    bad.sort();
    bad.dedup();
    assert!(bad.is_empty(), "{} widgets stick out:\n{}", bad.len(), bad.join("\n"));
}

impl Tablet {
    /// The first widget whose name starts with `start` (tips begin with the name).
    pub fn starts(&self, start: &str) -> egui::Rect {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, self.size);
        self.nodes
            .iter()
            .find(|(n, _, r)| n.starts_with(start) && screen.contains(r.center()))
            .unwrap_or_else(|| panic!("nothing starts with {start:?}: {:?}", self.names()))
            .2
    }

    pub fn names(&self) -> Vec<&str> {
        self.nodes.iter().map(|(n, _, _)| n.as_str()).filter(|n| !n.is_empty()).collect()
    }

    /// Where a canvas-local pixel of the editor is on the screen (1 pixel is 1 point here).
    pub fn on_screen(&self, p: Vec2) -> egui::Pos2 {
        self.canvas().min + egui::vec2(p.x, p.y)
    }

    pub fn centre_of_piece(&self) -> glam::Vec3 {
        let b = self.ed.scene.active().mesh.bounds();
        (b.min + b.max) * 0.5
    }

    pub fn masked(&self) -> usize {
        self.ed.scene.active().mesh.mask.iter().filter(|&&m| m > 0.5).count()
    }
}

#[test]
fn the_four_way_arrow_opens_the_transform_pane_in_the_sidebar_and_done_closes_it() {
    let mut t = Tablet::new(TABLET);
    t.tap(t.starts("Transform ·").center());
    assert_eq!(t.ed.gizmo, Some(GizmoMode::Combined));
    // Its settings are inside the settings panel, not over the viewport.
    let panel_left = t.size.x - t.ed.inspector_width;
    for name in ["Move", "Rotate", "Scale", "All", "Done", "Put on ground", "Keep"] {
        let r = t.get(name);
        assert!(r.min.x > panel_left, "{name} is in the panel: {r:?}");
    }
    assert!(sticking_out(&t).is_empty(), "{:?}", sticking_out(&t));
    t.tap_on("Rotate");
    assert_eq!(t.ed.gizmo, Some(GizmoMode::Rotate));
    t.tap_on("Done");
    assert_eq!(t.ed.gizmo, None);
    assert!(t.find("Put on ground").is_none());
    assert!(t.ed.show_inspector, "the panel was open before, so it stays");
}

#[test]
fn the_transform_button_opens_a_closed_settings_panel_and_done_closes_it_again() {
    let mut t = Tablet::new(TABLET);
    t.ed.show_inspector = false;
    t.settle();
    t.tap(t.starts("Transform ·").center());
    assert!(t.ed.show_inspector);
    t.tap_on("Done");
    assert!(!t.ed.show_inspector);
    // On a small screen the panel stays closed and a bar shows instead.
    let mut t = Tablet::new(egui::vec2(620.0, 900.0));
    t.ed.show_inspector = false;
    t.settle();
    t.tap(t.starts("Transform ·").center());
    assert!(!t.ed.show_inspector);
    let bar = t.get("Rotate");
    assert!(t.canvas().contains_rect(bar), "{bar:?} in {:?}", t.canvas());
    t.tap(bar.center());
    assert_eq!(t.ed.gizmo, Some(GizmoMode::Rotate));
    assert!(!t.ed.can_undo(), "a tap on the bar doesn't reach the model");
}

#[test]
fn one_finger_on_each_handle_moves_turns_and_scales_the_piece() {
    let mut t = Tablet::new(TABLET);
    t.tap(t.starts("Transform ·").center());
    let start = t.ed.scene.active().mesh.positions.clone();
    // An arrow moves the piece along it.
    let l = t.ed.gizmo_layout().unwrap();
    let (c, tip) = (t.on_screen(l.center), t.on_screen(l.axes[0].unwrap()));
    t.drag(&[tip, tip + (tip - c) * 0.8]);
    let moved = t.centre_of_piece();
    assert!(moved.x > 0.05 && moved.y.abs() < 1e-3 && moved.z.abs() < 1e-3, "{moved:?}");
    t.ed.undo();
    assert_eq!(t.ed.scene.active().mesh.positions, start);
    // Its cube stretches it; a finger is not exact, so a few points off still counts.
    let l = t.ed.gizmo_layout().unwrap();
    let cube = t.on_screen(l.cubes[1].unwrap()) + egui::vec2(6.0, 3.0);
    let out = (cube - t.on_screen(l.center)).normalized();
    t.drag(&[cube, cube + out * 40.0]);
    let size = t.ed.scene.active().mesh.bounds().extent();
    assert!(size.y > size.x * 1.05, "{size:?}");
    t.ed.undo();
    // A ring turns it.
    t.tap_on("Rotate");
    let l = t.ed.gizmo_layout().unwrap();
    let rim = t.on_screen(l.center) + egui::vec2(l.rings.as_ref().unwrap().view_radius, 0.0);
    t.drag(&[rim, rim + egui::vec2(-10.0, 60.0), rim + egui::vec2(-40.0, 110.0)]);
    assert_ne!(t.ed.scene.active().mesh.positions, start);
    let size = t.ed.scene.active().mesh.bounds().extent();
    assert!((size.x - 2.0).abs() < 0.05, "turned, not stretched: {size:?}");
}

#[test]
fn with_the_handles_on_a_finger_elsewhere_turns_the_view_and_a_tap_picks_the_piece() {
    let mut t = Tablet::new(TABLET);
    t.ed.add_primitive("cube");
    t.ed.set_gizmo_centre(glam::Vec3::new(3.0, 0.0, 0.0));
    t.ed.frame();
    t.settle();
    let cube = t.ed.scene.active_index();
    t.tap(t.starts("Transform ·").center());
    if (t.centre_of_piece().x - 3.0).abs() > 0.1 {
        t.ed.set_gizmo_centre(glam::Vec3::new(3.0, 0.0, 0.0));
        t.ed.frame();
        t.settle();
    }
    // Tap the sphere: the handles go to it.
    let at = t.ed.camera.project(glam::Vec3::new(-0.6, 0.0, 0.0), t.ed.canvas_size()).unwrap();
    t.tap(t.on_screen(at));
    assert_ne!(t.ed.scene.active_index(), cube, "{}", t.ed.status);
    assert!(t.ed.gizmo.is_some());
    // A drag on the model off the handles turns the view, and sculpts nothing.
    let before = (t.ed.camera, t.ed.scene.active().mesh.positions.clone());
    let corner = t.canvas().left_bottom() + egui::vec2(60.0, -120.0);
    t.drag(&[corner, corner + egui::vec2(120.0, 10.0)]);
    assert_ne!(t.ed.camera.eye(), before.0.eye());
    assert_eq!(t.ed.scene.active().mesh.positions, before.1);
}

#[test]
fn every_selection_shape_selects_with_one_finger() {
    use crate::editor::SelectShape;
    for shape in SelectShape::ALL {
        let mut t = Tablet::new(TABLET);
        t.tap(t.starts("Select ·").center());
        assert!(t.ed.select_tool_active(), "{shape:?}");
        t.tap_on(shape.label());
        assert_eq!(t.ed.selection_shape, shape);
        let c = t.on_screen(t.ed.camera.project(glam::Vec3::ZERO, t.ed.canvas_size()).unwrap());
        let eye = t.ed.camera.eye();
        let before = t.ed.scene.active().mesh.positions.clone();
        let at = |x: f32, y: f32| c + egui::vec2(x, y);
        let path = match shape {
            SelectShape::Rectangle | SelectShape::Ellipse => vec![at(-60.0, -60.0), at(60.0, 60.0)],
            SelectShape::Circle => vec![at(0.0, 0.0), at(60.0, 0.0)],
            SelectShape::Lasso => vec![at(-60.0, -60.0), at(60.0, -60.0), at(60.0, 60.0), at(-60.0, 60.0)],
            // Left to right: what is under the line.
            SelectShape::Curve => vec![at(-300.0, 0.0), at(0.0, 20.0), at(300.0, 0.0)],
        };
        t.drag(&path);
        assert_eq!(t.ed.camera.eye(), eye, "{shape:?} turned the view");
        assert_eq!(t.ed.scene.active().mesh.positions, before, "{shape:?} sculpted");
        let n = t.masked();
        let total = before.len();
        assert!(n > 10 && n < total * 3 / 4, "{shape:?}: {n} of {total}; {}", t.ed.status);
        // Only the side you see, unless asked for through the model.
        if shape != SelectShape::Curve {
            t.tap_on("Through the model");
            t.drag(&path);
            assert!(t.masked() > n * 3 / 2, "{shape:?} through: {} from {n}", t.masked());
        }
        assert!(t.ed.can_undo());
    }
}

#[test]
fn a_selection_is_added_to_cleared_and_then_sculpted_alone() {
    let mut t = Tablet::new(TABLET);
    t.tap(t.starts("Select ·").center());
    let c = t.on_screen(t.ed.camera.project(glam::Vec3::ZERO, t.ed.canvas_size()).unwrap());
    let at = |x: f32, y: f32| c + egui::vec2(x, y);
    let both = |t: &mut Tablet| {
        t.drag(&[at(-90.0, -60.0), at(-20.0, 60.0)]);
        t.masked()
    };
    let mirrored = both(&mut t);
    t.tap_on("Both sides (Symmetry is on)");
    let one = both(&mut t);
    assert!(mirrored > one * 3 / 2, "symmetry selects both sides: {mirrored}, {one}");
    t.tap_on("Add");
    t.drag(&[at(20.0, -60.0), at(90.0, 60.0)]);
    let two = t.masked();
    assert!(two > one * 3 / 2, "{one} then {two}");
    t.tap_on("Remove");
    t.drag(&[at(20.0, -60.0), at(90.0, 60.0)]);
    assert_eq!(t.masked(), one);
    // A tap doesn't invert or clear it, and two fingers move the view.
    t.tap(at(0.0, 0.0));
    assert_eq!(t.masked(), one);
    let eye = t.ed.camera.eye();
    t.down(1, at(-50.0, 0.0));
    t.down(2, at(50.0, 0.0));
    t.moved(1, at(-90.0, 0.0));
    t.moved(2, at(90.0, 0.0));
    t.up(2, at(90.0, 0.0));
    t.up(1, at(-90.0, 0.0));
    assert_ne!(t.ed.camera.eye(), eye, "pinch zooms");
    assert_eq!(t.masked(), one, "and selects nothing");
    t.ed.frame();

    // Done: only the selection can change, and the tool is closed.
    t.tap_on("Done");
    assert!(!t.ed.select_tool);
    let total = t.ed.scene.active().mesh.vertex_count();
    assert_eq!(t.masked(), total - one);
    let before = t.ed.scene.active().mesh.positions.clone();
    let c = t.on_screen(t.ed.camera.project(glam::Vec3::ZERO, t.ed.canvas_size()).unwrap());
    t.drag(&[c + egui::vec2(-120.0, 0.0), c + egui::vec2(120.0, 0.0)]);
    let mesh = &t.ed.scene.active().mesh;
    let changed: Vec<usize> = (0..total).filter(|&v| mesh.positions[v].distance(before[v]) > 1e-5).collect();
    assert!(!changed.is_empty(), "the brush works in the selection");
    assert!(changed.iter().all(|&v| mesh.mask[v] < 1.0), "and nowhere else");
    t.ed.undo();
    // Opening the tool again shows the same selection; Clear frees everything.
    t.tap(t.starts("Select ·").center());
    assert_eq!(t.masked(), one);
    t.tap_on("Clear");
    assert_eq!(t.masked(), 0);
}

#[test]
fn a_selection_can_be_moved_split_hidden_and_deleted() {
    let select = || {
        let mut t = Tablet::new(TABLET);
        t.tap(t.starts("Select ·").center());
        let c = t.on_screen(t.ed.camera.project(glam::Vec3::ZERO, t.ed.canvas_size()).unwrap());
        t.drag(&[c + egui::vec2(-80.0, -80.0), c + egui::vec2(80.0, 80.0)]);
        assert!(t.masked() > 10);
        t
    };
    let mut t = select();
    let selected: Vec<usize> =
        t.ed.scene.active().mesh.mask.iter().enumerate().filter(|(_, m)| **m > 0.5).map(|(v, _)| v).collect();
    let before = t.ed.scene.active().mesh.positions.clone();
    t.ed.move_selection();
    t.settle();
    let l = t.ed.gizmo_layout().unwrap();
    let (c, tip) = (t.on_screen(l.center), t.on_screen(l.axes[1].unwrap()));
    t.drag(&[tip, tip + (tip - c) * 0.6]);
    let mesh = &t.ed.scene.active().mesh;
    for (v, was) in before.iter().enumerate() {
        let moved = mesh.positions[v].distance(*was) > 1e-4;
        assert_eq!(moved, selected.contains(&v), "vertex {v}");
    }

    let mut t = select();
    t.ed.split_masked();
    assert_eq!(t.ed.scene.pieces.len(), 2);
    t.settle();

    let mut t = select();
    let triangles = t.ed.scene.active().mesh.triangle_count();
    t.ed.hide_selection();
    let hidden = t.ed.scene.active().mesh.hidden().iter().filter(|h| **h).count();
    assert!(hidden > 0);
    t.ed.undo();
    t.ed.show_only_selection();
    assert_eq!(t.ed.scene.active().mesh.hidden().iter().filter(|h| **h).count(), triangles - hidden);
    t.ed.undo();
    t.ed.delete_selection();
    assert_eq!(t.ed.scene.active().mesh.triangle_count(), triangles - hidden, "{}", t.ed.status);
    t.ed.undo();
    assert_eq!(t.ed.scene.active().mesh.triangle_count(), triangles);
}

#[test]
fn picking_a_shape_on_the_shelf_starts_selecting_and_picking_a_brush_stops() {
    let mut t = Tablet::new(TABLET);
    t.ed.selection_shape = crate::editor::SelectShape::Rectangle;
    t.settle();
    let tile = t.starts("Selection shape").center();
    t.tap(tile);
    t.tap_on("Lasso");
    assert!(t.ed.select_tool_active());
    assert_eq!(t.ed.selection_shape, crate::editor::SelectShape::Lasso);
    t.ed.brush_kind = BrushKind::Smooth;
    t.settle();
    assert!(!t.ed.select_tool);
}

impl Tablet {
    /// What is wrong with the open windows' layout: off the screen, or
    /// something in one wider than the window.
    fn window_faults(&self) -> Vec<String> {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, self.size).expand(1.0);
        let mut out = Vec::new();
        for (i, (name, role, rect)) in self.nodes.iter().enumerate() {
            if name.starts_with("Resize window") {
                continue;
            }
            // The app's own window is the root, without bounds.
            if *role == egui::accesskit::Role::Window && rect.is_positive() && !screen.contains_rect(*rect) {
                out.push(format!("window {name:?} {rect:?} is off the screen"));
            }
            let mut up = self.parents[i];
            while let Some(p) = up {
                let (window, role, around) = &self.nodes[p];
                if *role == egui::accesskit::Role::Window {
                    if around.is_positive()
                        && rect.is_positive()
                        && (rect.min.x < around.min.x - 1.0 || rect.max.x > around.max.x + 1.0)
                    {
                        out.push(format!(
                            "{name:?} {:.0}..{:.0} in {window:?} {:.0}..{:.0}",
                            rect.min.x, rect.max.x, around.min.x, around.max.x
                        ));
                    }
                    break;
                }
                up = self.parents[p];
            }
        }
        out
    }
}

type Open = (&'static str, fn(&mut Editor));

const WINDOWS: &[Open] = &[
    ("file problem", |e| e.file_problem = Some("Couldn't read a-model-with-a-long-name.obj: Permission denied".into())),
    ("install a plugin", |e| {
        let capabilities = oxy_plugin::Capabilities {
            read_mesh: true,
            edit_mesh: true,
            edit_topology: true,
            read_scene: true,
            overlay: true,
            viewport_image: true,
            ..Default::default()
        };
        let info = oxy_plugin::addon::AddonInfo {
            id: "x".into(),
            name: "A plugin with quite a long name".into(),
            version: "1.0".into(),
            description: "It does one thing, and this sentence about it is long enough to need another line.".into(),
            kind: oxy_plugin::addon::AddonKind::Wasm,
            entry: None,
            capabilities,
        };
        e.addon_review = Some(crate::plugins_ui::Review::Ask { path: "x.oxyaddon".into(), info, update: false });
    }),
    ("brush shelf", |e| e.shelf_collapsed = false),
    ("welcome", |e| e.show_welcome = true),
    ("shortcuts", |e| e.show_shortcuts = true),
    ("about", |e| e.show_about = true),
    ("deform", |e| e.show_deform = true),
    ("color filter", |e| e.show_color_filter = true),
    ("surface noise", |e| {
        e.surface_noise_open();
    }),
    ("scale cover", |e| {
        e.scale_cover_open();
    }),
    ("wireframe", |e| e.show_wireframe = true),
    ("lights", |e| e.show_lights = true),
    ("shading", |e| e.show_shading = true),
    ("symmetry", |e| e.show_symmetry = true),
    ("references", |e| e.show_references = true),
    ("keymap", |e| e.show_keymap = true),
    ("focal length", |e| e.show_focal_length = true),
    ("3D print", |e| e.show_print_dialog = true),
    ("diagnostics", |e| e.show_diagnostics = true),
    ("recipe box", |e| e.show_parts_bin = true),
    ("cloth", |e| e.cloth_open()),
    ("drape", |e| e.drape_open()),
    ("physics", |e| e.physics_open()),
    ("measure", crate::measure_ui::open),
    ("guide", |e| e.guide.open = true),
    ("licenses", |e| e.licenses.open = true),
    ("extract", |e| {
        e.fill_mask();
        e.begin_extract();
    }),
    ("screenshot", |e| e.open_screenshot_export()),
    ("saved cameras", |e| e.show_saved_cameras = true),
    ("updates", |e| e.updater.show_window = true),
    ("poly edit", |e| e.start_poly_edit()),
    ("retopology", |e| e.start_retopo()),
    ("primitive", |e| e.open_primitive("torus")),
    ("OxyMorph", |e| e.oxymorph_open()),
    ("command palette", |e| {
        e.palette = Some(crate::palette::Palette::new(crate::palette::PaletteMode::Everything));
    }),
    ("settings: general", |e| e.open_settings(crate::editor::SettingsTab::General)),
    ("settings: interface", |e| e.open_settings(crate::editor::SettingsTab::Interface)),
    ("settings: plugins", |e| e.open_settings(crate::editor::SettingsTab::Plugins)),
    ("settings: pen", |e| e.open_settings(crate::editor::SettingsTab::Pen)),
    ("theme: themes", |e| e.open_theme(crate::editor::ThemeTab::Themes)),
    ("theme: colors", |e| e.open_theme(crate::editor::ThemeTab::Colors)),
    ("theme: layout", |e| e.open_theme(crate::editor::ThemeTab::LayoutScale)),
    ("Claude: start", |e| crate::claude_panel::demo(e, "start")),
    ("Claude: setup", |e| crate::claude_panel::demo(e, "setup")),
    ("Claude: chat", |e| crate::claude_panel::demo(e, "chat")),
    ("Claude: options", |e| crate::claude_panel::demo(e, "options")),
    ("Claude: no credit", |e| crate::claude_panel::demo(e, "error")),
    ("Claude: attached", |e| crate::claude_panel::demo(e, "attached")),
    ("Claude: pairing", |e| crate::claude_panel::demo(e, "pairing")),
    ("Claude: connected", |e| crate::claude_panel::demo(e, "remote")),
];

#[test]
fn every_window_fits_the_screen_and_its_contents_fit_the_window() {
    let mut bad = Vec::new();
    for size in [TABLET, egui::vec2(800.0, 1280.0), egui::vec2(700.0, 420.0)] {
        for (name, open) in WINDOWS {
            let mut t = Tablet::new(size);
            open(&mut t.ed);
            t.settle();
            t.settle();
            bad.extend(t.window_faults().into_iter().map(|f| format!("{:.0}x{:.0} {name}: {f}", size.x, size.y)));
        }
    }
    bad.sort();
    bad.dedup();
    assert!(bad.is_empty(), "{} faults:\n{}", bad.len(), bad.join("\n"));
}

/// Android's file picker, standing in for the real one: the first pick is a photo, the next a model.
struct Picker(std::sync::Mutex<Vec<&'static str>>);
impl crate::dialogs::android::System for Picker {
    fn pick(&self, _many: bool) -> Result<Vec<std::path::PathBuf>, String> {
        Ok(self.0.lock().unwrap().pop().map(|p| vec![p.into()]).unwrap_or_default())
    }
    fn next_opened(&self) -> Result<Vec<std::path::PathBuf>, String> {
        Err("no".into())
    }
    fn clipboard_text(&self) -> Option<String> {
        None
    }
    fn set_clipboard_text(&self, _text: &str) {}
    fn pick_media(&self) -> Result<Vec<crate::dialogs::Media>, String> {
        Ok(Vec::new())
    }
    fn keyboard(&self, _field: Option<&crate::soft_keyboard::Field>) {}
    fn next_typed(&self) -> Result<crate::soft_keyboard::Typed, String> {
        Err("no".into())
    }
    fn send_to_claude_app(&self, _source: &str) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn a_file_anywhere_on_the_tablet_can_be_picked() {
    use crate::dialogs::android::{AsyncFileDialog, set_system};
    set_system(Picker(std::sync::Mutex::new(vec!["/data/Opened/1/head.stl", "/data/Opened/1/photo.jpg"])));
    for size in [TABLET, egui::vec2(700.0, 420.0)] {
        let mut t = Tablet::new(size);
        t.chooser = true;
        let _waiting = AsyncFileDialog::new().set_title("Save as").add_filter("P", &["oxb"]).save_file();
        t.settle();
        assert_eq!(t.window_faults(), Vec::<String>::new());
        let _waiting = AsyncFileDialog::new().set_title("Import").add_filter("3D models", &["obj", "stl"]).pick_file();
        t.settle();
        assert_eq!(t.window_faults(), Vec::<String>::new());
    }
    let mut t = Tablet::new(TABLET);
    t.chooser = true;
    let _waiting = AsyncFileDialog::new().set_title("Import").add_filter("3D models", &["obj", "stl"]).pick_file();
    t.settle();
    let window = t.ctx.memory(|m| m.area_rect(egui::Id::unique("android_file_chooser"))).unwrap();
    let last = t.get("Cancel");
    assert!(window.bottom() - last.bottom() < 24.0, "no empty space under the buttons: {window:?} {last:?}");
    let picked = AsyncFileDialog::new().add_filter("3D models", &["obj", "stl"]).pick_file();
    t.settle();
    let browse = |t: &mut Tablet| {
        t.tap_on("Browse this device…");
        std::thread::sleep(std::time::Duration::from_millis(100));
        t.settle();
    };
    browse(&mut t);
    // A wrong file says so.
    t.starts("photo.jpg can't be opened here. This takes .obj, .stl");
    browse(&mut t);
    let picked = pollster::block_on(picked).expect("a file");
    assert_eq!(picked.path(), std::path::Path::new("/data/Opened/1/head.stl"));
}

#[test]
fn a_tap_that_fits_in_one_frame_works_everywhere() {
    let mut t = Tablet::new(TABLET);
    let at = egui::pos2(62.0, 25.0);
    t.quick_tap(at);
    let plugins = t.get("Plugins").center();
    t.quick_tap(plugins);
    let install = t.get("Manage plugins…").center();
    t.quick_tap(install);
    assert!(t.ed.show_settings, "Manage plugins opened");
    let mut t = Tablet::new(TABLET);
    let select = t.starts("Select ·").center();
    t.quick_tap(select);
    assert!(t.ed.select_tool);
}

/// Claude calls a tool that works the screen: the call goes on over frames.
fn claude(t: &mut Tablet, tool: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
    let mut inbox = crate::agent::Inbox::in_process("Claude: ", std::sync::Arc::new(|| {}));
    let mut remote = inbox.client();
    let name = tool.to_owned();
    let call = std::thread::spawn(move || remote.call_tool(&name, &args));
    let start = std::time::Instant::now();
    while !call.is_finished() {
        t.ed.poll_job();
        inbox.poll_ctx(&mut t.ed, None, Some(&t.ctx.clone()));
        t.frame(vec![]);
        assert!(start.elapsed().as_secs() < 30, "{tool} did not finish");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let result = call.join().unwrap();
    if result.is_error { Err(result.text) } else { Ok(serde_json::from_str(&result.text).unwrap_or_default()) }
}

/// The one control named `name` in `window`, by its listing.
fn control(t: &mut Tablet, window: &str, name: &str) -> serde_json::Value {
    let v = claude(t, "screen_controls", json!({"window": window})).unwrap();
    let all = v["controls"].as_array().unwrap().clone();
    all.iter().find(|c| c["name"] == name).unwrap_or_else(|| panic!("no {name:?} in {window}: {all:#?}")).clone()
}

#[test]
fn claude_works_the_tessera_window() {
    let mut t = Tablet::new(TABLET);
    // From the side panel, as the user gets there.
    claude(&mut t, "use_control", json!({"name": "Topology", "value": true})).unwrap();
    let open = claude(&mut t, "use_control", json!({"name": "Projection Remesh (Tessera)"})).unwrap();
    assert_eq!(open["windows_opened"], json!(["Tessera"]), "{open}");
    let slider = control(&mut t, "Tessera", "Resolution");
    assert_eq!((slider["kind"].as_str(), slider["value"].as_str()), (Some("slider"), Some("x1.00")));
    let set = claude(&mut t, "use_control", json!({"id": slider["id"], "value": 0.5})).unwrap();
    assert_eq!(set["control"]["value"], "x0.50");
    assert_eq!(t.ed.tessera.remesh.resolution, 0.5);
    // A list opens, gives its choices, and one is pressed.
    let open = claude(&mut t, "use_control", json!({"name": "Symmetry", "window": "Tessera"})).unwrap();
    let choices: Vec<_> = open["appeared"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert!(choices.contains(&"Off") && choices.len() > 1, "{open}");
    let other = open["appeared"].as_array().unwrap().iter().find(|c| c["name"] != "Off").unwrap().clone();
    claude(&mut t, "use_control", json!({"id": other["id"]})).unwrap();
    assert_eq!(control(&mut t, "Tessera", "Symmetry")["value"], other["name"]);
    let box_ = json!({"name": "All quads", "window": "Tessera", "value": true});
    assert_eq!(claude(&mut t, "use_control", box_.clone()).unwrap()["control"]["on"], true);
    assert_eq!(claude(&mut t, "use_control", box_).unwrap()["control"]["on"], true, "set, not flipped");

    let before = t.ed.scene.active().mesh.positions.len();
    // The reply waits for the remesh itself.
    claude(&mut t, "use_control", json!({"name": "Projection Remesh", "window": "Tessera"})).unwrap();
    assert!(t.ed.job.is_none());
    assert_ne!(t.ed.scene.active().mesh.positions.len(), before);
    assert!(t.ed.history.undo_labels().last().unwrap().starts_with("Claude: "));
    let closed = claude(&mut t, "use_control", json!({"name": "Close window", "window": "Tessera"})).unwrap();
    assert_eq!(closed["windows_closed"], json!(["Tessera"]));
}

#[test]
fn claude_grows_fur_from_the_side_panel() {
    let mut t = Tablet::new(TABLET);
    claude(&mut t, "use_control", json!({"name": "Materials", "value": true})).unwrap();
    claude(&mut t, "use_control", json!({"name": "Fur", "window": "Main"})).unwrap();
    claude(&mut t, "use_control", json!({"name": "Length", "value": 0.2})).unwrap();
    let grown = claude(&mut t, "use_control", json!({"name": "Grow fur"})).unwrap();
    assert!(t.ed.scene.active().fur.as_ref().is_some_and(|f| !f.roots.is_empty()), "{grown}");
    assert!(t.ed.history.undo_labels().last().unwrap().starts_with("Claude: "));
}

#[test]
fn claude_uses_the_hand_in_the_view() {
    let mut t = Tablet::new(TABLET);
    let [_, _, w, h] = t.ed.canvas_full;
    let mid = [w / 2.0, h / 2.0];
    // A stroke with the brush in hand.
    let steps = t.ed.history.undo_labels().count();
    claude(&mut t, "viewport_gesture", json!({"points": [mid, [mid[0] + 60.0, mid[1]]]})).unwrap();
    assert_eq!(t.ed.history.undo_labels().count(), steps + 1);
    assert!(t.ed.history.undo_labels().last().unwrap().starts_with("Claude: "));
    // The move handle.
    t.ed.toggle_gizmo(GizmoMode::Move);
    t.settle();
    let l = t.ed.gizmo_layout().unwrap();
    let origin = t.canvas().min.to_vec2();
    let (c, tip) = (t.on_screen(l.center) - origin, t.on_screen(l.axes[0].unwrap()) - origin);
    let to = tip + (tip - c) * 0.8;
    claude(&mut t, "viewport_gesture", json!({"points": [[tip.x, tip.y], [to.x, to.y]]})).unwrap();
    let moved = t.centre_of_piece();
    assert!(moved.x > 0.05 && moved.y.abs() < 0.05, "{moved:?}");
    assert!(t.ed.history.undo_labels().last().unwrap().starts_with("Claude: "));
    let outside = claude(&mut t, "viewport_gesture", json!({"points": [[w + 50.0, 10.0]]})).unwrap_err();
    assert!(outside.contains("outside the viewport"), "{outside}");
    // A window in the way is not worked by accident.
    crate::tessera_ui::open(&mut t.ed);
    t.settle();
    let window = t.get("Projection Remesh").center() - t.canvas().min;
    let covered = claude(&mut t, "viewport_gesture", json!({"points": [[window.x, window.y]]})).unwrap_err();
    assert!(covered.contains("covers"), "{covered}");
}

#[test]
fn what_stays_the_users_is_refused() {
    let refuse =
        |t: &mut Tablet, args: serde_json::Value| claude(t, "use_control", args.clone()).expect_err(&args.to_string());
    let mut t = Tablet::new(TABLET);
    crate::claude_panel::demo(&mut t.ed, "options");
    t.settle();
    let v = claude(&mut t, "screen_controls", json!({"window": "Claude"})).unwrap();
    assert_eq!(v["count"], 0, "{v}");
    assert!(refuse(&mut t, json!({"name": "Remove", "window": "Claude"})).contains("not yours"));

    // Installing, running a script, and web pages.
    let mut t = Tablet::new(TABLET);
    (WINDOWS.iter().find(|w| w.0 == "install a plugin").unwrap().1)(&mut t.ed);
    t.settle();
    assert!(refuse(&mut t, json!({"name": "Install"})).contains("not yours"));
    assert!(t.ed.addon_review.is_some());
    let mut t = Tablet::new(TABLET);
    t.ed.open_settings(crate::editor::SettingsTab::Plugins);
    t.settle();
    let v = claude(&mut t, "screen_controls", json!({"window": "Preferences"})).unwrap();
    assert!(v["controls"].as_array().unwrap().iter().all(|c| c["name"] != "Install plugin…"), "{v}");
    claude(&mut t, "use_control", json!({"name": "Appearance", "window": "Preferences"})).unwrap();
    let mut t = Tablet::new(TABLET);
    t.ed.show_about = true;
    t.settle();
    t.commands.clear();
    let v = claude(&mut t, "screen_controls", json!({"window": "About"})).unwrap();
    let link = v["controls"].as_array().unwrap().iter().find(|c| c["kind"] == "link").expect("a link").clone();
    assert!(refuse(&mut t, json!({"id": link["id"]})).contains("web page"));
    assert!(t.commands.iter().all(|c| !matches!(c, egui::OutputCommand::OpenUrl(_))));
}

#[test]
fn every_control_in_every_window_has_a_name_claude_can_use() {
    let mut bad = std::collections::BTreeSet::new();
    for (name, open) in WINDOWS.iter().chain([("tessera", crate::tessera_ui::open as fn(&mut Editor))].iter()) {
        let mut t = Tablet::new(TABLET);
        open(&mut t.ed);
        t.settle();
        claude(&mut t, "screen_controls", json!({})).unwrap();
        bad.extend(t.ed.screen.nameless().into_iter().map(|c| format!("{name}: {c}")));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
