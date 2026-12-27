//! Drape garment: Tessera's XPBD cloth (crate `meadow-sim`) run on a whole piece.
//!
//! The active piece is the garment (any imported shirt, skirt, cape or plane) and the other
//! visible pieces, or the ones ticked, are the bodies it collides with. The simulation runs as
//! a background job (`Editor::start_job`) with progress, Stop and a live preview; the scene is
//! untouched until Apply, which records one vertex-move undo step. A dense garment is
//! simulated as a decimated proxy whose motion is carried back to every vertex
//! (`meadow_sim::Embedding`).

use crate::editor::{Editor, JobResult};
use glam::Vec3;
use meadow_sim::{Cloth, Collider, Embedding, Fabric, Preset, Quality};
use oxy_doc::Piece;
use oxy_mesh::Mesh;
use std::collections::BTreeSet;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

/// Garments with more vertices than this are simulated as a decimated proxy.
pub(crate) const PROXY_ABOVE: usize = 60_000;
/// Triangle budget of that proxy (about 15,000 vertices).
const PROXY_TRIANGLES: usize = 30_000;
/// Simulated time per frame.
const FRAME: f32 = 1.0 / 60.0;
/// "Simulate until settled" stops here at the latest.
const SETTLE_CAP: u32 = 1_500;
const QUALITY: [(&str, Quality); 3] =
    [("Fast", Quality::REALTIME), ("Balanced", Quality::BALANCED), ("High", Quality::HIGH)];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Axis {
    NegY,
    PosY,
    NegX,
    PosX,
    NegZ,
    PosZ,
}

impl Axis {
    const ALL: [Axis; 6] = [Axis::NegY, Axis::PosY, Axis::NegX, Axis::PosX, Axis::NegZ, Axis::PosZ];

    pub(crate) fn vec(self) -> Vec3 {
        match self {
            Axis::NegY => Vec3::NEG_Y,
            Axis::PosY => Vec3::Y,
            Axis::NegX => Vec3::NEG_X,
            Axis::PosX => Vec3::X,
            Axis::NegZ => Vec3::NEG_Z,
            Axis::PosZ => Vec3::Z,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Axis::NegY => "−Y (down)",
            Axis::PosY => "+Y (up)",
            Axis::NegX => "−X",
            Axis::PosX => "+X",
            Axis::NegZ => "−Z",
            Axis::PosZ => "+Z",
        }
    }
}

/// Everything the Drape window lets you choose.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Settings {
    /// The preset the fabric came from; None once stretch or bend is changed by hand.
    pub preset: Option<Preset>,
    pub fabric: Fabric,
    /// Index into `QUALITY`.
    pub quality: usize,
    pub gravity: bool,
    pub gravity_dir: Axis,
    /// Gap kept between the garment and the bodies, in scene units.
    pub thickness: f32,
    /// 0 slides freely over the bodies, 1 sticks where it lands.
    pub friction: f32,
    pub frames: u32,
    pub until_settled: bool,
    /// Masked vertices stay put (partly masked ones are held partly).
    pub pin_mask: bool,
    /// Pin everything above this fraction of the garment's height (against gravity).
    pub pin_above: Option<f32>,
    pub pin_group: Option<u32>,
    pub wind: bool,
    pub wind_dir: Axis,
    pub wind_speed: f32,
    pub self_collision: bool,
    /// Simulate the garment alone: gravity and pins, no bodies.
    pub single: bool,
    /// A floor under the lowest point of the garment and bodies.
    pub floor: bool,
}

impl Settings {
    fn new(mesh: &Mesh) -> Self {
        Self {
            preset: Some(Preset::Cotton),
            fabric: Preset::Cotton.fabric(),
            quality: 1,
            gravity: true,
            gravity_dir: Axis::NegY,
            thickness: default_thickness(mesh),
            friction: Preset::Cotton.fabric().friction,
            frames: 150,
            until_settled: false,
            pin_mask: true,
            pin_above: None,
            pin_group: None,
            wind: false,
            wind_dir: Axis::PosZ,
            wind_speed: 3.0,
            self_collision: false,
            single: false,
            floor: false,
        }
    }

    pub(crate) fn set_preset(&mut self, preset: Preset) {
        self.preset = Some(preset);
        self.fabric = preset.fabric();
        self.friction = self.fabric.friction;
    }

