//! Simulate a coarse proxy of a dense garment and carry its motion back to every vertex.
//!
//! A dense import (a scanned shirt, a sculpted cape) can have far more vertices than an
//! interactive cloth solve needs. The caller decimates it to a proxy, simulates that, and
//! uses an [`Embedding`] to move the dense surface with it: each dense vertex is tied to the
//! proxy triangle nearest to it by in-plane barycentric coordinates plus a signed offset along
//! the triangle normal, the usual embedded-surface mapping of physically based animation
//! (e.g. Müller and Gross, "Interactive Virtual Materials", GI 2004, which embeds a detailed
//! surface in a coarse simulation mesh the same way). At the rest pose the mapping reproduces
//! the dense positions exactly, so parts that do not move stay where they were.

use crate::collider::closest_on_triangle;
use glam::Vec3;
use rayon::prelude::*;
use rustc_hash::FxHashMap;

/// One dense vertex's anchor on the proxy: triangle, barycentric weights of its second and
/// third corner (the first is `1 - u - v`), and height above the triangle's plane.
#[derive(Clone, Copy, Debug)]
struct Bind {
    tri: u32,
    u: f32,
    v: f32,
    offset: f32,
}

/// Dense vertices bound to a proxy triangle mesh.
pub struct Embedding {
    binds: Vec<Bind>,
    tris: Vec<[u32; 3]>,
}

impl Embedding {
    /// Bind every point of `dense` to the nearest triangle of the proxy (`proxy`, `tris`),
    /// both in their rest pose.
    pub fn new(dense: &[Vec3], proxy: &[Vec3], tris: &[[u32; 3]]) -> Self {
        let grid = TriangleGrid::new(proxy, tris);
        let binds = dense
            .iter()
            .map(|&p| {
                let Some(tri) = grid.nearest(p, proxy, tris) else {
                    return Bind { tri: u32::MAX, u: 0.0, v: 0.0, offset: 0.0 };
                };
                let [a, b, c] = tris[tri as usize].map(|i| proxy[i as usize]);
                let n = (b - a).cross(c - a).normalize_or_zero();
                let offset = (p - a).dot(n);
                let (u, v) = plane_barycentric(p - n * offset, a, b, c);
                Bind { tri, u, v, offset }
            })
            .collect();
        Self { binds, tris: tris.to_vec() }
    }

    /// Dense positions for the proxy at `proxy` (same vertex order as at binding).
    /// `rest` is returned unchanged for any point that found no triangle.
    pub fn apply(&self, proxy: &[Vec3], rest: &[Vec3]) -> Vec<Vec3> {
        self.binds
            .iter()
            .zip(rest)
            .map(|(b, &r)| {
                if b.tri == u32::MAX {
                    return r;
                }
                let [a, bb, c] = self.tris[b.tri as usize].map(|i| proxy[i as usize]);
                let n = (bb - a).cross(c - a).normalize_or_zero();
                a + (bb - a) * b.u + (c - a) * b.v + n * b.offset
            })
            .collect()
    }
}

/// For each point of `from`, the index of the nearest point of `to` (`u32::MAX` if `to` is empty).
pub fn nearest_points(from: &[Vec3], to: &[Vec3]) -> Vec<u32> {
    if to.is_empty() {
        return vec![u32::MAX; from.len()];
    }
    let (lo, hi) = to.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(l, h), p| (l.min(*p), h.max(*p)));
    // About two points per cell on a surface: the cell edge is the spacing the points would
    // have spread evenly over the box's largest face.
    let ext = (hi - lo).max(Vec3::splat(1e-6));
    let face = (ext.x * ext.y).max(ext.y * ext.z).max(ext.x * ext.z);
    let cell = (face * 2.0 / to.len() as f32).sqrt().max(ext.max_element() * 1e-4);
    let mut grid: FxHashMap<[i32; 3], Vec<u32>> = FxHashMap::default();
    for (i, p) in to.iter().enumerate() {
        grid.entry(key(*p, cell)).or_default().push(i as u32);
    }
    from.par_iter()
        .map(|&p| {
            ring_search(p, cell, &grid, |i| to[i as usize].distance_squared(p))
                .unwrap_or_else(|| brute(to.len(), |i| to[i as usize].distance_squared(p)))
        })
        .collect()
}

struct TriangleGrid {
    cell: f32,
    grid: FxHashMap<[i32; 3], Vec<u32>>,
}

impl TriangleGrid {
    fn new(points: &[Vec3], tris: &[[u32; 3]]) -> Self {
        let mean_edge = if tris.is_empty() {
            1.0
        } else {
            tris.iter().map(|t| points[t[0] as usize].distance(points[t[1] as usize])).sum::<f32>() / tris.len() as f32
        };
        let cell = mean_edge.max(1e-6);
        let mut grid: FxHashMap<[i32; 3], Vec<u32>> = FxHashMap::default();
        for (i, t) in tris.iter().enumerate() {
            let [a, b, c] = t.map(|i| points[i as usize]);
            let lo = key(a.min(b).min(c), cell);
            let hi = key(a.max(b).max(c), cell);
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        grid.entry([x, y, z]).or_default().push(i as u32);
                    }
                }
            }
        }
        Self { cell, grid }
    }

    fn nearest(&self, p: Vec3, points: &[Vec3], tris: &[[u32; 3]]) -> Option<u32> {
        if tris.is_empty() {
            return None;
        }
        let dist = |i: u32| {
            let [a, b, c] = tris[i as usize].map(|i| points[i as usize]);
            closest_on_triangle(p, a, b, c).distance_squared(p)
        };
        ring_search(p, self.cell, &self.grid, dist).or_else(|| Some(brute(tris.len(), dist)))
    }
}

