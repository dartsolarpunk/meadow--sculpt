//! Groups in the Pieces list (see `oxy_doc::groups`): add, rename, nest,
//! move pieces in and out, show and hide, lock, ungroup and pick a whole
//! group so the transform gizmo moves it as one. Every change is one undo
//! step; folding a group open or shut is view state and isn't.

use crate::editor::Editor;
use oxy_history::Step;

impl Editor {
    /// Record a change to the groups made by `change`, as one undo step
    /// with `extra` steps (visibility, parents) taken after it.
    fn change_groups(&mut self, label: &str, change: impl FnOnce(&mut Editor) -> Vec<Step>) -> bool {
        let previous = self.scene.groups.clone();
        let extra = change(self);
        if self.scene.groups == previous && extra.is_empty() {
            return false;
        }
        let mut steps = vec![Step::Groups { previous }];
        steps.extend(extra);
        self.history.record_compound(label.to_owned(), steps);
        true
    }

    /// The selected pieces at the top of their own hierarchy (children go
    /// along with their parent piece, so they aren't listed separately).
    fn selected_roots(&self) -> Vec<u64> {
        let selected = self.selected_piece_ids();
        let mut out: Vec<u64> = Vec::new();
        for &id in &selected {
            let root = self.scene.root_piece(id);
            let top = if selected.contains(&root) { root } else { id };
            if !out.contains(&top) {
                out.push(top);
            }
        }
        out
    }

    /// Pieces > + Group: a new group holding the selected pieces, placed
    /// where the active piece was (inside its group, if it had one). With
    /// no pieces it is an empty group at the top. Returns its id.
    pub fn add_group(&mut self) -> Option<u64> {
        let pieces = if self.scene.pieces.is_empty() { Vec::new() } else { self.selected_roots() };
        let parent = self.scene.try_active().and_then(|p| self.scene.group_of(p.id));
        self.new_group_with(parent, &pieces)
    }

    /// A new group holding `pieces`, where the first of them was.
    pub fn add_group_with_pieces(&mut self, pieces: &[u64]) -> Option<u64> {
        let parent = pieces.first().and_then(|&p| self.scene.group_of(p));
        self.new_group_with(parent, pieces)
    }

    /// A new empty group inside `parent` (or at the top).
    pub fn add_empty_group(&mut self, parent: Option<u64>) -> Option<u64> {
        self.new_group_with(parent, &[])
    }

    fn new_group_with(&mut self, parent: Option<u64>, pieces: &[u64]) -> Option<u64> {
        let name = self.scene.groups.unique_name("Group");
        let mut id = None;
        let label = format!("Add {name}");
        self.change_groups(&label, |ed| {
            let g = ed.scene.groups.add(name.clone(), parent);
            id = Some(g);
            ed.put_in_group(pieces, Some(g))
        });
        let n = pieces.len();
        self.status = match n {
            0 => format!("Added {name}: drag pieces onto it, or pick them and use Move to group"),
            1 => format!("Added {name} with 1 piece"),
            _ => format!("Added {name} with {n} pieces"),
        };
        if let Some(g) = id {
            self.selected_group = Some(g);
            self.renaming_group = Some(g);
            self.rename_text = name;
        }
        id
    }

    /// Set the group of `pieces` without recording; returns the parent
    /// steps for pieces that had to leave a parent piece in another group.
    fn put_in_group(&mut self, pieces: &[u64], group: Option<u64>) -> Vec<Step> {
        let mut steps = Vec::new();
        for &id in pieces {
            if self.scene.get(id).is_none() {
                continue;
            }
            // A piece under a parent piece is in the parent's group; to go
            // into another one it leaves its parent (and takes its children).
            if let Some(parent) = self.scene.parent_of(id)
                && self.scene.group_of(parent) != group
            {
                self.scene.set_parent(id, None);
                steps.push(Step::Parent { piece: id, previous: Some(parent) });
            }
            match group {
                Some(g) => {
                    self.scene.groups.members.insert(id, g);
                }
                None => {
                    self.scene.groups.members.remove(&id);
                }
            }
        }
        steps
    }

