//! Touch routing: which finger belongs to the interface and which to the
//! viewport.
//!
//! Each finger is given an owner once, when it goes down, and keeps it until
//! it lifts. A finger that lands on a window, menu, side panel, bar or any
//! other egui layer belongs to the interface for its whole life: it never
//! sculpts, orbits, pans or zooms, even if it slides off onto the model. A
//! finger that lands on the viewport keeps working the viewport when it slides
//! under a panel. Two-finger navigation only counts viewport fingers.
//!
//! The decision can't use egui's own "is the pointer over egui" state: that is
//! last frame's pointer position, and a touch has no hover before it presses
//! (after the previous finger lifted there is no pointer position at all), so
//! a press on a window looked like a press on the viewport.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use glam::Vec2;
use winit::event::TouchPhase;

use crate::editor::{Editor, PointerButton};

/// Whether a press at `pos` (physical pixels) belongs to the interface rather
/// than the viewport. Hit-tests every egui layer as laid out last frame: any
/// interactive area above the background (windows, popups and menus, floating
/// bars, rails, toasts, modal dialogs) owns the press, and on the background
/// layer (the docked panels and the canvas) only the canvas rectangle belongs
/// to the viewport.
pub(crate) fn ui_owns_press(ctx: &egui::Context, pos: Vec2, canvas_full: [f32; 4]) -> bool {
    let ppp = ctx.pixels_per_point().max(0.01);
    let layer = ctx.layer_id_at(egui::pos2(pos.x / ppp, pos.y / ppp));
    press_owner(layer.map(|l| l.order), in_rect(pos, canvas_full)) == Owner::Ui
}

