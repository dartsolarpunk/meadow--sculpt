//! Triangle-mesh collision bodies: closest-point queries through a bounding-volume hierarchy.
//!
//! A body keeps its vertices and triangles, so it can move ([`Collider::set_positions`]) with
//! whatever it stands for: a piece being dragged, a posed character.

use crate::bvh::{Bounds, Bvh};
use glam::Vec3;

/// A body cloth and strands are kept out of.
#[derive(Clone)]
pub struct Collider {
    pub(crate) positions: Vec<Vec3>,
    pub(crate) tris: Vec<[u32; 3]>,
    normals: Vec<Vec3>,
    bvh: Bvh,
}

/// The nearest surface point to a query.
#[derive(Clone, Copy, Debug)]
pub struct Contact {
    pub point: Vec3,
    /// Unit normal pointing out of the body at the contact.
    pub normal: Vec3,
    /// Signed distance: negative inside the body (by the side of the faces that meet there).
    pub distance: f32,
    /// The triangle (its place in the body's list) and the weights of its corners.
    pub tri: u32,
    pub weights: [f32; 3],
}

impl Collider {
    /// Build from positions and triangles; triangles without area are left out.
    pub fn new(positions: &[Vec3], triangles: &[[u32; 3]]) -> Self {
        let mut tris = Vec::with_capacity(triangles.len());
        let mut normals = Vec::with_capacity(triangles.len());
        let mut boxes = Vec::with_capacity(triangles.len());
        for t in triangles {
            let p = t.map(|i| positions[i as usize]);
            let n = (p[1] - p[0]).cross(p[2] - p[0]);
            if n.length_squared() < 1e-24 {
                continue;
            }
            tris.push(*t);
            normals.push(n.normalize());
            boxes.push(Bounds::of(&p));
        }
        let bvh = Bvh::new(&boxes);
        Self { positions: positions.to_vec(), tris, normals, bvh }
    }

    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    pub fn positions(&self) -> &[Vec3] {
        &self.positions
    }

    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.tris
    }

    pub(crate) fn corners(&self, tri: u32) -> [Vec3; 3] {
        self.tris[tri as usize].map(|i| self.positions[i as usize])
    }

    /// A vertex of triangle `tri` weighted by `w`.
    pub(crate) fn at(&self, tri: u32, w: [f32; 3]) -> Vec3 {
        let [a, b, c] = self.corners(tri);
        a * w[0] + b * w[1] + c * w[2]
    }

    /// Move the body's vertices.
    ///
    /// PRECONDITION: `positions` has as many points as the body; otherwise nothing changes.
    pub fn set_positions(&mut self, positions: &[Vec3]) {
        if positions.len() != self.positions.len() {
            return;
        }
        self.positions.copy_from_slice(positions);
        let mut boxes = Vec::with_capacity(self.tris.len());
        for (t, n) in self.tris.iter().zip(&mut self.normals) {
            let p = t.map(|i| self.positions[i as usize]);
            *n = (p[1] - p[0]).cross(p[2] - p[0]).try_normalize().unwrap_or(*n);
            boxes.push(Bounds::of(&p));
        }
        self.bvh.refit(&boxes);
    }

    pub fn bounds(&self) -> Bounds {
        self.bvh.bounds()
    }

    /// Every triangle whose box may touch `b`.
    pub(crate) fn triangles_near(&self, b: &Bounds, mut f: impl FnMut(u32)) {
        self.bvh.query(b, |i| {
            if Bounds::of(&self.corners(i)).touches(b) {
                f(i);
            }
        });
    }

    /// The closest surface point within `radius` of `p`, if any.
    pub fn closest(&self, p: Vec3, radius: f32) -> Option<Contact> {
        let (tri, d2) = self.bvh.nearest(p, radius, |i| {
            let [a, b, c] = self.corners(i);
            p.distance_squared(closest_on_triangle(p, a, b, c))
        })?;
        let [a, b, c] = self.corners(tri);
        let weights = closest_weights(p, a, b, c);
        let point = a * weights[0] + b * weights[1] + c * weights[2];
        let mut face = self.normals[tri as usize];
        if weights.contains(&0.0) {
            // On an edge or a corner one face alone can give the wrong side: ask all the faces
            // that meet there, each weighted by its angle (Baerentzen and Aanaes, "Signed
            // Distance Computation Using the Angle Weighted Pseudonormal", TVCG 2005).
            let eps = 1e-5 * (a.distance(b) + b.distance(c) + c.distance(a)) + 1e-7;
            let mut sum = Vec3::ZERO;
            self.bvh.query(&Bounds { lo: point, hi: point }.grown(eps), |i| {
                let q = self.corners(i);
                let w = closest_weights(point, q[0], q[1], q[2]);
                let at = q[0] * w[0] + q[1] * w[1] + q[2] * w[2];
                if at.distance_squared(point) > eps * eps {
                    return;
                }
                let corner = (0..3).find(|&k| w[k] > 1.0 - 1e-4);
                let angle = corner
                    .map_or(std::f32::consts::PI, |k| (q[(k + 1) % 3] - q[k]).angle_between(q[(k + 2) % 3] - q[k]));
                if angle.is_finite() {
                    sum += self.normals[i as usize] * angle;
                }
            });
            face = sum.try_normalize().unwrap_or(face);
        }
        let d = d2.sqrt();
        let inside = (p - point).dot(face) < 0.0;
        let normal = if d > 1e-6 { (p - point) / d * if inside { -1.0 } else { 1.0 } } else { face };
        Some(Contact { point, normal, distance: if inside { -d } else { d }, tri, weights })
    }
}

