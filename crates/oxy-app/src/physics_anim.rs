//! Physics animation: the Tessera solvers (`meadow-sim`) run over a frame range.
//!
//! The scene's physics settings (`oxy_doc::physics`) give the environment (gravity, gusty
//! wind, air drag, floor), the frame rate and range, and a role for each piece: cloth pieces
//! are simulated as XPBD cloth, the fur guides of hair pieces as strands, and the rest are
//! static colliders. Bake runs the range as a background job (`Editor::start_job`) and keeps
//! every frame in memory (cloth positions quantized to 16 bits per axis within each frame's
//! bounds; hair as one tangent-space groom heading per guide). Playback and scrubbing only
//! change what the viewport draws: the scene's meshes and coats are never touched, so they
//! stay in their rest pose, nothing is saved posed and no undo step is made. "Apply this
//! frame" keeps the shown frame as the new shape in one undo step.
//!
//! Like Blender's timeline, play, step and scrub always move the playhead through the scene's
//! frame range, baked or not: a frame without baked data (nothing baked yet, past the end of a
//! stopped bake, or a bake that is out of date) shows the rest pose. Drape garment is a quick
//! way into the same bake: it sets the garment's cloth role and the scene settings, then bakes
//! here, so a drape plays and scrubs on the play bar and is rebaked from either window.
//!
//! The solvers are wrapped in `Sim`, stepped one frame at a time: a bake runs it over the whole
//! range on a job, and with the play bar's Live switch on (`live`) a worker steps it just ahead
//! of the playhead while playing, filling the same `Cache` frame by frame so scrubbing, Apply,
//! saving and export treat live frames like baked ones. A change during live playback restarts
//! the solver from the frame on screen, carrying its positions and velocities over.

use crate::editor::{Drag, Editor, JobResult};
use glam::{Vec2, Vec3};
use meadow_sim::{Cloth, Collider, Embedding, Environment, Fabric, Hair, HairParams, Preset, Quality, Wind};
use oxy_doc::Piece;
use oxy_doc::bake::{ClothBake, HairBake, Quantized, SavedBake};
use oxy_doc::physics::{ClothRole, HairRole, Physics, Role};
use oxy_history::Step;
use oxy_mesh::Mesh;
use oxy_mesh::fur::{Coat, GuideRig};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

mod live;

/// Points per simulated fur guide.
const STRAND_POINTS: usize = 8;
const QUALITY: [Quality; 3] = [Quality::REALTIME, Quality::BALANCED, Quality::HIGH];
/// Cloth pieces with more vertices than this are simulated as a decimated proxy whose motion
/// is carried back to every vertex (`meadow_sim::Embedding`).
pub(crate) const PROXY_ABOVE: usize = 60_000;
/// Triangle budget of that proxy (about 15,000 vertices).
const PROXY_TRIANGLES: usize = 30_000;

/// What the timeline knows: the cache, the frame on screen and playback state.
pub(crate) struct Timeline {
    pub frame: u32,
    pub playing: bool,
    pub looping: bool,
    /// The play bar is shown (it starts collapsed to a tab when hidden by the user).
    pub show_bar: bool,
    pub collapsed: bool,
    pub show_panel: bool,
    pub cache: Option<Cache>,
    /// Settings or pieces changed since the bake.
    pub stale: bool,
    run: Option<Run>,
    next_token: u64,
    clock: Option<Instant>,
    /// Real time not yet turned into frames while playing.
    carry: f32,
    /// The frame whose pose `display` holds.
    shown: Option<u32>,
    display: Vec<(u64, Mesh)>,
    fur: Vec<(u64, Arc<Coat>)>,
    /// Settings before the slider drag in progress, recorded as one undo step on release.
    edit_before: Option<Option<Physics<u64>>>,
    /// Show the last baked frame when the bake in progress finishes (a drape's result).
    show_last: bool,
    /// The generation of the live bake preview on screen.
    preview_shown: u64,
    /// The play bar's Live switch: play simulates in real time instead of playing a bake.
    pub live: bool,
    live_run: Option<live::LiveRun>,
    /// Playback is waiting for the live solver to reach the next frame.
    pub live_waiting: bool,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            frame: 1,
            playing: false,
            looping: true,
            show_bar: false,
            collapsed: false,
            show_panel: false,
            cache: None,
            stale: false,
            run: None,
            next_token: 1,
            clock: None,
            carry: 0.0,
            shown: None,
            display: Vec::new(),
            fur: Vec::new(),
            edit_before: None,
            show_last: false,
            preview_shown: 0,
            live: false,
            live_run: None,
            live_waiting: false,
        }
    }
}

struct Run {
    token: u64,
    stop: Arc<AtomicBool>,
    live: Arc<Mutex<Progress>>,
    preview: Arc<Mutex<Preview>>,
}

/// The cloth as the bake goes, so the viewport shows it falling while it bakes.
#[derive(Default)]
struct Preview {
    generation: u64,
    cloth: Vec<(u64, Arc<Vec<Vec3>>)>,
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Progress {
    pub frame: u32,
    pub total: u32,
}

/// Baked frames of every simulated piece.
pub(crate) struct Cache {
    document: u64,
    pub start: u32,
    /// The last frame baked (a stopped bake keeps what it finished).
    pub end: u32,
    pub fps: u8,
    settings: Physics<u64>,
    /// Versions of every piece the bake read, to notice edits.
    sources: Vec<(u64, [u64; 3], usize)>,
    cloth: Vec<ClothTrack>,
    hair: Vec<HairTrack>,
}

struct ClothTrack {
    piece: u64,
    rest: Arc<Vec<Vec3>>,
    /// Frames after the first (the first is the rest pose).
    frames: Arc<Vec<Quantized>>,
    template: Option<Mesh>,
}

struct HairTrack {
    piece: u64,
    coat: Arc<Coat>,
    rig: GuideRig,
    frames: Arc<Vec<Vec<Vec2>>>,
}

impl Cache {
    pub fn bytes(&self) -> usize {
        self.cloth.iter().flat_map(|t| t.frames.iter().map(Quantized::bytes)).sum::<usize>()
            + self.hair.iter().map(|t| t.frames.iter().map(|f| f.len() * 8).sum::<usize>()).sum::<usize>()
    }

    pub fn pieces(&self) -> usize {
        self.cloth.len() + self.hair.len()
    }

    /// Cloth positions of `piece` at `frame`, if baked.
    pub(crate) fn cloth_at(&self, piece: u64, frame: u32) -> Option<Vec<Vec3>> {
        let track = self.cloth.iter().find(|t| t.piece == piece)?;
        if frame < self.start || frame > self.end {
            return None;
        }
        let k = (frame - self.start) as usize;
        if k == 0 { Some((*track.rest).clone()) } else { track.frames.get(k - 1).map(Quantized::decode) }
    }

    fn hair_at(&self, track: &HairTrack, frame: u32) -> Option<Arc<Coat>> {
        if frame < self.start || frame > self.end {
            return None;
        }
        let k = (frame - self.start) as usize;
        if k == 0 {
            return Some(Arc::clone(&track.coat));
        }
        let dirs = track.frames.get(k - 1)?;
        Some(Arc::new(track.coat.posed(&track.rig, dirs)))
    }
}

/// A finished (or stopped) bake, handed back through the job channel.
pub struct Outcome {
    token: u64,
    cache: Cache,
    cancelled: bool,
}

struct ClothInput {
    piece: u64,
    positions: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    pins: Vec<f32>,
    role: ClothRole,
    thickness: f32,
}

struct HairInput {
    piece: u64,
    coat: Arc<Coat>,
    mesh: Arc<Mesh>,
    rig: GuideRig,
    role: HairRole,
}

struct Input {
    document: u64,
    physics: Physics<u64>,
    sources: Vec<(u64, [u64; 3], usize)>,
    cloth: Vec<ClothInput>,
    hair: Vec<HairInput>,
    bodies: Vec<(Vec<Vec3>, Vec<[u32; 3]>)>,
}

fn versions(piece: &Piece) -> [u64; 3] {
    [piece.mesh.topology_version(), piece.mesh.edit_version(), piece.mesh.face_version()]
}

fn fur_key(piece: &Piece) -> usize {
    piece.fur.as_ref().map_or(0, |c| Arc::as_ptr(c) as usize)
}

/// The environment the solvers see, from the scene settings.
pub(crate) fn environment(p: &Physics<u64>) -> Environment {
    let gravity = if p.gravity { p.gravity_dir.normalize_or(Vec3::NEG_Y) * p.gravity_strength } else { Vec3::ZERO };
    let up = if p.gravity { -p.gravity_dir.normalize_or(Vec3::NEG_Y) } else { Vec3::Y };
    Environment {
        gravity,
        wind: if p.wind {
            Wind {
                direction: p.wind_dir,
                speed: p.wind_speed,
                gust: p.gust,
                gust_rate: p.gust_rate,
                turbulence: p.turbulence,
                turbulence_scale: p.turbulence_scale,
                seed: p.seed,
                zone: p.wind_zone.map(|z| meadow_sim::WindZone { center: z.center, radius: z.radius, inner: z.inner }),
            }
        } else {
            Wind::default()
        },
        air_drag: p.air_drag,
        ground: p.floor.then_some(p.floor_height),
        up,
    }
}

fn mean_edge(positions: &[Vec3], triangles: &[[u32; 3]]) -> f32 {
    if triangles.is_empty() {
        return 0.0;
    }
    let sum: f32 = triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| positions[i as usize]);
            a.distance(b) + b.distance(c) + c.distance(a)
        })
        .sum();
    sum / (3 * triangles.len()) as f32
}

