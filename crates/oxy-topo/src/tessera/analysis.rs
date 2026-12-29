//! Surface analysis for Projection Remesh: edges, creases, consistent
//! outward orientation, principal curvatures, the Arc Edge size scale,
//! small/large face classification and the crease-weighted density field.
//!
//! Ported from Tessera Projection by its author; licensed for Meadow
//! Sculpt under LICENSE-MEADOW (`arc_flow/core/retopo.py`, "Part 1: NumPy
//! only"). The NumPy vectorisation is replaced by plain loops; the maths is
//! the same. Only triangle input is handled here (Meadow Sculpt meshes are
//! triangles; quads are triangle pairs).

use glam::{DVec3, Vec3};

/// Unique edges of a triangle mesh and the (up to two) triangles on each.
pub struct Edges {
    /// `[low, high]` vertex pairs.
    pub verts: Vec<[u32; 2]>,
    /// First two triangles using the edge (`u32::MAX` for none).
    pub faces: Vec<[u32; 2]>,
    /// First two corner uses (`3 * triangle + corner`, the corner the edge starts at).
    pub loops: Vec<[u32; 2]>,
    /// Number of triangles on the edge (1 = boundary, >2 = non-manifold).
    pub count: Vec<u32>,
}

pub const NONE: u32 = u32::MAX;

impl Edges {
    pub fn new(triangles: &[[u32; 3]]) -> Self {
        let mut uses: Vec<(u64, u32)> = Vec::with_capacity(triangles.len() * 3);
        for (t, tri) in triangles.iter().enumerate() {
            for i in 0..3 {
                let a = tri[i];
                let b = tri[(i + 1) % 3];
                let key = (u64::from(a.min(b)) << 32) | u64::from(a.max(b));
                uses.push((key, (3 * t + i) as u32));
            }
        }
        uses.sort_unstable();
        let mut e = Edges { verts: Vec::new(), faces: Vec::new(), loops: Vec::new(), count: Vec::new() };
        let mut i = 0;
        while i < uses.len() {
            let key = uses[i].0;
            let mut j = i;
            while j < uses.len() && uses[j].0 == key {
                j += 1;
            }
            let l0 = uses[i].1;
            let l1 = if j - i >= 2 { uses[i + 1].1 } else { NONE };
            e.verts.push([(key >> 32) as u32, key as u32]);
            e.loops.push([l0, l1]);
            e.faces.push([l0 / 3, if l1 == NONE { NONE } else { l1 / 3 }]);
            e.count.push((j - i) as u32);
            i = j;
        }
        e
    }

    pub fn len(&self) -> usize {
        self.verts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.verts.is_empty()
    }

    /// Two triangles, consistently oriented (the edge is walked in opposite directions).
    pub fn manifold(&self, e: usize) -> bool {
        self.count[e] == 2
    }
}

/// Unit normals, areas and centroids of triangles.
pub fn face_geometry(positions: &[Vec3], triangles: &[[u32; 3]]) -> (Vec<Vec3>, Vec<f32>, Vec<Vec3>) {
    let mut n = Vec::with_capacity(triangles.len());
    let mut area = Vec::with_capacity(triangles.len());
    let mut cen = Vec::with_capacity(triangles.len());
    for t in triangles {
        let [a, b, c] = t.map(|i| positions[i as usize]);
        let cr = (b - a).cross(c - a);
        let l = cr.length();
        n.push(if l > 0.0 { cr / l } else { Vec3::ZERO });
        area.push(0.5 * l);
        cen.push((a + b + c) / 3.0);
    }
    (n, area, cen)
}

pub fn bbox_diagonal(positions: &[Vec3]) -> f32 {
    let b = oxy_mesh::Aabb::from_points(positions.iter().copied());
    b.extent().length().max(1e-12)
}

/// Result of [`orient_outward`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OrientInfo {
    pub components: usize,
    pub open_components: usize,
    pub inconsistent_edges: usize,
    pub nonmanifold_edges: usize,
    pub flipped: usize,
}

