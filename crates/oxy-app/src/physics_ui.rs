//! The play bar over the viewport and the Physics & animation window (see `physics_anim`).

use crate::editor::Editor;
use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use glam::Vec3;
use meadow_sim::Preset;
use oxy_doc::physics::{ClothRole, FRAME_RATES, HairRole, Physics, Role, WindZone};
use std::time::{Duration, Instant};

/// The Bake / Rebake button shared by the play bar, this window and Drape garment. When the
/// bake is out of date it says why and stands out, so rebaking after a change is one tap.
/// Returns whether it was clicked.
pub(crate) fn bake_button(ui: &mut Ui, ed: &Editor, height: f32) -> bool {
    let stale = ed.physics_stale_reason();
    let baked = ed.timeline.cache.as_ref().is_some_and(|c| c.end > c.start);
    let label = if baked { "Rebake" } else { "Bake" };
    let mut clicked = false;
    if let Some(reason) = stale {
        let warn = ui.visuals().warn_fg_color;
        egui::Frame::new()
            .fill(warn.gamma_multiply(0.18))
            .stroke(Stroke::new(1.0, warn))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::symmetric(6, 2))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(warn, format!("{reason} —"));
                    let button = egui::Button::new(egui::RichText::new(label).strong().color(Color32::BLACK))
                        .fill(warn)
                        .min_size(vec2(0.0, height));
                    clicked = ui
                        .add(button)
                        .on_hover_text("The settings or pieces changed since the bake: simulate the range again")
                        .clicked();
                });
            });
    } else {
        clicked = ui
            .add(egui::Button::new(label).min_size(vec2(0.0, height)))
            .on_hover_text("Simulate the frame range (off the UI thread); then play or scrub it")
            .clicked();
    }
    clicked
}

/// Fabric presets, stiffness, friction, pins, thickness and self-collision of a cloth role: the
/// same controls in Physics & animation and Drape garment. `groups` are the piece's face groups.
/// Returns whether anything changed.
pub(crate) fn cloth_role_ui(ui: &mut Ui, c: &mut ClothRole, groups: &[u32]) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.label("Fabric");
        for (i, preset) in Preset::ALL.into_iter().enumerate() {
            if ui.selectable_label(c.preset == i as u8, preset.label()).clicked() {
                // A preset comes with its own stiffness and friction.
                *c = ClothRole { preset: i as u8, friction: None, stiffness: None, ..*c };
                changed = true;
            }
        }
    });
    let fabric = Preset::ALL[usize::from(c.preset.min(4))].fabric();
    egui::Grid::new("cloth_role_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label("Stiffness");
        let mut k = c.stiffness.unwrap_or(1.0);
        let r = ui
            .add(egui::Slider::new(&mut k, 0.1..=10.0).logarithmic(true).custom_formatter(|v, _| format!("{v:.2}×")))
            .on_hover_text("Stretch and bend stiffness, as a multiple of the fabric's.");
        if r.changed() {
            c.stiffness = ((k - 1.0).abs() > 1e-3).then_some(k);
            changed = true;
        }
        ui.end_row();
        ui.label("Friction");
        let mut fr = c.friction.unwrap_or(fabric.friction);
        let r = ui
            .add(egui::Slider::new(&mut fr, 0.0..=1.0))
            .on_hover_text("0 slides freely over the bodies, 1 sticks where it lands.");
        if r.changed() {
            c.friction = Some(fr);
            changed = true;
        }
        ui.end_row();
        ui.label("Thickness");
        let mut auto = c.thickness <= 0.0;
        ui.horizontal(|ui| {
            if ui.checkbox(&mut auto, "Auto").on_hover_text("About 1% of the piece's size.").changed() {
                c.thickness = if auto { 0.0 } else { 0.01 };
                changed = true;
            }
            if !auto {
                changed |= ui
                    .add(egui::DragValue::new(&mut c.thickness).range(1e-4..=10.0).speed(0.0005))
                    .on_hover_text("Gap kept between the cloth and the bodies, in scene units.")
                    .changed();
            }
        });
        ui.end_row();
    });
    if c.friction.is_some() || c.stiffness.is_some() {
        ui.horizontal(|ui| {
            ui.weak(format!("Custom {}", Preset::ALL[usize::from(c.preset.min(4))].label()));
            if ui.small_button("Reset to fabric").clicked() {
                c.friction = None;
                c.stiffness = None;
                changed = true;
            }
        });
    }
    changed |= ui.checkbox(&mut c.pin_mask, "Pin masked vertices").changed();
    let mut above = c.pin_above.is_some();
    let mut height = c.pin_above.unwrap_or(0.95);
    ui.horizontal(|ui| {
        changed |= ui.checkbox(&mut above, "Pin above").changed();
        changed |= ui
            .add_enabled(
                above,
                egui::Slider::new(&mut height, 0.0..=1.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
            )
            .on_hover_text("Pin every vertex above this fraction of the piece's height.")
            .changed();
        ui.label("of height");
    });
    c.pin_above = above.then_some(height);
    if groups.len() > 1 {
        ui.horizontal(|ui| {
            ui.label("Pin face group");
            let text = c.pin_group.map_or_else(|| "None".into(), |g| format!("Group {g}"));
            egui::ComboBox::from_id_salt("pin_group").selected_text(text).show_ui(ui, |ui| {
                changed |= ui.selectable_value(&mut c.pin_group, None, "None").changed();
                for &g in groups {
                    changed |= ui.selectable_value(&mut c.pin_group, Some(g), format!("Group {g}")).changed();
                }
            });
        });
    }
    changed |= ui
        .checkbox(&mut c.self_collision, "Self-collision")
        .on_hover_text("Keep folds from passing through each other (slower).")
        .changed();
    changed
}