    /// Move pieces into group `group` (`None`: out of every group), as one
    /// undo step.
    pub fn move_pieces_to_group(&mut self, pieces: &[u64], group: Option<u64>) -> bool {
        if group.is_some_and(|g| self.scene.groups.get(g).is_none()) {
            return false;
        }
        let pieces: Vec<u64> = pieces
            .iter()
            .copied()
            .filter(|&p| self.scene.get(p).is_some() && self.scene.group_of(p) != group)
            .collect();
        if pieces.is_empty() {
            return false;
        }
        let name = group.and_then(|g| self.scene.groups.get(g)).map(|g| g.name.clone());
        let label = match &name {
            Some(n) => format!("Move {} to {n}", count_label(pieces.len())),
            None => format!("Take {} out of groups", count_label(pieces.len())),
        };
        let done = self.change_groups(&label, |ed| ed.put_in_group(&pieces, group));
        if done {
            self.status = label;
        }
        done
    }

    /// Put group `id` inside `parent` (`None`: the top). Refused if that
    /// would put it inside itself.
    pub fn move_group(&mut self, id: u64, parent: Option<u64>) -> bool {
        if !self.scene.groups.can_move(id, parent) || self.scene.groups.get(id).is_some_and(|g| g.parent == parent) {
            return false;
        }
        let name = self.scene.groups.get(id).map(|g| g.name.clone()).unwrap_or_default();
        let label = format!("Move group {name}");
        self.change_groups(&label, |ed| {
            if let Some(g) = ed.scene.groups.get_mut(id) {
                g.parent = parent;
            }
            // Keep the list order: a group moved in comes after its new siblings.
            if let Some(at) = ed.scene.groups.list.iter().position(|g| g.id == id) {
                let g = ed.scene.groups.list.remove(at);
                ed.scene.groups.list.push(g);
            }
            Vec::new()
        })
    }

    pub fn rename_group(&mut self, id: u64, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() || self.scene.groups.get(id).is_none_or(|g| g.name == name) {
            return false;
        }
        let name: String = name.chars().take(oxy_doc::groups::MAX_NAME_CHARS).collect();
        self.change_groups(&format!("Rename group to {name}"), |ed| {
            if let Some(g) = ed.scene.groups.get_mut(id) {
                g.name = name.clone();
            }
            Vec::new()
        })
    }

    /// Remove group `id`, keeping its pieces and subgroups (they move up a level).
    pub fn ungroup(&mut self, id: u64) -> bool {
        let Some(name) = self.scene.groups.get(id).map(|g| g.name.clone()) else { return false };
        let done = self.change_groups(&format!("Ungroup {name}"), |ed| {
            ed.scene.groups.ungroup(id);
            Vec::new()
        });
        if done {
            if self.selected_group == Some(id) {
                self.selected_group = None;
            }
            self.status = format!("Ungrouped {name}: its pieces stay");
        }
        done
    }

    /// Delete group `id` with every piece and group in it, as one undo step.
    pub fn delete_group(&mut self, id: u64) -> bool {
        let Some(name) = self.scene.groups.get(id).map(|g| g.name.clone()) else { return false };
        if self.scene.groups.locked(id) {
            self.status = format!("{name} is locked: unlock it first");
            return false;
        }
        if self.job.is_some() {
            self.status = "Wait for the running operation to finish first".into();
            return false;
        }
        self.pointer_up();
        let pieces = self.scene.pieces_in_group(id);
        let inside = self.scene.groups.descendants(id);
        let done = self.change_groups(&format!("Delete group {name}"), |ed| {
            ed.scene.groups.list.retain(|g| g.id != id && !inside.contains(&g.id));
            let mut steps = Vec::new();
            // From the back, so the saved places stay right for undo.
            for i in (0..ed.scene.pieces.len()).rev() {
                if pieces.contains(&ed.scene.pieces[i].id) {
                    let piece = ed.scene.pieces.remove(i);
                    ed.piece_pick.retain(|&p| p != piece.id);
                    steps.push(Step::Removed { index: i, piece: Box::new(piece) });
                }
            }
            if !ed.scene.pieces.is_empty() {
                let at = ed.scene.active_index();
                ed.scene.set_active(at);
            }
            steps
        });
        if done {
            self.selected_group = None;
            self.status = format!("Deleted {name} and {} (Undo brings them back)", count_label(pieces.len()));
        }
        done
    }

    /// Fold group `id` open or shut in the Pieces list.
    pub fn toggle_group_collapsed(&mut self, id: u64) {
        if let Some(g) = self.scene.groups.get_mut(id) {
            g.collapsed = !g.collapsed;
        }
    }

