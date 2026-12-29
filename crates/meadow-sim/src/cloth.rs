//! XPBD cloth on a triangle mesh.
//!
//! A Rust port of the cloth solver in Justin Venable's Tessera Projection Blender add-on
//! (core/cloth_solver.py), following Macklin, Müller and Chentanez, "XPBD: Position-Based
//! Simulation of Compliant Constrained Dynamics" (MIG 2016):
//!
//! - stretch constraints on every edge and shear constraints across each pair of adjacent
//!   triangles, solved Gauss–Seidel with XPBD compliance;
//! - dihedral bending about each shared edge, solved Jacobi with under-relaxation;
//! - pinned vertices, gravity, damping, a speed limit, quadratic aerodynamic drag and lift;
//! - push-out from triangle-mesh bodies and a ground plane, and a spatial-hash vertex
//!   self-collision pass so a drape doesn't fold through itself.
//!
//! Units are SI (metres, kilograms, seconds) like the add-on's garment presets; callers
//! working at another scale should map into metres first.

use crate::collider::Collider;
use glam::Vec3;
use rustc_hash::{FxHashMap, FxHashSet};

/// Fabric presets: areal density (kg/m²), XPBD stiffnesses, damping, thickness and margin (m),
/// aerodynamic drag and lift coefficients, and contact friction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fabric {
    pub density: f32,
    pub stretch: f32,
    pub shear: f32,
    pub bend: f32,
    pub damping: f32,
    pub thickness: f32,
    pub margin: f32,
    pub drag: f32,
    pub lift: f32,
    pub friction: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Preset {
    Silk,
    Cotton,
    Denim,
    Leather,
    Cape,
}

impl Preset {
    pub const ALL: [Preset; 5] = [Preset::Silk, Preset::Cotton, Preset::Denim, Preset::Leather, Preset::Cape];

    pub fn label(self) -> &'static str {
        match self {
            Preset::Silk => "Silk",
            Preset::Cotton => "Cotton",
            Preset::Denim => "Denim",
            Preset::Leather => "Leather",
            Preset::Cape => "Cape",
        }
    }

    /// The preset as stretch and bend resistances in `0..=1`, for OxyBrush's Cloth Filter:
    /// each stiffness is placed on a log scale across the presets' range.
    pub fn resistances(self) -> (f32, f32) {
        let f = self.fabric();
        let place = |v: f32, lo: f32, hi: f32| ((v.ln() - lo.ln()) / (hi.ln() - lo.ln())).clamp(0.0, 1.0);
        (0.78 + 0.2 * place(f.stretch, 2.4e4, 1.4e5), 0.15 + 0.75 * place(f.bend, 12.0, 520.0))
    }

    pub fn fabric(self) -> Fabric {
        let f = |density, stretch, shear, bend, damping, thickness, margin, drag, lift, friction| Fabric {
            density,
            stretch,
            shear,
            bend,
            damping,
            thickness,
            margin,
            drag,
            lift,
            friction,
        };
        match self {
            Preset::Silk => f(0.08, 2.4e4, 9.0e3, 12.0, 0.12, 0.0015, 0.004, 1.35, 0.55, 0.15),
            Preset::Cotton => f(0.18, 4.0e4, 1.6e4, 40.0, 0.18, 0.0025, 0.005, 1.05, 0.35, 0.25),
            Preset::Denim => f(0.42, 8.0e4, 3.5e4, 180.0, 0.24, 0.0040, 0.006, 0.90, 0.22, 0.35),
            Preset::Leather => f(0.70, 1.4e5, 7.0e4, 520.0, 0.30, 0.0050, 0.007, 0.75, 0.12, 0.45),
            Preset::Cape => f(0.22, 3.2e4, 1.1e4, 16.0, 0.14, 0.0030, 0.006, 1.50, 0.60, 0.20),
        }
    }
}

/// Solver effort per step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quality {
    pub substeps: u32,
    pub iterations: u32,
    pub self_collision: bool,
    pub dihedral: bool,
}

impl Quality {
    pub const REALTIME: Quality = Quality { substeps: 2, iterations: 4, self_collision: true, dihedral: false };
    pub const BALANCED: Quality = Quality { substeps: 4, iterations: 8, self_collision: true, dihedral: true };
    pub const HIGH: Quality = Quality { substeps: 8, iterations: 12, self_collision: true, dihedral: true };
}

/// Bending stiffnesses in the presets are relative: at the presets' areal densities and a
/// 60 fps step, applying them unscaled leaves a cotton overhang as rigid as card. This scale
/// (found by sweeping a 1.6 m cotton square over a 1 m box) lets cotton fall down the sides,
/// denim fold partway and leather flare out stiffly, as the preset labels promise.
const BEND_SCALE: f32 = 400.0;

