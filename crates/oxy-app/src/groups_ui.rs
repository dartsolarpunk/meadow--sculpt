//! Groups in the Pieces list: the group rows (fold, show/hide, lock, name,
//! drop pieces or groups on them, right-click menu), where the piece rows
//! go among them, the "+ Group" button and the Boolean tools row.
//!
//! The rows only report what was asked ([`GroupAction`]); the Pieces
//! panel applies it after the list is drawn, so a change to the pieces
//! never happens while their rows are being laid out.

use crate::boolean_ops::PieceBoolean;
use crate::editor::Editor;
use crate::tips;
use crate::widgets::{self, Icon};
use egui::{Color32, RichText, Stroke, Ui};

/// What goes in the Pieces list, in order: a group's row, or the piece row
/// `k` of the list the panel built (indented `extra` more levels, for the
/// groups it sits in).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    Group { id: u64, depth: usize },
    Row { k: usize, extra: usize },
}

/// A group dragged in the Pieces list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct GroupDrag(pub u64);

/// What a group row (or a piece row's group menu) asked for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum GroupAction {
    Select(u64),
    ToggleFold(u64),
    Hide(u64, bool),
    Lock(u64, bool),
    StartRename(u64),
    Rename(u64, String),
    AddInside(u64),
    /// A new group holding these pieces.
    NewWith(Vec<u64>),
    MovePieces(Vec<u64>, Option<u64>),
    MoveGroup(u64, Option<u64>),
    Ungroup(u64),
    Delete(u64),
    Boolean(u64, PieceBoolean),
}

/// Where the piece rows go among the groups. `rows` are the panel's piece
/// rows as `(piece index, depth)` in list order; each depth-0 row starts a
/// block (a piece with the pieces under it), which goes in the group of its
/// piece. Groups come first, then the pieces in no group. A folded group
/// hides what is in it, except while filtering by name, when only groups
/// holding a match are shown, unfolded.
pub(crate) fn arrange(scene: &oxy_doc::Scene, rows: &[(usize, usize)], filtering: bool) -> Vec<Slot> {
    // Blocks: (first row, end row, group).
    let mut blocks: Vec<(usize, usize, Option<u64>)> = Vec::new();
    for (k, &(index, depth)) in rows.iter().enumerate() {
        if depth == 0 || blocks.is_empty() {
            let group = scene.pieces.get(index).and_then(|p| scene.group_of(p.id));
            blocks.push((k, k + 1, group));
        } else if let Some(last) = blocks.last_mut() {
            last.1 = k + 1;
        }
    }
    let groups = &scene.groups;
    let has_rows = |g: u64| {
        let mut inside = groups.descendants(g);
        inside.push(g);
        blocks.iter().any(|b| b.2.is_some_and(|x| inside.contains(&x)))
    };
    let mut out = Vec::new();
    fn visit(
        out: &mut Vec<Slot>,
        groups: &oxy_doc::groups::Groups,
        blocks: &[(usize, usize, Option<u64>)],
        parent: Option<u64>,
        depth: usize,
        filtering: bool,
        has_rows: &dyn Fn(u64) -> bool,
    ) {
        for g in groups.children(parent) {
            if filtering && !has_rows(g) {
                continue;
            }
            out.push(Slot::Group { id: g, depth });
            let open = filtering || groups.get(g).is_some_and(|x| !x.collapsed);
            if !open {
                continue;
            }
            visit(out, groups, blocks, Some(g), depth + 1, filtering, has_rows);
            for &(start, end, _) in blocks.iter().filter(|b| b.2 == Some(g)) {
                out.extend((start..end).map(|k| Slot::Row { k, extra: depth + 1 }));
            }
        }
    }
    visit(&mut out, groups, &blocks, None, 0, filtering, &has_rows);
    for &(start, end, _) in blocks.iter().filter(|b| b.2.is_none_or(|g| groups.get(g).is_none())) {
        out.extend((start..end).map(|k| Slot::Row { k, extra: 0 }));
    }
    out
}

/// A small folder, drawn (open when unfolded).
fn paint_folder(p: &egui::Painter, rect: egui::Rect, open: bool, c: Color32) {
    let r = rect.shrink(1.0);
    let tab = egui::Rect::from_min_size(r.min, egui::vec2(r.width() * 0.45, r.height() * 0.25));
    p.rect_filled(tab, 1.0, c);
    let body = egui::Rect::from_min_max(egui::pos2(r.left(), r.top() + r.height() * 0.2), r.max);
    if open {
        p.rect_stroke(body, 1.5, Stroke::new(1.4, c), egui::StrokeKind::Inside);
    } else {
        p.rect_filled(body, 1.5, c);
    }
}