    /// Hide group `id` and everything in it, or show it all again.
    pub fn set_group_hidden(&mut self, id: u64, hidden: bool) -> bool {
        let Some(name) = self.scene.groups.get(id).map(|g| g.name.clone()) else { return false };
        let pieces = self.scene.pieces_in_group(id);
        let label = format!("{} {name}", if hidden { "Hide" } else { "Show" });
        self.scene.end_solo();
        let done = self.change_groups(&label, |ed| {
            if let Some(g) = ed.scene.groups.get_mut(id) {
                g.hidden = hidden;
            }
            // Showing a group also shows the groups inside it that were hidden.
            if !hidden {
                for d in ed.scene.groups.descendants(id) {
                    if let Some(g) = ed.scene.groups.get_mut(d) {
                        g.hidden = false;
                    }
                }
            }
            let mut steps = Vec::new();
            for p in &pieces {
                if let Some(piece) = ed.scene.get_mut(*p)
                    && piece.visible == hidden
                {
                    piece.visible = !hidden;
                    steps.push(Step::Visible { piece: *p, previous: hidden });
                }
            }
            steps
        });
        if done {
            self.status = label;
        }
        done
    }

    /// Lock group `id` (nothing in it can be sculpted, moved or deleted) or unlock it.
    pub fn set_group_locked(&mut self, id: u64, locked: bool) -> bool {
        let Some(name) = self.scene.groups.get(id).map(|g| g.name.clone()) else { return false };
        let label = format!("{} {name}", if locked { "Lock" } else { "Unlock" });
        let done = self.change_groups(&label, |ed| {
            if let Some(g) = ed.scene.groups.get_mut(id) {
                g.locked = locked;
            }
            Vec::new()
        });
        if done {
            self.status = if locked { format!("Locked {name}: its pieces can't be changed") } else { label };
        }
        done
    }

    /// Pick every visible piece in group `id`: the first becomes active and
    /// the rest are picked, so the transform gizmo, Join and the Boolean
    /// tools work on the whole group.
    pub fn select_group(&mut self, id: u64) -> bool {
        let Some(name) = self.scene.groups.get(id).map(|g| g.name.clone()) else { return false };
        let pieces: Vec<u64> = self
            .scene
            .pieces_in_group(id)
            .into_iter()
            .filter(|p| self.scene.get(*p).is_some_and(|p| p.visible))
            .collect();
        self.selected_group = Some(id);
        let Some((&first, rest)) = pieces.split_first() else {
            self.status = format!("{name} has no visible pieces");
            return false;
        };
        if let Some(i) = self.scene.index_of(first) {
            self.scene.set_active(i);
        }
        self.piece_pick = rest.to_vec();
        self.piece_select_anchor = Some(first);
        self.status = format!("Picked {name}: {} (the transform gizmo moves them together)", count_label(pieces.len()));
        true
    }

    /// Whether group `id` is what's picked now (all its visible pieces, nothing else).
    pub fn group_is_selected(&self, id: u64) -> bool {
        if self.selected_group != Some(id) {
            return false;
        }
        let mut want: Vec<u64> = self
            .scene
            .pieces_in_group(id)
            .into_iter()
            .filter(|p| self.scene.get(*p).is_some_and(|p| p.visible))
            .collect();
        let mut have = self.selected_piece_ids();
        want.sort_unstable();
        have.sort_unstable();
        !want.is_empty() && want == have
    }

    /// If piece `id` is in a locked group, say so and return true.
    pub(crate) fn refuse_locked(&mut self, id: u64) -> bool {
        if !self.scene.piece_locked(id) {
            return false;
        }
        let group = self.scene.group_of(id).and_then(|g| {
            let locked = std::iter::once(g).chain(self.scene.groups.ancestors(g));
            locked.filter_map(|g| self.scene.groups.get(g)).find(|g| g.locked).map(|g| g.name.clone())
        });
        let piece = self.scene.get(id).map(|p| p.name.clone()).unwrap_or_default();
        self.status = format!("{piece} is in the locked group {}: unlock it first", group.unwrap_or_default());
        true
    }

    /// [`Self::refuse_locked`] for the active piece and the picked pieces.
    pub(crate) fn refuse_locked_selection(&mut self) -> bool {
        self.selected_piece_ids().into_iter().any(|id| self.refuse_locked(id))
    }

    /// The group path of each piece, for exports (outermost first).
    pub(crate) fn export_group_path(&self, id: u64) -> Vec<String> {
        self.scene.group_path(id)
    }