/// Hold back the `PointerGone` that follows a touch release until the next
/// frame. egui-winit sends both in the same batch when a finger lifts, so in
/// the frame of the tap egui has no hover position, and egui's menus decide
/// "an item inside me was clicked, close" from the hover position: tapping
/// Tools > Physics & animation… ran the command but left the menu open. With
/// the hover kept for the tap's frame, menus close on touch as they do with a
/// mouse. Returns whether a `PointerGone` was held back (the caller asks for
/// another frame to deliver it).
pub(crate) fn defer_pointer_gone(events: &mut Vec<egui::Event>, held: &mut bool) -> bool {
    if std::mem::take(held) {
        events.insert(0, egui::Event::PointerGone);
    }
    let mut released = false;
    let mut start = 0;
    while let Some(i) = events[start..].iter().position(|e| {
        released |= matches!(e, egui::Event::PointerButton { pressed: false, .. });
        released && matches!(e, egui::Event::PointerGone)
    }) {
        // A later press (another tap in the same batch) needs the gone
        // pointer in between, so only the last one waits.
        let i = start + i;
        let pressed_after =
            events[i + 1..].iter().any(|e| matches!(e, egui::Event::PointerButton { pressed: true, .. }));
        if pressed_after {
            released = false;
            start = i + 1;
            continue;
        }
        events.remove(i);
        *held = true;
        break;
    }
    *held
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Owner {
    Ui,
    Viewport,
}

/// The ownership rule on its own: the order of the top interactive layer
/// under the press (if any) and whether the press is inside the canvas.
pub(crate) fn press_owner(top_layer: Option<egui::Order>, in_canvas: bool) -> Owner {
    match top_layer {
        Some(order) if order != egui::Order::Background => Owner::Ui,
        _ if in_canvas => Owner::Viewport,
        _ => Owner::Ui,
    }
}

fn in_rect(p: Vec2, [x, y, w, h]: [f32; 4]) -> bool {
    p.x >= x && p.y >= y && p.x < x + w && p.y < y + h
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct TouchPoint {
    pub start_pos: Vec2,
    pub pos: Vec2,
    pub force: Option<f32>,
}

impl TouchPoint {
    pub fn new(pos: Vec2) -> Self {
        Self { start_pos: pos, pos, force: None }
    }

    /// Some pen drivers omit force in individual movement events. Keep
    /// the last measured force for this contact, including a valid zero.
    pub fn pressure(&mut self, force: Option<f32>) -> Option<f32> {
        self.force = force.or(self.force);
        self.force
    }
}

/// Fingers (and pen contacts) currently down, split by owner.
#[derive(Default)]
pub(crate) struct Touches {
    /// Contacts that went down on the viewport.
    viewport: HashMap<u64, TouchPoint>,
    /// Contacts that went down on the interface; egui gets them, the editor never does.
    ui: HashSet<u64>,
    two_finger_start: Option<Instant>,
    prev_dist: Option<f32>,
    prev_mid: Option<Vec2>,
}

impl Touches {
    /// A viewport finger is down.
    pub fn viewport_active(&self) -> bool {
        !self.viewport.is_empty()
    }

    /// Route one touch event. `ui_owns` is asked only when a contact starts.
    pub fn handle(
        &mut self,
        ed: &mut Editor,
        id: u64,
        phase: TouchPhase,
        pos: Vec2,
        force_pressure: Option<f32>,
        ui_owns: impl FnOnce(Vec2) -> bool,
    ) {
        match phase {
            TouchPhase::Started => {
                // A repeated start for a live id (should not happen) keeps its owner.
                if self.ui.contains(&id) {
                    return;
                }
                if !self.viewport.contains_key(&id) && ui_owns(pos) {
                    self.ui.insert(id);
                    return;
                }
                let mut contact = TouchPoint::new(pos);
                let pressure = contact.pressure(force_pressure);
                self.viewport.insert(id, contact);
                if self.viewport.len() == 1 {
                    ed.set_pointer_pressure(pressure);
                    ed.pointer = Some(pos);
                    if ed.pointer_in_full_canvas() {
                        ed.pointer_down(PointerButton::Primary);
                    }
                } else if self.viewport.len() == 2 {
                    if ed.is_stroking() {
                        ed.pointer_up();
                    }
                    // Two fingers move the view: not a tap, and no selection.
                    ed.cancel_drawn_selection();
                    ed.touch_press = None;
                    self.two_finger_start = Some(Instant::now());
                    let pts: Vec<Vec2> = self.viewport.values().map(|tp| tp.pos).collect();
                    self.prev_dist = Some(pts[0].distance(pts[1]));
                    self.prev_mid = Some((pts[0] + pts[1]) * 0.5);
                }
            }
            TouchPhase::Moved => {
                if self.ui.contains(&id) {
                    return;
                }
                let pressure = self.viewport.get_mut(&id).map(|contact| {
                    contact.pos = pos;
                    contact.pressure(force_pressure)
                });
                if self.viewport.is_empty() {
                    // A pen hovering above the tablet: on Windows, winit
                    // reports it as touch moves with no touch started (and no
                    // mouse moves), so the brush cursor must follow these or
                    // it stays where the pen last touched. Not while a finger
                    // is working the interface.
                    if self.ui.is_empty() {
                        ed.pointer_moved(pos);
                    }
                } else if self.viewport.len() == 1 {
                    if let Some(pressure) = pressure {
                        ed.set_pointer_pressure(pressure);
                        ed.pointer_moved(pos);
                    }
                } else if self.viewport.len() == 2 {
                    let pts: Vec<Vec2> = self.viewport.values().map(|tp| tp.pos).collect();
                    let d = pts[0].distance(pts[1]);
                    let m = (pts[0] + pts[1]) * 0.5;
                    if let (Some(prev_d), Some(prev_m)) = (self.prev_dist, self.prev_mid) {
                        // Two fingers: pinch dollies in and out, dragging
                        // trucks the view (one finger on empty space orbits).
                        let zoom_delta = (d - prev_d) / 40.0;
                        if zoom_delta.abs() > 0.01 {
                            ed.zoom_camera(zoom_delta * 4.0);
                        }
                        let pan_delta = m - prev_m;
                        if pan_delta.length() > 0.5 {
                            ed.pan_by(pan_delta);
                        }
                    }
                    self.prev_dist = Some(d);
                    self.prev_mid = Some(m);
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                if self.ui.remove(&id) {
                    return;
                }
                if !self.viewport.contains_key(&id) {
                    return;
                }
                if self.viewport.len() == 2
                    && let Some(start_time) = self.two_finger_start.take()
                {
                    let moved_far = self.viewport.values().any(|tp| tp.start_pos.distance(tp.pos) > 15.0);
                    if start_time.elapsed().as_millis() <= 300 && !moved_far {
                        ed.undo();
                        ed.status = "Two-finger tap: Undo".into();
                    }
                }
                self.viewport.remove(&id);
                if self.viewport.is_empty() {
                    self.two_finger_start = None;
                    self.prev_dist = None;
                    self.prev_mid = None;
                    ed.pointer_released();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid(p: f32) -> Option<f32> {
        p.is_finite().then(|| p.clamp(0.0, 1.0))
    }

    #[test]
    fn a_contact_keeps_its_force_when_a_pen_packet_drops_it() {
        let mut contact = TouchPoint::new(Vec2::ZERO);
        assert_eq!(contact.pressure(None), None, "a missing reading stays distinct from measured force");
        assert_eq!(contact.pressure(valid(0.08)), Some(0.08));
        assert_eq!(contact.pressure(None), Some(0.08));
        assert_eq!(contact.pressure(valid(f32::NAN)), Some(0.08));
        assert_eq!(contact.pressure(valid(0.0)), Some(0.0));
        assert_eq!(contact.pressure(None), Some(0.0));
    }

    #[test]
    fn press_owner_rule() {
        use egui::Order::*;
        for order in [Middle, Foreground, Tooltip, Debug] {
            assert_eq!(press_owner(Some(order), true), Owner::Ui, "{order:?} over the canvas");
            assert_eq!(press_owner(Some(order), false), Owner::Ui);
        }
        assert_eq!(press_owner(Some(Background), true), Owner::Viewport);
        assert_eq!(press_owner(None, true), Owner::Viewport);
        // The docked panels are the background layer outside the canvas.
        assert_eq!(press_owner(Some(Background), false), Owner::Ui);
        assert_eq!(press_owner(None, false), Owner::Ui);
    }

    /// Lay out a side panel, a floating window over the canvas and an open
    /// popup menu the way the app does, then hit-test presses on each with no
    /// pointer history (a touch has no hover before it presses).
    #[test]
    fn presses_on_windows_panels_and_menus_belong_to_the_interface() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
        let mut canvas = egui::Rect::NOTHING;
        let mut window_rect = egui::Rect::NOTHING;
        let mut menu_rect = egui::Rect::NOTHING;
        for _ in 0..3 {
            let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| {
                egui::Panel::left("tools").exact_size(200.0).show(ui, |ui| {
                    ui.label("brushes");
                });
                canvas = ui.available_rect_before_wrap();
                if let Some(r) = egui::Window::new("Physics & animation")
                    .default_pos(egui::pos2(500.0, 200.0))
                    .default_size(egui::vec2(200.0, 150.0))
                    .show(ui.ctx(), |ui| {
                        ui.label("contents");
                        ui.add(egui::Slider::new(&mut 0.5f32, 0.0..=1.0));
                    })
                {
                    window_rect = r.response.rect;
                }
                let r = egui::Area::new(egui::Id::unique("menu"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(egui::pos2(260.0, 40.0))
                    .show(ui.ctx(), |ui| {
                        let _ = ui.button("Tools");
                    });
                menu_rect = r.response.rect;
            });
            out.textures_delta.clear();
        }
        let ppp = ctx.pixels_per_point();
        let px = |p: egui::Pos2| Vec2::new(p.x * ppp, p.y * ppp);
        let canvas_full = [canvas.min.x * ppp, canvas.min.y * ppp, canvas.width() * ppp, canvas.height() * ppp];
        assert!(canvas.width() > 600.0, "{canvas:?}");
        let owns = |p: egui::Pos2| ui_owns_press(&ctx, px(p), canvas_full);
        assert!(canvas.contains(window_rect.center()), "the window floats over the canvas");
        assert!(owns(window_rect.center()), "window contents");
        assert!(owns(window_rect.left_top() + egui::vec2(20.0, 6.0)), "window title bar");
        assert!(owns(menu_rect.center()), "open menu");
        assert!(owns(egui::pos2(100.0, 300.0)), "docked side panel");
        assert!(!owns(egui::pos2(canvas.min.x + 30.0, canvas.max.y - 30.0)), "bare canvas");
        assert!(!ctx.is_pointer_over_egui(), "egui has no pointer position to go by");
    }

    /// The ☰ menu of the slim touch layout, reduced: a root menu, a Tools submenu with a command and a nested
    /// submenu with another.
    struct MenuHarness {
        ctx: egui::Context,
        held: bool,
        defer: bool,
        rects: std::collections::HashMap<&'static str, egui::Rect>,
        clicked: Vec<&'static str>,
        open: bool,
        close: egui::PopupCloseBehavior,
    }

    impl MenuHarness {
        fn new(defer: bool, close: egui::PopupCloseBehavior) -> Self {
            let mut h = Self {
                ctx: egui::Context::default(),
                held: false,
                defer,
                close,
                rects: Default::default(),
                clicked: vec![],
                open: false,
            };
            h.frame(vec![]);
            h
        }

        fn frame(&mut self, mut events: Vec<egui::Event>) {
            if self.defer {
                defer_pointer_gone(&mut events, &mut self.held);
            }
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0))),
                events,
                ..Default::default()
            };
            let (rects, clicked) = (&mut self.rects, &mut self.clicked);
            let mut open = false;
            let close = self.close;
            let mut out = self.ctx.run_ui(raw, |ui| {
                let r = ui.button("☰");
                rects.insert("☰", r.rect);
                open = egui::Popup::menu(&r)
                    .id(egui::Id::unique("slim_main_menu"))
                    .close_behavior(close)
                    .show(|ui| {
                        let r = ui.menu_button("Tools", |ui| {
                            let r = ui.button("Physics & animation…");
                            rects.insert("physics", r.rect);
                            if r.clicked() {
                                clicked.push("physics");
                            }
                            let r = ui.menu_button("Remesh", |ui| {
                                let r = ui.button("Voxel remesh");
                                rects.insert("voxel", r.rect);
                                if r.clicked() {
                                    clicked.push("voxel");
                                }
                            });
                            rects.insert("remesh", r.response.rect);
                        });
                        rects.insert("tools", r.response.rect);
                    })
                    .is_some();
            });
            out.textures_delta.clear();
            self.open = open;
        }

        /// A finger tap as egui-winit reports it: move + press when the finger
        /// lands, release + pointer gone when it lifts.
        fn tap(&mut self, what: &str) {
            let p = self.rects[what].center();
            let button = |pressed| egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![egui::Event::PointerMoved(p), button(true)]);
            self.frame(vec![button(false), egui::Event::PointerGone]);
            self.frame(vec![]);
            self.frame(vec![]);
        }
    }

    #[test]
    fn tapping_a_menu_command_closes_the_menu() {
        for nested in [false, true] {
            let mut h = MenuHarness::new(true, egui::PopupCloseBehavior::CloseOnClick);
            h.tap("☰");
            assert!(h.open, "☰ opens the menu");
            h.tap("tools");
            assert!(h.open, "tapping a submenu keeps the menu open");
            assert!(h.rects.contains_key("physics"), "Tools is open");
            if nested {
                h.tap("remesh");
                assert!(h.open, "a nested submenu opens on tap");
                h.tap("voxel");
                assert_eq!(h.clicked, ["voxel"]);
            } else {
                h.tap("physics");
                assert_eq!(h.clicked, ["physics"]);
            }
            assert!(!h.open, "choosing a command closes the whole menu (nested: {nested})");
        }
    }

    /// The two causes of the reported bug, each on its own.
    #[test]
    fn what_kept_the_menu_open() {
        use egui::PopupCloseBehavior::*;
        // 1. A popup menu's close behaviour is inherited by every submenu in
        //    it: "close on click outside" on the ☰ popup meant commands in
        //    File, Tools… never closed it, with a mouse or a finger.
        // 2. On touch the tap's frame has no hover position, which egui's
        //    submenus need to see the click was inside them.
        for (defer, close) in [(true, CloseOnClickOutside), (false, CloseOnClick)] {
            let mut h = MenuHarness::new(defer, close);
            h.tap("☰");
            h.tap("tools");
            h.tap("physics");
            assert_eq!(h.clicked, ["physics"]);
            assert!(h.open, "{close:?} deferred: {defer}");
        }
    }

    #[test]
    fn pointer_gone_waits_one_frame_only_after_a_release() {
        let at = egui::pos2(5.0, 5.0);
        let b = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let gone = || egui::Event::PointerGone;
        let mut held = false;
        // The mouse leaving the window: delivered now.
        let mut ev = vec![egui::Event::PointerMoved(at), gone()];
        assert!(!defer_pointer_gone(&mut ev, &mut held));
        assert_eq!(ev.len(), 2);
        // A tap's lift: held, then delivered first in the next frame.
        let mut ev = vec![b(false), gone()];
        assert!(defer_pointer_gone(&mut ev, &mut held));
        assert_eq!(ev, vec![b(false)]);
        let mut ev = vec![egui::Event::PointerMoved(at), b(true)];
        assert!(!defer_pointer_gone(&mut ev, &mut held));
        assert_eq!(ev, vec![gone(), egui::Event::PointerMoved(at), b(true)]);
        // Two taps in one batch: the first gone stays between them.
        let mut ev = vec![b(true), b(false), gone(), b(true), b(false), gone()];
        assert!(defer_pointer_gone(&mut ev, &mut held));
        assert_eq!(ev, vec![b(true), b(false), gone(), b(true), b(false)]);
    }

    fn camera_of(ed: &Editor) -> String {
        format!("{:?}", ed.camera)
    }

    fn sculptable_editor() -> Editor {
        // One sphere framed in an 800×600 canvas.
        Editor::for_tests()
    }

    #[test]
    fn an_interface_finger_never_reaches_the_viewport_even_off_the_panel() {
        let mut ed = sculptable_editor();
        let mut t = Touches::default();
        let cam = camera_of(&ed);
        let history = ed.history.undo_labels().count();
        t.handle(&mut ed, 1, TouchPhase::Started, Vec2::new(500.0, 400.0), None, |_| true);
        assert!(!t.viewport_active());
        assert!(!ed.is_stroking());
        // Slides off the window, across the model.
        for i in 0..30 {
            let p = Vec2::new(500.0 - i as f32 * 10.0, 400.0 + i as f32 * 3.0);
            t.handle(&mut ed, 1, TouchPhase::Moved, p, None, |_| unreachable!());
        }
        // A second interface finger: no pinch either.
        t.handle(&mut ed, 2, TouchPhase::Started, Vec2::new(600.0, 400.0), None, |_| true);
        for i in 0..10 {
            t.handle(
                &mut ed,
                2,
                TouchPhase::Moved,
                Vec2::new(600.0 + i as f32 * 20.0, 400.0),
                None,
                |_| unreachable!(),
            );
        }
        assert!(!ed.is_stroking());
        t.handle(&mut ed, 1, TouchPhase::Ended, Vec2::new(200.0, 490.0), None, |_| unreachable!());
        t.handle(&mut ed, 2, TouchPhase::Ended, Vec2::new(800.0, 400.0), None, |_| unreachable!());
        ed.finish_released_stroke();
        assert_eq!(camera_of(&ed), cam, "the camera did not move");
        assert_eq!(ed.history.undo_labels().count(), history, "nothing was sculpted");
    }

    #[test]
    fn a_viewport_finger_sculpts_and_keeps_going_under_a_panel() {
        let mut ed = sculptable_editor();
        let mut t = Touches::default();
        let history = ed.history.undo_labels().count();
        // The test scene's model sits in the middle of the canvas.
        t.handle(&mut ed, 7, TouchPhase::Started, Vec2::new(400.0, 300.0), None, |_| false);
        assert!(t.viewport_active());
        assert!(ed.is_stroking(), "a press on the model starts a stroke");
        for i in 0..20 {
            // Ownership is not asked again while moving, even where a panel is.
            t.handle(&mut ed, 7, TouchPhase::Moved, Vec2::new(400.0 + i as f32 * 4.0, 300.0), None, |_| unreachable!());
        }
        assert!(ed.is_stroking(), "the stroke keeps going");
        t.handle(&mut ed, 7, TouchPhase::Ended, Vec2::new(480.0, 300.0), None, |_| unreachable!());
        ed.finish_released_stroke();
        assert!(ed.history.undo_labels().count() > history, "the stroke was recorded");
    }

    #[test]
    fn two_finger_navigation_counts_only_viewport_fingers() {
        let mut ed = sculptable_editor();
        let mut t = Touches::default();
        let cam = camera_of(&ed);
        // One finger holds a slider in a window; the other pans on empty canvas.
        t.handle(&mut ed, 1, TouchPhase::Started, Vec2::new(700.0, 100.0), None, |_| true);
        t.handle(&mut ed, 2, TouchPhase::Started, Vec2::new(780.0, 580.0), None, |_| false);
        for i in 0..10 {
            t.handle(
                &mut ed,
                1,
                TouchPhase::Moved,
                Vec2::new(700.0 - i as f32 * 30.0, 100.0),
                None,
                |_| unreachable!(),
            );
        }
        assert_eq!(camera_of(&ed), cam, "the interface finger alone moves nothing");
        // Two viewport fingers pinch: the camera moves.
        t.handle(&mut ed, 1, TouchPhase::Ended, Vec2::ZERO, None, |_| unreachable!());
        t.handle(&mut ed, 3, TouchPhase::Started, Vec2::new(20.0, 580.0), None, |_| false);
        for i in 0..10 {
            t.handle(&mut ed, 3, TouchPhase::Moved, Vec2::new(20.0 + i as f32 * 20.0, 580.0), None, |_| unreachable!());
        }
        assert_ne!(camera_of(&ed), cam, "a viewport pinch zooms");
        t.handle(&mut ed, 2, TouchPhase::Ended, Vec2::ZERO, None, |_| unreachable!());
        t.handle(&mut ed, 3, TouchPhase::Ended, Vec2::ZERO, None, |_| unreachable!());
        assert!(!t.viewport_active());
    }
}
