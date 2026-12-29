//! Exact closest-point queries on a triangle surface: the "projection" of
//! Tessera Projection. Every new vertex of a Projection Remesh is moved onto
//! the closest point of the original surface, so the result cannot drift
//! from the source shape.
//!
//! Ported from Tessera Projection by its author; licensed for Meadow
//! Sculpt under LICENSE-MEADOW. The add-on used Blender's BVH tree for
//! this query; Blender's code was not used: this is a plain median-split
//! bounding volume hierarchy written for Meadow Sculpt (Ericson, *Real-Time
//! Collision Detection*, 2005, §5.1.5 for the point-triangle distance, which
//! `oxy_vdb::mesh_to_volume::closest_point_and_barycentric` implements).

use glam::Vec3;
use oxy_mesh::Aabb;
use oxy_vdb::mesh_to_volume::closest_point_and_barycentric;

/// Triangles per leaf.
const LEAF: usize = 6;

struct Node {
    bounds: Aabb,
    /// Inner node: index of the first child (the second follows it).
    /// Leaf: first entry of `order`.
    first: u32,
    /// 0 for an inner node, otherwise the number of triangles in the leaf.
    count: u32,
}

/// A closest point on the surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub point: Vec3,
    /// Index of the triangle the point lies on.
    pub triangle: u32,
    /// Barycentric weights of `point` on that triangle's corners.
    pub bary: Vec3,
    pub distance_sq: f32,
}

/// Bounding volume hierarchy over the triangles of a surface.
pub struct SurfaceBvh {
    positions: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    nodes: Vec<Node>,
    order: Vec<u32>,
}

impl SurfaceBvh {
    /// Build over `triangles` (indices into `positions`). Degenerate
    /// triangles are kept: their closest point is still well defined.
    pub fn new(positions: &[Vec3], triangles: &[[u32; 3]]) -> Self {
        let centres: Vec<Vec3> = triangles
            .iter()
            .map(|t| (positions[t[0] as usize] + positions[t[1] as usize] + positions[t[2] as usize]) / 3.0)
            .collect();
        let mut order: Vec<u32> = (0..triangles.len() as u32).collect();
        let mut nodes = Vec::with_capacity(2 * triangles.len() / LEAF + 2);
        if !triangles.is_empty() {
            nodes.push(Node { bounds: Aabb::EMPTY, first: 0, count: 0 });
            build(&mut nodes, 0, &mut order, 0, positions, triangles, &centres);
        }
        SurfaceBvh { positions: positions.to_vec(), triangles: triangles.to_vec(), nodes, order }
    }

    pub fn positions(&self) -> &[Vec3] {
        &self.positions
    }

    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The closest point of the surface to `p`, if any lies within
    /// `sqrt(max_distance_sq)`.
    pub fn closest_within(&self, p: Vec3, max_distance_sq: f32) -> Option<Hit> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut best: Option<Hit> = None;
        let mut best_d = max_distance_sq;
        let mut stack = [0u32; 64];
        let mut top = 1usize;
        while top > 0 {
            top -= 1;
            let node = &self.nodes[stack[top] as usize];
            if node.bounds.distance_sq(p) > best_d {
                continue;
            }
            if node.count > 0 {
                let start = node.first as usize;
                for &t in &self.order[start..start + node.count as usize] {
                    let [a, b, c] = self.triangles[t as usize].map(|i| self.positions[i as usize]);
                    let (q, bary) = closest_point_and_barycentric(p, a, b, c);
                    let d = q.distance_squared(p);
                    if d <= best_d {
                        best_d = d;
                        best = Some(Hit { point: q, triangle: t, bary, distance_sq: d });
                    }
                }
            } else {
                let l = node.first;
                let r = l + 1;
                let dl = self.nodes[l as usize].bounds.distance_sq(p);
                let dr = self.nodes[r as usize].bounds.distance_sq(p);
                // Push the farther child first so the nearer one is visited next.
                let (near, far) = if dl <= dr { (l, r) } else { (r, l) };
                if top + 2 <= stack.len() {
                    stack[top] = far;
                    stack[top + 1] = near;
                    top += 2;
                }
            }
        }
        best
    }

    /// The closest point of the surface to `p`.
    pub fn closest(&self, p: Vec3) -> Option<Hit> {
        self.closest_within(p, f32::INFINITY)
    }

    /// Value of a per-vertex field at a hit, interpolated barycentrically.
    pub fn sample(&self, hit: &Hit, field: &[f32]) -> f32 {
        let [a, b, c] = self.triangles[hit.triangle as usize];
        field[a as usize] * hit.bary.x + field[b as usize] * hit.bary.y + field[c as usize] * hit.bary.z
    }
}

fn build(
    nodes: &mut Vec<Node>,
    index: usize,
    order: &mut [u32],
    start: usize,
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    centres: &[Vec3],
) {
    let mut bounds = Aabb::EMPTY;
    let mut centre_bounds = Aabb::EMPTY;
    for &t in order.iter() {
        for v in triangles[t as usize] {
            bounds.grow(positions[v as usize]);
        }
        centre_bounds.grow(centres[t as usize]);
    }
    nodes[index].bounds = bounds;
    if order.len() <= LEAF {
        nodes[index].first = start as u32;
        nodes[index].count = order.len() as u32;
        return;
    }
    let axis = centre_bounds.extent().max_position();
    let mid = order.len() / 2;
    order.select_nth_unstable_by(mid, |&a, &b| centres[a as usize][axis].total_cmp(&centres[b as usize][axis]));
    let left = nodes.len();
    nodes.push(Node { bounds: Aabb::EMPTY, first: 0, count: 0 });
    nodes.push(Node { bounds: Aabb::EMPTY, first: 0, count: 0 });
    nodes[index].first = left as u32;
    nodes[index].count = 0;
    let (lo, hi) = order.split_at_mut(mid);
    build(nodes, left, lo, start, positions, triangles, centres);
    build(nodes, left + 1, hi, start + mid, positions, triangles, centres);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closest_point_matches_brute_force() {
        let m = oxy_mesh::primitives::icosphere(3, 1.0);
        let bvh = SurfaceBvh::new(&m.positions, &m.triangles);
        let mut seed = 12345u32;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed as f32 / u32::MAX as f32) * 4.0 - 2.0
        };
        for _ in 0..200 {
            let p = Vec3::new(rnd(), rnd(), rnd());
            let hit = bvh.closest(p).unwrap();
            let brute = m
                .triangles
                .iter()
                .map(|t| {
                    let [a, b, c] = t.map(|i| m.positions[i as usize]);
                    closest_point_and_barycentric(p, a, b, c).0.distance_squared(p)
                })
                .fold(f32::INFINITY, f32::min);
            assert!((hit.distance_sq - brute).abs() < 1e-5, "{} vs {brute}", hit.distance_sq);
        }
    }

    #[test]
    fn reach_limits_the_search() {
        let m = oxy_mesh::primitives::icosphere(2, 1.0);
        let bvh = SurfaceBvh::new(&m.positions, &m.triangles);
        assert!(bvh.closest_within(Vec3::new(5.0, 0.0, 0.0), 1.0).is_none());
        assert!(bvh.closest_within(Vec3::new(1.5, 0.0, 0.0), 1.0).is_some());
    }
}
