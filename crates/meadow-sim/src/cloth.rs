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
//! - contact with bodies, a ground plane, other cloth and the cloth itself that holds: near
//!   surfaces are pushed apart to the cloth's thickness, and then no vertex, edge or triangle is
//!   let through another on its way through the step (`contact`);
//! - painted pins: a body carries a weight per vertex, and cloth that touches it there is held
//!   by that much and follows the body when it moves.
//!
//! One [`Cloth`] can hold several garments ([`Cloth::append`]), each with its own fabric, so
//! they collide with each other in the same solve.
//!
//! Units are SI (metres, kilograms, seconds) like the add-on's garment presets; callers
//! working at another scale should map into metres first.

use crate::bvh::Bounds;
use crate::collider::{Collider, Contact};
use crate::contact::{self, Pair, Side, Surface};
use glam::Vec3;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::ops::Range;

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
    pub const BALANCED: Quality = Quality { substeps: 4, iterations: 4, self_collision: true, dihedral: true };
    pub const HIGH: Quality = Quality { substeps: 8, iterations: 6, self_collision: true, dihedral: true };
}

/// Bending stiffnesses in the presets are relative: at the presets' areal densities and a
/// 60 fps step, applying them unscaled leaves a cotton overhang as rigid as card. This scale
/// (found by sweeping a 1.6 m cotton square over a 1 m box) lets cotton fall down the sides,
/// denim fold partway and leather flare out stiffly, as the preset labels promise.
const BEND_SCALE: f32 = 400.0;

fn compliance(stiffness: f32) -> f32 {
    if stiffness > 0.0 { 1.0 / stiffness } else { 1e12 }
}

/// Paint at least this strong holds a vertex exactly where it touched.
const FULL_PIN: f32 = 0.95;
/// Paint weaker than this holds nothing.
const LEAST_PIN: f32 = 0.02;
/// How fast surfaces that start too close are eased apart: the whole gap in this many seconds.
const EASE_APART: f32 = 0.05;

/// One garment: its part of the shared arrays and what it is made of.
struct Part {
    verts: Range<usize>,
    tris: Range<usize>,
    edges: Range<usize>,
    shear: Range<usize>,
    hinges: Range<usize>,
    fabric: Fabric,
    self_collision: bool,
    /// How deep inside a body a vertex can start and still find its way out.
    reach: f32,
    /// Mean edge length at rest.
    edge: f32,
    /// The body whose painted weights pin this garment.
    pin_body: Option<usize>,
}

impl Part {
    /// The gap kept between this cloth's own layers: two thicknesses, but less than the mesh
    /// is fine, or neighbours in the flat cloth would push each other away.
    fn gap(&self) -> f32 {
        (2.0 * self.fabric.thickness.max(1e-4)).min(0.5 * self.edge.max(1e-6))
    }
}

struct Body {
    /// Where the body is now.
    collider: Collider,
    /// Its vertices' place in the shared body point list.
    base: usize,
    /// Where it is going during the next `step`, and where it comes from.
    from: Vec<Vec3>,
    to: Option<Vec<Vec3>>,
    /// Painted pin weights, one per vertex, or none.
    pins: Vec<f32>,
    surface: Surface,
    /// No open edges, so "inside" means something at any depth.
    closed: bool,
}

/// A cloth vertex held by a body's painted pins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Held {
    pub body: u32,
    pub tri: u32,
    pub weights: [f32; 3],
    /// Where the vertex is from that point, along the triangle's first edge, across it and out.
    pub offset: Vec3,
    /// The paint's strength there.
    pub strength: f32,
}

/// Pairs found near each other, good for as long as every point stays within its reach.
#[derive(Default)]
struct Near {
    at: Vec<Vec3>,
    reach: Vec<f32>,
    pairs: Vec<Pair>,
    /// Each pair's separation at the start of the substep, while `measured`.
    apart: Vec<f32>,
    measured: bool,
    good: bool,
}

/// A near pair being kept apart during a substep.
struct Active {
    pair: Pair,
    gap: contact::Gap,
    /// Separation to keep.
    keep: f32,
    friction: f32,
    /// How far this substep pushed it apart so far.
    pushed: f32,
}

pub struct Cloth {
    pub x: Vec<Vec3>,
    prev: Vec<Vec3>,
    pub v: Vec<Vec3>,
    rest: Vec<Vec3>,
    tris: Vec<[u32; 3]>,
    inv_mass: Vec<f32>,
    parts: Vec<Part>,
    part_of: Vec<u16>,
    edges: Vec<[u32; 2]>,
    edge_rest: Vec<f32>,
    shear: Vec<[u32; 2]>,
    shear_rest: Vec<f32>,
    hinges: Vec<[u32; 4]>,
    hinge_rest: Vec<f32>,
    pinned: Vec<bool>,
    pin_target: Vec<Vec3>,
    /// Soft pins: after each substep's solve a vertex is pulled this fraction of the way back
    /// to its pin target (0 = free). Hard pins use `pinned` instead.
    pin_weight: Vec<f32>,
    held: Vec<Option<Held>>,
    /// Pinned, or held at full strength: moved by its pin alone.
    fixed: Vec<bool>,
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
    bodies: Vec<Body>,
    /// Every body's points at the start and the end of the substep.
    body_was: Vec<Vec3>,
    body_now: Vec<Vec3>,
    surface: Surface,
    near_self: Near,
    near_bodies: Near,
    /// Vertices that started out inside a body, and are on their way out.
    inside: Vec<bool>,
    /// Vertices of triangles a body started out poking through.
    poked: Vec<bool>,
    poked_tris: Vec<u32>,
    /// Vertices where cloth started out crossing itself.
    tangled: Vec<bool>,
    ready: bool,
    steps: u32,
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