/// A padlock, drawn: closed when locked, open (shackle lifted) when not.
fn paint_lock(p: &egui::Painter, rect: egui::Rect, locked: bool, c: Color32) {
    let r = rect.shrink(2.0);
    let body = egui::Rect::from_min_max(egui::pos2(r.left(), r.center().y), r.max);
    p.rect_filled(body, 1.5, c);
    let w = r.width() * 0.32;
    let top = r.top() + if locked { 0.0 } else { -2.0 };
    let (lx, rx) = (r.center().x - w, r.center().x + w);
    let stroke = Stroke::new(1.5, c);
    p.line_segment([egui::pos2(lx, body.top()), egui::pos2(lx, top + w)], stroke);
    if locked {
        p.line_segment([egui::pos2(rx, body.top()), egui::pos2(rx, top + w)], stroke);
    }
    let arc: Vec<egui::Pos2> = (0..=8)
        .map(|k| {
            let t = std::f32::consts::PI * (1.0 + k as f32 / 8.0);
            egui::pos2(r.center().x + w * t.cos(), top + w + w * t.sin())
        })
        .collect();
    p.add(egui::Shape::line(arc, stroke));
}

/// A square toggle with a drawn icon (lock), sized like the row's other buttons.
fn lock_button(ui: &mut Ui, locked: bool, tip: &str) -> egui::Response {
    let size = egui::Vec2::splat(ui.spacing().interact_size.y.max(22.0));
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        if response.hovered() {
            ui.painter().rect_filled(rect, 5.0, v.widgets.hovered.weak_bg_fill);
        }
        let c = if locked { v.selection.stroke.color } else { v.weak_text_color().linear_multiply(0.6) };
        paint_lock(ui.painter(), rect.shrink(5.0), locked, c);
    }
    tips::hover(response, tip)
}