/// About 1% of the piece's size, and never less than a third of an edge.
fn auto_thickness(mesh: &Mesh) -> f32 {
    let b = mesh.bounds();
    (0.01 * (b.max - b.min).length()).max(0.3 * mean_edge(&mesh.positions, &mesh.triangles)).max(1e-5)
}

/// The fabric a cloth role simulates with: its preset, with its friction and stiffness if set.
pub(crate) fn cloth_fabric(role: &ClothRole) -> Fabric {
    let mut fabric = Preset::ALL[usize::from(role.preset.min(4))].fabric();
    if let Some(friction) = role.friction {
        fabric.friction = friction.clamp(0.0, 1.0);
    }
    if let Some(k) = role.stiffness {
        fabric.stretch *= k;
        fabric.bend *= k;
    }
    fabric
}

/// Pin weights for a cloth piece from its mask, a height and a face group.
pub(crate) fn pin_weights(mesh: &Mesh, role: &ClothRole, up: Vec3) -> Vec<f32> {
    let n = mesh.vertex_count();
    let mut w = if role.pin_mask { mesh.mask.clone() } else { vec![0.0; n] };
    w.resize(n, 0.0);
    if let Some(fraction) = role.pin_above {
        let (lo, hi) =
            mesh.positions.iter().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.dot(up)), h.max(p.dot(up))));
        let cut = lo + fraction.clamp(0.0, 1.0) * (hi - lo);
        for (p, w) in mesh.positions.iter().zip(&mut w) {
            if p.dot(up) >= cut {
                *w = 1.0;
            }
        }
    }
    if let Some(group) = role.pin_group {
        for (t, &g) in mesh.triangles.iter().zip(mesh.groups()) {
            if g == group {
                for &v in t {
                    w[v as usize] = 1.0;
                }
            }
        }
    }
    w
}

/// Whether a piece can take a role: cloth needs a plain editable mesh, hair needs fur.
pub(crate) fn can_be(piece: &Piece, role: Role) -> bool {
    let plain =
        piece.mesh.triangle_count() > 0 && piece.multires.is_none() && piece.link.is_none() && piece.spheres.is_none();
    match role {
        Role::Cloth(_) => plain,
        Role::Hair(_) => plain && piece.fur.is_some(),
        Role::None | Role::Collider => true,
    }
}

/// The solvers set up for one scene, stepped a frame at a time: the bake runs it over the whole
/// range, and live playback (`live`) steps it just ahead of the playhead.
pub(crate) struct Sim {
    env: Environment,
    dt: f32,
    steps: u32,
    h: f32,
    cloth_in: Vec<ClothInput>,
    cloths: Vec<Cloth>,
    /// Dense pieces run on a decimated proxy: its embedding in the full mesh, per piece.
    proxies: Vec<Option<Embedding>>,
    hair_in: Vec<HairInput>,
    hairs: Vec<Hair>,
    hair_rest: Vec<Vec<Vec<Vec3>>>,
    /// The solver quality the settings ask for, per cloth (live playback may run lighter).
    base_quality: Vec<Quality>,
    field: Vec<Vec3>,
}

/// One simulated frame: every cloth piece's positions on its full mesh and every hair piece's
/// guide headings.
pub(crate) struct SimFrame {
    pub cloth: Vec<Vec<Vec3>>,
    pub hair: Vec<Vec<Vec2>>,
}

/// The moving part of a simulation (positions and velocities), to carry it into a rebuilt
/// `Sim` when settings or colliders change during live playback.
#[derive(Clone, Default)]
pub(crate) struct SimState {
    cloth: Vec<(u64, Vec<Vec3>, Vec<Vec3>)>,
    hair: Vec<(u64, Vec<Vec3>, Vec<Vec3>)>,
}

impl Sim {
    fn new(
        p: &Physics<u64>,
        cloth_in: Vec<ClothInput>,
        hair_in: Vec<HairInput>,
        bodies: &[(Vec<Vec3>, Vec<[u32; 3]>)],
    ) -> Self {
        let env = environment(p);
        let fps = f32::from(p.fps.max(1));
        let dt = 1.0 / fps;
        // Enough steps that each is no longer than the solvers' 1/60 s tuning, times the substeps.
        let steps = (u32::from(p.substeps.max(1)) * (60.0 / fps).ceil().max(1.0) as u32).max(1);
        let h = dt / steps as f32;
        let mut cloths = Vec::new();
        let mut proxies: Vec<Option<Embedding>> = Vec::new();
        let mut base_quality = Vec::new();
        for c in &cloth_in {
            let (positions, triangles, pins, proxy) = if c.positions.len() > PROXY_ABOVE {
                let coarse =
                    oxy_topo::decimate(&Mesh::new(c.positions.clone(), c.triangles.clone()), PROXY_TRIANGLES).to_data();
                let embedding = Embedding::new(&c.positions, &coarse.positions, &coarse.triangles);
                let nearest = meadow_sim::nearest_points(&coarse.positions, &c.positions);
                let pins = nearest.iter().map(|&i| c.pins.get(i as usize).copied().unwrap_or(0.0)).collect::<Vec<_>>();
                (coarse.positions, coarse.triangles, pins, Some(embedding))
            } else {
                (c.positions.clone(), c.triangles.clone(), c.pins.clone(), None)
            };
            proxies.push(proxy);
            let mut fabric = cloth_fabric(&c.role);
            fabric.margin = c.thickness;
            fabric.thickness = c.thickness * 0.5;
            let mut quality = QUALITY[usize::from(p.quality.min(2))];
            quality.self_collision = c.role.self_collision;
            base_quality.push(quality);
            let edge = mean_edge(&positions, &triangles).max(1e-6);
            let mut cloth = Cloth::new(positions, triangles, fabric, quality);
            cloth.gravity = env.gravity;
            cloth.up = env.up;
            cloth.ground = env.ground.map(|g| g - c.thickness);
            cloth.air_drag = env.air_drag;
            cloth.collision_reach = 2.0 * edge;
            let cell = 4.0 * c.thickness + cloth.collision_reach;
            for (bp, bt) in bodies {
                cloth.add_collider(Collider::new(bp, bt, cell));
            }
            cloth.pin_weights(&pins);
            cloths.push(cloth);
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
                let cell = (0.5 * mean).max(1e-4);
                hair.add_collider(Collider::new(&hi.mesh.positions, &hi.mesh.triangles, cell));
                for (bp, bt) in bodies {
                    hair.add_collider(Collider::new(bp, bt, cell));
                }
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
            cloths,
            proxies,
            hair_in,
            hairs,
            hair_rest,
            base_quality,
            field: Vec::new(),
        }
    }

