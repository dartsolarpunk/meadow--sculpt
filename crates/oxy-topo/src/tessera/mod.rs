//! Tessera: Projection Remesh and Boolean Projection.
//!
//! Ported from Tessera Projection by its author, relicensed MIT OR
//! Apache-2.0 for Meadow Sculpt. Tessera Projection is a Blender add-on
//! (GPL-3.0-or-later as distributed with Blender) written by Justin, the
//! author of Meadow Sculpt, who relicensed the ported parts for this app;
//! see `NOTICE` and `docs/CLEAN_ROOM.md`. Only the add-on's own algorithm
//! code was ported. Everything it delegated to Blender (join triangles,
//! simple subdivision, Quadriflow, bisect/mirror, the exact and manifold
//! Mesh Boolean solvers, the BVH tree) was not looked at and is replaced by
//! Meadow Sculpt's own code (the triangle pairing below for every input,
//! the quadric decimator for coarser results, and the voxel CSG of
//! `oxy_vdb` for the Boolean volume).
//!
//! **Projection Remesh** is a remesh that projects the mesh against itself:
//! the original surface is the reference for the density field, every new
//! vertex is projected back onto it, and the result is measured against
//! it. Triangles are paired into quads, a whole-step subdivision or a
//! decimation sets the resolution, and a density-weighted relaxation moves
//! vertices toward creases, small features and tight curvature (the Arc
//! Edge scale) before every vertex is projected back.
//!
//! **Boolean Projection** combines two meshes (union, difference,
//! intersection) through a signed-distance volume, then projects every
//! vertex of the result back onto the exact input surfaces, with vertices
//! at the seam pulled onto the intersection curve of the two surfaces, so
//! the seam is crisp; optionally the result is retessellated with
//! Projection Remesh.

// Index loops mirror the add-on's array code, which keeps the port easy to check.
#![allow(clippy::needless_range_loop)]

pub mod analysis;
pub mod boolean;
pub mod bvh;
pub mod pairing;
pub mod remesh;
pub mod symmetry;

pub use boolean::{
    BoolOp, BooleanProjectionReport, BooleanProjectionSettings, boolean_projection, boolean_projection_with,
};
pub use remesh::{
    ProjectionRemeshReport, ProjectionRemeshSettings, RemeshMode, SymmetryMode, projection_remesh,
    projection_remesh_with,
};
pub use symmetry::{MirrorPlane, SymmetryClass, SymmetrySide};

/// Why a Tessera operation did not produce a mesh.
#[derive(Debug, Clone, PartialEq)]
pub enum TesseraError {
    /// The input has no triangles (or the result would have none).
    Empty,
    /// The result would have more triangles than allowed.
    TooLarge { triangles: usize, limit: usize },
    /// The progress callback asked to stop.
    Cancelled,
    /// The volume step of a Boolean failed.
    Volume(String),
}

impl std::fmt::Display for TesseraError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TesseraError::Empty => write!(f, "nothing to remesh: the result would be empty"),
            TesseraError::TooLarge { triangles, limit } => {
                write!(f, "the result would have {triangles} triangles (limit {limit}); lower the resolution")
            }
            TesseraError::Cancelled => write!(f, "cancelled"),
            TesseraError::Volume(e) => write!(f, "Boolean volume failed: {e}"),
        }
    }
}

impl std::error::Error for TesseraError {}

/// Progress callback: (fraction 0..1, stage name). Return `false` to stop.
pub type Progress<'a> = &'a (dyn Fn(f32, &str) -> bool + Sync);

/// A progress callback that never stops.
pub fn no_progress(_: f32, _: &str) -> bool {
    true
}

#[cfg(test)]
mod tests;