/// One group's row. Returns what was asked, if anything.
pub(crate) fn group_row(ui: &mut Ui, ed: &mut Editor, id: u64, depth: usize) -> Option<GroupAction> {
    let g = ed.scene.groups.get(id)?.clone();
    let count = ed.scene.pieces_in_group(id).len();
    let selected = ed.group_is_selected(id);
    let mut action = None;
    let (fill, stroke) =
        if selected { widgets::selected_look(ui.visuals(), 0.14) } else { (Color32::TRANSPARENT, Stroke::NONE) };
    let resp = ui
        .scope_builder(egui::UiBuilder::new().sense(egui::Sense::click()), |ui| {
            egui::Frame::new()
                .fill(fill)
                .stroke(stroke)
                .corner_radius(widgets::rounding(6.0))
                .inner_margin(egui::Margin::symmetric(2, 1))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if depth > 0 {
                            ui.allocate_space(egui::vec2(depth as f32 * 16.0, 20.0));
                        }
                        let grip = widgets::drag_handle(ui, "Drag onto another group to put this group inside it");
                        if grip.dragged() {
                            grip.dnd_set_drag_payload(GroupDrag(id));
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                        }
                        let fold_tip = if g.collapsed { "Show what's in this group" } else { "Fold this group" };
                        if widgets::fold_chevron(ui, !g.collapsed, fold_tip).clicked() {
                            action = Some(GroupAction::ToggleFold(id));
                        }
                        let (icon, tip) = if g.hidden {
                            (Icon::EyeOff, "Show this group and everything in it")
                        } else {
                            (Icon::Eye, "Hide this group and everything in it")
                        };
                        if widgets::icon_button(ui, icon, false, true, tip).clicked() {
                            action = Some(GroupAction::Hide(id, !g.hidden));
                        }
                        let lock_tip = if g.locked {
                            "Unlock: its pieces can be sculpted and moved again"
                        } else {
                            "Lock: nothing in this group can be sculpted, moved or deleted"
                        };
                        if lock_button(ui, g.locked, lock_tip).clicked() {
                            action = Some(GroupAction::Lock(id, !g.locked));
                        }
                        let (icon_rect, _) = ui.allocate_exact_size(egui::vec2(15.0, 14.0), egui::Sense::hover());
                        let tint = if g.hidden {
                            ui.visuals().text_color().linear_multiply(0.3)
                        } else {
                            Color32::from_rgb(214, 178, 96)
                        };
                        paint_folder(ui.painter(), icon_rect, !g.collapsed, tint);
                        if ed.renaming_group == Some(id) {
                            let edit_id = ui.make_persistent_id(("group_rename", id));
                            let r = ui.add(
                                egui::TextEdit::singleline(&mut ed.rename_text)
                                    .id(edit_id)
                                    .desired_width((ui.available_width() - 50.0).clamp(60.0, 160.0)),
                            );
                            let started = ui.make_persistent_id(("group_rename_started", id));
                            if !ui.data(|d| d.get_temp::<bool>(started).unwrap_or(false)) {
                                ui.data_mut(|d| d.insert_temp(started, true));
                                r.request_focus();
                                let mut state = egui::TextEdit::load_state(ui.ctx(), edit_id).unwrap_or_default();
                                state
                                    .cursor
                                    .set_char_range(Some(egui::text::CCursorRange::select_all_str(&ed.rename_text)));
                                state.store(ui.ctx(), edit_id);
                            }
                            if r.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                action = Some(GroupAction::Rename(id, ed.rename_text.clone()));
                                ed.renaming_group = None;
                                ui.data_mut(|d| d.remove::<bool>(started));
                            } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                ed.renaming_group = None;
                                ui.data_mut(|d| d.remove::<bool>(started));
                            }
                        } else {
                            let color = if selected {
                                ui.visuals().selection.stroke.color
                            } else if g.hidden {
                                ui.visuals().text_color().linear_multiply(0.4)
                            } else {
                                ui.visuals().strong_text_color()
                            };
                            let w = (ui.available_width() - 40.0).max(50.0);
                            let name = ui.add_sized(
                                egui::vec2(w, 18.0),
                                egui::Button::selectable(selected, RichText::new(&g.name).color(color).strong())
                                    .frame(false)
                                    .truncate(),
                            );
                            let name = tips::hover(
                                name,
                                "Click: pick everything in this group (the gizmo moves it as one). Double-click: rename",
                            );
                            if name.double_clicked() {
                                action = Some(GroupAction::StartRename(id));
                            } else if name.clicked() {
                                action = Some(GroupAction::Select(id));
                            }
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(count.to_string()).monospace().weak().small())
                                .on_hover_text(format!("{count} pieces in this group and the groups inside it"));
                        });
                    });
                });
        })
        .response;
    if resp.clicked() && action.is_none() {
        action = Some(GroupAction::Select(id));
    }
    if selected {
        let stripe = egui::Rect::from_min_max(
            egui::pos2(resp.rect.left(), resp.rect.top() + 1.0),
            egui::pos2(resp.rect.left() + 3.0, resp.rect.bottom() - 1.0),
        );
        ui.painter().rect_filled(stripe, widgets::rounding(1.5), ui.visuals().selection.stroke.color);
    }
    // Drop pieces or another group on the row: they go inside.
    if resp.contains_pointer() {
        let piece = resp.dnd_hover_payload::<crate::ui::PieceDrag>();
        let group = resp.dnd_hover_payload::<GroupDrag>().filter(|d| ed.scene.groups.can_move(d.0, Some(id)));
        if piece.is_some() || group.is_some() {
            let c = ui.visuals().selection.stroke.color;
            ui.painter().rect_stroke(resp.rect.expand(1.0), 4.0, Stroke::new(2.0, c), egui::StrokeKind::Inside);
        }
        if ui.input(|i| i.pointer.any_released()) {
            if let Some(d) = resp.dnd_release_payload::<crate::ui::PieceDrag>()
                && let Some(p) = ed.scene.pieces.get(d.0)
            {
                let selected = ed.selected_piece_ids();
                let ids = if selected.contains(&p.id) { selected } else { vec![p.id] };
                action = Some(GroupAction::MovePieces(ids, Some(id)));
            } else if let Some(d) = resp.dnd_release_payload::<GroupDrag>()
                && d.0 != id
            {
                action = Some(GroupAction::MoveGroup(d.0, Some(id)));
            }
        }
    }
    resp.context_menu(|ui| {
        ui.set_min_width(170.0);
        fn item(ui: &mut Ui, action: &mut Option<GroupAction>, label: &str, a: GroupAction) {
            if ui.button(label).clicked() {
                *action = Some(a);
                ui.close();
            }
        }
        item(ui, &mut action, "Pick everything in it", GroupAction::Select(id));
        item(ui, &mut action, "Rename", GroupAction::StartRename(id));
        item(ui, &mut action, "New group inside", GroupAction::AddInside(id));
        let picked = ed.selected_piece_ids();
        if !picked.is_empty() {
            item(
                ui,
                &mut action,
                &format!("Move picked pieces here ({})", picked.len()),
                GroupAction::MovePieces(picked, Some(id)),
            );
        }
        ui.menu_button("Put this group in…", |ui| {
            if g.parent.is_some() && ui.button("The top of the list").clicked() {
                action = Some(GroupAction::MoveGroup(id, None));
                ui.close();
            }
            for other in &ed.scene.groups.list {
                if other.id != id && Some(other.id) != g.parent && ed.scene.groups.can_move(id, Some(other.id)) {
                    let path = ed.scene.groups.path(other.id).join(" › ");
                    if ui.button(path).clicked() {
                        action = Some(GroupAction::MoveGroup(id, Some(other.id)));
                        ui.close();
                    }
                }
            }
        });
        ui.separator();
        item(ui, &mut action, if g.hidden { "Show" } else { "Hide" }, GroupAction::Hide(id, !g.hidden));
        item(ui, &mut action, if g.locked { "Unlock" } else { "Lock" }, GroupAction::Lock(id, !g.locked));
        ui.separator();
        ui.menu_button("Boolean on this group", |ui| {
            for op in PieceBoolean::ALL {
                if ui.button(op.label()).on_hover_text(op.tip()).clicked() {
                    action = Some(GroupAction::Boolean(id, op));
                    ui.close();
                }
            }
        });
        ui.separator();
        item(ui, &mut action, "Ungroup (keep the pieces)", GroupAction::Ungroup(id));
        item(ui, &mut action, "Delete group and its pieces", GroupAction::Delete(id));
    });
    action
}

