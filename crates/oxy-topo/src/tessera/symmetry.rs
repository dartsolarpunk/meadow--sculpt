//! Mirror plane detection with no origin or orientation assumption, and
//! symmetrize (positions) about it.
//!
//! Ported from Tessera Projection by its author; licensed for Meadow
//! Sculpt under LICENSE-MEADOW (`arc_flow/core/retopo.py`:
//! `detect_symmetry`, `classify_symmetry`, `symmetrize_points`,
//! `choose_side`). Candidate planes are the principal axes of the surface
//! samples (plus a ring of directions when two eigenvalues are nearly
//! equal); each is scored by reflecting the samples and measuring their
//! distance to the surface projection; the best is refined by coordinate
//! descent on two tilt angles and the offset. The add-on's exact half-mesh
//! mirror (Blender's bisect and mirror operators) is not ported: only the
//! positions are made symmetric, as in the add-on's fast path.

use super::bvh::SurfaceBvh;
use glam::{DMat3, DVec3, Vec3};
use rayon::prelude::*;

/// How symmetric the surface is about the plane found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymmetryClass {
    Symmetric,
    NearSymmetric,
    Asymmetric,
}

/// The mirror plane found and how well it fits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MirrorPlane {
    pub normal: Vec3,
    pub point: Vec3,
    /// Mean and 95th percentile mirror distance, fractions of the bounding diagonal.
    pub mean: f32,
    pub p95: f32,
    pub class: SymmetryClass,
    /// 1 - mean / 2% of the diagonal, clamped at 0.
    pub confidence: f32,
}

pub fn classify(mean: f32, p95: f32, frac_ok: f32) -> SymmetryClass {
    if p95 < 0.003 && mean < 0.001 {
        SymmetryClass::Symmetric
    } else if mean < 0.02 && frac_ok >= 0.8 {
        SymmetryClass::NearSymmetric
    } else {
        SymmetryClass::Asymmetric
    }
}

pub fn reflect(p: Vec3, point: Vec3, n: Vec3) -> Vec3 {
    p - 2.0 * (p - point).dot(n) * n
}

fn distances(bvh: &SurfaceBvh, samples: &[Vec3], point: Vec3, n: Vec3, diag: f32) -> Vec<f32> {
    samples
        .par_iter()
        .map(|&p| bvh.closest(reflect(p, point, n)).map_or(diag, |h| h.distance_sq.sqrt()) / diag)
        .collect()
}

fn percentile(d: &mut [f32], q: f32) -> f32 {
    if d.is_empty() {
        return 0.0;
    }
    let k = ((d.len() - 1) as f32 * q).round() as usize;
    *d.select_nth_unstable_by(k, f32::total_cmp).1
}

fn score(bvh: &SurfaceBvh, samples: &[Vec3], point: Vec3, n: Vec3, diag: f32) -> f32 {
    let mut d = distances(bvh, samples, point, n, diag);
    let mean = d.iter().sum::<f32>() / d.len().max(1) as f32;
    0.5 * mean + 0.5 * percentile(&mut d, 0.95)
}

/// Deterministic surface samples: vertices and triangle centroids, strided
/// to about `n` points, and the area-weighted centroid.
pub fn surface_samples(positions: &[Vec3], triangles: &[[u32; 3]], n: usize) -> (Vec<Vec3>, Vec3) {
    let mut all: Vec<Vec3> = positions.to_vec();
    let mut csum = DVec3::ZERO;
    let mut asum = 0.0f64;
    for t in triangles {
        let [a, b, c] = t.map(|i| positions[i as usize]);
        let cen = (a + b + c) / 3.0;
        all.push(cen);
        let ar = f64::from((b - a).cross(c - a).length());
        csum += cen.as_dvec3() * ar;
        asum += ar;
    }
    let stride = (all.len() / n.max(1)).max(1);
    let samples = all.into_iter().step_by(stride).collect();
    (samples, (csum / asum.max(1e-300)).as_vec3())
}

