//! Boolean tools on the picked pieces or a picked group (Pieces list):
//! Join (as they are), Union, Difference (the others cut from the active
//! piece), Intersection (what all of them share), and Join & retessellate
//! (join, then rebuild one clean surface with Tessera Projection Remesh).
//!
//! Each runs as a background job and lands as one undo step: the active
//! piece takes the result (so it keeps its name, place and group) and the
//! other pieces are removed. Reuses the volumetric CSG of the Boolean row
//! (`oxy_topo::remesh::boolean_stack`) and the voxel remesh.

use crate::editor::{Editor, JobResult};
use oxy_mesh::{Mesh, MeshData};
use oxy_topo::BooleanOp;

/// A Boolean tool from the Pieces list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PieceBoolean {
    /// Put the meshes together as they are (no remesh).
    Join,
    Union,
    /// The other pieces cut out of the active one.
    Difference,
    /// Only where every piece overlaps.
    Intersection,
    /// Join, then retessellate into one clean surface (Tessera Projection Remesh).
    JoinRetessellate,
}

impl PieceBoolean {
    pub const ALL: [PieceBoolean; 5] = [
        PieceBoolean::Join,
        PieceBoolean::Union,
        PieceBoolean::Difference,
        PieceBoolean::Intersection,
        PieceBoolean::JoinRetessellate,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PieceBoolean::Join => "Join",
            PieceBoolean::Union => "Union",
            PieceBoolean::Difference => "Difference",
            PieceBoolean::Intersection => "Intersection",
            PieceBoolean::JoinRetessellate => "Join & retessellate (Tessera)",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            PieceBoolean::Join => "Put the picked pieces together into the active one as they are, without remeshing",
            PieceBoolean::Union => "Fuse the picked pieces into one closed surface (the active piece keeps it)",
            PieceBoolean::Difference => "Cut the other picked pieces out of the active piece",
            PieceBoolean::Intersection => "Keep only where all the picked pieces overlap",
            PieceBoolean::JoinRetessellate => {
                "Join the picked pieces, then rebuild them as one clean, even surface with Tessera Projection Remesh"
            }
        }
    }
}

/// Which remesher "Join & retessellate" uses. The Tessera Projection
/// Remesh port (job `tessera`, `oxy_topo::tessera`) replaces the voxel
/// remesh here once it lands; everything else stays the same.
pub const RETESSELLATE_ENGINE: &str = "Tessera Projection Remesh";

/// Rebuild `mesh` as one clean surface for Join & retessellate.
pub(crate) fn retessellate(mesh: &Mesh, _opts: oxy_topo::RemeshOptions) -> Result<Mesh, String> {
    oxy_topo::projection_remesh(mesh, &oxy_topo::ProjectionRemeshSettings::default()).map_err(|e| e.to_string())
}

