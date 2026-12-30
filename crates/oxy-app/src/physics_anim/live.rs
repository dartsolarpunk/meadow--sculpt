//! Live physics: with the play bar's Live switch on, play runs the cloth and hair solvers in
//! real time instead of playing a bake.
//!
//! A worker thread steps the scene's `Sim` a few frames ahead of the playhead and hands each
//! frame back; the UI thread appends it to the timeline's ordinary `Cache`, so everything that
//! works on a bake (scrubbing, Apply frame, saving the bake in the project, the Blender export)
//! works on frames simulated live. Playback waits for the solver instead of skipping frames.
//!
//! Changing a setting, moving a collider or editing a simulated piece while live restarts the
//! solver *from the frame on screen*: the frames before it are kept, later ones are dropped, and
//! the simulation carries on from that frame's positions and velocities with the new settings
//! (the worker keeps the last `STATES` frames' solver state for this; from older frames it
//! carries the positions only, starting at rest velocity). If the set of simulated pieces
//! changes, it starts over from the first frame.
//!
//! The solver's work per frame adapts to the device: when frames take longer than real time it
//! lightens the cloth solve in steps (`Sim::set_lightness`) and restores it when there is time
//! to spare. Lighter frames are marked in the cache, so a bake can still give the full quality.

use super::{Cache, ClothTrack, HairTrack, Input, Sim, SimFrame, SimState, cache_changed, on_pool};
use crate::editor::Editor;
use oxy_doc::bake::Quantized;
use std::collections::VecDeque;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

/// Solver states kept, so a change restarts from the frame on screen with its velocities.
const STATES: usize = 24;
/// Highest lightness level (`Sim::set_lightness`).
const MAX_LIGHTNESS: u8 = 3;
/// Least time between two restarts while something is being dragged.
const RESTART_EVERY: Duration = Duration::from_millis(120);

/// The worker running the live simulation.
pub(crate) struct LiveRun {
    stop: Arc<AtomicBool>,
    shared: Arc<Mutex<Shared>>,
    /// Restarts are numbered; frames from before the latest are dropped on arrival.
    epoch: u64,
    last_restart: Option<Instant>,
}

impl Drop for LiveRun {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Shared {
    /// Simulate up to this frame (counted from the range start, which is frame 0).
    target: u32,
    /// Frames finished and not yet taken by the UI: (epoch, frame number, frame).
    ready: Vec<(u64, u32, SimFrame)>,
    restart: Option<Restart>,
    /// Why the solver stopped, if it did.
    failed: Option<String>,
    /// The lightness the solver runs at now.
    lightness: u8,
}

struct Restart {
    epoch: u64,
    /// Continue from this frame.
    frame: u32,
    input: Input,
    /// Positions to continue from when the worker no longer holds that frame's state.
    fallback: SimState,
}

/// What the play bar shows about live playback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LiveStatus {
    /// The solver is behind the playhead, which waits for it.
    pub waiting: bool,
    /// 0 is the quality the settings ask for; higher is lighter, to keep up.
    pub lightness: u8,
    pub failed: bool,
}

