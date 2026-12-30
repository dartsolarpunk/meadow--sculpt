//! Drape garment: the quick way to simulate a piece as cloth (Tessera's XPBD solver, crate
//! `meadow-sim`) falling onto the other pieces.
//!
//! It is a front end to the scene's physics (Physics & animation), so there is one set of
//! settings, not two. Every visible object is listed, the picked ones first, each as Cloth,
//! Solid (cloth lands on it: what everything is unless told otherwise) or Ignore. The window edits
//! one cloth's role (fabric, stiffness, friction, pins, thickness) and the scene's frame range,
//! quality, gravity, wind and floor, and opens the pin brush (`pin_paint`) on the object that
//! holds the cloth. Simulate writes those settings (one undo step, if they changed) and bakes the
//! range into the timeline cache as a background job (`Editor::physics_bake`): the viewport
//! follows the bake, then shows the last frame, and the play bar plays and scrubs it. Apply keeps
//! the frame on screen (the last one if the playhead is at the start) as the cloths' shape, as one
//! undo step. Changing anything afterwards, here or in Physics & animation, marks the bake out of
//! date and shows Rebake. Baking and playback never make undo steps. A dense garment bakes through
//! a decimated proxy (`physics_anim::PROXY_ABOVE`), and one with only a few points on a finer mesh.

use crate::editor::{Drag, Editor};
use crate::panel_kit::cells;
use crate::physics_anim::{PROXY_ABOVE, can_be};
use crate::physics_ui::{axis_combo, bake_button, cloth_role_ui};
use crate::pin_paint::{PinBrush, heat};
use crate::widgets::{SwitchExt as _, choice_button};
use glam::Vec3;
use oxy_doc::Piece;
use oxy_doc::physics::{ClothRole, FRAME_RATES, Physics, Role};
use oxy_mesh::Mesh;
use std::collections::BTreeSet;
use std::time::Duration;

/// The open Drape garment window: which piece is the garment, in which document.
pub(crate) struct Session {
    document: u64,
    pub piece: u64,
    /// The garment counts as cloth though the scene doesn't say so yet: the window opened on a
    /// scene without any cloth, and no role was chosen in it since.
    assumed: bool,
}

/// Whether a piece with `role` is a body cloth collides with.
fn is_body(role: Role) -> bool {
    matches!(role, Role::Collider | Role::Hair(_))
}

impl Editor {
    pub(crate) fn drape_open(&mut self) {
        self.pointer_up();
        self.drape = None;
        if self.job_blocks_active() || self.dyntopo || !matches!(self.drag, Drag::None) {
            self.status = "Finish the current operation and turn off Dynamic detail before draping.".into();
            return;
        }
        if self.scene.pieces.is_empty() {
            self.status = "Select the garment piece to drape.".into();
            return;
        }
        // Which cloth to show: a picked one, or any the scene has, or else the active object
        // becomes cloth.
        let physics = self.physics();
        let picked = self.selected_piece_ids();
        let able =
            |id: &u64| self.scene.get(*id).is_some_and(|p| p.visible && can_be(p, Role::Cloth(ClothRole::default())));
        let cloth = |id: &u64| able(id) && matches!(physics.role_of(*id), Role::Cloth(_));
        let existing =
            picked.iter().copied().find(cloth).or_else(|| self.scene.pieces.iter().map(|p| p.id).find(cloth));
        let Some(piece) = existing.or_else(|| picked.iter().copied().find(able)) else {
            self.status = "Drape needs a visible, editable mesh without subdivision levels.".into();
            return;
        };
        let session = Session { document: self.id, piece, assumed: existing.is_none() };
        let name = self.scene.get(piece).map(|p| p.name.clone()).unwrap_or_default();
        self.cloth_cancel();
        self.drape = Some(session);
        // The drape plays on the timeline.
        self.timeline.show_bar = true;
        self.timeline.collapsed = false;
        let p = self.physics();
        if self.timeline.frame < p.start || self.timeline.frame > p.end {
            self.timeline.frame = p.start;
        }
        self.status =
            format!("{name} is the cloth and everything else is solid. Change that in the list, then Simulate.");
    }

    /// The settings a drape of the garment uses: the scene's physics (with the wind off for a
    /// scene that has none yet), with the garment as cloth.
    pub(crate) fn drape_physics(&self) -> Option<Physics<u64>> {
        let session = self.drape.as_ref()?;
        let mut p = self.scene.physics.clone().unwrap_or_else(|| Physics { wind: false, ..Default::default() });
        if session.assumed && !matches!(p.role_of(session.piece), Role::Cloth(_)) {
            p.set_role(session.piece, Role::Cloth(ClothRole::default()));
        }
        Some(p)
    }

