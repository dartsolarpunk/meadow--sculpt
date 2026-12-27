//! XPBD hair strands.
//!
//! A Rust port of the strand solver in the Tessera Projection add-on (core/hair_solver.py):
//! Verlet integration with per-strand damping, pinned roots, XPBD stretch constraints between
//! neighbours, "skip one" bend constraints, a rest-shape pull that is strong at the root and
//! weak at the tip, anisotropic aerodynamic drag, and push-out from triangle-mesh bodies.
//! See Müller et al., "Position Based Dynamics" (2007) and Macklin et al., "XPBD" (2016).

use crate::collider::Collider;
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HairParams {
    pub substeps: u32,
    pub gravity: Vec3,
    /// Fraction of velocity kept per substep (0..1).
    pub damping: f32,
    pub stretch_compliance: f32,
    pub stretch_iterations: u32,
    pub bend_compliance: f32,
    pub bend_iterations: u32,
    /// How strongly each point is pulled back to its groomed shape, root to tip.
    pub rest_shape: f32,
    pub rest_shape_root: f32,
    pub rest_shape_tip: f32,
    pub collision_radius: f32,
    pub collision_friction: f32,
    pub wind: Vec3,
    pub wind_drag: f32,
    pub wind_tangent: f32,
}

impl Default for HairParams {
    fn default() -> Self {
        Self {
            substeps: 4,
            gravity: Vec3::new(0.0, -9.81, 0.0),
            damping: 0.92,
            stretch_compliance: 0.0,
            stretch_iterations: 8,
            bend_compliance: 2e-4,
            bend_iterations: 4,
            rest_shape: 0.35,
            rest_shape_root: 0.85,
            rest_shape_tip: 0.12,
            collision_radius: 0.008,
            collision_friction: 0.3,
            wind: Vec3::ZERO,
            wind_drag: 0.8,
            wind_tangent: 0.15,
        }
    }
}

/// Strands packed back to back. `offsets[s]..offsets[s + 1]` are strand `s`'s points, root first.
pub struct Hair {
    pub x: Vec<Vec3>,
    prev: Vec<Vec3>,
    rest: Vec<Vec3>,
    offsets: Vec<usize>,
    seg_rest: Vec<f32>,
    bend_rest: Vec<f32>,
    shape_w: Vec<f32>,
    pub params: HairParams,
    colliders: Vec<Collider>,
}

impl Hair {
    pub fn new(strands: &[Vec<Vec3>], params: HairParams) -> Self {
        let mut x = Vec::new();
        let mut offsets = vec![0];
        for s in strands {
            x.extend_from_slice(s);
            offsets.push(x.len());
        }
        let n = x.len();
        let mut seg_rest = vec![0.0; n];
        let mut bend_rest = vec![0.0; n];
        let mut shape_w = vec![0.0; n];
        for s in 0..offsets.len() - 1 {
            let (a, b) = (offsets[s], offsets[s + 1]);
            for i in a..b {
                if i + 1 < b {
                    seg_rest[i] = x[i].distance(x[i + 1]);
                }
                if i + 2 < b {
                    bend_rest[i] = x[i].distance(x[i + 2]);
                }
                let t = if b - a > 1 { (i - a) as f32 / (b - a - 1) as f32 } else { 0.0 };
                shape_w[i] = params.rest_shape_root + (params.rest_shape_tip - params.rest_shape_root) * t;
            }
        }
        Self {
            prev: x.clone(),
            rest: x.clone(),
            x,
            offsets,
            seg_rest,
            bend_rest,
            shape_w,
            params,
            colliders: Vec::new(),
        }
    }

    pub fn strand_count(&self) -> usize {
        self.offsets.len() - 1
    }

    pub fn strand(&self, s: usize) -> &[Vec3] {
        &self.x[self.offsets[s]..self.offsets[s + 1]]
    }

    pub fn add_collider(&mut self, collider: Collider) {
        if !collider.is_empty() {
            self.colliders.push(collider);
        }
    }

    fn is_root(&self, i: usize) -> bool {
        self.offsets[..self.offsets.len() - 1].binary_search(&i).is_ok()
    }

    pub fn step(&mut self, dt: f32) {
        let p = self.params;
        let nsub = p.substeps.max(1);
        let h = dt / nsub as f32;
        let n = self.x.len();
        let roots: Vec<bool> = (0..n).map(|i| self.is_root(i)).collect();
        for _ in 0..nsub {
            let old = self.x.clone();
            for i in 0..n {
                if roots[i] {
                    continue;
                }
                let v = (self.x[i] - self.prev[i]) / h;
                let a = p.gravity + self.aero(i, v);
                self.x[i] += v * h * p.damping.clamp(0.0, 1.0) + a * h * h;
            }
            if p.rest_shape > 0.0 {
                for i in 0..n {
                    if !roots[i] {
                        let w = (self.shape_w[i] * p.rest_shape).clamp(0.0, 1.0);
                        let pull = w * (self.rest[i] - self.x[i]);
                        self.x[i] += pull;
                    }
                }
            }
            self.constrain(&roots, 1, &self.seg_rest.clone(), p.stretch_compliance, p.stretch_iterations, h);
            self.constrain(&roots, 2, &self.bend_rest.clone(), p.bend_compliance, p.bend_iterations, h);
            self.constrain(
                &roots,
                1,
                &self.seg_rest.clone(),
                p.stretch_compliance,
                (p.stretch_iterations / 2).max(2),
                h,
            );
            self.collide(&roots, &old);
            self.constrain(
                &roots,
                1,
                &self.seg_rest.clone(),
                p.stretch_compliance,
                (p.stretch_iterations / 2).max(2),
                h,
            );
            self.prev = old;
        }
    }

