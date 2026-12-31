//! A bounding-volume hierarchy over triangles (or any boxes): built once from the rest shape,
//! then refitted as the shape moves, which keeps connected triangles together however the
//! cloth folds. Used for contacts between cloth and bodies and of cloth with itself.

use glam::Vec3;

/// An axis-aligned box.
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub lo: Vec3,
    pub hi: Vec3,
}

impl Bounds {
    pub const EMPTY: Bounds = Bounds { lo: Vec3::splat(f32::MAX), hi: Vec3::splat(f32::MIN) };

    pub fn of(points: &[Vec3]) -> Self {
        points.iter().fold(Self::EMPTY, |b, p| Bounds { lo: b.lo.min(*p), hi: b.hi.max(*p) })
    }

    pub fn join(self, o: Bounds) -> Self {
        Bounds { lo: self.lo.min(o.lo), hi: self.hi.max(o.hi) }
    }

    pub fn grown(self, by: f32) -> Self {
        Bounds { lo: self.lo - by, hi: self.hi + by }
    }

    #[inline]
    pub fn touches(&self, o: &Bounds) -> bool {
        self.lo.cmple(o.hi).all() && o.lo.cmple(self.hi).all()
    }

    /// Squared distance from `p` to the box (0 inside).
    #[inline]
    fn distance_squared(&self, p: Vec3) -> f32 {
        (p.clamp(self.lo, self.hi) - p).length_squared()
    }
}

/// Primitives per leaf.
const LEAF: usize = 4;

#[derive(Clone, Copy, Debug)]
struct Node {
    bounds: Bounds,
    /// Leaf: the first entry in `order`. Inner node: the right child (the left one is next).
    at: u32,
    /// Leaf: how many entries; 0 for an inner node.
    count: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Bvh {
    nodes: Vec<Node>,
    order: Vec<u32>,
}

impl Bvh {
    /// Build over one box per primitive, splitting at the median of the widest axis.
    pub fn new(boxes: &[Bounds]) -> Self {
        let mut order: Vec<u32> = (0..boxes.len() as u32).collect();
        let centers: Vec<Vec3> = boxes.iter().map(|b| b.lo + b.hi).collect();
        let mut nodes = Vec::with_capacity(boxes.len() / LEAF * 2 + 1);
        if !order.is_empty() {
            let n = order.len();
            split(&mut nodes, &mut order, 0, n, &centers);
        }
        let mut bvh = Self { nodes, order };
        bvh.refit(boxes);
        bvh
    }

    /// Follow the primitives' new boxes, keeping the tree.
    pub fn refit(&mut self, boxes: &[Bounds]) {
        for i in (0..self.nodes.len()).rev() {
            let n = self.nodes[i];
            self.nodes[i].bounds = if n.count > 0 {
                self.order[n.at as usize..(n.at + n.count) as usize]
                    .iter()
                    .fold(Bounds::EMPTY, |b, &p| b.join(boxes[p as usize]))
            } else {
                self.nodes[i + 1].bounds.join(self.nodes[n.at as usize].bounds)
            };
        }
    }

    pub fn bounds(&self) -> Bounds {
        self.nodes.first().map_or(Bounds::EMPTY, |n| n.bounds)
    }

    /// Call `f` with every primitive whose leaf touches `b` (test its own box in `f`).
    #[inline]
    pub fn query(&self, b: &Bounds, mut f: impl FnMut(u32)) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = [0u32; 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let i = stack[top] as usize;
            let n = &self.nodes[i];
            if !n.bounds.touches(b) {
                continue;
            }
            if n.count > 0 {
                for &p in &self.order[n.at as usize..(n.at + n.count) as usize] {
                    f(p);
                }
            } else {
                stack[top] = n.at;
                stack[top + 1] = i as u32 + 1;
                top += 2;
            }
        }
    }