    /// Make `id` cloth, solid or ignored, from the open window.
    pub(crate) fn drape_set_role(&mut self, id: u64, role: Role) {
        let Some(mut p) = self.drape_physics() else { return };
        // Cloth pinned to an object that turns into cloth, or is ignored, is let go.
        if !is_body(role) {
            p.pin_to.retain(|(_, body)| *body != id);
        }
        p.set_role(id, role);
        let other =
            self.scene.pieces.iter().find(|q| q.visible && matches!(p.role_of(q.id), Role::Cloth(_))).map(|q| q.id);
        if let Some(session) = &mut self.drape {
            session.assumed = false;
            if matches!(role, Role::Cloth(_)) {
                session.piece = id;
            } else if id == session.piece
                && let Some(other) = other
            {
                session.piece = other;
            }
        }
        self.physics_set(p, false);
    }

    fn drape_matches(&self) -> bool {
        self.drape.as_ref().is_some_and(|s| {
            s.document == self.id
                && self.scene.get(s.piece).is_some_and(|p| p.visible && can_be(p, Role::Cloth(ClothRole::default())))
        })
    }

    /// Write the drape's settings into the scene (one undo step if they changed) and bake the
    /// frame range onto the timeline.
    pub(crate) fn drape_run(&mut self) {
        if !self.drape_matches() || self.physics_baking().is_some() {
            return;
        }
        self.pin_paint_close();
        let Some(next) = self.drape_physics() else { return };
        if self.scene.physics.as_ref() != Some(&next) {
            self.physics_set(next, false);
        }
        self.physics_bake_and_show_end();
    }

    /// Keep the frame on screen (the last baked one if the playhead is at the start) as the
    /// garment's shape, as one undo step. The window stays open for another go.
    pub(crate) fn drape_apply(&mut self) {
        let Some(session) = &self.drape else { return };
        let piece = session.piece;
        if !self.anim_baked(piece) {
            self.status = if self.physics_stale_reason().is_some() {
                "The bake is out of date: Rebake, then Apply.".into()
            } else {
                "Simulate first, then Apply a frame.".into()
            };
            return;
        }
        let Some((start, end)) = self.live_cache().map(|c| (c.start, c.end)) else { return };
        if self.timeline.frame <= start || self.timeline.frame > end {
            self.anim_set_frame(end);
        }
        self.anim_pause();
        self.physics_apply_frame();
    }

    /// Close the window. A bake in progress carries on (Stop is on the play bar), and the baked
    /// frames stay on the timeline.
    pub(crate) fn drape_cancel(&mut self) {
        self.pin_paint_close();
        if self.drape.take().is_some() {
            self.status = "Drape garment closed; its frames stay on the timeline.".into();
        }
    }

    /// Close the window if its garment is gone. Returns whether a bake is going.
    pub(crate) fn drape_poll(&mut self) -> bool {
        if self.drape.is_none() {
            return false;
        }
        let baking = self.physics_baking().is_some();
        if !baking && !self.drape_matches() {
            self.drape = None;
            self.status = "Drape closed because the garment changed.".into();
        }
        baking
    }

    /// The lowest point of the cloth and everything solid along `up`, for a floor under everything.
    fn drape_lowest(&self, p: &Physics<u64>, up: Vec3) -> Option<f32> {
        let garment = self.drape.as_ref()?.piece;
        self.scene
            .pieces
            .iter()
            .filter(|piece| piece.id == garment || (piece.visible && p.role_of(piece.id) != Role::None))
            .flat_map(|piece| piece.mesh.positions.iter())
            .map(|v| v.dot(up))
            .reduce(f32::min)
    }

