//! The interface on a tablet, driven headless: the user's own screen (1280 x
//! 800 points, the Touch layout) and narrower ones. Nothing in a panel may be
//! wider than the panel, and every tool has to work with one finger.

use super::*;
use crate::touch_input::{Touches, ui_owns_press};
use winit::event::TouchPhase;

pub(super) const TABLET: egui::Vec2 = egui::vec2(1280.0, 800.0);

/// A tablet with the app on it: frames are laid out at `size`, and fingers go
/// to the interface or the viewport the way the Android app routes them.
pub(super) struct Tablet {
    pub ed: Editor,
    pub ctx: egui::Context,
    pub size: egui::Vec2,
    touches: Touches,
    /// Named widgets of the last frame: label, rect.
    pub nodes: Vec<(String, egui::accesskit::Role, egui::Rect)>,
}

impl Tablet {
    pub fn new(size: egui::Vec2) -> Self {
        let mut ed = Editor::for_tests();
        ed.show_welcome = false;
        ed.layout = UiLayout::Touch;
        ed.slim_touch = true;
        ed.pixels_per_point = 1.0;
        ed.inspector_width = 0.0;
        let ctx = egui::Context::default();
        apply_theme(
            &ctx,
            ThemePreset::default(),
            Default::default(),
            AccentPreset::Terracotta,
            [0xE0, 0x7A, 0x4F],
            CornerStyle::Rounded,
            SliderSize::Normal,
            None,
            false,
            1.0,
            UiLayout::Touch,
            None,
            0.0,
            0.0,
        );
        ctx.enable_accesskit();
        let mut t = Self { ed, ctx, size, touches: Touches::default(), nodes: Vec::new() };
        t.settle();
        t
    }

    pub fn frame(&mut self, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            events,
            ..Default::default()
        };
        let ed = &mut self.ed;
        let mut canvas = egui::Rect::NOTHING;
        let mut out = self.ctx.run_ui(raw, |ui| canvas = draw(ui, ed).1);
        out.textures_delta.clear();
        let c = [canvas.min.x, canvas.min.y, canvas.width(), canvas.height()];
        self.ed.canvas_full = c;
        self.ed.canvas = c;
        if let Some(update) = out.platform_output.accesskit_update {
            self.nodes = update
                .nodes
                .iter()
                .filter_map(|(_, n)| {
                    let b = n.bounds()?;
                    let rect = egui::Rect::from_min_max(
                        egui::pos2(b.x0 as f32, b.y0 as f32),
                        egui::pos2(b.x1 as f32, b.y1 as f32),
                    );
                    let name = n.label().or(n.value()).unwrap_or_default().to_owned();
                    Some((name, n.role(), rect))
                })
                .collect();
        }
    }

    pub fn settle(&mut self) {
        for _ in 0..6 {
            self.frame(vec![]);
        }
    }

    /// The first widget labelled `label` that is on the screen.
    pub fn find(&self, label: &str) -> Option<egui::Rect> {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, self.size);
        self.nodes.iter().find(|(n, _, r)| n == label && screen.contains(r.center())).map(|(_, _, r)| *r)
    }

    pub fn get(&self, label: &str) -> egui::Rect {
        self.find(label).unwrap_or_else(|| {
            let names: Vec<&str> = self.nodes.iter().map(|(n, _, _)| n.as_str()).filter(|n| !n.is_empty()).collect();
            panic!("no {label:?} on screen; there is {names:?}")
        })
    }

    fn touch(&mut self, id: u64, phase: TouchPhase, p: egui::Pos2) -> Vec<egui::Event> {
        let (ctx, full) = (self.ctx.clone(), self.ed.canvas_full);
        self.touches.handle(&mut self.ed, id, phase, Vec2::new(p.x, p.y), None, |at| ui_owns_press(&ctx, at, full));
        let egui_phase = match phase {
            TouchPhase::Started => egui::TouchPhase::Start,
            TouchPhase::Moved => egui::TouchPhase::Move,
            TouchPhase::Ended => egui::TouchPhase::End,
            TouchPhase::Cancelled => egui::TouchPhase::Cancel,
        };
        let mut events = vec![egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(id),
            phase: egui_phase,
            pos: p,
            force: None,
        }];
        if id == 1 {
            events.push(egui::Event::PointerMoved(p));
            match phase {
                TouchPhase::Started => events.push(tests::primary(p, true)),
                TouchPhase::Ended => events.push(tests::primary(p, false)),
                _ => {}
            }
        }
        events
    }

    pub fn down(&mut self, id: u64, p: egui::Pos2) {
        let e = self.touch(id, TouchPhase::Started, p);
        self.frame(e);
    }

    pub fn moved(&mut self, id: u64, p: egui::Pos2) {
        let e = self.touch(id, TouchPhase::Moved, p);
        self.frame(e);
    }

    pub fn up(&mut self, id: u64, p: egui::Pos2) {
        let e = self.touch(id, TouchPhase::Ended, p);
        self.frame(e);
        self.frame(vec![egui::Event::PointerGone]);
        self.frame(vec![]);
    }

    pub fn tap(&mut self, p: egui::Pos2) {
        self.down(1, p);
        self.up(1, p);
        self.settle();
    }

    pub fn tap_on(&mut self, label: &str) {
        let at = self.get(label).center();
        self.tap(at);
    }

    /// One finger along `path`.
    pub fn drag(&mut self, path: &[egui::Pos2]) {
        self.down(1, path[0]);
        for pair in path.windows(2) {
            for i in 1..=8 {
                self.moved(1, pair[0] + (pair[1] - pair[0]) * (i as f32 / 8.0));
            }
        }
        self.up(1, *path.last().unwrap());
        self.settle();
    }

    pub fn canvas(&self) -> egui::Rect {
        let [x, y, w, h] = self.ed.canvas;
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
    }
}