    /// The direction "up" for pins and the floor: against gravity, or +Y without it.
    fn up(&self) -> Vec3 {
        if self.gravity { -self.gravity_dir.vec() } else { Vec3::Y }
    }
}

/// About 1% of the garment's size, and never less than a third of an edge, so the coarse
/// cloth triangles between contact points don't dip into the body.
fn default_thickness(mesh: &Mesh) -> f32 {
    let b = mesh.bounds();
    let diagonal = (b.max - b.min).length();
    (0.01 * diagonal).max(0.3 * mean_edge(&mesh.positions, &mesh.triangles)).max(1e-5)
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

/// What the background run shares with the window while it goes.
#[derive(Default)]
pub(crate) struct Live {
    pub frame: u32,
    pub total: u32,
    pub generation: u64,
    pub positions: Option<Arc<Vec<Vec3>>>,
    pub phase: &'static str,
}

struct Run {
    token: u64,
    stop: Arc<AtomicBool>,
    live: Arc<Mutex<Live>>,
}

/// A finished (or stopped) run, handed back through the job channel.
pub struct Outcome {
    token: u64,
    positions: Vec<Vec3>,
    frames: u32,
    settled: bool,
    proxy: Option<usize>,
    cancelled: bool,
}

pub(crate) struct Session {
    document: u64,
    piece: u64,
    versions: [u64; 3],
    pub settings: Settings,
    /// Ticked bodies (ignored in single-piece mode).
    pub colliders: BTreeSet<u64>,
    original: Arc<Mesh>,
    run: Option<Run>,
    next_token: u64,
    result: Option<Arc<Vec<Vec3>>>,
    preview: Option<Mesh>,
    shown: u64,
    note: String,
}

fn versions(mesh: &Mesh) -> [u64; 3] {
    [mesh.topology_version(), mesh.edit_version(), mesh.face_version()]
}

fn collider_candidate(piece: &Piece, garment: u64) -> bool {
    piece.id != garment && piece.visible && piece.mesh.triangle_count() > 0
}

impl Session {
    fn new(ed: &Editor, piece: &Piece) -> Self {
        Self {
            document: ed.id,
            piece: piece.id,
            versions: versions(&piece.mesh),
            settings: Settings::new(&piece.mesh),
            colliders: ed.scene.pieces.iter().filter(|p| collider_candidate(p, piece.id)).map(|p| p.id).collect(),
            original: Arc::new(piece.mesh.clone()),
            run: None,
            next_token: 1,
            result: None,
            preview: None,
            shown: 0,
            note: String::new(),
        }
    }

    fn matches(&self, ed: &Editor) -> bool {
        self.document == ed.id
            && ed
                .scene
                .try_active()
                .is_some_and(|p| p.id == self.piece && p.visible && versions(&p.mesh) == self.versions)
    }

    fn show(&mut self, positions: &[Vec3]) {
        let mesh = self.preview.get_or_insert_with(|| (*self.original).clone());
        mesh.replace_positions(positions.to_vec());
    }

    pub(crate) fn running(&self) -> bool {
        self.run.is_some()
    }

    pub(crate) fn has_result(&self) -> bool {
        self.result.is_some()
    }
}

/// Inputs for one run, copied from the scene so the worker owns them.
pub(crate) struct Input {
    pub positions: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    /// Per-vertex pin weight in `0..=1`.
    pub pins: Vec<f32>,
    pub bodies: Vec<(Vec<Vec3>, Vec<[u32; 3]>)>,
    pub settings: Settings,
}

/// Pin weights from the mask, a height and a face group.
pub(crate) fn pin_weights(mesh: &Mesh, s: &Settings) -> Vec<f32> {
    let mut w = if s.pin_mask { mesh.mask.clone() } else { vec![0.0; mesh.vertex_count()] };
    w.resize(mesh.vertex_count(), 0.0);
    if let Some(fraction) = s.pin_above {
        let up = s.up();
        let (lo, hi) =
            mesh.positions.iter().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.dot(up)), h.max(p.dot(up))));
        let cut = lo + fraction.clamp(0.0, 1.0) * (hi - lo);
        for (p, w) in mesh.positions.iter().zip(&mut w) {
            if p.dot(up) >= cut {
                *w = 1.0;
            }
        }
    }
    if let Some(group) = s.pin_group {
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

/// Run the drape. Called on the worker thread; also directly by tests.
pub(crate) fn simulate(input: Input, stop: &AtomicBool, live: &Mutex<Live>) -> Result<Outcome, String> {
    let Input { positions: rest, triangles, pins, bodies, settings: s } = input;
    if rest.is_empty() || triangles.is_empty() {
        return Err("The garment has no faces".into());
    }
    let set_phase = |phase| {
        if let Ok(mut l) = live.lock() {
            l.phase = phase;
        }
    };
    // A dense garment drapes as a decimated proxy bound to the full mesh.
    let mut proxy = None;
    let (sim_positions, sim_triangles, sim_pins) = if rest.len() > PROXY_ABOVE {
        set_phase("Building a simulation proxy");
        let coarse = oxy_topo::decimate(&Mesh::new(rest.clone(), triangles.clone()), PROXY_TRIANGLES).to_data();
        let embedding = Embedding::new(&rest, &coarse.positions, &coarse.triangles);
        let nearest = meadow_sim::nearest_points(&coarse.positions, &rest);
        let pins = nearest.iter().map(|&i| pins.get(i as usize).copied().unwrap_or(0.0)).collect();
        proxy = Some(embedding);
        (coarse.positions, coarse.triangles, pins)
    } else {
        (rest.clone(), triangles, pins.clone())
    };
    let edge = mean_edge(&sim_positions, &sim_triangles).max(1e-6);
    let thickness = s.thickness.max(1e-6);
    let mut fabric = s.fabric;
    fabric.margin = thickness;
    fabric.thickness = thickness * 0.5;
    fabric.friction = s.friction.clamp(0.0, 1.0);
    let mut quality = QUALITY[s.quality.min(QUALITY.len() - 1)].1;
    quality.self_collision = s.self_collision;
    let up = s.up();
    let floor = s.floor.then(|| {
        let all = sim_positions.iter().chain(bodies.iter().flat_map(|(p, _)| p.iter()));
        all.map(|p| p.dot(up)).fold(f32::MAX, f32::min)
    });
    set_phase("Preparing bodies");
    let mut cloth = Cloth::new(sim_positions, sim_triangles, fabric, quality);
    cloth.gravity = if s.gravity { s.gravity_dir.vec() * 9.81 } else { Vec3::ZERO };
    cloth.wind = if s.wind { s.wind_dir.vec() * s.wind_speed } else { Vec3::ZERO };
    cloth.up = up;
    cloth.ground = floor.map(|f| f - thickness);
    // Search a couple of edges past the margin, so a vertex that went into a closed body is
    // still found and pushed out; the hash cell matches that search radius.
    cloth.collision_reach = 2.0 * edge;
    let cell = 4.0 * thickness + cloth.collision_reach;
    if !s.single {
        for (p, t) in &bodies {
            cloth.add_collider(Collider::new(p, t, cell));
        }
    }
    cloth.pin_weights(&sim_pins);
    let size = {
        let (lo, hi) =
            rest.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(l, h), p| (l.min(*p), h.max(*p)));
        (hi - lo).length().max(1e-6)
    };
    let to_dense = |x: &[Vec3]| -> Vec<Vec3> {
        match &proxy {
            Some(embedding) => embedding
                .apply(x, &rest)
                .into_iter()
                .zip(&rest)
                .zip(&pins)
                .map(|((p, r), w)| p.lerp(*r, w.clamp(0.0, 1.0)))
                .collect(),
            None => x.to_vec(),
        }
    };
    let total = if s.until_settled { SETTLE_CAP } else { s.frames.max(1) };
    if let Ok(mut l) = live.lock() {
        l.total = total;
        l.phase = "Simulating";
    }
    let mut calm = 0;
    let mut settled = false;
    let mut frames = 0;
    let mut published = Instant::now();
    while frames < total {
        if stop.load(Ordering::Relaxed) {
            return Ok(Outcome {
                token: 0,
                positions: Vec::new(),
                frames,
                settled: false,
                proxy: None,
                cancelled: true,
            });
        }
        cloth.step(FRAME);
        frames += 1;
        if s.until_settled {
            // Settled: nothing moves faster than 3% of the garment's size per second for
            // a quarter of a second.
            calm = if cloth.max_speed_now() < 0.03 * size { calm + 1 } else { 0 };
            if frames >= 30 && calm >= 15 {
                settled = true;
                break;
            }
        }
        if published.elapsed() > Duration::from_millis(120) {
            if !cloth.x.iter().all(|p| p.is_finite()) {
                return Err("The simulation became unstable; try a higher quality or a larger thickness".into());
            }
            let positions = Arc::new(to_dense(&cloth.x));
            if let Ok(mut l) = live.lock() {
                l.frame = frames;
                l.generation += 1;
                l.positions = Some(positions);
            }
            published = Instant::now();
        }
    }
    if !cloth.x.iter().all(|p| p.is_finite()) {
        return Err("The simulation became unstable; try a higher quality or a larger thickness".into());
    }
    let positions = to_dense(&cloth.x);
    Ok(Outcome { token: 0, positions, frames, settled, proxy: proxy.as_ref().map(|_| cloth.x.len()), cancelled: false })
}

