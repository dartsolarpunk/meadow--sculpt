//! Projection Remesh: the pipeline.
//!
//! Ported from Tessera Projection by its author; licensed for Meadow
//! Sculpt under LICENSE-MEADOW (`arc_flow/core/retopo.py`, `remesh_bmesh`
//! and `_project_all`; `arc_flow/core/retopo_fast.py`). Order of the steps,
//! as in the add-on: clean-up and outward normals, analysis of the source,
//! triangle pairing, whole x4 subdivision levels when the resolution asks
//! for more faces (or a decimated working mesh when it asks for fewer),
//! density-weighted relaxation with every vertex projected back onto the
//! source, refinement passes where faces stray from the source by more
//! than the tolerance, smoothing of badly shaped quads, optional
//! symmetrize, and a quality report measured against the source.
//!
//! Differences from the add-on (honest): where it called Quadriflow for a
//! lower resolution, the quadric decimator of this crate makes the working
//! mesh; quads are paired by the add-on's own fast-path matching for every
//! input instead of Blender's join operator; symmetrize moves positions
//! only (no exact half-mesh mirror); UVs are not carried over (vertex
//! color, mask and face groups are, by projection).

use super::analysis::{self, AnalyseOptions, OrientInfo};
use super::bvh::SurfaceBvh;
use super::pairing::{self, PairOptions, PolyMesh};
use super::symmetry::{self, MirrorPlane, SymmetryClass, SymmetrySide};
use super::{Progress, TesseraError, no_progress};
use glam::Vec3;
use oxy_mesh::{Mesh, MeshData};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// Mirror plane handling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SymmetryMode {
    /// Leave the shape as it is.
    #[default]
    Off,
    /// Detect the best mirror plane; symmetrize when it is confident
    /// (confidence >= 0.5 and not asymmetric).
    Auto,
    /// Mirror across the plane with this local axis as normal (only its
    /// offset is searched); always acts.
    X,
    Y,
    Z,
}

/// How the face count was reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemeshMode {
    /// Triangles of the source paired into quads (resolution about 1).
    Pair,
    /// Source decimated to a working mesh first (resolution below 0.88).
    Reduce { working_triangles: usize },
    /// Pairing followed by whole x4 subdivision levels (all quads); the
    /// source is decimated first when the levels would overshoot.
    Refine { levels: u32, working_triangles: Option<usize> },
}

/// Settings of [`projection_remesh`]. Angles in degrees.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectionRemeshSettings {
    /// Output size relative to the input quad-equivalent count (triangles
    /// / 2), 0.01..12. 1.0 pairs the triangles into quads; below 0.88 the
    /// source is decimated first; above 1.12 whole x4 subdivision levels
    /// are added (after decimating to the count they bring to the target).
    pub resolution: f32,
    /// Exact quad target instead of `resolution` (0 = use `resolution`).
    pub target_quads: usize,
    /// Crease angle; None = automatic (85th percentile of the dihedrals, 15..40).
    pub crease_angle: Option<f32>,
    /// Edges turning more than this are sharp: never joined across, and
    /// their vertices stay put when `preserve_sharp`.
    pub sharp_angle: f32,
    /// Pull toward dense regions (creases, small features, tight
    /// curvature); 0 turns the density relaxation off.
    pub crease_density: f32,
    /// Rings the density band is widened by.
    pub band_rings: u32,
    /// Relaxation iterations (each projects every vertex back).
    pub relax_iterations: u32,
    pub preserve_sharp: bool,
    pub preserve_boundary: bool,
    /// Largest fold across the shared edge of two triangles joined into a quad.
    pub join_angle: f32,
    /// Largest deviation of a quad corner from 90 degrees.
    pub join_shape: f32,
    /// Largest allowed distance of a face centre from the source, as a
    /// fraction of the bounding-box diagonal; refinement passes aim at it.
    pub deviation_tolerance: f32,
    pub refine_passes: u32,
    /// Smooth badly shaped quads (corner outside 25..155 degrees).
    pub fix_bad_quads: bool,
    /// All quads: a subdivision level is always used (the source is
    /// decimated to a quarter of the target first), so no triangle is left.
    pub all_quads: bool,
    pub symmetry: SymmetryMode,
    /// 0 keeps the source shape on the other side, 1 is an exact mirror.
    pub symmetrize_strength: f32,
    pub symmetrize_side: SymmetrySide,
    /// Refuse results with more triangles than this.
    pub max_output_triangles: usize,
}