/// Open or close every section of the settings panel, by its header.
fn open_every_section(t: &mut Tablet) {
    t.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("test_open_sections"), true));
    t.settle();
}

/// Widgets that stick out of the settings panel, sideways.
fn sticking_out(t: &Tablet) -> Vec<String> {
    let right = t.size.x;
    let left = right - t.ed.inspector_width;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, t.size);
    t.nodes
        .iter()
        .filter(|(_, _, r)| r.center().x > left && r.width() < screen.width() * 0.9)
        .filter(|(_, _, r)| r.max.x > right - 3.0 || r.min.x < left - 1.0 && r.max.x > left + 60.0)
        .map(|(n, role, r)| format!("{n:?} {role:?} {:.0}..{:.0} (panel {left:.0}..{right:.0})", r.min.x, r.max.x))
        .collect()
}

#[test]
fn nothing_in_the_settings_panel_is_wider_than_the_panel() {
    let mut bad = Vec::new();
    for (size, width) in [(TABLET, 330.0), (TABLET, 420.0), (egui::vec2(800.0, 1280.0), 300.0), (TABLET, 280.0)] {
        for kind in [BrushKind::Draw, BrushKind::Paint, BrushKind::Smooth, BrushKind::InsertPrimitive] {
            let mut t = Tablet::new(size);
            t.ed.add_primitive("cube");
            t.ed.brush_kind = kind;
            t.ed.alpha = Some(1);
            t.ed.dyntopo = true;
            t.ed.remesh_shell = true;
            t.ed.show_remesh_density = true;
            t.ed.inspector_width = width;
            t.ed.apply_imported_inspector_width = true;
            open_every_section(&mut t);
            for s in sticking_out(&t) {
                bad.push(format!("{size:?} {width} {kind:?}: {s}"));
            }
        }
    }
    bad.sort();
    bad.dedup();
    assert!(bad.is_empty(), "{} widgets stick out:\n{}", bad.len(), bad.join("\n"));
}
