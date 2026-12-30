//! The cloth and hair solvers set up for one scene and stepped a frame at a time.
//!
//! Every cloth piece is a part of one [`Cloth`], so garments collide with each other as well as
//! with themselves and the bodies. Every other visible piece is a body. A cloth can be pinned
//! by what is painted on a body (`Physics::pin_paint`): those points ride along when the body
//! moves.
//!
//! A piece with only a few points (a plain cube has eight) can't fold, so it is simulated, and
//! drawn while it moves, on a finer mesh made by splitting its edges; the piece itself is only
//! replaced when a frame is applied. Very dense garments and bodies go the other way, through a
//! decimated stand-in.
//!
//! The work runs on its own thread pool that leaves two cores to the interface, so a tablet
//! stays usable while it simulates.

use super::{cloth_fabric, environment, mean_edge};
use glam::{Vec2, Vec3};
use meadow_sim::{Cloth, Collider, Embedding, Environment, Hair, HairParams, Held, Quality};
use oxy_doc::physics::{ClothRole, HairRole, Physics};
use oxy_mesh::Mesh;
use oxy_mesh::fur::{Coat, GuideRig};
use std::sync::{Arc, OnceLock};

const QUALITY: [Quality; 3] = [Quality::REALTIME, Quality::BALANCED, Quality::HIGH];
/// Cloth pieces with more vertices than this are simulated as a decimated proxy whose motion
/// is carried back to every vertex (`meadow_sim::Embedding`).
pub(crate) const PROXY_ABOVE: usize = 60_000;
/// Triangle budget of that proxy (about 15,000 vertices).
const PROXY_TRIANGLES: usize = 30_000;
/// Bodies with more triangles than this collide as a decimated stand-in of `BODY_TRIANGLES`.
const BODY_ABOVE: usize = 60_000;
const BODY_TRIANGLES: usize = 40_000;
/// Cloth pieces with fewer vertices than this are simulated on a finer mesh...
const REFINE_BELOW: usize = 600;
/// ...of at least this many triangles, per quality (Fast, Balanced, High).
const REFINE_TRIANGLES: [f32; 3] = [1_500.0, 2_500.0, 6_000.0];
const REFINE_LIMIT: usize = 40_000;
/// Frames a body moved during live playback takes to reach its new place, so cloth is carried
/// and pushed along instead of jumped through.
const MOVE_FRAMES: u32 = 4;

/// The solvers' own threads: all but two cores, at least one.
pub(crate) fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(2, usize::from);
        rayon::ThreadPoolBuilder::new()
            .num_threads(cores.saturating_sub(2).max(1))
            .thread_name(|i| format!("meadow-sim-{i}"))
            .build()
            .ok()
    })
    .as_ref()
}

/// Run `work` on the solvers' threads.
pub(crate) fn on_pool<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    match pool() {
        Some(pool) => pool.install(work),
        None => work(),
    }
}

pub(crate) struct ClothInput {
    pub piece: u64,
    /// The mesh simulated and drawn: the piece's own, or a finer one made from it.
    pub mesh: Mesh,
    /// Where each of the piece's own vertices is in `mesh`, if `mesh` is a finer one.
    pub original: Option<Arc<Vec<u32>>>,
    pub pins: Vec<f32>,
    pub role: ClothRole,
    pub thickness: f32,
    /// The body whose painted pins hold this cloth.
    pub pin_to: Option<u64>,
}

pub(crate) struct HairInput {
    pub piece: u64,
    pub coat: Arc<Coat>,
    pub mesh: Arc<Mesh>,
    pub rig: GuideRig,
    pub role: HairRole,
}

pub(crate) struct BodyInput {
    pub piece: u64,
    /// The piece's topology version: the same one means the same triangles.
    pub topology: u64,
    pub positions: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    /// Painted pins, 0..=255 per vertex.
    pub paint: Option<Arc<Vec<u8>>>,
}

/// A finer copy of a cloth piece too coarse to fold, and where the piece's own vertices are in
/// it. `None` when the piece is fine as it is. The same piece always gives the same copy.
pub(crate) fn refined(mesh: &Mesh, quality: u8) -> Option<(Mesh, Arc<Vec<u32>>)> {
    if mesh.vertex_count() >= REFINE_BELOW {
        return None;
    }
    let fine = finer(mesh, REFINE_TRIANGLES[usize::from(quality.min(2))])?;
    let mut original = vec![0u32; mesh.vertex_count()];
    for (i, &from) in fine.source_vertices().iter().enumerate() {
        if let Some(o) = original.get_mut(from as usize) {
            *o = i as u32;
        }
    }
    Some((fine, Arc::new(original)))
}