fn worker(input: Input, stop: Arc<AtomicBool>, shared: Arc<Mutex<Shared>>) {
    let mut p = input.physics.clone();
    let Input { cloth, hair, bodies, .. } = input;
    let mut sim = on_pool(|| Sim::new(&p, cloth, hair, &bodies, None, None));
    let mut done = 0u32;
    let mut epoch = 0u64;
    let mut states: VecDeque<(u32, SimState)> = VecDeque::new();
    states.push_back((0, sim.state()));
    let mut lightness = 0u8;
    let mut times: VecDeque<f32> = VecDeque::new();
    let mut failed = false;
    while !stop.load(Ordering::Relaxed) {
        let (target, restart) = match shared.lock() {
            Ok(mut s) => (s.target, s.restart.take()),
            Err(_) => return,
        };
        if let Some(r) = restart {
            p = r.input.physics.clone();
            let Input { cloth, hair, bodies, .. } = r.input;
            // From the first frame everything starts at rest, bodies in their new places.
            let kept = states.iter().find(|(k, _)| *k == r.frame).map_or(&r.fallback, |(_, s)| s);
            let from = (r.frame > 0).then_some(kept);
            sim = on_pool(|| Sim::new(&p, cloth, hair, &bodies, from, Some(&sim)));
            sim.set_lightness(lightness);
            states.retain(|(k, _)| *k <= r.frame);
            if states.back().is_none_or(|(k, _)| *k != r.frame) {
                states.push_back((r.frame, sim.state()));
            }
            done = r.frame;
            epoch = r.epoch;
            failed = false;
            times.clear();
            continue;
        }
        let last = p.frame_count().saturating_sub(1);
        if failed || done >= target.min(last) {
            std::thread::sleep(Duration::from_millis(3));
            continue;
        }
        let t0 = Instant::now();
        let Some(frame) = on_pool(|| sim.frame(done + 1)) else {
            failed = true;
            if let Ok(mut s) = shared.lock() {
                s.failed = Some("The live simulation became unstable; try more substeps or a higher quality".into());
            }
            continue;
        };
        done += 1;
        states.push_back((done, sim.state()));
        while states.len() > STATES {
            states.pop_front();
        }
        // Keep up with real time: lighten the solve when frames run slow, and restore it when
        // there is time to spare. Only frames simulated while the playhead waits count as slow.
        let behind = target > done + 1;
        times.push_back(t0.elapsed().as_secs_f32());
        while times.len() > 30 {
            times.pop_front();
        }
        let budget = 1.0 / f32::from(p.fps.max(1));
        let recent = times.iter().rev().take(6).sum::<f32>() / times.len().min(6) as f32;
        let mean = times.iter().sum::<f32>() / times.len() as f32;
        if behind && times.len() >= 6 && recent > 0.9 * budget && lightness < MAX_LIGHTNESS {
            lightness += 1;
            sim.set_lightness(lightness);
            times.clear();
        } else if times.len() >= 30 && mean < 0.3 * budget && lightness > 0 {
            lightness -= 1;
            sim.set_lightness(lightness);
            times.clear();
        }
        match shared.lock() {
            Ok(mut s) => {
                s.ready.push((epoch, done, frame));
                s.lightness = lightness;
            }
            Err(_) => return,
        }
    }
}

impl Editor {
    /// Whether live playback has a solver running for the open document.
    pub(crate) fn live_running(&self) -> bool {
        self.timeline.live_run.is_some()
    }

    /// Turn the Live switch on or off. Off keeps the frames simulated so far, like a bake.
    pub(crate) fn physics_set_live(&mut self, on: bool) {
        if self.timeline.live == on {
            return;
        }
        self.timeline.live = on;
        if on {
            self.status = "Live physics on: press play to simulate in real time. Change settings or move \
                           colliders while it plays and it reacts from that frame."
                .into();
            if self.timeline.playing {
                self.live_start();
            }
        } else {
            self.timeline.live_run = None;
            self.timeline.live_waiting = false;
            self.status = "Live physics off: the frames simulated so far stay on the timeline.".into();
        }
    }