    /// Screenshot scene (`--demo` with `MEADOW_DEMO_DRAPE=window|result|stale`): a cloth sheet
    /// above a sphere with the Drape window open; with `result` it is simulated onto the
    /// timeline, and with `stale` a setting was then changed, so Rebake shows.
    /// `objects|objects-done|select|ring|pins|skirt|jeans` show several objects under a sheet, the
    /// same draped, whole objects being picked, the transform handles, a belt being painted on a
    /// dress form, the skirt it holds, and jeans held by a belt on a body.
    pub(crate) fn demo_drape(&mut self, mode: &str) {
        if matches!(mode, "objects" | "objects-done" | "select" | "ring" | "pins" | "skirt" | "jeans") {
            return self.demo_drape_objects(mode);
        }
        let mut scene = oxy_doc::Scene::new(Piece::new("Body", oxy_mesh::primitives::icosphere(4, 0.6)));
        let mut sheet = oxy_mesh::primitives::plane(60, 2.0);
        let lifted: Vec<Vec3> = sheet.positions.iter().map(|p| *p + Vec3::Y * 0.8).collect();
        sheet.replace_positions(lifted);
        scene.pieces.push(Piece::new("Sheet", sheet));
        self.replace_document(scene, None);
        self.scene.set_active(1);
        self.frame();
        self.drape_open();
        if mode == "result" || mode == "stale" {
            if let Some(mut p) = self.drape_physics() {
                p.end = 90;
                self.physics_set(p, false);
            }
            self.drape_run();
            let deadline = std::time::Instant::now() + Duration::from_secs(600);
            while self.job.is_some() && std::time::Instant::now() < deadline {
                self.poll_job();
                std::thread::sleep(Duration::from_millis(20));
            }
            if mode == "stale"
                && let Some(mut p) = self.drape_physics()
                && let Some(session) = &self.drape
                && let Role::Cloth(mut c) = p.role_of(session.piece)
            {
                c.friction = Some(0.6);
                p.set_role(session.piece, Role::Cloth(c));
                self.physics_set(p, false);
                self.anim_poll(std::time::Instant::now());
            }
        }
    }
}

impl Editor {
    fn demo_drape_objects(&mut self, mode: &str) {
        let at = |mesh: Mesh, scale: f32, by: Vec3| {
            let mut mesh = mesh;
            let moved: Vec<Vec3> = mesh.positions.iter().map(|p| *p * scale + by).collect();
            mesh.replace_positions(moved);
            mesh
        };
        let body = matches!(mode, "pins" | "skirt" | "jeans");
        let mut ids = Vec::new();
        if matches!(mode, "pins" | "skirt") {
            // Height, half width and half depth.
            let form = [
                (0.72, 0.0, 0.0),
                (0.72, 0.20, 0.15),
                (0.80, 0.215, 0.165),
                (0.92, 0.225, 0.18),
                (1.02, 0.20, 0.155),
                (1.12, 0.165, 0.125),
                (1.18, 0.155, 0.115),
                (1.26, 0.17, 0.125),
                (1.38, 0.20, 0.15),
                (1.48, 0.205, 0.145),
                (1.55, 0.17, 0.11),
                (1.59, 0.08, 0.07),
                (1.66, 0.06, 0.06),
                (1.68, 0.04, 0.04),
                (1.68, 0.0, 0.0),
            ];
            let form = Piece::new("Dress form", lathe(&form, 96, 6));
            let skirt: Vec<(f32, f32, f32)> = (0..=40)
                .map(|i| i as f32 / 40.0)
                .map(|t| (1.19 - t * 0.62, 0.165 + 0.33 * t.powf(0.75), 0.125 + 0.35 * t.powf(0.75)))
                .collect();
            let mut skirt = lathe(&skirt, 140, 1).to_data();
            skirt.color = vec![Vec3::new(0.24, 0.36, 0.58); skirt.positions.len()];
            let skirt = Piece::new("Skirt", Mesh::from_data(skirt));
            let belt = |p: &Vec3| ((1.0 - (p.y - 1.17).abs() / 0.09) * 1.8).clamp(0.0, 1.0);
            let weights: Vec<f32> = form.mesh.positions.iter().map(belt).collect();
            ids = vec![skirt.id, form.id];
            let mut scene = oxy_doc::Scene::new(form);
            scene.pieces.push(skirt);
            self.replace_document(scene, None);
            self.pin_set(ids[1], "Paint pins", &weights);
            self.pin_link(ids[0], Some(ids[1]));
        } else if body {
            let human = Self::primitive("human_male").1;
            self.replace_document(oxy_doc::Scene::new(Piece::new("Body", human)), None);
            let piece = self.scene.active();
            let b = piece.mesh.bounds();
            let (low, h) = (b.min.y, b.max.y - b.min.y);
            // Jeans: the body's own surface from the ankles to the waist, a little out from it.
            let mut d = piece.mesh.to_data();
            let normals = piece.mesh.normals.clone();
            let keep: Vec<bool> = d
                .triangles
                .iter()
                .map(|t| {
                    let c = t.iter().map(|&i| d.positions[i as usize]).sum::<Vec3>() / 3.0;
                    let y = (c.y - low) / h;
                    (0.07..0.625).contains(&y) && c.x.abs() < h * 0.125
                })
                .collect();
            for (p, n) in d.positions.iter_mut().zip(&normals) {
                let y = (p.y - low) / h;
                *p += *n * h * (0.007 + 0.012 * (0.5 - y).max(0.0));
            }
            d.color = vec![Vec3::new(0.24, 0.36, 0.58); d.positions.len()];
            d.retain_triangles(&keep);
            let jeans = Piece::new("Jeans", oxy_mesh::topo::subdivide(&Mesh::from_data(d), 0));
            let body = piece.id;
            let belt = |p: &Vec3| ((1.0 - ((p.y - low) / h - 0.612).abs() / 0.03) * 2.2).clamp(0.0, 1.0);
            let arms = h * 0.125;
            let weights: Vec<f32> =
                piece.mesh.positions.iter().map(|p| if p.x.abs() < arms { belt(p) } else { 0.0 }).collect();
            self.scene.pieces.push(jeans);
            let jeans = self.scene.pieces.last().expect("just added").id;
            self.pin_set(body, "Paint pins", &weights);
            self.pin_link(jeans, Some(body));
            ids = vec![jeans, body];
        } else {
            let mut scene = oxy_doc::Scene::new(Piece::new(
                "Ball",
                at(oxy_mesh::primitives::icosphere(5, 0.42), 1.0, Vec3::new(-0.75, 0.42, 0.1)),
            ));
            let cube = at(oxy_mesh::primitives::cube(12, 0.7), 1.0, Vec3::new(0.15, 0.35, -0.25));
            scene.pieces.push(Piece::new("Cube", cube));
            let ring = at(oxy_mesh::primitives::torus(64, 24, 0.3, 0.12), 1.0, Vec3::new(0.85, 0.42, 0.25));
            scene.pieces.push(Piece::new("Ring", ring));
            if mode.starts_with("objects") {
                let sheet = at(oxy_mesh::primitives::plane(90, 2.8), 1.0, Vec3::Y * 1.0);
                scene.pieces.push(Piece::new("Sheet", sheet));
            }
            self.replace_document(scene, None);
        }
        let shown = if body { 0 } else { self.scene.pieces.len() - 1 };
        self.scene.set_active(shown);
        self.frame();
        match mode {
            "select" => {
                let ids: Vec<u64> = self.scene.pieces.iter().map(|p| p.id).collect();
                self.add_group_with_pieces(&ids[..2]);
                self.open_select_tool();
                self.set_select_objects(true);
                self.pick_objects(&ids[..2], crate::select_tool::SelectCombine::New);
            }
            "ring" => self.toggle_gizmo(crate::pose::GizmoMode::Combined),
            "pins" => {
                self.scene.set_active(1);
                self.drape_open();
                self.pin_paint_open(ids[1], Some(ids[0]));
            }
            "objects" => self.drape_open(),
            _ => {
                if body {
                    self.scene.set_active(1);
                }
                self.drape_open();
                if let Some(mut p) = self.drape_physics() {
                    p.end = 60;
                    self.physics_set(p, false);
                }
                self.drape_run();
                while self.job.is_some() {
                    self.poll_job();
                    std::thread::sleep(Duration::from_millis(20));
                }
                eprintln!("{}", self.status);
            }
        }
    }
}

