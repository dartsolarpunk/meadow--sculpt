//! The transform tool's pane in the settings panel (move, rotate and scale
//! with their numbers, snapping, pivot and one-tap changes) and the small
//! strip over the viewport when that panel is closed.

use crate::editor::Editor;
use crate::gizmo_ops::{HANDLE_SCALES, Orientation, PivotChoice};
use crate::panel_kit::{caption, cells, columns_for, note, row};
use crate::pose::GizmoMode;
use crate::tips::{self, Cmd, plain};
use crate::widgets::SwitchExt as _;
use egui::{Color32, RichText, Ui};

pub(crate) const AXIS_COLORS: [Color32; 3] =
    [Color32::from_rgb(230, 80, 80), Color32::from_rgb(110, 200, 90), Color32::from_rgb(80, 140, 240)];
const NAMES: [&str; 3] = ["X", "Y", "Z"];
/// The modes as people look for them: one by one, then all together.
const MODES: [GizmoMode; 4] = [GizmoMode::Move, GizmoMode::Rotate, GizmoMode::Scale, GizmoMode::Combined];

/// What the handles of `mode` do, in a sentence.
fn mode_hint(mode: GizmoMode) -> &'static str {
    match mode {
        GizmoMode::Move => "Drag an arrow to move along it, a square to slide flat, or the middle to move freely.",
        GizmoMode::Rotate => {
            "Drag a colored ring to turn around it, or the dashed outer ring to turn it flat to the screen."
        }
        GizmoMode::Scale => {
            "Drag a cube to stretch along it, or the brown ring to change the size evenly in all directions."
        }
        GizmoMode::Combined => {
            "Arrows move, colored rings turn and cubes stretch. The brown ring changes the size in all directions, and the dashed ring outside it turns the piece flat to the screen."
        }
    }
}

fn mode_cells(ui: &mut Ui, ed: &mut Editor, mode: GizmoMode) {
    let labels: Vec<&str> = MODES.iter().map(|m| m.label()).collect();
    let cols = if columns_for(ui, &labels, 4) >= 4 { 4 } else { 2 };
    cells(ui, cols, |c| {
        for m in MODES {
            if c.choice(mode == m, m.label(), tips::gizmo_mode_tip(m)) {
                ed.gizmo = Some(m);
            }
        }
    });
}

/// The pane at the top of the settings panel while the handles are on.
pub(crate) fn pane(ui: &mut Ui, ed: &mut Editor) {
    let Some(mode) = ed.gizmo else { return };
    if crate::ui::pane_title(ui, "Transform", plain::GIZMO_DONE) {
        ed.gizmo = None;
        return;
    }
    mode_cells(ui, ed, mode);
    note(ui, mode_hint(mode));
    // In Poly Edit the handles work on what's picked: the piece's pivot,
    // operators and totals don't apply.
    if ed.poly_edit.is_some() {
        note(ui, "Works on the points, edges or faces you picked. Shift while dragging extrudes.");
        snapping(ui, ed);
        poly_axes(ui, ed);
        handle_size(ui, ed);
        ui.add_space(6.0);
        return;
    }
    let pieces = ed.gizmo_pieces().len();
    let picked = pieces > 1 && !ed.piece_pick.is_empty();
    what_moves(ui, ed, pieces, picked);
    if pieces > 1 {
        caption(ui, "Numbers");
        crate::gimbal_ui::multi_numeric_row(ui, ed);
    } else {
        totals(ui, ed);
        exact(ui, ed);
    }
    if !picked {
        quick_moves(ui, ed);
    }
    snapping(ui, ed);
    if !picked {
        pivot(ui, ed);
    }
    handle_size(ui, ed);
    ui.add_space(6.0);
}