/// Which triangles must be flipped so every connected component is
/// consistently oriented and faces outward: a breadth-first flood across
/// manifold edges gives each triangle a parity relative to its component's
/// seed; closed components are then flipped when their signed volume is
/// negative, open ones when they face toward their centroid (a heuristic).
pub fn orient_outward(positions: &[Vec3], triangles: &[[u32; 3]], edges: &Edges) -> (Vec<bool>, OrientInfo) {
    let nf = triangles.len();
    // Adjacency over manifold edges: (neighbour, "same direction" flag).
    let mut adj: Vec<Vec<(u32, bool)>> = vec![Vec::new(); nf];
    let mut open_edge = vec![false; nf];
    for e in 0..edges.len() {
        if edges.count[e] == 2 {
            let [la, lb] = edges.loops[e];
            let (fa, fb) = (la / 3, lb / 3);
            let start_a = triangles[fa as usize][(la % 3) as usize];
            let start_b = triangles[fb as usize][(lb % 3) as usize];
            let same = start_a == start_b;
            adj[fa as usize].push((fb, same));
            adj[fb as usize].push((fa, same));
        } else if edges.count[e] == 1 {
            open_edge[edges.faces[e][0] as usize] = true;
        }
    }
    let mut comp = vec![u32::MAX; nf];
    let mut par = vec![false; nf];
    let mut ncomp = 0u32;
    let mut queue = std::collections::VecDeque::new();
    let mut inconsistent = 0usize;
    for seed in 0..nf {
        if comp[seed] != u32::MAX {
            continue;
        }
        comp[seed] = ncomp;
        queue.push_back(seed as u32);
        while let Some(f) = queue.pop_front() {
            for &(g, same) in &adj[f as usize] {
                let want = par[f as usize] ^ same;
                if comp[g as usize] == u32::MAX {
                    comp[g as usize] = ncomp;
                    par[g as usize] = want;
                    queue.push_back(g);
                } else if par[g as usize] != want {
                    inconsistent += 1;
                }
            }
        }
        ncomp += 1;
    }
    let (nrm, area, cen) = face_geometry(positions, triangles);
    let nc = ncomp as usize;
    let mut vol = vec![0.0f64; nc];
    let mut open = vec![false; nc];
    let mut csum = vec![DVec3::ZERO; nc];
    let mut asum = vec![0.0f64; nc];
    for f in 0..nf {
        let c = comp[f] as usize;
        let s = if par[f] { -1.0 } else { 1.0 };
        vol[c] += s * f64::from(area[f]) * f64::from(nrm[f].dot(cen[f])) / 3.0;
        open[c] |= open_edge[f];
        csum[c] += cen[f].as_dvec3() * f64::from(area[f]);
        asum[c] += f64::from(area[f]);
    }
    let mut heur = vec![0.0f64; nc];
    for f in 0..nf {
        let c = comp[f] as usize;
        let s = if par[f] { -1.0 } else { 1.0 };
        let cc = csum[c] / asum[c].max(1e-300);
        heur[c] += s * f64::from(area[f]) * nrm[f].as_dvec3().dot(cen[f].as_dvec3() - cc);
    }
    let comp_flip: Vec<bool> = (0..nc).map(|c| if open[c] { heur[c] < 0.0 } else { vol[c] < 0.0 }).collect();
    let flip: Vec<bool> = (0..nf).map(|f| par[f] ^ comp_flip[comp[f] as usize]).collect();
    let info = OrientInfo {
        components: nc,
        open_components: open.iter().filter(|&&o| o).count(),
        inconsistent_edges: inconsistent / 2,
        nonmanifold_edges: edges.count.iter().filter(|&&c| c > 2).count(),
        flipped: flip.iter().filter(|&&f| f).count(),
    };
    (flip, info)
}

/// Dihedral (turn) angle of each manifold edge in radians; 0 elsewhere.
pub fn edge_dihedral(normals: &[Vec3], edges: &Edges) -> Vec<f32> {
    (0..edges.len())
        .map(|e| {
            if edges.count[e] != 2 {
                return 0.0;
            }
            let [a, b] = edges.faces[e];
            normals[a as usize].dot(normals[b as usize]).clamp(-1.0, 1.0).acos()
        })
        .collect()
}

/// Area-weighted vertex normals.
pub fn vertex_normals(positions: &[Vec3], triangles: &[[u32; 3]]) -> Vec<Vec3> {
    let mut vn = vec![Vec3::ZERO; positions.len()];
    for t in triangles {
        let [a, b, c] = t.map(|i| positions[i as usize]);
        let w = (b - a).cross(c - a);
        for &i in t {
            vn[i as usize] += w;
        }
    }
    vn.iter().map(|n| n.normalize_or_zero()).collect()
}