/// Apply a finished job's outcome to the open session. Returns the status line.
pub(crate) fn finish(ed: &mut Editor, outcome: Outcome) -> String {
    let token = outcome.token;
    let Some(session) = ed.drape.as_mut().filter(|s| s.run.as_ref().is_some_and(|r| r.token == token)) else {
        return "Drape cancelled".into();
    };
    session.run = None;
    if outcome.cancelled {
        session.result = None;
        session.preview = None;
        return "Drape stopped; the garment is unchanged".into();
    }
    let positions = Arc::new(outcome.positions);
    session.show(&positions);
    session.result = Some(positions);
    let how = if outcome.settled {
        format!("settled after {} frames", outcome.frames)
    } else {
        format!("{} frames", outcome.frames)
    };
    let proxy = outcome.proxy.map(|n| format!(" (simulated on a {n}-vertex proxy)")).unwrap_or_default();
    session.note = format!("Draped: {how}{proxy}.");
    format!("Drape ready: {how}{proxy}. Apply to keep it")
}

impl Editor {
    pub(crate) fn drape_open(&mut self) {
        self.pointer_up();
        if self.drape.as_ref().is_some_and(|s| s.running()) {
            return;
        }
        self.drape = None;
        if self.job_blocks_active() || self.dyntopo || !matches!(self.drag, crate::editor::Drag::None) {
            self.status = "Finish the current operation and turn off Dynamic detail before draping.".into();
            return;
        }
        let Some(piece) = self.scene.try_active() else {
            self.status = "Select the garment piece to drape.".into();
            return;
        };
        if !piece.visible || piece.link.is_some() || piece.multires.is_some() || piece.spheres.is_some() {
            self.status = "Drape needs a visible, editable mesh without subdivision levels.".into();
            return;
        }
        let session = Session::new(self, piece);
        self.cloth_cancel();
        self.drape = Some(session);
        self.status = "Drape garment: the active piece drapes over the ticked pieces.".into();
    }

