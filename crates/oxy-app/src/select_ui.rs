//! The Select tool's pane in the settings panel, and the strip of controls
//! over the viewport while it is open.

use crate::editor::{Editor, SelectShape};
use crate::panel_kit::{caption, cells, columns_for, note};
use crate::select_tool::SelectCombine;
use crate::tips;
use crate::widgets::SwitchExt as _;
use egui::Ui;

/// The pane: the shape, how shapes combine, and what to do with the selection.
pub(crate) fn pane(ui: &mut Ui, ed: &mut Editor) {
    if crate::ui::pane_title(ui, "Select", "Leave the Select tool, ready to work on what is selected") {
        ed.finish_select_tool();
        return;
    }
    note(ui, format!("{}. Two fingers move the view.", ed.select_hint()));
    caption(ui, "Pick");
    cells(ui, 2, |c| {
        if c.choice(
            ed.select_objects,
            "Whole objects",
            "A pointer: tap objects to pick them, or drag a box over several",
        ) {
            ed.set_select_objects(true);
        }
        if c.choice(!ed.select_objects, "Part of one", "Draw a shape over part of the active object") {
            ed.set_select_objects(false);
        }
    });
    if ed.select_objects {
        objects_pane(ui, ed);
        return;
    }
    caption(ui, "Shape");
    let labels: Vec<&str> = SelectShape::ALL.iter().map(|s| s.label()).collect();
    let cols = columns_for(ui, &labels, 3);
    cells(ui, cols, |c| {
        for (shape, tip) in crate::ui::selection_shapes() {
            if c.choice(ed.selection_shape == shape, shape.label(), tip) {
                ed.selection_shape = shape;
                ed.status = ed.select_hint().into();
            }
        }
    });
    caption(ui, "Next shape");
    cells(ui, 3, |c| {
        for how in SelectCombine::ALL {
            if c.choice(ed.select_combine == how, how.label(), how.tip()) {
                ed.select_combine = how;
            }
        }
    });
    ui.switch(&mut ed.select_through, "Through the model")
        .on_hover_text("On: the far side is selected too. Off: only the surface you can see.");
    if ed.symmetry().transforms().len() > 1 {
        ui.switch(&mut ed.select_mirror, "Both sides (Symmetry is on)")
            .on_hover_text("On: the mirrored part is selected too. Off: only where you draw.");
    }

    let some = ed.has_selection();
    let hidden = ed.scene.try_active().is_some_and(|p| p.mesh.any_hidden());
    caption(ui, "Change the selection");
    cells(ui, 2, |c| {
        if c.button(true, "Select all", "Select the whole visible surface") {
            ed.fill_mask();
        }
        if c.button(some, "Clear", "Select nothing") {
            ed.clear_selection();
        }
        if c.button(some, "Invert", "Select everything that isn't selected, and the other way round") {
            ed.invert_mask();
        }
        if c.button(some, "Soften edge", "Fade the edge of the selection, so changes blend in") {
            ed.edit_mesh_mask("Soften selection", |m| m.blur_mask(4));
        }
        if c.button(some, "Grow", "Make the selection a little bigger") {
            ed.edit_mesh_mask("Grow selection", |m| m.grow_mask(true));
        }
        if c.button(some, "Shrink", "Make the selection a little smaller") {
            ed.edit_mesh_mask("Shrink selection", |m| m.grow_mask(false));
        }
    });
    caption(ui, "Use the selection");
    cells(ui, 2, |c| {
        if c.button(some, "Sculpt only here", "Leave this tool: brushes change only the selected part") {
            ed.finish_select_tool();
        }
        if c.button(some, "Move, turn, scale", "Put the transform handles on the selected part") {
            ed.move_selection();
        }
        if c.button(some, "Protect it", "Leave this tool: brushes leave the selected part alone") {
            ed.protect_selection();
        }
        if c.button(some, "New piece", "Split the selected part off as a piece of its own") {
            ed.split_masked();
        }
        if c.button(some, "Make a group", "Give the selected part a face group and color of its own") {
            ed.perform_command(crate::keymap::CommandId::GroupFromMask);
        }
        if c.button(some, "Delete it", "Remove the selected part of the surface. Undo brings it back.") {
            ed.delete_selection();
        }
        if c.button(some, "Hide it", "Hide the selected part of the surface") {
            ed.hide_selection();
        }
        if c.button(some, "Hide the rest", "Show only the selected part of the surface") {
            ed.show_only_selection();
        }
        if hidden && c.button(true, "Show all", "Show every hidden part of this piece again") {
            ed.edit_faces("Show all", oxy_mesh::Mesh::show_all);
        }
    });
    if !some {
        note(ui, "These work once something is selected.");
    }
    ui.add_space(6.0);
}