    /// A cloth's positions on its full mesh (through the proxy, pinned vertices exactly in place).
    fn dense(&self, i: usize) -> Vec<Vec3> {
        let x = &self.cloths[i].x;
        match &self.proxies[i] {
            Some(embedding) => {
                let c = &self.cloth_in[i];
                embedding
                    .apply(x, &c.positions)
                    .into_iter()
                    .zip(&c.positions)
                    .zip(&c.pins)
                    .map(|((p, r), w)| p.lerp(*r, w.clamp(0.0, 1.0)))
                    .collect()
            }
            None => x.to_vec(),
        }
    }

    /// Simulate from frame `k - 1` to frame `k` (frames counted from the range start, which is
    /// frame 0, the rest pose). Returns `None` if the simulation became unstable.
    fn frame(&mut self, k: u32) -> Option<SimFrame> {
        let (dt, h) = (self.dt, self.h);
        for s in 0..self.steps {
            let t = k.saturating_sub(1) as f32 * dt + s as f32 * h;
            for cloth in &mut self.cloths {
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
        if self.cloths.iter().any(|c| !c.x.iter().all(|p| p.is_finite()))
            || self.hairs.iter().any(|h| !h.x.iter().all(|p| p.is_finite()))
        {
            return None;
        }
        let cloth = (0..self.cloths.len()).map(|i| self.dense(i)).collect();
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

    /// Positions and velocities of every simulated piece.
    pub(crate) fn state(&self) -> SimState {
        SimState {
            cloth: self.cloth_in.iter().zip(&self.cloths).map(|(c, s)| (c.piece, s.x.clone(), s.v.clone())).collect(),
            hair: self
                .hair_in
                .iter()
                .zip(&self.hairs)
                .map(|(h, s)| {
                    let (x, prev) = s.state();
                    (h.piece, x, prev)
                })
                .collect(),
        }
    }

    /// Carry `state` over: each piece that was simulated before with the same point count
    /// continues from where it was; the rest start from their rest pose.
    pub(crate) fn restore(&mut self, state: &SimState) {
        for (c, s) in self.cloth_in.iter().zip(&mut self.cloths) {
            if let Some((_, x, v)) =
                state.cloth.iter().find(|(id, x, v)| *id == c.piece && x.len() == s.x.len() && v.len() == s.v.len())
            {
                s.set_state(x, v);
            }
        }
        for (h, s) in self.hair_in.iter().zip(&mut self.hairs) {
            if let Some((_, x, prev)) = state.hair.iter().find(|(id, x, _)| *id == h.piece && x.len() == s.x.len()) {
                s.set_state(x, prev);
            }
        }
    }

    /// Lighten (`level` > 0) or restore (`level` 0) the cloth solvers' work per step, for live
    /// playback on slow devices: each level drops toward the real-time quality, then halves the
    /// constraint iterations, and finally skips self-collision.
    pub(crate) fn set_lightness(&mut self, level: u8) {
        for (cloth, base) in self.cloths.iter_mut().zip(&self.base_quality) {
            let mut q = *base;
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
            if level >= 4 {
                q.self_collision = false;
            }
            cloth.quality = q;
        }
    }
}

/// Run the bake. Called on the worker thread; also directly by tests.
fn simulate(
    input: Input,
    stop: &AtomicBool,
    live: &Mutex<Progress>,
    preview: &Mutex<Preview>,
) -> Result<Outcome, String> {
    let Input { document, physics: p, sources, cloth: cloth_in, hair: hair_in, bodies } = input;
    let total = p.frame_count();
    if let Ok(mut l) = live.lock() {
        l.total = total;
    }
    let mut sim = Sim::new(&p, cloth_in, hair_in, &bodies);
    let mut published = Instant::now();
    let mut cloth_frames: Vec<Vec<Quantized>> = sim.cloths.iter().map(|_| Vec::new()).collect();
    let mut hair_frames: Vec<Vec<Vec<Vec2>>> = sim.hairs.iter().map(|_| Vec::new()).collect();
    let mut done = 1;
    let mut cancelled = false;
    let mut unstable = false;
    for k in 1..total {
        if stop.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let Some(frame) = sim.frame(k) else {
            unstable = true;
            break;
        };
        for (x, frames) in frame.cloth.iter().zip(&mut cloth_frames) {
            frames.push(Quantized::new(x));
        }
        if published.elapsed() > Duration::from_millis(100)
            && let Ok(mut p) = preview.lock()
        {
            p.generation += 1;
            p.cloth = sim.cloth_in.iter().zip(frame.cloth).map(|(c, x)| (c.piece, Arc::new(x))).collect();
            published = Instant::now();
        }
        for (dirs, frames) in frame.hair.into_iter().zip(&mut hair_frames) {
            frames.push(dirs);
        }
        done = k + 1;
        if let Ok(mut l) = live.lock() {
            l.frame = done;
        }
    }
    if unstable && done <= 1 {
        return Err("The simulation became unstable; try more substeps or a higher quality".into());
    }
    let Sim { cloth_in, hair_in, .. } = sim;
    let cache = Cache {
        document,
        start: p.start,
        end: p.start + done - 1,
        fps: p.fps,
        settings: p,
        sources,
        cloth: cloth_in
            .into_iter()
            .zip(cloth_frames)
            .map(|(c, frames)| ClothTrack {
                piece: c.piece,
                rest: Arc::new(c.positions),
                frames: Arc::new(frames),
                template: None,
            })
            .collect(),
        hair: hair_in
            .into_iter()
            .zip(hair_frames)
            .map(|(h, frames)| HairTrack { piece: h.piece, coat: h.coat, rig: h.rig, frames: Arc::new(frames) })
            .collect(),
    };
    Ok(Outcome { token: 0, cache, cancelled: cancelled || unstable })
}

/// The bake to save with document `index` (the `PBAK` section), if the timeline holds one for
/// it. Pieces become their places in the saved list. A bake that is out of date is saved
/// marked stale, so it reopens as out of date instead of being lost.
pub(crate) fn saved_bake(ed: &Editor, index: usize) -> Option<SavedBake> {
    let doc = ed.documents.get(index)?;
    let cache = ed.timeline.cache.as_ref().filter(|c| c.document == doc.id)?;
    let place = |id: u64| doc.scene.index_of(id).and_then(|i| u32::try_from(i).ok());
    let stale = (index == ed.active_document && ed.timeline.stale) || cache_changed(&doc.scene, cache);
    Some(SavedBake {
        fps: cache.fps,
        start: cache.start,
        end: cache.end,
        cloth: cache
            .cloth
            .iter()
            .filter_map(|t| Some(ClothBake { piece: place(t.piece)?, frames: Arc::clone(&t.frames) }))
            .collect(),
        hair: cache
            .hair
            .iter()
            .filter_map(|t| {
                Some(HairBake {
                    piece: place(t.piece)?,
                    guides: t.rig.guides.clone(),
                    lengths: t.rig.lengths.clone(),
                    rest: t.rig.rest_directions.clone(),
                    points: t.rig.points_per_strand() as u32,
                    frames: Arc::clone(&t.frames),
                })
            })
            .collect(),
        stale,
    })
}

/// Whether the scene no longer matches what `cache` was baked from.
fn cache_changed(scene: &oxy_doc::Scene, cache: &Cache) -> bool {
    cache
        .sources
        .iter()
        .any(|(id, v, fur)| scene.get(*id).is_none_or(|p| versions(p) != *v || fur_key(p) != *fur || !p.visible))
        || match &scene.physics {
            Some(p) => *p != cache.settings,
            None => Physics::default() != cache.settings,
        }
}

/// Put a bake read from a project (or an import) back on the timeline for the open document.
/// Returns a note for the status line.
pub(crate) fn restore_bake(ed: &mut Editor, saved: SavedBake) -> String {
    let physics = ed.physics();
    let frames = (saved.end - saved.start) as usize;
    let mut cloth = Vec::new();
    let mut hair = Vec::new();
    let mut stale = saved.stale;
    for t in saved.cloth {
        let Some(piece) = ed.scene.pieces.get(t.piece as usize) else {
            stale = true;
            continue;
        };
        let n = piece.mesh.vertex_count();
        if t.frames.len() != frames || t.frames.iter().any(|f| f.len() != n) {
            stale = true;
            continue;
        }
        cloth.push(ClothTrack {
            piece: piece.id,
            rest: Arc::new(piece.mesh.positions.clone()),
            frames: t.frames,
            template: Some(piece.mesh.clone()),
        });
    }
    for t in saved.hair {
        let Some(piece) = ed.scene.pieces.get(t.piece as usize) else {
            stale = true;
            continue;
        };
        let rigged = piece.fur.as_ref().and_then(|c| c.with_groom(&piece.mesh)).and_then(|coat| {
            let rig = coat.guide_rig(&piece.mesh, t.points as usize)?;
            (rig.guides == t.guides).then_some((coat, rig))
        });
        let Some((coat, rig)) = rigged.filter(|_| t.frames.iter().all(|f| f.len() == t.guides.len())) else {
            stale = true;
            continue;
        };
        if t.frames.len() != frames {
            stale = true;
            continue;
        }
        hair.push(HairTrack { piece: piece.id, coat: Arc::new(coat), rig, frames: t.frames });
    }
    if cloth.is_empty() && hair.is_empty() {
        return "The saved physics bake didn't match its pieces and was left out".into();
    }
    let sources = ed
        .scene
        .pieces
        .iter()
        .filter(|p| p.visible && p.mesh.triangle_count() > 0 && physics.role_of(p.id) != Role::None)
        .map(|p| (p.id, versions(p), fur_key(p)))
        .collect();
    let cache = Cache {
        document: ed.id,
        start: saved.start,
        end: saved.end,
        fps: saved.fps,
        settings: physics,
        sources,
        cloth,
        hair,
    };
    let frames = cache.end - cache.start + 1;
    ed.anim_rest();
    ed.timeline.live_run = None;
    ed.timeline.cache = Some(cache);
    ed.timeline.stale = stale;
    ed.timeline.shown = None;
    ed.timeline.show_bar = true;
    if stale {
        format!("The saved physics bake ({frames} frames) is out of date: Bake again to play")
    } else {
        format!("Physics bake of {frames} frames restored: press play")
    }
}

/// The live (current, not stale) bake of the open document: its frame range, each baked cloth
/// piece's positions at every frame after the first, and each hair piece's coat, rig and
/// headings. For export.
pub(crate) struct BakeView {
    pub start: u32,
    pub end: u32,
    pub cloth: Vec<(u64, Vec<Vec<Vec3>>)>,
    pub hair: Vec<BakedHair>,
}

/// A hair piece's id, coat, rig and baked headings.
pub(crate) type BakedHair = (u64, Arc<Coat>, GuideRig, Arc<Vec<Vec<Vec2>>>);

pub(crate) fn live_bake(ed: &Editor) -> Option<BakeView> {
    let cache = ed.live_cache()?;
    Some(BakeView {
        start: cache.start,
        end: cache.end,
        cloth: cache.cloth.iter().map(|t| (t.piece, t.frames.iter().map(Quantized::decode).collect())).collect(),
        hair: cache.hair.iter().map(|t| (t.piece, Arc::clone(&t.coat), t.rig.clone(), Arc::clone(&t.frames))).collect(),
    })
}

/// Hair solver settings a hair role becomes (as `simulate` sets them), for export.
pub(crate) fn hair_solver(role: &HairRole, rig: &GuideRig, air_drag: f32) -> Vec<(String, f32)> {
    let mean = rig.lengths.iter().sum::<f32>() / rig.len().max(1) as f32;
    vec![
        ("damping".into(), 1.0 - 0.5 * role.damping.clamp(0.0, 1.0)),
        ("rest_shape".into(), 0.004 + 0.25 * role.stiffness * role.stiffness),
        ("rest_shape_root".into(), 1.0),
        ("rest_shape_tip".into(), 0.15),
        ("bend_compliance".into(), 2e-4 + (1.0 - role.stiffness) * 1e-2),
        ("collision_radius".into(), 0.03 * mean),
        ("wind_drag".into(), 0.8 * role.wind_response),
        ("air_drag".into(), air_drag),
        ("substeps".into(), 2.0),
    ]
}

/// Points per simulated fur guide (for export and import).
pub(crate) const GUIDE_POINTS: usize = STRAND_POINTS;

/// Install a finished bake. Returns the status line.
pub(crate) fn finish(ed: &mut Editor, outcome: Outcome) -> String {
    let token = outcome.token;
    if ed.timeline.run.as_ref().is_none_or(|r| r.token != token) {
        return "Physics bake discarded".into();
    }
    ed.timeline.run = None;
    ed.timeline.live_run = None;
    let mut cache = outcome.cache;
    for track in &mut cache.cloth {
        track.template = ed.scene.get(track.piece).map(|p| p.mesh.clone());
    }
    let mb = cache.bytes() as f32 / 1_048_576.0;
    let what = if outcome.cancelled { "Bake stopped" } else { "Baked" };
    let status = format!(
        "{what}: frames {}–{} of {} piece{} ({mb:.1} MB). Press play.",
        cache.start,
        cache.end,
        cache.pieces(),
        if cache.pieces() == 1 { "" } else { "s" }
    );
    let (start, end) = (cache.start, cache.end);
    ed.timeline.cache = Some(cache);
    ed.timeline.stale = false;
    ed.timeline.shown = None;
    ed.timeline.display.clear();
    ed.timeline.show_bar = true;
    if std::mem::take(&mut ed.timeline.show_last) && end > start {
        // A drape: show where it came to rest; the play bar plays it from the start.
        ed.timeline.frame = end;
        ed.refresh_display();
        return format!(
            "{what}: frames {start}–{end} on the timeline. Play or scrub it, then Apply a frame to keep it \
             (change settings and Rebake to try again)."
        );
    }
    status
}

impl Editor {
    /// The scene's physics settings, or the defaults if it has none yet.
    pub(crate) fn physics(&self) -> Physics<u64> {
        self.scene.physics.clone().unwrap_or_default()
    }

    /// Change the settings. While `dragging`, the change is shown at once and recorded as one
    /// undo step when the drag ends (`physics_commit_edit`).
    pub(crate) fn physics_set(&mut self, mut next: Physics<u64>, dragging: bool) {
        next.sanitize();
        if self.scene.physics.as_ref() == Some(&next) {
            return;
        }
        let previous = self.scene.physics.clone();
        if dragging {
            if self.timeline.edit_before.is_none() {
                self.timeline.edit_before = Some(previous);
            }
            self.scene.physics = Some(next);
        } else {
            let previous = self.timeline.edit_before.take().unwrap_or(previous);
            self.scene.physics = Some(next);
            self.history.record("Physics settings", Step::Physics { previous });
        }
    }

    pub(crate) fn physics_commit_edit(&mut self) {
        if let Some(previous) = self.timeline.edit_before.take()
            && previous != self.scene.physics
        {
            self.history.record("Physics settings", Step::Physics { previous });
        }
    }

    pub(crate) fn physics_set_role(&mut self, piece: u64, role: Role) {
        let Some(p) = self.scene.get(piece) else { return };
        if !can_be(p, role) {
            self.status = match role {
                Role::Hair(_) => format!("{} has no fur: grow fur on it first (Fur panel).", p.name),
                _ => format!("{} can't be cloth: it needs a plain mesh without subdivision levels.", p.name),
            };
            return;
        }
        let mut next = self.physics();
        next.set_role(piece, role);
        self.physics_set(next, false);
    }

    pub(crate) fn physics_open(&mut self) {
        self.timeline.show_panel = true;
        self.timeline.show_bar = true;
        self.timeline.collapsed = false;
        let p = self.physics();
        if self.timeline.frame < p.start || self.timeline.frame > p.end {
            self.timeline.frame = p.start;
        }
    }

    pub(crate) fn physics_baking(&self) -> Option<Progress> {
        self.timeline.run.as_ref().and_then(|r| r.live.lock().ok().map(|l| *l))
    }

    /// What the solvers need from the scene: the settings and every simulated and colliding piece.
    fn physics_input(&self) -> Input {
        let physics = self.physics();
        let up = environment(&physics).up;
        let mut cloth = Vec::new();
        let mut hair = Vec::new();
        let mut bodies = Vec::new();
        let mut sources = Vec::new();
        for piece in self.scene.pieces.iter().filter(|p| p.visible && p.mesh.triangle_count() > 0) {
            let role = physics.role_of(piece.id);
            match role {
                Role::Cloth(c) if can_be(piece, role) => {
                    let thickness = if c.thickness > 0.0 { c.thickness } else { auto_thickness(&piece.mesh) };
                    cloth.push(ClothInput {
                        piece: piece.id,
                        positions: piece.mesh.positions.clone(),
                        triangles: piece.mesh.triangles.clone(),
                        pins: pin_weights(&piece.mesh, &c, up),
                        role: c,
                        thickness,
                    });
                }
                Role::Hair(h) if can_be(piece, role) => {
                    let Some(coat) = piece.fur.as_ref().and_then(|c| c.with_groom(&piece.mesh)) else { continue };
                    let Some(rig) = coat.guide_rig(&piece.mesh, STRAND_POINTS).filter(|r| !r.is_empty()) else {
                        continue;
                    };
                    // The host is still a body for cloth.
                    bodies.push((piece.mesh.positions.clone(), piece.mesh.triangles.clone()));
                    hair.push(HairInput {
                        piece: piece.id,
                        coat: Arc::new(coat),
                        mesh: Arc::new(piece.mesh.clone()),
                        rig,
                        role: h,
                    });
                }
                Role::None => continue,
                _ => bodies.push((piece.mesh.positions.clone(), piece.mesh.triangles.clone())),
            }
            sources.push((piece.id, versions(piece), fur_key(piece)));
        }
        Input { document: self.id, physics, sources, cloth, hair, bodies }
    }

    /// Simulate the frame range in the background.
    pub(crate) fn physics_bake(&mut self) {
        if self.timeline.run.is_some() {
            return;
        }
        // A bake replaces live frames: stop the live solver.
        self.timeline.live_run = None;
        self.timeline.live_waiting = false;
        let input = self.physics_input();
        if input.cloth.is_empty() && input.hair.is_empty() {
            self.status = "Nothing to simulate: set a piece's role to Cloth or Hair in Physics & animation, \
                           or use Tools > Drape garment."
                .into();
            self.timeline.show_panel = true;
            self.timeline.show_last = false;
            return;
        }
        self.anim_rest();
        let token = self.timeline.next_token;
        self.timeline.next_token += 1;
        let stop = Arc::new(AtomicBool::new(false));
        let live = Arc::new(Mutex::new(Progress::default()));
        let preview = Arc::new(Mutex::new(Preview::default()));
        self.timeline.run =
            Some(Run { token, stop: Arc::clone(&stop), live: Arc::clone(&live), preview: Arc::clone(&preview) });
        self.timeline.preview_shown = 0;
        self.timeline.show_bar = true;
        self.start_job("Bake physics".into(), Vec::new(), move || {
            let mut outcome = simulate(input, &stop, &live, &preview)?;
            outcome.token = token;
            Ok(JobResult::Physics(Box::new(outcome)))
        });
        if self.job.is_none() {
            self.timeline.run = None;
            self.timeline.show_last = false;
        }
    }

    /// Stop a bake; the frames finished so far are kept.
    pub(crate) fn physics_stop_bake(&mut self) {
        if let Some(run) = &self.timeline.run {
            run.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Bake, then show the last frame (Drape garment's Simulate).
    pub(crate) fn physics_bake_and_show_end(&mut self) {
        if self.timeline.run.is_some() {
            return;
        }
        self.timeline.show_last = true;
        self.physics_bake();
    }

    /// Why the bake is out of date, if it is (for the Rebake prompt).
    pub(crate) fn physics_stale_reason(&self) -> Option<&'static str> {
        let cache = self.timeline.cache.as_ref().filter(|c| c.document == self.id)?;
        if !self.timeline.stale && !cache_changed(&self.scene, cache) {
            return None;
        }
        let settings = self.scene.physics.clone().unwrap_or_default();
        Some(if settings != cache.settings { "Settings changed" } else { "Pieces changed" })
    }

    pub(crate) fn physics_clear_cache(&mut self) {
        self.timeline.live_run = None;
        self.timeline.live_waiting = false;
        self.anim_rest();
        self.timeline.cache = None;
        self.timeline.stale = false;
        self.status = "Physics cache cleared.".into();
    }

    /// The baked cache for the open document, if it is current.
    pub(crate) fn live_cache(&self) -> Option<&Cache> {
        self.timeline.cache.as_ref().filter(|c| c.document == self.id && !self.timeline.stale)
    }

    /// Show `frame` (clamped to the scene's range). Never changes the scene.
    pub(crate) fn anim_set_frame(&mut self, frame: u32) {
        let p = self.physics();
        self.timeline.frame = frame.clamp(p.start, p.end);
        self.refresh_display();
    }

    /// Play the scene's frame range. It always plays, like Blender's timeline: frames without
    /// baked data show the rest pose.
    pub(crate) fn anim_play(&mut self) {
        let p = self.physics();
        if self.timeline.live {
            // Live: keep a solver running that matches the scene, starting one if needed.
            let current = self.live_fills_cache() && self.physics_stale_reason().is_none();
            if !current && !self.live_start() {
                return;
            }
            if self.timeline.frame >= p.end {
                self.timeline.frame = p.start;
            }
            self.timeline.playing = true;
            self.timeline.clock = None;
            self.timeline.carry = 0.0;
            return;
        }
        if self.live_cache().is_none() {
            self.status = if self.physics_stale_reason().is_some() {
                format!(
                    "Playing frames {}–{}: the bake is out of date, so the rest pose shows. Rebake to see the motion.",
                    p.start, p.end
                )
            } else {
                format!("Playing frames {}–{}: nothing is baked yet, so the rest pose shows.", p.start, p.end)
            };
        }
        if self.timeline.frame >= p.end {
            self.timeline.frame = p.start;
        }
        self.timeline.playing = true;
        self.timeline.clock = None;
        self.timeline.carry = 0.0;
    }

    pub(crate) fn anim_pause(&mut self) {
        self.timeline.playing = false;
        self.timeline.clock = None;
    }

    /// Stop and go back to the rest pose (the first frame).
    pub(crate) fn anim_rest(&mut self) {
        self.anim_pause();
        self.timeline.frame = self.physics().start;
        self.timeline.shown = None;
        self.timeline.display.clear();
        self.timeline.fur.clear();
    }

    pub(crate) fn anim_step(&mut self, delta: i32) {
        self.anim_pause();
        let f = (self.timeline.frame as i64 + delta as i64).max(0) as u32;
        self.anim_set_frame(f);
    }

    /// Advance playback by real time and keep the display and cache state current.
    /// Returns whether to repaint soon (playing or baking).
    pub(crate) fn anim_poll(&mut self, now: Instant) -> bool {
        // A bake job that ended without reaching `finish` failed; its error is in the status.
        if self.timeline.run.is_some() && self.job.is_none() && !self.documents.iter().any(|d| d.job.is_some()) {
            self.timeline.run = None;
        }
        let live_limit = self.live_poll(now);
        if let Some(cache) = &self.timeline.cache
            && live_limit.is_none()
            && cache.document == self.id
            && !self.timeline.stale
            && cache_changed(&self.scene, cache)
        {
            // Out of date: the rest pose shows, and the playhead keeps going.
            self.timeline.stale = true;
            self.timeline.shown = None;
            self.timeline.display.clear();
            self.timeline.fur.clear();
        }
        // Editing while a frame is shown: go back to the rest pose the edit applies to.
        // While live, moving or sculpting a collider is part of the show: the solver restarts
        // from this frame with it (`live_poll`); editing a simulated piece goes back to rest.
        let editing_posed = live_limit.is_none()
            || self.scene.try_active().is_some_and(|a| self.timeline.display.iter().any(|(id, _)| *id == a.id));
        if !matches!(self.drag, Drag::None | Drag::Orbit | Drag::Pan | Drag::Zoom)
            && self.timeline.shown.is_some()
            && editing_posed
        {
            self.anim_rest();
            self.status = "Back to the rest pose while you edit; the physics frames stay baked.".into();
        }
        if self.timeline.playing {
            let p = self.physics();
            let fps = f32::from(p.fps.max(1));
            let last = self.timeline.clock.replace(now).unwrap_or(now);
            self.timeline.carry += now.saturating_duration_since(last).as_secs_f32().min(0.5);
            let advance = (self.timeline.carry * fps).floor();
            if advance >= 1.0 {
                self.timeline.carry -= advance / fps;
                let end = p.end;
                let mut f = self.timeline.frame.max(p.start) + advance as u32;
                // Live: never run past the frames the solver has finished; wait for it.
                self.timeline.live_waiting = false;
                if let Some(limit) = live_limit
                    && f > limit
                    && limit < end
                {
                    f = limit.max(self.timeline.frame);
                    self.timeline.carry = 0.0;
                    self.timeline.live_waiting = true;
                }
                if f > end {
                    if self.timeline.looping {
                        f = p.start + (f - end - 1) % (end - p.start + 1);
                    } else {
                        f = end;
                        self.timeline.playing = false;
                    }
                }
                self.timeline.frame = f;
            }
        }
        if !self.timeline.playing {
            self.timeline.live_waiting = false;
        }
        self.refresh_display();
        self.timeline.playing || self.timeline.run.is_some() || self.timeline.live_run.is_some()
    }

    fn refresh_display(&mut self) {
        // While baking, the viewport follows the bake.
        if let Some(run) = &self.timeline.run {
            let latest =
                run.preview.lock().ok().and_then(|p| {
                    (p.generation != self.timeline.preview_shown).then(|| (p.generation, p.cloth.clone()))
                });
            if let Some((generation, cloth)) = latest {
                self.timeline.preview_shown = generation;
                let mut display = std::mem::take(&mut self.timeline.display);
                for (id, positions) in cloth {
                    match display.iter_mut().find(|(d, _)| *d == id) {
                        Some((_, mesh)) => mesh.replace_positions((*positions).clone()),
                        None => {
                            if let Some(mut mesh) = self.scene.get(id).map(|p| p.mesh.clone())
                                && mesh.vertex_count() == positions.len()
                            {
                                mesh.replace_positions((*positions).clone());
                                display.push((id, mesh));
                            }
                        }
                    }
                }
                self.timeline.display = display;
                self.timeline.shown = None;
            }
            return;
        }
        let mut frame = self.timeline.frame;
        if self.live_fills_cache()
            && let Some(c) = &self.timeline.cache
        {
            // Scrubbed ahead of the live solver: show its latest frame until it gets there.
            frame = frame.min(c.end);
        }
        let current = self.live_cache().filter(|c| frame > c.start && frame <= c.end).is_some();
        if !current {
            self.timeline.shown = None;
            self.timeline.display.clear();
            self.timeline.fur.clear();
            return;
        }
        if self.timeline.shown == Some(frame) {
            return;
        }
        let cache = self.timeline.cache.as_ref().expect("live cache");
        let mut display = std::mem::take(&mut self.timeline.display);
        for track in &cache.cloth {
            let Some(positions) = cache.cloth_at(track.piece, frame) else { continue };
            match display.iter_mut().find(|(id, _)| *id == track.piece) {
                Some((_, mesh)) => mesh.replace_positions(positions),
                None => {
                    if let Some(mut mesh) = track.template.clone() {
                        mesh.replace_positions(positions);
                        display.push((track.piece, mesh));
                    }
                }
            }
        }
        let fur = cache.hair.iter().filter_map(|t| Some((t.piece, cache.hair_at(t, frame)?))).collect();
        self.timeline.display = display;
        self.timeline.fur = fur;
        self.timeline.shown = Some(frame);
    }

    /// Pieces drawn from the timeline's posed mesh instead of their own.
    /// Whether the live bake has frames of `piece`'s cloth after the first.
    pub(crate) fn anim_baked(&self, piece: u64) -> bool {
        self.live_cache().is_some_and(|c| c.end > c.start && c.cloth.iter().any(|t| t.piece == piece))
    }

    /// Whether the viewport shows a baked frame (or the bake in progress) instead of the rest pose.
    pub(crate) fn anim_showing(&self) -> bool {
        !self.timeline.display.is_empty() || !self.timeline.fur.is_empty()
    }

    pub(crate) fn anim_posed_pieces(&self) -> Vec<u64> {
        self.timeline.display.iter().map(|(id, _)| *id).collect()
    }

    pub(crate) fn anim_mesh_mut(&mut self, piece: u64) -> Option<&mut Mesh> {
        self.timeline.display.iter_mut().find(|(id, _)| *id == piece).map(|(_, m)| m)
    }

    /// Posed coats drawn in place of the pieces' own.
    pub(crate) fn anim_fur(&self) -> &[(u64, Arc<Coat>)] {
        &self.timeline.fur
    }

    /// Keep the shown frame as the new shape of every simulated piece, as one undo step.
    pub(crate) fn physics_apply_frame(&mut self) {
        let frame = self.timeline.frame;
        let Some(cache) = self.live_cache().filter(|c| frame > c.start && frame <= c.end) else {
            self.status = "Show a baked frame after the first to apply it.".into();
            return;
        };
        let mut cloth = Vec::new();
        for track in &cache.cloth {
            if let Some(p) = cache.cloth_at(track.piece, frame) {
                cloth.push((track.piece, p));
            }
        }
        let fur: Vec<_> = cache.hair.iter().filter_map(|t| Some((t.piece, cache.hair_at(t, frame)?))).collect();
        let mut steps = Vec::new();
        let doc = &mut self.documents[self.active_document];
        for (id, positions) in cloth {
            let Some(piece) = doc.scene.get_mut(id) else { continue };
            let previous = piece.mesh.clone();
            piece.mesh.replace_positions(positions);
            steps.push(Step::Topology { piece: id, previous, previous_multires: None });
        }
        for (id, coat) in fur {
            let Some(piece) = doc.scene.get_mut(id) else { continue };
            let previous = piece.fur.replace(coat);
            steps.push(Step::Fur { piece: id, previous });
        }
        if steps.is_empty() {
            return;
        }
        let n = steps.len();
        doc.history.record_compound(format!("Apply physics frame {frame}"), steps);
        self.timeline.live_run = None;
        self.timeline.live_waiting = false;
        self.anim_rest();
        self.timeline.stale = true;
        self.status = format!("Frame {frame} applied to {n} piece{} (one undo step).", if n == 1 { "" } else { "s" });
    }

    /// Screenshot scenes (`--demo` with `MEADOW_DEMO_PHYSICS=clothesline|hair|unbaked|live[:frame]`):
    /// a towel pinned to a clothesline in gusty wind, or a furry sphere in wind, baked and shown
    /// at `frame`; `unbaked` is the clothesline playing from `frame` with nothing baked; `live` plays
    /// it with Live physics on, simulating as it plays up to `frame`.
    pub(crate) fn demo_physics(&mut self, kind: &str, frame: Option<u32>) {
        let mut physics = Physics::<u64> {
            wind_speed: 6.0,
            gust: 0.7,
            gust_rate: 0.6,
            turbulence: 0.35,
            turbulence_scale: 0.4,
            fps: 30,
            start: 1,
            end: 90,
            seed: 3,
            ..Default::default()
        };
        let scene = if kind == "hair" {
            let mut ball = Piece::new("Furry ball", oxy_mesh::primitives::icosphere(4, 0.5));
            let mut settings = oxy_mesh::fur::Settings::for_span(1.0);
            settings.length = 0.22;
            settings.spacing = 0.022;
            settings.width = 0.006;
            let coat = Coat::generate(&ball.mesh.to_data(), settings).with_groom(&ball.mesh);
            ball.fur = coat.map(Arc::new);
            ball.fur_colors = Some(oxy_mesh::fur::Colors::new([196, 150, 92], Some([245, 228, 190])));
            physics.wind_dir = Vec3::X;
            physics.wind_speed = 6.0;
            physics.set_role(ball.id, Role::Hair(HairRole { stiffness: 0.12, ..Default::default() }));
            oxy_doc::Scene::new(ball)
        } else {
            let post = |x: f32| {
                let mut m = oxy_mesh::primitives::cylinder(16, 0.04, 1.9);
                let moved = m.positions.iter().map(|p| *p + Vec3::new(x, 0.95, 0.0)).collect();
                m.replace_positions(moved);
                m
            };
            let mut scene = oxy_doc::Scene::new(Piece::new("Post left", post(-1.0)));
            scene.pieces.push(Piece::new("Post right", post(1.0)));
            let line: Vec<Vec3> = (0..=20)
                .map(|i| {
                    let t = i as f32 / 20.0;
                    Vec3::new(-1.0 + 2.0 * t, 1.78 - 0.06 * (1.0 - (2.0 * t - 1.0).powi(2)), 0.0)
                })
                .collect();
            scene.pieces.push(Piece::new("Clothesline", oxy_mesh::primitives::tube(&line, &[0.008; 21], 8, true)));
            // A towel hanging from the line: a vertical sheet in the xy plane.
            let mut towel = oxy_mesh::primitives::plane(28, 1.0);
            let hung = towel.positions.iter().map(|p| Vec3::new(p.x * 0.7, 1.76 + (p.z - 0.5) * 0.95, 0.03)).collect();
            towel.replace_positions(hung);
            let towel = Piece::new("Towel", towel);
            let mut ground = oxy_mesh::primitives::plane(4, 4.0);
            let lowered = ground.positions.iter().map(|p| *p + Vec3::Y * 0.0).collect();
            ground.replace_positions(lowered);
            let ground = Piece::new("Ground", ground);
            physics.set_role(
                towel.id,
                // A heavy towel: denim's weight and stiffness.
                Role::Cloth(ClothRole { preset: 2, pin_mask: false, pin_above: Some(0.985), ..Default::default() }),
            );
            physics.wind_dir = Vec3::new(0.15, 0.05, 1.0);
            physics.wind_speed = 3.5;
            physics.floor = true;
            scene.pieces.push(towel);
            scene.pieces.push(ground);
            scene
        };
        let mut scene = scene;
        let active = scene.pieces.len().saturating_sub(if kind == "hair" { 1 } else { 2 });
        scene.physics = Some(physics);
        self.replace_document(scene, None);
        self.scene.set_active(active);
        self.frame();
        if kind == "hair" {
            // Side on to the wind (+x), a little from above.
            self.camera.pitch = 0.25;
            self.camera.distance *= 1.15;
        } else {
            // A three-quarter view, so wind toward the viewer reads as motion.
            self.camera.yaw += 0.75;
            self.camera.pitch = 0.22;
            self.camera.distance *= 0.8;
        }
        self.physics_open();
        self.timeline.show_panel = std::env::var("MEADOW_DEMO_PHYSICS_PANEL").is_ok();
        if kind == "unbaked" {
            // Playing with nothing baked: the playhead runs, the pieces stay at rest.
            self.anim_set_frame(frame.unwrap_or(40));
            self.anim_play();
            return;
        }
        if kind == "live" {
            // Live physics playing the clothesline, simulated as it plays up to `frame`.
            let target = frame.unwrap_or(45);
            self.physics_set_live(true);
            self.anim_play();
            let deadline = Instant::now() + Duration::from_secs(300);
            while self.timeline.frame < target && self.live_running() && Instant::now() < deadline {
                self.anim_poll(Instant::now());
                std::thread::sleep(Duration::from_millis(5));
            }
            return;
        }
        self.physics_bake();
        let deadline = Instant::now() + Duration::from_secs(900);
        while self.job.is_some() && Instant::now() < deadline {
            self.poll_job();
            std::thread::sleep(Duration::from_millis(20));
        }
        if let Some(f) = frame {
            self.anim_set_frame(f);
        }
    }
}

/// Collider pieces' meshes, for tests.
#[cfg(test)]
fn moved_vertices(a: &[Vec3], b: &[Vec3]) -> usize {
    a.iter().zip(b).filter(|(x, y)| x != y).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_doc::Scene;
    use oxy_mesh::primitives;

    fn wait_job(e: &mut Editor) {
        let deadline = Instant::now() + Duration::from_secs(120);
        while e.job.is_some() && Instant::now() < deadline {
            e.poll_job();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(e.job.is_none(), "job did not finish");
    }

    /// A small towel pinned along its top edge above a sphere, in gusty wind.
    fn towel_scene(e: &mut Editor) -> u64 {
        let mut scene = Scene::new(Piece::new("Body", primitives::icosphere(2, 0.3)));
        let mut towel = primitives::plane(10, 0.6);
        let hung = towel.positions.iter().map(|p| Vec3::new(p.x, 0.9 + (p.z - 0.3), 0.4)).collect();
        towel.replace_positions(hung);
        let towel = Piece::new("Towel", towel);
        let id = towel.id;
        let mut physics = Physics::<u64> { start: 1, end: 13, fps: 30, ..Default::default() };
        physics.set_role(id, Role::Cloth(ClothRole { pin_mask: false, pin_above: Some(0.95), ..Default::default() }));
        scene.pieces.push(towel);
        scene.physics = Some(physics);
        e.replace_document(scene, None);
        e.scene.set_active(1);
        id
    }

    #[test]
    fn baking_fills_the_cache_and_scrubbing_shows_frames_without_touching_the_scene() {
        let mut e = Editor::for_tests();
        let towel = towel_scene(&mut e);
        let rest = e.scene.get(towel).unwrap().mesh.positions.clone();
        let revision = e.history.revision();
        e.physics_bake();
        assert!(e.job.is_some(), "the bake runs as a background job");
        wait_job(&mut e);
        let cache = e.timeline.cache.as_ref().expect("baked");
        assert_eq!((cache.start, cache.end), (1, 13), "{}", e.status);
        assert_eq!(cache.cloth[0].frames.len(), 12, "every frame after the first is stored");
        // Frame 1 is the rest pose exactly; later frames moved.
        assert_eq!(cache.cloth_at(towel, 1).unwrap(), rest);
        let k = cache.cloth_at(towel, 9).unwrap();
        assert!(moved_vertices(&rest, &k) > 20);
        e.anim_set_frame(9);
        assert_eq!(e.anim_posed_pieces(), vec![towel]);
        let shown = e.anim_mesh_mut(towel).unwrap().positions.clone();
        let extent = rest.iter().chain(&k).fold(0.0f32, |m, p| m.max(p.abs().max_element()));
        for (a, b) in shown.iter().zip(&k) {
            assert!(a.distance(*b) <= extent * 1e-4, "frame 9 is drawn: {a} vs {b}");
        }
        assert_eq!(e.scene.get(towel).unwrap().mesh.positions, rest, "scrubbing leaves the scene alone");
        // Playing advances by real time and never records history.
        e.anim_set_frame(1);
        e.anim_play();
        let t0 = Instant::now();
        e.anim_poll(t0);
        e.anim_poll(t0 + Duration::from_millis(200));
        assert!(e.timeline.frame >= 6 && e.timeline.frame <= 8, "30 fps for 0.2 s: frame {}", e.timeline.frame);
        e.anim_poll(t0 + Duration::from_millis(600));
        assert!(e.timeline.playing, "looping");
        assert_eq!(e.history.revision(), revision, "playback makes no undo steps");
        // Stopping restores the rest pose exactly.
        e.anim_rest();
        assert!(e.anim_posed_pieces().is_empty());
        assert_eq!(e.scene.get(towel).unwrap().mesh.positions, rest);
        assert!(!e.is_modified());
    }

    #[test]
    fn applying_a_frame_is_one_undo_step_and_edits_mark_the_cache_stale() {
        let mut e = Editor::for_tests();
        let towel = towel_scene(&mut e);
        let rest = e.scene.get(towel).unwrap().mesh.positions.clone();
        e.physics_bake();
        wait_job(&mut e);
        e.anim_set_frame(12);
        let expected = e.timeline.cache.as_ref().unwrap().cloth_at(towel, 12).unwrap();
        let revision = e.history.revision();
        e.physics_apply_frame();
        assert!(e.status.starts_with("Frame 12 applied"), "{}", e.status);
        assert_eq!(e.scene.get(towel).unwrap().mesh.positions, expected);
        assert_eq!(e.history.revision(), revision + 1, "one undo step");
        assert!(e.anim_posed_pieces().is_empty());
        e.undo();
        assert_eq!(e.scene.get(towel).unwrap().mesh.positions, rest, "one undo restores the towel");
        // The cache no longer matches the pieces: it's stale and shows nothing until rebaked.
        e.anim_poll(Instant::now());
        assert!(e.timeline.stale);
        e.anim_set_frame(5);
        assert!(e.anim_posed_pieces().is_empty());
        assert_eq!(e.physics_stale_reason(), Some("Pieces changed"));
        // It still plays, showing the rest pose, and says why.
        e.anim_play();
        assert!(e.timeline.playing);
        assert!(e.status.contains("out of date"), "{}", e.status);
        let t0 = Instant::now();
        e.anim_poll(t0);
        e.anim_poll(t0 + Duration::from_millis(100));
        assert!(e.timeline.frame > 5);
        assert!(e.anim_posed_pieces().is_empty(), "rest pose");
    }

    #[test]
    fn the_play_bar_plays_the_range_with_nothing_baked_and_shows_the_rest_pose() {
        let mut e = Editor::for_tests();
        let towel = towel_scene(&mut e);
        let rest = e.scene.get(towel).unwrap().mesh.positions.clone();
        let revision = e.history.revision();
        assert!(e.timeline.cache.is_none());
        e.anim_play();
        assert!(e.timeline.playing, "plays without a bake");
        assert!(e.status.contains("nothing is baked"), "{}", e.status);
        let t0 = Instant::now();
        assert!(e.anim_poll(t0), "keeps repainting while playing");
        e.anim_poll(t0 + Duration::from_millis(200));
        assert!((6..=8).contains(&e.timeline.frame), "30 fps for 0.2 s: frame {}", e.timeline.frame);
        assert!(e.anim_posed_pieces().is_empty(), "frames without data show the rest pose");
        // Past the end (13) it loops back to the start.
        e.anim_poll(t0 + Duration::from_millis(500));
        assert!(e.timeline.playing && e.timeline.frame <= 13, "looped to {}", e.timeline.frame);
        // Without looping it stops at the end.
        e.timeline.looping = false;
        e.anim_poll(t0 + Duration::from_millis(1000));
        assert_eq!(e.timeline.frame, 13);
        assert!(!e.timeline.playing);
        // Stepping and scrubbing move the playhead too.
        e.anim_step(-3);
        assert_eq!(e.timeline.frame, 10);
        e.anim_set_frame(99);
        assert_eq!(e.timeline.frame, 13, "clamped to the range");
        e.anim_rest();
        assert_eq!(e.timeline.frame, 1);
        assert_eq!(e.history.revision(), revision, "playback makes no undo steps");
        assert_eq!(e.scene.get(towel).unwrap().mesh.positions, rest);
        assert!(!e.is_modified());
    }

    #[test]
    fn friction_and_stiffness_change_the_fabric() {
        let base = Preset::Cotton.fabric();
        let f = cloth_fabric(&ClothRole { preset: 1, friction: Some(0.9), stiffness: Some(2.0), ..Default::default() });
        assert_eq!(f.friction, 0.9);
        assert_eq!((f.stretch, f.bend), (base.stretch * 2.0, base.bend * 2.0));
        assert_eq!(cloth_fabric(&ClothRole::default()), base);
    }

    #[test]
    fn a_dense_cloth_bakes_through_a_proxy_with_its_pins_exact() {
        let mut e = Editor::for_tests();
        // 260 x 260 vertices: above the proxy threshold.
        let mut sheet = primitives::plane(259, 2.0);
        assert!(sheet.vertex_count() > PROXY_ABOVE);
        for (p, m) in sheet.positions.iter().zip(&mut sheet.mask) {
            *m = if p.z < -0.99 { 1.0 } else { 0.0 };
        }
        let rest = sheet.positions.clone();
        let mask = sheet.mask.clone();
        let piece = Piece::new("Sheet", sheet);
        let id = piece.id;
        let mut physics =
            Physics::<u64> { start: 1, end: 6, wind: false, quality: 0, substeps: 1, ..Default::default() };
        physics.set_role(id, Role::Cloth(ClothRole::default()));
        let mut scene = Scene::new(piece);
        scene.physics = Some(physics);
        e.replace_document(scene, None);
        e.physics_bake();
        wait_job(&mut e);
        let cache = e.timeline.cache.as_ref().expect("baked");
        let last = cache.cloth_at(id, 6).unwrap();
        assert_eq!(last.len(), rest.len(), "every vertex is baked");
        let extent = 1.0;
        for ((a, b), m) in last.iter().zip(&rest).zip(&mask) {
            assert!(a.is_finite());
            if *m == 1.0 {
                assert!(a.distance(*b) <= extent * 1e-4, "pinned vertices stay: {a} vs {b}");
            }
        }
        let far = last.iter().zip(&rest).filter(|(_, b)| b.z > 0.9).map(|(a, _)| a.y).fold(f32::MAX, f32::min);
        assert!(far < -0.005, "the free side falls, y {far}");
    }

    #[test]
    fn settings_edits_undo_and_mark_the_cache_stale() {
        let mut e = Editor::for_tests();
        let towel = towel_scene(&mut e);
        e.physics_bake();
        wait_job(&mut e);
        assert!(!e.timeline.stale);
        let mut p = e.physics();
        p.wind_speed = 12.0;
        e.physics_set(p.clone(), true);
        p.wind_speed = 13.0;
        e.physics_set(p, true);
        let revision = e.history.revision();
        e.physics_commit_edit();
        assert_eq!(e.history.revision(), revision + 1, "a drag is one step");
        e.anim_poll(Instant::now());
        assert!(e.timeline.stale);
        e.undo();
        assert!(matches!(e.physics().role_of(towel), Role::Cloth(_)));
        assert_ne!(e.physics().wind_speed, 13.0);
        // A piece without fur can't be hair.
        e.physics_set_role(towel, Role::Hair(HairRole::default()));
        assert!(matches!(e.physics().role_of(towel), Role::Cloth(_)), "{}", e.status);
    }

    #[test]
    fn fur_in_wind_bakes_guide_headings_that_the_renderer_draws() {
        let mut e = Editor::for_tests();
        let mut ball = Piece::new("Ball", primitives::icosphere(3, 0.5));
        let mut settings = oxy_mesh::fur::Settings::for_span(1.0);
        settings.length = 0.12;
        settings.spacing = 0.05;
        ball.fur = Coat::generate(&ball.mesh.to_data(), settings).with_groom(&ball.mesh).map(Arc::new);
        let id = ball.id;
        let rest_coat = ball.fur.clone();
        let mut physics =
            Physics::<u64> { start: 1, end: 16, wind_dir: Vec3::X, wind_speed: 8.0, ..Default::default() };
        physics.set_role(id, Role::Hair(HairRole::default()));
        let mut scene = Scene::new(ball);
        scene.physics = Some(physics);
        e.replace_document(scene, None);
        e.physics_bake();
        wait_job(&mut e);
        let cache = e.timeline.cache.as_ref().expect("baked");
        assert_eq!(cache.hair.len(), 1, "{}", e.status);
        assert_eq!(cache.end, 16);
        e.anim_set_frame(16);
        let (piece, coat) = e.anim_fur()[0].clone();
        assert_eq!(piece, id);
        let mesh = &e.scene.get(id).unwrap().mesh;
        // Strands on the sides of the ball lean downwind (+x) at the last frame.
        let tips: Vec<Vec3> =
            coat.strands(mesh).map(|s| (s.transform.y_axis + s.transform.z_axis).truncate()).collect();
        let lean = tips.iter().map(|t| t.normalize_or_zero().x).sum::<f32>() / tips.len() as f32;
        assert!(lean > 0.05, "fur leans downwind on average: {lean}");
        assert_eq!(e.scene.get(id).unwrap().fur, rest_coat, "the piece's own coat is untouched");
        // Apply keeps the blown groom as one Fur step.
        e.physics_apply_frame();
        assert_eq!(e.scene.get(id).unwrap().fur.as_ref(), Some(&coat));
        e.undo();
        assert_eq!(e.scene.get(id).unwrap().fur, rest_coat);
    }

    #[test]
    fn a_stopped_bake_keeps_the_finished_frames() {
        let mut e = Editor::for_tests();
        towel_scene(&mut e);
        let mut p = e.physics();
        p.end = 400;
        e.physics_set(p, false);
        e.physics_bake();
        std::thread::sleep(Duration::from_millis(150));
        e.physics_stop_bake();
        wait_job(&mut e);
        let cache = e.timeline.cache.as_ref().expect("partial cache");
        assert!(cache.end < 400, "stopped at {}", cache.end);
        assert!(e.status.starts_with("Bake stopped"), "{}", e.status);
    }
}