fn compliance(stiffness: f32) -> f32 {
    if stiffness > 0.0 { 1.0 / stiffness } else { 1e12 }
}

pub struct Cloth {
    pub x: Vec<Vec3>,
    prev: Vec<Vec3>,
    pub v: Vec<Vec3>,
    tris: Vec<[u32; 3]>,
    inv_mass: Vec<f32>,
    edges: Vec<[u32; 2]>,
    edge_rest: Vec<f32>,
    shear: Vec<[u32; 2]>,
    shear_rest: Vec<f32>,
    hinges: Vec<[u32; 4]>,
    hinge_rest: Vec<f32>,
    /// Packed `a * n + b` (a < b) for vertex pairs within two rings, skipped by self-collision.
    near: FxHashSet<u64>,
    pinned: Vec<bool>,
    pin_target: Vec<Vec3>,
    /// Soft pins: after each substep's solve a vertex is pulled this fraction of the way back
    /// to its pin target (0 = free). Hard pins use `pinned` instead.
    pin_weight: Vec<f32>,
    pub fabric: Fabric,
    pub quality: Quality,
    pub gravity: Vec3,
    pub wind: Vec3,
    /// Per-vertex air velocity, used instead of `wind` when it has one entry per vertex
    /// (gusty, turbulent wind from [`crate::Environment`]).
    pub wind_field: Vec<Vec3>,
    /// Linear air drag: fraction of velocity lost per second.
    pub air_drag: f32,
    pub air_density: f32,
    /// Height of a ground plane along `up`, if any.
    pub ground: Option<f32>,
    pub up: Vec3,
    pub max_speed: f32,
    /// How far beyond the contact margin bodies are searched for the nearest surface, so a
    /// vertex that sank this deep into a closed body is still pushed back out. Callers working
    /// at another scale should size it from the garment's edge length.
    pub collision_reach: f32,
    colliders: Vec<Collider>,
}

impl Cloth {
    /// Rest pose in metres. The rest shape (lengths and fold angles) is the input shape.
    pub fn new(positions: Vec<Vec3>, triangles: Vec<[u32; 3]>, fabric: Fabric, quality: Quality) -> Self {
        let n = positions.len();
        let mut area = vec![0.0f32; n];
        for t in &triangles {
            let [a, b, c] = t.map(|i| positions[i as usize]);
            let third = (b - a).cross(c - a).length() * 0.5 / 3.0;
            for &i in t {
                area[i as usize] += third;
            }
        }
        let inv_mass = area.iter().map(|&a| 1.0 / (fabric.density * a.max(1e-8))).collect();

        // Edge -> third vertices of the triangles that share it.
        let mut incident: FxHashMap<[u32; 2], Vec<u32>> = FxHashMap::default();
        for t in &triangles {
            for (u, v, w) in [(t[0], t[1], t[2]), (t[1], t[2], t[0]), (t[2], t[0], t[1])] {
                incident.entry([u.min(v), u.max(v)]).or_default().push(w);
            }
        }
        let mut edges: Vec<[u32; 2]> = incident.keys().copied().collect();
        edges.sort_unstable();
        let mut shear_set = FxHashSet::default();
        let mut hinges = Vec::new();
        for e in &edges {
            let third = &incident[e];
            for a in 0..third.len() {
                for b in a + 1..third.len() {
                    let (k, l) = (third[a], third[b]);
                    if k != l {
                        hinges.push([e[0], e[1], k, l]);
                        shear_set.insert([k.min(l), k.max(l)]);
                    }
                }
            }
        }
        let mut shear: Vec<[u32; 2]> = shear_set.into_iter().collect();
        shear.sort_unstable();

        let mut ring: Vec<FxHashSet<u32>> = vec![FxHashSet::default(); n];
        for e in &edges {
            ring[e[0] as usize].insert(e[1]);
            ring[e[1] as usize].insert(e[0]);
        }
        let mut near = FxHashSet::default();
        for i in 0..n {
            for &j in &ring[i] {
                near.insert(pair(i as u32, j, n));
                for &k in &ring[j as usize] {
                    if k as usize != i {
                        near.insert(pair(i as u32, k, n));
                    }
                }
            }
        }

        let lengths = |pairs: &[[u32; 2]]| {
            pairs.iter().map(|p| positions[p[0] as usize].distance(positions[p[1] as usize])).collect()
        };
        let edge_rest = lengths(&edges);
        let shear_rest = lengths(&shear);
        let hinge_rest = hinges.iter().map(|h| hinge_angle(&positions, *h)).collect();
        Self {
            prev: positions.clone(),
            v: vec![Vec3::ZERO; n],
            pin_target: positions.clone(),
            x: positions,
            tris: triangles,
            inv_mass,
            edges,
            edge_rest,
            shear,
            shear_rest,
            hinges,
            hinge_rest,
            near,
            pinned: vec![false; n],
            pin_weight: vec![0.0; n],
            fabric,
            quality,
            gravity: Vec3::new(0.0, -9.81, 0.0),
            wind: Vec3::ZERO,
            wind_field: Vec::new(),
            air_drag: 0.0,
            air_density: 1.225,
            ground: None,
            up: Vec3::Y,
            max_speed: 40.0,
            collision_reach: 0.05,
            colliders: Vec::new(),
        }
    }