fn frame(n: Vec3) -> (Vec3, Vec3) {
    let r = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let u = n.cross(r).normalize();
    (u, n.cross(u))
}

/// Find the best single mirror plane of the surface in `bvh`. `force`:
/// only the offset along this normal is searched (a chosen axis).
pub fn detect(bvh: &SurfaceBvh, samples: &[Vec3], centroid: Vec3, diag: f32, force: Option<Vec3>) -> MirrorPlane {
    let sub: Vec<Vec3> = samples.iter().copied().step_by((samples.len() / 500).max(1)).collect();
    let mut cands: Vec<Vec3> = Vec::new();
    if let Some(f) = force {
        cands.push(f.normalize());
    } else {
        let mut cov = DMat3::ZERO;
        for p in samples {
            let d = (*p - centroid).as_dvec3();
            cov += DMat3::from_cols(d * d.x, d * d.y, d * d.z);
        }
        let (w, ax) = symmetric_eigen(cov);
        for a in ax {
            cands.push(a.as_vec3());
        }
        for (i, j) in [(0usize, 1usize), (1, 2)] {
            if w[j] > 0.0 && w[i] / w[j].max(1e-300) < 1.15 {
                for k in 0..12 {
                    let a = std::f64::consts::PI * k as f64 / 12.0;
                    cands.push((ax[i] * a.cos() + ax[j] * a.sin()).as_vec3());
                }
            }
        }
    }
    let mut best: Option<(f32, Vec3)> = None;
    for n in cands {
        let n = n.normalize_or_zero();
        if n == Vec3::ZERO {
            continue;
        }
        let s = score(bvh, &sub, centroid, n, diag);
        if best.is_none_or(|(b, _)| s < b) {
            best = Some((s, n));
        }
    }
    let (mut best_s, mut n) = best.unwrap_or((f32::INFINITY, Vec3::X));
    let mut p = centroid;
    let mut steps = [2f32.to_radians(), 2f32.to_radians(), 0.01 * diag];
    if force.is_some() {
        steps[0] = 0.0;
        steps[1] = 0.0;
        let mut d = distances(bvh, samples, p, n, diag);
        let mean = d.iter().sum::<f32>() / d.len().max(1) as f32;
        let ok = d.iter().filter(|&&x| x < 0.02).count() as f32 / d.len().max(1) as f32;
        if classify(mean, percentile(&mut d, 0.95), ok) == SymmetryClass::Symmetric {
            steps[2] = 0.0;
        }
    }
    for _ in 0..5 {
        for k in 0..3 {
            if steps[k] == 0.0 {
                continue;
            }
            for sgn in [1.0f32, -1.0] {
                let (u, v) = frame(n);
                let (mut nn, mut pp) = (n, p);
                match k {
                    0 => nn = n * (sgn * steps[0]).cos() + u * (sgn * steps[0]).sin(),
                    1 => nn = n * (sgn * steps[1]).cos() + v * (sgn * steps[1]).sin(),
                    _ => pp = p + sgn * steps[2] * n,
                }
                let nn = nn.normalize();
                let s = score(bvh, &sub, pp, nn, diag);
                if s < best_s - 1e-12 {
                    best_s = s;
                    n = nn;
                    p = pp;
                    break;
                }
            }
        }
        steps.iter_mut().for_each(|s| *s *= 0.5);
    }
    let mut d = distances(bvh, samples, p, n, diag);
    let mean = d.iter().sum::<f32>() / d.len().max(1) as f32;
    let frac = d.iter().filter(|&&x| x < 0.02).count() as f32 / d.len().max(1) as f32;
    let p95 = percentile(&mut d, 0.95);
    // Snap to a local axis through the origin when it is that.
    for (i, e) in [Vec3::X, Vec3::Y, Vec3::Z].into_iter().enumerate() {
        if n.dot(e).abs() > 0.5f32.to_radians().cos() && p[i].abs() < 1e-3 * diag {
            n = e * n.dot(e).signum();
            p -= p.dot(e) * e;
            break;
        }
    }
    MirrorPlane {
        normal: n,
        point: p,
        mean,
        p95,
        class: classify(mean, p95, frac),
        confidence: (1.0 - mean / 0.02).max(0.0),
    }
}

