//! The Select tool: draw a shape on the model with a finger, a pen or the
//! mouse, see what is selected, then do something with it.
//!
//! The selection is the piece's mask, so everything that already respects a
//! mask (brushes, the transform tool, deformers) works on it, undo covers it
//! and it is saved with the project. While the tool is open the masked part
//! is shown bright, as "selected"; the other masking gestures (the Mask
//! modifier with a brush) stay as they are.
//!
//! One finger draws, two fingers move the view, a tap on another piece picks
//! that piece. A masked part is normally the part that *can't* change, which
//! is the opposite of what a selection means to most people, so finishing
//! turns the mask round: only what was selected can then be changed. Opening
//! the tool again turns it back.
//!
//! With the pointer (`Editor::select_objects`) the tool picks whole objects instead: a tap or a
//! box picks them, Add keeps what was picked, and a group can be picked as one. The picked
//! objects are the active piece and `piece_pick`, the same pick as in the Pieces list, so the
//! transform handles, groups, Join and the cloth window all work on them.

use crate::editor::{Drag, Editor, PointerButton, SelectAction, SelectShape};
use glam::{Vec2, Vec3};
use oxy_mesh::Mesh;
use rayon::prelude::*;

/// How a new shape combines with what is already selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SelectCombine {
    /// The shape replaces the selection.
    #[default]
    New,
    Add,
    Remove,
}

impl SelectCombine {
    pub const ALL: [SelectCombine; 3] = [SelectCombine::New, SelectCombine::Add, SelectCombine::Remove];

    pub fn label(self) -> &'static str {
        match self {
            SelectCombine::New => "New",
            SelectCombine::Add => "Add",
            SelectCombine::Remove => "Remove",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            SelectCombine::New => "Each shape you draw replaces the selection",
            SelectCombine::Add => "Each shape you draw is added to the selection (Shift does this too)",
            SelectCombine::Remove => "Each shape you draw is taken out of the selection (Alt does this too)",
        }
    }
}

/// How far a finger may drift and still count as a tap (logical points).
pub(crate) const TAP_PT: f32 = 10.0;
/// With more points than this inside a shape, "what you see" goes by which
/// way the surface faces alone, without looking for parts in front of it.
const OCCLUSION_LIMIT: usize = 400_000;

impl Editor {
    /// Whether a press in the viewport draws a selection. The modeling tools
    /// have selections of their own.
    pub fn select_tool_active(&self) -> bool {
        self.select_tool
            && !self.scene.pieces.is_empty()
            && self.poly_edit.is_none()
            && self.retopo.is_none()
            && self.spheres.is_none()
            && self.tube.is_none()
            && self.oxymorph_comparison().is_none()
    }

    /// Anything selected (masked) on the active piece.
    pub fn has_selection(&self) -> bool {
        self.scene.try_active().is_some_and(|p| p.mesh.mask.iter().any(|&m| m > 0.5))
    }

    /// Open the Select tool.
    pub fn open_select_tool(&mut self) {
        if self.poly_edit.is_some() || self.retopo.is_some() || self.spheres.is_some() || self.tube.is_some() {
            self.status = "Finish the modeling tool that is open first; it has its own way to select".into();
            return;
        }
        if !self.need_piece() {
            return;
        }
        self.pointer_up();
        self.gizmo = None;
        self.select_curve = None;
        self.select_tool = true;
        if self.select_objects {
            self.status = self.select_hint().into();
            return;
        }
        self.show_part_selection();
        self.status = self.select_hint().into();
    }

    /// Show the active piece's selected part, to change it.
    fn show_part_selection(&mut self) {
        self.view.show_mask = true;
        // Sculpting in a selection turned the mask round; show the selection again.
        let id = self.scene.active().id;
        if self.selection_outside.take() == Some(id) && self.has_selection() {
            self.invert_mask();
        }
    }

    /// Whether the Select tool's pointer is picking objects.
    pub fn pointer_picking(&self) -> bool {
        self.select_objects && self.select_tool_active()
    }

    /// Switch the Select tool between the pointer (whole objects) and shapes (part of one).
    pub fn set_select_objects(&mut self, on: bool) {
        if self.select_objects == on {
            return;
        }
        if self.select_tool && self.has_selection() && on {
            // As when the tool is left: only the selected part can change.
            self.invert_mask();
            self.selection_outside = Some(self.scene.active().id);
        }
        self.select_objects = on;
        if self.select_tool && !on {
            self.show_part_selection();
        }
        self.status = self.select_hint().into();
    }

