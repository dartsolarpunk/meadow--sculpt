//! Triangle-mesh collision bodies: closest-point queries through a uniform grid.

use glam::Vec3;
use rustc_hash::FxHashMap;

/// A static triangle soup that cloth and strands are pushed out of.
pub struct Collider {
    tris: Vec<[Vec3; 3]>,
    normals: Vec<Vec3>,
    cell: f32,
    grid: FxHashMap<[i32; 3], Vec<u32>>,
}

/// The nearest surface point to a query.
#[derive(Clone, Copy, Debug)]
pub struct Contact {
    pub point: Vec3,
    /// Unit normal pointing out of the body at the contact.
    pub normal: Vec3,
    /// Signed distance: negative inside the body (by the nearest face's side).
    pub distance: f32,
}

impl Collider {
    /// Build from positions and triangles. `cell` is the grid spacing; pass about the
    /// largest query radius or the mean edge length, whichever is bigger.
    pub fn new(positions: &[Vec3], triangles: &[[u32; 3]], cell: f32) -> Self {
        let cell = cell.max(1e-6);
        let mut tris = Vec::with_capacity(triangles.len());
        let mut normals = Vec::with_capacity(triangles.len());
        let mut grid: FxHashMap<[i32; 3], Vec<u32>> = FxHashMap::default();
        for t in triangles {
            let [a, b, c] = t.map(|i| positions[i as usize]);
            let n = (b - a).cross(c - a);
            if n.length_squared() < 1e-24 {
                continue;
            }
            let index = tris.len() as u32;
            tris.push([a, b, c]);
            normals.push(n.normalize());
            let lo = key(a.min(b).min(c), cell);
            let hi = key(a.max(b).max(c), cell);
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        grid.entry([x, y, z]).or_default().push(index);
                    }
                }
            }
        }
        Self { tris, normals, cell, grid }
    }

    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    /// The closest surface point within `radius` of `p`, if any.
    pub fn closest(&self, p: Vec3, radius: f32) -> Option<Contact> {
        let lo = key(p - Vec3::splat(radius), self.cell);
        let hi = key(p + Vec3::splat(radius), self.cell);
        let mut best: Option<(f32, u32, Vec3)> = None;
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    let Some(list) = self.grid.get(&[x, y, z]) else { continue };
                    for &i in list {
                        let [a, b, c] = self.tris[i as usize];
                        let q = closest_on_triangle(p, a, b, c);
                        let d2 = p.distance_squared(q);
                        if d2 <= radius * radius && best.is_none_or(|(bd, _, _)| d2 < bd) {
                            best = Some((d2, i, q));
                        }
                    }
                }
            }
        }
        let (d2, i, q) = best?;
        let face = self.normals[i as usize];
        let d = d2.sqrt();
        let side = (p - q).dot(face);
        let normal = if d > 1e-9 { (p - q) / d * side.signum() } else { face };
        // A point on the inner side is inside the body: the normal still points outward.
        let normal = if side < 0.0 { -normal } else { normal };
        let normal = if normal.dot(face) < 0.0 { face } else { normal };
        Some(Contact { point: q, normal, distance: if side < 0.0 { -d } else { d } })
    }
}

fn key(p: Vec3, cell: f32) -> [i32; 3] {
    let k = (p / cell).floor();
    [k.x as i32, k.y as i32, k.z as i32]
}

/// Closest point on triangle `abc` to `p` (Ericson, Real-Time Collision Detection 5.1.5).
pub fn closest_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = 1.0 / (va + vb + vc);
    a + ab * (vb * denom) + ac * (vc * denom)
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
        let col = Collider::new(&p, &[[0, 2, 1], [0, 3, 2]], 0.5);
        let above = col.closest(Vec3::new(0.1, 0.2, 0.1), 0.5).unwrap();
        assert!((above.distance - 0.2).abs() < 1e-5 && above.normal.y > 0.99);
        let below = col.closest(Vec3::new(0.1, -0.1, 0.1), 0.5).unwrap();
        assert!((below.distance + 0.1).abs() < 1e-5 && below.normal.y > 0.99);
        assert!(col.closest(Vec3::new(0.0, 2.0, 0.0), 0.5).is_none());
    }
}
