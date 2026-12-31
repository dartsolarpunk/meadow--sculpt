//! Contacts that hold: cloth against itself, against other cloth and against bodies.
//!
//! Two kinds of close pair matter between triangle meshes: a vertex near a triangle, and an
//! edge near an edge. This module finds them, keeps the found list while nothing has moved far
//! enough to need a new one, and answers two questions about a pair:
//!
//! - how to push it apart when it is nearer than the cloth is thick ([`gap`]); and
//! - whether its two sides would touch on the way from the last good position to the new one
//!   ([`impact`]), by the conservative advancement of Li, Kaufman and Jiang, "Codimensional
//!   Incremental Potential Contact" (SIGGRAPH 2021), section 5: it never misses a hit.
//!
//! The solver (`cloth`) pushes near pairs apart as part of its solve, then checks every pair's
//! path. Pairs that would touch are stopped (Bridson, Fedkiw and Anderson, "Robust Treatment of
//! Collisions, Contact and Friction for Cloth Animation", SIGGRAPH 2002), and what still can't
//! be separated moves together as one for that step, after the impact zones of Provot
//! ("Collision and self-collision handling in cloth model dedicated to design garments", 1997)
//! with translation only. Cloth that starts out free of crossings therefore stays free of them.

use crate::bvh::{Bounds, Bvh};
use crate::collider::closest_weights;
use glam::Vec3;
use rayon::prelude::*;

/// Four points: a vertex and a triangle's corners, or the ends of two edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pair {
    pub v: [u32; 4],
    pub edges: bool,
}

/// How far apart a pair is: the separation is `sum(weights[i] * point[i])`, along `normal`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Gap {
    pub weights: [f32; 4],
    pub normal: Vec3,
    pub distance: f32,
}