    /// Hold vertex `i` at its current position (weight 1) or release it.
    pub fn pin(&mut self, i: usize, on: bool) {
        self.pinned[i] = on;
        self.pin_target[i] = self.x[i];
    }

    pub fn pinned_count(&self) -> usize {
        self.pinned.iter().filter(|p| **p).count()
    }

    /// Pin from per-vertex weights such as a sculpting mask: 1 holds a vertex where it is, a
    /// fraction holds it softly (pulled that fraction of the way back each substep), 0 frees it.
    /// Returns how many vertices are held at all.
    ///
    /// PRECONDITION: `weights.len()` is the vertex count.
    pub fn pin_weights(&mut self, weights: &[f32]) -> usize {
        assert_eq!(weights.len(), self.x.len());
        let mut held = 0;
        for (i, &w) in weights.iter().enumerate() {
            let w = if w.is_finite() { w.clamp(0.0, 1.0) } else { 0.0 };
            self.pinned[i] = w >= 0.999;
            self.pin_weight[i] = if self.pinned[i] { 0.0 } else { w };
            self.pin_target[i] = self.x[i];
            held += usize::from(w > 0.0);
        }
        held
    }

    /// The fastest free vertex's speed after the last step (units per second): a drape has
    /// settled when this stays small.
    pub fn max_speed_now(&self) -> f32 {
        self.v.iter().zip(&self.pinned).filter(|(_, pinned)| !**pinned).map(|(v, _)| v.length()).fold(0.0, f32::max)
    }

    /// Continue from another run's positions and velocities (same vertex count), e.g. after
    /// the settings or colliders change mid-simulation and the solver is rebuilt. Pinned
    /// vertices stay at their pin targets.
    ///
    /// PRECONDITION: `x.len() == v.len() == self.x.len()`; otherwise nothing changes.
    pub fn set_state(&mut self, x: &[Vec3], v: &[Vec3]) {
        if x.len() != self.x.len() || v.len() != self.v.len() {
            return;
        }
        for i in 0..self.x.len() {
            if self.pinned[i] {
                continue;
            }
            self.x[i] = x[i];
            self.v[i] = v[i];
        }
        self.prev.copy_from_slice(&self.x);
    }

    /// Remove all colliders (before adding moved ones).
    pub fn clear_colliders(&mut self) {
        self.colliders.clear();
    }

