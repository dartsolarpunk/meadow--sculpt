//! The transform gizmo bar's snapping controls (Snap with separate Move,
//! Rotate and Scale toggles, their steps, decimal places, handle size) and
//! the typed values for several pieces or a picked group.

use crate::editor::Editor;
use crate::gizmo_ops::HANDLE_SCALES;
use crate::tips;
use egui::{Color32, RichText, Ui};

/// "Snap" with its three kind toggles and a menu for the steps.
pub(crate) fn snap_controls(ui: &mut Ui, ed: &mut Editor) {
    tips::hover(ui.toggle_value(&mut ed.gizmo_snap, "Snap"), tips::plain::GIZMO_SNAP);
    if ed.gizmo_snap {
        for (k, (label, tip)) in [
            ("Move", "Snap moves to the move step"),
            ("Rotate", "Snap turns to the angle step"),
            ("Scale", "Snap scaling to the scale step"),
        ]
        .into_iter()
        .enumerate()
        {
            let r = ui.selectable_label(ed.gizmo_snap_kinds[k], RichText::new(label).small());
            if tips::hover(r, tip).clicked() {
                ed.gizmo_snap_kinds[k] = !ed.gizmo_snap_kinds[k];
            }
        }
    }
    ui.menu_button("Steps", |ui| {
        ui.label(RichText::new("Snap steps").strong());
        snap_steps_grid(ui, ed);
    });
}

/// The steps, decimal places and handle size.
pub(crate) fn snap_steps_grid(ui: &mut Ui, ed: &mut Editor) {
    let decimals = ed.gizmo_decimals as usize;
    egui::Grid::new("gimbal_snap_steps").num_columns(3).show(ui, |ui| {
        let s = &mut ed.gizmo_snap_steps;
        ui.checkbox(&mut ed.gizmo_snap_kinds[0], "Move");
        ui.add(egui::DragValue::new(&mut s.step).speed(0.01).range(0.0001..=1000.0).max_decimals(decimals.max(4)))
            .on_hover_text("Move step in scene units: any decimal, e.g. 0.25 or 0.1");
        quick(ui, &mut s.step, &[0.1, 0.25, 0.5, 1.0], "");
        ui.end_row();
        ui.checkbox(&mut ed.gizmo_snap_kinds[1], "Rotate");
        let mut deg = s.angle.to_degrees();
        if ui
            .add(egui::DragValue::new(&mut deg).speed(0.5).range(0.01..=180.0).max_decimals(decimals).suffix("°"))
            .changed()
        {
            s.angle = deg.to_radians();
        }
        let mut d = deg;
        if quick(ui, &mut d, &[5.0, 15.0, 45.0, 90.0], "°") {
            s.angle = d.to_radians();
        }
        ui.end_row();
        ui.checkbox(&mut ed.gizmo_snap_kinds[2], "Scale");
        ui.add(egui::DragValue::new(&mut s.scale).speed(0.005).range(0.0001..=100.0).max_decimals(decimals.max(4)))
            .on_hover_text("Scale step as a factor: 0.1 snaps to 1.0, 1.1, 1.2…");
        quick(ui, &mut s.scale, &[0.05, 0.1, 0.25, 0.5], "");
        ui.end_row();
    });
    ui.horizontal(|ui| {
        ui.label("Decimal places shown");
        ui.add(egui::Slider::new(&mut ed.gizmo_decimals, 0..=6));
    });
    ui.horizontal(|ui| {
        ui.label("Handle size");
        let current = HANDLE_SCALES
            .iter()
            .find(|(k, _)| (k - ed.gizmo_handle_scale).abs() < 0.01)
            .map_or_else(|| format!("{:.1}×", ed.gizmo_handle_scale), |(_, n)| (*n).to_owned());
        egui::ComboBox::from_id_salt("gimbal_handle_size").selected_text(current).show_ui(ui, |ui| {
            for (k, name) in HANDLE_SCALES {
                ui.selectable_value(&mut ed.gizmo_handle_scale, k, name);
            }
        });
    });
    ui.label(RichText::new("Kept in your settings. Hold Shift while dragging to snap everything.").weak().small());
}

/// Small preset buttons for a step; true if one was clicked.
fn quick(ui: &mut Ui, value: &mut f32, presets: &[f32], suffix: &str) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        for &p in presets {
            if ui.small_button(format!("{p}{suffix}")).clicked() {
                *value = p;
                clicked = true;
            }
        }
    });
    clicked
}

const AXIS: [(&str, Color32); 3] = [
    ("X", Color32::from_rgb(230, 80, 80)),
    ("Y", Color32::from_rgb(110, 200, 90)),
    ("Z", Color32::from_rgb(80, 140, 235)),
];

/// Typed values for several pieces or a picked group: move, turn and scale
/// them together about their middle (world axes), applied with Apply or
/// Enter as one undo step.
pub(crate) fn multi_numeric_row(ui: &mut Ui, ed: &mut Editor) {
    let decimals = ed.gizmo_decimals as usize;
    let mut apply = false;
    for (row, label) in ["Move", "Rotate", "Scale"].into_iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(label).weak()).on_hover_text(match row {
                0 => "Move the pieces by this much along the world axes",
                1 => "Turn them by these angles around X, Y and Z (degrees), about their middle",
                _ => "Scale them by these factors about their middle",
            });
            let n = &mut ed.gizmo_numeric;
            let uniform = n.uniform;
            for (a, (axis, color)) in AXIS.into_iter().enumerate() {
                ui.label(RichText::new(axis).color(color).strong());
                let (value, speed, suffix) = match row {
                    0 => (&mut n.offset[a], 0.01, ""),
                    1 => (&mut n.degrees[a], 0.5, "°"),
                    _ => (&mut n.scale[a], 0.01, "×"),
                };
                let r = ui.add(egui::DragValue::new(value).speed(speed).max_decimals(decimals).suffix(suffix));
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    apply = true;
                }
                if row == 2 && uniform && r.changed() {
                    let v = n.scale[a];
                    n.scale = glam::Vec3::splat(v);
                }
            }
            if row == 2 {
                ui.checkbox(&mut n.uniform, "Even").on_hover_text("Scale all three axes together");
            }
        });
    }
    ui.horizontal(|ui| {
        if tips::hover(ui.button("Apply"), "Move, turn and scale the picked pieces by these values (one undo step)")
            .clicked()
        {
            apply = true;
        }
        if ui.button("Clear").clicked() {
            let uniform = ed.gizmo_numeric.uniform;
            ed.gizmo_numeric = crate::gizmo_ops::Numeric { uniform, ..Default::default() };
        }
    });
    if apply {
        ed.set_group_numeric();
    }
}