impl Default for ProjectionRemeshSettings {
    fn default() -> Self {
        Self {
            resolution: 1.0,
            target_quads: 0,
            crease_angle: None,
            sharp_angle: 50.0,
            crease_density: 6.0,
            band_rings: 2,
            relax_iterations: 10,
            preserve_sharp: true,
            preserve_boundary: true,
            join_angle: 40.0,
            join_shape: 60.0,
            deviation_tolerance: 0.002,
            refine_passes: 2,
            fix_bad_quads: true,
            all_quads: false,
            symmetry: SymmetryMode::Off,
            symmetrize_strength: 1.0,
            symmetrize_side: SymmetrySide::Auto,
            max_output_triangles: 16_000_000,
        }
    }
}

/// What [`projection_remesh_with`] did and how good the result is.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectionRemeshReport {
    pub input_triangles: usize,
    pub output_quads: usize,
    /// Triangles that stayed triangles (not part of a quad).
    pub output_triangles: usize,
    pub quad_ratio: f32,
    pub mode: RemeshMode,
    pub crease_angle_deg: f32,
    /// Largest distance between the result and the source in either
    /// direction, as a fraction of the bounding-box diagonal.
    pub max_deviation: f32,
    pub mean_face_deviation: f32,
    pub within_tolerance: bool,
    pub bad_quads_before_fix: usize,
    pub bad_quads: usize,
    pub poles_valence3: usize,
    pub poles_valence5_plus: usize,
    pub refine_passes_used: u32,
    pub orientation: OrientInfo,
    pub mirror_plane: Option<MirrorPlane>,
    pub symmetrized: bool,
    /// Seconds per stage.
    pub stages: Vec<(&'static str, f32)>,
}

impl ProjectionRemeshReport {
    /// One line for a status bar.
    pub fn summary(&self) -> String {
        let sym = match (&self.mirror_plane, self.symmetrized) {
            (Some(p), true) => format!(", symmetrized ({:.0}% confident)", p.confidence * 100.0),
            (Some(_), false) => ", not symmetric enough to mirror".into(),
            _ => String::new(),
        };
        format!(
            "{} quads + {} triangles ({:.0}% quads), max deviation {:.2}% of the size{sym}",
            self.output_quads,
            self.output_triangles,
            self.quad_ratio * 100.0,
            self.max_deviation * 100.0
        )
    }
}

/// Projection Remesh with default progress (never cancelled).
pub fn projection_remesh(mesh: &Mesh, settings: &ProjectionRemeshSettings) -> Result<Mesh, TesseraError> {
    projection_remesh_with(mesh, settings, &no_progress).map(|(m, _)| m)
}