    pub fn add_collider(&mut self, collider: Collider) {
        if !collider.is_empty() {
            self.colliders.push(collider);
        }
    }

    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.tris
    }

    /// Advance by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        let nsub = self.quality.substeps.max(1);
        let h = dt / nsub as f32;
        let a_stretch = compliance(self.fabric.stretch) / (h * h);
        // Opposite-vertex pairs resist folding as much as shear, so they take the bending
        // stiffness (the add-on's isometric bend); triangle edges already hold shear.
        let a_shear = BEND_SCALE * compliance(self.fabric.bend) / (h * h);
        let a_bend = BEND_SCALE * compliance((self.fabric.bend * 0.35).max(1e-6)) / (h * h);
        let mut lam_e = vec![0.0f32; self.edges.len()];
        let mut lam_s = vec![0.0f32; self.shear.len()];
        let mut lam_h = vec![0.0f32; self.hinges.len()];
        for _ in 0..nsub {
            self.integrate(h);
            for _ in 0..self.quality.iterations.max(1) {
                distance(
                    &mut self.x,
                    &self.inv_mass,
                    &self.pinned,
                    &self.edges,
                    &self.edge_rest,
                    a_stretch,
                    &mut lam_e,
                );
                distance(&mut self.x, &self.inv_mass, &self.pinned, &self.shear, &self.shear_rest, a_shear, &mut lam_s);
                if self.quality.dihedral {
                    self.dihedral(a_bend, &mut lam_h);
                }
            }
            for i in 0..self.x.len() {
                let w = self.pin_weight[i];
                if w > 0.0 {
                    self.x[i] = self.x[i].lerp(self.pin_target[i], w);
                }
            }
            self.collide();
            if self.quality.self_collision {
                self.self_collide();
            }
            let damp = (1.0 - (self.fabric.damping + self.air_drag.max(0.0)) * h).max(0.0);
            for i in 0..self.x.len() {
                if self.pinned[i] {
                    self.x[i] = self.pin_target[i];
                    self.v[i] = Vec3::ZERO;
                    continue;
                }
                let mut v = (self.x[i] - self.prev[i]) / h * damp;
                let s = v.length();
                if self.max_speed > 0.0 && s > self.max_speed {
                    v *= self.max_speed / s;
                }
                self.v[i] = v;
            }
        }
    }

    fn integrate(&mut self, h: f32) {
        let force = self.aero();
        self.prev.copy_from_slice(&self.x);
        for i in 0..self.x.len() {
            if self.pinned[i] {
                continue;
            }
            let a = self.gravity + force[i] * self.inv_mass[i];
            self.v[i] += a * h;
            self.x[i] += self.v[i] * h;
        }
    }

    /// Per-vertex aerodynamic force: quadratic pressure along each face normal (either winding)
    /// plus a tangential "sail" lift, from the face's velocity relative to the wind.
    fn aero(&self) -> Vec<Vec3> {
        let mut f = vec![Vec3::ZERO; self.x.len()];
        if self.fabric.drag <= 0.0 && self.fabric.lift <= 0.0 {
            return f;
        }
        let rho = self.air_density;
        let field = self.wind_field.len() == self.x.len();
        for t in &self.tris {
            let [i, j, k] = t.map(|i| i as usize);
            let cr = (self.x[j] - self.x[i]).cross(self.x[k] - self.x[i]);
            let twice = cr.length();
            if twice < 1e-12 {
                continue;
            }
            let n = cr / twice;
            let area = 0.5 * twice;
            let wind =
                if field { (self.wind_field[i] + self.wind_field[j] + self.wind_field[k]) / 3.0 } else { self.wind };
            let rel = (self.v[i] + self.v[j] + self.v[k]) / 3.0 - wind;
            let vn = rel.dot(n);
            let tangent = rel - vn * n;
            let force = n * (-0.5 * rho * self.fabric.drag * area * vn.abs() * vn)
                + tangent * (-0.5 * rho * self.fabric.lift * area * vn.abs());
            for v in [i, j, k] {
                f[v] += force / 3.0;
            }
        }
        f
    }

    /// Rotation-about-hinge gradient (the add-on's `_solve_dihedral`), Jacobi with 0.3 relaxation.
    fn dihedral(&mut self, alpha: f32, lam: &mut [f32]) {
        let mut dx = vec![Vec3::ZERO; self.x.len()];
        let w = |i: u32| if self.pinned[i as usize] { 0.0 } else { self.inv_mass[i as usize] };
        for (h, hinge) in self.hinges.iter().enumerate() {
            let [i, j, k, l] = *hinge;
            let (p1, p2, p3, p4) = (self.x[i as usize], self.x[j as usize], self.x[k as usize], self.x[l as usize]);
            let e = p2 - p1;
            let el = e.length();
            if el < 1e-10 {
                continue;
            }
            let axis = e / el;
            let r3 = p3 - p1;
            let r4 = p4 - p1;
            let r3p = r3 - r3.dot(axis) * axis;
            let r4p = r4 - r4.dot(axis) * axis;
            let n1 = e.cross(r3);
            let n2 = r4.cross(e);
            let (l1, l2) = (n1.length(), n2.length());
            if l1 < 1e-10 || l2 < 1e-10 || r3p.length_squared() < 1e-20 || r4p.length_squared() < 1e-20 {
                continue;
            }
            let (n1, n2) = (n1 / l1, n2 / l2);
            let phi = n1.cross(n2).dot(axis).atan2(n1.dot(n2).clamp(-1.0, 1.0));
            let c = wrap_angle(phi - self.hinge_rest[h]);
            let q3 = -axis.cross(r3p) / r3p.length_squared();
            let q4 = axis.cross(r4p) / r4p.length_squared();
            let q1 = -0.5 * (q3 + q4);
            let wsum =
                (w(i) + w(j)) * q1.length_squared() + w(k) * q3.length_squared() + w(l) * q4.length_squared() + alpha;
            if wsum < 1e-12 {
                continue;
            }
            let dl = (-c - alpha * lam[h]) / wsum;
            lam[h] += dl;
            dx[i as usize] += w(i) * dl * q1;
            dx[j as usize] += w(j) * dl * q1;
            dx[k as usize] += w(k) * dl * q3;
            dx[l as usize] += w(l) * dl * q4;
        }
        for (x, d) in self.x.iter_mut().zip(&dx) {
            *x += 0.3 * *d;
        }
    }

    fn collide(&mut self) {
        let margin = self.fabric.margin;
        let friction = (1.0 - self.fabric.friction).max(0.0);
        for i in 0..self.x.len() {
            if self.pinned[i] {
                continue;
            }
            if let Some(g) = self.ground {
                let height = self.x[i].dot(self.up);
                if height < g + margin {
                    self.x[i] += self.up * (g + margin - height);
                    // Friction: hold back the tangential motion of this substep.
                    let step = self.x[i] - self.prev[i];
                    let tangential = step - step.dot(self.up) * self.up;
                    self.x[i] -= tangential * (1.0 - friction);
                }
            }
            let mut best: Option<crate::collider::Contact> = None;
            for c in &self.colliders {
                if let Some(hit) = c.closest(self.x[i], margin * 4.0 + self.collision_reach)
                    && best.is_none_or(|b| hit.distance < b.distance)
                {
                    best = Some(hit);
                }
            }
            if let Some(hit) = best
                && hit.distance < margin
            {
                self.x[i] = hit.point + hit.normal * margin;
                let step = self.x[i] - self.prev[i];
                let tangential = step - step.dot(hit.normal) * hit.normal;
                self.x[i] -= tangential * (1.0 - friction);
            }
        }
    }

    /// Keep free vertices at least two thicknesses apart, skipping 1- and 2-ring neighbours.
    fn self_collide(&mut self) {
        let min = 2.0 * self.fabric.thickness.max(1e-4);
        let n = self.x.len();
        let mut grid: FxHashMap<[i32; 3], Vec<u32>> = FxHashMap::default();
        for (i, p) in self.x.iter().enumerate() {
            grid.entry(cell(*p, min)).or_default().push(i as u32);
        }
        for a in 0..n {
            if self.pinned[a] {
                continue;
            }
            let c = cell(self.x[a], min);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let Some(list) = grid.get(&[c[0] + dx, c[1] + dy, c[2] + dz]) else { continue };
                        for &b in list {
                            let b = b as usize;
                            if b <= a || self.pinned[b] || self.near.contains(&pair(a as u32, b as u32, n)) {
                                continue;
                            }
                            let d = self.x[b] - self.x[a];
                            let len = d.length();
                            if len >= min || len < 1e-12 {
                                continue;
                            }
                            let push = d / len * (min - len) * 0.5;
                            self.x[a] -= push;
                            self.x[b] += push;
                        }
                    }
                }
            }
        }
    }

    /// Largest relative edge stretch, for tests and status text.
    pub fn max_stretch(&self) -> f32 {
        self.edges
            .iter()
            .zip(&self.edge_rest)
            .map(|(e, r)| (self.x[e[0] as usize].distance(self.x[e[1] as usize]) - r).abs() / r.max(1e-9))
            .fold(0.0, f32::max)
    }
}