/// Everything physics draws each frame: keeps playback going, then the window and the bar.
pub(crate) fn show(ctx: &egui::Context, ed: &mut Editor) {
    let busy = ed.anim_poll(Instant::now());
    if busy {
        let fps = f32::from(ed.physics().fps.max(1));
        ctx.request_repaint_after(Duration::from_secs_f32(if ed.timeline.playing { 0.5 / fps } else { 0.1 }));
    }
    // Hide UI hides the window and the bar too; playback carries on.
    if ed.timeline.show_panel && ed.show_panels {
        window(ctx, ed);
    }
    if ed.timeline.show_bar && ed.show_panels {
        play_bar(ctx, ed);
    }
    if !ctx.input(|i| i.pointer.any_down()) {
        ed.physics_commit_edit();
    }
}

#[derive(Clone, Copy)]
enum Icon {
    First,
    Back,
    Play,
    Pause,
    Forward,
    Last,
    Loop,
    Stop,
    Gear,
    Collapse,
    Expand,
}

/// A square button with a painted icon (no font glyphs needed).
fn icon_button(ui: &mut Ui, icon: Icon, on: bool, size: f32, tip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let v = ui.visuals();
    let accent = v.selection.stroke.color;
    let fill = if response.is_pointer_button_down_on() {
        v.widgets.active.weak_bg_fill
    } else if response.hovered() {
        v.widgets.hovered.weak_bg_fill
    } else if on {
        v.selection.bg_fill.gamma_multiply(0.5)
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    painter.rect(rect, CornerRadius::same(6), fill, Stroke::NONE, StrokeKind::Inside);
    let color = if on { accent } else { v.text_color() };
    let c = rect.center();
    let s = size * 0.22;
    let tri = |dir: f32, x: f32| {
        vec![
            pos2(c.x + x - dir * s * 0.8, c.y - s),
            pos2(c.x + x + dir * s * 0.8, c.y),
            pos2(c.x + x - dir * s * 0.8, c.y + s),
        ]
    };
    let fill_poly = |pts: Vec<Pos2>| painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
    let bar = |x: f32| {
        painter.rect_filled(
            Rect::from_center_size(pos2(c.x + x, c.y), vec2(s * 0.45, s * 2.0)),
            CornerRadius::same(1),
            color,
        )
    };
    match icon {
        Icon::Play => {
            fill_poly(tri(1.0, s * 0.15));
        }
        Icon::Pause => {
            bar(-s * 0.45);
            bar(s * 0.45);
        }
        Icon::Back => {
            bar(-s * 0.75);
            fill_poly(tri(-1.0, s * 0.25));
        }
        Icon::Forward => {
            fill_poly(tri(1.0, -s * 0.25));
            bar(s * 0.75);
        }
        Icon::First => {
            bar(-s * 1.0);
            fill_poly(tri(-1.0, -s * 0.05));
            fill_poly(tri(-1.0, s * 0.85));
        }
        Icon::Last => {
            fill_poly(tri(1.0, -s * 0.85));
            fill_poly(tri(1.0, s * 0.05));
            bar(s * 1.0);
        }
        Icon::Stop => {
            painter.rect_filled(Rect::from_center_size(c, vec2(s * 1.7, s * 1.7)), CornerRadius::same(2), color);
        }
        Icon::Loop => {
            let stroke = Stroke::new(1.8, color);
            let r = s * 1.05;
            let pts: Vec<Pos2> = (0..=22)
                .map(|i| {
                    let a = 0.35 + i as f32 / 22.0 * (std::f32::consts::TAU - 0.9);
                    c + vec2(a.cos(), a.sin()) * r
                })
                .collect();
            let tip = *pts.last().unwrap();
            painter.add(egui::Shape::line(pts, stroke));
            fill_poly(vec![
                tip + vec2(-s * 0.55, -s * 0.15),
                tip + vec2(s * 0.45, -s * 0.35),
                tip + vec2(0.0, s * 0.55),
            ]);
        }
        Icon::Gear => {
            let stroke = Stroke::new(1.8, color);
            painter.circle_stroke(c, s * 0.7, stroke);
            for i in 0..8 {
                let a = i as f32 / 8.0 * std::f32::consts::TAU;
                let d = vec2(a.cos(), a.sin());
                painter.line_segment([c + d * s * 0.95, c + d * s * 1.35], Stroke::new(2.4, color));
            }
        }
        Icon::Collapse | Icon::Expand => {
            let dir = if matches!(icon, Icon::Collapse) { 1.0 } else { -1.0 };
            let stroke = Stroke::new(2.0, color);
            painter.line_segment([c + vec2(-s, -dir * s * 0.5), c + vec2(0.0, dir * s * 0.5)], stroke);
            painter.line_segment([c + vec2(0.0, dir * s * 0.5), c + vec2(s, -dir * s * 0.5)], stroke);
        }
    }
    response.on_hover_text(tip)
}

/// The viewport rectangle in points.
fn viewport(ed: &Editor) -> Rect {
    let [x, y, w, h] = ed.canvas_full;
    let ppp = ed.pixels_per_point.max(0.1);
    Rect::from_min_size(pos2(x / ppp, y / ppp), vec2(w / ppp, h / ppp))
}

/// The slim play bar docked at the bottom of the viewport: transport, frame, a scrub track
/// showing the baked range, the range, Bake and Apply.
fn play_bar(ctx: &egui::Context, ed: &mut Editor) {
    let canvas = viewport(ed);
    if canvas.width() < 120.0 || canvas.height() < 120.0 {
        return;
    }
    let touch = crate::ui::slim_touch(ed) || ed.layout == crate::settings::UiLayout::Touch;
    let button = if touch { 34.0 } else { 26.0 };
    // Along the bottom edge, level with the Hide UI button in the bottom-left corner and
    // clear of it; the right edge of the viewport has the view tools column.
    use crate::ui::{HIDE_BUTTON, OVERLAY_GAP, OVERLAY_MARGIN};
    let left = canvas.min.x + OVERLAY_MARGIN + HIDE_BUTTON + OVERLAY_GAP;
    let bottom = canvas.max.y - OVERLAY_MARGIN;
    let right = canvas.max.x - 56.0;
    let width = (right - left).min(980.0);
    let x = left + ((right - left) - width) * 0.5;
    let id = egui::Id::unique("physics_play_bar");
    if ed.timeline.collapsed {
        egui::Area::new(id)
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(pos2(x + width * 0.5, bottom))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).corner_radius(CornerRadius::same(12)).inner_margin(4).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if icon_button(ui, Icon::Expand, false, button, "Show the timeline").clicked() {
                            ed.timeline.collapsed = false;
                        }
                        let playing = ed.timeline.playing;
                        if icon_button(
                            ui,
                            if playing { Icon::Pause } else { Icon::Play },
                            false,
                            button,
                            "Play / pause",
                        )
                        .clicked()
                        {
                            if playing { ed.anim_pause() } else { ed.anim_play() }
                        }
                        ui.label(format!("{}", ed.timeline.frame));
                        live_switch(ui, ed, button);
                    });
                });
            });
        return;
    }
    let p = ed.physics();
    // Rough widths of the transport and Bake groups, to pick one, two or three rows.
    let transport_w = 9.0 * (button + 4.0) + 100.0;
    let bake_w = 270.0 + 2.0 * (button + 4.0);
    let rows = if width >= transport_w + bake_w + 260.0 {
        1
    } else if width >= transport_w + bake_w + 30.0 {
        2
    } else {
        3
    };
    egui::Area::new(id)
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(pos2(x, bottom))
        .show(ctx, |ui| {
            let frame = egui::Frame::popup(ui.style())
                .corner_radius(CornerRadius::same(12))
                .inner_margin(egui::Margin::symmetric(8, 5));
            frame.show(ui, |ui| {
                ui.set_width(width - 16.0);
                ui.spacing_mut().item_spacing.x = 4.0;
                if rows == 3 {
                    ui.horizontal(|ui| transport(ui, ed, &p, button));
                    ui.horizontal(|ui| track(ui, ed, &p, button, 0.0));
                    ui.horizontal(|ui| bake_controls(ui, ed, button));
                } else if rows == 2 {
                    ui.horizontal(|ui| {
                        transport(ui, ed, &p, button);
                        ui.separator();
                        bake_controls(ui, ed, button);
                    });
                    ui.horizontal(|ui| track(ui, ed, &p, button, 0.0));
                } else {
                    ui.horizontal(|ui| {
                        transport(ui, ed, &p, button);
                        ui.separator();
                        track(ui, ed, &p, button, 300.0);
                        ui.separator();
                        bake_controls(ui, ed, button);
                    });
                }
            });
        });
}