/// `mesh` with its long edges split until it has at least about `triangles` triangles: the same
/// shape with more points. `None` when its edges are short enough already.
pub(crate) fn finer(mesh: &Mesh, triangles: f32) -> Option<Mesh> {
    let area: f32 = mesh
        .triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
            (b - a).cross(c - a).length() * 0.5
        })
        .sum();
    // The edge of an equilateral triangle that many times in the area.
    let longest = (area / (0.433 * triangles)).sqrt();
    if longest.is_nan() || longest <= 0.0 {
        return None;
    }
    // The mesh's own vertex order, so the first ones stay the piece's.
    let mut data = oxy_mesh::MeshData {
        positions: mesh.positions.clone(),
        triangles: mesh.triangles.clone(),
        mask: mesh.mask.clone(),
        groups: mesh.groups().to_vec(),
        hidden: mesh.hidden().to_vec(),
        color: mesh.color.clone(),
        uv: mesh.uvs().to_vec(),
    };
    let mut split = false;
    while data.triangles.len() < REFINE_LIMIT {
        let long: Vec<bool> = data
            .triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| data.positions[i as usize]);
                a.distance(b).max(b.distance(c)).max(c.distance(a)) > longest
            })
            .collect();
        let Some(next) = oxy_mesh::topo::subdivide_where(&data, &long, false) else { break };
        data = next;
        split = true;
    }
    split.then(|| Mesh::from_data(data))
}

/// How a body's collision mesh follows its piece.
struct BodyShape {
    piece: u64,
    topology: u64,
    vertices: usize,
    /// For a dense piece, its stand-in: positions at binding, triangles, the nearest vertex of
    /// the piece to each point, and how the points follow the piece.
    stand_in: Option<Arc<StandIn>>,
    /// Where the body is now.
    at: Arc<Vec<Vec3>>,
    /// Its number in the cloth solver.
    number: Option<usize>,
}

struct StandIn {
    positions: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    nearest: Vec<u32>,
    embedding: Embedding,
}

impl StandIn {
    fn new(b: &BodyInput) -> Self {
        let coarse =
            oxy_topo::decimate(&Mesh::new(b.positions.clone(), b.triangles.clone()), BODY_TRIANGLES).to_data();
        Self {
            nearest: meadow_sim::nearest_points(&coarse.positions, &b.positions),
            embedding: Embedding::new(&coarse.positions, &b.positions, &b.triangles),
            positions: coarse.positions,
            triangles: coarse.triangles,
        }
    }
}

/// A body on its way to a new place.
struct Move {
    body: usize,
    from: Arc<Vec<Vec3>>,
    to: Arc<Vec<Vec3>>,
}

/// The solvers set up for one scene, stepped a frame at a time: the bake runs it over the whole
/// range, and live playback (`live`) steps it just ahead of the playhead.
pub(crate) struct Sim {
    env: Environment,
    dt: f32,
    steps: u32,
    h: f32,
    pub cloth_in: Vec<ClothInput>,
    /// Every cloth piece, one part each.
    pub cloth: Option<Cloth>,
    /// Dense pieces run on a decimated proxy: its embedding in the full mesh, per piece.
    proxies: Vec<Option<Embedding>>,
    pub hair_in: Vec<HairInput>,
    pub hairs: Vec<Hair>,
    hair_rest: Vec<Vec<Vec<Vec3>>>,
    /// The solver quality the settings ask for (live playback may run lighter).
    base_quality: Quality,
    field: Vec<Vec3>,
    bodies: Vec<BodyShape>,
    moves: Vec<Move>,
    /// Solver steps of the moves done so far.
    moved: u32,
}

/// One simulated frame: every cloth piece's positions on its simulated mesh and every hair
/// piece's guide headings.
pub(crate) struct SimFrame {
    pub cloth: Vec<Vec<Vec3>>,
    pub hair: Vec<Vec<Vec2>>,
}