fn pair(a: u32, b: u32, n: usize) -> u64 {
    let (a, b) = if a < b { (a, b) } else { (b, a) };
    a as u64 * n as u64 + b as u64
}

fn cell(p: Vec3, size: f32) -> [i32; 3] {
    let k = (p / size).floor();
    [k.x as i32, k.y as i32, k.z as i32]
}

fn wrap_angle(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (a + PI).rem_euclid(TAU) - PI
}

fn hinge_angle(x: &[Vec3], [i, j, k, l]: [u32; 4]) -> f32 {
    let (p1, p2, p3, p4) = (x[i as usize], x[j as usize], x[k as usize], x[l as usize]);
    let e = p2 - p1;
    let n1 = e.cross(p3 - p1).normalize_or_zero();
    let n2 = (p4 - p1).cross(e).normalize_or_zero();
    n1.cross(n2).dot(e.normalize_or_zero()).atan2(n1.dot(n2).clamp(-1.0, 1.0))
}

/// Gauss–Seidel XPBD distance constraints (Macklin et al. 2016, eq. 18).
fn distance(
    x: &mut [Vec3],
    inv_mass: &[f32],
    pinned: &[bool],
    pairs: &[[u32; 2]],
    rest: &[f32],
    alpha: f32,
    lam: &mut [f32],
) {
    for (c, p) in pairs.iter().enumerate() {
        let (i, j) = (p[0] as usize, p[1] as usize);
        let wi = if pinned[i] { 0.0 } else { inv_mass[i] };
        let wj = if pinned[j] { 0.0 } else { inv_mass[j] };
        let wsum = wi + wj + alpha;
        if wi + wj <= 0.0 {
            continue;
        }
        let d = x[j] - x[i];
        let len = d.length();
        if len < 1e-12 {
            continue;
        }
        let n = d / len;
        let dl = (-(len - rest[c]) - alpha * lam[c]) / wsum;
        lam[c] += dl;
        x[i] -= wi * dl * n;
        x[j] += wj * dl * n;
    }
}