    /// The pointer picked object `i` (with its group, if whole groups are picked).
    pub fn pick_object(&mut self, i: usize, combine: SelectCombine) {
        let Some(id) = self.scene.pieces.get(i).map(|p| p.id) else { return };
        let group = self.select_groups.then(|| self.scene.group_of(id)).flatten();
        let ids: Vec<u64> = match group {
            Some(g) => self.scene.pieces_in_group(g),
            None => vec![id],
        };
        // Tapping a picked object again while adding takes it out.
        let had = self.selected_piece_ids();
        let combine = if combine == SelectCombine::Add && ids.iter().all(|i| had.contains(i)) {
            SelectCombine::Remove
        } else {
            combine
        };
        self.pick_objects(&ids, combine);
        if combine == SelectCombine::New {
            self.selected_group = group;
        }
    }

    /// Pick `ids`: instead of, besides or out of what is picked. At least one object stays
    /// picked, since the tools always have one to work on.
    pub fn pick_objects(&mut self, ids: &[u64], combine: SelectCombine) {
        let ids: Vec<u64> = ids.iter().copied().filter(|&id| self.scene.get(id).is_some_and(|p| p.visible)).collect();
        let mut picked = self.selected_piece_ids();
        match combine {
            SelectCombine::New => picked = ids,
            SelectCombine::Add => {
                picked.extend(ids.iter().filter(|id| !picked.contains(id)).copied().collect::<Vec<_>>())
            }
            SelectCombine::Remove => picked.retain(|id| !ids.contains(id)),
        }
        let Some((&first, rest)) = picked.split_first() else {
            self.status = "One object always stays picked. Tap another one to pick that instead.".into();
            return;
        };
        if let Some(i) = self.scene.index_of(first) {
            self.scene.set_active(i);
        }
        self.piece_pick = rest.to_vec();
        self.piece_select_anchor = Some(first);
        self.selected_group = None;
        self.status = match rest.len() {
            0 => format!("Picked {}", self.scene.active().name),
            n => format!("{} objects picked", n + 1),
        };
    }

    /// A tap or box with the pointer is done.
    fn finish_objects(&mut self, combine: SelectCombine, points: &[Vec2], tapped: bool) {
        if tapped {
            let (o, d) = self.camera.ray(self.canvas_local(points[0]), self.canvas_size());
            match self.pick_piece(o, d) {
                Some((i, _)) => self.pick_object(i, combine),
                None if combine == SelectCombine::New => {
                    self.piece_pick.clear();
                    self.selected_group = None;
                    self.status = self.select_hint().into();
                }
                None => {}
            }
            return;
        }
        let origin = Vec2::new(self.canvas[0], self.canvas[1]);
        let (a, b) = (points[0] - origin, points[points.len() - 1] - origin);
        let (min, max) = (a.min(b), a.max(b));
        let (camera, size) = (self.camera, self.canvas_size());
        // An object is in the box when any of its surface is.
        let ids: Vec<u64> = self
            .scene
            .pieces
            .iter()
            .filter(|p| {
                p.visible
                    && p.mesh
                        .positions
                        .par_iter()
                        .any(|&v| camera.project(v, size).is_some_and(|s| s.cmpge(min).all() && s.cmple(max).all()))
            })
            .map(|p| p.id)
            .collect();
        if ids.is_empty() {
            self.status = "No object in that box. Draw it over the objects you want.".into();
            return;
        }
        self.pick_objects(&ids, combine);
    }

