//! Drape garment: the quick way to simulate a piece as cloth (Tessera's XPBD solver, crate
//! `meadow-sim`) falling onto the other pieces.
//!
//! It is a front end to the scene's physics (Physics & animation), so there is one set of
//! settings, not two. The window edits the garment's cloth role (fabric, stiffness, friction,
//! pins, thickness), which pieces are the bodies it collides with (their roles, Collider or
//! None) and the scene's frame range, quality, gravity, wind and floor. Simulate writes those
//! settings (one undo step, if they changed) and bakes the range into the timeline cache as a
//! background job (`Editor::physics_bake`): the viewport follows the bake, then shows the last
//! frame, and the play bar plays and scrubs it. Apply keeps the frame on screen (the last one if
//! the playhead is at the start) as the garment's shape, as one undo step. Changing anything
//! afterwards, here or in Physics & animation, marks the bake out of date and shows Rebake.
//! Baking and playback never make undo steps. A dense garment bakes through a decimated proxy
//! (`physics_anim::PROXY_ABOVE`).

use crate::editor::{Drag, Editor};
use crate::physics_anim::{PROXY_ABOVE, can_be};
use crate::physics_ui::{axis_combo, bake_button, cloth_role_ui};
use crate::widgets::SwitchExt as _;
use glam::Vec3;
use oxy_doc::Piece;
use oxy_doc::physics::{ClothRole, FRAME_RATES, Physics, Role};
use std::collections::BTreeSet;
use std::time::Duration;

/// The open Drape garment window: which piece is the garment, in which document.
pub(crate) struct Session {
    document: u64,
    pub piece: u64,
}