/// A flat `nx` × `nz` grid in the XZ plane at height `y`, for tests and the "add cloth" action.
pub fn grid(nx: usize, nz: usize, width: f32, depth: f32, center: Vec3) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut p = Vec::with_capacity(nx * nz);
    for j in 0..nz {
        for i in 0..nx {
            let u = i as f32 / (nx - 1) as f32 - 0.5;
            let v = j as f32 / (nz - 1) as f32 - 0.5;
            p.push(center + Vec3::new(u * width, 0.0, v * depth));
        }
    }
    let mut t = Vec::new();
    for j in 0..nz - 1 {
        for i in 0..nx - 1 {
            let a = (j * nx + i) as u32;
            let b = a + 1;
            let c = a + nx as u32;
            let d = c + 1;
            t.push([a, c, b]);
            t.push([b, c, d]);
        }
    }
    (p, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hanging_cloth_keeps_its_length() {
        let (p, t) = grid(12, 12, 1.0, 1.0, Vec3::new(0.0, 1.5, 0.0));
        let mut cloth = Cloth::new(p, t, Preset::Cotton.fabric(), Quality::BALANCED);
        cloth.gravity = Vec3::new(0.0, -9.81, 0.0);
        // Pin the back row; the rest swings down.
        for i in 0..12 {
            cloth.pin(i, true);
        }
        for _ in 0..120 {
            cloth.step(1.0 / 60.0);
        }
        let lowest = cloth.x.iter().map(|p| p.y).fold(f32::MAX, f32::min);
        assert!(lowest < 1.0, "cloth should hang down, lowest y {lowest}");
        assert!(cloth.max_stretch() < 0.1, "stretch {}", cloth.max_stretch());
        assert!(cloth.x[0] == Vec3::new(-0.5, 1.5, -0.5), "pins stay put");
        assert!(cloth.x.iter().all(|p| p.is_finite()));
    }

    #[test]
    fn drape_rests_on_a_box_without_passing_through() {
        let (p, t) = grid(20, 20, 1.6, 1.6, Vec3::new(0.0, 1.2, 0.0));
        let mut cloth = Cloth::new(p, t, Preset::Cotton.fabric(), Quality::BALANCED);
        // A closed unit box (top face at y = 1), outward winding.
        let b = [
            Vec3::new(-0.5, 0.0, -0.5),
            Vec3::new(0.5, 0.0, -0.5),
            Vec3::new(0.5, 0.0, 0.5),
            Vec3::new(-0.5, 0.0, 0.5),
            Vec3::new(-0.5, 1.0, -0.5),
            Vec3::new(0.5, 1.0, -0.5),
            Vec3::new(0.5, 1.0, 0.5),
            Vec3::new(-0.5, 1.0, 0.5),
        ];
        let faces = [
            [4, 6, 5],
            [4, 7, 6],
            [0, 1, 2],
            [0, 2, 3],
            [0, 4, 5],
            [0, 5, 1],
            [1, 5, 6],
            [1, 6, 2],
            [2, 6, 7],
            [2, 7, 3],
            [3, 7, 4],
            [3, 4, 0],
        ];
        cloth.add_collider(Collider::new(&b, &faces, 0.25));
        cloth.ground = Some(0.0);
        for _ in 0..180 {
            cloth.step(1.0 / 60.0);
        }
        let centre = cloth.x[10 * 20 + 10];
        assert!(centre.y > 0.99 && centre.y < 1.05, "centre rests on the top, y {}", centre.y);
        let corner = cloth.x[0];
        assert!(corner.y < 0.9, "corners fold down over the sides, y {}", corner.y);
        let edge = cloth.x[10];
        assert!(edge.y < 0.8, "edges hang down the sides, y {}", edge.y);
        assert!(edge.z.abs() < 0.62, "and close to the box, z {}", edge.z);
        // Nothing ends up inside the box.
        let inside =
            cloth.x.iter().filter(|p| p.x.abs() < 0.49 && p.z.abs() < 0.49 && p.y > 0.01 && p.y < 0.99).count();
        assert_eq!(inside, 0);
    }

    #[test]
    fn filter_resistances_order_by_stiffness() {
        let bend = |p: Preset| p.resistances().1;
        assert!(bend(Preset::Silk) < bend(Preset::Cotton) && bend(Preset::Cotton) < bend(Preset::Denim));
        assert!(bend(Preset::Denim) < bend(Preset::Leather));
        assert!(Preset::ALL.iter().all(|p| (0.0..=1.0).contains(&p.resistances().0)));
    }

    #[test]
    fn leather_is_stiffer_than_silk() {
        let drop = |preset: Preset| {
            let (p, t) = grid(16, 16, 1.0, 1.0, Vec3::new(0.0, 1.0, 0.0));
            let mut cloth = Cloth::new(p, t, preset.fabric(), Quality::BALANCED);
            // Pin a centre strip: the two halves either flop down or stay out.
            for j in 0..16 {
                for i in 7..9 {
                    cloth.pin(j * 16 + i, true);
                }
            }
            for _ in 0..120 {
                cloth.step(1.0 / 60.0);
            }
            cloth.x[8 * 16].y
        };
        let (silk, leather) = (drop(Preset::Silk), drop(Preset::Leather));
        assert!(leather > silk + 0.05, "leather {leather} silk {silk}");
    }

    #[test]
    fn wind_pushes_a_banner() {
        let (p, t) = grid(10, 10, 1.0, 1.0, Vec3::new(0.0, 1.0, 0.0));
        let mut calm = Cloth::new(p.clone(), t.clone(), Preset::Cape.fabric(), Quality::REALTIME);
        let mut windy = Cloth::new(p, t, Preset::Cape.fabric(), Quality::REALTIME);
        windy.wind = Vec3::new(0.0, 0.0, 8.0);
        for i in 0..10 {
            calm.pin(i, true);
            windy.pin(i, true);
        }
        for _ in 0..90 {
            calm.step(1.0 / 60.0);
            windy.step(1.0 / 60.0);
        }
        let mean_x = |c: &Cloth| c.x.iter().map(|p| p.z).sum::<f32>() / c.x.len() as f32;
        assert!(mean_x(&windy) > mean_x(&calm) + 0.05, "{} vs {}", mean_x(&windy), mean_x(&calm));
    }

    #[test]
    fn gusty_wind_field_is_repeatable_and_moves_a_pinned_towel() {
        use crate::env::{Environment, Wind};
        let env = Environment {
            wind: Wind { direction: Vec3::Z, speed: 6.0, gust: 0.5, turbulence: 0.4, seed: 9, ..Default::default() },
            ..Default::default()
        };
        let run = |env: Environment| {
            let (p, t) = grid(8, 8, 0.6, 0.6, Vec3::new(0.0, 1.0, 0.0));
            let mut c = Cloth::new(p, t, Preset::Cotton.fabric(), Quality::REALTIME);
            for i in 0..8 {
                c.pin(i, true);
            }
            let mut field = Vec::new();
            for f in 0..60 {
                env.wind_field(&c.x, f as f32 / 60.0, &mut field);
                c.wind_field = std::mem::take(&mut field);
                c.step(1.0 / 60.0);
                field = std::mem::take(&mut c.wind_field);
            }
            c.x
        };
        let (a, b) = (run(env), run(env));
        assert_eq!(a, b, "the same seed bakes the same motion");
        let calm = run(Environment::default());
        let mean_z = |x: &[Vec3]| x.iter().map(|p| p.z).sum::<f32>() / x.len() as f32;
        assert!(mean_z(&a) > mean_z(&calm) + 0.05, "the wind blows the towel along +z");
    }

    #[test]
    fn air_drag_slows_a_falling_sheet() {
        let fall = |drag: f32| {
            let (p, t) = grid(6, 6, 0.5, 0.5, Vec3::new(0.0, 2.0, 0.0));
            let mut c = Cloth::new(p, t, Preset::Denim.fabric(), Quality::REALTIME);
            c.fabric.drag = 0.0;
            c.fabric.lift = 0.0;
            c.air_drag = drag;
            for _ in 0..30 {
                c.step(1.0 / 60.0);
            }
            c.x.iter().map(|p| p.y).sum::<f32>() / c.x.len() as f32
        };
        let (free, dragged) = (fall(0.0), fall(5.0));
        // Free fall for half a second drops about 1.2 m.
        assert!((2.0 - free - 1.2).abs() < 0.15, "free fall to {free}");
        assert!(dragged > free + 0.2, "drag {dragged} vs free {free}");
    }

    /// A floor quad at height 0 tilted about Z by `angle`, wound to face up.
    fn slope(angle: f32) -> Collider {
        let rot = glam::Quat::from_rotation_z(angle);
        let p = [
            Vec3::new(-3.0, 0.0, -3.0),
            Vec3::new(3.0, 0.0, -3.0),
            Vec3::new(3.0, 0.0, 3.0),
            Vec3::new(-3.0, 0.0, 3.0),
        ]
        .map(|p| rot * p);
        Collider::new(&p, &[[0, 2, 1], [0, 3, 2]], 0.5)
    }

    #[test]
    fn friction_holds_cloth_on_a_slope_that_a_slick_cloth_slides_down() {
        let slide = |friction: f32| {
            let rot = glam::Quat::from_rotation_z(0.35);
            let (p, t) = grid(8, 8, 0.4, 0.4, Vec3::new(0.0, 0.012, 0.0));
            let p = p.into_iter().map(|p| rot * p).collect();
            let mut fabric = Preset::Cotton.fabric();
            fabric.friction = friction;
            fabric.margin = 0.01;
            let mut cloth = Cloth::new(p, t, fabric, Quality::REALTIME);
            cloth.add_collider(slope(0.35));
            let start: Vec3 = cloth.x.iter().copied().sum::<Vec3>() / cloth.x.len() as f32;
            for _ in 0..60 {
                cloth.step(1.0 / 60.0);
            }
            let end: Vec3 = cloth.x.iter().copied().sum::<Vec3>() / cloth.x.len() as f32;
            start.distance(end)
        };
        let (slick, grippy) = (slide(0.0), slide(1.0));
        assert!(slick > 0.2, "frictionless cloth slides, moved {slick}");
        assert!(grippy < 0.02, "full friction holds it, moved {grippy}");
    }

    #[test]
    fn contact_thickness_sets_the_resting_gap() {
        for margin in [0.01f32, 0.04] {
            let (p, t) = grid(6, 6, 0.5, 0.5, Vec3::new(0.0, 0.2, 0.0));
            let mut fabric = Preset::Cotton.fabric();
            fabric.margin = margin;
            let mut cloth = Cloth::new(p, t, fabric, Quality::BALANCED);
            cloth.add_collider(slope(0.0));
            for _ in 0..120 {
                cloth.step(1.0 / 60.0);
            }
            for p in &cloth.x {
                assert!((p.y - margin).abs() < margin * 0.25 + 1e-3, "rests {} above, margin {margin}", p.y);
            }
        }
    }

    #[test]
    fn mask_weights_pin_hard_and_soft() {
        let run = |weights: &dyn Fn(usize) -> f32| {
            let (p, t) = grid(10, 10, 1.0, 1.0, Vec3::new(0.0, 1.0, 0.0));
            let mut cloth = Cloth::new(p, t, Preset::Silk.fabric(), Quality::REALTIME);
            let w: Vec<f32> = (0..100).map(weights).collect();
            let held = cloth.pin_weights(&w);
            for _ in 0..60 {
                cloth.step(1.0 / 60.0);
            }
            (cloth, held)
        };
        // The back row fully masked, the next row half masked, the rest free.
        let (pinned, held) = run(&|i| match i / 10 {
            0 => 1.0,
            1 => 0.5,
            _ => 0.0,
        });
        assert_eq!(held, 20);
        assert_eq!(pinned.pinned_count(), 10);
        for i in 0..10 {
            assert_eq!(pinned.x[i], Vec3::new(i as f32 / 9.0 - 0.5, 1.0, -0.5), "hard pins stay exactly");
        }
        let (free, _) = run(&|_| 0.0);
        let drop = |c: &Cloth, i: usize| 1.0 - c.x[i].y;
        assert!(drop(&pinned, 15) < drop(&free, 15) * 0.5, "a half-masked vertex sags less");
        assert!(drop(&pinned, 95) > 0.3, "free vertices still fall, dropped {}", drop(&pinned, 95));
        assert!(pinned.max_speed_now().is_finite());
    }

    #[test]
    fn a_rebuilt_cloth_continues_from_the_carried_state() {
        let (p, t) = grid(8, 8, 0.6, 0.6, Vec3::new(0.0, 1.0, 0.0));
        let mut a = Cloth::new(p.clone(), t.clone(), Preset::Cotton.fabric(), Quality::REALTIME);
        for i in 0..8 {
            a.pin(i, true);
        }
        for _ in 0..20 {
            a.step(1.0 / 60.0);
        }
        let mut b = Cloth::new(p, t, Preset::Cotton.fabric(), Quality::REALTIME);
        for i in 0..8 {
            b.pin(i, true);
        }
        b.set_state(&a.x, &a.v);
        a.step(1.0 / 60.0);
        b.step(1.0 / 60.0);
        let worst = a.x.iter().zip(&b.x).map(|(p, q)| p.distance(*q)).fold(0.0f32, f32::max);
        assert!(worst < 1e-5, "same state, same next step ({worst})");
        // A state of the wrong size is ignored.
        let before = b.x.clone();
        b.set_state(&a.x[..3], &a.v[..3]);
        assert_eq!(b.x, before);
    }
}