/// Principal curvatures per vertex: a shape operator fitted by least
/// squares to the edge normal curvatures kappa_n(v->u) = -2 n.(u-v)/|u-v|^2
/// (exact for a sphere), in the tangent frame of each vertex. Returns
/// (k1, k2) with k1 >= k2, convex positive.
pub fn principal_curvatures(positions: &[Vec3], edges: &Edges, vn: &[Vec3]) -> (Vec<f32>, Vec<f32>) {
    let nv = positions.len();
    let frames: Vec<(DVec3, DVec3, DVec3)> = vn
        .iter()
        .map(|n| {
            let n = n.as_dvec3();
            let r = if n.x.abs() < 0.9 { DVec3::X } else { DVec3::Y };
            let e1 = n.cross(r).normalize_or_zero();
            (n, e1, n.cross(e1))
        })
        .collect();
    let mut a = vec![[0.0f64; 6]; nv]; // symmetric 3x3: xx xy xz yy yz zz
    let mut b = vec![[0.0f64; 3]; nv];
    for e in &edges.verts {
        for (s, d) in [(e[0], e[1]), (e[1], e[0])] {
            let (n, e1, e2) = frames[s as usize];
            let dv = (positions[d as usize] - positions[s as usize]).as_dvec3();
            let dn = dv.dot(n);
            let l2 = dv.length_squared().max(1e-300);
            let kn = -2.0 * dn / l2;
            let t = dv - dn * n;
            let tl = t.length();
            if tl <= 1e-12 * l2.sqrt() {
                continue;
            }
            let tu = t / tl;
            let (tx, ty) = (tu.dot(e1), tu.dot(e2));
            let r = [tx * tx, 2.0 * tx * ty, ty * ty];
            let m = &mut a[s as usize];
            m[0] += r[0] * r[0];
            m[1] += r[0] * r[1];
            m[2] += r[0] * r[2];
            m[3] += r[1] * r[1];
            m[4] += r[1] * r[2];
            m[5] += r[2] * r[2];
            let bb = &mut b[s as usize];
            for k in 0..3 {
                bb[k] += r[k] * kn;
            }
        }
    }
    let mut k1 = vec![0.0f32; nv];
    let mut k2 = vec![0.0f32; nv];
    for v in 0..nv {
        let m = a[v];
        let mat = glam::DMat3::from_cols(
            DVec3::new(m[0] + 1e-9, m[1], m[2]),
            DVec3::new(m[1], m[3] + 1e-9, m[4]),
            DVec3::new(m[2], m[4], m[5] + 1e-9),
        );
        let det = mat.determinant();
        if det.abs() < 1e-24 {
            continue;
        }
        let abc = mat.inverse() * DVec3::from_array(b[v]);
        let (aa, bb, cc) = (abc.x, abc.y, abc.z);
        let mean = 0.5 * (aa + cc);
        let rad = (0.25 * (aa - cc).powi(2) + bb * bb).sqrt();
        k1[v] = (mean + rad) as f32;
        k2[v] = (mean - rad) as f32;
    }
    (k1, k2)
}

/// Arc Edge size scale: the arc length of the surface curve over a 45
/// degree turn (a 1/8 circle), s = (pi/4)/|kappa|, exact Euclidean
/// geometry (the Arc Edge ladder of the LEATR documentation is only the
/// scale measure that drives density). `cap` bounds flat regions.
pub fn arc_scale(k1: &[f32], k2: &[f32], cap: f32) -> Vec<f32> {
    k1.iter()
        .zip(k2)
        .map(|(&a, &b)| ((std::f32::consts::FRAC_PI_4) / a.abs().max(b.abs()).max(1e-12)).min(cap))
        .collect()
}