struct Stages {
    t: Instant,
    list: Vec<(&'static str, f32)>,
}

impl Stages {
    fn done(&mut self, name: &'static str) {
        self.list.push((name, self.t.elapsed().as_secs_f32()));
        self.t = Instant::now();
    }
}

fn check(progress: Progress, f: f32, stage: &str) -> Result<(), TesseraError> {
    if progress(f, stage) { Ok(()) } else { Err(TesseraError::Cancelled) }
}

/// Weld exact duplicate positions and drop triangles with a repeated corner.
pub(crate) fn clean(positions: &[Vec3], triangles: &[[u32; 3]]) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut map: HashMap<[u32; 3], u32> = HashMap::with_capacity(positions.len());
    let mut remap = Vec::with_capacity(positions.len());
    let mut out = Vec::with_capacity(positions.len());
    for p in positions {
        let key = [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
        let i = *map.entry(key).or_insert_with(|| {
            out.push(*p);
            (out.len() - 1) as u32
        });
        remap.push(i);
    }
    let tris: Vec<[u32; 3]> = triangles
        .iter()
        .map(|t| t.map(|i| remap[i as usize]))
        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
        .collect();
    // Drop vertices no triangle uses.
    let mut used = vec![u32::MAX; out.len()];
    let mut pos = Vec::with_capacity(out.len());
    let tris = tris
        .into_iter()
        .map(|t| {
            t.map(|i| {
                if used[i as usize] == u32::MAX {
                    used[i as usize] = pos.len() as u32;
                    pos.push(out[i as usize]);
                }
                used[i as usize]
            })
        })
        .collect();
    (pos, tris)
}

/// Neighbour lists from undirected edges.
fn adjacency(n: usize, edges: &[[u32; 2]]) -> (Vec<u32>, Vec<u32>) {
    let mut start = vec![0u32; n + 1];
    for [a, b] in edges {
        start[*a as usize + 1] += 1;
        start[*b as usize + 1] += 1;
    }
    for i in 0..n {
        start[i + 1] += start[i];
    }
    let mut fill = start.clone();
    let mut nb = vec![0u32; start[n] as usize];
    for [a, b] in edges {
        nb[fill[*a as usize] as usize] = *b;
        fill[*a as usize] += 1;
        nb[fill[*b as usize] as usize] = *a;
        fill[*b as usize] += 1;
    }
    (start, nb)
}

struct Relax<'a> {
    bvh: &'a SurfaceBvh,
    density_src: &'a [f32],
    pinned: &'a [bool],
    start: &'a [u32],
    nb: &'a [u32],
    gain: f32,
}

impl Relax<'_> {
    /// Density-weighted Laplacian relaxation: each free vertex moves toward
    /// the weighted centroid of its neighbours (weight 1 + gain x density),
    /// so vertices migrate toward dense zones, and is projected back onto
    /// the source, where its density is read again.
    #[allow(clippy::too_many_arguments)]
    fn run(
        &self,
        p: &mut [Vec3],
        dens: &mut [f32],
        extra: Option<&[f32]>,
        iters: u32,
        lam: f32,
        progress: Progress,
        frac: (f32, f32),
    ) -> Result<(), TesseraError> {
        for it in 0..iters {
            check(progress, frac.0 + (frac.1 - frac.0) * it as f32 / iters.max(1) as f32, "Relax")?;
            let w: Vec<f32> = match extra {
                Some(x) => dens.iter().zip(x).map(|(d, e)| 1.0 + self.gain * d.max(*e)).collect(),
                None => dens.iter().map(|d| 1.0 + self.gain * d).collect(),
            };
            let cur: &[Vec3] = p;
            let next: Vec<(Vec3, f32)> = (0..cur.len())
                .into_par_iter()
                .map(|v| {
                    if self.pinned[v] {
                        return (cur[v], dens[v]);
                    }
                    let (s, e) = (self.start[v] as usize, self.start[v + 1] as usize);
                    let mut acc = Vec3::ZERO;
                    let mut ws = 0.0;
                    for &n in &self.nb[s..e] {
                        acc += w[n as usize] * cur[n as usize];
                        ws += w[n as usize];
                    }
                    let q = if ws > 0.0 { cur[v] + lam * (acc / ws - cur[v]) } else { cur[v] };
                    match self.bvh.closest(q) {
                        Some(h) => (h.point, self.bvh.sample(&h, self.density_src)),
                        None => (q, dens[v]),
                    }
                })
                .collect();
            for (v, (q, d)) in next.into_iter().enumerate() {
                p[v] = q;
                dens[v] = d;
            }
        }
        Ok(())
    }
}

fn polygon_centroids(m: &PolyMesh, p: &[Vec3]) -> Vec<(Vec3, Vec<u32>)> {
    m.quads
        .iter()
        .map(|q| (q.iter().map(|&i| p[i as usize]).sum::<Vec3>() / 4.0, q.to_vec()))
        .chain(m.tris.iter().map(|t| (t.iter().map(|&i| p[i as usize]).sum::<Vec3>() / 3.0, t.to_vec())))
        .collect()
}

