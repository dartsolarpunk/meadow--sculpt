//! The transform tool's snapping rows (Move, Rotate and Scale steps, decimal
//! places) and the typed values for several pieces or a picked group.

use crate::editor::Editor;
use crate::panel_kit::{caption, cells, note, row};
use crate::transform_ui::xyz;
use crate::widgets::SwitchExt as _;
use egui::Ui;

/// The three steps, each with an on/off switch and common values, and the
/// decimal places shown.
pub(crate) fn snap_rows(ui: &mut Ui, ed: &mut Editor) {
    let decimals = ed.gizmo_decimals as usize;
    let kinds = [
        ("Move by", "Move step in scene units: any decimal, e.g. 0.25 or 0.1", &[0.1, 0.25, 0.5, 1.0], ""),
        ("Turn by", "Angle step in degrees", &[5.0, 15.0, 45.0, 90.0], "°"),
        ("Scale by", "Scale step as a factor: 0.1 snaps to 1.0, 1.1, 1.2…", &[0.05, 0.1, 0.25, 0.5], ""),
    ];
    for (k, (label, tip, presets, suffix)) in kinds.into_iter().enumerate() {
        ui.switch(&mut ed.gizmo_snap_kinds[k], label).on_hover_text(tip);
        ui.push_id(k, |ui| {
            let s = &mut ed.gizmo_snap_steps;
            let mut value = match k {
                0 => s.step,
                1 => s.angle.to_degrees(),
                _ => s.scale,
            };
            let before = value;
            cells(ui, 5, |c| {
                c.cell(|ui| {
                    let (speed, range) = match k {
                        0 => (0.01, 0.0001..=1000.0),
                        1 => (0.5, 0.01..=180.0),
                        _ => (0.005, 0.0001..=100.0),
                    };
                    let places = if k == 1 { decimals } else { decimals.max(4) };
                    ui.add(
                        egui::DragValue::new(&mut value).speed(speed).range(range).max_decimals(places).suffix(suffix),
                    )
                    .on_hover_text(tip);
                });
                for &p in presets {
                    if c.button(true, &format!("{p}{suffix}"), "Use this step") {
                        value = p;
                    }
                }
            });
            if value != before {
                match k {
                    0 => s.step = value,
                    1 => s.angle = value.to_radians(),
                    _ => s.scale = value,
                }
            }
        });
    }
    row(ui, "Decimals", |ui| ui.add(egui::Slider::new(&mut ed.gizmo_decimals, 0..=6)));
    note(ui, "Kept in your settings. On a keyboard, hold Shift while dragging to snap everything.");
}

/// Typed values for several pieces or a picked group: move, turn and scale
/// them together about their middle (world axes), applied with Apply or
/// Enter as one undo step.
pub(crate) fn multi_numeric_row(ui: &mut Ui, ed: &mut Editor) {
    let decimals = ed.gizmo_decimals as usize;
    let mut apply = false;
    for (kind, (label, tip)) in [
        ("Move by", "Move the pieces by this much along the world axes"),
        ("Turn by", "Turn them by these angles around X, Y and Z (degrees), about their middle"),
        ("Scale by", "Scale them by these factors about their middle"),
    ]
    .into_iter()
    .enumerate()
    {
        caption(ui, label);
        let n = &mut ed.gizmo_numeric;
        xyz(ui, label, |ui, a| {
            let (value, speed, suffix) = match kind {
                0 => (&mut n.offset[a], 0.01, ""),
                1 => (&mut n.degrees[a], 0.5, "°"),
                _ => (&mut n.scale[a], 0.01, "×"),
            };
            let value = egui::DragValue::new(value).speed(speed).max_decimals(decimals).suffix(suffix);
            let r = ui.add(value).on_hover_text(tip);
            apply |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if kind == 2 && n.uniform && r.changed() {
                n.scale = glam::Vec3::splat(n.scale[a]);
            }
        });
    }
    ui.switch(&mut ed.gizmo_numeric.uniform, "Keep proportions").on_hover_text("Scale all three axes together");
    cells(ui, 2, |c| {
        apply |= c.button(true, "Apply", "Move, turn and scale the picked pieces by these values (one undo step)");
        if c.button(true, "Clear", "Back to no change") {
            let uniform = ed.gizmo_numeric.uniform;
            ed.gizmo_numeric = crate::gizmo_ops::Numeric { uniform, ..Default::default() };
        }
    });
    if apply {
        ed.set_group_numeric();
    }
}