    /// Start simulating with the session's settings.
    pub(crate) fn drape_run(&mut self) {
        let Some(session) = &self.drape else { return };
        if session.running() || !session.matches(self) {
            return;
        }
        let piece = self.scene.active();
        let mesh = &piece.mesh;
        let settings = session.settings.clone();
        let bodies = if settings.single {
            Vec::new()
        } else {
            self.scene
                .pieces
                .iter()
                .filter(|p| session.colliders.contains(&p.id) && collider_candidate(p, piece.id))
                .map(|p| (p.mesh.positions.clone(), p.mesh.triangles.clone()))
                .collect()
        };
        let input = Input {
            positions: mesh.positions.clone(),
            triangles: mesh.triangles.clone(),
            pins: pin_weights(mesh, &settings),
            bodies,
            settings,
        };
        let session = self.drape.as_mut().unwrap();
        let token = session.next_token;
        session.next_token += 1;
        let stop = Arc::new(AtomicBool::new(false));
        let live = Arc::new(Mutex::new(Live::default()));
        session.result = None;
        session.note.clear();
        session.run = Some(Run { token, stop: Arc::clone(&stop), live: Arc::clone(&live) });
        self.start_job("Drape garment".into(), Vec::new(), move || {
            let mut outcome = simulate(input, &stop, &live)?;
            outcome.token = token;
            Ok(JobResult::Drape(Box::new(outcome)))
        });
        if self.job.is_none() {
            // Another operation holds the worker; start_job said so in the status line.
            if let Some(session) = &mut self.drape {
                session.run = None;
            }
        }
    }

