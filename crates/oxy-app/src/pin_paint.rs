//! Painting pins: how strongly each part of an object holds the cloth that touches it.
//!
//! The weights belong to the object the cloth lands on (a sphere, a character's skin), not to
//! the cloth, so a belt painted round a waist holds whatever garment is told to pin there, and
//! goes along when the body moves. They are kept in the scene's physics (`Physics::pin_paint`),
//! a byte per vertex, saved with the project and covered by undo.
//!
//! While painting, the object is drawn from a copy with the weights as colours: red is fully
//! pinned, then yellow, green and blue as the hold fades, then the object's own colour where
//! cloth is free. Cloth pieces are left out of the view meanwhile, so skin under a garment can
//! be painted. One finger paints, two move the view, and a drag beside the object turns it.
//!
//! When an object's points change (remeshed, subdivided) the weights follow by nearest point.

use crate::editor::{Drag, Editor};
use glam::{Vec2, Vec3};
use oxy_doc::physics::Role;
use oxy_history::Step;
use oxy_mesh::{Mesh, RayHit};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

/// Dabs along a stroke, as a share of the brush radius.
const SPACING: f32 = 0.2;
/// Weights from here up hold like a pin (`meadow_sim` treats 0.95 and more as fixed).
const FULL: f32 = 0.95;
/// Objects with fewer points than this get more before the first stroke: weights are per point,
/// and a plain cube has eight.
const REFINE_BELOW: usize = 2_500;
/// Topologies per object whose weights are remembered, so undoing a remesh brings them back.
const REMEMBER: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PinBrush {
    #[default]
    Paint,
    Erase,
    Soften,
}

impl PinBrush {
    pub const ALL: [PinBrush; 3] = [PinBrush::Paint, PinBrush::Erase, PinBrush::Soften];

    pub fn label(self) -> &'static str {
        match self {
            PinBrush::Paint => "Pin",
            PinBrush::Erase => "Erase",
            PinBrush::Soften => "Soften",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            PinBrush::Paint => "Paint where the cloth is held: red is fully pinned",
            PinBrush::Erase => "Take pins away: the cloth is free there",
            PinBrush::Soften => "Blur the pins, so the hold fades out gently",
        }
    }
}

/// The open pin painter.
pub(crate) struct PinPaint {
    document: u64,
    /// The object being painted.
    pub piece: u64,
    pub brush: PinBrush,
    /// Brush radius in points on the screen.
    pub radius: f32,
    /// How strong the middle of a stroke gets, 0..=1.
    pub strength: f32,
    stroke: Option<Stroke>,
    view: Option<View>,
}

struct Stroke {
    weights: Vec<f32>,
    last: Vec2,
    /// Each vertex touched: its weight before the stroke and the strongest dab so far.
    touched: HashMap<u32, (f32, f32)>,
}

/// The coloured copy on screen, and what it was made from.
struct View {
    key: (u64, u64),
    mesh: Mesh,
    weights: Vec<u8>,
}

/// What the weights of an object were for each of its latest topologies.
#[derive(Default)]
pub(crate) struct PinMemory {
    topology: u64,
    edits: u64,
    positions: Vec<Vec3>,
    known: Vec<(u64, Arc<Vec<u8>>)>,
}

/// The colour a weight is shown in, over the object's `own` colour.
pub(crate) fn heat(weight: f32, own: Vec3) -> Vec3 {
    const RED: Vec3 = Vec3::new(1.0, 0.02, 0.02);
    const YELLOW: Vec3 = Vec3::new(1.0, 0.9, 0.0);
    const GREEN: Vec3 = Vec3::new(0.0, 0.85, 0.15);
    const BLUE: Vec3 = Vec3::new(0.05, 0.25, 1.0);
    let w = weight.clamp(0.0, 1.0);
    if w >= FULL {
        return RED;
    }
    for (lo, hi, a, b) in
        [(0.72, FULL, YELLOW, RED), (0.45, 0.72, GREEN, YELLOW), (0.2, 0.45, BLUE, GREEN), (0.0, 0.2, own, BLUE)]
    {
        if w >= lo {
            return a.lerp(b, (w - lo) / (hi - lo));
        }
    }
    own
}

fn byte(w: f32) -> u8 {
    (w.clamp(0.0, 1.0) * 255.0).round() as u8
}

impl Editor {
    /// Whether `piece` can be painted with pins.
    pub(crate) fn pin_target_ok(&self, piece: u64) -> bool {
        self.scene.get(piece).is_some_and(|p| p.visible && p.mesh.triangle_count() > 0)
            && !matches!(self.drape_physics().unwrap_or_else(|| self.physics()).role_of(piece), Role::Cloth(_))
    }