/// The group items of a piece row's right-click menu, for `ids` (the
/// piece, or the pick it belongs to).
pub(crate) fn piece_group_menu(ui: &mut Ui, scene: &oxy_doc::Scene, ids: &[u64], action: &mut Option<GroupAction>) {
    if ids.is_empty() {
        return;
    }
    let label =
        if ids.len() > 1 { format!("Move {} pieces to group…", ids.len()) } else { "Move to group…".into() };
    ui.menu_button(label, |ui| {
        if ui.button("New group").clicked() {
            *action = Some(GroupAction::NewWith(ids.to_vec()));
            ui.close();
        }
        for g in &scene.groups.list {
            let here = ids.iter().all(|&p| scene.group_of(p) == Some(g.id));
            if ui.selectable_label(here, scene.groups.path(g.id).join(" › ")).clicked() {
                *action = Some(GroupAction::MovePieces(ids.to_vec(), Some(g.id)));
                ui.close();
            }
        }
    });
    if ids.iter().any(|&p| scene.group_of(p).is_some()) && ui.button("Take out of its group").clicked() {
        *action = Some(GroupAction::MovePieces(ids.to_vec(), None));
        ui.close();
    }
}

/// Do what a group row asked.
pub(crate) fn apply(ed: &mut Editor, action: GroupAction) {
    match action {
        GroupAction::Select(id) => {
            ed.select_group(id);
        }
        GroupAction::ToggleFold(id) => ed.toggle_group_collapsed(id),
        GroupAction::Hide(id, hidden) => {
            ed.set_group_hidden(id, hidden);
        }
        GroupAction::Lock(id, locked) => {
            ed.set_group_locked(id, locked);
        }
        GroupAction::StartRename(id) => {
            if let Some(g) = ed.scene.groups.get(id) {
                ed.rename_text = g.name.clone();
                ed.renaming_group = Some(id);
            }
        }
        GroupAction::Rename(id, name) => {
            ed.rename_group(id, &name);
        }
        GroupAction::NewWith(ids) => {
            ed.add_group_with_pieces(&ids);
        }
        GroupAction::AddInside(id) => {
            ed.add_empty_group(Some(id));
        }
        GroupAction::MovePieces(ids, group) => {
            ed.move_pieces_to_group(&ids, group);
        }
        GroupAction::MoveGroup(id, parent) => {
            ed.move_group(id, parent);
        }
        GroupAction::Ungroup(id) => {
            ed.ungroup(id);
        }
        GroupAction::Delete(id) => {
            ed.delete_group(id);
        }
        GroupAction::Boolean(id, op) => {
            if ed.select_group(id) {
                ed.boolean_picked(op);
            }
        }
    }
}