/// Closest point on triangle `abc` to `p`.
pub fn closest_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let w = closest_weights(p, a, b, c);
    a * w[0] + b * w[1] + c * w[2]
}

/// Weights of the corners of `abc` at the point closest to `p` (Ericson, Real-Time Collision Detection 5.1.5).
pub fn closest_weights(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> [f32; 3] {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return [0.0, 1.0, 0.0];
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return [1.0 - v, v, 0.0];
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return [0.0, 0.0, 1.0];
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return [1.0 - w, 0.0, w];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return [0.0, 1.0 - w, w];
    }
    let denom = 1.0 / (va + vb + vc);
    let (v, w) = (vb * denom, vc * denom);
    [1.0 - v - w, v, w]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closest_point_regions() {
        let (a, b, c) = (Vec3::ZERO, Vec3::X, Vec3::Y);
        assert!(closest_on_triangle(Vec3::new(0.2, 0.2, 1.0), a, b, c).distance(Vec3::new(0.2, 0.2, 0.0)) < 1e-6);
        assert_eq!(closest_on_triangle(Vec3::new(-1.0, -1.0, 0.0), a, b, c), a);
        assert_eq!(closest_on_triangle(Vec3::new(0.5, -1.0, 0.0), a, b, c), Vec3::new(0.5, 0.0, 0.0));
    }

    #[test]
    fn signed_distance_on_a_quad() {
        let p = [
            Vec3::new(-1.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, 1.0),
            Vec3::new(-1.0, 0.0, 1.0),
        ];
        // Wound so the normal points up (+y).
        let col = Collider::new(&p, &[[0, 2, 1], [0, 3, 2]]);
        let above = col.closest(Vec3::new(0.1, 0.2, 0.1), 0.5).unwrap();
        assert!((above.distance - 0.2).abs() < 1e-5 && above.normal.y > 0.99);
        let below = col.closest(Vec3::new(0.1, -0.1, 0.1), 0.5).unwrap();
        assert!((below.distance + 0.1).abs() < 1e-5 && below.normal.y > 0.99);
        assert!(col.closest(Vec3::new(0.0, 2.0, 0.0), 0.5).is_none());
    }
}