fn transport(ui: &mut Ui, ed: &mut Editor, p: &Physics<u64>, size: f32) {
    if icon_button(ui, Icon::First, false, size, "First frame (rest pose)").clicked() {
        ed.anim_rest();
    }
    if icon_button(ui, Icon::Back, false, size, "Step back one frame").clicked() {
        ed.anim_step(-1);
    }
    let playing = ed.timeline.playing;
    let tip = if playing {
        "Pause"
    } else if ed.timeline.live {
        "Play: simulate cloth and hair in real time"
    } else {
        "Play the frame range (unbaked frames show the rest pose)"
    };
    if icon_button(ui, if playing { Icon::Pause } else { Icon::Play }, playing, size, tip).clicked() {
        if playing {
            ed.anim_pause();
        } else {
            ed.anim_play();
        }
    }
    if icon_button(ui, Icon::Forward, false, size, "Step forward one frame").clicked() {
        ed.anim_step(1);
    }
    if icon_button(ui, Icon::Last, false, size, "Last frame").clicked() {
        ed.anim_pause();
        ed.anim_set_frame(p.end);
    }
    if icon_button(ui, Icon::Stop, false, size, "Stop and show the rest pose").clicked() {
        ed.anim_rest();
    }
    let looping = ed.timeline.looping;
    if icon_button(ui, Icon::Loop, looping, size, "Loop playback").clicked() {
        ed.timeline.looping = !looping;
    }
    live_switch(ui, ed, size);
    let mut frame = ed.timeline.frame;
    let r = ui
        .add(egui::DragValue::new(&mut frame).range(p.start..=p.end).speed(0.25).prefix("Frame "))
        .on_hover_text("Current frame");
    if r.changed() {
        ed.anim_pause();
        ed.anim_set_frame(frame);
    }
}