    /// Open the pin brush on `piece`, whose paint holds `cloth`.
    pub(crate) fn pin_paint_open(&mut self, piece: u64, cloth: Option<u64>) -> bool {
        if !self.pin_target_ok(piece) {
            self.status = "Pick a visible object that isn't cloth to paint pins on.".into();
            return false;
        }
        if self.job_blocks_active() {
            self.status = "Wait for the running operation to finish first".into();
            return false;
        }
        self.pointer_up();
        self.gizmo = None;
        self.select_tool = false;
        self.anim_rest();
        let name = self.scene.get(piece).map(|p| p.name.clone()).unwrap_or_default();
        let (radius, strength) = self.pin_paint.as_ref().map_or((36.0, 1.0), |p| (p.radius, p.strength));
        self.pin_paint = Some(PinPaint {
            document: self.id,
            piece,
            brush: PinBrush::Paint,
            radius,
            strength,
            stroke: None,
            view: None,
        });
        if let Some(cloth) = cloth {
            self.pin_link(cloth, Some(piece));
        }
        self.status = format!("Paint on {name}: red holds the cloth, the fade lets go. Two fingers move the view.");
        true
    }

    pub(crate) fn pin_paint_close(&mut self) {
        self.pin_stroke_end(false);
        if self.pin_paint.take().is_some() {
            self.status = "Pins kept: Simulate to see the cloth hold there.".into();
        }
    }

    /// The object being painted, if the pin brush is on.
    pub(crate) fn pin_painting(&self) -> Option<u64> {
        let p = self.pin_paint.as_ref()?;
        (p.document == self.id && self.scene.get(p.piece).is_some_and(|q| q.visible)).then_some(p.piece)
    }

    /// Whether the view leaves `piece` out while pins are painted (cloth would cover the skin).
    pub(crate) fn pin_hides(&self, piece: u64) -> bool {
        // The window's list counts: until Simulate its cloth is only chosen there.
        self.pin_painting().is_some_and(|p| p != piece)
            && matches!(self.drape_physics().unwrap_or_else(|| self.physics()).role_of(piece), Role::Cloth(_))
    }

    /// Set which object's paint pins `cloth`, as one undo step.
    pub(crate) fn pin_link(&mut self, cloth: u64, body: Option<u64>) {
        let mut next = self.pin_physics();
        next.set_pin_target(cloth, body);
        self.pin_record("Pin target", next);
    }

    /// The scene's physics to change; a scene without any starts as the open window does.
    fn pin_physics(&self) -> oxy_doc::physics::Physics<u64> {
        match (&self.scene.physics, self.drape_physics()) {
            (None, Some(p)) => p,
            _ => self.physics(),
        }
    }

    fn pin_record(&mut self, label: &str, next: oxy_doc::physics::Physics<u64>) {
        if self.scene.physics.as_ref() == Some(&next) {
            return;
        }
        let previous = self.scene.physics.replace(next);
        self.history.record(label, Step::Physics { previous });
    }

    /// The weights painted on `piece`, one per vertex.
    pub(crate) fn pin_weights_of(&self, piece: u64) -> Vec<f32> {
        let n = self.scene.get(piece).map_or(0, |p| p.mesh.vertex_count());
        match self.scene.physics.as_ref().and_then(|p| p.paint_of(piece)).filter(|w| w.len() == n) {
            Some(w) => w.iter().map(|&w| f32::from(w) / 255.0).collect(),
            None => vec![0.0; n],
        }
    }

    /// Replace the pins on `piece`, as one undo step.
    pub(crate) fn pin_set(&mut self, piece: u64, label: &str, weights: &[f32]) {
        let mut next = self.pin_physics();
        next.set_paint(piece, weights.iter().copied().map(byte).collect());
        self.pin_record(label, next);
    }

    /// Give a coarse object enough points to paint on (its shape doesn't change). Part of the
    /// undo history as a step of its own.
    pub(crate) fn pin_refine(&mut self, piece: u64) {
        let Some(p) = self.scene.get(piece) else { return };
        if p.mesh.vertex_count() >= REFINE_BELOW || p.multires.is_some() || p.link.is_some() || p.spheres.is_some() {
            return;
        }
        let Some(mesh) = crate::physics_anim::finer(&p.mesh, 12_000.0) else { return };
        let (name, n) = (p.name.clone(), mesh.vertex_count());
        let doc = &mut self.documents[self.active_document];
        let Some(p) = doc.scene.get_mut(piece) else { return };
        let previous = p.replace_mesh(mesh);
        doc.history.record("Add points for pins", Step::Topology { piece, previous, previous_multires: None });
        self.pins_follow();
        self.status = format!("{name} has {n} points now, enough to paint pins on. Its shape is the same.");
    }

