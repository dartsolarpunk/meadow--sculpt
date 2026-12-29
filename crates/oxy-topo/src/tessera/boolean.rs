//! Boolean Projection: union, difference or intersection of two meshes,
//! with every vertex of the result projected back onto the exact input
//! surfaces and the seam pulled onto their intersection curve.
//!
//! Ported from Tessera Projection by its author; licensed for Meadow
//! Sculpt under LICENSE-MEADOW (`arc_flow/core/cavity.py`: overlap
//! ("joint") classification on a shared occupancy grid and the closed
//! manifold check of an operand; `arc_flow/cavitybool.py`: the idea of
//! the result as a real Boolean that then "receives the LOTBCBP
//! tessellation", i.e. is projected onto the true surfaces). The add-on
//! delegated the Boolean itself to Blender's Mesh Boolean node, which was
//! not used: the volume step here is this crate's own signed-distance CSG
//! ([`crate::boolean_mesh`]), and the projection that makes the seam exact
//! was written for Meadow Sculpt from the add-on's description of it.
//!
//! Inside/outside tests use generalized winding numbers
//! ([`crate::winding::Winding`]), so slightly open operands still work.

use super::bvh::SurfaceBvh;
use super::remesh::{ProjectionRemeshReport, ProjectionRemeshSettings, projection_remesh_with};
use super::{Progress, TesseraError, no_progress};
use crate::winding::Winding;
use glam::Vec3;
use oxy_mesh::{Aabb, Mesh, MeshData};
use rayon::prelude::*;
use std::time::Instant;

/// Boolean operation of [`boolean_projection`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoolOp {
    /// Everything inside either mesh.
    Union,
    /// The first mesh with the second cut away.
    Difference,
    /// Only what is inside both.
    Intersection,
}

impl From<BoolOp> for oxy_vdb::BooleanOp {
    fn from(op: BoolOp) -> Self {
        match op {
            BoolOp::Union => oxy_vdb::BooleanOp::Union,
            BoolOp::Difference => oxy_vdb::BooleanOp::Difference,
            BoolOp::Intersection => oxy_vdb::BooleanOp::Intersection,
        }
    }
}

/// Settings of [`boolean_projection`].
#[derive(Debug, Clone, PartialEq)]
pub struct BooleanProjectionSettings {
    /// Voxels along the longest side of both meshes' bounds for the volume step.
    pub voxel_resolution: u32,
    /// Project the result onto the exact input surfaces (off: the plain
    /// voxel result, as a comparison).
    pub project: bool,
    /// Alternating projections used to put a seam vertex on the
    /// intersection curve of the two surfaces.
    pub seam_iterations: u32,
    /// Retessellate the result with Projection Remesh.
    pub retessellate: bool,
    pub remesh: ProjectionRemeshSettings,
}

impl Default for BooleanProjectionSettings {
    fn default() -> Self {
        Self {
            voxel_resolution: 160,
            project: true,
            seam_iterations: 12,
            retessellate: true,
            remesh: ProjectionRemeshSettings::default(),
        }
    }
}

/// What [`boolean_projection_with`] found and did.
#[derive(Debug, Clone, PartialEq)]
pub struct BooleanProjectionReport {
    /// The two volumes share space (the add-on's "joint").
    pub overlap: bool,
    /// Shared volume, estimated on a grid.
    pub overlap_volume: f32,
    pub overlap_centre: Vec3,
    /// Each operand is a closed, consistently oriented manifold.
    pub operands_closed: [bool; 2],
    pub voxel_size: f32,
    /// Result vertices moved onto one input surface / onto the seam / left as they were.
    pub projected_vertices: usize,
    pub seam_vertices: usize,
    pub kept_vertices: usize,
    pub remesh: Option<ProjectionRemeshReport>,
    pub stages: Vec<(&'static str, f32)>,
}

impl BooleanProjectionReport {
    pub fn summary(&self) -> String {
        let r = self.remesh.as_ref().map_or(String::new(), |r| format!("; {}", r.summary()));
        format!(
            "{} seam vertices, {} projected{}{r}",
            self.seam_vertices,
            self.projected_vertices,
            if self.overlap { "" } else { ", the pieces did not overlap" }
        )
    }
}

/// Boolean Projection with default progress.
pub fn boolean_projection(
    a: &Mesh,
    b: &Mesh,
    op: BoolOp,
    settings: &BooleanProjectionSettings,
) -> Result<Mesh, TesseraError> {
    boolean_projection_with(a, b, op, settings, &no_progress).map(|(m, _)| m)
}

/// True when every edge is used exactly twice, in opposite directions, and
/// the enclosed volume is positive (port of `cavity.is_closed_manifold`).
pub fn is_closed_manifold(positions: &[Vec3], triangles: &[[u32; 3]]) -> bool {
    if triangles.len() < 4 {
        return false;
    }
    let mut directed: Vec<u64> = Vec::with_capacity(triangles.len() * 3);
    for t in triangles {
        for i in 0..3 {
            directed.push((u64::from(t[i]) << 32) | u64::from(t[(i + 1) % 3]));
        }
    }
    directed.sort_unstable();
    if directed.windows(2).any(|w| w[0] == w[1]) {
        return false;
    }
    let all_reversed = directed.iter().all(|&k| directed.binary_search(&k.rotate_right(32)).is_ok());
    all_reversed && signed_volume(positions, triangles) > 0.0
}

/// Signed volume of a closed triangle mesh (positive when it faces outward).
pub fn signed_volume(positions: &[Vec3], triangles: &[[u32; 3]]) -> f64 {
    triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| positions[i as usize].as_dvec3());
            a.dot(b.cross(c))
        })
        .sum::<f64>()
        / 6.0
}