/// Which piece or pieces the handles move, and how to change that.
fn what_moves(ui: &mut Ui, ed: &mut Editor, pieces: usize, picked: bool) {
    let name = ed.scene.active().name.clone();
    let part = ed.scene.active().mesh.mask.iter().any(|&m| m > 0.0);
    let what = match (pieces, picked) {
        (1, _) if part => format!("Part of {name}"),
        (1, _) => name,
        (n, true) => format!("{n} pieces together"),
        (n, false) => format!("{name} and {} more inside it", n - 1),
    };
    row(ui, "Moving", |ui| ui.add(egui::Label::new(RichText::new(what).strong()).truncate()));
    if ed.scene.pieces.len() > 1 && !picked {
        note(ui, "Tap another piece in the view to move that one instead.");
    }
    if !part {
        tips::hover(
            ui.label(RichText::new("Select or mask a part to move only that.").weak().small()),
            plain::GIZMO_MASKED,
        );
    }
    if part || picked {
        cells(ui, 1, |c| {
            if part && c.button(true, "Move the whole piece", "Clear the mask or selection, so nothing is held still") {
                ed.clear_selection();
                ed.status = "Nothing is held still now: the whole piece moves".into();
            }
            if picked && c.button(true, "Move one piece only", plain::GIZMO_ONE_PIECE) {
                ed.piece_pick.clear();
            }
        });
    }
}

/// Three number boxes across the width, X, Y and Z with their colors.
/// `field(ui, axis)` adds the box and says what happened to it.
pub(crate) fn xyz(ui: &mut Ui, id: &str, mut field: impl FnMut(&mut Ui, usize)) {
    ui.push_id(id, |ui| {
        cells(ui, 3, |c| {
            for a in 0..3 {
                c.cell(|ui| {
                    let rect = ui.max_rect();
                    let letter = egui::Rect::from_min_max(rect.min, egui::pos2(rect.min.x + 14.0, rect.max.y));
                    ui.painter().text(
                        letter.left_center(),
                        egui::Align2::LEFT_CENTER,
                        NAMES[a],
                        egui::TextStyle::Button.resolve(ui.style()),
                        AXIS_COLORS[a],
                    );
                    let mut inner = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(egui::Rect::from_min_max(egui::pos2(letter.max.x, rect.min.y), rect.max))
                            .layout(egui::Layout::centered_and_justified(egui::Direction::TopDown)),
                    );
                    field(&mut inner, a);
                    ui.allocate_rect(rect, egui::Sense::hover());
                });
            }
        });
    });
}