/// Eigen decomposition of a symmetric 3x3 matrix (Jacobi rotations).
/// Returns eigenvalues in descending order and their unit vectors.
fn symmetric_eigen(m: DMat3) -> ([f64; 3], [DVec3; 3]) {
    let mut a = m.to_cols_array_2d();
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..50 {
        let mut off = 0.0;
        for i in 0..3 {
            for j in i + 1..3 {
                off += a[i][j] * a[i][j];
            }
        }
        if off < 1e-30 {
            break;
        }
        for p in 0..3 {
            for q in p + 1..3 {
                if a[p][q].abs() < 1e-300 {
                    continue;
                }
                let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let t = if theta == 0.0 { 1.0 } else { t };
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..3 {
                    let akp = a[k][p];
                    let akq = a[k][q];
                    a[k][p] = c * akp - s * akq;
                    a[k][q] = s * akp + c * akq;
                }
                for k in 0..3 {
                    let apk = a[p][k];
                    let aqk = a[q][k];
                    a[p][k] = c * apk - s * aqk;
                    a[q][k] = s * apk + c * aqk;
                }
                for row in &mut v {
                    let vp = row[p];
                    let vq = row[q];
                    row[p] = c * vp - s * vq;
                    row[q] = s * vp + c * vq;
                }
            }
        }
    }
    let mut idx = [0usize, 1, 2];
    idx.sort_by(|&x, &y| a[y][y].total_cmp(&a[x][x]));
    let w = idx.map(|i| a[i][i]);
    let vecs = idx.map(|i| DVec3::new(v[0][i], v[1][i], v[2][i]).normalize_or_zero());
    (w, vecs)
}

/// Which side of the plane is trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SymmetrySide {
    /// The side with more detail: more triangles, then more feature
    /// strength (dihedral x edge length), then more area.
    #[default]
    Auto,
    /// The side the plane normal points to.
    Positive,
    /// The other side.
    Negative,
    /// Both sides move halfway to the mirror of the surface.
    Average,
}

/// `true` when the positive side is trusted.
pub fn choose_side(positions: &[Vec3], triangles: &[[u32; 3]], plane: &MirrorPlane, side: SymmetrySide) -> bool {
    match side {
        SymmetrySide::Positive => return true,
        SymmetrySide::Negative => return false,
        _ => {}
    }
    let (n, p) = (plane.normal, plane.point);
    let mut faces = [0usize; 2];
    let mut area = [0.0f64; 2];
    for t in triangles {
        let [a, b, c] = t.map(|i| positions[i as usize]);
        let s = usize::from(((a + b + c) / 3.0 - p).dot(n) <= 0.0);
        faces[s] += 1;
        area[s] += f64::from((b - a).cross(c - a).length());
    }
    let ra = faces[0] as f64 / faces[1].max(1) as f64;
    if ra > 1.03 {
        return true;
    }
    if ra < 1.0 / 1.03 {
        return false;
    }
    let edges = super::analysis::Edges::new(triangles);
    let (nrm, _, cen) = super::analysis::face_geometry(positions, triangles);
    let dih = super::analysis::edge_dihedral(&nrm, &edges);
    let mut feat = [0.0f64; 2];
    for e in 0..edges.len() {
        let f = edges.faces[e][0] as usize;
        let s = usize::from((cen[f] - p).dot(n) <= 0.0);
        let [a, b] = edges.verts[e];
        feat[s] += f64::from(dih[e] * positions[a as usize].distance(positions[b as usize]));
    }
    if (feat[0] - feat[1]).abs() > 0.03 * feat[0].max(feat[1]).max(1e-300) {
        return feat[0] >= feat[1];
    }
    area[0] >= area[1]
}

