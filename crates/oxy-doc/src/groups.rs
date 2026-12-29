//! Groups in the Pieces list: named folders that hold pieces and other
//! groups (nesting), so a model made of many parts can be organised, shown
//! and hidden, locked, moved as one and exported with its structure.
//!
//! A group owns no geometry. Each piece belongs to at most one group
//! ([`Groups::members`]); a piece parented under another piece (see
//! [`crate::Piece::parent`]) belongs to the group of the piece at the top of
//! its chain, so a hierarchy never straddles two groups. Groups are
//! addressed by a session id in a [`crate::Scene`] and by their place in the
//! list in a file ([`SavedGroups`], the `GRPS` section of `.oxb`).

use std::collections::BTreeMap;

/// Longest group name kept, in characters.
pub const MAX_NAME_CHARS: usize = 256;
/// Most groups a file may hold.
pub const MAX_GROUPS: usize = 4096;
/// Largest `GRPS` section accepted when reading.
pub const MAX_BYTES: u64 = 8 + (MAX_GROUPS as u64) * (9 + 4 * MAX_NAME_CHARS as u64) + 8 * 1_000_000;

/// One group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// Stable within a session (shares the piece id counter, so it never
    /// equals a piece id).
    pub id: u64,
    pub name: String,
    /// The group this one sits in; `None` is the top of the list.
    pub parent: Option<u64>,
    /// Folded in the Pieces list (its contents not shown).
    pub collapsed: bool,
    /// Hidden with everything in it.
    pub hidden: bool,
    /// Locked: nothing in it can be sculpted, moved or changed.
    pub locked: bool,
}

/// The groups of a scene and which pieces are in them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Groups {
    /// Every group, in list order (a group's subgroups are those whose
    /// `parent` is its id, in this order).
    pub list: Vec<Group>,
    /// Piece id to group id. Entries for pieces that no longer exist, or
    /// groups that were removed, are ignored.
    pub members: BTreeMap<u64, u64>,
}

impl Groups {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Add a group named `name` inside `parent` (or at the top) and return its id.
    pub fn add(&mut self, name: impl Into<String>, parent: Option<u64>) -> u64 {
        let id = crate::new_piece_id();
        let parent = parent.filter(|p| self.get(*p).is_some());
        let name: String = name.into().chars().take(MAX_NAME_CHARS).collect();
        self.list.push(Group { id, name, parent, collapsed: false, hidden: false, locked: false });
        id
    }