/// "+ Group" next to "+ Add": a new group holding the picked pieces.
pub(crate) fn add_group_button(ui: &mut Ui, ed: &mut Editor) {
    let n = if ed.scene.pieces.is_empty() { 0 } else { ed.selected_piece_ids().len() };
    let tip = match n {
        0 => "Add an empty group (a folder for pieces)".to_string(),
        1 => "Add a group holding the active piece (Ctrl/Cmd+click more pieces first to group them together)".into(),
        _ => format!("Add a group holding the {n} picked pieces"),
    };
    if tips::hover(ui.button("+ Group"), &tip).clicked() {
        ed.add_group();
    }
}

/// The Boolean tools on the picked pieces (or a picked group).
pub(crate) fn boolean_tools_row(ui: &mut Ui, ed: &mut Editor, busy: bool) {
    let n = ed.gizmo_pieces().len();
    if ed.scene.pieces.len() < 2 && n < 1 {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        let title = ui.label(RichText::new(format!("Picked ({n})")).weak());
        tips::hover(
            title,
            "Boolean tools on the active piece plus the pieces picked with Ctrl/Cmd+click, or a picked group",
        );
        for op in PieceBoolean::ALL {
            let least = if op == PieceBoolean::JoinRetessellate { 1 } else { 2 };
            let label = match op {
                PieceBoolean::JoinRetessellate => "Join & retessellate",
                other => other.label(),
            };
            let tip = if op == PieceBoolean::JoinRetessellate {
                format!("{} (now with the {})", op.tip(), crate::boolean_ops::RETESSELLATE_ENGINE)
            } else {
                op.tip().to_string()
            };
            if tips::hover(ui.add_enabled(!busy && n >= least, egui::Button::new(label)), &tip).clicked() {
                ed.boolean_picked(op);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_doc::{Piece, Scene};
    use oxy_mesh::primitives;

    #[test]
    fn rows_go_under_their_groups_and_folded_groups_hide_them() {
        let mut s = Scene::new(Piece::new("A", primitives::cube(1, 1.0)));
        s.pieces.push(Piece::new("B", primitives::cube(1, 1.0)));
        s.pieces.push(Piece::new("C", primitives::cube(1, 1.0)));
        s.pieces.push(Piece::new("C child", primitives::cube(1, 1.0)));
        let (b, c, child) = (s.pieces[1].id, s.pieces[2].id, s.pieces[3].id);
        s.set_parent(child, Some(c));
        let body = s.groups.add("Body", None);
        let inner = s.groups.add("Inner", Some(body));
        s.groups.members.insert(b, body);
        s.groups.members.insert(c, inner);
        // The panel's rows: A, B, C, C child (depth 1).
        let rows = [(0, 0), (1, 0), (2, 0), (3, 1)];
        let slots = arrange(&s, &rows, false);
        assert_eq!(
            slots,
            vec![
                Slot::Group { id: body, depth: 0 },
                Slot::Group { id: inner, depth: 1 },
                Slot::Row { k: 2, extra: 2 },
                Slot::Row { k: 3, extra: 2 },
                Slot::Row { k: 1, extra: 1 },
                Slot::Row { k: 0, extra: 0 },
            ]
        );
        s.groups.get_mut(body).unwrap().collapsed = true;
        assert_eq!(arrange(&s, &rows, false), vec![Slot::Group { id: body, depth: 0 }, Slot::Row { k: 0, extra: 0 }]);
        // Filtering for "A": only A's row is left, and no group holds it.
        assert_eq!(arrange(&s, &[(0, 0)], true), vec![Slot::Row { k: 0, extra: 0 }]);
        // Filtering for "B": Body opens to show it; Inner has nothing.
        assert_eq!(
            arrange(&s, &[(1, 0)], true),
            vec![Slot::Group { id: body, depth: 0 }, Slot::Row { k: 0, extra: 1 }]
        );
    }
}