        let lengths = |pairs: &[[u32; 2]]| -> Vec<f32> {
            pairs.iter().map(|p| positions[p[0] as usize].distance(positions[p[1] as usize])).collect()
        };
        let edge_rest = lengths(&edges);
        let shear_rest = lengths(&shear);
        let hinge_rest = hinges.iter().map(|h| hinge_angle(&positions, *h)).collect();
        let edge = edge_rest.iter().sum::<f32>() / edge_rest.len().max(1) as f32;
        let part = Part {
            verts: 0..n,
            tris: 0..triangles.len(),
            edges: 0..edges.len(),
            shear: 0..shear.len(),
            hinges: 0..hinges.len(),
            fabric,
            self_collision: true,
            reach: 0.05,
            edge,
            pin_body: None,
        };
        Self {
            prev: positions.clone(),
            v: vec![Vec3::ZERO; n],
            pin_target: positions.clone(),
            rest: positions.clone(),
            x: positions,
            tris: triangles,
            inv_mass,
            parts: vec![part],
            part_of: vec![0; n],
            edges,
            edge_rest,
            shear,
            shear_rest,
            hinges,
            hinge_rest,
            pinned: vec![false; n],
            pin_weight: vec![0.0; n],
            held: vec![None; n],
            fixed: vec![false; n],
            quality,
            gravity: Vec3::new(0.0, -9.81, 0.0),
            wind: Vec3::ZERO,
            wind_field: Vec::new(),
            air_drag: 0.0,
            air_density: 1.225,
            ground: None,
            up: Vec3::Y,
            max_speed: 40.0,
            bodies: Vec::new(),
            body_was: Vec::new(),
            body_now: Vec::new(),
            surface: Surface::default(),
            near_self: Near::default(),
            near_bodies: Near::default(),
            inside: vec![false; n],
            poked: vec![false; n],
            poked_tris: Vec::new(),
            tangled: vec![false; n],
            ready: false,
            steps: 0,
        }
    }

    /// Add another garment to this one, so the two collide. It keeps its own fabric, pins and
    /// self-collision setting. RETURNS: its part number (the first garment is part 0).
    ///
    /// PRECONDITION: bodies are added after every garment is in.
    pub fn append(&mut self, o: Cloth) -> usize {
        let first = self.parts.len();
        let (v, t, e, s, h) = (self.x.len(), self.tris.len(), self.edges.len(), self.shear.len(), self.hinges.len());
        let up = v as u32;
        self.x.extend(o.x);
        self.prev.extend(o.prev);
        self.v.extend(o.v);
        self.rest.extend(o.rest);
        self.inv_mass.extend(o.inv_mass);
        self.pinned.extend(o.pinned);
        self.pin_target.extend(o.pin_target);
        self.pin_weight.extend(o.pin_weight);
        self.held.extend(o.held);
        self.fixed.extend(o.fixed);
        self.part_of.extend(o.part_of.iter().map(|p| p + first as u16));
        self.tris.extend(o.tris.iter().map(|t| t.map(|i| i + up)));
        self.edges.extend(o.edges.iter().map(|t| t.map(|i| i + up)));
        self.edge_rest.extend(o.edge_rest);
        self.shear.extend(o.shear.iter().map(|t| t.map(|i| i + up)));
        self.shear_rest.extend(o.shear_rest);
        self.hinges.extend(o.hinges.iter().map(|t| t.map(|i| i + up)));
        self.hinge_rest.extend(o.hinge_rest);
        let shift = |r: Range<usize>, by: usize| r.start + by..r.end + by;
        for p in o.parts {
            self.parts.push(Part {
                verts: shift(p.verts, v),
                tris: shift(p.tris, t),
                edges: shift(p.edges, e),
                shear: shift(p.shear, s),
                hinges: shift(p.hinges, h),
                ..p
            });
        }
        self.inside = vec![false; self.x.len()];
        self.poked = self.inside.clone();
        self.tangled = self.inside.clone();
        self.ready = false;
        first
    }

    pub fn part_count(&self) -> usize {
        self.parts.len()
    }

    /// Where garment `part`'s vertices are in `x` and `v`.
    pub fn part_range(&self, part: usize) -> Range<usize> {
        self.parts[part].verts.clone()
    }

    /// The fabric of garment `part`, to change it.
    pub fn fabric_mut(&mut self, part: usize) -> &mut Fabric {
        self.ready = false;
        &mut self.parts[part].fabric
    }

    /// Whether garment `part` collides with itself (it always does with everything else).
    pub fn set_self_collision(&mut self, part: usize, on: bool) {
        self.parts[part].self_collision = on;
        self.near_self.good = false;
    }

    /// How deep inside a body garment `part` may start and still be pushed back out. Callers
    /// working at another scale should size it from the garment's edge length.
    pub fn set_reach(&mut self, part: usize, reach: f32) {
        self.parts[part].reach = reach;
    }

    /// Hold vertex `i` at its current position (weight 1) or release it.
    pub fn pin(&mut self, i: usize, on: bool) {
        self.pinned[i] = on;
        self.fixed[i] = on;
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
            self.fixed[i] = self.pinned[i];
            self.pin_weight[i] = if self.pinned[i] { 0.0 } else { w };
            self.pin_target[i] = self.x[i];
            held += usize::from(w > 0.0);
        }
        held
    }

    /// What painted pins hold now, per vertex.
    pub fn held(&self) -> &[Option<Held>] {
        &self.held
    }

    /// The fastest free vertex's speed after the last step (units per second): a drape has
    /// settled when this stays small.
    pub fn max_speed_now(&self) -> f32 {
        self.v.iter().zip(&self.fixed).filter(|(_, fixed)| !**fixed).map(|(v, _)| v.length()).fold(0.0, f32::max)
    }

    /// Continue garment `part` from another run's positions, velocities and painted holds (same
    /// vertex count), e.g. after the settings or bodies change mid-simulation and the solver is
    /// rebuilt. Pinned vertices stay at their pin targets.
    ///
    /// PRECONDITION: one entry per vertex of the part (`held` may be empty); otherwise nothing
    /// changes. Bodies are in the same order as in the other run.
    pub fn set_state(&mut self, part: usize, x: &[Vec3], v: &[Vec3], held: &[Option<Held>]) {
        let r = self.part_range(part);
        if x.len() != r.len() || v.len() != r.len() {
            return;
        }
        let target = self.parts[part].pin_body;
        for (k, i) in r.enumerate() {
            if self.pinned[i] {
                continue;
            }
            self.x[i] = x[k];
            self.v[i] = v[k];
            let keep = held.get(k).copied().flatten().filter(|h| {
                target == Some(h.body as usize)
                    && self.bodies.get(h.body as usize).is_some_and(|b| (h.tri as usize) < b.collider.tris.len())
            });
            // The paint may have changed since: hold by what it says now.
            self.held[i] = keep.and_then(|h| {
                let strength = self.paint(h.body as usize, h.tri, h.weights);
                (strength >= LEAST_PIN).then_some(Held { strength, ..h })
            });
            self.fixed[i] = self.held[i].is_some_and(|h| h.strength >= FULL_PIN);
        }
        self.prev.copy_from_slice(&self.x);
        self.ready = false;
        // Not a first step any more: only cloth that really touches is caught from here on.
        self.steps = self.steps.max(1);
    }

    /// Remove all bodies.
    pub fn clear_colliders(&mut self) {
        self.bodies.clear();
        self.held.fill(None);
        self.fixed.copy_from_slice(&self.pinned);
        for p in &mut self.parts {
            p.pin_body = None;
        }
        self.ready = false;
    }

    /// Add a body to collide with. RETURNS: its number, or `None` if it has no surface.
    pub fn add_collider(&mut self, collider: Collider) -> Option<usize> {
        if collider.is_empty() {
            return None;
        }
        let from = collider.positions.clone();
        self.bodies.push(Body {
            closed: closed(&collider),
            collider,
            base: 0,
            from,
            to: None,
            pins: Vec::new(),
            surface: Surface::default(),
        });
        self.ready = false;
        Some(self.bodies.len() - 1)
    }

    pub fn body_positions(&self, body: usize) -> &[Vec3] {
        &self.bodies[body].collider.positions
    }

    /// Paint body `body`: 1 holds cloth that touches a vertex there, 0 lets it slide and fall.
    ///
    /// PRECONDITION: one weight per vertex of the body; otherwise it has no pins.
    pub fn set_body_pins(&mut self, body: usize, weights: Vec<f32>) {
        let b = &mut self.bodies[body];
        b.pins = if weights.len() == b.collider.positions.len() { weights } else { Vec::new() };
    }

    /// Garment `part` is pinned by what is painted on `body`.
    pub fn pin_to_body(&mut self, part: usize, body: Option<usize>) {
        self.parts[part].pin_body = body.filter(|b| *b < self.bodies.len());
    }

    /// Move body `body` to `positions` over the next [`Cloth::step`], carrying what is pinned to
    /// it and pushing the rest.
    ///
    /// PRECONDITION: the body's vertex count; otherwise nothing changes.
    pub fn move_body(&mut self, body: usize, positions: Vec<Vec3>) {
        let b = &mut self.bodies[body];
        if positions.len() == b.collider.positions.len() {
            b.from.clone_from(&b.collider.positions);
            b.to = Some(positions);
        }
    }

    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.tris
    }

    fn paint(&self, body: usize, tri: u32, w: [f32; 3]) -> f32 {
        let b = &self.bodies[body];
        if b.pins.is_empty() {
            return 0.0;
        }
        let t = b.collider.tris[tri as usize];
        (0..3).map(|k| b.pins[t[k] as usize] * w[k]).sum::<f32>().clamp(0.0, 1.0)
    }

    /// Get what contacts need ready: the surfaces, and what starts out inside a body or crossed.
    fn prepare(&mut self) {
        let thinnest = self.parts.iter().map(|p| p.fabric.margin).fold(f32::MAX, f32::min);
        // Cloth whose vertices are nearer to each other than this can't let a smooth body
        // through between them.
        let fine = self.edge_rest.iter().fold(0.0, |a: f32, b| a.max(*b)) < 1.5 * thinnest;
        let mut base = 0;
        for b in &mut self.bodies {
            b.base = base;
            base += b.collider.positions.len();
            if b.surface.tris.is_empty() {
                b.surface = body_surface(&b.collider, 1.5 * thinnest, fine);
            }
        }
        self.body_now = self.bodies.iter().flat_map(|b| b.collider.positions.iter().copied()).collect();
        self.body_was.clone_from(&self.body_now);
        self.surface = Surface::new(&self.rest, self.tris.clone(), |_| true, |_, _| true).with_neighbours(self.x.len());
        self.near_self.good = false;
        self.near_bodies.good = false;
        self.find_inside();
        self.find_tangles();
        self.ready = true;
    }

    fn find_inside(&mut self) {
        let (x, parts, part_of, bodies) = (&self.x, &self.parts, &self.part_of, &self.bodies);
        self.inside = (0..x.len())
            .into_par_iter()
            .with_min_len(256)
            .map(|i| {
                let p = &parts[usize::from(part_of[i])];
                bodies.iter().any(|b| {
                    let reach = 4.0 * p.fabric.margin + p.reach;
                    b.collider
                        .closest(x[i], reach)
                        .is_some_and(|c| c.distance < 0.0 && (b.closed || -c.distance < 1.5 * p.fabric.margin))
                })
            })
            .collect();
        let mut tris = FxHashSet::default();
        for b in &self.bodies {
            let (bx, bt) = (&b.collider.positions, &b.collider.tris);
            for (e, _) in contact::mesh_crossings(&self.x, &self.tris, bx, bt) {
                for (t, tri) in self.tris.iter().enumerate() {
                    if tri.contains(&e[0]) && tri.contains(&e[1]) {
                        tris.insert(t as u32);
                    }
                }
            }
            tris.extend(contact::mesh_crossings(bx, bt, &self.x, &self.tris).iter().map(|(_, t)| *t));
        }
        self.poked_tris = tris.into_iter().collect();
        self.poked_tris.sort_unstable();
        self.poked.fill(false);
        for &t in &self.poked_tris {
            for v in self.tris[t as usize] {
                self.poked[v as usize] = true;
            }
        }
    }

    fn find_tangles(&mut self) {
        self.tangled.fill(false);
        if !self.quality.self_collision {
            return;
        }
        for (e, t) in contact::self_crossings(&self.x, &self.tris) {
            for v in e.into_iter().chain(self.tris[t as usize]) {
                self.tangled[v as usize] = true;
            }
        }
    }

    /// Advance by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        if !self.ready {
            self.prepare();
        } else if self.steps.is_multiple_of(8) {
            // What started out crossed is looked at again until it has come apart.
            if self.poked.contains(&true) || self.inside.contains(&true) {
                self.find_inside();
                self.near_bodies.good = false;
            }
            if self.tangled.contains(&true) {
                self.find_tangles();
            }
        }
        self.steps = self.steps.wrapping_add(1);
        let nsub = self.quality.substeps.max(1);
        let h = dt / nsub as f32;
        let mut lam_e = vec![0.0f32; self.edges.len()];
        let mut lam_s = vec![0.0f32; self.shear.len()];
        let mut lam_h = vec![0.0f32; self.hinges.len()];
        for k in 0..nsub {
            self.substep(h, (k + 1) as f32 / nsub as f32, &mut lam_e, &mut lam_s, &mut lam_h);
        }
        for b in &mut self.bodies {
            b.to = None;
        }
    }

    fn substep(&mut self, h: f32, along: f32, lam_e: &mut [f32], lam_s: &mut [f32], lam_h: &mut [f32]) {
        self.integrate(h);
        let touching = self.touch_bodies(h);
        self.hold(&touching);
        self.move_bodies(along);
        self.follow_holds();
        let mut active = self.gather(h);
        let iterations = self.quality.iterations.max(1);
        for it in 0..iterations {
            for p in &self.parts {
                let f = &p.fabric;
                let a_stretch = compliance(f.stretch) / (h * h);
                // Opposite-vertex pairs resist folding as much as shear, so they take the bending
                // stiffness (the add-on's isometric bend); triangle edges already hold shear.
                let a_shear = BEND_SCALE * compliance(f.bend) / (h * h);
                let (x, m, fixed) = (&mut self.x, &self.inv_mass, &self.fixed);
                let e = p.edges.clone();
                distance(x, m, fixed, &self.edges[e.clone()], &self.edge_rest[e.clone()], a_stretch, &mut lam_e[e]);
                let s = p.shear.clone();
                distance(x, m, fixed, &self.shear[s.clone()], &self.shear_rest[s.clone()], a_shear, &mut lam_s[s]);
            }
            if self.quality.dihedral {
                self.dihedral(h, lam_h);
            }
            if it % 2 == 1 || it + 1 == iterations {
                self.keep_apart(&mut active);
            }
        }
        for i in 0..self.x.len() {
            let w = self.pin_weight[i];
            if w > 0.0 {
                self.x[i] = self.x[i].lerp(self.pin_target[i], w);
            }
        }
        self.pull_holds(h);
        self.collide(&touching, h);
        self.keep_apart(&mut active);
        self.rub(&active);
        self.stop_crossings(&touching);
        for i in 0..self.x.len() {
            if self.pinned[i] {
                self.x[i] = self.pin_target[i];
                self.v[i] = Vec3::ZERO;
                continue;
            }
            let damp =
                (1.0 - (self.parts[usize::from(self.part_of[i])].fabric.damping + self.air_drag.max(0.0)) * h).max(0.0);
            let mut v = (self.x[i] - self.prev[i]) / h * damp;
            let s = v.length();
            if self.max_speed > 0.0 && s > self.max_speed {
                v *= self.max_speed / s;
            }
            self.v[i] = v;
        }
    }

    fn integrate(&mut self, h: f32) {
        let force = self.aero();
        self.prev.copy_from_slice(&self.x);
        for i in 0..self.x.len() {
            if self.fixed[i] {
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
        let rho = self.air_density;
        let field = self.wind_field.len() == self.x.len();
        for part in self.parts.iter().filter(|p| p.fabric.drag > 0.0 || p.fabric.lift > 0.0) {
            for t in &self.tris[part.tris.clone()] {
                let [i, j, k] = t.map(|i| i as usize);
                let cr = (self.x[j] - self.x[i]).cross(self.x[k] - self.x[i]);
                let twice = cr.length();
                if twice < 1e-12 {
                    continue;
                }
                let n = cr / twice;
                let area = 0.5 * twice;
                let wind = if field {
                    (self.wind_field[i] + self.wind_field[j] + self.wind_field[k]) / 3.0
                } else {
                    self.wind
                };
                let rel = (self.v[i] + self.v[j] + self.v[k]) / 3.0 - wind;
                let vn = rel.dot(n);
                let tangent = rel - vn * n;
                let force = n * (-0.5 * rho * part.fabric.drag * area * vn.abs() * vn)
                    + tangent * (-0.5 * rho * part.fabric.lift * area * vn.abs());
                for v in [i, j, k] {
                    f[v] += force / 3.0;
                }
            }
        }
        f
    }

    /// Rotation-about-hinge gradient (the add-on's `_solve_dihedral`), Jacobi with 0.3 relaxation.
    fn dihedral(&mut self, step: f32, lam: &mut [f32]) {
        let w = |i: u32| if self.fixed[i as usize] { 0.0 } else { self.inv_mass[i as usize] };
        let x = &self.x;
        let mut dx = vec![Vec3::ZERO; x.len()];
        for part in &self.parts {
            let alpha = BEND_SCALE * compliance((part.fabric.bend * 0.35).max(1e-6)) / (step * step);
            let hinges = &self.hinges[part.hinges.clone()];
            let rest = &self.hinge_rest[part.hinges.clone()];
            let moves: Vec<Option<[Vec3; 4]>> = lam[part.hinges.clone()]
                .par_iter_mut()
                .zip(hinges)
                .zip(rest)
                .with_min_len(2048)
                .map(|((lam, &[i, j, k, l]), rest)| {
                    let (p1, p2, p3, p4) = (x[i as usize], x[j as usize], x[k as usize], x[l as usize]);
                    let e = p2 - p1;
                    let el = e.length();
                    if el < 1e-10 {
                        return None;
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
                        return None;
                    }
                    let (n1, n2) = (n1 / l1, n2 / l2);
                    let phi = n1.cross(n2).dot(axis).atan2(n1.dot(n2).clamp(-1.0, 1.0));
                    let c = wrap_angle(phi - rest);
                    let q3 = -axis.cross(r3p) / r3p.length_squared();
                    let q4 = axis.cross(r4p) / r4p.length_squared();
                    let q1 = -0.5 * (q3 + q4);
                    let wsum = (w(i) + w(j)) * q1.length_squared()
                        + w(k) * q3.length_squared()
                        + w(l) * q4.length_squared()
                        + alpha;
                    if wsum < 1e-12 {
                        return None;
                    }
                    let dl = (-c - alpha * *lam) / wsum;
                    *lam += dl;
                    Some([w(i) * dl * q1, w(j) * dl * q1, w(k) * dl * q3, w(l) * dl * q4])
                })
                .collect();
            for (h, m) in hinges.iter().zip(&moves) {
                if let Some(m) = m {
                    for k in 0..4 {
                        dx[h[k] as usize] += m[k];
                    }
                }
            }
        }
        for (x, d) in self.x.iter_mut().zip(&dx) {
            *x += 0.3 * *d;
        }
    }

    /// The nearest body surface to each vertex at the start of the substep, looked for as far
    /// as the vertex could need it, and how far it looked.
    fn touch_bodies(&self, h: f32) -> Vec<(Option<(u32, Contact)>, f32)> {
        if self.bodies.is_empty() {
            return Vec::new();
        }
        let carried = self
            .bodies
            .iter()
            .filter_map(|b| {
                let to = b.to.as_ref()?;
                Some(b.from.iter().zip(to).map(|(a, b)| a.distance_squared(*b)).fold(0.0, f32::max).sqrt())
            })
            .fold(0.0, f32::max)
            / self.quality.substeps.max(1) as f32;
        let first = self.steps == 1;
        (0..self.x.len())
            .into_par_iter()
            .with_min_len(256)
            .map(|i| {
                let part = &self.parts[usize::from(self.part_of[i])];
                let margin = part.fabric.margin;
                let mut reach =
                    1.5 * margin + (self.x[i] - self.prev[i]).length() + 0.02 * part.edge + carried + h * 1e-3;
                if self.inside[i] {
                    reach = reach.max(4.0 * margin + part.reach);
                } else if first && part.pin_body.is_some() {
                    reach = reach.max(4.0 * margin);
                }
                let mut best: Option<(u32, Contact)> = None;
                for (b, body) in self.bodies.iter().enumerate() {
                    let within = best.map_or(reach, |(_, c)| c.distance.abs());
                    if let Some(c) = body.collider.closest(self.prev[i], within)
                        && best.is_none_or(|(_, o)| c.distance.abs() < o.distance.abs())
                    {
                        best = Some((b as u32, c));
                    }
                }
                (best, reach)
            })
            .collect()
    }

    /// Catch vertices that touch painted parts of their pin body.
    fn hold(&mut self, touching: &[(Option<(u32, Contact)>, f32)]) {
        let first = self.steps == 1;
        for (i, (found, _)) in touching.iter().enumerate() {
            let part = &self.parts[usize::from(self.part_of[i])];
            let Some((b, c)) = found else { continue };
            if part.pin_body != Some(*b as usize) || self.pinned[i] {
                continue;
            }
            // Cloth modelled on the body counts as touching a little further away.
            let stick = part.fabric.margin * if first { 4.0 } else { 1.25 };
            if c.distance.abs() > stick && !self.inside[i] {
                continue;
            }
            if let Some(h) = self.held[i] {
                // Weak paint lets go of where it holds and takes hold further on.
                let at = anchor(&self.bodies[h.body as usize].collider, &h);
                let slip = part.fabric.margin * (1.0 + 40.0 * h.strength * h.strength);
                if h.strength >= FULL_PIN || at.distance(self.prev[i]) < slip {
                    continue;
                }
            }
            let strength = self.paint(*b as usize, c.tri, c.weights);
            self.held[i] = (strength >= LEAST_PIN).then(|| {
                let body = &self.bodies[*b as usize].collider;
                let f = frame(body.corners(c.tri));
                let d = self.prev[i] - c.point;
                let offset = Vec3::new(d.dot(f[0]), d.dot(f[1]), d.dot(f[2]).max(0.0));
                Held { body: *b, tri: c.tri, weights: c.weights, offset, strength }
            });
            self.fixed[i] = self.held[i].is_some_and(|h| h.strength >= FULL_PIN);
        }
    }

    /// Put fully held vertices where their body takes them.
    fn follow_holds(&mut self) {
        for i in 0..self.x.len() {
            if let Some(h) = &self.held[i]
                && self.fixed[i]
                && !self.pinned[i]
            {
                self.x[i] = anchor(&self.bodies[h.body as usize].collider, h);
            }
        }
    }

    /// Pull partly held vertices toward where they are held: a spring whose pace goes from
    /// barely there to nearly fixed as the paint goes from blue to red.
    fn pull_holds(&mut self, h: f32) {
        for i in 0..self.x.len() {
            if let Some(held) = &self.held[i]
                && !self.fixed[i]
            {
                let pace = 3.0 * 60.0f32.powf(held.strength);
                let k = (pace * h) * (pace * h);
                self.x[i] = self.x[i].lerp(anchor(&self.bodies[held.body as usize].collider, held), k / (1.0 + k));
            }
        }
    }

    fn move_bodies(&mut self, along: f32) {
        let mut moved = false;
        for b in &mut self.bodies {
            let base = b.base..b.base + b.collider.positions.len();
            self.body_was[base.clone()].copy_from_slice(&b.collider.positions);
            if let Some(to) = &b.to {
                let now: Vec<Vec3> = b.from.iter().zip(to).map(|(a, c)| a.lerp(*c, along)).collect();
                b.collider.set_positions(&now);
                self.body_now[base].copy_from_slice(&now);
                moved = true;
            }
        }
        if !moved {
            // `body_was` caught up with `body_now` above.
            debug_assert_eq!(self.body_was.len(), self.body_now.len());
        }
    }

    fn was(&self, i: u32) -> Vec3 {
        let i = i as usize;
        if i < self.x.len() { self.prev[i] } else { self.body_was[i - self.x.len()] }
    }

    fn now(&self, i: u32) -> Vec3 {
        let i = i as usize;
        if i < self.x.len() { self.x[i] } else { self.body_now[i - self.x.len()] }
    }

    fn mobility(&self, i: u32) -> f32 {
        let i = i as usize;
        if i < self.x.len() && !self.fixed[i] { self.inv_mass[i] } else { 0.0 }
    }

    /// Whether the self-collision list still holds every pair that could meet.
    fn self_list_good(&self) -> bool {
        let n = &self.near_self;
        if !n.good {
            return false;
        }
        let from = mean_of(&n.at);
        let (drift, before) = (mean_of(&self.x) - from, mean_of(&self.prev) - from);
        (0..self.x.len()).into_par_iter().with_min_len(2048).all(|i| {
            let r = n.reach[i] * n.reach[i];
            (self.x[i] - n.at[i] - drift).length_squared() <= r
                && (self.prev[i] - n.at[i] - before).length_squared() <= r
        })
    }

    fn find_self_pairs(&mut self) {
        if self.self_list_good() {
            return;
        }
        let drift = mean_of(&self.x) - mean_of(&self.prev);
        let reach: Vec<f32> = (0..self.x.len())
            .map(|i| {
                let e = self.parts[usize::from(self.part_of[i])].edge;
                0.15 * e + 2.0 * (self.x[i] - self.prev[i] - drift).length()
            })
            .collect();
        let near = self.parts.iter().map(Part::gap).fold(0.0, f32::max);
        // The list is centred on where the vertices are now, so `prev` is in reach too.
        let at = self.x.clone();
        let boxes = self.surface.fit(&at, &reach);
        let (parts, tris, part_of) = (&self.parts, &self.tris, &self.part_of);
        let own = parts.iter().map(|p| p.self_collision).collect::<Vec<_>>();
        let part = |t: u32| usize::from(part_of[tris[t as usize][0] as usize]);
        let side = Side { surface: &self.surface, boxes: &boxes, x: &at, reach: &reach, offset: 0 };
        let pairs = if own.len() == 1 && !own[0] {
            Vec::new()
        } else {
            let calm = self.surface.calm(&at, &reach);
            contact::self_pairs(&side, near, |a, b| {
                !self.surface.flat(&calm, a, b) && (part(a) != part(b) || own[part(a)])
            })
        };
        self.near_self = Near { at, reach, pairs, good: true, ..Default::default() };
    }

    fn body_list_good(&self) -> bool {
        let n = &self.near_bodies;
        let cloth = self.x.len();
        n.good
            && n.at.len() == cloth + self.body_now.len()
            && (0..n.at.len()).into_par_iter().with_min_len(2048).all(|i| {
                let r = n.reach[i] * n.reach[i];
                let j = i as u32;
                self.now(j).distance_squared(n.at[i]) <= r && self.was(j).distance_squared(n.at[i]) <= r
            })
    }

    fn find_body_pairs(&mut self) {
        if self.bodies.is_empty() || self.body_list_good() {
            return;
        }
        let n = self.x.len();
        // Centred on the middle of each point's way, so a body moving fast needs no more reach
        // than half of it.
        let count = n + self.body_now.len();
        let at: Vec<Vec3> = (0..count as u32).map(|i| self.now(i).midpoint(self.was(i))).collect();
        let reach: Vec<f32> = (0..count)
            .map(|i| {
                let j = i as u32;
                let e = if i < n { self.parts[usize::from(self.part_of[i])].edge } else { 0.0 };
                0.15 * e + 0.55 * self.now(j).distance(self.was(j)) + 1e-6
            })
            .collect();
        let near = self.parts.iter().map(|p| p.fabric.margin).fold(0.0, f32::max);
        let boxes = self.surface.fit(&at[..n], &reach[..n]);
        // The tree now fits these reaches, not the self list's; that list is already made.
        let cloth = Side { surface: &self.surface, boxes: &boxes, x: &at[..n], reach: &reach[..n], offset: 0 };
        let mut pairs = Vec::new();
        for b in &mut self.bodies {
            let r = n + b.base..n + b.base + b.collider.positions.len();
            let boxes = b.surface.fit(&at[r.clone()], &reach[r.clone()]);
            let side = Side {
                surface: &b.surface,
                boxes: &boxes,
                x: &at[r.clone()],
                reach: &reach[r.clone()],
                offset: r.start as u32,
            };
            pairs.extend(contact::body_pairs(&cloth, &side, near));
        }
        self.near_bodies = Near { at, reach, pairs, good: true, ..Default::default() };
    }

    /// Whether a pair is left alone: cloth that started out crossed has to be able to come apart.
    fn let_through(&self, p: &Pair) -> bool {
        let n = self.x.len() as u32;
        let (a, b) = if p.edges { p.v.split_at(2) } else { p.v.split_at(1) };
        if p.v.iter().any(|&i| i >= n) {
            return p.v.iter().any(|&i| i < n && (self.poked[i as usize] || self.inside[i as usize]));
        }
        a.iter().any(|&i| self.tangled[i as usize]) && b.iter().any(|&i| self.tangled[i as usize])
    }

    /// The separation to keep for a pair of cloth parts, and its friction.
    fn spacing(&self, p: &Pair) -> (f32, f32) {
        let n = self.x.len();
        let part = |i: u32| &self.parts[usize::from(self.part_of[i as usize])];
        // A body vertex comes first in its pair, a body edge second.
        let cloth = p.v.iter().copied().find(|&i| (i as usize) < n).unwrap_or(0);
        if p.v.iter().any(|&i| i as usize >= n) {
            let f = &part(cloth).fabric;
            return (f.margin, f.friction);
        }
        let (a, b) = (part(p.v[0]), part(p.v[2]));
        let friction = 0.5 * (a.fabric.friction + b.fabric.friction);
        if self.part_of[p.v[0] as usize] != self.part_of[p.v[2] as usize] {
            return (0.5 * (a.gap() + b.gap()), friction);
        }
        // Layers modelled nearer than that stay as near as they were made.
        let rest = contact::separation(p.edges, &p.v.map(|i| self.rest[i as usize]));
        (a.gap().min(0.95 * rest), friction)
    }

    /// The near pairs to keep apart in this substep.
    fn gather(&mut self, h: f32) -> Vec<Active> {
        if self.quality.self_collision {
            self.find_self_pairs();
        }
        self.find_body_pairs();
        let widest = self.parts.iter().map(|p| p.gap().max(p.fabric.margin)).fold(0.0, f32::max);
        let this = &*self;
        let look = |p: &Pair| -> (f32, Option<Active>) {
            let was = p.v.map(|i| this.was(i));
            let Some(gap) = contact::gap(p.edges, &was) else { return (0.0, None) };
            let apart = gap.distance;
            if apart > 3.0 * widest {
                return (apart, None);
            }
            let (keep, friction) = this.spacing(p);
            let closing: f32 =
                (0..4).map(|k| gap.weights[k] * (this.now(p.v[k]) - was[k]).dot(gap.normal)).sum::<f32>().min(0.0);
            if apart + 2.0 * closing > 1.15 * keep || this.let_through(p) {
                return (apart, None);
            }
            // Ease apart what is too near instead of throwing it.
            let keep = keep.min(apart + keep * h / EASE_APART);
            (apart, Some(Active { pair: *p, gap, keep, friction, pushed: 0.0 }))
        };
        let measure = |list: &Near, on: bool| -> (Vec<f32>, Vec<Active>) {
            if !on {
                return (Vec::new(), Vec::new());
            }
            let chunks: Vec<(Vec<f32>, Vec<Active>)> = list
                .pairs
                .par_chunks(2048)
                .map(|pairs| {
                    let (mut apart, mut active) = (Vec::with_capacity(pairs.len()), Vec::new());
                    for p in pairs {
                        let (d, a) = look(p);
                        apart.push(d);
                        active.extend(a);
                    }
                    (apart, active)
                })
                .collect();
            let (mut apart, mut active) = (Vec::with_capacity(list.pairs.len()), Vec::new());
            for (d, a) in chunks {
                apart.extend(d);
                active.extend(a);
            }
            (apart, active)
        };
        let own = measure(&self.near_self, self.quality.self_collision);
        let others = measure(&self.near_bodies, true);
        self.near_self.apart = own.0;
        self.near_self.measured = self.quality.self_collision;
        self.near_bodies.apart = others.0;
        self.near_bodies.measured = true;
        let mut out = own.1;
        out.extend(others.1);
        out
    }

    /// Push near pairs back to the separation they keep.
    fn keep_apart(&mut self, active: &mut [Active]) {
        for a in active {
            let v = a.pair.v;
            let w = &a.gap.weights;
            let c: f32 = (0..4).map(|k| w[k] * self.now(v[k]).dot(a.gap.normal)).sum::<f32>() - a.keep;
            if c >= 0.0 {
                continue;
            }
            let m: [f32; 4] = std::array::from_fn(|k| self.mobility(v[k]));
            let sum: f32 = (0..4).map(|k| m[k] * w[k] * w[k]).sum();
            if sum <= 1e-12 {
                continue;
            }
            for k in 0..4 {
                if m[k] > 0.0 {
                    self.x[v[k] as usize] += a.gap.normal * (-c * m[k] * w[k] / sum);
                }
            }
            a.pushed -= c;
        }
    }

    /// Coulomb friction between cloth layers: what pushed them apart limits how much of their
    /// sliding is held back.
    fn rub(&mut self, active: &[Active]) {
        for a in active.iter().filter(|a| a.pushed > 0.0 && a.friction > 0.0) {
            let v = a.pair.v;
            let w = &a.gap.weights;
            let slide: Vec3 = (0..4).map(|k| (self.now(v[k]) - self.was(v[k])) * w[k]).sum();
            let slide = slide - slide.dot(a.gap.normal) * a.gap.normal;
            let far = slide.length();
            let m: [f32; 4] = std::array::from_fn(|k| self.mobility(v[k]));
            let sum: f32 = (0..4).map(|k| m[k] * w[k] * w[k]).sum();
            if far <= 1e-9 || sum <= 1e-12 {
                continue;
            }
            let back = slide * ((steepness(a.friction) * a.pushed).min(far) / far);
            for k in 0..4 {
                if m[k] > 0.0 {
                    self.x[v[k] as usize] -= back * (m[k] * w[k] / sum);
                }
            }
        }
    }

    /// Keep vertices off the ground and the bodies, with friction.
    fn collide(&mut self, touching: &[(Option<(u32, Contact)>, f32)], h: f32) {
        for i in 0..self.x.len() {
            if self.fixed[i] {
                continue;
            }
            let part = &self.parts[usize::from(self.part_of[i])];
            let margin = part.fabric.margin;
            let grip = part.fabric.friction.clamp(0.0, 1.0);
            if let Some(g) = self.ground {
                let height = self.x[i].dot(self.up);
                if height < g + margin {
                    self.x[i] += self.up * (g + margin - height);
                    // Friction: hold back the tangential motion of this substep.
                    let step = self.x[i] - self.prev[i];
                    let tangential = step - step.dot(self.up) * self.up;
                    self.x[i] -= tangential * stick(grip, g + margin - height, tangential.length());
                }
            }
            let Some((Some((b, c)), _)) = touching.get(i) else { continue };
            let body = &self.bodies[*b as usize].collider;
            let painted = part.pin_body == Some(*b as usize);
            if self.inside[i] {
                // On its way out: by the nearest side, a little at a time.
                if let Some(c) = body.closest(self.x[i], 4.0 * margin + part.reach)
                    && c.distance < margin
                {
                    let ease = (margin + part.reach) * h / EASE_APART;
                    self.x[i] += c.normal * (margin - c.distance).min(ease);
                    if c.distance > 0.0 {
                        self.inside[i] = false;
                    }
                }
                continue;
            }
            let at = body.at(c.tri, c.weights);
            let carried = at - c.point;
            // The vertex is outside at the start of the substep: stay on that side of the
            // surface it was nearest to, then clear of whatever it is nearest to now.
            let normal = if c.distance >= 0.0 { c.normal } else { -c.normal };
            let ease = margin * h / EASE_APART;
            let keep = margin.min(c.distance.abs() + ease);
            let short = keep - (self.x[i] - at).dot(normal);
            let mut hit = (short > 0.0).then_some((normal, short));
            if short > 0.0 {
                self.x[i] += normal * short;
            }
            if let Some(d) = body.closest(self.x[i], margin)
                && d.tri != c.tri
                && (d.distance >= 0.0) == (c.distance >= 0.0)
                && d.distance.abs() < keep
            {
                let n = if d.distance >= 0.0 { d.normal } else { -d.normal };
                let more = keep - d.distance.abs();
                self.x[i] += n * more;
                hit = Some((n, short.max(0.0) + more));
            }
            if let Some((n, push)) = hit {
                let grip = if painted {
                    let paint = self.paint(*b as usize, c.tri, c.weights);
                    grip + (1.0 - grip) * paint
                } else {
                    grip
                };
                let step = self.x[i] - self.prev[i] - carried;
                let tangential = step - step.dot(n) * n;
                self.x[i] -= tangential * stick(grip, push, tangential.length());
            }
        }
        // Triangles a body started out poking through: lift them off by a few points inside.
        for &t in &self.poked_tris {
            let t = self.tris[t as usize];
            let part = &self.parts[usize::from(self.part_of[t[0] as usize])];
            let margin = part.fabric.margin;
            let ease = (margin + part.reach) * h / EASE_APART;
            for w in [[0.34, 0.33, 0.33], [0.5, 0.5, 0.0], [0.0, 0.5, 0.5], [0.5, 0.0, 0.5]] {
                let p: Vec3 = (0..3).map(|k| self.x[t[k] as usize] * w[k]).sum();
                for b in &self.bodies {
                    if let Some(c) = b.collider.closest(p, 4.0 * margin + part.reach)
                        && c.distance < margin
                    {
                        for v in t.map(|v| v as usize) {
                            if !self.fixed[v] {
                                self.x[v] += c.normal * (margin - c.distance).min(ease) * 0.5;
                            }
                        }
                    }
                }
            }
        }
    }

    /// Follow every pair from where it was to where the solve put it, and don't let any go
    /// through each other: push apart those that would touch, and move together those that
    /// still would.
    fn stop_crossings(&mut self, touching: &[(Option<(u32, Contact)>, f32)]) {
        const PUSHES: usize = 6;
        const ROUNDS: usize = 60;
        // The solve can take a vertex further than the lists were made for.
        if self.quality.self_collision {
            self.find_self_pairs();
        }
        self.find_body_pairs();
        let n = self.x.len();
        let mut changed: Option<Vec<bool>> = None;
        let mut zones = Zones::new(n);
        for round in 0..ROUNDS {
            let hits = self.find_hits(touching, changed.as_deref());
            if hits.is_empty() {
                return;
            }
            let mut touched = vec![false; n];
            // Whatever is done about a pair, look at it again.
            for &i in hits.iter().flat_map(|(p, _, _)| &p.v) {
                if self.mobility(i) > 0.0 {
                    touched[i as usize] = true;
                }
            }
            if round < PUSHES {
                for (p, t, g) in &hits {
                    let w = &g.weights;
                    let c: f32 =
                        (0..4).map(|k| w[k] * (self.now(p.v[k]) - self.was(p.v[k])).dot(g.normal)).sum::<f32>();
                    let m: [f32; 4] = std::array::from_fn(|k| self.mobility(p.v[k]));
                    let sum: f32 = (0..4).map(|k| m[k] * w[k] * w[k]).sum();
                    let undo = -c * (1.05 - t);
                    if undo <= 0.0 || sum <= 1e-12 {
                        continue;
                    }
                    for k in 0..4 {
                        if m[k] > 0.0 {
                            self.x[p.v[k] as usize] += g.normal * (undo * m[k] * w[k] / sum);
                        }
                    }
                }
            } else {
                for (p, _, _) in &hits {
                    let mut root = None;
                    for &i in &p.v {
                        if self.mobility(i) > 0.0 {
                            root = Some(match root {
                                Some(r) => zones.join(r, i),
                                None => zones.find(i),
                            });
                        }
                    }
                    if let Some(r) = root {
                        for &i in &p.v {
                            if self.mobility(i) <= 0.0 {
                                zones.take(r, self.now(i) - self.was(i));
                            }
                        }
                    }
                }
                self.move_zones(&mut zones, &mut touched);
            }
            if round + 1 == ROUNDS {
                // Never seen in practice: what still meets stays where it was.
                for (p, _, _) in &hits {
                    for &i in &p.v {
                        if self.mobility(i) > 0.0 {
                            self.x[i as usize] = self.prev[i as usize];
                        }
                    }
                }
            }
            changed = Some(touched);
        }
    }

    /// Give every zone of vertices one displacement: its mean, or what a body or pin in it does.
    fn move_zones(&mut self, zones: &mut Zones, touched: &mut [bool]) {
        let mut sums: FxHashMap<u32, (Vec3, f32)> = FxHashMap::default();
        let members: Vec<u32> = zones.members.clone();
        for &i in &members {
            let r = zones.find(i);
            let m = 1.0 / self.inv_mass[i as usize].max(1e-12);
            let s = sums.entry(r).or_insert((Vec3::ZERO, 0.0));
            s.0 += (self.x[i as usize] - self.prev[i as usize]) * m;
            s.1 += m;
        }
        for &i in &members {
            let r = zones.find(i);
            let d = zones.taken.get(&r).copied().unwrap_or_else(|| {
                let (d, m) = sums[&r];
                d / m
            });
            let to = self.prev[i as usize] + d;
            if to != self.x[i as usize] {
                self.x[i as usize] = to;
                touched[i as usize] = true;
            }
        }
    }

    /// Pairs whose sides would meet on the way through the substep (only those with a `changed`
    /// vertex, if given).
    fn find_hits(
        &self,
        touching: &[(Option<(u32, Contact)>, f32)],
        changed: Option<&[bool]>,
    ) -> Vec<(Pair, f32, contact::Gap)> {
        let n = self.x.len();
        let check = |p: &Pair, known: Option<f32>| -> Option<(Pair, f32, contact::Gap)> {
            if changed.is_some_and(|c| !p.v.iter().any(|&i| (i as usize) < n && c[i as usize])) {
                return None;
            }
            let was = p.v.map(|i| self.was(i));
            let d: [Vec3; 4] = std::array::from_fn(|k| self.now(p.v[k]) - was[k]);
            let part = &self.parts[usize::from(self.part_of[*p.v.iter().find(|&&i| (i as usize) < n)? as usize])];
            let (t, g) = contact::impact(p.edges, &was, &d, 0.1 * part.gap(), known)?;
            (!self.let_through(p)).then_some((*p, t, g))
        };
        let look = |list: &Near| -> Vec<_> {
            let pairs = list.pairs.par_iter().enumerate().with_min_len(2048);
            pairs.filter_map(|(i, p)| check(p, list.measured.then(|| list.apart[i]))).collect()
        };
        let mut hits = if self.quality.self_collision { look(&self.near_self) } else { Vec::new() };
        hits.extend(look(&self.near_bodies));
        if touching.is_empty() {
            return hits;
        }
        let through: Vec<Vec<Pair>> = (0..n)
            .into_par_iter()
            .with_min_len(512)
            .filter_map(|i| {
                if self.fixed[i] || self.inside[i] || self.poked[i] || changed.is_some_and(|c| !c[i]) {
                    return None;
                }
                let (found, looked) = &touching[i];
                let clear = found.map_or(*looked, |(_, c)| c.distance.abs());
                let path = self.x[i] - self.prev[i];
                let mut out = Vec::new();
                for b in &self.bodies {
                    let moves = b.to.is_some();
                    if !moves && path.length() < 0.89 * clear {
                        continue;
                    }
                    let area = Bounds::of(&[self.prev[i], self.x[i]]).grown(0.02 * clear.max(1e-5));
                    let base = (n + b.base) as u32;
                    if moves {
                        // The collider is where the body is now; look around where it was too.
                        let far = b.from.first().map_or(0.0, |_| self.body_step(b));
                        b.collider.triangles_near(&area.grown(far), |t| {
                            let [x, y, z] = b.collider.tris[t as usize].map(|v| v + base);
                            out.push(Pair { v: [i as u32, x, y, z], edges: false });
                        });
                    } else {
                        b.collider.triangles_near(&area, |t| {
                            let [x, y, z] = b.collider.tris[t as usize].map(|v| v + base);
                            out.push(Pair { v: [i as u32, x, y, z], edges: false });
                        });
                    }
                }
                (!out.is_empty()).then_some(out)
            })
            .collect();
        hits.extend(through.iter().flatten().filter_map(|p| check(p, None)));
        hits
    }

    /// The furthest any point of a moving body goes in this substep.
    fn body_step(&self, b: &Body) -> f32 {
        let r = b.base..b.base + b.collider.positions.len();
        self.body_was[r.clone()]
            .iter()
            .zip(&self.body_now[r])
            .map(|(a, b)| a.distance_squared(*b))
            .fold(0.0, f32::max)
            .sqrt()
    }

    /// Largest relative edge stretch, for diagnostics and tests.
    pub fn max_stretch(&self) -> f32 {
        self.edges
            .iter()
            .zip(&self.edge_rest)
            .map(|(e, &r)| {
                let l = self.x[e[0] as usize].distance(self.x[e[1] as usize]);
                (l - r).abs() / r.max(1e-9)
            })
            .fold(0.0, f32::max)
    }
}

/// Vertices that move together for a substep.
struct Zones {
    parent: Vec<u32>,
    members: Vec<u32>,
    listed: Vec<bool>,
    /// Zones that go where a body or a pin goes.
    taken: FxHashMap<u32, Vec3>,
}

impl Zones {
    fn new(n: usize) -> Self {
        Self { parent: Vec::new(), members: Vec::new(), listed: vec![false; n], taken: FxHashMap::default() }
    }

    fn find(&mut self, i: u32) -> u32 {
        if self.parent.is_empty() {
            self.parent = (0..self.listed.len() as u32).collect();
        }
        if !std::mem::replace(&mut self.listed[i as usize], true) {
            self.members.push(i);
        }
        let mut r = i;
        while self.parent[r as usize] != r {
            let up = self.parent[self.parent[r as usize] as usize];
            self.parent[r as usize] = up;
            r = up;
        }
        r
    }

    fn join(&mut self, a: u32, b: u32) -> u32 {
        let (a, b) = (self.find(a), self.find(b));
        let (r, o) = (a.min(b), a.max(b));
        if r != o {
            self.parent[o as usize] = r;
            if let Some(d) = self.taken.remove(&o) {
                self.taken.entry(r).or_insert(d);
            }
        }
        r
    }

    fn take(&mut self, zone: u32, d: Vec3) {
        let r = self.find(zone);
        self.taken.entry(r).or_insert(d);
    }
}

fn mean_of(x: &[Vec3]) -> Vec3 {
    // In doubles: thousands of points added in singles drift.
    let s = x.iter().fold(glam::DVec3::ZERO, |s, p| s + p.as_dvec3());
    (s / x.len().max(1) as f64).as_vec3()
}

/// A triangle's own axes: along its first edge, across it and out.
fn frame([a, b, c]: [Vec3; 3]) -> [Vec3; 3] {
    let t = (b - a).normalize_or(Vec3::X);
    let n = (b - a).cross(c - a).normalize_or(Vec3::Y);
    [t, n.cross(t), n]
}

/// Where a held vertex is held, with the body where it is now.
fn anchor(body: &Collider, h: &Held) -> Vec3 {
    let f = frame(body.corners(h.tri));
    body.at(h.tri, h.weights) + f[0] * h.offset.x + f[1] * h.offset.y + f[2] * h.offset.z
}

/// Whether every edge of the body has two sides, counting points in the same place as one.
fn closed(c: &Collider) -> bool {
    let mut place: FxHashMap<[u32; 3], u32> = FxHashMap::default();
    let ids: Vec<u32> = c
        .positions
        .iter()
        .enumerate()
        .map(|(i, p)| *place.entry((*p + 0.0).to_array().map(f32::to_bits)).or_insert(i as u32))
        .collect();
    let mut edges: FxHashMap<(u32, u32), u32> = FxHashMap::default();
    for t in &c.tris {
        for k in 0..3 {
            let (a, b) = (ids[t[k] as usize], ids[t[(k + 1) % 3] as usize]);
            if a != b {
                *edges.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
    }
    edges.values().all(|&n| n >= 2)
}

/// A body's surface for the edge and vertex search. Short edges on smooth parts are left out:
/// their ends already keep cloth away, nearer to each other than the gap that is kept. With
/// `fine` cloth the smooth parts' vertices are left out too, for the same reason.
fn body_surface(c: &Collider, short: f32, fine: bool) -> Surface {
    let mut normals: FxHashMap<(u32, u32), (Vec3, bool)> = FxHashMap::default();
    for t in &c.tris {
        let n = frame(t.map(|i| c.positions[i as usize]))[2];
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            normals.entry((a.min(b), a.max(b))).and_modify(|e| e.1 = e.0.dot(n) < 0.8).or_insert((n, true));
        }
    }
    let wanted = |a: u32, b: u32| {
        c.positions[a as usize].distance(c.positions[b as usize]) > short || normals[&(a.min(b), a.max(b))].1
    };
    let mut corner = vec![!fine; c.positions.len()];
    for &(a, b) in normals.keys() {
        if wanted(a, b) {
            corner[a as usize] = true;
            corner[b as usize] = true;
        }
    }
    Surface::new(&c.positions, c.tris.clone(), |v| corner[v as usize], wanted)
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

/// The friction coefficient of a fabric whose friction setting is `friction`: 0 slides freely,
/// 1 never slips.
fn steepness(friction: f32) -> f32 {
    let f = friction.clamp(0.0, 1.0);
    f / (1.0 - f).max(1e-4)
}

/// The share of a vertex's slide along a surface that friction takes away: all of it while the
/// surface pushes back hard enough to hold it (Coulomb's law, on positions: Macklin et al.,
/// "Unified Particle Physics for Real-Time Applications", ACM TOG 2014), else at least `grip`.
fn stick(grip: f32, push: f32, slide: f32) -> f32 {
    if slide <= 1e-12 { 1.0 } else { (steepness(grip) * push / slide).clamp(grip, 1.0) }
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
        cloth.add_collider(Collider::new(&b, &faces));
        cloth.ground = Some(0.0);
        for _ in 0..180 {
            cloth.step(1.0 / 60.0);
        }
        let centre = cloth.x[10 * 20 + 10];
        assert!(centre.y > 0.99 && centre.y < 1.05, "centre rests on the top, y {}", centre.y);
        let corner = cloth.x[0];
        assert!(corner.y < 0.9, "corners fold down over the sides, y {}", corner.y);
        let edge = cloth.x[10];
        assert!(edge.y < 0.85, "edges hang down the sides, y {}", edge.y);
        // The first row past the rim stands off by up to one square: the rim can't cut through it.
        assert!(edge.z.abs() < 0.7, "and close to the box, z {}", edge.z);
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
            c.fabric_mut(0).drag = 0.0;
            c.fabric_mut(0).lift = 0.0;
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
        Collider::new(&p, &[[0, 2, 1], [0, 3, 2]])
    }

    /// Cloth over a ball hangs down all round, balanced: friction has to keep it from creeping
    /// off to one side.
    #[test]
    fn a_sheet_over_a_ball_stays_on_it() {
        for friction in [0.25, 0.6] {
            let (x, t) = grid(30, 30, 2.0, 2.0, Vec3::new(0.01, 0.8, 0.005));
            let mut fabric = Preset::Cotton.fabric();
            fabric.friction = friction;
            fabric.margin = 0.028;
            fabric.thickness = 0.014;
            let mut c = Cloth::new(x, t, fabric, Quality::BALANCED);
            let (bx, bt) = ball(0.6, 14, 28);
            c.add_collider(Collider::new(&bx, &bt));
            let middle = |c: &Cloth| c.x.iter().sum::<Vec3>() / c.x.len() as f32;
            for _ in 0..200 {
                c.step(1.0 / 60.0);
            }
            let at = middle(&c);
            assert!(at.x.hypot(at.z) < 0.05 && at.y > 0.0, "friction {friction}: slid to {at}");
        }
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
        b.set_state(0, &a.x, &a.v, &[]);
        a.step(1.0 / 60.0);
        b.step(1.0 / 60.0);
        let worst = a.x.iter().zip(&b.x).map(|(p, q)| p.distance(*q)).fold(0.0f32, f32::max);
        assert!(worst < 1e-5, "same state, same next step ({worst})");
        // A state of the wrong size is ignored.
        let before = b.x.clone();
        b.set_state(0, &a.x[..3], &a.v[..3], &[]);
        assert_eq!(b.x, before);
    }

    fn ball(r: f32, rings: usize, around: usize) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let mut p = vec![Vec3::Y * r];
        for j in 1..rings {
            let (s, c) = (j as f32 / rings as f32 * std::f32::consts::PI).sin_cos();
            for i in 0..around {
                let (a, b) = (i as f32 / around as f32 * std::f32::consts::TAU).sin_cos();
                p.push(Vec3::new(s * b, c, s * a) * r);
            }
        }
        p.push(Vec3::NEG_Y * r);
        let last = p.len() as u32 - 1;
        let at = |j: usize, i: usize| (1 + (j - 1) * around + i % around) as u32;
        let mut t = Vec::new();
        for i in 0..around {
            t.push([0, at(1, i + 1), at(1, i)]);
            t.push([last, at(rings - 1, i), at(rings - 1, i + 1)]);
            for j in 1..rings - 1 {
                t.push([at(j, i), at(j, i + 1), at(j + 1, i + 1)]);
                t.push([at(j, i), at(j + 1, i + 1), at(j + 1, i)]);
            }
        }
        (p, t)
    }

    fn crossings(c: &Cloth, bodies: &[(usize, &[[u32; 3]])]) -> usize {
        let mut n = contact::self_crossings(&c.x, c.triangles()).len();
        for (b, t) in bodies {
            n += contact::mesh_crossings(&c.x, c.triangles(), c.body_positions(*b), t).len();
            n += contact::mesh_crossings(c.body_positions(*b), t, &c.x, c.triangles()).len();
        }
        n
    }

    fn thick(margin: f32) -> Fabric {
        Fabric { margin, thickness: margin * 0.5, ..Preset::Cotton.fabric() }
    }

    #[test]
    fn a_ball_of_cloth_collapses_without_going_through_itself_or_the_thin_board_under_it() {
        let (p, t) = ball(0.5, 16, 28);
        let mut c = Cloth::new(p.iter().map(|p| *p + Vec3::Y * 0.6).collect(), t, thick(0.012), Quality::BALANCED);
        // A board much thinner than the cloth's squares, so a corner or a rim could slip through.
        let board: Vec<Vec3> = (0..8)
            .map(|i| {
                let s = |b: usize| if i & (1 << b) == 0 { -1.0 } else { 1.0 };
                Vec3::new(0.4 * s(0), 0.01 * s(1), 0.4 * s(2))
            })
            .collect();
        let faces = [
            [2, 6, 7],
            [2, 7, 3],
            [0, 5, 4],
            [0, 1, 5],
            [0, 4, 6],
            [0, 6, 2],
            [1, 3, 7],
            [1, 7, 5],
            [0, 2, 3],
            [0, 3, 1],
            [4, 5, 7],
            [4, 7, 6],
        ];
        let b = c.add_collider(Collider::new(&board, &faces)).unwrap();
        c.ground = Some(-0.3);
        for k in 0..70 {
            c.step(1.0 / 60.0);
            assert_eq!(crossings(&c, &[(b, &faces)]), 0, "step {k}");
        }
        let high = c.x.iter().map(|p| p.y).fold(f32::MIN, f32::max);
        assert!(high < 0.85, "the ball has collapsed, top at {high}");
        assert!(c.x[c.x.len() - 1].y > 0.0, "its bottom rests on the board");
        assert!(c.max_stretch() < 0.6, "and isn't torn apart, stretch {}", c.max_stretch());
    }

    #[test]
    fn two_garments_and_a_folded_strip_stay_apart() {
        // A long strip dropped on its end folds over itself; a second sheet lands on top.
        let (p, t) = grid(8, 26, 0.3, 1.0, Vec3::ZERO);
        let up = p.iter().map(|p| Vec3::new(p.x, p.z + 0.52, 0.04 * (p.z * 7.0).sin())).collect();
        let mut c = Cloth::new(up, t, thick(0.012), Quality::BALANCED);
        let (p, t) = grid(10, 10, 0.5, 0.5, Vec3::new(0.0, 1.15, 0.0));
        let second = c.append(Cloth::new(p, t, thick(0.02), Quality::BALANCED));
        assert_eq!((second, c.part_count(), c.part_range(second).len()), (1, 2, 100));
        c.ground = Some(0.0);
        for k in 0..75 {
            c.step(1.0 / 60.0);
            assert_eq!(crossings(&c, &[]), 0, "step {k}");
        }
        assert!(c.x[..8 * 26].iter().all(|p| p.y < 0.6), "the strip has folded up");
    }

    #[test]
    fn painted_pins_hold_what_lands_on_red_fade_out_and_let_the_rest_fall() {
        let (bp, bt) = ball(0.5, 20, 32);
        let drop = |paint: bool| {
            let (p, t) = grid(24, 24, 1.3, 1.3, Vec3::new(0.12, 0.56, 0.0));
            let mut fabric = thick(0.01);
            fabric.friction = 0.02;
            let mut c = Cloth::new(p, t, fabric, Quality::BALANCED);
            c.gravity = Vec3::new(6.0, -9.0, 0.0);
            let b = c.add_collider(Collider::new(&bp, &bt)).unwrap();
            if paint {
                // Red on top, fading to nothing further down.
                c.set_body_pins(b, bp.iter().map(|p| ((p.y - 0.3) / 0.15).clamp(0.0, 1.0)).collect());
                c.pin_to_body(0, Some(b));
            }
            for _ in 0..60 {
                c.step(1.0 / 60.0);
            }
            assert_eq!(crossings(&c, &[(b, &bt)]), 0);
            c
        };
        let (free, held) = (drop(false), drop(true));
        let low = |c: &Cloth| c.x.iter().map(|p| p.y).sum::<f32>() / c.x.len() as f32;
        assert!(low(&free) < low(&held) - 0.3, "without paint it slides off: {} and {}", low(&free), low(&held));
        let strong = held.held().iter().flatten().filter(|h| h.strength >= FULL_PIN).count();
        let weak = held.held().iter().flatten().filter(|h| h.strength < FULL_PIN).count();
        assert!(strong > 10 && weak > 10, "{strong} held fully, {weak} partly");
        assert!(held.held().iter().filter(|h| h.is_none()).count() > 200, "most of the sheet isn't held");
        assert!(free.held().iter().all(Option::is_none));
    }

    #[test]
    fn a_belt_and_a_skirt_follow_a_turning_body() {
        // An open tube as the body, painted round the waist.
        let tube = |r: f32, lo: f32, hi: f32, rows: usize| {
            let n = 28;
            let p: Vec<Vec3> = (0..=rows)
                .flat_map(|j| {
                    (0..n).map(move |i| {
                        let (s, c) = (i as f32 / n as f32 * std::f32::consts::TAU).sin_cos();
                        Vec3::new(c * r, lo + (hi - lo) * j as f32 / rows as f32, s * r)
                    })
                })
                .collect();
            let t: Vec<[u32; 3]> = (0..rows)
                .flat_map(|j| {
                    (0..n).flat_map(move |i| {
                        let q = [j * n + i, j * n + (i + 1) % n, (j + 1) * n + (i + 1) % n, (j + 1) * n + i];
                        let q = q.map(|v| v as u32);
                        [[q[0], q[2], q[1]], [q[0], q[3], q[2]]]
                    })
                })
                .collect();
            (p, t)
        };
        let (bp, bt) = tube(0.2, -0.5, 0.3, 16);
        let (p, t) = tube(0.225, 0.02, 0.08, 2);
        let mut c = Cloth::new(p, t, thick(0.008), Quality::BALANCED);
        let (p, t) = tube(0.21, -0.35, 0.06, 10);
        let skirt = c.append(Cloth::new(p, t, thick(0.008), Quality::BALANCED));
        let b = c.add_collider(Collider::new(&bp, &bt)).unwrap();
        c.set_body_pins(b, bp.iter().map(|p| (1.6 - (p.y - 0.05).abs() / 0.06).clamp(0.0, 1.0)).collect());
        c.pin_to_body(0, Some(b));
        c.pin_to_body(skirt, Some(b));
        let pose = |t: f32| {
            glam::Affine3A::from_rotation_translation(
                glam::Quat::from_rotation_y(t * 2.0) * glam::Quat::from_rotation_z(0.4 * (t * 3.0).sin()),
                Vec3::new(0.5 * (t * 3.0).sin(), 0.2 * t, 0.0),
            )
        };
        let belt = c.x[..28].to_vec();
        for k in 0..60 {
            let m = pose((k + 1) as f32 / 60.0);
            c.move_body(b, bp.iter().map(|p| m.transform_point3(*p)).collect());
            c.step(1.0 / 60.0);
            assert_eq!(crossings(&c, &[(b, &bt)]), 0, "step {k}");
        }
        let m = pose(1.0);
        for (i, p) in belt.iter().enumerate() {
            let want = m.transform_point3(*p);
            assert!(c.x[i].distance(want) < 0.01, "belt point {i} is {} off", c.x[i].distance(want));
        }
        // The hem hangs: near the body, but free to swing.
        let hem = c.part_range(skirt).start;
        assert!((hem..hem + 28).all(|i| c.held()[i].is_none()));
        assert!((hem..hem + 28).all(|i| c.x[i].distance(m.transform_point3(Vec3::Y * -0.35)) < 0.45));
    }

    #[test]
    fn cloth_made_a_little_inside_a_body_or_itself_comes_out_calmly() {
        let (bp, bt) = ball(0.5, 20, 32);
        // A cap that dips into the ball, and a second one that dips into the first.
        let cap = |r: f32| {
            let (p, t) = grid(16, 16, 0.6, 0.6, Vec3::ZERO);
            let p = p.iter().map(|p| Vec3::new(p.x, (r * r - p.x * p.x - p.z * p.z).sqrt(), p.z)).collect();
            (p, t)
        };
        let (p, t): (Vec<Vec3>, _) = cap(0.51);
        let dented = p.iter().map(|p| if p.x > 0.1 { *p * 0.965 } else { *p }).collect();
        let mut c = Cloth::new(dented, t, thick(0.008), Quality::BALANCED);
        c.set_reach(0, 0.08);
        let b = c.add_collider(Collider::new(&bp, &bt)).unwrap();
        let mut fastest = 0.0f32;
        for _ in 0..60 {
            c.step(1.0 / 60.0);
            fastest = fastest.max(c.max_speed_now());
        }
        assert!(c.x.iter().all(|p| p.is_finite()));
        assert!(fastest < 4.0, "nothing is thrown out, fastest {fastest}");
        let inside = c.x.iter().filter(|p| p.length() < 0.493).count();
        assert_eq!(inside, 0, "all of it is outside the ball");
        assert_eq!(crossings(&c, &[(b, &bt)]), 0);
    }

    #[test]
    fn holds_carry_into_a_rebuilt_solver_and_follow_new_paint() {
        let (bp, bt) = ball(0.5, 12, 20);
        let build = |paint: f32| {
            let (p, t) = grid(10, 10, 0.5, 0.5, Vec3::Y * 0.52);
            let mut c = Cloth::new(p, t, thick(0.012), Quality::REALTIME);
            let b = c.add_collider(Collider::new(&bp, &bt)).unwrap();
            c.set_body_pins(b, vec![paint; bp.len()]);
            c.pin_to_body(0, Some(b));
            c
        };
        let mut a = build(1.0);
        for _ in 0..30 {
            a.step(1.0 / 60.0);
        }
        let held = a.held().iter().flatten().count();
        assert!(held > 20, "{held} held");
        let mut b = build(0.4);
        b.set_state(0, &a.x, &a.v, a.held());
        assert_eq!(b.held().iter().flatten().count(), held);
        assert!(b.held().iter().flatten().all(|h| (h.strength - 0.4).abs() < 1e-5), "by the paint as it is now");
        let mut clean = build(0.0);
        clean.set_state(0, &a.x, &a.v, a.held());
        assert!(clean.held().iter().all(Option::is_none));
    }
}