/// Search grid cells in growing Chebyshev rings around `p`'s cell. After ring `r`, every
/// unvisited cell is at least `r * cell` away, so the search stops once the best candidate is
/// that close. Gives up (None) after a bounded number of rings so a far query falls back to
/// brute force instead of walking an empty grid.
fn ring_search(p: Vec3, cell: f32, grid: &FxHashMap<[i32; 3], Vec<u32>>, dist2: impl Fn(u32) -> f32) -> Option<u32> {
    const MAX_RING: i32 = 24;
    let c = key(p, cell);
    let mut best: Option<(f32, u32)> = None;
    for r in 0..=MAX_RING {
        for dx in -r..=r {
            for dy in -r..=r {
                for dz in -r..=r {
                    if dx.abs().max(dy.abs()).max(dz.abs()) != r {
                        continue;
                    }
                    let Some(list) = grid.get(&[c[0] + dx, c[1] + dy, c[2] + dz]) else { continue };
                    for &i in list {
                        let d = dist2(i);
                        if best.is_none_or(|(bd, bi)| d < bd || (d == bd && i < bi)) {
                            best = Some((d, i));
                        }
                    }
                }
            }
        }
        if let Some((d, i)) = best {
            let reach = r as f32 * cell;
            if d <= reach * reach {
                return Some(i);
            }
        }
    }
    None
}

fn brute(n: usize, dist2: impl Fn(u32) -> f32) -> u32 {
    (0..n as u32).min_by(|&a, &b| dist2(a).total_cmp(&dist2(b))).unwrap_or(u32::MAX)
}

fn key(p: Vec3, cell: f32) -> [i32; 3] {
    let k = (p / cell).floor();
    [k.x as i32, k.y as i32, k.z as i32]
}

/// Weights `(u, v)` of `b` and `c` for a point `q` in the plane of triangle `abc`
/// (Ericson, Real-Time Collision Detection 3.4). Not clamped: points just outside the
/// triangle keep their exact position.
fn plane_barycentric(q: Vec3, a: Vec3, b: Vec3, c: Vec3) -> (f32, f32) {
    let (v0, v1, v2) = (b - a, c - a, q - a);
    let (d00, d01, d11) = (v0.dot(v0), v0.dot(v1), v1.dot(v1));
    let (d20, d21) = (v2.dot(v0), v2.dot(v1));
    let denom = d00 * d11 - d01 * d01;
    if denom.abs() < 1e-20 {
        return (0.0, 0.0);
    }
    ((d11 * d20 - d01 * d21) / denom, (d00 * d21 - d01 * d20) / denom)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloth::grid;

    #[test]
    fn embedding_reproduces_the_rest_pose_and_follows_a_rigid_move() {
        // A fine sheet with a bump bound to a coarse flat proxy.
        let (mut dense, _) = grid(40, 40, 1.0, 1.0, Vec3::ZERO);
        for p in &mut dense {
            p.y = 0.02 * (p.x * 9.0).sin();
        }
        let (proxy, tris) = grid(6, 6, 1.0, 1.0, Vec3::ZERO);
        let embed = Embedding::new(&dense, &proxy, &tris);
        let same = embed.apply(&proxy, &dense);
        let err = same.iter().zip(&dense).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max);
        assert!(err < 1e-5, "rest pose error {err}");
        // Rotate the proxy a quarter turn about Z and lift it: the dense sheet follows rigidly.
        let rot = glam::Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let moved: Vec<Vec3> = proxy.iter().map(|p| rot * *p + Vec3::Y).collect();
        let out = embed.apply(&moved, &dense);
        let err = out.iter().zip(&dense).map(|(a, b)| a.distance(rot * *b + Vec3::Y)).fold(0.0, f32::max);
        assert!(err < 1e-4, "rigid move error {err}");
    }

    #[test]
    fn embedding_carries_a_draped_proxy_back_to_the_dense_mesh() {
        let (dense, _) = grid(31, 31, 1.0, 1.0, Vec3::new(0.0, 1.0, 0.0));
        let (proxy, tris) = grid(11, 11, 1.0, 1.0, Vec3::new(0.0, 1.0, 0.0));
        let embed = Embedding::new(&dense, &proxy, &tris);
        // Bend the proxy down along x like a drape over a bar: dense points follow it closely.
        let bend = |p: Vec3| Vec3::new(p.x, p.y - p.x * p.x, p.z);
        let bent: Vec<Vec3> = proxy.iter().map(|p| bend(*p)).collect();
        let out = embed.apply(&bent, &dense);
        let err = out.iter().zip(&dense).map(|(a, b)| a.distance(bend(*b))).fold(0.0, f32::max);
        assert!(err < 0.01, "dense surface strays {err} from the bent proxy");
    }

    #[test]
    fn nearest_points_match_brute_force() {
        let (to, _) = grid(13, 9, 2.0, 1.0, Vec3::ZERO);
        let from: Vec<Vec3> = (0..200)
            .map(|i| {
                let t = i as f32 * 0.37;
                Vec3::new(t.sin() * 1.3, (t * 0.7).cos() * 0.4, (t * 1.3).sin() * 0.8)
            })
            .collect();
        let fast = nearest_points(&from, &to);
        for (p, &j) in from.iter().zip(&fast) {
            let best = to.iter().map(|q| q.distance_squared(*p)).fold(f32::MAX, f32::min);
            assert!((to[j as usize].distance_squared(*p) - best).abs() < 1e-6);
        }
        assert_eq!(nearest_points(&from[..1], &[]), vec![u32::MAX]);
    }
}