    /// Rebuild groups read from an imported file (GLB, glTF or OBJ) for the
    /// pieces just added, matched by name in order. Part of the import's
    /// undo step when called before it is recorded; returns how many pieces
    /// went into groups.
    pub(crate) fn apply_imported_groups(&mut self, added: &[u64], paths: &[(String, Vec<String>)]) -> usize {
        let mut used = vec![false; paths.len()];
        let mut n = 0;
        for &id in added {
            let Some(name) = self.scene.get(id).map(|p| p.name.clone()) else { continue };
            let Some(k) = (0..paths.len()).find(|&k| !used[k] && paths[k].0 == name) else { continue };
            used[k] = true;
            let mut parent = None;
            for part in &paths[k].1 {
                let existing =
                    self.scene.groups.list.iter().find(|g| g.parent == parent && &g.name == part).map(|g| g.id);
                parent = Some(existing.unwrap_or_else(|| self.scene.groups.add(part.clone(), parent)));
            }
            if let Some(g) = parent {
                self.scene.groups.members.insert(id, g);
                n += 1;
            }
        }
        n
    }
}

fn count_label(n: usize) -> String {
    if n == 1 { "1 piece".into() } else { format!("{n} pieces") }
}

#[cfg(test)]
mod tests {
    use crate::editor::Editor;
    use crate::pose::GizmoMode;
    use glam::Vec3;
    use oxy_doc::Piece;
    use oxy_mesh::primitives;

    /// Three pieces: Sphere (active), Cube, Ball.
    fn editor() -> Editor {
        let mut e = Editor::for_tests();
        e.scene.pieces.push(Piece::new("Cube", primitives::cube(4, 0.5)));
        e.scene.pieces.push(Piece::new("Ball", primitives::icosphere(2, 0.3)));
        e
    }

    fn id(e: &Editor, name: &str) -> u64 {
        e.scene.pieces.iter().find(|p| p.name == name).unwrap().id
    }

    #[test]
    fn add_group_from_the_pick_nest_rename_and_undo() {
        let mut e = editor();
        let first = e.scene.active().id;
        let cube = id(&e, "Cube");
        e.piece_pick = vec![cube];
        let g = e.add_group().unwrap();
        assert_eq!(e.scene.group_of(first), Some(g));
        assert_eq!(e.scene.group_of(cube), Some(g));
        assert_eq!(e.scene.group_of(id(&e, "Ball")), None);
        assert!(e.rename_group(g, "Body"));
        // A group inside it, and the ball moved in.
        let inner = e.add_empty_group(Some(g)).unwrap();
        assert!(e.move_pieces_to_group(&[id(&e, "Ball")], Some(inner)));
        assert_eq!(e.scene.group_path(id(&e, "Ball")), vec!["Body".to_string(), "Group".to_string()]);
        // Not into itself.
        assert!(!e.move_group(g, Some(inner)));
        // Each change is one undo step.
        e.undo();
        assert_eq!(e.scene.group_of(id(&e, "Ball")), None);
        e.undo();
        assert!(e.scene.groups.get(inner).is_none());
        e.undo();
        assert_eq!(e.scene.groups.get(g).unwrap().name, "Group");
        e.undo();
        assert!(e.scene.groups.is_empty());
        e.redo();
        assert_eq!(e.scene.group_of(cube), Some(g));
    }

    #[test]
    fn hide_and_lock_cover_everything_inside() {
        let mut e = editor();
        let g = e.add_empty_group(None).unwrap();
        let inner = e.add_empty_group(Some(g)).unwrap();
        let (cube, ball) = (id(&e, "Cube"), id(&e, "Ball"));
        e.move_pieces_to_group(&[cube], Some(g));
        e.move_pieces_to_group(&[ball], Some(inner));
        assert!(e.set_group_hidden(g, true));
        assert!(!e.scene.get(cube).unwrap().visible && !e.scene.get(ball).unwrap().visible);
        assert!(e.scene.active().visible, "pieces outside stay");
        e.undo();
        assert!(e.scene.get(ball).unwrap().visible);
        e.redo();
        assert!(e.set_group_hidden(g, false));
        assert!(e.scene.get(ball).unwrap().visible);
        // Locked: no gizmo move, no sculpt, no delete.
        assert!(e.set_group_locked(g, true));
        assert!(e.scene.piece_locked(ball), "the lock covers groups inside");
        let i = e.scene.index_of(ball).unwrap();
        e.scene.set_active(i);
        let before = e.scene.get(ball).unwrap().mesh.positions.clone();
        e.toggle_gizmo(GizmoMode::Move);
        e.gizmo_numeric.offset = Vec3::X;
        e.apply_gizmo_numeric();
        assert_eq!(e.scene.get(ball).unwrap().mesh.positions, before);
        assert!(e.status.contains("locked"), "{}", e.status);
        assert!(!e.delete_group(g));
        e.set_group_locked(g, false);
        e.gizmo_numeric.offset = Vec3::X;
        e.apply_gizmo_numeric();
        assert_ne!(e.scene.get(ball).unwrap().mesh.positions, before);
    }