/// Parameters of the closest points of segments `p1 q1` and `p2 q2` (Ericson, Real-Time
/// Collision Detection 5.1.9).
fn closest_on_edges(p1: Vec3, q1: Vec3, p2: Vec3, q2: Vec3) -> (f32, f32) {
    let (d1, d2, r) = (q1 - p1, q2 - p2, p1 - p2);
    let (a, e, f) = (d1.length_squared(), d2.length_squared(), d2.dot(r));
    if a <= 1e-20 && e <= 1e-20 {
        return (0.0, 0.0);
    }
    if a <= 1e-20 {
        return (0.0, (f / e).clamp(0.0, 1.0));
    }
    let c = d1.dot(r);
    if e <= 1e-20 {
        return ((-c / a).clamp(0.0, 1.0), 0.0);
    }
    let b = d1.dot(d2);
    let denom = a * e - b * b;
    // Nearly parallel edges: any point of the overlap will do; start from the first end.
    let s = if denom > 1e-6 * a * e { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
    let t = (b * s + f) / e;
    if t < 0.0 {
        ((-c / a).clamp(0.0, 1.0), 0.0)
    } else if t > 1.0 {
        (((b - c) / a).clamp(0.0, 1.0), 1.0)
    } else {
        (s, t)
    }
}

#[inline]
fn weights(edges: bool, p: &[Vec3; 4]) -> [f32; 4] {
    if edges {
        let (s, t) = closest_on_edges(p[0], p[1], p[2], p[3]);
        [1.0 - s, s, t - 1.0, -t]
    } else {
        let w = closest_weights(p[0], p[1], p[2], p[3]);
        [1.0, -w[0], -w[1], -w[2]]
    }
}

#[inline]
fn mix(w: &[f32; 4], p: &[Vec3; 4]) -> Vec3 {
    p[0] * w[0] + p[1] * w[1] + p[2] * w[2] + p[3] * w[3]
}

/// The distance between the two sides of a pair at `p`.
#[inline]
pub(crate) fn separation(edges: bool, p: &[Vec3; 4]) -> f32 {
    mix(&weights(edges, p), p).length()
}

/// The pair's closest points at `p`. `None` if they coincide.
#[inline]
pub(crate) fn gap(edges: bool, p: &[Vec3; 4]) -> Option<Gap> {
    let weights = weights(edges, p);
    let d = mix(&weights, p);
    let distance = d.length();
    (distance > 1e-9).then(|| Gap { weights, normal: d / distance, distance })
}

/// The most the two sides can close in on each other when their points move by `d`.
#[inline]
fn closing_bound(edges: bool, d: &[Vec3; 4]) -> f32 {
    // What the four share doesn't bring them closer.
    let mean = (d[0] + d[1] + d[2] + d[3]) * 0.25;
    let l = d.map(|v| (v - mean).length());
    if edges { l[0].max(l[1]) + l[2].max(l[3]) } else { l[0] + l[1].max(l[2]).max(l[3]) }
}

/// Nearer than this, positions are too coarse to tell which side a point is on.
const NEAREST: f32 = 1e-6;

/// Whether the pair's sides come nearer than `least` (or a tenth of their distance now, if
/// that is less) while its points go from `p` by `d`. `known` is their distance at `p`, if it is
/// known. RETURNS: the fraction of the way that is
/// still safe, and the closest points there.
pub(crate) fn impact(edges: bool, p: &[Vec3; 4], d: &[Vec3; 4], least: f32, known: Option<f32>) -> Option<(f32, Gap)> {
    let bound = closing_bound(edges, d);
    let start = known.unwrap_or_else(|| separation(edges, p));
    let stop = least.min(0.1 * start).max(NEAREST);
    if bound <= start - stop || bound <= 1e-12 {
        return None;
    }
    let mut t = 0.0f32;
    let mut now = start;
    for _ in 0..96 {
        // Nothing can be nearer than `stop` before this much more of the way.
        let step = 0.9 * (now - stop).max(0.0) / bound;
        let next = t + step;
        if next >= 1.0 {
            return None;
        }
        let at: [Vec3; 4] = std::array::from_fn(|i| p[i] + d[i] * next);
        let there = separation(edges, &at);
        if there <= stop * 1.5 || step < 1e-4 {
            let hit = if there > 1e-7 { at } else { std::array::from_fn(|i| p[i] + d[i] * t) };
            // Touching already and moving apart is fine.
            let mut g = gap(edges, &hit).or_else(|| gap(edges, p))?;
            // This near, rounding can put the two on the wrong side of each other. The side they
            // started on is the one to stay on.
            if let Some(first) = gap(edges, p).filter(|f| f.normal.dot(g.normal) < 0.0) {
                g = first;
            }
            let closing: f32 = (0..4).map(|i| g.weights[i] * d[i].dot(g.normal)).sum();
            if closing >= 0.0 && separation(edges, &std::array::from_fn(|i| p[i] + d[i])) >= start.min(stop) {
                return None;
            }
            return Some((t, g));
        }
        t = next;
        now = there;
    }
    gap(edges, &std::array::from_fn(|i| p[i] + d[i] * t)).map(|g| (t, g))
}

/// Whether segment `a b` goes through triangle `t` (Möller and Trumbore 1997), with an end well
/// on each side of it: lying in its plane, as flat cloth does, is not going through.
pub fn segment_crosses(a: Vec3, b: Vec3, t: [Vec3; 3]) -> bool {
    let d = b - a;
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let n = e1.cross(e2).normalize_or_zero();
    let (da, db) = ((a - t[0]).dot(n), (b - t[0]).dot(n));
    let least = 2e-6 * (1.0 + t[0].abs().max_element());
    if da * db >= 0.0 || da.abs() < least || db.abs() < least {
        return false;
    }
    let h = d.cross(e2);
    let det = e1.dot(h);
    if det.abs() < 1e-14 {
        return false;
    }
    let s = a - t[0];
    let u = s.dot(h) / det;
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let q = s.cross(e1);
    let v = d.dot(q) / det;
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    (0.0..=1.0).contains(&(e2.dot(q) / det))
}

/// A triangle mesh with its edges, each vertex and edge given to one of the triangles that
/// have it, so every pair of features is looked at once (Curtis, Tamstorf and Manocha, "Fast
/// Collision Detection for Deformable Models using Representative-Triangles", I3D 2008).
#[derive(Clone, Default)]
pub(crate) struct Surface {
    pub tris: Vec<[u32; 3]>,
    /// Which corners (bits 0 to 2) and edges (bits 3 to 5, edge `k` from corner `k`) are this
    /// triangle's to look at.
    own: Vec<u8>,
    bvh: Bvh,
    /// Each triangle's neighbours within two rings, `near[start[t]..start[t + 1]]`.
    start: Vec<u32>,
    near: Vec<u32>,
}

impl Surface {
    /// `want_vertex(a)` and `want_edge(a, b)` leave out what needs no looking at.
    pub fn new(
        x: &[Vec3],
        tris: Vec<[u32; 3]>,
        mut want_vertex: impl FnMut(u32) -> bool,
        mut want_edge: impl FnMut(u32, u32) -> bool,
    ) -> Self {
        let mut vertex_taken = vec![false; x.len()];
        let mut edge_taken = rustc_hash::FxHashSet::default();
        let own = tris
            .iter()
            .map(|t| {
                let mut bits = 0u8;
                for k in 0..3 {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    if !std::mem::replace(&mut vertex_taken[a as usize], true) && want_vertex(a) {
                        bits |= 1 << k;
                    }
                    if edge_taken.insert((a.min(b), a.max(b))) && want_edge(a, b) {
                        bits |= 8 << k;
                    }
                }
                bits
            })
            .collect();
        let boxes: Vec<Bounds> = tris.iter().map(|t| Bounds::of(&t.map(|i| x[i as usize]))).collect();
        Self { own, bvh: Bvh::new(&boxes), tris, start: Vec::new(), near: Vec::new() }
    }

    /// Note which triangles are near each other along the surface, for `Surface::flat`.
    pub fn with_neighbours(mut self, points: usize) -> Self {
        let mut at: Vec<Vec<u32>> = vec![Vec::new(); points];
        for (i, t) in self.tris.iter().enumerate() {
            for &v in t {
                at[v as usize].push(i as u32);
            }
        }
        let rings: Vec<Vec<u32>> = self
            .tris
            .par_iter()
            .with_min_len(512)
            .map(|t| {
                let mut out: Vec<u32> = Vec::with_capacity(48);
                for &v in t {
                    for &n in &at[v as usize] {
                        for &w in &self.tris[n as usize] {
                            out.extend(&at[w as usize]);
                        }
                    }
                }
                out.sort_unstable();
                out.dedup();
                out
            })
            .collect();
        self.start = Vec::with_capacity(rings.len() + 1);
        self.start.push(0);
        for r in rings {
            self.near.extend(r);
            self.start.push(self.near.len() as u32);
        }
        self
    }

    /// Whether triangles `a` and `b` are neighbours on a part of the surface that is hardly
    /// bent: they can't meet without the cloth folding between them first, and the pairs are
    /// looked for again before it can have.
    #[inline]
    pub fn flat(&self, calm: &Calm, a: u32, b: u32) -> bool {
        calm.flat[a as usize]
            && calm.flat[b as usize]
            && calm.normals[a as usize].dot(calm.normals[b as usize]) > 0.35
            && !self.start.is_empty()
            && self.near[self.start[a as usize] as usize..self.start[a as usize + 1] as usize].contains(&b)
    }

    /// Where the surface is hardly bent now, with its points at `x`, and stays that way while each
    /// goes no further than its `reach`: a triangle whose corners can go more than a third of its
    /// own height can fold over within that, so it isn't calm.
    pub fn calm(&self, x: &[Vec3], reach: &[f32]) -> Calm {
        let normals: Vec<Vec3> = self
            .tris
            .par_iter()
            .with_min_len(2048)
            .map(|t| {
                let [a, b, c] = t.map(|i| x[i as usize]);
                (b - a).cross(c - a).normalize_or_zero()
            })
            .collect();
        let mut at = vec![Vec3::ZERO; x.len()];
        for (t, n) in self.tris.iter().zip(&normals) {
            for &v in t {
                at[v as usize] += *n;
            }
        }
        let mut bent = vec![false; x.len()];
        for (t, n) in self.tris.iter().zip(&normals) {
            for &v in t {
                let m = at[v as usize];
                let d = m.dot(*n);
                bent[v as usize] |= d <= 0.0 || d * d < 0.6 * m.length_squared();
            }
        }
        let still = |t: &[u32; 3]| {
            let [a, b, c] = t.map(|i| x[i as usize]);
            let long = (b - a).length().max((c - b).length()).max((a - c).length());
            let height = (b - a).cross(c - a).length() / long.max(1e-12);
            t.iter().all(|&v| reach[v as usize] <= 0.35 * height)
        };
        let flat = self.tris.iter().map(|t| t.iter().all(|&v| !bent[v as usize]) && still(t)).collect();
        Calm { normals, flat }
    }

    /// Fit the tree to boxes that hold each triangle wherever its corners go within `reach` of
    /// `x`. RETURNS: the boxes.
    pub fn fit(&mut self, x: &[Vec3], reach: &[f32]) -> Vec<Bounds> {
        let boxes: Vec<Bounds> = self
            .tris
            .par_iter()
            .with_min_len(1024)
            .map(|t| {
                t.iter().fold(Bounds::EMPTY, |b, &i| {
                    let (p, r) = (x[i as usize], reach[i as usize]);
                    b.join(Bounds { lo: p - r, hi: p + r })
                })
            })
            .collect();
        self.bvh.refit(&boxes);
        boxes
    }
}

/// Where a surface is hardly bent ([`Surface::calm`]).
pub(crate) struct Calm {
    normals: Vec<Vec3>,
    /// Per triangle: all the triangles around its corners face nearly the same way.
    flat: Vec<bool>,
}

/// One side of a search: where each vertex can be, and what to add to its number so cloth and
/// body points can share a list.
pub(crate) struct Side<'a> {
    pub surface: &'a Surface,
    pub boxes: &'a [Bounds],
    pub x: &'a [Vec3],
    pub reach: &'a [f32],
    pub offset: u32,
}