    /// The primitive nearest to `p` within `radius`, by `distance_squared(primitive)`.
    pub fn nearest(&self, p: Vec3, radius: f32, mut distance_squared: impl FnMut(u32) -> f32) -> Option<(u32, f32)> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut best = radius * radius;
        let mut found = None;
        let mut stack = [(0u32, 0.0f32); 64];
        stack[0] = (0, self.nodes[0].bounds.distance_squared(p));
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let (i, d) = stack[top];
            if d > best {
                continue;
            }
            let n = &self.nodes[i as usize];
            if n.count > 0 {
                for &q in &self.order[n.at as usize..(n.at + n.count) as usize] {
                    let d = distance_squared(q);
                    // Ties go to the lower index, so the answer doesn't depend on the tree.
                    if d < best || (d == best && found.is_none_or(|f| q < f)) {
                        best = d;
                        found = Some(q);
                    }
                }
            } else {
                let (l, r) = (i + 1, n.at);
                let dl = self.nodes[l as usize].bounds.distance_squared(p);
                let dr = self.nodes[r as usize].bounds.distance_squared(p);
                let (near, far) = if dl <= dr { ((l, dl), (r, dr)) } else { ((r, dr), (l, dl)) };
                stack[top] = far;
                stack[top + 1] = near;
                top += 2;
            }
        }
        found.map(|q| (q, best))
    }
}

fn split(nodes: &mut Vec<Node>, order: &mut [u32], start: usize, end: usize, centers: &[Vec3]) {
    let here = nodes.len();
    nodes.push(Node { bounds: Bounds::EMPTY, at: start as u32, count: (end - start) as u32 });
    if end - start <= LEAF {
        return;
    }
    let b = order[start..end].iter().fold(Bounds::EMPTY, |b, &p| {
        let c = centers[p as usize];
        b.join(Bounds { lo: c, hi: c })
    });
    let e = b.hi - b.lo;
    let axis = if e.x >= e.y && e.x >= e.z {
        0
    } else if e.y >= e.z {
        1
    } else {
        2
    };
    let mid = (end - start) / 2;
    order[start..end].select_nth_unstable_by(mid, |&p, &q| {
        centers[p as usize][axis].total_cmp(&centers[q as usize][axis]).then(p.cmp(&q))
    });
    split(nodes, order, start, start + mid, centers);
    let right = nodes.len() as u32;
    split(nodes, order, start + mid, end, centers);
    nodes[here].at = right;
    nodes[here].count = 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_and_nearest_match_brute_force_before_and_after_a_refit() {
        let point = |i: u32, k: f32| {
            let f = i as f32;
            Vec3::new((f * 12.9898 + k).sin(), (f * 78.233 + k).sin(), (f * 37.719 + k).sin())
        };
        let boxes = |k: f32| -> Vec<Bounds> {
            (0..500).map(|i| Bounds { lo: point(i, k), hi: point(i, k) }.grown(0.03)).collect()
        };
        let mut bvh = Bvh::new(&boxes(0.0));
        for k in [0.0, 0.7] {
            let b = boxes(k);
            bvh.refit(&b);
            for q in 0..40 {
                let p = point(q + 1000, 0.3);
                let area = Bounds { lo: p, hi: p }.grown(0.25);
                let mut got = Vec::new();
                bvh.query(&area, |i| {
                    if b[i as usize].touches(&area) {
                        got.push(i);
                    }
                });
                got.sort_unstable();
                let want: Vec<u32> = (0..500).filter(|&i| b[i as usize].touches(&area)).collect();
                assert_eq!(got, want);
                let near = bvh.nearest(p, 10.0, |i| b[i as usize].distance_squared(p)).unwrap();
                let brute = (0..500).map(|i| b[i].distance_squared(p)).fold(f32::MAX, f32::min);
                assert_eq!(near.1, brute);
            }
        }
        assert!(Bvh::new(&[]).nearest(Vec3::ZERO, 1.0, |_| 0.0).is_none());
    }
}