    pub fn get(&self, id: u64) -> Option<&Group> {
        self.list.iter().find(|g| g.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Group> {
        self.list.iter_mut().find(|g| g.id == id)
    }

    /// The groups directly inside `parent` (`None`: the top level), in list order.
    pub fn children(&self, parent: Option<u64>) -> Vec<u64> {
        self.list.iter().filter(|g| g.parent == parent).map(|g| g.id).collect()
    }

    /// The groups `id` sits in, innermost first.
    pub fn ancestors(&self, id: u64) -> Vec<u64> {
        let mut out = Vec::new();
        let mut cur = self.get(id).and_then(|g| g.parent);
        while let Some(p) = cur {
            if p == id || out.contains(&p) {
                break;
            }
            out.push(p);
            cur = self.get(p).and_then(|g| g.parent);
        }
        out
    }

    /// Every group inside `id`, at any depth, depth first in list order.
    pub fn descendants(&self, id: u64) -> Vec<u64> {
        let mut out = Vec::new();
        let mut stack: Vec<u64> = self.children(Some(id)).into_iter().rev().collect();
        while let Some(g) = stack.pop() {
            if g == id || out.contains(&g) {
                continue;
            }
            out.push(g);
            stack.extend(self.children(Some(g)).into_iter().rev());
        }
        out
    }

    /// Whether group `id` can be put inside `parent` without putting it in itself.
    pub fn can_move(&self, id: u64, parent: Option<u64>) -> bool {
        match parent {
            None => self.get(id).is_some(),
            Some(p) => p != id && self.get(id).is_some() && self.get(p).is_some() && !self.descendants(id).contains(&p),
        }
    }

    /// The names from the outermost group down to `id`.
    pub fn path(&self, id: u64) -> Vec<String> {
        let Some(g) = self.get(id) else { return Vec::new() };
        let mut out: Vec<String> =
            self.ancestors(id).iter().rev().filter_map(|a| self.get(*a).map(|g| g.name.clone())).collect();
        out.push(g.name.clone());
        out
    }

    /// Hidden itself or inside a hidden group.
    pub fn hidden(&self, id: u64) -> bool {
        std::iter::once(id).chain(self.ancestors(id)).any(|g| self.get(g).is_some_and(|g| g.hidden))
    }

    /// Locked itself or inside a locked group.
    pub fn locked(&self, id: u64) -> bool {
        std::iter::once(id).chain(self.ancestors(id)).any(|g| self.get(g).is_some_and(|g| g.locked))
    }

    /// The group piece `piece` is listed in, if it exists.
    pub fn member_of(&self, piece: u64) -> Option<u64> {
        self.members.get(&piece).copied().filter(|g| self.get(*g).is_some())
    }

    /// Remove group `id`, keeping what was in it: its subgroups and pieces
    /// move up into the group it was in (Ungroup).
    pub fn ungroup(&mut self, id: u64) -> bool {
        let Some(at) = self.list.iter().position(|g| g.id == id) else { return false };
        let parent = self.list[at].parent;
        self.list.remove(at);
        for g in &mut self.list {
            if g.parent == Some(id) {
                g.parent = parent;
            }
        }
        let moved: Vec<u64> = self.members.iter().filter(|(_, g)| **g == id).map(|(p, _)| *p).collect();
        for p in moved {
            match parent {
                Some(parent) => {
                    self.members.insert(p, parent);
                }
                None => {
                    self.members.remove(&p);
                }
            }
        }
        true
    }

    /// A name not used by another group, based on `base`.
    pub fn unique_name(&self, base: &str) -> String {
        if !self.list.iter().any(|g| g.name == base) {
            return base.to_string();
        }
        (2..).map(|n| format!("{base} {n}")).find(|n| !self.list.iter().any(|g| &g.name == n)).expect("infinite")
    }

    /// The file form, pieces by `piece_index` (pieces it can't place are dropped).
    pub fn to_saved(&self, mut piece_index: impl FnMut(u64) -> Option<u32>) -> SavedGroups {
        let index = |id: u64| self.list.iter().position(|g| g.id == id).map(|i| i as u32);
        let groups = self
            .list
            .iter()
            .map(|g| SavedGroup {
                name: g.name.clone(),
                parent: g.parent.and_then(index),
                collapsed: g.collapsed,
                hidden: g.hidden,
                locked: g.locked,
            })
            .collect();
        let members = self
            .members
            .iter()
            .filter_map(|(&p, &g)| Some((piece_index(p)?, index(g)?)))
            .collect::<BTreeMap<_, _>>()
            .into_iter()
            .collect();
        SavedGroups { groups, members }
    }

    /// Back from the file form, pieces by `piece_id`, with new group ids.
    pub fn from_saved(saved: &SavedGroups, mut piece_id: impl FnMut(u32) -> Option<u64>) -> Self {
        let ids: Vec<u64> = saved.groups.iter().map(|_| crate::new_piece_id()).collect();
        let list = saved
            .groups
            .iter()
            .zip(&ids)
            .map(|(g, &id)| Group {
                id,
                name: g.name.clone(),
                parent: g.parent.and_then(|p| ids.get(p as usize).copied()),
                collapsed: g.collapsed,
                hidden: g.hidden,
                locked: g.locked,
            })
            .collect();
        let members = saved.members.iter().filter_map(|&(p, g)| Some((piece_id(p)?, *ids.get(g as usize)?))).collect();
        Groups { list, members }
    }
}

/// A group as saved: its parent is its place in [`SavedGroups::groups`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedGroup {
    pub name: String,
    pub parent: Option<u32>,
    pub collapsed: bool,
    pub hidden: bool,
    pub locked: bool,
}

/// Groups as saved: groups by place in the list, pieces by place among the
/// file's pieces.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SavedGroups {
    pub groups: Vec<SavedGroup>,
    /// `(piece, group)`, sorted by piece, one entry per piece.
    pub members: Vec<(u32, u32)>,
}