    fn pin_pick(&self, p: Vec2) -> Option<(RayHit, Vec3, Vec3)> {
        let piece = self.pin_painting()?;
        let (o, d) = self.camera.ray(self.canvas_local(p), self.canvas_size());
        let hit = self.scene.get(piece)?.mesh.raycast(o, d)?;
        Some((hit, o, d))
    }

    /// A press while painting pins. RETURNS: whether a stroke started.
    pub(crate) fn pin_stroke_start(&mut self, p: Vec2) -> bool {
        let Some(piece) = self.pin_painting() else { return false };
        if self.pin_pick(p).is_none() {
            return false;
        }
        self.pin_refine(piece);
        let weights = self.pin_weights_of(piece);
        let Some(paint) = self.pin_paint.as_mut() else { return false };
        paint.stroke = Some(Stroke { weights, last: p, touched: HashMap::new() });
        self.drag = Drag::PinPaint;
        self.pin_dab(p);
        true
    }

    pub(crate) fn pin_stroke_move(&mut self, to: Vec2) {
        let Some(paint) = self.pin_paint.as_mut() else { return };
        let step = (paint.radius * self.pixels_per_point.max(0.1) * SPACING).max(1.0);
        let Some(stroke) = paint.stroke.as_mut() else { return };
        let from = stroke.last;
        let far = from.distance(to);
        if far < step {
            return;
        }
        stroke.last = to;
        // At most 32 dabs per event, however fast the finger.
        let n = ((far / step).ceil() as usize).clamp(1, 32);
        for i in 1..=n {
            self.pin_dab(from.lerp(to, i as f32 / n as f32));
        }
    }

    fn pin_dab(&mut self, p: Vec2) {
        let Some((hit, o, d)) = self.pin_pick(p) else { return };
        let Some(piece) = self.pin_painting() else { return };
        let Some(paint) = &self.pin_paint else { return };
        let radius = self.world_radius(hit.point, paint.radius);
        let center = self.symmetry_center();
        let transforms = self.symmetry().transforms();
        let Some(paint) = self.pin_paint.as_mut() else { return };
        let (brush, strength) = (paint.brush, paint.strength.clamp(0.0, 1.0));
        let Some(stroke) = paint.stroke.as_mut() else { return };
        let doc = &self.documents[self.active_document];
        let Some(mesh) = doc.scene.get(piece).map(|p| &p.mesh) else { return };
        let mut changed = Vec::new();
        for (k, t) in transforms.into_iter().enumerate() {
            // A mirrored dab lands where the mirrored ray does.
            let hit = if k == 0 { Some(hit) } else { mesh.raycast(center + t * (o - center), t * d) };
            let Some(hit) = hit else { continue };
            oxy_mesh::morph::surface_dab(mesh, hit, radius, |v, falloff| {
                let i = v as usize;
                let now = stroke.weights[i];
                let (before, strongest) = stroke.touched.entry(v).or_insert((now, 0.0));
                let next = match brush {
                    PinBrush::Soften => {
                        let (mut sum, mut n) = (0.0, 0.0);
                        for o in mesh.neighbors(v).iter() {
                            sum += stroke.weights[*o as usize];
                            n += 1.0;
                        }
                        if n > 0.0 { now + (sum / n - now) * 0.6 * falloff * strength.max(0.2) } else { now }
                    }
                    _ if falloff <= *strongest => now,
                    PinBrush::Paint => {
                        *strongest = falloff;
                        *before + (strength - *before).max(0.0) * falloff
                    }
                    PinBrush::Erase => {
                        *strongest = falloff;
                        *before * (1.0 - falloff * strength)
                    }
                };
                if next != now {
                    stroke.weights[i] = next;
                    changed.push(v);
                }
            });
        }
        if let Some(view) = paint.view.as_mut().filter(|v| v.weights.len() == stroke.weights.len()) {
            view.recolor(mesh, &stroke.weights, &changed);
        }
    }

    /// End the stroke: one undo step, or with `cancel` nothing changes.
    pub(crate) fn pin_stroke_end(&mut self, cancel: bool) {
        let Some(paint) = self.pin_paint.as_mut() else { return };
        let Some(stroke) = paint.stroke.take() else { return };
        let (piece, brush) = (paint.piece, paint.brush);
        if cancel {
            paint.view = None;
            return;
        }
        let label = match brush {
            PinBrush::Paint => "Paint pins",
            PinBrush::Erase => "Erase pins",
            PinBrush::Soften => "Soften pins",
        };
        self.pin_set(piece, label, &stroke.weights);
    }