    /// Anisotropic quadratic drag: more resistance across the fibre than along it.
    fn aero(&self, i: usize, v: Vec3) -> Vec3 {
        let p = &self.params;
        if p.wind_drag <= 0.0 {
            return Vec3::ZERO;
        }
        let rel = p.wind - v;
        let next = if self.offsets.contains(&(i + 1)) || i + 1 >= self.x.len() { i.saturating_sub(1) } else { i + 1 };
        let tangent = (self.x[next] - self.x[i]).normalize_or(Vec3::Y);
        let along = rel.dot(tangent) * tangent;
        let across = rel - along;
        p.wind_drag * (across.length() * across + p.wind_tangent * along.length() * along)
    }

    /// Distance constraints between point `i` and `i + gap` on the same strand.
    fn constrain(&mut self, roots: &[bool], gap: usize, rest: &[f32], compliance: f32, iterations: u32, h: f32) {
        let alpha = compliance / (h * h).max(1e-12);
        for _ in 0..iterations {
            for s in 0..self.offsets.len() - 1 {
                let (a, b) = (self.offsets[s], self.offsets[s + 1]);
                for i in a..b.saturating_sub(gap) {
                    let j = i + gap;
                    let wi = if roots[i] { 0.0 } else { 1.0 };
                    let wj = if roots[j] { 0.0 } else { 1.0 };
                    if wi + wj == 0.0 {
                        continue;
                    }
                    let d = self.x[j] - self.x[i];
                    let len = d.length();
                    if len < 1e-9 {
                        continue;
                    }
                    let dl = -(len - rest[i]) / (wi + wj + alpha);
                    let n = d / len;
                    self.x[i] -= wi * dl * n;
                    self.x[j] += wj * dl * n;
                }
            }
        }
    }

    fn collide(&mut self, roots: &[bool], old: &[Vec3]) {
        let r = self.params.collision_radius;
        let keep = 1.0 - self.params.collision_friction.clamp(0.0, 1.0);
        for i in 0..self.x.len() {
            if roots[i] {
                continue;
            }
            let mut best: Option<crate::collider::Contact> = None;
            for c in &self.colliders {
                if let Some(hit) = c.closest(self.x[i], r * 6.0)
                    && best.is_none_or(|b| hit.distance < b.distance)
                {
                    best = Some(hit);
                }
            }
            if let Some(hit) = best
                && hit.distance < r
            {
                self.x[i] = hit.point + hit.normal * r;
                let step = self.x[i] - old[i];
                let tangential = step - step.dot(hit.normal) * hit.normal;
                self.x[i] -= tangential * (1.0 - keep);
            }
        }
    }

    /// Run until no point moves more than `still` in a step (or `max_steps`), for a static "settle".
    pub fn settle(&mut self, dt: f32, max_steps: u32, still: f32) {
        for _ in 0..max_steps {
            self.step(dt);
            let moving = self.x.iter().zip(&self.prev).map(|(a, b)| a.distance_squared(*b)).fold(0.0, f32::max);
            if moving.sqrt() < still {
                break;
            }
        }
    }

    pub fn max_length_error(&self) -> f32 {
        let mut worst = 0.0f32;
        for s in 0..self.offsets.len() - 1 {
            for i in self.offsets[s]..self.offsets[s + 1] - 1 {
                let r = self.seg_rest[i].max(1e-9);
                worst = worst.max((self.x[i].distance(self.x[i + 1]) - r).abs() / r);
            }
        }
        worst
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upright(root: Vec3, len: f32, n: usize) -> Vec<Vec3> {
        (0..n).map(|i| root + Vec3::Y * len * i as f32 / (n - 1) as f32).collect()
    }

    #[test]
    fn soft_strands_droop_and_keep_length() {
        let params = HairParams { rest_shape: 0.0, bend_compliance: 1e-1, ..Default::default() };
        let mut hair = Hair::new(&[upright(Vec3::ZERO, 0.3, 10)], params);
        hair.x[9].x += 0.01; // nudge off balance
        for _ in 0..240 {
            hair.step(1.0 / 60.0);
        }
        let tip = hair.strand(0)[9];
        assert!(tip.y < 0.15, "a soft strand falls over, tip y {}", tip.y);
        assert!(hair.max_length_error() < 0.02, "length error {}", hair.max_length_error());
        assert_eq!(hair.strand(0)[0], Vec3::ZERO, "root stays pinned");
    }

    #[test]
    fn groomed_shape_holds_against_gravity() {
        let mut hair = Hair::new(&[upright(Vec3::ZERO, 0.1, 6)], HairParams::default());
        for _ in 0..120 {
            hair.step(1.0 / 60.0);
        }
        assert!(hair.strand(0)[5].y > 0.06, "short groomed fur stays up, tip y {}", hair.strand(0)[5].y);
    }

    #[test]
    fn strands_do_not_pass_through_a_body() {
        let params = HairParams { rest_shape: 0.0, bend_compliance: 1.0, collision_radius: 0.01, ..Default::default() };
        // A strand standing out sideways above a floor quad (normal +y).
        let strand: Vec<Vec3> = (0..8).map(|i| Vec3::new(i as f32 * 0.05, 0.05, 0.0)).collect();
        let mut hair = Hair::new(&[strand], params);
        let quad = [
            Vec3::new(-1.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, 1.0),
            Vec3::new(-1.0, 0.0, 1.0),
        ];
        hair.add_collider(Collider::new(&quad, &[[0, 2, 1], [0, 3, 2]], 0.25));
        for _ in 0..180 {
            hair.step(1.0 / 60.0);
        }
        assert!(hair.x.iter().all(|p| p.y > 0.005), "{:?}", hair.x);
    }
}