fn body_candidate(piece: &Piece, garment: u64) -> bool {
    piece.id != garment && piece.visible && piece.mesh.triangle_count() > 0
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
        let Some(piece) = self.scene.try_active() else {
            self.status = "Select the garment piece to drape.".into();
            return;
        };
        if !piece.visible || !can_be(piece, Role::Cloth(ClothRole::default())) {
            self.status = "Drape needs a visible, editable mesh without subdivision levels.".into();
            return;
        }
        let session = Session { document: self.id, piece: piece.id };
        self.cloth_cancel();
        self.drape = Some(session);
        // The drape plays on the timeline.
        self.timeline.show_bar = true;
        self.timeline.collapsed = false;
        let p = self.physics();
        if self.timeline.frame < p.start || self.timeline.frame > p.end {
            self.timeline.frame = p.start;
        }
        self.status = "Drape garment: Simulate bakes the active piece as cloth onto the timeline.".into();
    }

    /// The settings a drape of the garment uses: the scene's physics (with the wind off for a
    /// scene that has none yet), with the garment as cloth.
    pub(crate) fn drape_physics(&self) -> Option<Physics<u64>> {
        let session = self.drape.as_ref()?;
        let mut p = self.scene.physics.clone().unwrap_or_else(|| Physics { wind: false, ..Default::default() });
        if !matches!(p.role_of(session.piece), Role::Cloth(_)) {
            p.set_role(session.piece, Role::Cloth(ClothRole::default()));
        }
        Some(p)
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

    /// The lowest point of the garment and its bodies along `up`, for a floor under everything.
    fn drape_lowest(&self, p: &Physics<u64>, up: Vec3) -> Option<f32> {
        let garment = self.drape.as_ref()?.piece;
        self.scene
            .pieces
            .iter()
            .filter(|piece| piece.id == garment || (body_candidate(piece, garment) && is_body(p.role_of(piece.id))))
            .flat_map(|piece| piece.mesh.positions.iter())
            .map(|v| v.dot(up))
            .reduce(f32::min)
    }

    /// Screenshot scene (`--demo` with `MEADOW_DEMO_DRAPE=window|result|stale`): a cloth sheet
    /// above a sphere with the Drape window open; with `result` it is simulated onto the
    /// timeline, and with `stale` a setting was then changed, so Rebake shows.
    pub(crate) fn demo_drape(&mut self, mode: &str) {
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

/// The Drape garment window.
pub(crate) fn window(ctx: &egui::Context, ed: &mut Editor) {
    let baking = ed.drape_poll();
    if baking {
        ctx.request_repaint_after(Duration::from_millis(50));
    }
    let Some(session) = ed.drape.as_ref() else { return };
    let garment = session.piece;
    let Some(view) = ed.drape_physics() else { return };
    let Role::Cloth(before) = view.role_of(garment) else { return };
    let mut p = view.clone();
    let mut role = before;
    let piece = ed.scene.get(garment);
    let name = piece.map_or_else(|| "?".to_owned(), |p| p.name.clone());
    let vertices = piece.map_or(0, |p| p.mesh.vertex_count());
    let groups: Vec<u32> = piece
        .map(|p| p.mesh.groups().iter().copied().collect::<BTreeSet<_>>().into_iter().take(64).collect())
        .unwrap_or_default();
    let others: Vec<(u64, String, Role)> = ed
        .scene
        .pieces
        .iter()
        .filter(|piece| body_candidate(piece, garment))
        .map(|piece| (piece.id, piece.name.clone(), view.role_of(piece.id)))
        .collect();
    let was_single = !others.iter().any(|(_, _, r)| is_body(*r));
    let mut single = was_single;
    let mut ticks: Vec<(u64, bool)> = others.iter().map(|(id, _, r)| (*id, is_body(*r))).collect();
    let progress = ed.physics_baking();
    let baked = ed.anim_baked(garment);
    let stale = ed.physics_stale_reason();
    let frame = ed.timeline.frame;
    let dragging = ctx.input(|i| i.pointer.any_down());
    let (mut open, mut run, mut apply, mut close, mut stop, mut settings) = (true, false, false, false, false, false);
    let mut floor_on = false;
    egui::Window::new("Drape garment")
        .open(&mut open)
        .default_pos(crate::ui::tool_window_pos(ctx, ed))
        .max_height(crate::ui::tool_window_max_height(ctx, ed))
        .default_height(crate::ui::tool_window_max_height(ctx, ed))
        .default_width(340.0)
        .min_width(290.0)
        .resizable(true)
        .show(ctx, |ui| {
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
                if baked && stale.is_none() {
                    ui.weak("Baked on the timeline: play or scrub it, then Apply a frame. Change anything and Rebake.");
                } else if stale.is_some() {
                    ui.weak("Settings changed since the bake: Rebake to see them.");
                }
                ui.horizontal_wrapped(|ui| {
                    if baked || stale.is_some() {
                        run = bake_button(ui, ed, 24.0);
                    } else {
                        run = ui
                            .add(egui::Button::new(egui::RichText::new("Simulate").strong()))
                            .on_hover_text("Bake the garment's fall over the frame range onto the timeline")
                            .clicked();
                    }
                    let shown = ed.live_cache().map_or(frame, |c| if frame > c.start { frame } else { c.end });
                    apply = ui
                        .add_enabled(baked && stale.is_none(), egui::Button::new(format!("Apply frame {shown}")))
                        .on_hover_text("Keep this frame as the garment's shape (one undo step)")
                        .clicked();
                    close = ui.button("Close").clicked();
                });
            });
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                ui.add_enabled_ui(progress.is_none(), |ui| {
                    ui.label(format!("Garment: {name} ({vertices} vertices)"));
                    if vertices > PROXY_ABOVE {
                        ui.weak("Dense garment: simulated on a lighter proxy, then carried back to every vertex.");
                    }
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut single, false, "Drape on pieces");
                        ui.radio_value(&mut single, true, "Single piece");
                    });
                    if !single {
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Bodies");
                            let summary = format!("{} ticked", ticks.iter().filter(|(_, on)| *on).count());
                            egui::ComboBox::from_id_salt("drape_bodies")
                                .selected_text(summary)
                                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                                .show_ui(ui, |ui| {
                                    if others.is_empty() {
                                        ui.label("No other visible pieces");
                                    }
                                    for ((id, name, r), (_, on)) in others.iter().zip(&mut ticks) {
                                        // Hair hosts are always bodies; other cloth never is.
                                        let fixed = matches!(r, Role::Hair(_) | Role::Cloth(_));
                                        let label = match r {
                                            Role::Cloth(_) => format!("{name} (cloth)"),
                                            Role::Hair(_) => format!("{name} (hair)"),
                                            _ => name.clone(),
                                        };
                                        ui.push_id(id, |ui| {
                                            ui.add_enabled(!fixed, crate::widgets::Switch::new(on, label))
                                        });
                                    }
                                });
                        });
                    }
                    egui::CollapsingHeader::new("Cloth").default_open(true).show(ui, |ui| {
                        cloth_role_ui(ui, &mut role, &groups);
                    });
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
    if role != before {
        p.set_role(garment, Role::Cloth(role));
    }
    if single != was_single {
        for (_, on) in &mut ticks {
            *on = !single;
        }
    }
    for ((id, _, r), (_, on)) in others.iter().zip(&ticks) {
        if matches!(r, Role::Collider | Role::None) && *on != is_body(*r) {
            p.set_role(*id, if *on { Role::Collider } else { Role::None });
        }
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
    if stop {
        ed.physics_stop_bake();
    }
    if close || !open {
        ed.drape_cancel();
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