const VERSION: u8 = 1;
const NONE: u32 = u32::MAX;

impl SavedGroups {
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// `GRPS`:
    ///
    /// ```text
    /// version:u8 (1)  count:u32
    /// per group:  flags:u8 (1 collapsed, 2 hidden, 4 locked)  parent:u32 (u32::MAX: top)
    ///             name_len:u32  name:utf8
    /// members:u32  then per member:  piece:u32  group:u32
    /// ```
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::new();
        b.push(VERSION);
        b.extend_from_slice(&(self.groups.len() as u32).to_le_bytes());
        for g in &self.groups {
            b.push(u8::from(g.collapsed) | u8::from(g.hidden) << 1 | u8::from(g.locked) << 2);
            b.extend_from_slice(&g.parent.unwrap_or(NONE).to_le_bytes());
            let name: String = g.name.chars().take(MAX_NAME_CHARS).collect();
            b.extend_from_slice(&(name.len() as u32).to_le_bytes());
            b.extend_from_slice(name.as_bytes());
        }
        b.extend_from_slice(&(self.members.len() as u32).to_le_bytes());
        for &(p, g) in &self.members {
            b.extend_from_slice(&p.to_le_bytes());
            b.extend_from_slice(&g.to_le_bytes());
        }
        b
    }

    /// Read a `GRPS` section for a file with `pieces` pieces. `None` when it
    /// is damaged, of an unknown version, or doesn't fit the pieces; the
    /// project then opens without groups.
    pub fn decode(raw: &[u8], pieces: usize) -> Option<Self> {
        let mut at = 0usize;
        let mut take = |n: usize| -> Option<&[u8]> {
            let s = raw.get(at..at.checked_add(n)?)?;
            at += n;
            Some(s)
        };
        if take(1)?[0] != VERSION {
            return None;
        }
        let u32_le = |s: &[u8]| u32::from_le_bytes(s.try_into().expect("4 bytes"));
        let count = u32_le(take(4)?) as usize;
        if count > MAX_GROUPS {
            return None;
        }
        let mut groups = Vec::with_capacity(count);
        for _ in 0..count {
            let flags = take(1)?[0];
            let parent = u32_le(take(4)?);
            let len = u32_le(take(4)?) as usize;
            if len > 4 * MAX_NAME_CHARS {
                return None;
            }
            let name = std::str::from_utf8(take(len)?).ok()?.to_owned();
            groups.push(SavedGroup {
                name,
                parent: (parent != NONE).then_some(parent),
                collapsed: flags & 1 != 0,
                hidden: flags & 2 != 0,
                locked: flags & 4 != 0,
            });
        }
        let n = u32_le(take(4)?) as usize;
        if n > pieces {
            return None;
        }
        let mut members = Vec::with_capacity(n);
        for _ in 0..n {
            let p = u32_le(take(4)?);
            let g = u32_le(take(4)?);
            if p as usize >= pieces || g as usize >= count || members.last().is_some_and(|&(q, _)| q >= p) {
                return None;
            }
            members.push((p, g));
        }
        if at != raw.len() {
            return None;
        }
        // Parents must exist and never loop.
        for (i, g) in groups.iter().enumerate() {
            let mut cur = g.parent;
            let mut steps = 0;
            while let Some(p) = cur {
                if p as usize >= count || p as usize == i || steps > count {
                    return None;
                }
                cur = groups[p as usize].parent;
                steps += 1;
            }
        }
        Some(SavedGroups { groups, members })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Groups {
        let mut g = Groups::default();
        let body = g.add("Body", None);
        let arms = g.add("Arms", Some(body));
        let left = g.add("Left", Some(arms));
        let props = g.add("Props", None);
        g.members.insert(100, body);
        g.members.insert(101, left);
        g.members.insert(102, props);
        g.get_mut(arms).unwrap().locked = true;
        g.get_mut(props).unwrap().hidden = true;
        g.get_mut(body).unwrap().collapsed = true;
        g
    }

    #[test]
    fn nesting_paths_and_inherited_flags() {
        let g = sample();
        let [body, arms, left, props] = [0, 1, 2, 3].map(|i| g.list[i].id);
        assert_eq!(g.children(None), vec![body, props]);
        assert_eq!(g.children(Some(body)), vec![arms]);
        assert_eq!(g.ancestors(left), vec![arms, body]);
        assert_eq!(g.descendants(body), vec![arms, left]);
        assert_eq!(g.path(left), vec!["Body", "Arms", "Left"]);
        assert!(g.locked(left) && g.locked(arms) && !g.locked(body), "a lock covers what is inside");
        assert!(g.hidden(props) && !g.hidden(left));
        assert!(!g.can_move(body, Some(left)), "not into itself");
        assert!(g.can_move(left, None) && g.can_move(props, Some(left)));
        assert_eq!(g.member_of(101), Some(left));
        assert_eq!(g.member_of(999), None);
        assert_eq!(g.unique_name("Body"), "Body 2");
    }

    #[test]
    fn ungroup_keeps_the_contents() {
        let mut g = sample();
        let [body, arms, left, _] = [0, 1, 2, 3].map(|i| g.list[i].id);
        assert!(g.ungroup(arms));
        assert_eq!(g.get(left).unwrap().parent, Some(body), "the subgroup moves up");
        assert!(g.ungroup(body));
        assert_eq!(g.member_of(100), None, "pieces of a top group are loose afterwards");
        assert_eq!(g.get(left).unwrap().parent, None);
        assert_eq!(g.member_of(101), Some(left));
    }

    #[test]
    fn saved_form_round_trips_and_rejects_damage() {
        let g = sample();
        // Pieces 100..=102 are at places 0..=2.
        let saved = g.to_saved(|p| (100..=102).contains(&p).then(|| (p - 100) as u32));
        let bytes = saved.encode();
        let back = SavedGroups::decode(&bytes, 3).expect("reads back");
        assert_eq!(back, saved);
        let again = Groups::from_saved(&back, |i| Some(200 + u64::from(i)));
        assert_eq!(again.list.len(), 4);
        assert_eq!(again.path(again.member_of(201).unwrap()), vec!["Body", "Arms", "Left"]);
        assert!(again.locked(again.member_of(201).unwrap()));
        assert!(again.get(again.member_of(202).unwrap()).unwrap().hidden);
        assert!(again.list.iter().zip(&g.list).all(|(a, b)| a.name == b.name && a.collapsed == b.collapsed));
        // Too few pieces, truncation, trailing bytes, a loop: rejected.
        assert!(SavedGroups::decode(&bytes, 2).is_none());
        assert!(SavedGroups::decode(&bytes[..bytes.len() - 1], 3).is_none());
        let mut long = bytes.clone();
        long.push(0);
        assert!(SavedGroups::decode(&long, 3).is_none());
        let mut looped = saved.clone();
        looped.groups[0].parent = Some(2);
        assert!(SavedGroups::decode(&looped.encode(), 3).is_none());
        let mut v2 = bytes;
        v2[0] = 2;
        assert!(SavedGroups::decode(&v2, 3).is_none(), "unknown versions are skipped");
    }
}