/// A shape turned around the Y axis from `rings` (height, half width, half depth), `around`
/// points round and each step cut into `cuts`. An end without a width closes it. For the
/// screenshot scenes.
fn lathe(rings: &[(f32, f32, f32)], around: u32, cuts: u32) -> Mesh {
    let mut d = oxy_mesh::MeshData::default();
    let mut rows = 0;
    for (k, pair) in rings.windows(2).enumerate() {
        let last = k + 2 == rings.len();
        for c in 0..cuts + u32::from(last) {
            let t = c as f32 / cuts as f32;
            let [y, w, z] = [(pair[0].0, pair[1].0), (pair[0].1, pair[1].1), (pair[0].2, pair[1].2)]
                .map(|(a, b)| a + (b - a) * t)
                .map(|v| v.max(0.0));
            // A closed end is a tiny ring, so every point has its own place.
            let (w, z) = (w.max(2e-3), z.max(2e-3));
            for i in 0..around {
                let (s, co) = (i as f32 / around as f32 * std::f32::consts::TAU).sin_cos();
                d.positions.push(Vec3::new(w * s, y, z * co));
            }
            rows += 1;
        }
    }
    for r in 0..rows - 1 {
        for i in 0..around {
            let (a, b) = (r * around + i, r * around + (i + 1) % around);
            let (up_a, up_b) = (a + around, b + around);
            d.triangles.extend([[a, b, up_b], [a, up_b, up_a]]);
        }
    }
    Mesh::from_data(d)
}

/// One object in the window's list.
struct Row {
    id: u64,
    name: String,
    role: Role,
    picked: bool,
    /// It can be cloth: a plain mesh without subdivision levels.
    able: bool,
}

