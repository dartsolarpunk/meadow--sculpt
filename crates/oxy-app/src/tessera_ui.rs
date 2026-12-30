//! The Tessera window: Projection Remesh and Boolean Projection
//! (`oxy_topo::tessera`), each run off the UI thread as one undo step.
//!
//! Ported from Tessera Projection by its author; licensed for Meadow
//! Sculpt under LICENSE-MEADOW: the settings and their defaults follow the
//! add-on's Remesh tab; the window itself is Meadow Sculpt's own.

use crate::editor::{Editor, JobResult};
use egui::{RichText, Slider};
use oxy_topo::tessera::{
    BoolOp, BooleanProjectionSettings, ProjectionRemeshSettings, SymmetryMode, SymmetrySide, boolean_projection_with,
    projection_remesh_with,
};
use std::sync::{Arc, Mutex};

const REMESH_TIP: &str = "Quad remesh that projects the piece against itself: triangles are paired into quads, \
     vertices gather at creases and tight curves, and every vertex is put back on the original surface. \
     One undo step.";
const BOOLEAN_TIP: &str = "Boolean through a volume, then every vertex is projected back onto the exact surfaces \
     and the seam onto the line where they cross, so edges stay crisp. One undo step.";

/// Window state and the settings it edits.
pub(crate) struct Panel {
    pub open: bool,
    pub remesh: ProjectionRemeshSettings,
    pub boolean: BooleanProjectionSettings,
    /// The other piece of a Boolean Projection.
    pub with: Option<u64>,
    /// Keep the other piece instead of using it up.
    pub keep_tool: bool,
    /// Summary of the last finished run, written by the job.
    pub last: Arc<Mutex<Option<String>>>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            open: false,
            remesh: ProjectionRemeshSettings::default(),
            boolean: BooleanProjectionSettings::default(),
            with: None,
            keep_tool: false,
            last: Arc::new(Mutex::new(None)),
        }
    }
}

pub(crate) fn open(ed: &mut Editor) {
    ed.tessera.open = true;
}

/// Open the window with `with` picked as the other Boolean piece.
pub(crate) fn open_boolean(ed: &mut Editor, with: u64) {
    ed.tessera.with = Some(with);
    ed.tessera.open = true;
}

/// Quads the current settings aim for on the active piece.
fn predicted_quads(ed: &Editor) -> Option<usize> {
    let piece = ed.scene.try_active()?;
    let s = &ed.tessera.remesh;
    let base = piece.mesh.triangle_count() as f32 / 2.0;
    Some(if s.target_quads > 0 { s.target_quads } else { (base * s.resolution.clamp(0.01, 12.0)).round() as usize })
}

/// Start Projection Remesh on the active piece. Returns whether a job started.
pub(crate) fn start_projection_remesh(ed: &mut Editor) -> bool {
    if !ed.need_piece() {
        return false;
    }
    if ed.job_blocks_active() || ed.job.is_some() {
        ed.status = "Wait for the running operation to finish first".into();
        return false;
    }
    let mesh = ed.scene.active().mesh.clone();
    let settings = ed.tessera.remesh.clone();
    let last = ed.tessera.last.clone();
    let label = format!("Projection Remesh (x{:.2})", settings.resolution);
    ed.start_job(label, Vec::new(), move || {
        let (out, report) = projection_remesh_with(&mesh, &settings, &oxy_topo::tessera::no_progress)
            .map_err(|e| format!("Projection Remesh: {e}"))?;
        if let Ok(mut l) = last.lock() {
            *l = Some(report.summary());
        }
        Ok(JobResult::Mesh(out))
    });
    true
}