    /// What to do next in the viewport, for the current shape.
    pub fn select_hint(&self) -> &'static str {
        if self.select_objects {
            return match self.select_combine {
                SelectCombine::New => "Tap an object to pick it, or drag a box over several",
                SelectCombine::Add => "Tap each object to add it; tap it again to take it out",
                SelectCombine::Remove => "Tap a picked object to take it out",
            };
        }
        match self.selection_shape {
            SelectShape::Rectangle => "Drag a box over the part you want",
            SelectShape::Lasso => "Draw around the part you want",
            SelectShape::Circle => "Drag out from the middle of the part you want",
            SelectShape::Ellipse => "Drag from corner to corner over the part you want",
            SelectShape::Curve => "Draw a line across the model: the side with the marks is selected",
        }
    }

    /// Leave the Select tool with the selection ready to work on: only the
    /// selected part can be changed.
    pub fn finish_select_tool(&mut self) {
        self.select_tool = false;
        if self.select_objects {
            let n = self.selected_piece_ids().len();
            self.status = if n > 1 {
                format!("{n} objects picked: Transform moves them together")
            } else {
                format!("Working on {}", self.scene.try_active().map_or("nothing", |p| p.name.as_str()))
            };
            return;
        }
        if self.has_selection() {
            self.invert_mask();
            self.selection_outside = Some(self.scene.active().id);
            self.status = "Only the selected part can change now. Open Select and tap Clear to work everywhere.".into();
        } else {
            self.status = "Nothing selected, so tools work on the whole piece".into();
        }
    }

    /// Leave the Select tool with the selected part held still.
    pub fn protect_selection(&mut self) {
        self.select_tool = false;
        self.selection_outside = None;
        self.status = "The selected part is protected: brushes and transforms leave it alone".into();
    }

    /// Leave the Select tool and put the transform handles on the selection.
    pub fn move_selection(&mut self) {
        if self.has_selection() || self.select_objects {
            self.finish_select_tool();
        }
        self.select_tool = false;
        self.gizmo = Some(crate::pose::GizmoMode::Combined);
        self.status = if self.select_objects {
            "Drag the handles: everything picked moves together".into()
        } else {
            "Drag the handles: only the selected part moves".into()
        };
    }

    /// Nothing selected and nothing held still, whichever way round it was.
    pub fn clear_selection(&mut self) {
        self.selection_outside = None;
        self.clear_mask();
        self.status = "Selection cleared".into();
    }

    /// Hide the selected part.
    pub fn hide_selection(&mut self) {
        self.edit_faces("Hide selection", Mesh::hide_masked);
    }

    /// Hide everything but the selected part.
    pub fn show_only_selection(&mut self) {
        self.edit_faces("Show only the selection", |mesh| {
            let keep = mesh.masked_faces();
            let hidden = mesh.hidden().iter().zip(&keep).map(|(&h, &k)| h || !k).collect();
            mesh.set_hidden(hidden);
        });
    }

    /// Remove the selected part from the piece.
    pub fn delete_selection(&mut self) {
        if !self.need_piece() {
            return;
        }
        let mut rest = self.scene.active().mesh.clone();
        rest.show_all();
        rest.hide_masked();
        if !rest.any_hidden() {
            self.status = "Select the part to delete first".into();
            return;
        }
        let mesh = rest.delete_hidden();
        if mesh.triangle_count() == 0 {
            self.status = "Everything is selected; nothing would be left. Remove the piece in Pieces instead.".into();
            return;
        }
        self.replace_active_mesh("Delete selection", mesh);
    }

    /// A press in the viewport while the tool is open.
    pub(crate) fn select_press(&mut self, p: Vec2, button: PointerButton) {
        use crate::keymap::NavButton;
        if let Some(action) = self.keymap.nav_action(NavButton::Left, self.active_modifiers()) {
            self.drag = self.drag_for_nav(Some(action), button);
            return;
        }
        if self.job_blocks_active() {
            self.status = "Wait for the running operation to finish first".into();
            self.drag = Drag::None;
            return;
        }
        let m = self.active_modifiers();
        let combine = if m.shift {
            SelectCombine::Add
        } else if m.alt || m.ctrl {
            SelectCombine::Remove
        } else {
            self.select_combine
        };
        self.drag = Drag::Select {
            action: SelectAction::Area(combine),
            points: vec![p],
            shape: if self.select_objects { SelectShape::Rectangle } else { self.selection_shape },
            click_group: None,
            pan_from: None,
        };
    }

    /// Drop a selection being drawn: a second finger came down to move the view.
    pub(crate) fn cancel_drawn_selection(&mut self) {
        if matches!(self.drag, Drag::Select { action: SelectAction::Area(_), .. }) {
            self.drag = Drag::None;
        }
    }

    /// A tap in the viewport picks the piece under it. RETURNS: whether
    /// another piece became active.
    pub(crate) fn tap_picks_piece(&mut self, p: Vec2) -> bool {
        let (o, d) = self.camera.ray(self.canvas_local(p), self.canvas_size());
        let Some((i, _)) = self.pick_piece(o, d) else { return false };
        if i == self.scene.active_index() {
            return false;
        }
        self.scene.set_active(i);
        self.status = format!("Picked {}", self.scene.active().name);
        true
    }

    /// The shape is drawn: select what is in it.
    pub(crate) fn finish_area(&mut self, combine: SelectCombine, points: &[Vec2], shape: SelectShape) {
        let tap = TAP_PT * self.pixels_per_point.max(0.1);
        let tapped = points.len() < 2 || points.iter().all(|p| p.distance(points[0]) < tap);
        if self.select_objects {
            self.finish_objects(combine, points, tapped);
            return;
        }
        if tapped {
            if !self.tap_picks_piece(points[0]) {
                self.status = self.select_hint().into();
            }
            return;
        }
        let origin = Vec2::new(self.canvas[0], self.canvas[1]);
        let local: Vec<Vec2> = points.iter().map(|p| *p - origin).collect();
        let inside: Vec<bool> = if shape == SelectShape::Curve {
            self.points_in_view(|s| crate::select_shapes::curve_side(&local, s))
        } else {
            let poly = crate::select_shapes::select_outline(shape, &local);
            let min = poly.iter().copied().reduce(Vec2::min).unwrap_or_default();
            let max = poly.iter().copied().reduce(Vec2::max).unwrap_or_default();
            self.points_in_view(|s| {
                s.cmpge(min).all() && s.cmple(max).all() && crate::editor::point_in_polygon(s, &poly)
            })
        };
        if !inside.contains(&true) {
            self.status = "That shape caught none of the piece. Draw it over the model, a little bigger.".into();
            return;
        }
        let label = match combine {
            SelectCombine::New => "Select",
            SelectCombine::Add => "Add to selection",
            SelectCombine::Remove => "Remove from selection",
        };
        self.selection_outside = None;
        self.edit_mesh_mask(label, |mesh| {
            for (v, &inside) in inside.iter().enumerate() {
                match combine {
                    SelectCombine::New => mesh.mask[v] = if inside { 1.0 } else { 0.0 },
                    SelectCombine::Add if inside => mesh.mask[v] = 1.0,
                    SelectCombine::Remove if inside => mesh.mask[v] = 0.0,
                    _ => {}
                }
            }
        });
        let total = inside.len().max(1);
        let selected = self.scene.active().mesh.mask.iter().filter(|&&m| m > 0.5).count();
        self.status = match selected * 100 / total {
            0 if selected == 0 => "Nothing is selected now".into(),
            0 => "Selected a small part of the piece".into(),
            n => format!("Selected {n}% of the piece"),
        };
    }

    /// For each point of the active piece: whether `inside` holds where it is
    /// on the canvas. Hidden points never count, and unless "Through the
    /// model" is on neither do points on the far side or behind other parts.
    /// With symmetry on, a point counts when any of its mirror copies does
    /// ("Both sides").
    fn points_in_view(&mut self, inside: impl Fn(Vec2) -> bool + Sync) -> Vec<bool> {
        let camera = self.camera;
        let size = self.canvas_size();
        let center = self.symmetry_center();
        let mut transforms = self.symmetry().transforms();
        if !self.select_mirror {
            // The first one is the point itself.
            transforms.truncate(1);
        }
        let through = self.select_through;
        let mesh = &self.scene.active().mesh;
        let facing = |p: Vec3, n: Vec3| {
            let toward = if camera.orthographic { -camera.forward() } else { camera.eye() - p };
            n.dot(toward) > 0.0
        };
        let candidates: Vec<bool> = (0..mesh.vertex_count())
            .into_par_iter()
            .map(|v| {
                if mesh.is_vertex_hidden(v as u32) {
                    return false;
                }
                transforms.iter().any(|t| {
                    let p = center + *t * (mesh.positions[v] - center);
                    camera.project(p, size).is_some_and(&inside) && (through || facing(p, *t * mesh.normals[v]))
                })
            })
            .collect();
        if through || candidates.iter().filter(|c| **c).count() > OCCLUSION_LIMIT {
            return candidates;
        }
        // Leave out what another part of the piece hides from view.
        let slack = mesh.bounds().extent().length() * 0.004;
        candidates
            .into_par_iter()
            .enumerate()
            .map(|(v, candidate)| {
                candidate
                    && transforms.iter().any(|t| {
                        let p = center + *t * (mesh.positions[v] - center);
                        let Some(at) = camera.project(p, size) else { return false };
                        if !inside(at) || !facing(p, *t * mesh.normals[v]) {
                            return false;
                        }
                        let (o, d) = camera.ray(at, size);
                        mesh.raycast(o, d).is_none_or(|hit| hit.t >= (p - o).dot(d) - slack)
                    })
            })
            .collect()
    }
}