/// The Cloth / Solid / Ignore buttons of a row. RETURNS: the role chosen, if one was.
fn role_buttons(ui: &mut egui::Ui, row: &Row) -> Option<Role> {
    let mut out = None;
    let mut choice = |ui: &mut egui::Ui, on: bool, enabled: bool, label: &str, tip: &str, role: Role| {
        let r =
            ui.add_enabled_ui(enabled, |ui| choice_button(ui, on, label.into(), |b| b.frame_when_inactive(true))).inner;
        let r = if enabled {
            r.on_hover_text(tip)
        } else {
            r.on_disabled_hover_text("Cloth needs a plain mesh without subdivision levels")
        };
        if r.clicked() && !on {
            out = Some(role);
        }
    };
    let cloth = matches!(row.role, Role::Cloth(_));
    choice(ui, cloth, row.able, "Cloth", "It falls, folds and drapes", Role::Cloth(ClothRole::default()));
    if matches!(row.role, Role::Hair(_)) {
        ui.weak("Solid, with fur that moves");
        return out;
    }
    choice(ui, row.role == Role::Collider, true, "Solid", "Cloth lands on it and never passes through", Role::Collider);
    choice(ui, row.role == Role::None, true, "Ignore", "Cloth passes through it as if it weren't there", Role::None);
    out
}

/// The strip that says what the pin colours mean.
fn heat_legend(ui: &mut egui::Ui) {
    let width = ui.available_width().min(320.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 14.0), egui::Sense::hover());
    let own = ui.visuals().widgets.inactive.bg_fill;
    let own = Vec3::new(f32::from(own.r()), f32::from(own.g()), f32::from(own.b())) / 255.0;
    const STEPS: usize = 64;
    for k in 0..STEPS {
        let (a, b) = (k as f32 / STEPS as f32, (k + 1) as f32 / STEPS as f32);
        let c = heat(1.0 - a, own) * 255.0;
        let part = egui::Rect::from_min_max(
            egui::pos2(rect.min.x + rect.width() * a, rect.min.y),
            egui::pos2(rect.min.x + rect.width() * b + 0.5, rect.max.y),
        );
        ui.painter().rect_filled(part, 0.0, egui::Color32::from_rgb(c.x as u8, c.y as u8, c.z as u8));
    }
    ui.horizontal(|ui| {
        ui.set_max_width(width);
        ui.weak("Pinned");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.weak("Free"));
    });
}