/// One cloth piece's moving part: its id, positions, velocities and what painted pins hold.
pub(crate) type ClothState = (u64, Vec<Vec3>, Vec<Vec3>, Vec<Option<Held>>);

/// The moving part of a simulation, to carry it into a rebuilt `Sim` when settings or bodies
/// change during live playback.
#[derive(Clone, Default)]
pub(crate) struct SimState {
    pub cloth: Vec<ClothState>,
    pub hair: Vec<(u64, Vec<Vec3>, Vec<Vec3>)>,
    /// Where each body was.
    pub bodies: Vec<(u64, Arc<Vec<Vec3>>)>,
}

impl Sim {
    /// Set the solvers up. When continuing from an earlier run, `from` is the state to carry
    /// over (each piece simulated before with the same point count goes on from where it was;
    /// a body that moved since travels to its new place) and `before` the run it came from.
    pub fn new(
        p: &Physics<u64>,
        cloth_in: Vec<ClothInput>,
        hair_in: Vec<HairInput>,
        bodies_in: &[BodyInput],
        from: Option<&SimState>,
        before: Option<&Sim>,
    ) -> Self {
        let env = environment(p);
        let fps = f32::from(p.fps.max(1));
        let dt = 1.0 / fps;
        // Enough steps that each is no longer than the solvers' 1/60 s tuning, times the substeps.
        let steps = (u32::from(p.substeps.max(1)) * (60.0 / fps).ceil().max(1.0) as u32).max(1);
        let h = dt / steps as f32;
        let mut base_quality = QUALITY[usize::from(p.quality.min(2))];
        base_quality.self_collision = cloth_in.len() > 1 || cloth_in.iter().any(|c| c.role.self_collision);
        let mut whole: Option<Cloth> = None;
        let mut proxies: Vec<Option<Embedding>> = Vec::new();
        let mut thinnest = f32::MAX;
        let mut all_pins = Vec::new();
        for c in &cloth_in {
            let (rest, tris) = (&c.mesh.positions, &c.mesh.triangles);
            let (positions, triangles, pins, proxy) = if rest.len() > PROXY_ABOVE {
                let coarse = oxy_topo::decimate(&c.mesh, PROXY_TRIANGLES).to_data();
                let embedding = Embedding::new(rest, &coarse.positions, &coarse.triangles);
                let nearest = meadow_sim::nearest_points(&coarse.positions, rest);
                let pins = nearest.iter().map(|&i| c.pins.get(i as usize).copied().unwrap_or(0.0)).collect::<Vec<_>>();
                (coarse.positions, coarse.triangles, pins, Some(embedding))
            } else {
                (rest.clone(), tris.clone(), c.pins.clone(), None)
            };
            proxies.push(proxy);
            let mut fabric = cloth_fabric(&c.role);
            fabric.margin = c.thickness;
            fabric.thickness = c.thickness * 0.5;
            thinnest = thinnest.min(c.thickness);
            let edge = mean_edge(&positions, &triangles).max(1e-6);
            all_pins.extend_from_slice(&pins);
            let mut cloth = Cloth::new(positions, triangles, fabric, base_quality);
            cloth.set_self_collision(0, c.role.self_collision);
            cloth.set_reach(0, 2.0 * edge);
            match &mut whole {
                Some(w) => {
                    w.append(cloth);
                }
                None => whole = Some(cloth),
            }
        }
        let mut bodies = Vec::new();
        let mut moves = Vec::new();
        for b in bodies_in {
            let same = before.and_then(|s| {
                s.bodies.iter().find(|o| {
                    o.piece == b.piece && o.topology == b.topology && o.vertices == b.positions.len()
                })
            });
            let stand_in = match same {
                Some(o) => o.stand_in.clone(),
                None => (b.triangles.len() > BODY_ABOVE).then(|| Arc::new(StandIn::new(b))),
            };
            let to = Arc::new(match &stand_in {
                Some(s) => s.embedding.apply(&b.positions, &s.positions),
                None => b.positions.clone(),
            });
            let was = same.and(from).and_then(|f| {
                f.bodies.iter().find(|(id, x)| *id == b.piece && x.len() == to.len()).map(|(_, x)| Arc::clone(x))
            });
            let at = was.unwrap_or_else(|| Arc::clone(&to));
            let triangles = stand_in.as_ref().map_or(&b.triangles, |s| &s.triangles);
            let number = whole.as_mut().and_then(|w| {
                let number = w.add_collider(Collider::new(&at, triangles))?;
                if let Some(paint) = b.paint.as_ref().filter(|paint| paint.len() == b.positions.len()) {
                    let weight = |i: usize| f32::from(paint[i]) / 255.0;
                    let weights = match &stand_in {
                        Some(s) => s.nearest.iter().map(|&i| weight(i as usize)).collect(),
                        None => (0..paint.len()).map(weight).collect(),
                    };
                    w.set_body_pins(number, weights);
                }
                Some(number)
            });
            if let Some(body) = number
                && *at != *to
            {
                moves.push(Move { body, from: Arc::clone(&at), to });
            }
            bodies.push(BodyShape {
                piece: b.piece,
                topology: b.topology,
                vertices: b.positions.len(),
                stand_in,
                at,
                number,
            });
        }
        if let Some(cloth) = &mut whole {
            cloth.gravity = env.gravity;
            cloth.up = env.up;
            cloth.ground = env.ground.map(|g| g - thinnest);
            cloth.air_drag = env.air_drag;
            cloth.pin_weights(&all_pins);
            for (part, c) in cloth_in.iter().enumerate() {
                let body = c.pin_to.and_then(|id| bodies.iter().find(|b| b.piece == id)?.number);
                cloth.pin_to_body(part, body);
                if let Some((_, x, v, held)) = from.and_then(|f| f.cloth.iter().find(|s| s.0 == c.piece)) {
                    cloth.set_state(part, x, v, held);
                }
            }
        }
        let mut hairs = Vec::new();
        let mut hair_rest = Vec::new();
        for hi in &hair_in {
            let rest = hi.rig.rest_strands(&hi.coat, &hi.mesh);
            let mean = hi.rig.lengths.iter().sum::<f32>() / hi.rig.len().max(1) as f32;
            let r = hi.role;
            let params = HairParams {
                gravity: env.gravity,
                damping: 1.0 - 0.5 * r.damping.clamp(0.0, 1.0),
                // Pulled back to the groom a little each substep: soft fur blows over, stiff fur shivers.
                rest_shape: 0.004 + 0.25 * r.stiffness * r.stiffness,
                rest_shape_root: 1.0,
                rest_shape_tip: 0.15,
                bend_compliance: 2e-4 + (1.0 - r.stiffness) * 1e-2,
                collision_radius: 0.03 * mean,
                wind_drag: 0.8 * r.wind_response,
                air_drag: env.air_drag,
                substeps: 2,
                ..HairParams::default()
            };
            let mut hair = Hair::new(&rest, params);
            if r.collide {
                for b in bodies_in {
                    hair.add_collider(Collider::new(&b.positions, &b.triangles));
                }
            }
            if let Some((_, x, prev)) =
                from.and_then(|f| f.hair.iter().find(|(id, x, _)| *id == hi.piece && x.len() == hair.x.len()))
            {
                hair.set_state(x, prev);
            }
            hairs.push(hair);
            hair_rest.push(rest);
        }
        Self {
            env,
            dt,
            steps,
            h,
            cloth_in,
            cloth: whole,
            proxies,
            hair_in,
            hairs,
            hair_rest,
            base_quality,
            field: Vec::new(),
            bodies,
            moves,
            moved: 0,
        }
    }