/// Distance of every polygon centre to the source; per-vertex max of its polygons.
fn face_deviation(m: &PolyMesh, p: &[Vec3], bvh: &SurfaceBvh) -> (Vec<f32>, Vec<f32>) {
    let faces = polygon_centroids(m, p);
    let fd: Vec<f32> = faces.par_iter().map(|(c, _)| bvh.closest(*c).map_or(0.0, |h| h.distance_sq.sqrt())).collect();
    let mut vd = vec![0.0f32; p.len()];
    for ((_, vs), d) in faces.iter().zip(&fd) {
        for &v in vs {
            vd[v as usize] = vd[v as usize].max(*d);
        }
    }
    (fd, vd)
}

fn corner_angles_bad(q: [Vec3; 4], lo: f32, hi: f32) -> bool {
    (0..4).any(|i| {
        let a = q[(i + 3) % 4] - q[i];
        let b = q[(i + 1) % 4] - q[i];
        let ang = (a.dot(b) / (a.length() * b.length()).max(1e-30)).clamp(-1.0, 1.0).acos();
        ang < lo || ang > hi
    })
}

fn bad_quads(m: &PolyMesh, p: &[Vec3]) -> Vec<usize> {
    let (lo, hi) = (25f32.to_radians(), 155f32.to_radians());
    m.quads
        .iter()
        .enumerate()
        .filter(|(_, q)| corner_angles_bad(q.map(|i| p[i as usize]), lo, hi))
        .map(|(i, _)| i)
        .collect()
}