/// Start Boolean Projection of the active piece with `tool`. The tool
/// piece is used up unless `keep_tool`. Returns whether a job started.
pub(crate) fn start_boolean_projection(ed: &mut Editor, tool: u64, op: BoolOp) -> bool {
    if !ed.need_piece() {
        return false;
    }
    if ed.job_blocks_active() || ed.job.is_some() {
        ed.status = "Wait for the running operation to finish first".into();
        return false;
    }
    let active = ed.scene.active().id;
    if active == tool {
        ed.status = "Pick another piece to combine with".into();
        return false;
    }
    let Some(tool_piece) = ed.scene.pieces.iter().find(|p| p.id == tool) else {
        ed.status = "Tool piece not found".into();
        return false;
    };
    let a = ed.scene.active().mesh.clone();
    let b = tool_piece.mesh.clone();
    let name = tool_piece.name.clone();
    let settings = ed.tessera.boolean.clone();
    let settings = BooleanProjectionSettings { remesh: ed.tessera.remesh.clone(), ..settings };
    let consumed = if ed.tessera.keep_tool { Vec::new() } else { vec![tool] };
    let last = ed.tessera.last.clone();
    let verb = match op {
        BoolOp::Union => "add",
        BoolOp::Difference => "subtract",
        BoolOp::Intersection => "keep the overlap with",
    };
    ed.start_job(format!("Boolean Projection: {verb} {name}"), consumed, move || {
        let (out, report) = boolean_projection_with(&a, &b, op, &settings, &oxy_topo::tessera::no_progress)
            .map_err(|e| format!("Boolean Projection: {e}"))?;
        if let Ok(mut l) = last.lock() {
            *l = Some(report.summary());
        }
        Ok(JobResult::Mesh(out))
    });
    true
}

/// Menu entries next to the other remesh tools.
pub(crate) fn menu_entries(ui: &mut egui::Ui, ed: &mut Editor, busy: bool) {
    if crate::tips::hover(ui.add_enabled(!busy, egui::Button::new("Projection Remesh (Tessera)…")), REMESH_TIP)
        .clicked()
    {
        open(ed);
    }
}

fn degrees(ui: &mut egui::Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, tip: &str) {
    ui.horizontal(|ui| {
        ui.label(label);
        crate::tips::hover(ui.add(crate::widgets::Bar(Slider::new(v, range).suffix("°"))), tip);
    });
}