    /// Cloth piece `i`'s positions on its full mesh (through the proxy, pinned vertices exactly
    /// in place).
    fn dense(&self, i: usize) -> Vec<Vec3> {
        let Some(cloth) = &self.cloth else { return Vec::new() };
        let x = &cloth.x[cloth.part_range(i)];
        match &self.proxies[i] {
            Some(embedding) => {
                let c = &self.cloth_in[i];
                embedding
                    .apply(x, &c.mesh.positions)
                    .into_iter()
                    .zip(&c.mesh.positions)
                    .zip(&c.pins)
                    .map(|((p, r), w)| p.lerp(*r, w.clamp(0.0, 1.0)))
                    .collect()
            }
            None => x.to_vec(),
        }
    }

    /// Take the moving bodies one solver step further.
    fn carry_bodies(&mut self) {
        let Some(cloth) = self.cloth.as_mut().filter(|_| !self.moves.is_empty()) else { return };
        self.moved += 1;
        let t = (self.moved as f32 / (MOVE_FRAMES * self.steps) as f32).min(1.0);
        for m in &self.moves {
            let now: Vec<Vec3> = m.from.iter().zip(m.to.iter()).map(|(a, b)| a.lerp(*b, t)).collect();
            if let Some(b) = self.bodies.iter_mut().find(|b| b.number == Some(m.body)) {
                b.at = if t >= 1.0 { Arc::clone(&m.to) } else { Arc::new(now.clone()) };
            }
            cloth.move_body(m.body, now);
        }
        if t >= 1.0 {
            self.moves.clear();
        }
    }