impl Editor {
    /// Run Boolean tool `op` on the picked pieces (the active piece plus
    /// the pick, or a picked group).
    pub fn boolean_picked(&mut self, op: PieceBoolean) {
        if !self.need_piece() {
            return;
        }
        if self.job.is_some() {
            self.status = "Wait for the running operation to finish first".into();
            return;
        }
        if self.refuse_locked_selection() {
            return;
        }
        self.restore_light_pieces(None);
        let pieces = self.gizmo_pieces();
        let least = if op == PieceBoolean::JoinRetessellate { 1 } else { 2 };
        if pieces.len() < least {
            self.status = format!(
                "{} needs the active piece plus at least one more (Ctrl/Cmd+click pieces, or pick a group)",
                op.label()
            );
            return;
        }
        if op == PieceBoolean::Join {
            self.join_pieces(pieces, "Join");
            self.piece_pick.clear();
            return;
        }
        let active = self.scene.active().id;
        let target = self.scene.active().mesh.clone();
        let others: Vec<Mesh> = pieces
            .iter()
            .filter(|&&i| self.scene.pieces[i].id != active)
            .map(|&i| self.scene.pieces[i].mesh.clone())
            .collect();
        let consumed: Vec<u64> = pieces.iter().map(|&i| self.scene.pieces[i].id).filter(|&id| id != active).collect();
        let n = pieces.len();
        let opts = self.remesh_options();
        let resolution = self.remesh_resolution.clamp(16, oxy_topo::remesh::MAX_BOOLEAN_STACK_RESOLUTION);
        let label = format!("{} {n} pieces", op.label());
        self.piece_pick.clear();
        self.start_job(label, consumed, move || {
            let mesh = match op {
                PieceBoolean::Join => unreachable!("joined above"),
                PieceBoolean::Union | PieceBoolean::Difference | PieceBoolean::Intersection => {
                    let kind = match op {
                        PieceBoolean::Union => BooleanOp::Union,
                        PieceBoolean::Difference => BooleanOp::Difference,
                        _ => BooleanOp::Intersection,
                    };
                    let stack: Vec<(&Mesh, BooleanOp)> = others.iter().map(|m| (m, kind)).collect();
                    oxy_topo::remesh::boolean_stack(&target, &stack, resolution).map_err(|e| e.to_string())?
                }
                PieceBoolean::JoinRetessellate => {
                    let parts: Vec<MeshData> =
                        std::iter::once(&target).chain(others.iter()).map(Mesh::to_data).collect();
                    retessellate(&Mesh::from_data(MeshData::join(&parts)), opts)?
                }
            };
            if mesh.triangle_count() == 0 {
                return Err("the result is empty (the pieces don't overlap)".into());
            }
            Ok(JobResult::Mesh(mesh))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use oxy_doc::Piece;
    use oxy_mesh::primitives;

    /// Two overlapping spheres, the first active and the second picked.
    fn editor() -> Editor {
        let mut e = Editor::for_tests();
        let mut b = primitives::icosphere(3, 1.0).to_data();
        b.positions.iter_mut().for_each(|p| *p += Vec3::X);
        e.scene.pieces[0] = Piece::new("A", primitives::icosphere(3, 1.0));
        e.scene.pieces.push(Piece::new("B", Mesh::from_data(b)));
        e.scene.set_active(0);
        e.piece_pick = vec![e.scene.pieces[1].id];
        e
    }

    fn run(e: &mut Editor) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while e.job.is_some() && std::time::Instant::now() < deadline {
            e.poll_job();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(e.job.is_none(), "the job didn't finish");
    }

    #[test]
    fn union_difference_and_intersection_land_as_one_undo_step() {
        for (op, check) in [
            (PieceBoolean::Union, (-1.0, 2.0)),
            (PieceBoolean::Difference, (-1.0, 0.5)),
            (PieceBoolean::Intersection, (0.0, 1.0)),
        ] {
            let mut e = editor();
            e.remesh_resolution = 48;
            let group = e.scene.groups.add("Body", None);
            let a = e.scene.pieces[0].id;
            e.scene.groups.members.insert(a, group);
            e.boolean_picked(op);
            run(&mut e);
            assert_eq!(e.scene.pieces.len(), 1, "{op:?}: {}", e.status);
            assert_eq!(e.scene.active().name, "A");
            assert_eq!(e.scene.group_of(e.scene.active().id), Some(group), "the result stays in its group");
            let b = e.scene.active().mesh.bounds();
            assert!((b.min.x - check.0).abs() < 0.15 && (b.max.x - check.1).abs() < 0.15, "{op:?}: {b:?}");
            e.undo();
            assert_eq!(e.scene.pieces.len(), 2, "{op:?} undoes in one step");
        }
    }

    #[test]
    fn join_and_retessellate() {
        let mut e = editor();
        e.boolean_picked(PieceBoolean::Join);
        assert_eq!(e.scene.pieces.len(), 1);
        let joined = e.scene.active().mesh.triangle_count();
        assert_eq!(joined, primitives::icosphere(3, 1.0).triangle_count() * 2, "as they are");
        e.undo();
        assert_eq!(e.scene.pieces.len(), 2);
        e.remesh_resolution = 48;
        e.piece_pick = vec![e.scene.pieces[1].id];
        e.boolean_picked(PieceBoolean::JoinRetessellate);
        run(&mut e);
        assert_eq!(e.scene.pieces.len(), 1, "{}", e.status);
        let b = e.scene.active().mesh.bounds();
        assert!((b.max.x - 2.0).abs() < 0.15, "{b:?}");
        e.undo();
        assert_eq!(e.scene.pieces.len(), 2);
    }

    #[test]
    fn needs_two_pieces_and_respects_locks() {
        let mut e = editor();
        e.piece_pick.clear();
        e.boolean_picked(PieceBoolean::Union);
        assert!(e.job.is_none() && e.status.contains("at least one more"));
        e.piece_pick = vec![e.scene.pieces[1].id];
        let g = e.scene.groups.add("Locked", None);
        let b = e.scene.pieces[1].id;
        e.scene.groups.members.insert(b, g);
        e.scene.groups.get_mut(g).unwrap().locked = true;
        e.boolean_picked(PieceBoolean::Union);
        assert!(e.job.is_none() && e.status.contains("locked"), "{}", e.status);
    }
}