/// The Live switch: play runs the solvers in real time. While live it shows when playback
/// waits for the solver and when the solve was lightened to keep up.
fn live_switch(ui: &mut Ui, ed: &mut Editor, size: f32) {
    let on = ed.timeline.live;
    let v = ui.visuals().clone();
    let accent = v.selection.stroke.color;
    let (rect, response) = ui.allocate_exact_size(vec2(size * 1.9, size), Sense::click());
    let painter = ui.painter();
    let fill = if on {
        v.selection.bg_fill.gamma_multiply(0.6)
    } else if response.hovered() {
        v.widgets.hovered.weak_bg_fill
    } else {
        Color32::TRANSPARENT
    };
    painter.rect(
        rect,
        CornerRadius::same(6),
        fill,
        Stroke::new(1.0, if on { accent } else { v.widgets.inactive.bg_stroke.color }),
        StrokeKind::Inside,
    );
    let status = ed.live_status();
    let dot = match status {
        Some(s) if s.failed => v.error_fg_color,
        Some(s) if s.waiting => v.warn_fg_color,
        Some(_) => Color32::from_rgb(90, 220, 120),
        None if on => accent,
        None => v.weak_text_color(),
    };
    let c = rect.left_center() + vec2(size * 0.32, 0.0);
    painter.circle_filled(c, size * 0.12, dot);
    painter.text(
        rect.left_center() + vec2(size * 0.55, 0.0),
        egui::Align2::LEFT_CENTER,
        "Live",
        egui::FontId::proportional(size * 0.42),
        if on { accent } else { v.text_color() },
    );
    let mut tip = String::from(
        "Live physics: play simulates cloth and hair in real time, keeping the frames for scrubbing. \
         Change settings or move a collider while it plays and it reacts from that frame. Bake still \
         gives the full-quality frames.",
    );
    if let Some(s) = status {
        if s.waiting {
            tip.push_str("\n\nThe solver is behind: playback waits for it.");
        }
        if s.lightness > 0 {
            tip.push_str(&format!("\n\nRunning lighter (level {}) to keep up on this device.", s.lightness));
        }
    }
    if response.on_hover_text(tip).clicked() {
        ed.physics_set_live(!on);
    }
    if let Some(s) = status
        && (s.waiting || s.lightness > 0)
    {
        let text = if s.waiting { "Simulating…" } else { "Lighter" };
        ui.weak(text);
    }
}