    /// Simulate from frame `k - 1` to frame `k` (frames counted from the range start, which is
    /// frame 0, the rest pose). Returns `None` if the simulation became unstable.
    pub fn frame(&mut self, k: u32) -> Option<SimFrame> {
        let (dt, h) = (self.dt, self.h);
        for s in 0..self.steps {
            let t = k.saturating_sub(1) as f32 * dt + s as f32 * h;
            self.carry_bodies();
            if let Some(cloth) = &mut self.cloth {
                self.env.wind_field(&cloth.x, t, &mut self.field);
                cloth.wind_field = std::mem::take(&mut self.field);
                cloth.step(h);
                self.field = std::mem::take(&mut cloth.wind_field);
            }
            for hair in &mut self.hairs {
                self.env.wind_field(&hair.x, t, &mut self.field);
                hair.wind_field = std::mem::take(&mut self.field);
                hair.step(h);
                self.field = std::mem::take(&mut hair.wind_field);
            }
        }
        if self.cloth.iter().any(|c| !c.x.iter().all(|p| p.is_finite()))
            || self.hairs.iter().any(|h| !h.x.iter().all(|p| p.is_finite()))
        {
            return None;
        }
        let cloth = (0..self.cloth_in.len()).map(|i| self.dense(i)).collect();
        let hair = self
            .hairs
            .iter()
            .enumerate()
            .map(|(i, hair)| {
                let hi = &self.hair_in[i];
                hi.rig.directions(&hi.coat, &hi.mesh, &self.hair_rest[i], |s| hair.strand(s))
            })
            .collect();
        Some(SimFrame { cloth, hair })
    }

    /// Everything that moves, as it is now.
    pub fn state(&self) -> SimState {
        SimState {
            cloth: self
                .cloth
                .iter()
                .flat_map(|cloth| {
                    self.cloth_in.iter().enumerate().map(|(i, c)| {
                        let r = cloth.part_range(i);
                        let held = &cloth.held()[r.clone()];
                        // Mostly nothing is held: keep the many saved states small.
                        let held = if held.iter().any(Option::is_some) { held.to_vec() } else { Vec::new() };
                        (c.piece, cloth.x[r.clone()].to_vec(), cloth.v[r].to_vec(), held)
                    })
                })
                .collect(),
            hair: self
                .hair_in
                .iter()
                .zip(&self.hairs)
                .map(|(h, s)| {
                    let (x, prev) = s.state();
                    (h.piece, x, prev)
                })
                .collect(),
            bodies: self.bodies.iter().map(|b| (b.piece, Arc::clone(&b.at))).collect(),
        }
    }

    /// Lighten (`level` > 0) or restore (`level` 0) the cloth solver's work per step, for live
    /// playback on slow devices: each level drops toward the real-time quality, then halves the
    /// constraint iterations. Contacts stay on at every level: cloth that passed through itself
    /// once stays tangled, so live playback waits for the solver instead.
    pub fn set_lightness(&mut self, level: u8) {
        let mut q = self.base_quality;
        let rt = Quality::REALTIME;
        if level >= 1 {
            q.substeps = q.substeps.min(rt.substeps.max(q.substeps / 2));
            q.iterations = q.iterations.min(rt.iterations.max(q.iterations / 2));
            q.dihedral = q.dihedral && level < 2;
        }
        if level >= 2 {
            q.substeps = q.substeps.min(rt.substeps);
            q.iterations = q.iterations.min(rt.iterations);
        }
        if level >= 3 {
            q.iterations = (q.iterations / 2).max(2);
            q.substeps = 1;
        }
        if let Some(cloth) = &mut self.cloth {
            cloth.quality = q;
        }
    }
}