/// Gradation smoothing of a size field: a neighbour may exceed the smaller
/// one by at most (gradation-1) x edge length.
pub fn grade_size(s: &mut [f32], edges: &Edges, positions: &[Vec3], gradation: f32, iters: usize) {
    let ln: Vec<f32> = edges
        .verts
        .iter()
        .map(|e| positions[e[0] as usize].distance(positions[e[1] as usize]) * (gradation - 1.0))
        .collect();
    for _ in 0..iters {
        let mut changed = false;
        for (e, l) in edges.verts.iter().zip(&ln) {
            let (a, b) = (e[0] as usize, e[1] as usize);
            if s[b] + l < s[a] * (1.0 - 1e-6) {
                s[a] = s[b] + l;
                changed = true;
            }
            if s[a] + l < s[b] * (1.0 - 1e-6) {
                s[b] = s[a] + l;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// Otsu threshold of a 1-D sample: (threshold, separability 0..1).
pub fn otsu_threshold(x: &[f32], bins: usize) -> (f32, f32) {
    if x.len() < 2 {
        return (x.first().copied().unwrap_or(0.0), 0.0);
    }
    let lo = x.iter().copied().fold(f32::INFINITY, f32::min);
    let hi = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if hi - lo < 1e-12 {
        return (lo, 0.0);
    }
    let w = (hi - lo) / bins as f32;
    let mut hist = vec![0.0f64; bins];
    for &v in x {
        let k = (((v - lo) / w) as usize).min(bins - 1);
        hist[k] += 1.0;
    }
    let centres: Vec<f64> = (0..bins).map(|k| f64::from(lo) + (k as f64 + 0.5) * f64::from(w)).collect();
    let total: f64 = hist.iter().sum();
    let mean_all: f64 = hist.iter().zip(&centres).map(|(h, c)| h * c).sum::<f64>() / total;
    let var_all: f64 = hist.iter().zip(&centres).map(|(h, c)| h * (c - mean_all).powi(2)).sum::<f64>();
    let (mut w0, mut s0) = (0.0f64, 0.0f64);
    let sum_all: f64 = hist.iter().zip(&centres).map(|(h, c)| h * c).sum();
    let (mut best, mut best_k) = (-1.0f64, 0usize);
    for k in 0..bins - 1 {
        w0 += hist[k];
        s0 += hist[k] * centres[k];
        let w1 = total - w0;
        if w0 <= 0.0 || w1 <= 0.0 {
            continue;
        }
        let m0 = s0 / w0;
        let m1 = (sum_all - s0) / w1;
        let between = w0 * w1 * (m0 - m1).powi(2);
        if between > best {
            best = between;
            best_k = k;
        }
    }
    let sep = if var_all > 0.0 { (best / (var_all * total)).clamp(0.0, 1.0) } else { 0.0 };
    // Between the upper edge of bin k and the upper edge of bin k+1, as in the add-on.
    let edge = |k: usize| lo + w * k as f32;
    (0.5 * (edge(best_k + 1) + edge((best_k + 2).min(bins))), sep as f32)
}

fn find(par: &mut [u32], mut x: u32) -> u32 {
    while par[x as usize] != x {
        par[x as usize] = par[par[x as usize] as usize];
        x = par[x as usize];
    }
    x
}

/// Triangle regions connected across edges where `cross_ok` (union-find).
pub fn face_regions(nf: usize, edges: &Edges, cross_ok: &[bool]) -> (Vec<u32>, usize) {
    let mut par: Vec<u32> = (0..nf as u32).collect();
    for e in 0..edges.len() {
        if edges.count[e] == 2 && cross_ok[e] {
            let [a, b] = edges.faces[e];
            let (ra, rb) = (find(&mut par, a), find(&mut par, b));
            if ra != rb {
                par[ra.max(rb) as usize] = ra.min(rb);
            }
        }
    }
    let mut label = vec![u32::MAX; nf];
    let mut next = 0u32;
    let mut out = vec![0u32; nf];
    for f in 0..nf {
        let r = find(&mut par, f as u32) as usize;
        if label[r] == u32::MAX {
            label[r] = next;
            next += 1;
        }
        out[f] = label[r];
    }
    (out, next as usize)
}

/// What [`analyse`] found.
pub struct Analysis {
    pub edges: Edges,
    pub dihedral: Vec<f32>,
    pub sharp_edge: Vec<bool>,
    /// Crease angle used, radians.
    pub crease_angle: f32,
    /// Per-vertex 0..1 target-density weight.
    pub density: Vec<f32>,
    /// Per-vertex: on a sharp or boundary edge.
    pub on_sharp: Vec<bool>,
    pub on_boundary: Vec<bool>,
    pub median_face_size: f32,
    pub small_faces: usize,
    pub regions: usize,
}

/// Crease angle from the dihedral distribution: the 85th percentile of the
/// dihedrals above 2 degrees, kept within 15..40 degrees.
pub fn auto_crease_angle(dihedral: &[f32], edges: &Edges) -> f32 {
    let mut d: Vec<f32> = (0..edges.len())
        .filter(|&e| edges.count[e] == 2 && dihedral[e] > 2f32.to_radians())
        .map(|e| dihedral[e])
        .collect();
    if d.is_empty() {
        return 25f32.to_radians();
    }
    let k = ((d.len() - 1) as f32 * 0.85).round() as usize;
    let (_, v, _) = d.select_nth_unstable_by(k, f32::total_cmp);
    v.clamp(15f32.to_radians(), 40f32.to_radians())
}

/// Options of [`analyse`].
pub struct AnalyseOptions {
    /// None: automatic.
    pub crease_angle: Option<f32>,
    pub sharp_angle: f32,
    pub band_rings: u32,
    pub band_decay: f32,
}

/// Full analysis of a triangle mesh: creases, curvature, face size and the
/// crease-weighted density field that drives the relaxation.
pub fn analyse(positions: &[Vec3], triangles: &[[u32; 3]], opts: &AnalyseOptions) -> Analysis {
    let nv = positions.len();
    let nf = triangles.len();
    let edges = Edges::new(triangles);
    let (nrm, area, _) = face_geometry(positions, triangles);
    let dih = edge_dihedral(&nrm, &edges);
    let crease_angle = opts.crease_angle.unwrap_or_else(|| auto_crease_angle(&dih, &edges)).max(1e-3);
    let crease_e: Vec<f32> = dih.iter().map(|d| (d / crease_angle).clamp(0.0, 1.0)).collect();
    let sharp: Vec<bool> = dih.iter().map(|&d| d >= opts.sharp_angle).collect();
    let mut crease_v = vec![0.0f32; nv];
    let mut on_sharp = vec![false; nv];
    let mut on_boundary = vec![false; nv];
    for e in 0..edges.len() {
        let [a, b] = edges.verts[e];
        let c = if edges.count[e] == 1 { 1.0 } else { crease_e[e] };
        for v in [a, b] {
            crease_v[v as usize] = crease_v[v as usize].max(c);
            on_sharp[v as usize] |= sharp[e];
            on_boundary[v as usize] |= edges.count[e] == 1;
        }
    }
    let diag = bbox_diagonal(positions);
    // Arc Edge curvature scale.
    let vn = vertex_normals(positions, triangles);
    let (k1, k2) = principal_curvatures(positions, &edges, &vn);
    let mut s_arc = arc_scale(&k1, &k2, 0.5 * diag);
    grade_size(&mut s_arc, &edges, positions, 2.0, 25);
    // Face size; oversize faces (sparse tessellation) are not feature size.
    let mut max_e = vec![0.0f32; nf];
    for e in 0..edges.len() {
        let [a, b] = edges.verts[e];
        let l = positions[a as usize].distance(positions[b as usize]);
        for f in edges.faces[e] {
            if f != NONE {
                max_e[f as usize] = max_e[f as usize].max(l);
            }
        }
    }
    let oversize: Vec<bool> = max_e.iter().map(|&m| m > 0.04 * diag).collect();
    let fsize: Vec<f32> = area.iter().map(|a| a.max(1e-30).sqrt().min(0.04 * diag)).collect();
    let lsz: Vec<f32> = fsize.iter().map(|s| s.ln()).collect();
    let crossable: Vec<bool> = crease_e.iter().map(|&c| c < 0.5).collect();
    let (regions, nreg) = face_regions(nf, &edges, &crossable);
    let med = {
        let mut s = fsize.clone();
        if s.is_empty() {
            1.0
        } else {
            let k = s.len() / 2;
            *s.select_nth_unstable_by(k, f32::total_cmp).1
        }
    };
    let (gthr, gsep) = otsu_threshold(&lsz, 64);
    let global = if gsep >= 0.35 { gthr } else { f32::NEG_INFINITY };
    let mut small = vec![false; nf];
    if nreg > 5000 {
        for f in 0..nf {
            small[f] = lsz[f] < global;
        }
    } else {
        let mut by_region: Vec<Vec<u32>> = vec![Vec::new(); nreg];
        for (f, &r) in regions.iter().enumerate() {
            by_region[r as usize].push(f as u32);
        }
        for idx in &by_region {
            let t = if idx.len() >= 24 {
                let vals: Vec<f32> = idx.iter().map(|&f| lsz[f as usize]).collect();
                let (t, sep) = otsu_threshold(&vals, 64);
                // Only trust a split that separates two populations.
                if sep < 0.35 { global } else { t }
            } else {
                global
            };
            for &f in idx {
                small[f as usize] = lsz[f as usize] < t;
            }
        }
    }
    for f in 0..nf {
        small[f] &= !oversize[f];
    }
    let mut small_v = vec![0.0f32; nv];
    let mut cnt_v = vec![0.0f32; nv];
    for (f, t) in triangles.iter().enumerate() {
        for &v in t {
            cnt_v[v as usize] += 1.0;
            if small[f] {
                small_v[v as usize] += 1.0;
            }
        }
    }
    // Arc Edge density: an arc much shorter than four typical faces means the
    // surface bends tighter than the tessellation resolves.
    let l_ref = 4.0 * med;
    let mut density: Vec<f32> = (0..nv)
        .map(|v| {
            let sv = small_v[v] / cnt_v[v].max(1.0);
            let arc = ((l_ref / s_arc[v].max(1e-30)).log2() / 3.0).clamp(0.0, 1.0);
            crease_v[v].max(0.5 * sv).max(0.8 * arc)
        })
        .collect();
    // Widen by `band_rings` neighbour steps.
    for _ in 0..opts.band_rings {
        let prev = density.clone();
        for [a, b] in &edges.verts {
            let (a, b) = (*a as usize, *b as usize);
            density[a] = density[a].max(opts.band_decay * prev[b]);
            density[b] = density[b].max(opts.band_decay * prev[a]);
        }
    }
    Analysis {
        dihedral: dih,
        sharp_edge: sharp,
        crease_angle,
        density,
        on_sharp,
        on_boundary,
        median_face_size: med,
        small_faces: small.iter().filter(|&&s| s).count(),
        regions: nreg,
        edges,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_mesh::primitives;

    #[test]
    fn sphere_curvature_is_one_over_radius() {
        let m = primitives::icosphere(4, 2.0);
        let e = Edges::new(&m.triangles);
        let vn = vertex_normals(&m.positions, &m.triangles);
        let (k1, k2) = principal_curvatures(&m.positions, &e, &vn);
        let mean = k1.iter().chain(&k2).sum::<f32>() / (2 * k1.len()) as f32;
        assert!((mean - 0.5).abs() < 0.02, "mean curvature {mean}");
    }

    #[test]
    fn a_closed_mesh_turned_inside_out_is_flipped_back() {
        let m = primitives::icosphere(2, 1.0);
        let tris: Vec<[u32; 3]> = m.triangles.iter().map(|t| [t[0], t[2], t[1]]).collect();
        let e = Edges::new(&tris);
        let (flip, info) = orient_outward(&m.positions, &tris, &e);
        assert!(flip.iter().all(|&f| f), "{info:?}");
        assert_eq!(info.components, 1);
        let (flip, _) = orient_outward(&m.positions, &m.triangles, &Edges::new(&m.triangles));
        assert!(flip.iter().all(|&f| !f));
    }

    #[test]
    fn cube_edges_are_sharp_and_dense() {
        let m = primitives::cube(4, 2.0);
        let a = analyse(
            &m.positions,
            &m.triangles,
            &AnalyseOptions { crease_angle: None, sharp_angle: 50f32.to_radians(), band_rings: 0, band_decay: 0.75 },
        );
        assert_eq!(a.sharp_edge.iter().filter(|&&s| s).count(), 12 * 4, "four segments per cube edge");
        for (v, p) in m.positions.iter().enumerate() {
            let on_edge = [p.x, p.y, p.z].iter().filter(|c| (c.abs() - 1.0).abs() < 1e-4).count() >= 2;
            assert_eq!(a.on_sharp[v], on_edge, "{p}");
            if on_edge {
                assert!(a.density[v] > 0.99);
            }
        }
    }

    #[test]
    fn otsu_splits_two_populations() {
        let mut x = vec![1.0f32; 100];
        x.extend(vec![5.0f32; 100]);
        let (t, sep) = otsu_threshold(&x, 64);
        assert!(t > 1.0 && t < 5.0 && sep > 0.9, "{t} {sep}");
    }
}