/// The window while pins are painted: just the brush, so the model stays in view.
fn paint_panel(ui: &mut egui::Ui, ed: &mut Editor, piece: u64) {
    // The rows fill what they are given, so without a width the window would grow with them.
    ui.set_width(300.0);
    let name = ed.scene.get(piece).map(|p| p.name.clone()).unwrap_or_default();
    ui.label(format!("Painting pins on {name}"));
    heat_legend(ui);
    let Some(paint) = ed.pin_paint.as_mut() else { return };
    cells(ui, 3, |c| {
        for brush in PinBrush::ALL {
            if c.choice(paint.brush == brush, brush.label(), brush.tip()) {
                paint.brush = brush;
            }
        }
    });
    crate::panel_kit::row(ui, "Size", |ui| {
        ui.add(crate::widgets::Bar(egui::Slider::new(&mut paint.radius, 6.0..=160.0).logarithmic(true)))
    });
    crate::panel_kit::row(ui, "Strength", |ui| {
        ui.add(crate::widgets::Bar(
            egui::Slider::new(&mut paint.strength, 0.05..=1.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
        ))
        .on_hover_text("How firmly the middle of a stroke holds: 100% is red, fully pinned");
    });
    let (mut clear, mut all, mut done) = (false, false, false);
    cells(ui, 3, |c| {
        clear = c.button(true, "Clear", "Take every pin off this object");
        all = c.button(true, "All", "Pin everywhere on this object");
        done = c.button(true, "Done", "Back to the cloth settings; the pins stay");
    });
    if clear || all {
        if all {
            ed.pin_refine(piece);
        }
        let n = ed.scene.get(piece).map_or(0, |p| p.mesh.vertex_count());
        let label = if all { "Pin everywhere" } else { "Clear pins" };
        ed.pin_set(piece, label, &vec![if all { 1.0 } else { 0.0 }; n]);
    }
    ui.weak("One finger paints, two move the view. Cloth is hidden while you paint.");
    if done {
        ed.pin_paint_close();
    }
}

/// The Drape garment window.
pub(crate) fn window(ctx: &egui::Context, ed: &mut Editor) {
    let baking = ed.drape_poll();
    if baking {
        ctx.request_repaint_after(Duration::from_millis(50));
    }
    let Some(session) = ed.drape.as_ref() else {
        // The brush belongs to this window.
        if ed.pin_paint.is_some() {
            ed.pin_paint_close();
        }
        return;
    };
    let garment = session.piece;
    let Some(view) = ed.drape_physics() else { return };
    let mut p = view.clone();
    let before = view.role_of(garment);
    let mut role = match before {
        Role::Cloth(c) => Some(c),
        _ => None,
    };
    let piece = ed.scene.get(garment);
    let name = piece.map_or_else(|| "?".to_owned(), |p| p.name.clone());
    let vertices = piece.map_or(0, |p| p.mesh.vertex_count());
    let groups: Vec<u32> = piece
        .map(|p| p.mesh.groups().iter().copied().collect::<BTreeSet<_>>().into_iter().take(64).collect())
        .unwrap_or_default();
    let picked = ed.selected_piece_ids();
    let mut rows: Vec<Row> = ed
        .scene
        .pieces
        .iter()
        .filter(|piece| piece.visible && piece.mesh.triangle_count() > 0)
        .map(|piece| Row {
            id: piece.id,
            name: piece.name.clone(),
            role: view.role_of(piece.id),
            picked: picked.contains(&piece.id),
            able: can_be(piece, Role::Cloth(ClothRole::default())),
        })
        .collect();
    rows.sort_by_key(|r| !r.picked);
    let several = rows.iter().filter(|r| r.picked).count() > 1;
    let cloths: Vec<(u64, String)> =
        rows.iter().filter(|r| matches!(r.role, Role::Cloth(_))).map(|r| (r.id, r.name.clone())).collect();
    let solids: Vec<(u64, String)> = rows.iter().filter(|r| is_body(r.role)).map(|r| (r.id, r.name.clone())).collect();
    let target = view.pin_target(garment).filter(|t| solids.iter().any(|(id, _)| id == t));
    let mut pin_to = target;
    let painted = target
        .and_then(|t| Some((t, ed.scene.get(t)?.mesh.vertex_count())))
        .and_then(|(t, n)| view.paint_of(t).filter(|w| w.len() == n))
        .map_or(0, |w| w.iter().filter(|w| **w > 0).count() * 100 / w.len().max(1));
    let any_paint = target.is_some_and(|t| view.paint_of(t).is_some());
    let progress = ed.physics_baking();
    let baked = cloths.iter().any(|(id, _)| ed.anim_baked(*id));
    let stale = ed.physics_stale_reason();
    let frame = ed.timeline.frame;
    let dragging = ctx.input(|i| i.pointer.any_down());
    let (mut open, mut run, mut apply, mut close, mut stop, mut settings) = (true, false, false, false, false, false);
    let mut floor_on = false;
    let mut chosen: Option<(u64, Role)> = None;
    let mut show_cloth = garment;
    let (mut paint, mut clear_paint) = (None, false);
    let painting = ed.pin_painting();
    let height = if painting.is_some() { 300.0 } else { crate::ui::tool_window_max_height(ctx, ed) };
    // A smaller window of its own while painting, so the full one keeps its size.
    let id = if painting.is_some() { "drape_paint" } else { "drape_window" };
    egui::Window::new("Drape garment")
        .id(egui::Id::unique(id))
        .open(&mut open)
        .default_pos(crate::ui::tool_window_pos(ctx, ed))
        .max_height(crate::ui::tool_window_max_height(ctx, ed))
        .default_height(height)
        .default_width(340.0)
        .min_width(290.0)
        .resizable(painting.is_none())
        .show(ctx, |ui| {
            if let Some(piece) = painting {
                paint_panel(ui, ed, piece);
                return;
            }
            // Progress, the Rebake prompt and the actions stay in view at the bottom; the
            // settings above them scroll when the window is short.
            egui::Panel::bottom("drape_actions").frame(egui::Frame::NONE).resizable(false).show(ui, |ui| {
                ui.add_space(4.0);
                if let Some(progress) = progress {
                    let fraction = progress.frame as f32 / progress.total.max(1) as f32;
                    ui.add(
                        egui::ProgressBar::new(fraction)
                            .text(format!("Baking frame {} / {}", progress.frame, progress.total)),
                    );
                    ui.horizontal(|ui| {
                        stop = ui.button("Stop").on_hover_text("Stop and keep the frames baked so far").clicked();
                        ui.spinner();
                    });
                    return;
                }
                if cloths.is_empty() {
                    ui.weak("Nothing is cloth yet: tap Cloth beside an object above.");
                } else if baked && stale.is_none() {
                    ui.weak("Baked on the timeline: play or scrub it, then Apply a frame. Change anything and Rebake.");
                } else if stale.is_some() {
                    ui.weak("Settings changed since the bake: Rebake to see them.");
                }
                ui.horizontal_wrapped(|ui| {
                    ui.add_enabled_ui(!cloths.is_empty(), |ui| {
                        if baked || stale.is_some() {
                            run = bake_button(ui, ed, 24.0);
                        } else {
                            run = ui
                                .add(egui::Button::new(egui::RichText::new("Simulate").strong()))
                                .on_hover_text("Bake the cloth's fall over the frame range onto the timeline")
                                .clicked();
                        }
                    });
                    let shown = ed.live_cache().map_or(frame, |c| if frame > c.start { frame } else { c.end });
                    apply = ui
                        .add_enabled(baked && stale.is_none(), egui::Button::new(format!("Apply frame {shown}")))
                        .on_hover_text("Keep this frame as the cloth's shape (one undo step)")
                        .clicked();
                    close = ui.button("Close").clicked();
                });
            });
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                ui.add_enabled_ui(progress.is_none(), |ui| {
                    egui::CollapsingHeader::new("Objects").default_open(true).show(ui, |ui| {
                        for (k, row) in rows.iter().enumerate() {
                            if several && k == 0 {
                                ui.weak("Picked");
                            }
                            if several && !row.picked && k > 0 && rows[k - 1].picked {
                                ui.weak("The rest of the scene");
                            }
                            ui.push_id(row.id, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let is_cloth = matches!(row.role, Role::Cloth(_));
                                    let on = is_cloth && row.id == garment;
                                    let text = egui::RichText::new(&row.name);
                                    // Names share a column, so the buttons line up.
                                    let size = egui::vec2(
                                        (ui.available_width() - 190.0).clamp(70.0, 160.0),
                                        ui.spacing().interact_size.y,
                                    );
                                    let r = ui
                                        .allocate_ui_with_layout(
                                            size,
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.set_min_width(size.x);
                                                ui.add(
                                                    egui::Label::new(if on { text.strong() } else { text })
                                                        .truncate()
                                                        .sense(egui::Sense::click()),
                                                )
                                            },
                                        )
                                        .inner;
                                    if r.clicked() && is_cloth {
                                        show_cloth = row.id;
                                    }
                                    if let Some(role) = role_buttons(ui, row) {
                                        chosen = Some((row.id, role));
                                    }
                                });
                            });
                        }
                        if rows.len() == 1 {
                            ui.weak("Add another object for the cloth to land on, or turn the floor on below.");
                        }
                    });
                    if let Some(role) = &mut role {
                        if cloths.len() > 1 {
                            ui.horizontal(|ui| {
                                ui.label("Settings for");
                                egui::ComboBox::from_id_salt("drape_cloth").selected_text(&name).show_ui(ui, |ui| {
                                    for (id, name) in &cloths {
                                        ui.push_id(id, |ui| ui.selectable_value(&mut show_cloth, *id, name));
                                    }
                                });
                            });
                        }
                        if vertices > PROXY_ABOVE {
                            ui.weak("Dense cloth: simulated on a lighter proxy, then carried back to every point.");
                        }
                        egui::CollapsingHeader::new("Pins: where the cloth is held").default_open(true).show(
                            ui,
                            |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("Pin to");
                                    let text = target
                                        .and_then(|t| solids.iter().find(|(id, _)| *id == t))
                                        .map_or("Nothing", |(_, n)| n.as_str());
                                    egui::ComboBox::from_id_salt("drape_pin_to").selected_text(text).show_ui(
                                        ui,
                                        |ui| {
                                            ui.selectable_value(&mut pin_to, None, "Nothing");
                                            for (id, name) in &solids {
                                                ui.push_id(id, |ui| ui.selectable_value(&mut pin_to, Some(*id), name));
                                            }
                                        },
                                    );
                                    if ui
                                        .add_enabled(!solids.is_empty(), egui::Button::new("Paint pins…"))
                                        .on_hover_text(
                                            "Paint on the object where it holds the cloth: red is fully pinned",
                                        )
                                        .clicked()
                                    {
                                        paint = pin_to.or_else(|| solids.first().map(|(id, _)| *id));
                                    }
                                });
                                if target.is_some() {
                                    heat_legend(ui);
                                    ui.horizontal(|ui| {
                                        ui.weak(match painted {
                                            0 if !any_paint => "Nothing painted yet.".into(),
                                            n => format!("{}% of it is painted.", n.max(1)),
                                        });
                                        clear_paint = any_paint && ui.small_button("Clear").clicked();
                                    });
                                } else {
                                    ui.weak(
                                        "Pick an object and paint where it holds the cloth, like a belt round a waist.",
                                    );
                                }
                            },
                        );
                        egui::CollapsingHeader::new("Cloth").default_open(true).show(ui, |ui| {
                            cloth_role_ui(ui, role, &groups);
                        });
                    }
                    egui::CollapsingHeader::new("Scene").default_open(true).show(ui, |ui| {
                        ui.weak("Shared with Physics & animation, which has gusts, air drag and more.");
                        egui::Grid::new("drape_scene").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                            ui.label("Frames");
                            ui.horizontal(|ui| {
                                let end = p.end;
                                ui.add(egui::DragValue::new(&mut p.start).range(0..=end).speed(0.25));
                                ui.label("to");
                                ui.add(
                                    egui::DragValue::new(&mut p.end)
                                        .range(p.start..=p.start + oxy_doc::physics::MAX_FRAMES - 1)
                                        .speed(0.25),
                                );
                            });
                            ui.end_row();
                            ui.label("Frame rate");
                            ui.horizontal(|ui| {
                                for fps in FRAME_RATES {
                                    ui.selectable_value(&mut p.fps, fps, format!("{fps}"));
                                }
                            });
                            ui.end_row();
                            ui.label("Quality");
                            ui.horizontal(|ui| {
                                for (i, label) in ["Fast", "Balanced", "High"].into_iter().enumerate() {
                                    ui.selectable_value(&mut p.quality, i as u8, label);
                                }
                            });
                            ui.end_row();
                            ui.switch(&mut p.gravity, "Gravity");
                            ui.add_enabled_ui(p.gravity, |ui| axis_combo(ui, "drape_gravity", &mut p.gravity_dir));
                            ui.end_row();
                            ui.switch(&mut p.wind, "Wind");
                            ui.horizontal(|ui| {
                                ui.add_enabled_ui(p.wind, |ui| {
                                    axis_combo(ui, "drape_wind", &mut p.wind_dir);
                                    ui.add(
                                        egui::DragValue::new(&mut p.wind_speed)
                                            .range(0.0..=30.0)
                                            .speed(0.1)
                                            .suffix(" m/s"),
                                    );
                                });
                            });
                            ui.end_row();
                            let was = p.floor;
                            ui.switch(&mut p.floor, "Floor");
                            ui.horizontal(|ui| {
                                ui.add_enabled(
                                    p.floor,
                                    egui::DragValue::new(&mut p.floor_height).speed(0.01).prefix("height "),
                                );
                                if ui
                                    .add_enabled(p.floor, egui::Button::new("Under all").small())
                                    .on_hover_text("Put the floor under the garment and its bodies")
                                    .clicked()
                                {
                                    floor_on = true;
                                }
                            });
                            floor_on |= p.floor && !was;
                            ui.end_row();
                        });
                    });
                    settings = ui
                        .button("Physics & animation…")
                        .on_hover_text("All the scene's physics settings and every piece's role")
                        .clicked();
                });
            });
        });
    if let Some(role) = role
        && before != Role::Cloth(role)
    {
        p.set_role(garment, Role::Cloth(role));
    }
    if pin_to != target {
        p.set_pin_target(garment, pin_to);
    }
    if clear_paint && let Some(t) = target {
        p.set_paint(t, Vec::new());
    }
    if chosen.is_none()
        && show_cloth != garment
        && let Some(session) = &mut ed.drape
    {
        session.piece = show_cloth;
    }
    if floor_on {
        let up = crate::physics_anim::environment(&p).up;
        if let Some(lowest) = ed.drape_lowest(&p, up) {
            p.floor_height = lowest;
        }
    }
    if p != view {
        ed.physics_set(p, dragging);
    }
    if let Some((id, role)) = chosen {
        ed.drape_set_role(id, role);
    }
    if stop {
        ed.physics_stop_bake();
    }
    if close || !open {
        if painting.is_some() {
            ed.pin_paint_close();
        } else {
            ed.drape_cancel();
        }
        return;
    }
    if let Some(body) = paint {
        ed.pin_paint_open(body, Some(garment));
        return;
    }
    if settings {
        ed.physics_open();
    }
    if apply {
        ed.drape_apply();
    } else if run {
        ed.drape_run();
        ctx.request_repaint();
    }
}

/// `piece`'s role as the open window shows it.
#[cfg(test)]
pub(crate) fn role_for_tests(ed: &Editor, piece: u64) -> Role {
    ed.drape_physics().map_or(Role::None, |p| p.role_of(piece))
}

/// Tap role buttons in the open window.
#[cfg(test)]
pub(crate) fn set_roles_for_tests(ed: &mut Editor, roles: &[(u64, Role)]) {
    for &(id, role) in roles {
        ed.drape_set_role(id, role);
    }
}
