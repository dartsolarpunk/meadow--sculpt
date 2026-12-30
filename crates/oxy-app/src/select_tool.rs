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
        self.view.show_mask = true;
        // Sculpting in a selection turned the mask round; show the selection again.
        let id = self.scene.active().id;
        if self.selection_outside.take() == Some(id) && self.has_selection() {
            self.invert_mask();
        }
        self.status = self.select_hint().into();
    }

    /// What to do next in the viewport, for the current shape.
    pub fn select_hint(&self) -> &'static str {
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
        if self.has_selection() {
            self.finish_select_tool();
        }
        self.select_tool = false;
        self.gizmo = Some(crate::pose::GizmoMode::Combined);
        self.status = "Drag the handles: only the selected part moves".into();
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
            shape: self.selection_shape,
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
        if points.len() < 2 || points.iter().all(|p| p.distance(points[0]) < tap) {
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