    /// Start the solver from the first frame, with the playhead there.
    pub(crate) fn live_start(&mut self) -> bool {
        self.timeline.live_run = None;
        if self.timeline.run.is_some() {
            self.status = "A bake is running: stop it to simulate live.".into();
            return false;
        }
        let input = self.physics_input();
        if input.cloth.is_empty() && input.hair.is_empty() {
            self.status = "Nothing to simulate live: set a piece's role to Cloth or Hair in Physics & \
                           animation, or use Tools > Drape garment."
                .into();
            return false;
        }
        let p = input.physics.clone();
        self.anim_rest();
        let cache = Cache {
            document: self.id,
            start: p.start,
            end: p.start,
            fps: p.fps,
            settings: p.clone(),
            sources: input.sources.clone(),
            cloth: input
                .cloth
                .iter()
                .map(|c| ClothTrack {
                    piece: c.piece,
                    rest: Arc::new(c.mesh.positions.clone()),
                    frames: Arc::new(Vec::new()),
                    template: c.mesh.clone(),
                    original: c.original.clone(),
                })
                .collect(),
            hair: input
                .hair
                .iter()
                .map(|h| HairTrack {
                    piece: h.piece,
                    coat: Arc::clone(&h.coat),
                    rig: h.rig.clone(),
                    frames: Arc::new(Vec::new()),
                })
                .collect(),
        };
        self.timeline.cache = Some(cache);
        self.timeline.stale = false;
        self.timeline.show_bar = true;
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(Shared { target: 1, ..Default::default() }));
        let (s, sh) = (Arc::clone(&stop), Arc::clone(&shared));
        let spawned =
            std::thread::Builder::new().name("meadow-live".into()).spawn(move || worker(input, s, sh)).is_ok();
        if !spawned {
            self.status = "Couldn't start the live simulation".into();
            return false;
        }
        self.timeline.live_run = Some(LiveRun { stop, shared, epoch: 0, last_restart: None });
        true
    }

    /// The play bar's view of live playback.
    pub(crate) fn live_status(&self) -> Option<LiveStatus> {
        let run = self.timeline.live_run.as_ref()?;
        let s = run.shared.lock().ok()?;
        Some(LiveStatus { waiting: self.timeline.live_waiting, lightness: s.lightness, failed: s.failed.is_some() })
    }

    /// Called from `anim_poll`: take finished frames, follow edits, and tell the solver how far
    /// to go. Returns the last frame the playhead may show now.
    pub(crate) fn live_poll(&mut self, now: Instant) -> Option<u32> {
        let run = self.timeline.live_run.as_ref()?;
        let document = self.timeline.cache.as_ref().map(|c| c.document);
        if document != Some(self.id) {
            // Another document is open now (or the cache was replaced): stop.
            self.timeline.live_run = None;
            self.timeline.live_waiting = false;
            return None;
        }
        let epoch = run.epoch;
        let (ready, failed) = match run.shared.lock() {
            Ok(mut s) => (std::mem::take(&mut s.ready), s.failed.take()),
            Err(_) => (Vec::new(), Some("The live simulation stopped".into())),
        };
        if let Some(why) = failed {
            self.status = why;
            self.timeline.live_run = None;
            self.timeline.live_waiting = false;
            self.anim_pause();
            return None;
        }
        let cache = self.timeline.cache.as_mut().expect("live cache");
        for (e, k, frame) in ready {
            let have = cache.end - cache.start;
            if e != epoch || k != have + 1 {
                continue;
            }
            for (track, x) in cache.cloth.iter_mut().zip(&frame.cloth) {
                Arc::make_mut(&mut track.frames).push(Quantized::new(x));
            }
            for (track, dirs) in cache.hair.iter_mut().zip(frame.hair) {
                Arc::make_mut(&mut track.frames).push(dirs);
            }
            cache.end += 1;
        }
        // Edits while live: restart from the frame on screen.
        if cache_changed(&self.scene, self.timeline.cache.as_ref().expect("live cache")) {
            let throttled = self
                .timeline
                .live_run
                .as_ref()
                .and_then(|r| r.last_restart)
                .is_some_and(|t| now.saturating_duration_since(t) < RESTART_EVERY);
            if !throttled {
                self.live_restart(now);
            }
        }
        let cache = self.timeline.cache.as_ref()?;
        let p = self.physics();
        let k = self.timeline.frame.saturating_sub(cache.start);
        let lookahead = (u32::from(p.fps) / 6).clamp(2, 8);
        let target = if self.timeline.playing { k + lookahead } else { k };
        if let Some(run) = &self.timeline.live_run
            && let Ok(mut s) = run.shared.lock()
        {
            s.target = target;
        }
        Some(cache.end)
    }

    /// Restart the solver at the frame on screen with the scene as it is now.
    fn live_restart(&mut self, now: Instant) {
        let input = self.physics_input();
        if input.cloth.is_empty() && input.hair.is_empty() {
            self.timeline.live_run = None;
            self.timeline.live_waiting = false;
            self.status = "Nothing to simulate live any more: no piece is Cloth or Hair.".into();
            return;
        }
        let Some(cache) = self.timeline.cache.as_mut() else { return };
        let p = &input.physics;
        let same_pieces = cache.cloth.len() == input.cloth.len()
            && cache.hair.len() == input.hair.len()
            && cache
                .cloth
                .iter()
                .zip(&input.cloth)
                .all(|(t, c)| t.piece == c.piece && t.rest.len() == c.mesh.vertex_count())
            && cache.hair.iter().zip(&input.hair).all(|(t, h)| t.piece == h.piece && t.rig.guides == h.rig.guides);
        if !same_pieces || p.start != cache.start || p.fps != cache.fps {
            // Different pieces or a different frame grid: start over.
            let playing = self.timeline.playing;
            if self.live_start() && playing {
                self.timeline.playing = true;
                self.timeline.clock = None;
            }
            return;
        }
        let last = p.end.max(p.start);
        let frame = self.timeline.frame.clamp(cache.start, cache.end.min(last));
        let k = frame - cache.start;
        let mut fallback = SimState::default();
        for (t, c) in cache.cloth.iter_mut().zip(&input.cloth) {
            Arc::make_mut(&mut t.frames).truncate(k as usize);
            t.rest = Arc::new(c.mesh.positions.clone());
            t.template = c.mesh.clone();
            t.original = c.original.clone();
            let x = if k == 0 { c.mesh.positions.clone() } else { t.frames[k as usize - 1].decode() };
            let v = vec![glam::Vec3::ZERO; x.len()];
            fallback.cloth.push((t.piece, x, v, Vec::new()));
        }
        for (t, h) in cache.hair.iter_mut().zip(&input.hair) {
            Arc::make_mut(&mut t.frames).truncate(k as usize);
            t.coat = Arc::clone(&h.coat);
            t.rig = h.rig.clone();
        }
        cache.end = frame;
        cache.settings = input.physics.clone();
        cache.sources = input.sources.clone();
        self.timeline.shown = None;
        let Some(run) = self.timeline.live_run.as_mut() else { return };
        run.epoch += 1;
        run.last_restart = Some(now);
        let restart = Restart { epoch: run.epoch, frame: k, input, fallback };
        if let Ok(mut s) = run.shared.lock() {
            s.ready.clear();
            s.restart = Some(restart);
            s.failed = None;
        }
    }

    /// Whether the open document's cache is being filled live.
    pub(crate) fn live_fills_cache(&self) -> bool {
        self.timeline.live_run.is_some() && self.timeline.cache.as_ref().is_some_and(|c| c.document == self.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use oxy_doc::physics::{ClothRole, Physics, Role};
    use oxy_doc::{Piece, Scene};
    use oxy_mesh::primitives;

    /// A small towel pinned along its top edge above a sphere (no wind, so runs repeat).
    fn towel_scene(e: &mut Editor) -> (u64, u64) {
        let mut scene = Scene::new(Piece::new("Body", primitives::icosphere(2, 0.3)));
        let body = scene.pieces[0].id;
        let mut towel = primitives::plane(32, 0.6);
        let hung = towel.positions.iter().map(|p| Vec3::new(p.x, 0.9 + (p.z - 0.3), 0.4)).collect();
        towel.replace_positions(hung);
        let towel = Piece::new("Towel", towel);
        let id = towel.id;
        let mut physics = Physics::<u64> { start: 1, end: 13, fps: 30, wind: false, ..Default::default() };
        physics.set_role(id, Role::Cloth(ClothRole { pin_mask: false, pin_above: Some(0.95), ..Default::default() }));
        scene.pieces.push(towel);
        scene.physics = Some(physics);
        e.replace_document(scene, None);
        e.scene.set_active(1);
        (id, body)
    }

    /// Poll as the UI would until `done` or a deadline.
    fn poll_until(e: &mut Editor, mut done: impl FnMut(&Editor) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done(e) && Instant::now() < deadline {
            e.anim_poll(Instant::now());
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(done(e), "timed out; frame {} status {}", e.timeline.frame, e.status);
    }

    #[test]
    fn live_play_simulates_ahead_of_the_playhead_and_matches_a_bake() {
        let mut e = Editor::for_tests();
        let (towel, _) = towel_scene(&mut e);
        let rest = e.scene.get(towel).unwrap().mesh.positions.clone();
        let revision = e.history.revision();
        e.physics_set_live(true);
        e.anim_play();
        assert!(e.timeline.playing && e.live_running(), "{}", e.status);
        assert_eq!(e.timeline.frame, 1);
        // Playback never shows a frame the solver hasn't finished.
        let mut seen_waiting_or_moving = false;
        // On a busy computer the solve is lightened to keep up, never before its seventh frame.
        let mut full = 6;
        poll_until(&mut e, |e| {
            let c = e.timeline.cache.as_ref().unwrap();
            if e.live_status().is_some_and(|s| s.lightness == 0) {
                full = full.max(c.end);
            }
            assert!(e.timeline.frame <= c.end, "playhead {} ahead of the solver {}", e.timeline.frame, c.end);
            c.end == 13
        });
        seen_waiting_or_moving |= e.timeline.frame > 1;
        assert!(seen_waiting_or_moving);
        let live: Vec<Vec<Vec3>> =
            (2..=13).map(|f| e.timeline.cache.as_ref().unwrap().cloth_at(towel, f).unwrap()).collect();
        assert!(super::super::moved_vertices(&rest, &live[10]) > 20, "the towel moves");
        assert_eq!(e.scene.get(towel).unwrap().mesh.positions, rest, "the scene keeps its rest pose");
        assert_eq!(e.history.revision(), revision, "live playback makes no undo steps");
        // Turning Live off keeps the frames, like a bake, and they scrub.
        e.physics_set_live(false);
        assert!(!e.live_running());
        assert!(e.live_cache().is_some_and(|c| c.end == 13));
        e.anim_set_frame(9);
        assert_eq!(e.anim_posed_pieces(), vec![towel]);
        // A bake of the same scene gives the same frames (same solver) as long as live ran at full quality.
        e.physics_bake();
        let deadline = Instant::now() + Duration::from_secs(60);
        while e.job.is_some() && Instant::now() < deadline {
            e.poll_job();
            std::thread::sleep(Duration::from_millis(2));
        }
        let cache = e.timeline.cache.as_ref().unwrap();
        for (f, x) in (2..=full).zip(&live) {
            let b = cache.cloth_at(towel, f).unwrap();
            let worst = b.iter().zip(x).map(|(a, b)| a.distance(*b)).fold(0.0f32, f32::max);
            assert!(worst < 2e-3, "frame {f} differs by {worst}");
        }
    }

    #[test]
    fn a_change_while_live_restarts_from_the_frame_on_screen() {
        let mut e = Editor::for_tests();
        let (towel, body) = towel_scene(&mut e);
        e.physics_set_live(true);
        e.anim_play();
        poll_until(&mut e, |e| e.timeline.cache.as_ref().unwrap().end >= 13);
        e.anim_pause();
        e.anim_set_frame(6);
        let kept: Vec<Vec<Vec3>> =
            (2..=6).map(|f| e.timeline.cache.as_ref().unwrap().cloth_at(towel, f).unwrap()).collect();
        let old_10 = e.timeline.cache.as_ref().unwrap().cloth_at(towel, 10).unwrap();
        // A strong wind from frame 6, blowing through the towel (it hangs in the xy plane, and
        // wind along it would only slide past).
        let mut p = e.physics();
        p.wind = true;
        p.wind_dir = Vec3::Z;
        p.wind_speed = 12.0;
        p.gust = 0.0;
        p.turbulence = 0.0;
        e.physics_set(p, false);
        e.anim_poll(Instant::now());
        let c = e.timeline.cache.as_ref().unwrap();
        assert_eq!(c.end, 6, "frames after the one on screen are dropped");
        assert!(e.physics_stale_reason().is_none(), "the live cache follows the new settings");
        for (f, x) in (2..=6).zip(&kept) {
            assert_eq!(&c.cloth_at(towel, f).unwrap(), x, "frame {f} is kept");
        }
        // Scrubbing ahead makes the solver fill in up to the playhead.
        e.anim_set_frame(10);
        poll_until(&mut e, |e| e.timeline.cache.as_ref().unwrap().end >= 10);
        let new_10 = e.timeline.cache.as_ref().unwrap().cloth_at(towel, 10).unwrap();
        let mean_dz = |x: &[Vec3]| x.iter().map(|p| p.z).sum::<f32>() / x.len() as f32;
        assert!(
            mean_dz(&new_10) > mean_dz(&old_10) + 1e-3,
            "the wind blows the towel along +z: {} vs {}",
            mean_dz(&new_10),
            mean_dz(&old_10)
        );
        // Moving a collider restarts too, and the scene's own pieces are untouched.
        let moved: Vec<Vec3> = e.scene.get(body).unwrap().mesh.positions.iter().map(|p| *p + Vec3::Z * 0.2).collect();
        e.documents[e.active_document].scene.get_mut(body).unwrap().mesh.replace_positions(moved);
        e.anim_poll(Instant::now());
        assert_eq!(e.timeline.cache.as_ref().unwrap().end, 10, "restarted from frame 10");
        assert!(e.live_running());
    }

    #[test]
    fn every_lightness_level_keeps_the_cloth_stable() {
        let mut e = Editor::for_tests();
        let (towel, _) = towel_scene(&mut e);
        let rest = e.scene.get(towel).unwrap().mesh.positions.clone();
        let top = rest.iter().map(|p| p.y).fold(f32::MIN, f32::max);
        for level in 0..=MAX_LIGHTNESS {
            let Input { physics, cloth, hair, bodies, .. } = e.physics_input();
            let mut sim = Sim::new(&physics, cloth, hair, &bodies, None, None);
            sim.set_lightness(level);
            let mut last = None;
            for k in 1..=10 {
                last = Some(sim.frame(k).unwrap_or_else(|| panic!("level {level} became unstable at frame {k}")));
            }
            let x = &last.unwrap().cloth[0];
            assert!(x.iter().all(|p| p.is_finite()), "level {level}");
            let reach = rest.iter().zip(x).map(|(a, b)| a.distance(*b)).fold(0.0f32, f32::max);
            assert!(reach < 0.5, "level {level}: the hanging towel stays put, not flying apart ({reach})");
            // The pinned top edge stays put at every level.
            for (a, b) in rest.iter().zip(x) {
                if a.y >= top - 1e-4 {
                    assert!(a.distance(*b) < 1e-3, "level {level}: pinned vertex moved");
                }
            }
        }
        // Back to level 0 gives the settings' own quality again.
        let Input { physics, cloth, hair, bodies, .. } = e.physics_input();
        let mut sim = Sim::new(&physics, cloth, hair, &bodies, None, None);
        let quality = |sim: &Sim| sim.cloth.as_ref().unwrap().quality;
        let base = quality(&sim);
        sim.set_lightness(MAX_LIGHTNESS);
        assert!(quality(&sim).iterations < base.iterations);
        assert!(quality(&sim).self_collision, "folds never pass through each other, however light");
        sim.set_lightness(0);
        assert_eq!(quality(&sim), base);
    }

    #[test]
    fn live_with_nothing_to_simulate_says_so() {
        let mut e = Editor::for_tests();
        e.replace_document(Scene::new(Piece::new("Ball", primitives::icosphere(2, 0.3))), None);
        e.physics_set_live(true);
        e.anim_play();
        assert!(!e.live_running());
        assert!(e.status.contains("Nothing to simulate live"), "{}", e.status);
    }
}