impl Side<'_> {
    #[inline]
    fn point(&self, i: u32) -> Bounds {
        let (p, r) = (self.x[i as usize], self.reach[i as usize]);
        Bounds { lo: p - r, hi: p + r }
    }

    #[inline]
    fn edge(&self, t: &[u32; 3], k: usize) -> ([u32; 2], Bounds) {
        let e = [t[k], t[(k + 1) % 3]];
        (e, self.point(e[0]).join(self.point(e[1])))
    }
}

/// Every vertex–triangle and edge–edge pair of a cloth surface with itself that may come within
/// `near`. `keep(a, b)` says whether triangles `a` and `b` should meet at all.
pub(crate) fn self_pairs(s: &Side, near: f32, keep: impl Fn(u32, u32) -> bool + Sync) -> Vec<Pair> {
    let n = s.surface.tris.len();
    let chunks: Vec<Vec<Pair>> = (0..n.div_ceil(256))
        .into_par_iter()
        .map(|c| {
            let mut out = Vec::new();
            for i in (c * 256)..((c + 1) * 256).min(n) {
                let area = s.boxes[i].grown(near);
                s.surface.bvh.query(&area, |j| {
                    if j as usize > i && s.boxes[j as usize].touches(&area) && keep(i as u32, j) {
                        pair_up(s, i as u32, s, j, near, true, &mut out);
                    }
                });
            }
            out
        })
        .collect();
    chunks.concat()
}