fn remesh_settings(ui: &mut egui::Ui, s: &mut ProjectionRemeshSettings, predicted: Option<usize>) {
    ui.horizontal(|ui| {
        ui.label("Resolution");
        crate::tips::hover(
            ui.add(crate::widgets::Bar(Slider::new(&mut s.resolution, 0.01..=12.0).logarithmic(true).prefix("x"))),
            "Output size compared with the piece: 1 pairs its triangles into quads, below 1 reduces, above 1 adds detail.",
        );
    });
    if let Some(q) = predicted {
        ui.label(RichText::new(format!("About {q} quads")).weak().small());
    }
    ui.horizontal(|ui| {
        let mut auto = s.crease_angle.is_none();
        if crate::tips::hover(
            ui.checkbox(&mut auto, "Auto crease angle"),
            "Pick the crease angle from the piece's own folds.",
        )
        .changed()
        {
            s.crease_angle = if auto { None } else { Some(25.0) };
        }
        if let Some(a) = &mut s.crease_angle {
            crate::tips::hover(
                ui.add(crate::widgets::Bar(Slider::new(a, 5.0..=60.0).suffix("°"))),
                "Folds sharper than this count as creases and draw vertices toward them.",
            );
        }
    });
    degrees(ui, "Sharp edges", &mut s.sharp_angle, 20.0..=120.0, "Edges turning more than this are kept exactly.");
    ui.horizontal(|ui| {
        ui.label("Crease pull");
        crate::tips::hover(
            ui.add(crate::widgets::Bar(Slider::new(&mut s.crease_density, 0.0..=12.0))),
            "How strongly vertices gather at creases, small features and tight curves (0: even spacing).",
        );
    });
    ui.horizontal(|ui| {
        ui.label("Relax steps");
        crate::tips::hover(
            ui.add(crate::widgets::Bar(Slider::new(&mut s.relax_iterations, 0..=40))),
            "Relaxation passes; each puts every vertex back on the surface.",
        );
    });
    ui.horizontal_wrapped(|ui| {
        crate::tips::hover(
            ui.checkbox(&mut s.preserve_sharp, "Keep sharp edges"),
            "Never join or move across sharp edges.",
        );
        crate::tips::hover(ui.checkbox(&mut s.preserve_boundary, "Keep open borders"), "Border vertices stay put.");
        crate::tips::hover(
            ui.checkbox(&mut s.all_quads, "All quads"),
            "Leave no triangles (adds one subdivision step).",
        );
    });
    ui.horizontal(|ui| {
        ui.label("Symmetry");
        egui::ComboBox::from_id_salt("tessera_symmetry")
            .selected_text(match s.symmetry {
                SymmetryMode::Off => "Off",
                SymmetryMode::Auto => "Find mirror plane",
                SymmetryMode::X => "Across X",
                SymmetryMode::Y => "Across Y",
                SymmetryMode::Z => "Across Z",
            })
            .show_ui(ui, |ui| {
                for (m, n) in [
                    (SymmetryMode::Off, "Off"),
                    (SymmetryMode::Auto, "Find mirror plane"),
                    (SymmetryMode::X, "Across X"),
                    (SymmetryMode::Y, "Across Y"),
                    (SymmetryMode::Z, "Across Z"),
                ] {
                    ui.selectable_value(&mut s.symmetry, m, n);
                }
            });
    });
    if s.symmetry != SymmetryMode::Off {
        ui.horizontal(|ui| {
            ui.label("Trust");
            for (side, n) in [
                (SymmetrySide::Auto, "More detailed side"),
                (SymmetrySide::Positive, "+ side"),
                (SymmetrySide::Negative, "− side"),
                (SymmetrySide::Average, "Average"),
            ] {
                ui.selectable_value(&mut s.symmetrize_side, side, n);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Strength");
            ui.add(crate::widgets::Bar(Slider::new(&mut s.symmetrize_strength, 0.0..=1.0)));
        });
    }
}

/// The Tessera window.
pub(crate) fn window(ctx: &egui::Context, ed: &mut Editor) {
    if !ed.tessera.open {
        return;
    }
    let mut open = true;
    let busy = ed.job.is_some();
    let predicted = predicted_quads(ed);
    let active = ed.scene.try_active().map(|p| p.id);
    let others: Vec<(u64, String)> =
        ed.scene.pieces.iter().filter(|p| Some(p.id) != active).map(|p| (p.id, p.name.clone())).collect();
    let mut remesh_now = false;
    let mut boolean_now = None;
    egui::Window::new("Tessera").open(&mut open).resizable(false).show(ctx, |ui| {
        ui.label(RichText::new("Projection Remesh").strong());
        remesh_settings(ui, &mut ed.tessera.remesh, predicted);
        if crate::tips::hover(
            ui.add_enabled(!busy && active.is_some(), egui::Button::new("Projection Remesh")),
            REMESH_TIP,
        )
        .clicked()
        {
            remesh_now = true;
        }
        ui.separator();
        ui.label(RichText::new("Boolean Projection").strong());
        if others.is_empty() {
            ui.label(RichText::new("Add a second piece to combine with").weak());
        } else {
            let with = ed.tessera.with.filter(|id| others.iter().any(|(o, _)| o == id)).unwrap_or(others[0].0);
            ed.tessera.with = Some(with);
            let name = others.iter().find(|(id, _)| *id == with).map_or("", |(_, n)| n.as_str()).to_string();
            ui.horizontal(|ui| {
                ui.label("With");
                egui::ComboBox::from_id_salt("tessera_with").selected_text(name).show_ui(ui, |ui| {
                    for (id, n) in &others {
                        if ui.selectable_label(*id == with, n).clicked() {
                            ed.tessera.with = Some(*id);
                        }
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label("Voxels");
                crate::tips::hover(
                    ui.add(crate::widgets::Bar(Slider::new(&mut ed.tessera.boolean.voxel_resolution, 32..=512))),
                    "Volume resolution along the longest side; the projection makes the surface exact anyway.",
                );
            });
            ui.horizontal_wrapped(|ui| {
                crate::tips::hover(
                    ui.checkbox(&mut ed.tessera.boolean.retessellate, "Retessellate"),
                    "Run Projection Remesh (settings above) on the result.",
                );
                crate::tips::hover(ui.checkbox(&mut ed.tessera.keep_tool, "Keep the other piece"), "Don't use it up.");
            });
            ui.horizontal(|ui| {
                for (label, op) in
                    [("Add", BoolOp::Union), ("Subtract", BoolOp::Difference), ("Overlap", BoolOp::Intersection)]
                {
                    if crate::tips::hover(
                        ui.add_enabled(!busy && active.is_some(), egui::Button::new(label)),
                        BOOLEAN_TIP,
                    )
                    .clicked()
                    {
                        boolean_now = Some((with, op));
                    }
                }
            });
        }
        if let Some(last) = ed.tessera.last.lock().ok().and_then(|l| l.clone()) {
            ui.separator();
            ui.label(RichText::new(last).weak().small());
        }
    });
    if !open {
        ed.tessera.open = false;
    }
    if remesh_now {
        start_projection_remesh(ed);
    }
    if let Some((with, op)) = boolean_now {
        start_boolean_projection(ed, with, op);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_doc::{Piece, Scene};
    use oxy_mesh::{Mesh, primitives};
    use std::time::{Duration, Instant};

    fn wait(e: &mut Editor) {
        let deadline = Instant::now() + Duration::from_secs(120);
        while e.job.is_some() && Instant::now() < deadline {
            e.poll_job();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(e.job.is_none(), "job did not finish");
    }

    #[test]
    fn projection_remesh_replaces_the_piece_in_one_undo_step() {
        let mut e = Editor::for_tests();
        let before = e.scene.active().mesh.triangle_count();
        assert!(start_projection_remesh(&mut e));
        wait(&mut e);
        let m = &e.scene.active().mesh;
        assert!(m.quad_count() * 2 > before * 8 / 10, "mostly quads: {} of {before}", m.quad_count());
        assert!(e.tessera.last.lock().unwrap().as_ref().is_some_and(|s| s.contains("quads")));
        let after_version = m.topology_version();
        e.undo();
        assert_ne!(e.scene.active().mesh.topology_version(), after_version, "undo brings the old mesh back");
        assert_eq!(e.scene.active().mesh.triangle_count(), before);
    }

    #[test]
    fn boolean_projection_uses_up_the_tool_and_undoes_in_one_step() {
        let mut e = Editor::for_tests();
        let mut d = primitives::icosphere(4, 0.6).to_data();
        d.positions.iter_mut().for_each(|p| p.x += 0.8);
        let mut scene = Scene::new(Piece::new("Ball", primitives::icosphere(4, 1.0)));
        scene.pieces.push(Piece::new("Bite", Mesh::from_data(d)));
        e.replace_document(scene, None);
        e.scene.set_active(0);
        e.tessera.boolean.voxel_resolution = 64;
        let tool = e.scene.pieces[1].id;
        let before = e.scene.active().mesh.bounds();
        assert!(start_boolean_projection(&mut e, tool, BoolOp::Difference));
        wait(&mut e);
        assert_eq!(e.scene.pieces.len(), 1, "the other piece is used up");
        let after = e.scene.active().mesh.bounds();
        assert!(after.max.x < before.max.x - 0.05, "the bite is taken out: {after:?}");
        e.undo();
        assert_eq!(e.scene.pieces.len(), 2, "undo brings both pieces back");
        // Combining a piece with itself is refused.
        let me = e.scene.active().id;
        assert!(!start_boolean_projection(&mut e, me, BoolOp::Union));
    }
}