/// The scrub track with the range fields.
fn track(ui: &mut Ui, ed: &mut Editor, p: &Physics<u64>, size: f32, after: f32) {
    let mut start = p.start;
    let mut end = p.end;
    let s = ui.add(egui::DragValue::new(&mut start).range(0..=end).speed(0.25)).on_hover_text("Range start");
    // Leave room for the end field and whatever follows the track in this row.
    let w = (ui.available_width() - 56.0 - after).max(120.0);
    let (rect, response) = ui.allocate_exact_size(vec2(w, size), Sense::click_and_drag());
    let e = ui
        .add(egui::DragValue::new(&mut end).range(start..=start + oxy_doc::physics::MAX_FRAMES - 1).speed(0.25))
        .on_hover_text("Range end");
    if (s.changed() || e.changed()) && (start, end) != (p.start, p.end) {
        let mut next = p.clone();
        next.start = start;
        next.end = end;
        ed.physics_set(next, s.dragged() || e.dragged());
    }
    let v = ui.visuals();
    let painter = ui.painter_at(rect.expand(2.0));
    let span = (p.end - p.start).max(1) as f32;
    let x_of = |f: u32| rect.left() + 6.0 + (f.saturating_sub(p.start) as f32 / span) * (rect.width() - 12.0);
    let bar = Rect::from_center_size(rect.center(), vec2(rect.width(), 8.0));
    painter.rect_filled(bar, CornerRadius::same(4), v.extreme_bg_color);
    let accent = v.selection.stroke.color;
    if let Some(cache) = &ed.timeline.cache {
        let a = x_of(cache.start.max(p.start));
        let b = x_of(cache.end.min(p.end));
        if b >= a {
            let color = if ed.timeline.stale { Color32::from_rgb(170, 120, 60) } else { accent };
            painter.rect_filled(
                Rect::from_min_max(pos2(a - 2.0, bar.top()), pos2(b + 2.0, bar.bottom())),
                CornerRadius::same(4),
                color.gamma_multiply(0.85),
            );
        }
    }
    if let Some(progress) = ed.physics_baking() {
        let b = x_of(p.start + progress.frame.saturating_sub(1));
        painter.rect_filled(
            Rect::from_min_max(pos2(x_of(p.start), bar.bottom() + 1.0), pos2(b, bar.bottom() + 3.0)),
            CornerRadius::same(1),
            v.warn_fg_color,
        );
    }
    // Ticks every 10 frames (or a nicer step for long ranges).
    let step = [1u32, 5, 10, 25, 50, 100, 250, 500].into_iter().find(|s| span / *s as f32 <= 24.0).unwrap_or(1000);
    let mut f = p.start.div_ceil(step) * step;
    while f <= p.end {
        let x = x_of(f);
        painter.line_segment([pos2(x, bar.top() - 3.0), pos2(x, bar.top())], Stroke::new(1.0, v.weak_text_color()));
        f += step;
    }
    let head = x_of(ed.timeline.frame);
    painter.line_segment(
        [pos2(head, rect.top() + 1.0), pos2(head, rect.bottom() - 1.0)],
        Stroke::new(2.0, v.strong_text_color()),
    );
    painter.circle_filled(pos2(head, bar.center().y), 5.0, v.strong_text_color());
    if (response.dragged() || response.clicked())
        && let Some(pos) = response.interact_pointer_pos()
    {
        let t = ((pos.x - rect.left() - 6.0) / (rect.width() - 12.0)).clamp(0.0, 1.0);
        ed.anim_pause();
        ed.anim_set_frame(p.start + (t * span).round() as u32);
    }
    let status = if ed.live_running() {
        "Live: frames are simulated as they play".to_string()
    } else if let Some(reason) = ed.physics_stale_reason() {
        format!("{reason}: Rebake to update the frames")
    } else if ed.timeline.cache.is_none() {
        "Nothing baked: the rest pose shows".into()
    } else {
        String::new()
    };
    let response = response
        .on_hover_text(format!("Frame {} of {}–{} at {} fps. {status}", ed.timeline.frame, p.start, p.end, p.fps));
    let _ = response;
}