/// Projection Remesh. Returns the new mesh (quads stored as triangle pairs
/// with their diagonals recorded, so quad counts and quad export are exact)
/// and a report. The source mesh is never modified.
pub fn projection_remesh_with(
    mesh: &Mesh,
    s: &ProjectionRemeshSettings,
    progress: Progress,
) -> Result<(Mesh, ProjectionRemeshReport), TesseraError> {
    let mut st = Stages { t: Instant::now(), list: Vec::new() };
    check(progress, 0.0, "Analyse")?;
    let (pos, mut tris) = clean(&mesh.positions, &mesh.triangles);
    if tris.is_empty() {
        return Err(TesseraError::Empty);
    }
    let input_triangles = tris.len();
    let diag = analysis::bbox_diagonal(&pos);
    let edges0 = analysis::Edges::new(&tris);
    let (flip, orientation) = analysis::orient_outward(&pos, &tris, &edges0);
    drop(edges0);
    for (t, f) in tris.iter_mut().zip(&flip) {
        if *f {
            t.swap(1, 2);
        }
    }
    st.done("normals");
    let opts = AnalyseOptions {
        crease_angle: s.crease_angle.map(f32::to_radians),
        sharp_angle: s.sharp_angle.to_radians(),
        band_rings: s.band_rings,
        band_decay: 0.75,
    };
    let an = analysis::analyse(&pos, &tris, &opts);
    st.done("analysis");
    check(progress, 0.1, "Reference")?;
    let bvh = SurfaceBvh::new(&pos, &tris);
    st.done("reference");

    // ---- resolution: pair, reduce or refine ----
    check(progress, 0.15, "Pair")?;
    let base = tris.len() as f32 / 2.0;
    let target = if s.target_quads > 0 { s.target_quads as f32 } else { s.resolution.clamp(0.01, 12.0) * base };
    let ratio = target / base.max(1.0);
    let pair_opts =
        PairOptions { join_angle: s.join_angle.to_radians(), shape_angle: s.join_shape.to_radians(), rounds: 10 };
    let protect_of = |a: &analysis::Analysis| -> Vec<bool> {
        if s.preserve_sharp { a.sharp_edge.clone() } else { vec![false; a.edges.len()] }
    };
    let sharp_set = |a: &analysis::Analysis| -> HashSet<[u32; 2]> {
        (0..a.edges.len()).filter(|&e| a.sharp_edge[e]).map(|e| a.edges.verts[e]).collect()
    };
    // Whole x4 levels when more faces are asked for (or all quads): the
    // source is first decimated to the count that the levels bring to the
    // target, so any resolution lands near its target.
    let mut levels = 0u32;
    if ratio > 1.12 {
        levels = 1;
        while levels < 3 && 4f32.powi(levels as i32) * 1.12 < ratio {
            levels += 1;
        }
    } else if s.all_quads {
        levels = 1;
    }
    let tris_wanted = 2.0 * target / 4f32.powi(levels as i32);
    let reduce = tris_wanted < 0.88 * tris.len() as f32;
    let (mut poly, mut sharp, working_triangles) = if reduce {
        let working = (tris_wanted.round() as usize).max(8);
        let reduced = crate::decimate(&Mesh::new(pos.clone(), tris.clone()), working);
        let (wp, wt) = clean(&reduced.positions, &reduced.triangles);
        if wt.is_empty() {
            return Err(TesseraError::Empty);
        }
        let wa =
            analysis::analyse(&wp, &wt, &AnalyseOptions { crease_angle: Some(an.crease_angle), band_rings: 0, ..opts });
        let poly = pairing::pair_triangles(&wp, &wt, &wa.edges, &wa.dihedral, &protect_of(&wa), &pair_opts);
        (poly, sharp_set(&wa), Some(wt.len()))
    } else {
        let poly = pairing::pair_triangles(&pos, &tris, &an.edges, &an.dihedral, &protect_of(&an), &pair_opts);
        (poly, sharp_set(&an), None)
    };
    let predicted = (2 * poly.quads.len() + poly.tris.len()) * 4usize.pow(levels);
    if predicted > s.max_output_triangles {
        return Err(TesseraError::TooLarge { triangles: predicted, limit: s.max_output_triangles });
    }
    for _ in 0..levels {
        check(progress, 0.2, "Subdivide")?;
        let (p, sh) = pairing::simple_split(&poly, &sharp);
        poly = p;
        sharp = sh;
    }
    let mode = match (levels, working_triangles) {
        (0, None) => RemeshMode::Pair,
        (0, Some(w)) => RemeshMode::Reduce { working_triangles: w },
        (l, w) => RemeshMode::Refine { levels: l, working_triangles: w },
    };
    st.done("pair");

    // ---- pinned vertices: boundary and sharp edges ----
    let pedges = poly.edges();
    let nv = poly.positions.len();
    let mut use_count: HashMap<[u32; 2], u32> = HashMap::with_capacity(pedges.len());
    {
        let faces = poly.quads.iter().map(|q| q.as_slice()).chain(poly.tris.iter().map(|t| t.as_slice()));
        for f in faces {
            for i in 0..f.len() {
                let (a, b) = (f[i], f[(i + 1) % f.len()]);
                *use_count.entry([a.min(b), a.max(b)]).or_default() += 1;
            }
        }
    }
    let mut pinned = vec![false; nv];
    let mut on_boundary = vec![false; nv];
    for (e, c) in &use_count {
        let boundary = *c == 1;
        if boundary {
            on_boundary[e[0] as usize] = true;
            on_boundary[e[1] as usize] = true;
        }
        if (boundary && s.preserve_boundary) || (s.preserve_sharp && sharp.contains(e)) {
            pinned[e[0] as usize] = true;
            pinned[e[1] as usize] = true;
        }
    }
    let (start, nb) = adjacency(nv, &pedges);

    // ---- first projection: every vertex onto the source, density read there ----
    check(progress, 0.25, "Project")?;
    let moved_topology = levels > 0 || matches!(mode, RemeshMode::Reduce { .. });
    let first: Vec<(Vec3, f32)> = poly
        .positions
        .par_iter()
        .enumerate()
        .map(|(v, &p)| match bvh.closest(p) {
            Some(h) => {
                let d = bvh.sample(&h, &an.density);
                // Pinned vertices stay put, except new ones of a subdivision
                // or decimation, which may lie off the surface.
                if pinned[v] && !moved_topology { (p, d) } else { (h.point, d) }
            }
            None => (p, 0.0),
        })
        .collect();
    let (mut p, mut dens): (Vec<Vec3>, Vec<f32>) = first.into_iter().unzip();
    let relax =
        Relax { bvh: &bvh, density_src: &an.density, pinned: &pinned, start: &start, nb: &nb, gain: s.crease_density };
    if s.crease_density > 0.0 && s.relax_iterations > 0 {
        relax.run(&mut p, &mut dens, None, s.relax_iterations, 0.55, progress, (0.3, 0.6))?;
    }
    st.done("relax");

    // ---- refinement passes where faces stray from the source ----
    let tol = s.deviation_tolerance.max(1e-6) * diag;
    let mut passes = 0;
    while passes < s.refine_passes && s.crease_density > 0.0 {
        let (fd, vd) = face_deviation(&poly, &p, &bvh);
        if fd.iter().copied().fold(0.0, f32::max) <= tol {
            break;
        }
        let extra: Vec<f32> = vd.iter().map(|d| (d / tol).clamp(0.0, 1.0)).collect();
        relax.run(&mut p, &mut dens, Some(&extra), (s.relax_iterations / 2).max(1), 0.55, progress, (0.6, 0.75))?;
        passes += 1;
    }
    st.done("refine");

    // ---- smooth badly shaped quads ----
    check(progress, 0.8, "Quads")?;
    let bad_before = bad_quads(&poly, &p);
    if s.fix_bad_quads && !bad_before.is_empty() {
        let mut verts: Vec<u32> =
            bad_before.iter().flat_map(|&q| poly.quads[q]).filter(|&v| !pinned[v as usize]).collect();
        verts.sort_unstable();
        verts.dedup();
        for _ in 0..6 {
            let next: Vec<Vec3> = verts
                .par_iter()
                .map(|&v| {
                    let v = v as usize;
                    let ns = &nb[start[v] as usize..start[v + 1] as usize];
                    if ns.is_empty() {
                        return p[v];
                    }
                    let c = ns.iter().map(|&n| p[n as usize]).sum::<Vec3>() / ns.len() as f32;
                    let q = p[v].lerp(c, 0.6);
                    bvh.closest(q).map_or(q, |h| h.point)
                })
                .collect();
            for (&v, q) in verts.iter().zip(next) {
                p[v as usize] = q;
            }
        }
    }
    st.done("quads");

    // ---- symmetrize ----
    let mut mirror_plane = None;
    let mut symmetrized = false;
    if s.symmetry != SymmetryMode::Off {
        check(progress, 0.85, "Symmetry")?;
        let (samples, centroid) = symmetry::surface_samples(&pos, &tris, 2400);
        let force = match s.symmetry {
            SymmetryMode::X => Some(Vec3::X),
            SymmetryMode::Y => Some(Vec3::Y),
            SymmetryMode::Z => Some(Vec3::Z),
            _ => None,
        };
        let plane = symmetry::detect(&bvh, &samples, centroid, diag, force);
        let act = force.is_some() || (plane.confidence >= 0.5 && plane.class != SymmetryClass::Asymmetric);
        if act {
            let keep_positive = symmetry::choose_side(&pos, &tris, &plane, s.symmetrize_side);
            let mut lens: Vec<f32> = pedges.iter().map(|e| p[e[0] as usize].distance(p[e[1] as usize])).collect();
            let med = if lens.is_empty() {
                0.0
            } else {
                let k = lens.len() / 2;
                *lens.select_nth_unstable_by(k, f32::total_cmp).1
            };
            symmetry::symmetrize_points(
                &mut p,
                &plane,
                &bvh,
                keep_positive,
                s.symmetrize_side,
                s.symmetrize_strength,
                0.25 * med,
            );
            symmetrized = true;
        }
        mirror_plane = Some(plane);
    }
    st.done("symmetry");

    // ---- quality against the source ----
    check(progress, 0.9, "Measure")?;
    let (fd, _) = face_deviation(&poly, &p, &bvh);
    let vdev = p.par_iter().map(|&q| bvh.closest(q).map_or(0.0, |h| h.distance_sq.sqrt())).reduce(|| 0.0, f32::max);
    let out_tris = triangulate(&poly, &p);
    let out_bvh = SurfaceBvh::new(&p, &out_tris.0);
    let stride = (pos.len() / 20_000).max(1);
    let rdev = pos
        .par_iter()
        .step_by(stride)
        .map(|&q| out_bvh.closest(q).map_or(0.0, |h| h.distance_sq.sqrt()))
        .reduce(|| 0.0, f32::max);
    let fmax = fd.iter().copied().fold(0.0, f32::max);
    let max_deviation = fmax.max(vdev).max(rdev) / diag;
    let mean_face_deviation = fd.iter().sum::<f32>() / fd.len().max(1) as f32 / diag;
    let bad_after = bad_quads(&poly, &p).len();
    let (mut p3, mut p5) = (0, 0);
    for v in 0..nv {
        if on_boundary[v] {
            continue;
        }
        match start[v + 1] - start[v] {
            3 => p3 += 1,
            n if n >= 5 => p5 += 1,
            _ => {}
        }
    }
    st.done("measure");

    // ---- build the mesh ----
    check(progress, 0.95, "Build")?;
    let (triangles, diagonals) = out_tris;
    let out = Mesh::from_data(MeshData { positions: p, triangles, ..Default::default() });
    let src = out.source_vertices();
    let mut old_to_new = vec![u32::MAX; nv];
    for (new, &old) in src.iter().enumerate() {
        old_to_new[old as usize] = new as u32;
    }
    let diagonals: HashSet<[u32; 2]> = diagonals
        .into_iter()
        .filter_map(|[a, b]| {
            let (na, nb) = (old_to_new[a as usize], old_to_new[b as usize]);
            (na != u32::MAX && nb != u32::MAX).then(|| [na.min(nb), na.max(nb)])
        })
        .collect();
    out.set_quad_diagonals(diagonals);
    out.set_ngon_edges(Default::default());
    let mut out = out;
    crate::transfer_attributes(&[mesh], &mut out);
    st.done("build");
    let faces = poly.face_count().max(1);
    let report = ProjectionRemeshReport {
        input_triangles,
        output_quads: poly.quads.len(),
        output_triangles: poly.tris.len(),
        quad_ratio: poly.quads.len() as f32 / faces as f32,
        mode,
        crease_angle_deg: an.crease_angle.to_degrees(),
        max_deviation,
        mean_face_deviation,
        within_tolerance: max_deviation <= s.deviation_tolerance,
        bad_quads_before_fix: bad_before.len(),
        bad_quads: bad_after,
        poles_valence3: p3,
        poles_valence5_plus: p5,
        refine_passes_used: passes,
        orientation,
        mirror_plane,
        symmetrized,
        stages: st.list,
    };
    check(progress, 1.0, "Done")?;
    Ok((out, report))
}

/// Triangles of the polygon mesh: each quad is split along its shorter
/// diagonal (which is returned so the quad is known).
fn triangulate(m: &PolyMesh, p: &[Vec3]) -> (Vec<[u32; 3]>, Vec<[u32; 2]>) {
    let mut tris = Vec::with_capacity(2 * m.quads.len() + m.tris.len());
    let mut diag = Vec::with_capacity(m.quads.len());
    for q in &m.quads {
        let [a, b, c, d] = *q;
        let d02 = p[a as usize].distance_squared(p[c as usize]);
        let d13 = p[b as usize].distance_squared(p[d as usize]);
        if d02 <= d13 {
            tris.push([a, b, c]);
            tris.push([a, c, d]);
            diag.push([a.min(c), a.max(c)]);
        } else {
            tris.push([a, b, d]);
            tris.push([b, c, d]);
            diag.push([b.min(d), b.max(d)]);
        }
    }
    tris.extend_from_slice(&m.tris);
    (tris, diag)
}