/// The pointer's part of the pane: how taps combine, what is picked and what to do with it.
fn objects_pane(ui: &mut Ui, ed: &mut Editor) {
    caption(ui, "Next tap");
    cells(ui, 3, |c| {
        for (how, tip) in [
            (SelectCombine::New, "Each tap or box replaces what was picked"),
            (SelectCombine::Add, "Each tap or box adds to what is picked; tap an object again to take it out"),
            (SelectCombine::Remove, "Each tap or box takes objects out"),
        ] {
            if c.choice(ed.select_combine == how, how.label(), tip) {
                ed.select_combine = how;
                ed.status = ed.select_hint().into();
            }
        }
    });
    ui.switch(&mut ed.select_groups, "Pick whole groups")
        .on_hover_text("On: tapping an object in a group picks everything in that group.");
    let ids = ed.selected_piece_ids();
    let names: Vec<String> = ids.iter().filter_map(|&id| ed.scene.get(id).map(|p| p.name.clone())).collect();
    caption(ui, &format!("Picked ({})", names.len()));
    let shown = names.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
    note(ui, if names.len() > 6 { format!("{shown} and {} more", names.len() - 6) } else { shown });
    let many = ids.len() > 1;
    let group = ids.first().and_then(|&id| ed.scene.group_of(id));
    cells(ui, 2, |c| {
        if c.button(true, "Pick all", "Pick every visible object") {
            let all: Vec<u64> = ed.scene.pieces.iter().map(|p| p.id).collect();
            ed.pick_objects(&all, SelectCombine::Add);
        }
        if c.button(many, "Pick only one", "Keep just the first one picked") {
            ed.pick_objects(&ids[..1], SelectCombine::New);
        }
        if c.button(group.is_some(), "Pick its group", "Pick everything in the same group as the first object")
            && let Some(g) = group
        {
            ed.select_group(g);
        }
        if c.button(true, "Put in a group", "Make a group of what is picked, so it can be picked as one") {
            ed.add_group();
        }
        if c.button(group.is_some(), "Ungroup", "Take that group apart; the objects stay")
            && let Some(g) = group
        {
            ed.ungroup(g);
        }
    });
    caption(ui, "Use them");
    cells(ui, 2, |c| {
        if c.button(true, "Move, turn, scale", "Put the transform handles on everything picked") {
            ed.move_selection();
        }
        if c.button(
            true,
            "Cloth…",
            "Open the cloth window with these objects: choose which are cloth and which are solid",
        ) {
            ed.finish_select_tool();
            ed.drape_open();
        }
    });
    ui.add_space(6.0);
}

/// Over the viewport: what to do, New / Add / Remove, and Done, so the tool
/// can be used with the settings panel closed.
pub(crate) fn viewport_bar(ui: &mut Ui, ed: &mut Editor) {
    for how in SelectCombine::ALL {
        let r = ui.add(egui::Button::new(how.label()).selected(ed.select_combine == how).frame(true));
        if tips::hover(r, how.tip()).clicked() {
            ed.select_combine = how;
        }
    }
    if ed.select_objects {
        let r = ui.add(egui::Button::new("Groups").selected(ed.select_groups).frame(true));
        if tips::hover(r, "Pick everything in the group of the object you tap").clicked() {
            ed.select_groups = !ed.select_groups;
        }
        let r = ui.add_enabled(ed.selected_piece_ids().len() > 1, egui::Button::new("Group them"));
        if tips::hover(r, "Put what is picked in a group").clicked() {
            ed.add_group();
        }
        if tips::hover(ui.button("Cloth…"), "Simulate these objects as cloth and solids").clicked() {
            ed.finish_select_tool();
            ed.drape_open();
            return;
        }
    } else if ui.add_enabled(ed.has_selection(), egui::Button::new("Clear")).clicked() {
        ed.clear_selection();
    }
    if ui.button("Done").clicked() {
        ed.finish_select_tool();
    }
}