fn bake_controls(ui: &mut Ui, ed: &mut Editor, size: f32) {
    let height = size;
    if let Some(progress) = ed.physics_baking() {
        ui.add(
            egui::ProgressBar::new(progress.frame as f32 / progress.total.max(1) as f32)
                .desired_width(90.0)
                .desired_height(height * 0.6)
                .text(format!("{}/{}", progress.frame, progress.total)),
        );
        if ui
            .add(egui::Button::new("Stop").min_size(vec2(0.0, height)))
            .on_hover_text("Stop baking and keep the frames done")
            .clicked()
        {
            ed.physics_stop_bake();
        }
    } else {
        if bake_button(ui, ed, height) {
            ed.physics_bake();
        }
        let cached = ed.timeline.cache.is_some();
        if ui
            .add_enabled(cached, egui::Button::new("Clear").min_size(vec2(0.0, height)))
            .on_hover_text("Free the baked frames")
            .clicked()
        {
            ed.physics_clear_cache();
        }
        let shown = ed.timeline.cache.as_ref().is_some_and(|c| ed.timeline.frame > c.start) && !ed.timeline.stale;
        if ui
            .add_enabled(shown, egui::Button::new("Apply frame").min_size(vec2(0.0, height)))
            .on_hover_text("Keep this frame as the pieces' new shape (one undo step)")
            .clicked()
        {
            ed.physics_apply_frame();
        }
    }
    let open = ed.timeline.show_panel;
    if icon_button(ui, Icon::Gear, open, size, "Physics & animation settings").clicked() {
        ed.timeline.show_panel = !open;
    }
    if icon_button(ui, Icon::Collapse, false, size, "Hide the timeline (playback keeps its place)").clicked() {
        ed.timeline.collapsed = true;
    }
}

const AXES: [(&str, Vec3); 6] = [
    ("−Y (down)", Vec3::NEG_Y),
    ("+Y (up)", Vec3::Y),
    ("−X", Vec3::NEG_X),
    ("+X", Vec3::X),
    ("−Z", Vec3::NEG_Z),
    ("+Z", Vec3::Z),
];

pub(crate) fn axis_combo(ui: &mut Ui, id: &str, dir: &mut Vec3) {
    let name = AXES.iter().find(|(_, v)| v.dot(*dir) > 0.999).map_or("Custom", |(n, _)| *n);
    egui::ComboBox::from_id_salt(id).selected_text(name).show_ui(ui, |ui| {
        for (n, v) in AXES {
            if ui.selectable_label(v.dot(*dir) > 0.999, n).clicked() {
                *dir = v;
            }
        }
    });
}