fn entered(ui: &Ui, r: &egui::Response) -> bool {
    (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || r.drag_stopped()
}

/// The totals since the tool opened (or the last Keep), live while dragging.
/// Type a value and press Enter to make the total exactly that.
fn totals(ui: &mut Ui, ed: &mut Editor) {
    let editing_id = egui::Id::unique("gizmo_numeric_editing");
    let editing = ui.data(|d| d.get_temp::<bool>(editing_id)).unwrap_or(false);
    if !editing {
        ed.sync_gizmo_numeric();
    }
    let (mut set, mut any_editing) = (false, false);
    let mode = ed.gizmo.unwrap_or(GizmoMode::Combined);
    let decimals = ed.gizmo_decimals as usize;
    let show = |m: GizmoMode| mode == GizmoMode::Combined || mode == m;
    let n = &mut ed.gizmo_numeric;
    let mut number = |ui: &mut Ui, v: &mut f32, speed: f64, suffix: &str| {
        let r = ui.add(egui::DragValue::new(v).speed(speed).max_decimals(decimals).suffix(suffix));
        any_editing |= r.has_focus() || r.dragged();
        set |= entered(ui, &r);
        r.changed()
    };
    if show(GizmoMode::Move) {
        caption(ui, "Moved");
        xyz(ui, "moved", |ui, a| {
            number(ui, &mut n.offset[a], 0.01, "");
        });
    }
    if show(GizmoMode::Rotate) {
        caption(ui, "Turned");
        xyz(ui, "turned", |ui, a| {
            number(ui, &mut n.degrees[a], 0.5, "°");
        });
    }
    if show(GizmoMode::Scale) {
        caption(ui, "Scaled");
        xyz(ui, "scaled", |ui, a| {
            if number(ui, &mut n.scale[a], 0.01, "×") && n.uniform {
                n.scale = glam::Vec3::splat(n.scale[a]);
            }
        });
        if ui.switch(&mut n.uniform, "Keep proportions").changed() && n.uniform {
            n.scale = glam::Vec3::splat(n.scale.x);
        }
    }
    ui.data_mut(|d| d.insert_temp(editing_id, any_editing && !set));
    if set {
        ed.set_gizmo_numeric();
        ed.sync_gizmo_numeric();
    }
    let changes = ed.gizmo_has_changes();
    cells(ui, 2, |c| {
        if c.button(changes || editing, "Keep", plain::GIZMO_APPLY) {
            ed.apply_gizmo_numeric();
        }
        if c.button(changes, "Put back", plain::GIZMO_CANCEL) {
            ed.cancel_gizmo_changes();
        }
    });
}

/// The size and the centre of what moves, along the world axes.
fn exact(ui: &mut Ui, ed: &mut Editor) {
    crate::widgets::section(ui, "Exact size and place", plain::GIZMO_SIZE, false, |ui| {
        let Some(b) = ed.gizmo_absolute_bounds() else { return };
        // Rounding noise would show as -0.000.
        let clean = |v: glam::Vec3| v.map(|x| if x.abs() < 5e-5 { 0.0 } else { x });
        let (now_size, now_centre) = (clean(b.max - b.min), clean((b.min + b.max) * 0.5));
        let id = egui::Id::unique("gizmo_absolute");
        // While a field is being edited its typed value is kept; otherwise
        // the fields follow the model.
        let (mut size, mut centre, _) = ui
            .data(|d| d.get_temp::<(glam::Vec3, glam::Vec3, bool)>(id))
            .filter(|e| e.2)
            .unwrap_or((now_size, now_centre, false));
        let (mut set_size, mut set_centre, mut any_editing) = (false, false, false);
        let uniform = ed.gizmo_numeric.uniform;
        caption(ui, "Size");
        xyz(ui, "size", |ui, a| {
            let before = size;
            let value = egui::DragValue::new(&mut size[a]).speed(0.01).max_decimals(3).range(0.0..=f32::MAX);
            let r = tips::hover(ui.add_enabled(now_size[a] > 1e-6, value), plain::GIZMO_SIZE);
            any_editing |= r.has_focus() || r.dragged();
            set_size |= entered(ui, &r);
            if r.changed() && uniform {
                // Proportions kept: the other sides follow.
                let k = size[a] / before[a].max(1e-6);
                for o in (0..3).filter(|&o| o != a) {
                    size[o] = before[o] * k;
                }
            }
        });
        caption(ui, "Centre");
        xyz(ui, "centre", |ui, a| {
            let r = ui.add(egui::DragValue::new(&mut centre[a]).speed(0.01).max_decimals(3));
            let r = tips::hover(r, plain::GIZMO_CENTRE);
            any_editing |= r.has_focus() || r.dragged();
            set_centre |= entered(ui, &r);
        });
        let still = any_editing && !set_size && !set_centre;
        ui.data_mut(|d| d.insert_temp(id, (size, centre, still)));
        if set_size {
            ed.set_gizmo_size(size);
        }
        if set_centre {
            ed.set_gizmo_centre(centre);
        }
    });
}

/// One-tap changes to the whole piece.
fn quick_moves(ui: &mut Ui, ed: &mut Editor) {
    caption(ui, "One tap");
    cells(ui, 3, |c| {
        for (axis, cmd) in [Cmd::GizmoMirrorX, Cmd::GizmoMirrorY, Cmd::GizmoMirrorZ].into_iter().enumerate() {
            if c.button(true, ["Flip X", "Flip Y", "Flip Z"][axis], cmd.what()) {
                ed.mirror_gizmo(axis);
            }
        }
    });
    cells(ui, 2, |c| {
        if c.button(true, "Put on ground", Cmd::GizmoGround.what()) {
            ed.put_on_ground();
        }
        if c.button(true, "To the centre", Cmd::GizmoCenter.what()) {
            ed.center_at_origin();
        }
    });
}

fn snapping(ui: &mut Ui, ed: &mut Editor) {
    crate::widgets::section(ui, "Snap to steps", plain::GIZMO_SNAP, false, |ui| {
        ui.switch(&mut ed.gizmo_snap, "Snap while dragging");
        crate::gimbal_ui::snap_rows(ui, ed);
    });
}

fn pivot(ui: &mut Ui, ed: &mut Editor) {
    let tip = "The point things turn around and grow from, and which way the arrows point";
    crate::widgets::section(ui, "Pivot and arrows", tip, false, |ui| {
        caption(ui, "Turn and scale around");
        let labels: Vec<&str> = PivotChoice::ALL.iter().map(|c| c.label()).collect();
        let cols = columns_for(ui, &labels, 2);
        cells(ui, cols, |c| {
            for choice in PivotChoice::ALL {
                if c.button(true, choice.label(), "Put the middle of the handles there") {
                    ed.set_gizmo_pivot(choice);
                }
            }
        });
        let mut follows = ed.gizmo_pivot_follows;
        if ui
            .switch(&mut follows, "Follow the mask")
            .on_hover_text("On: after each change the pivot moves to the edge of the mask (or the centre of what moves). Off: it stays where it is until you move it or pick a pivot here.")
            .changed()
        {
            ed.set_gizmo_pivot_follows(follows);
        }
        caption(ui, "Arrows point along");
        cells(ui, 2, |c| {
            if c.button(true, "The world", "Red, green and blue along the world X, Y and Z axes") {
                ed.set_gizmo_orientation(Orientation::World);
            }
            if c.button(true, "The screen", "Turn the arrows to match the way you are looking") {
                ed.set_gizmo_orientation(Orientation::View);
            }
        });
        let moved = ed.custom_gizmo_pivot.is_some() || ed.custom_gizmo_rotation.is_some();
        cells(ui, 1, |c| {
            if c.button(moved, "Reset pivot", "Reset the pivot and arrows to the middle of what moves") {
                ed.reset_gizmo_pivot();
            }
        });
    });
}

/// Pivot and axes in Poly Edit.
fn poly_axes(ui: &mut Ui, ed: &mut Editor) {
    crate::widgets::section(ui, "Pivot and arrows", "Which way the arrows point", true, |ui| {
        let labels = ["World", "Align to view", "Along the picked normal"];
        let cols = columns_for(ui, &labels, 2);
        cells(ui, cols, |c| {
            for (label, o) in labels.into_iter().zip([Orientation::World, Orientation::View, Orientation::Normal]) {
                if c.button(true, label, "Turn the arrows this way") {
                    ed.set_gizmo_orientation(o);
                }
            }
            if c.button(ed.poly_gizmo_customized(), "Reset pivot", "Back to the middle of what's picked") {
                ed.poly_reset_gizmo();
            }
        });
        note(ui, "Alt+click a point, edge or face: the pivot snaps to it. Alt+drag a handle moves only the pivot.");
    });
}

fn handle_size(ui: &mut Ui, ed: &mut Editor) {
    row(ui, "Handle size", |ui| {
        let shown = ed.gizmo_scale();
        let current = HANDLE_SCALES
            .iter()
            .find(|(k, _)| (k - shown).abs() < 0.01)
            .map_or_else(|| format!("{shown:.1}×"), |(_, n)| (*n).to_owned());
        // The mouse size is too small for a finger.
        let touch = ed.layout == crate::settings::UiLayout::Touch;
        egui::ComboBox::from_id_salt("gimbal_handle_size").selected_text(current).show_ui(ui, |ui| {
            for (k, name) in HANDLE_SCALES.into_iter().filter(|(k, _)| !touch || *k >= crate::gizmo_ops::TOUCH_SCALE) {
                ui.selectable_value(&mut ed.gizmo_handle_scale, k, name);
            }
        });
    });
}

/// Over the viewport while the settings panel is closed: the modes and Done.
pub(crate) fn viewport_bar(ui: &mut Ui, ed: &mut Editor) {
    let Some(mode) = ed.gizmo else { return };
    for m in MODES {
        let r = ui.add(egui::Button::new(m.label()).selected(mode == m).frame(true));
        if tips::hover(r, tips::gizmo_mode_tip(m)).clicked() {
            ed.gizmo = Some(m);
        }
    }
    if tips::hover(ui.button("Done"), plain::GIZMO_DONE).clicked() {
        ed.gizmo = None;
    }
}