    /// Stop a run (the garment stays as it was) or close the window.
    pub(crate) fn drape_cancel(&mut self) {
        if let Some(session) = self.drape.take() {
            if let Some(run) = &session.run {
                run.stop.store(true, Ordering::Relaxed);
            }
            self.status = if session.running() || session.result.is_some() {
                "Drape cancelled; the garment is unchanged."
            } else {
                "Drape garment closed."
            }
            .into();
        }
    }

    /// Keep the draped shape as one undo step. The window stays open for another run.
    pub(crate) fn drape_apply(&mut self) {
        let Some(session) = self.drape.as_ref() else { return };
        if session.running() || !session.matches(self) {
            return;
        }
        let Some(positions) = session.result.clone() else { return };
        let doc = &mut self.documents[self.active_document];
        let piece = doc.scene.active_mut();
        let moved: Vec<u32> = piece
            .mesh
            .positions
            .iter()
            .zip(positions.iter())
            .enumerate()
            .filter_map(|(v, (a, b))| (a != b).then_some(v as u32))
            .collect();
        if moved.is_empty() {
            self.status = "Drape made no change.".into();
        } else {
            doc.history.begin("Drape garment", piece.id, &piece.mesh);
            let touched: BTreeSet<_> = moved.iter().map(|&v| piece.mesh.vertex_chunk(v)).collect();
            for chunk in touched {
                doc.history.touch(&piece.mesh, chunk);
            }
            piece.mesh.replace_positions((*positions).clone());
            doc.history.commit();
            self.status = format!("Drape applied: {} vertices moved.", moved.len());
        }
        let piece = self.scene.active();
        let (mesh, versions) = (Arc::new(piece.mesh.clone()), versions(&piece.mesh));
        let session = self.drape.as_mut().unwrap();
        session.original = mesh;
        session.versions = versions;
        session.result = None;
        session.preview = None;
        session.note.clear();
    }

    /// Keep the preview in step with the run. Returns whether a run is going.
    pub(crate) fn drape_poll(&mut self) -> bool {
        let Some(session) = &self.drape else { return false };
        let worker_busy = self.documents.iter().any(|d| d.job.is_some());
        if session.running() && !worker_busy {
            // The job ended without reaching `finish` (it failed): its error is in the status line.
            let session = self.drape.as_mut().unwrap();
            session.run = None;
            session.preview = None;
            return false;
        }
        if !session.running() && !session.matches(self) {
            self.drape = None;
            self.status = "Drape closed because the garment changed.".into();
            return false;
        }
        let session = self.drape.as_mut().unwrap();
        let Some(run) = &session.run else { return false };
        let latest = run
            .live
            .lock()
            .ok()
            .and_then(|l| (l.generation != session.shown).then(|| (l.generation, l.positions.clone())));
        if let Some((generation, Some(positions))) = latest {
            session.shown = generation;
            session.show(&positions);
        }
        true
    }