/// Shared volume of two solids, sampled on a grid over the overlap of
/// their bounds (port of `cavity.classify` for two parts): (voxels, volume, centre).
fn overlap(wa: &Winding, wb: &Winding, ba: Aabb, bb: Aabb, cells: u32) -> (usize, f32, Vec3) {
    let lo = ba.min.max(bb.min);
    let hi = ba.max.min(bb.max);
    if lo.cmpge(hi).any() {
        return (0, 0.0, Vec3::ZERO);
    }
    let step = (hi - lo) / cells as f32;
    let pts: Vec<Vec3> = (0..cells * cells * cells)
        .map(|i| {
            let (x, y, z) = (i % cells, (i / cells) % cells, i / (cells * cells));
            lo + (Vec3::new(x as f32, y as f32, z as f32) + 0.5) * step
        })
        .collect();
    let inside: Vec<Vec3> = pts.into_par_iter().filter(|&p| wa.at(p) > 0.5 && wb.at(p) > 0.5).collect();
    let n = inside.len();
    let centre = if n > 0 { inside.iter().sum::<Vec3>() / n as f32 } else { Vec3::ZERO };
    (n, n as f32 * step.x * step.y * step.z, centre)
}

/// Boolean Projection. `a` is the target (kept for a difference), `b` the tool.
pub fn boolean_projection_with(
    a: &Mesh,
    b: &Mesh,
    op: BoolOp,
    s: &BooleanProjectionSettings,
    progress: Progress,
) -> Result<(Mesh, BooleanProjectionReport), TesseraError> {
    let mut t = Instant::now();
    let mut stages = Vec::new();
    let mut lap = |name: &'static str, t: &mut Instant| {
        stages.push((name, t.elapsed().as_secs_f32()));
        *t = Instant::now();
    };
    if a.triangle_count() == 0 || b.triangle_count() == 0 {
        return Err(TesseraError::Empty);
    }
    if !progress(0.0, "Overlap") {
        return Err(TesseraError::Cancelled);
    }
    let (ba, bb) = (a.bounds(), b.bounds());
    let wa = Winding::new(&a.positions, &a.triangles);
    let wb = Winding::new(&b.positions, &b.triangles);
    let (voxels, overlap_volume, overlap_centre) = overlap(&wa, &wb, ba, bb, 32);
    let operands_closed =
        [is_closed_manifold(&a.positions, &a.triangles), is_closed_manifold(&b.positions, &b.triangles)];
    let extent = ba.union(&bb).extent().max_element();
    let h = (extent / s.voxel_resolution.max(8) as f32).max(1e-6);
    let mut report = BooleanProjectionReport {
        overlap: voxels >= 2,
        overlap_volume,
        overlap_centre,
        operands_closed,
        voxel_size: h,
        projected_vertices: 0,
        seam_vertices: 0,
        kept_vertices: 0,
        remesh: None,
        stages: Vec::new(),
    };
    lap("overlap", &mut t);
    let disjoint = ba.min.cmpgt(bb.max).any() || bb.min.cmpgt(ba.max).any();
    let combined = if disjoint {
        // No shared space at all: exact answers without a volume step.
        match op {
            BoolOp::Union => {
                let mut d = a.to_data();
                let off = d.positions.len() as u32;
                d.positions.extend_from_slice(&b.positions);
                d.triangles.extend(b.triangles.iter().map(|t| t.map(|i| i + off)));
                Mesh::from_data(MeshData { positions: d.positions, triangles: d.triangles, ..Default::default() })
            }
            BoolOp::Difference => a.clone(),
            BoolOp::Intersection => return Err(TesseraError::Empty),
        }
    } else {
        if !progress(0.1, "Volume") {
            return Err(TesseraError::Cancelled);
        }
        let mut m = crate::boolean_mesh(a, b, op.into(), Some(h), 0.0).map_err(|e| match e {
            crate::RemeshError::Empty => TesseraError::Empty,
            e => TesseraError::Volume(e.to_string()),
        })?;
        lap("volume", &mut t);
        if s.project {
            if !progress(0.4, "Project") {
                return Err(TesseraError::Cancelled);
            }
            let (moved, counts) = project_onto_inputs(&m, a, b, &wa, &wb, op, h, s.seam_iterations);
            report.projected_vertices = counts[0];
            report.seam_vertices = counts[1];
            report.kept_vertices = counts[2];
            m.positions = moved;
            m.refresh_all();
            lap("project", &mut t);
        }
        if m.triangle_count() == 0 {
            return Err(TesseraError::Empty);
        }
        m
    };
    let out = if s.retessellate {
        let sub = |f: f32, stage: &str| progress(0.5 + 0.5 * f, stage);
        let (mut m, r) = projection_remesh_with(&combined, &s.remesh, &sub)?;
        crate::transfer_attributes(&[a, b], &mut m);
        report.remesh = Some(r);
        lap("retessellate", &mut t);
        m
    } else {
        let mut m = combined;
        crate::transfer_attributes(&[a, b], &mut m);
        m
    };
    report.stages = stages;
    Ok((out, report))
}