    #[test]
    fn picking_a_group_moves_it_as_one() {
        let mut e = editor();
        let (cube, ball) = (id(&e, "Cube"), id(&e, "Ball"));
        let g = e.add_empty_group(None).unwrap();
        e.move_pieces_to_group(&[cube, ball], Some(g));
        assert!(e.select_group(g));
        assert!(e.group_is_selected(g));
        assert_eq!(e.gizmo_pieces().len(), 2);
        let c0 = e.scene.get(cube).unwrap().mesh.bounds().center();
        let b0 = e.scene.get(ball).unwrap().mesh.bounds().center();
        let s0 = e.scene.pieces[0].mesh.bounds().center();
        e.toggle_gizmo(GizmoMode::Move);
        e.gizmo_numeric.offset = Vec3::new(0.0, 2.0, 0.0);
        assert!(e.set_group_numeric());
        let c1 = e.scene.get(cube).unwrap().mesh.bounds().center();
        let b1 = e.scene.get(ball).unwrap().mesh.bounds().center();
        assert!((c1 - c0 - Vec3::Y * 2.0).length() < 1e-4 && (b1 - b0 - Vec3::Y * 2.0).length() < 1e-4);
        assert_eq!(e.scene.pieces[0].mesh.bounds().center(), s0, "the piece outside the group stays");
        e.undo();
        assert!((e.scene.get(cube).unwrap().mesh.bounds().center() - c0).length() < 1e-5, "one undo step");
        assert!((e.scene.get(ball).unwrap().mesh.bounds().center() - b0).length() < 1e-5);
    }

    #[test]
    fn ungroup_and_delete_group() {
        let mut e = editor();
        let (cube, ball) = (id(&e, "Cube"), id(&e, "Ball"));
        let g = e.add_empty_group(None).unwrap();
        e.move_pieces_to_group(&[cube, ball], Some(g));
        assert!(e.ungroup(g));
        assert_eq!(e.scene.pieces.len(), 3);
        assert_eq!(e.scene.group_of(cube), None);
        e.undo();
        assert_eq!(e.scene.group_of(cube), Some(g));
        assert!(e.delete_group(g));
        assert_eq!(e.scene.pieces.len(), 1);
        e.undo();
        assert_eq!(e.scene.pieces.len(), 3);
        assert_eq!(e.scene.group_of(ball), Some(g));
    }

    #[test]
    fn a_child_piece_leaves_its_parent_to_join_another_group() {
        let mut e = editor();
        let (cube, ball) = (id(&e, "Cube"), id(&e, "Ball"));
        e.scene.set_parent(ball, Some(cube));
        let g = e.add_empty_group(None).unwrap();
        e.move_pieces_to_group(&[cube], Some(g));
        assert_eq!(e.scene.group_of(ball), Some(g), "children go with their parent");
        let other = e.add_empty_group(None).unwrap();
        e.move_pieces_to_group(&[ball], Some(other));
        assert_eq!(e.scene.parent_of(ball), None);
        assert_eq!(e.scene.group_of(ball), Some(other));
        e.undo();
        assert_eq!(e.scene.parent_of(ball), Some(cube), "undo puts the parent back");
    }

    #[test]
    fn imported_group_paths_rebuild_the_tree() {
        let mut e = editor();
        let (cube, ball) = (id(&e, "Cube"), id(&e, "Ball"));
        let paths = vec![
            ("Cube".to_string(), vec!["Body".to_string()]),
            ("Ball".to_string(), vec!["Body".to_string(), "Eyes".to_string()]),
        ];
        assert_eq!(e.apply_imported_groups(&[cube, ball], &paths), 2);
        assert_eq!(e.scene.group_path(ball), vec!["Body".to_string(), "Eyes".to_string()]);
        assert_eq!(e.scene.groups.list.len(), 2, "Body is made once");
        assert_eq!(e.export_group_path(cube), vec!["Body".to_string()]);
    }
}