/// Every pair of cloth `a` and body `b` that may come within `near`, but for cloth vertices
/// against body triangles, which the solver looks up directly.
pub(crate) fn body_pairs(a: &Side, b: &Side, near: f32) -> Vec<Pair> {
    if !a.surface.bvh.bounds().grown(near).touches(&b.surface.bvh.bounds()) {
        return Vec::new();
    }
    let n = a.surface.tris.len();
    let chunks: Vec<Vec<Pair>> = (0..n.div_ceil(256))
        .into_par_iter()
        .map(|c| {
            let mut out = Vec::new();
            for i in (c * 256)..((c + 1) * 256).min(n) {
                let area = a.boxes[i].grown(near);
                b.surface.bvh.query(&area, |j| {
                    if b.boxes[j as usize].touches(&area) {
                        pair_up(a, i as u32, b, j, near, false, &mut out);
                    }
                });
            }
            out
        })
        .collect();
    chunks.concat()
}

/// The pairs between triangle `i` of `a` and `j` of `b` that are theirs to look at.
fn pair_up(a: &Side, i: u32, b: &Side, j: u32, near: f32, same: bool, out: &mut Vec<Pair>) {
    let (ta, tb) = (&a.surface.tris[i as usize], &b.surface.tris[j as usize]);
    let (oa, ob) = (a.surface.own[i as usize], b.surface.own[j as usize]);
    let shares = |v: u32, t: &[u32; 3]| same && t.contains(&v);
    let up = |t: &[u32; 3], o: u32| t.map(|i| i + o);
    let (box_a, box_b) = (a.boxes[i as usize].grown(near), b.boxes[j as usize].grown(near));
    for k in 0..3 {
        if same && oa & (1 << k) != 0 && !shares(ta[k], tb) && a.point(ta[k]).touches(&box_b) {
            let [x, y, z] = up(tb, b.offset);
            out.push(Pair { v: [ta[k] + a.offset, x, y, z], edges: false });
        }
        if ob & (1 << k) != 0 && !shares(tb[k], ta) && b.point(tb[k]).touches(&box_a) {
            let [x, y, z] = up(ta, a.offset);
            out.push(Pair { v: [tb[k] + b.offset, x, y, z], edges: false });
        }
    }
    for k in 0..3 {
        if oa & (8 << k) == 0 {
            continue;
        }
        let (e, area) = a.edge(ta, k);
        let area = area.grown(near);
        if !area.touches(&box_b) {
            continue;
        }
        for l in 0..3 {
            if ob & (8 << l) == 0 {
                continue;
            }
            let (f, other) = b.edge(tb, l);
            if same && (e[0] == f[0] || e[0] == f[1] || e[1] == f[0] || e[1] == f[1]) || !other.touches(&area) {
                continue;
            }
            out.push(Pair { v: [e[0] + a.offset, e[1] + a.offset, f[0] + b.offset, f[1] + b.offset], edges: true });
        }
    }
}