    /// The coloured copy of the object being painted, brought up to date.
    pub(crate) fn pin_view_mut(&mut self) -> Option<(u64, &mut Mesh)> {
        let piece = self.pin_painting()?;
        let paint = self.pin_paint.as_mut()?;
        let doc = &self.documents[self.active_document];
        let source = &doc.scene.get(piece)?.mesh;
        let key = (source.topology_version(), source.edit_version());
        let n = source.vertex_count();
        if paint.view.as_ref().is_none_or(|v| v.key != key) {
            let mut mesh = source.clone();
            mesh.color.resize(n, oxy_mesh::WHITE);
            paint.view = Some(View { key, mesh, weights: vec![0; n] });
        }
        let view = paint.view.as_mut()?;
        if paint.stroke.is_none() {
            // Undo, Clear and the like change the paint without a stroke.
            let painted = doc.scene.physics.as_ref().and_then(|p| p.paint_of(piece)).filter(|w| w.len() == n);
            let changed: Vec<u32> = (0..n)
                .into_par_iter()
                .filter(|&i| view.weights[i] != painted.map_or(0, |w| w[i]))
                .map(|i| i as u32)
                .collect();
            if !changed.is_empty() {
                let weights: Vec<f32> = (0..n).map(|i| painted.map_or(0.0, |w| f32::from(w[i]) / 255.0)).collect();
                view.recolor(source, &weights, &changed);
            }
        }
        Some((piece, &mut view.mesh))
    }

    /// Keep painted pins with objects whose points changed. Called every frame; cheap when
    /// nothing did.
    pub(crate) fn pins_follow(&mut self) {
        let doc = &mut self.documents[self.active_document];
        let Some(physics) = doc.scene.physics.as_ref().filter(|p| !p.pin_paint.is_empty()) else { return };
        let mut moved = Vec::new();
        for (id, weights) in &physics.pin_paint {
            let Some(piece) = doc.scene.pieces.iter().find(|p| p.id == *id) else { continue };
            let (topology, edits) = (piece.mesh.topology_version(), piece.mesh.edit_version());
            let n = piece.mesh.vertex_count();
            let memory = doc.pin_memory.entry(*id).or_default();
            if memory.topology == topology || memory.positions.is_empty() {
                if weights.len() == n {
                    match memory.known.iter_mut().find(|(t, _)| *t == topology) {
                        Some((_, w)) if Arc::ptr_eq(w, weights) => {}
                        Some((_, w)) => *w = Arc::clone(weights),
                        None => memory.known.push((topology, Arc::clone(weights))),
                    }
                    if memory.topology != topology || memory.edits != edits && matches!(self_idle(&self.drag), true) {
                        memory.positions.clone_from(&piece.mesh.positions);
                        (memory.topology, memory.edits) = (topology, edits);
                    }
                }
                continue;
            }
            // New points: the weights known for them, or those of the nearest old ones.
            let known = memory.known.iter().find(|(t, w)| *t == topology && w.len() == n).map(|(_, w)| Arc::clone(w));
            let next = known.or_else(|| {
                (weights.len() == memory.positions.len()).then(|| {
                    let near = meadow_sim::nearest_points(&piece.mesh.positions, &memory.positions);
                    Arc::new(near.iter().map(|&i| weights.get(i as usize).copied().unwrap_or(0)).collect())
                })
            });
            let Some(next) = next else { continue };
            memory.positions.clone_from(&piece.mesh.positions);
            (memory.topology, memory.edits) = (topology, edits);
            memory.known.retain(|(t, _)| *t != topology);
            memory.known.push((topology, Arc::clone(&next)));
            if memory.known.len() > REMEMBER {
                memory.known.remove(0);
            }
            moved.push((*id, next));
        }
        if let Some(physics) = doc.scene.physics.as_mut() {
            for (id, next) in moved {
                if let Some((_, w)) = physics.pin_paint.iter_mut().find(|(p, _)| *p == id) {
                    *w = next;
                }
            }
        }
    }
}

fn self_idle(drag: &Drag) -> bool {
    matches!(drag, Drag::None | Drag::Orbit | Drag::Pan | Drag::Zoom | Drag::PinPaint)
}

impl View {
    /// Show `weights` at the vertices `changed`, over `source`'s own colours.
    fn recolor(&mut self, source: &Mesh, weights: &[f32], changed: &[u32]) {
        let mut chunks: Vec<u32> = Vec::new();
        for &v in changed {
            let i = v as usize;
            let own = source.color.get(i).copied().unwrap_or(oxy_mesh::WHITE);
            self.mesh.color[i] = heat(weights[i], own);
            self.weights[i] = byte(weights[i]);
            chunks.push(self.mesh.vertex_chunk(v));
        }
        chunks.sort_unstable();
        chunks.dedup();
        for c in chunks {
            self.mesh.mark_dirty(c);
        }
    }
}