/// The Physics & animation window: environment, frames, and each piece's role.
fn window(ctx: &egui::Context, ed: &mut Editor) {
    let before = ed.physics();
    let mut p = before.clone();
    let mut open = true;
    let dragging = ctx.input(|i| i.pointer.any_down());
    let mut role_change: Option<(u64, Role)> = None;
    let pieces: Vec<(u64, String, bool, bool)> = ed
        .scene
        .pieces
        .iter()
        .map(|piece| {
            (
                piece.id,
                piece.name.clone(),
                piece.fur.is_some(),
                crate::physics_anim::can_be(piece, Role::Cloth(ClothRole::default())),
            )
        })
        .collect();
    let groups_of = |id: u64| -> Vec<u32> {
        ed.scene
            .get(id)
            .map(|piece| {
                piece
                    .mesh
                    .groups()
                    .iter()
                    .copied()
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .take(64)
                    .collect()
            })
            .unwrap_or_default()
    };
    let groups: Vec<(u64, Vec<u32>)> = pieces.iter().map(|(id, ..)| (*id, groups_of(*id))).collect();
    let mut bake = false;
    // Down to the play bar when it shows (two rows over the Hide UI button's row).
    let bar = if ed.timeline.show_bar && !ed.timeline.collapsed { 70.0 } else { 0.0 };
    let height = (crate::ui::tool_window_max_height(ctx, ed) - bar).max(200.0);
    egui::Window::new("Physics & animation")
        .open(&mut open)
        .default_pos(crate::ui::tool_window_pos(ctx, ed))
        .max_height(height)
        .default_height(height)
        .default_width(330.0)
        .min_width(280.0)
        .resizable(true)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                ui.weak(
                    "Tessera's cloth and hair solvers, run over a frame range. Bake, then play or scrub; \
                     after changing anything here, Rebake. Tools > Drape garment sets up a cloth piece for you.",
                );
                ui.horizontal_wrapped(|ui| {
                    bake = bake_button(ui, ed, 24.0);
                    if let Some(progress) = ed.physics_baking() {
                        ui.weak(format!("Baking {}/{}", progress.frame, progress.total));
                    }
                });
                egui::CollapsingHeader::new("Frames").default_open(true).show(ui, |ui| {
                    egui::Grid::new("phys_frames").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.label("Range");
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
                        ui.label("Substeps");
                        ui.add(egui::Slider::new(&mut p.substeps, 1..=16))
                            .on_hover_text("Solver steps per frame: more is steadier and slower.");
                        ui.end_row();
                    });
                });
                egui::CollapsingHeader::new("Environment").default_open(true).show(ui, |ui| {
                    egui::Grid::new("phys_env").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.checkbox(&mut p.gravity, "Gravity");
                        ui.horizontal(|ui| {
                            ui.add_enabled_ui(p.gravity, |ui| {
                                axis_combo(ui, "phys_gravity_dir", &mut p.gravity_dir);
                                ui.add(
                                    egui::DragValue::new(&mut p.gravity_strength)
                                        .range(0.0..=100.0)
                                        .speed(0.05)
                                        .suffix(" m/s²"),
                                );
                            });
                        });
                        ui.end_row();
                        ui.label("Air drag");
                        ui.add(egui::Slider::new(&mut p.air_drag, 0.0..=5.0))
                            .on_hover_text("Velocity lost to the air each second.");
                        ui.end_row();
                        ui.checkbox(&mut p.floor, "Floor");
                        ui.add_enabled(
                            p.floor,
                            egui::DragValue::new(&mut p.floor_height).speed(0.01).prefix("height "),
                        );
                        ui.end_row();
                    });
                });
                egui::CollapsingHeader::new("Wind").default_open(true).show(ui, |ui| {
                    ui.checkbox(&mut p.wind, "Wind");
                    ui.add_enabled_ui(p.wind, |ui| {
                        egui::Grid::new("phys_wind").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                            // Heading about the up axis and rise above the horizon, in degrees.
                            let d = p.wind_dir.normalize_or(Vec3::Z);
                            let mut heading = d.x.atan2(d.z).to_degrees();
                            let mut rise = d.y.clamp(-1.0, 1.0).asin().to_degrees();
                            ui.label("Blows toward");
                            let h = ui
                                .add(egui::Slider::new(&mut heading, -180.0..=180.0).suffix("°"))
                                .on_hover_text("0° is +Z, 90° is +X.");
                            ui.end_row();
                            ui.label("Rise");
                            let r = ui.add(egui::Slider::new(&mut rise, -60.0..=60.0).suffix("°"));
                            ui.end_row();
                            if h.changed() || r.changed() {
                                let (hs, hc) = heading.to_radians().sin_cos();
                                let (rs, rc) = rise.to_radians().sin_cos();
                                p.wind_dir = Vec3::new(hs * rc, rs, hc * rc);
                            }
                            ui.label("Speed");
                            ui.add(egui::Slider::new(&mut p.wind_speed, 0.0..=30.0).suffix(" m/s"));
                            ui.end_row();
                            ui.label("Gusts");
                            ui.add(egui::Slider::new(&mut p.gust, 0.0..=1.0));
                            ui.end_row();
                            ui.label("Gust rate");
                            ui.add(egui::Slider::new(&mut p.gust_rate, 0.0..=3.0).suffix(" /s"));
                            ui.end_row();
                            ui.label("Turbulence");
                            ui.add(egui::Slider::new(&mut p.turbulence, 0.0..=1.5));
                            ui.end_row();
                            ui.label("Swirl size");
                            ui.add(egui::Slider::new(&mut p.turbulence_scale, 0.02..=5.0).logarithmic(true));
                            ui.end_row();
                            ui.label("Seed");
                            ui.horizontal(|ui| {
                                ui.add(egui::DragValue::new(&mut p.seed));
                                if ui.small_button("New").on_hover_text("Other gusts, same strength").clicked() {
                                    p.seed = p.seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) % 100_000;
                                }
                            });
                            ui.end_row();
                            let mut zone = p.wind_zone.is_some();
                            ui.checkbox(&mut zone, "Wind zone");
                            let mut z = p.wind_zone.unwrap_or(WindZone { center: Vec3::ZERO, radius: 2.0, inner: 0.5 });
                            ui.add_enabled_ui(zone, |ui| {
                                ui.vertical(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label("Centre");
                                        for c in [&mut z.center.x, &mut z.center.y, &mut z.center.z] {
                                            ui.add(egui::DragValue::new(c).speed(0.01));
                                        }
                                    });
                                    ui.add(
                                        egui::Slider::new(&mut z.radius, 0.05..=50.0).logarithmic(true).text("radius"),
                                    );
                                    ui.add(egui::Slider::new(&mut z.inner, 0.0..=1.0).text("full strength"));
                                });
                            });
                            p.wind_zone = zone.then_some(z);
                            ui.end_row();
                        });
                    });
                });
                egui::CollapsingHeader::new("Pieces").default_open(true).show(ui, |ui| {
                    ui.weak("Pieces are static colliders unless set to Cloth or Hair.");
                    for (id, name, furry, clothable) in &pieces {
                        let role = p.role_of(*id);
                        ui.push_id(id, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(name);
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    egui::ComboBox::from_id_salt("role").selected_text(role.label()).show_ui(
                                        ui,
                                        |ui| {
                                            let options = [
                                                (Role::Collider, true),
                                                (Role::Cloth(ClothRole::default()), *clothable),
                                                (Role::Hair(HairRole::default()), *furry),
                                                (Role::None, true),
                                            ];
                                            for (option, enabled) in options {
                                                let same =
                                                    std::mem::discriminant(&option) == std::mem::discriminant(&role);
                                                if ui
                                                    .add_enabled(
                                                        enabled,
                                                        egui::Button::selectable(same, option.label()),
                                                    )
                                                    .clicked()
                                                    && !same
                                                {
                                                    role_change = Some((*id, option));
                                                }
                                            }
                                        },
                                    );
                                });
                            });
                            match role {
                                Role::Cloth(mut c) => {
                                    let groups = groups
                                        .iter()
                                        .find(|(g, _)| g == id)
                                        .map(|(_, g)| g.clone())
                                        .unwrap_or_default();
                                    let changed = egui::Frame::group(ui.style())
                                        .show(ui, |ui| cloth_role_ui(ui, &mut c, &groups))
                                        .inner;
                                    if changed {
                                        p.set_role(*id, Role::Cloth(c));
                                    }
                                }
                                Role::Hair(mut h) => {
                                    let mut changed = false;
                                    egui::Frame::group(ui.style()).show(ui, |ui| {
                                        changed |= ui
                                            .add(egui::Slider::new(&mut h.stiffness, 0.0..=1.0).text("Stiffness"))
                                            .changed();
                                        changed |= ui
                                            .add(egui::Slider::new(&mut h.damping, 0.0..=1.0).text("Damping"))
                                            .changed();
                                        changed |= ui
                                            .add(
                                                egui::Slider::new(&mut h.wind_response, 0.0..=3.0)
                                                    .text("Wind response"),
                                            )
                                            .changed();
                                        changed |= ui
                                            .checkbox(&mut h.collide, "Collide with the body and colliders")
                                            .changed();
                                    });
                                    if changed {
                                        p.set_role(*id, Role::Hair(h));
                                    }
                                }
                                Role::None | Role::Collider => {}
                            }
                        });
                    }
                });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    bake |= bake_button(ui, ed, 24.0);
                    if let Some(cache) = &ed.timeline.cache {
                        let state = if ed.timeline.stale { " (out of date)" } else { "" };
                        ui.weak(format!(
                            "Baked {}–{} at {} fps{state}, {:.1} MB",
                            cache.start,
                            cache.end,
                            cache.fps,
                            cache.bytes() as f32 / 1_048_576.0
                        ));
                    }
                });
            });
        });
    if p != before {
        ed.physics_set(p, dragging);
    }
    if let Some((id, role)) = role_change {
        ed.physics_set_role(id, role);
    }
    if bake {
        ed.physics_bake();
    }
    if !open {
        ed.timeline.show_panel = false;
    }
}