/// Where a surface goes through itself: each edge with a triangle it crosses, by the edge's
/// ends and the triangle. For finding cloth that starts out tangled, and for tests.
pub fn self_crossings(x: &[Vec3], tris: &[[u32; 3]]) -> Vec<([u32; 2], u32)> {
    let mut surface = Surface::new(x, tris.to_vec(), |_| true, |_, _| true);
    let boxes = surface.fit(x, &vec![0.0; x.len()]);
    crossings(x, &surface, &boxes, x, &surface, &boxes, true)
}

/// Where the edges of `a` go through the triangles of `b`.
pub fn mesh_crossings(xa: &[Vec3], a: &[[u32; 3]], xb: &[Vec3], b: &[[u32; 3]]) -> Vec<([u32; 2], u32)> {
    let mut sa = Surface::new(xa, a.to_vec(), |_| true, |_, _| true);
    let mut sb = Surface::new(xb, b.to_vec(), |_| true, |_, _| true);
    let (ba, bb) = (sa.fit(xa, &vec![0.0; xa.len()]), sb.fit(xb, &vec![0.0; xb.len()]));
    crossings(xa, &sa, &ba, xb, &sb, &bb, false)
}

fn crossings(
    xa: &[Vec3],
    a: &Surface,
    boxes_a: &[Bounds],
    xb: &[Vec3],
    b: &Surface,
    boxes_b: &[Bounds],
    same: bool,
) -> Vec<([u32; 2], u32)> {
    let found: Vec<Vec<([u32; 2], u32)>> = (0..a.tris.len())
        .into_par_iter()
        .with_min_len(256)
        .map(|i| {
            let mut out = Vec::new();
            if a.own[i] >> 3 == 0 {
                return out;
            }
            b.bvh.query(&boxes_a[i], |j| {
                if !boxes_b[j as usize].touches(&boxes_a[i]) {
                    return;
                }
                let t = b.tris[j as usize];
                let corners = t.map(|v| xb[v as usize]);
                for k in 0..3 {
                    let e = [a.tris[i][k], a.tris[i][(k + 1) % 3]];
                    if a.own[i] & (8 << k) == 0 || same && (t.contains(&e[0]) || t.contains(&e[1])) {
                        continue;
                    }
                    if segment_crosses(xa[e[0] as usize], xa[e[1] as usize], corners) {
                        out.push((e, j));
                    }
                }
            });
            out
        })
        .collect();
    found.concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_hardly_off_a_triangle_cannot_slip_to_its_other_side() {
        let t = [Vec3::new(0.3, 0.2, 0.1), Vec3::new(0.32, 0.2, 0.1), Vec3::new(0.3, 0.2, 0.12)];
        let at = Vec3::new(0.306, 0.2, 0.107);
        for height in [2e-6f32, 5e-6, 2e-5, 1e-3] {
            for side in [1.0, -1.0] {
                let p = [at + Vec3::Y * height * side, t[0], t[1], t[2]];
                // All go along together, and the point ends a little on the other side.
                let along = Vec3::new(0.008, 0.003, -0.002);
                let d = [along - Vec3::Y * (height + 3e-5) * side, along, along, along];
                let (_, g) = impact(false, &p, &d, 1e-4, None).unwrap_or_else(|| panic!("missed at {height}"));
                assert!(g.normal.y * side > 0.9, "pushed back to the side it came from: {}", g.normal);
            }
        }
    }

    #[test]
    fn neighbours_are_only_left_out_while_they_cannot_fold_over() {
        let (x, t) = crate::cloth::grid(6, 6, 0.6, 0.6, Vec3::ZERO);
        let s = Surface::new(&x, t, |_| true, |_, _| true);
        let out = |reach: f32| s.calm(&x, &vec![reach; x.len()]).flat.iter().filter(|f| **f).count();
        assert!(out(0.01) > 0, "a flat, slow cloth has little to look at");
        assert_eq!(out(0.1), 0, "one that goes further than its triangles are high can fold");
    }

    #[test]
    fn closest_points_of_edges_and_of_a_vertex_and_a_triangle() {
        let g = gap(true, &[Vec3::NEG_X, Vec3::X, Vec3::new(0.0, 0.3, -1.0), Vec3::new(0.0, 0.3, 1.0)]).unwrap();
        assert!((g.distance - 0.3).abs() < 1e-6 && g.normal.y < -0.999);
        assert!(g.weights.iter().sum::<f32>().abs() < 1e-6);
        let g = gap(false, &[Vec3::new(0.2, 0.5, 0.2), Vec3::ZERO, Vec3::X, Vec3::Z]).unwrap();
        assert!((g.distance - 0.5).abs() < 1e-6 && g.normal.y > 0.999);
        // Side by side.
        let d = separation(true, &[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0)]);
        assert!((d - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_path_through_a_triangle_or_an_edge_is_a_hit_and_a_near_miss_is_not() {
        let t = [Vec3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Z];
        let from = |p: Vec3| [p, t[0], t[1], t[2]];
        let to = |d: Vec3| [d, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO];
        let (at, g) = impact(false, &from(Vec3::new(0.2, 1.0, 0.2)), &to(Vec3::new(0.0, -50.0, 0.0)), 1e-3, None)
            .expect("goes through");
        assert!(at < 0.0201 && at > 0.015, "stops just before, {at}");
        assert!(g.normal.y > 0.99);
        assert!(impact(false, &from(Vec3::new(-0.2, 1.0, 0.2)), &to(Vec3::new(0.0, -2.0, 0.0)), 1e-3, None).is_none());
        assert!(impact(false, &from(Vec3::new(0.2, 0.001, 0.2)), &to(Vec3::Y), 1e-3, None).is_none(), "moving away");
        // All four moving together never touch.
        let d = Vec3::new(3.0, -9.0, 1.0);
        assert!(impact(false, &from(Vec3::new(0.2, 0.01, 0.2)), &[d; 4], 1e-3, None).is_none());
        let e = [Vec3::NEG_X, Vec3::X, Vec3::new(0.0, 0.5, -1.0), Vec3::new(0.0, 0.5, 1.0)];
        let d = [Vec3::ZERO, Vec3::ZERO, Vec3::new(0.0, -1.0, 0.0), Vec3::new(0.0, -1.0, 0.0)];
        assert!(impact(true, &e, &d, 1e-3, None).is_some_and(|(t, _)| t > 0.45 && t < 0.5));
    }

    #[test]
    fn crossings_are_found_between_and_within_meshes() {
        let x = [
            Vec3::new(-1.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, -1.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, -1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(3.0, 1.0, 0.0),
        ];
        assert_eq!(self_crossings(&x, &[[0, 1, 2], [3, 4, 5]]).len(), 2);
        assert_eq!(mesh_crossings(&x[3..], &[[0, 1, 2]], &x[..3], &[[0, 1, 2]]).len(), 1);
        let mut apart = x;
        apart[3].y = 0.5;
        assert!(self_crossings(&apart, &[[0, 1, 2], [3, 4, 5]]).is_empty());
    }
}