/// Move every vertex of the voxel result onto the part of the input
/// surfaces that bounds the result, or onto the intersection curve of the
/// two surfaces where it sits at the seam. Returns the new positions and
/// counts (projected, seam, kept).
#[allow(clippy::too_many_arguments)]
fn project_onto_inputs(
    m: &Mesh,
    a: &Mesh,
    b: &Mesh,
    wa: &Winding,
    wb: &Winding,
    op: BoolOp,
    h_voxel: f32,
    seam_iterations: u32,
) -> (Vec<Vec3>, [usize; 3]) {
    let bvh = [SurfaceBvh::new(&a.positions, &a.triangles), SurfaceBvh::new(&b.positions, &b.triangles)];
    let reach = 3.0 * h_voxel;
    // Is a point of surface `which` part of the result's boundary?
    let valid = |which: usize, q: Vec3| -> bool {
        let inside_other = if which == 0 { wb.at(q) > 0.5 } else { wa.at(q) > 0.5 };
        match (op, which) {
            (BoolOp::Union, _) => !inside_other,
            (BoolOp::Intersection, _) => inside_other,
            (BoolOp::Difference, 0) => !inside_other,
            (BoolOp::Difference, _) => inside_other,
        }
    };
    let results: Vec<(Vec3, u8)> = m
        .positions
        .par_iter()
        .map(|&p| {
            let hits = [bvh[0].closest_within(p, reach * reach), bvh[1].closest_within(p, reach * reach)];
            let mut order: Vec<(f32, usize)> =
                hits.iter().enumerate().filter_map(|(i, h)| h.map(|h| (h.distance_sq, i))).collect();
            order.sort_by(|x, y| x.0.total_cmp(&y.0));
            let Some(&(_, nearest)) = order.first() else { return (p, 2) };
            let near_pt = hits[nearest].map(|h| h.point).unwrap_or(p);
            let other = 1 - nearest;
            let dn = hits[nearest].map_or(0.0, |h| h.distance_sq.sqrt());
            // Both surfaces about as near: the vertex sits in the seam band.
            let both_close = hits[other].is_some_and(|h| h.distance_sq.sqrt() - dn < 0.5 * h_voxel);
            if !both_close {
                if valid(nearest, near_pt) {
                    return (near_pt, 0);
                }
                if let Some(ho) = hits[other]
                    && valid(other, ho.point)
                {
                    return (ho.point, 0);
                }
            }
            // Seam: alternating projections onto both surfaces converge on
            // their intersection curve where they cross.
            if hits[0].is_some() && hits[1].is_some() {
                let mut q = p;
                let mut gap = f32::INFINITY;
                for _ in 0..seam_iterations.max(1) {
                    let Some(ha) = bvh[0].closest(q) else { break };
                    let Some(hb) = bvh[1].closest(ha.point) else { break };
                    q = 0.5 * (ha.point + hb.point);
                    gap = ha.point.distance(hb.point);
                    if gap < 0.01 * h_voxel {
                        break;
                    }
                }
                if gap < 0.1 * h_voxel && q.distance(p) < 2.0 * h_voxel {
                    return (q, 1);
                }
            }
            if let Some(&(_, i)) = order.iter().find(|&&(_, i)| hits[i].is_some_and(|h| valid(i, h.point))) {
                return (hits[i].unwrap().point, 0);
            }
            (p, 2)
        })
        .collect();
    let mut counts = [0usize; 3];
    let pos = results
        .into_iter()
        .map(|(q, k)| {
            counts[k as usize] += 1;
            q
        })
        .collect();
    (pos, counts)
}