    /// Screenshot scene (`--demo` with `MEADOW_DEMO_DRAPE`): a cloth sheet above a sphere with
    /// the Drape window open, and with `simulate` the draped preview waiting for Apply.
    pub(crate) fn demo_drape(&mut self, simulate: bool) {
        let mut scene = oxy_doc::Scene::new(Piece::new("Body", oxy_mesh::primitives::icosphere(4, 0.6)));
        let mut sheet = oxy_mesh::primitives::plane(60, 2.0);
        let lifted: Vec<Vec3> = sheet.positions.iter().map(|p| *p + Vec3::Y * 0.8).collect();
        sheet.replace_positions(lifted);
        scene.pieces.push(Piece::new("Sheet", sheet));
        self.replace_document(scene, None);
        self.scene.set_active(1);
        self.frame();
        self.drape_open();
        if simulate {
            if let Some(s) = &mut self.drape {
                s.settings.frames = 180;
            }
            self.drape_run();
            let deadline = Instant::now() + Duration::from_secs(600);
            while self.job.is_some() && Instant::now() < deadline {
                self.poll_job();
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    /// The piece the drape preview replaces in the viewport.
    pub(crate) fn drape_piece(&self) -> Option<u64> {
        let session = self.drape.as_ref()?;
        (session.preview.is_some()
            && session.document == self.id
            && self.scene.try_active().is_some_and(|p| p.id == session.piece))
        .then_some(session.piece)
    }

    pub(crate) fn drape_preview(&mut self) -> Option<&mut Mesh> {
        self.drape.as_mut()?.preview.as_mut()
    }
}

/// The Drape garment window.
pub(crate) fn window(ctx: &egui::Context, ed: &mut Editor) {
    let running = ed.drape_poll();
    if running {
        ctx.request_repaint_after(Duration::from_millis(50));
    }
    let Some(session) = ed.drape.as_ref() else { return };
    let mut s = session.settings.clone();
    let mut colliders = session.colliders.clone();
    let (mut open, mut run, mut apply, mut cancel) = (true, false, false, false);
    let progress = session.run.as_ref().and_then(|r| r.live.lock().ok().map(|l| (l.frame, l.total, l.phase)));
    let garment = ed.scene.get(session.piece);
    let vertices = garment.map_or(0, |p| p.mesh.vertex_count());
    let groups: Vec<u32> = garment
        .map(|p| p.mesh.groups().iter().copied().collect::<BTreeSet<_>>().into_iter().take(64).collect())
        .unwrap_or_default();
    egui::Window::new("Drape garment")
        .open(&mut open)
        .default_pos(crate::ui::tool_window_pos(ctx, ed))
        .max_height(crate::ui::tool_window_max_height(ctx, ed))
        .default_height(crate::ui::tool_window_max_height(ctx, ed))
        .default_width(330.0)
        .min_width(280.0)
        .resizable(true)
        .show(ctx, |ui| {
            // Progress and the Simulate / Apply / Close row stay in view at the
            // bottom; the settings above them scroll when the window is short.
            egui::Panel::bottom("drape_actions").frame(egui::Frame::NONE).resizable(false).show(ui, |ui| {
                ui.add_space(4.0);
                if let Some((frame, total, phase)) = progress {
                    let fraction = if total > 0 { frame as f32 / total as f32 } else { 0.0 };
                    let text = if s.until_settled {
                        format!("{phase}: frame {frame}")
                    } else {
                        format!("{phase}: {frame} / {total}")
                    };
                    ui.add(egui::ProgressBar::new(fraction).text(text));
                } else if !session.note.is_empty() {
                    ui.label(&session.note);
                }
                ui.horizontal(|ui| {
                    if progress.is_some() {
                        cancel = ui.button("Stop").clicked();
                        ui.spinner();
                    } else {
                        let label = if session.has_result() { "Simulate again" } else { "Simulate" };
                        run = ui.button(label).clicked();
                        apply = ui
                            .add_enabled(session.has_result(), egui::Button::new("Apply"))
                            .on_hover_text("Keep the draped shape as one undo step.")
                            .clicked();
                        cancel = ui.button(if session.has_result() { "Cancel" } else { "Close" }).clicked();
                    }
                });
            });
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                ui.add_enabled_ui(progress.is_none(), |ui| {
                    let name = garment.map_or("?", |p| p.name.as_str());
                    ui.label(format!("Garment: {name} ({vertices} vertices)"));
                    if vertices > PROXY_ABOVE {
                        ui.weak("Dense garment: simulated on a lighter proxy, then carried back to every vertex.");
                    }
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut s.single, false, "Drape on pieces");
                        ui.radio_value(&mut s.single, true, "Single piece");
                    });
                    if !s.single {
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Bodies");
                            let summary = format!("{} ticked", colliders.len());
                            egui::ComboBox::from_id_salt("drape_bodies")
                                .selected_text(summary)
                                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                                .show_ui(ui, |ui| {
                                    let mut any = false;
                                    for piece in ed.scene.pieces.iter().filter(|p| collider_candidate(p, session.piece))
                                    {
                                        any = true;
                                        let mut on = colliders.contains(&piece.id);
                                        if ui.push_id(piece.id, |ui| ui.checkbox(&mut on, &piece.name)).inner.changed()
                                        {
                                            if on {
                                                colliders.insert(piece.id);
                                            } else {
                                                colliders.remove(&piece.id);
                                            }
                                        }
                                    }
                                    if !any {
                                        ui.label("No other visible pieces");
                                    }
                                });
                        });
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Fabric");
                        for preset in Preset::ALL {
                            if ui.selectable_label(s.preset == Some(preset), preset.label()).clicked() {
                                s.set_preset(preset);
                            }
                        }
                        if s.preset.is_none() {
                            ui.weak("Custom");
                        }
                    });
                    // Labels in a column on the left, sliders sized to what is left of
                    // the window, so nothing runs past its edge.
                    let slider_w = crate::ui::grid_slider_width(ui);
                    let (stretch, bend) = (s.fabric.stretch, s.fabric.bend);
                    egui::Grid::new("drape_fabric").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.spacing_mut().slider_width = slider_w;
                        ui.label("Stretch stiffness");
                        ui.add(egui::Slider::new(&mut s.fabric.stretch, 5.0e3..=3.0e5).logarithmic(true));
                        ui.end_row();
                        ui.label("Bend stiffness");
                        ui.add(egui::Slider::new(&mut s.fabric.bend, 2.0..=2.0e3).logarithmic(true));
                        ui.end_row();
                    });
                    if stretch != s.fabric.stretch || bend != s.fabric.bend {
                        s.preset = None;
                    }
                    ui.horizontal(|ui| {
                        ui.label("Quality");
                        for (i, (label, _)) in QUALITY.iter().enumerate() {
                            ui.selectable_value(&mut s.quality, i, *label);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut s.gravity, "Gravity");
                        ui.add_enabled_ui(s.gravity, |ui| axis_combo(ui, "drape_gravity", &mut s.gravity_dir));
                    });
                    egui::Grid::new("drape_contact").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.spacing_mut().slider_width = slider_w;
                        ui.label("Thickness");
                        ui.add(egui::Slider::new(&mut s.thickness, 1e-4..=1.0).logarithmic(true))
                            .on_hover_text("Gap kept between the garment and the bodies, in scene units.");
                        ui.end_row();
                        ui.label("Friction");
                        ui.add(egui::Slider::new(&mut s.friction, 0.0..=1.0));
                        ui.end_row();
                        ui.label("Frames");
                        ui.add_enabled(!s.until_settled, egui::Slider::new(&mut s.frames, 10..=1500))
                            .on_hover_text("Each frame is 1/60 of a second.");
                        ui.end_row();
                    });
                    ui.checkbox(&mut s.until_settled, "Simulate until settled");
                    ui.separator();
                    ui.checkbox(&mut s.pin_mask, "Pin masked vertices");
                    let mut above = s.pin_above.is_some();
                    let mut height = s.pin_above.unwrap_or(0.9);
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut above, "Pin above");
                        ui.spacing_mut().slider_width = (slider_w - 40.0).max(60.0);
                        ui.add_enabled(
                            above,
                            egui::Slider::new(&mut height, 0.0..=1.0)
                                .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
                        )
                        .on_hover_text("Pin every vertex above this fraction of the garment's height.");
                        ui.label("of height");
                    });
                    s.pin_above = above.then_some(height);
                    if !groups.is_empty() {
                        ui.horizontal(|ui| {
                            ui.label("Pin face group");
                            let text = s.pin_group.map_or_else(|| "None".into(), |g| format!("Group {g}"));
                            egui::ComboBox::from_id_salt("drape_group").selected_text(text).show_ui(ui, |ui| {
                                ui.selectable_value(&mut s.pin_group, None, "None");
                                for &g in &groups {
                                    ui.selectable_value(&mut s.pin_group, Some(g), format!("Group {g}"));
                                }
                            });
                        });
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut s.wind, "Wind");
                        ui.add_enabled_ui(s.wind, |ui| {
                            axis_combo(ui, "drape_wind", &mut s.wind_dir);
                            ui.add(egui::DragValue::new(&mut s.wind_speed).range(0.0..=30.0).speed(0.1).suffix(" m/s"));
                        });
                    });
                    ui.checkbox(&mut s.self_collision, "Self-collision")
                        .on_hover_text("Keep folds from passing through each other (slower).");
                    ui.checkbox(&mut s.floor, "Floor under everything");
                });
            });
        });
    if cancel || !open {
        ed.drape_cancel();
        return;
    }
    let session = ed.drape.as_mut().unwrap();
    if session.settings != s || session.colliders != colliders {
        session.settings = s;
        session.colliders = colliders;
    }
    if apply {
        ed.drape_apply();
    } else if run {
        ed.drape_run();
        ctx.request_repaint();
    }
}