/// Move points toward an exact mirror about the plane: points on the
/// untrusted side go to the mirror image of the trusted surface,
/// u' = lerp(u, reflect(project(reflect(u))), strength); Average moves
/// every point halfway there. Points within `seam_tol` of the plane are
/// projected onto the surface and then onto the plane.
pub fn symmetrize_points(
    points: &mut [Vec3],
    plane: &MirrorPlane,
    bvh: &SurfaceBvh,
    keep_positive: bool,
    side: SymmetrySide,
    strength: f32,
    seam_tol: f32,
) {
    let (n, p) = (plane.normal, plane.point);
    let s = strength.clamp(0.0, 1.0);
    points.par_iter_mut().for_each(|u| {
        let d = (*u - p).dot(n);
        let proj = |q: Vec3| bvh.closest(q).map_or(q, |h| h.point);
        if d.abs() <= seam_tol {
            let q = proj(*u);
            *u = q - (q - p).dot(n) * n;
            return;
        }
        let kept = if keep_positive { d > 0.0 } else { d < 0.0 };
        let m = reflect(proj(reflect(*u, p, n)), p, n);
        if side == SymmetrySide::Average {
            *u += s * (0.5 * (*u + m) - *u);
        } else if !kept {
            *u += s * (m - *u);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    fn blob(rot: Quat, shift: Vec3) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let m = oxy_mesh::primitives::icosphere(3, 1.0);
        // An ellipsoid with bumps on +y and +z: mirror-symmetric about x = 0 only.
        let pos = m
            .positions
            .iter()
            .map(|p| {
                let q = Vec3::new(p.x * 1.6, p.y + 0.3 * p.y.max(0.0).powi(3), p.z * 0.7 + 0.2 * p.z.max(0.0).powi(2));
                rot * q + shift
            })
            .collect();
        (pos, m.triangles.clone())
    }

    #[test]
    fn finds_the_mirror_plane_of_a_rotated_moved_shape() {
        let rot = Quat::from_euler(glam::EulerRot::XYZ, 0.4, -0.7, 0.2);
        let shift = Vec3::new(3.0, -2.0, 1.0);
        let (pos, tris) = blob(rot, shift);
        let bvh = SurfaceBvh::new(&pos, &tris);
        let (samples, c) = surface_samples(&pos, &tris, 2400);
        let diag = super::super::analysis::bbox_diagonal(&pos);
        let plane = detect(&bvh, &samples, c, diag, None);
        let want = rot * Vec3::X;
        assert!(plane.normal.dot(want).abs() > 2f32.to_radians().cos(), "{plane:?}");
        assert!((plane.point - shift).dot(want).abs() < 0.01 * diag, "{plane:?}");
        assert_ne!(plane.class, SymmetryClass::Asymmetric, "{plane:?}");
    }

    #[test]
    fn symmetrize_makes_a_lopsided_shape_symmetric() {
        let (mut pos, tris) = blob(Quat::IDENTITY, Vec3::ZERO);
        // Push the -x side out a little.
        for p in &mut pos {
            if p.x < 0.0 {
                p.x *= 1.05;
            }
        }
        let src = pos.clone();
        let bvh = SurfaceBvh::new(&src, &tris);
        let plane = MirrorPlane {
            normal: Vec3::X,
            point: Vec3::ZERO,
            mean: 0.0,
            p95: 0.0,
            class: SymmetryClass::NearSymmetric,
            confidence: 1.0,
        };
        symmetrize_points(&mut pos, &plane, &bvh, true, SymmetrySide::Positive, 1.0, 1e-4);
        let minx = pos.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
        let maxx = pos.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
        assert!((minx + maxx).abs() < 0.01, "{minx} {maxx}");
    }
}