fn axis_combo(ui: &mut egui::Ui, id: &str, axis: &mut Axis) {
    egui::ComboBox::from_id_salt(id).selected_text(axis.label()).show_ui(ui, |ui| {
        for a in Axis::ALL {
            ui.selectable_value(axis, a, a.label());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quick(single: bool) -> Settings {
        let mesh = oxy_mesh::primitives::plane(8, 1.0);
        Settings { single, frames: 40, ..Settings::new(&mesh) }
    }

    #[test]
    fn single_piece_hangs_from_its_masked_edge() {
        let mut mesh = oxy_mesh::primitives::plane(10, 1.0);
        for (p, m) in mesh.positions.iter().zip(&mut mesh.mask) {
            *m = if p.z < -0.49 { 1.0 } else { 0.0 };
        }
        let s = quick(true);
        let input = Input {
            positions: mesh.positions.clone(),
            triangles: mesh.triangles.clone(),
            pins: pin_weights(&mesh, &s),
            bodies: Vec::new(),
            settings: s,
        };
        let out = simulate(input, &AtomicBool::new(false), &Mutex::new(Live::default())).unwrap();
        for ((a, b), m) in out.positions.iter().zip(&mesh.positions).zip(&mesh.mask) {
            if *m == 1.0 {
                assert_eq!(a, b, "pinned edge stays");
            }
        }
        let lowest = out.positions.iter().map(|p| p.y).fold(f32::MAX, f32::min);
        assert!(lowest < -0.3, "the free edge falls, lowest {lowest}");
    }

    #[test]
    fn pins_from_height_and_face_group() {
        let mut mesh = oxy_mesh::primitives::plane(4, 1.0);
        let rotated: Vec<Vec3> = mesh.positions.iter().map(|p| Vec3::new(p.x, -p.z, 0.0)).collect();
        mesh.replace_positions(rotated);
        let s = Settings { pin_mask: false, pin_above: Some(0.9), ..quick(true) };
        let w = pin_weights(&mesh, &s);
        for (p, w) in mesh.positions.iter().zip(&w) {
            assert_eq!(*w, if p.y > 0.49 { 1.0 } else { 0.0 });
        }
        let mut groups = vec![0; mesh.triangle_count()];
        groups[0] = 7;
        mesh.set_groups(groups);
        let s = Settings { pin_mask: false, pin_group: Some(7), ..quick(true) };
        assert_eq!(pin_weights(&mesh, &s).iter().filter(|w| **w == 1.0).count(), 3);
    }

    #[test]
    fn stop_ends_a_run_without_positions() {
        let mesh = oxy_mesh::primitives::plane(6, 1.0);
        let s = quick(true);
        let input = Input {
            positions: mesh.positions.clone(),
            triangles: mesh.triangles.clone(),
            pins: vec![0.0; mesh.vertex_count()],
            bodies: Vec::new(),
            settings: s,
        };
        let out = simulate(input, &AtomicBool::new(true), &Mutex::new(Live::default())).unwrap();
        assert!(out.cancelled && out.positions.is_empty());
    }

    #[test]
    fn dense_garment_drapes_through_a_proxy() {
        // 260 x 260 vertices: above the proxy threshold.
        let mesh = oxy_mesh::primitives::plane(259, 2.0);
        assert!(mesh.vertex_count() > PROXY_ABOVE);
        let mut mask = vec![0.0; mesh.vertex_count()];
        for (p, m) in mesh.positions.iter().zip(&mut mask) {
            if p.z < -0.99 {
                *m = 1.0;
            }
        }
        let s = Settings { frames: 20, quality: 0, ..quick(true) };
        let input = Input {
            positions: mesh.positions.clone(),
            triangles: mesh.triangles.clone(),
            pins: mask.clone(),
            bodies: Vec::new(),
            settings: s,
        };
        let out = simulate(input, &AtomicBool::new(false), &Mutex::new(Live::default())).unwrap();
        assert!(out.proxy.is_some_and(|n| n < 20_000), "proxy {:?}", out.proxy);
        for ((a, b), m) in out.positions.iter().zip(&mesh.positions).zip(&mask) {
            assert!(a.is_finite());
            if *m == 1.0 {
                assert_eq!(a, b, "masked vertices stay exactly");
            }
        }
        let far = out
            .positions
            .iter()
            .zip(&mesh.positions)
            .filter(|(_, b)| b.z > 0.9)
            .map(|(a, _)| a.y)
            .fold(f32::MAX, f32::min);
        assert!(far < -0.05, "the free side falls, y {far}");
    }
}
