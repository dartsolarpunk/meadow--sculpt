//! Physics and animation in glTF for Blender: the `MEADOW_tessera_physics` extension.
//!
//! The format is specified in `docs/formats/meadow-tessera-gltf.md` (the interchange contract
//! with the Tessera Projection Blender extension). In short, a `.glb` written here is plain
//! glTF 2.0 that every viewer and Blender's stock importer read:
//!
//! * one node and mesh per piece, in its rest pose;
//! * each baked cloth piece gets one morph target per exported frame (the first, the rest
//!   pose, included), and one
//!   animation, "Meadow physics", steps the morph weights (STEP interpolation) at the scene's
//!   frame rate, so the cloth plays in Blender as shape keys and an action without any add-on;
//! * the document-level extension `MEADOW_tessera_physics` (listed in `extensionsUsed`, never
//!   `extensionsRequired`) carries the environment, every piece's role and settings, cloth pin
//!   weights, and the simulated fur guides (rest polylines, root triangle and barycentric
//!   coordinates, baked polylines) for the Tessera add-on to set the scene up again.
//!
//! Reading back ([`crate::import_gltf_with_physics`]) restores the same data on the pieces the
//! importer makes, by vertex, through the importer's own welding.

use crate::scene::{ExportPiece, ExportStats, visible_geometry_mapped};
use crate::{Error, Result};
use glam::{Mat4, Vec2, Vec3};
use serde_json::{Value, json};
use std::path::Path;

/// Imported pieces (name, mesh) and the physics found for them.
pub type PhysicsImport = (Vec<(String, oxy_mesh::Mesh)>, Option<TesseraScene>);

/// The extension's name.
pub const EXTENSION: &str = "MEADOW_tessera_physics";
/// The extension version this crate writes and reads.
pub const VERSION: u64 = 1;
/// Exports keep baked frames (morph targets and hair points) under about this many bytes by
/// writing every Nth frame (`frame_step`).
pub const MAX_FRAME_BYTES: usize = 256 << 20;

/// Scene physics for the extension. Directions are unit vectors in glTF space (Y up), lengths
/// in metres (Meadow's scene units).
#[derive(Clone, Debug, PartialEq)]
pub struct TesseraScene {
    /// Frames per second.
    pub fps: u32,
    pub frame_start: u32,
    /// The last baked (or set) frame.
    pub frame_end: u32,
    pub environment: TesseraEnvironment,
    pub pieces: Vec<TesseraPiece>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TesseraEnvironment {
    /// Acceleration in m/s² (direction times strength), applied when `gravity_on`.
    pub gravity: Vec3,
    pub gravity_on: bool,
    /// Fraction of velocity lost per second to the air.
    pub air_drag: f32,
    pub wind: TesseraWind,
    pub floor: Option<f32>,
    /// "fast", "balanced" or "high".
    pub quality: String,
    pub substeps: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TesseraWind {
    pub on: bool,
    pub direction: Vec3,
    /// m/s.
    pub speed: f32,
    /// 0 steady to 1 very gusty.
    pub gust: f32,
    /// Gusts per second.
    pub gust_rate: f32,
    /// Swirl strength as a fraction of the speed.
    pub turbulence: f32,
    /// Swirl size in metres.
    pub swirl_size: f32,
    pub seed: u32,
    /// Wind only near `center`, fading to nothing at `radius`; full strength within
    /// `inner * radius`.
    pub zone: Option<(Vec3, f32, f32)>,
}

/// One piece's role. `piece` is the piece's place in the list exported (or imported).
#[derive(Clone, Debug, PartialEq)]
pub struct TesseraPiece {
    pub piece: usize,
    pub role: TesseraRole,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TesseraRole {
    None,
    Collider,
    Cloth(TesseraCloth),
    Hair(TesseraHair),
}

impl TesseraRole {
    pub fn key(&self) -> &'static str {
        match self {
            TesseraRole::None => "none",
            TesseraRole::Collider => "collider",
            TesseraRole::Cloth(_) => "cloth",
            TesseraRole::Hair(_) => "hair",
        }
    }
}

/// Fabric numbers of Meadow's cloth solver (XPBD), for reference on the Blender side.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Fabric {
    /// kg/m².
    pub density: f32,
    pub stretch: f32,
    pub shear: f32,
    pub bend: f32,
    pub damping: f32,
    pub friction: f32,
    pub drag: f32,
    pub lift: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TesseraCloth {
    /// "silk", "cotton", "denim", "leather", "cape" or "custom".
    pub preset: String,
    pub fabric: Fabric,
    /// Gap kept from bodies in metres (0: picked from the piece's size).
    pub thickness: f32,
    pub self_collision: bool,
    /// Pin where the sculpting mask is.
    pub pin_mask: bool,
    /// Pin everything above this fraction of the piece's height (against gravity).
    pub pin_above: Option<f32>,
    /// Pin this face group.
    pub pin_group: Option<u32>,
    /// The resulting pin weight (0..=1) of every point of the piece's mesh, or empty.
    pub pin_weights: Vec<f32>,
    /// Baked positions of every point of the piece's mesh, one list per frame after the
    /// first (the first is the rest pose), in scene space.
    pub frames: Vec<Vec<Vec3>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TesseraHair {
    /// 0 (free) to 1 (stiff).
    pub stiffness: f32,
    /// 0 to 1.
    pub damping: f32,
    pub wind_response: f32,
    pub collisions: bool,
    /// Solver settings these become (names as in the strand solver), for reference.
    pub solver: Vec<(String, f32)>,
    pub points_per_guide: usize,
    /// `count * points_per_guide` points, root first, in scene space.
    pub rest_points: Vec<Vec3>,
    /// Each guide's root triangle among the piece's mesh triangles. In a file: among the
    /// glTF primitive's triangles (index / 3).
    pub root_face: Vec<u32>,
    /// `(u, v)`: root = (1 - u - v)·A + u·B + v·C for the root triangle's corners A, B, C.
    pub root_bary: Vec<Vec2>,
    /// `frames * count * points_per_guide` points: the guides at each frame after the first
    /// (in a file, the samples include the first frame, the rest pose, as sample 0).
    pub baked_points: Vec<Vec3>,
}

impl TesseraHair {
    pub fn count(&self) -> usize {
        self.rest_points.len() / self.points_per_guide.max(1)
    }
}

/// The extension data as `gltf::build` takes it: JSON plus the binary parts it places.
pub(crate) struct PhysicsOut {
    pub root: Value,
    pub pieces: Vec<PieceOut>,
}

pub(crate) struct PieceOut {
    pub geom: usize,
    pub json: Value,
    pub hair: Option<HairOut>,
}

pub(crate) struct HairOut {
    pub rest_points: Vec<Vec3>,
    pub root_face: Vec<u32>,
    pub root_bary: Vec<Vec2>,
    pub baked_points: Vec<Vec3>,
}

const QUALITIES: [&str; 3] = ["fast", "balanced", "high"];

/// The step between exported frames that keeps the baked data under [`MAX_FRAME_BYTES`].
pub fn frame_step(scene: &TesseraScene) -> u32 {
    let per_frame: usize = scene
        .pieces
        .iter()
        .map(|p| match &p.role {
            TesseraRole::Cloth(c) => c.frames.first().map_or(0, |f| f.len() * 12),
            TesseraRole::Hair(h) => h.rest_points.len() * 12,
            _ => 0,
        })
        .sum();
    step_for(per_frame, scene.frame_end.saturating_sub(scene.frame_start) as usize)
}

fn step_for(bytes_per_frame: usize, frames: usize) -> u32 {
    bytes_per_frame.saturating_mul(frames).div_ceil(MAX_FRAME_BYTES).max(1) as u32
}

fn v3(v: Vec3) -> Value {
    json!(v.to_array())
}

/// A cloth piece's settings as the extension's piece row has them (`pin_weights` is an
/// accessor, so `null` here; the glTF writer fills it in). `morph_targets`: baked frames written.
pub(crate) fn cloth_json(c: &TesseraCloth, morph_targets: usize) -> Value {
    let f = c.fabric;
    json!({
        "preset": c.preset,
        "stretch": f.stretch, "bend": f.bend, "shear": f.shear, "density": f.density,
        "damping": f.damping, "friction": f.friction, "drag": f.drag, "lift": f.lift,
        "thickness": c.thickness,
        "self_collision": c.self_collision,
        "pins": {"mask": c.pin_mask, "above_height": c.pin_above, "face_group": c.pin_group},
        "pin_weights": Value::Null,
        "baked_morph_targets": morph_targets > 0,
        "morph_targets": morph_targets,
    })
}

/// A hair piece's settings as the extension's piece row has them, without the guide
/// accessors (the glTF writer adds them). `baked_frames`: samples written (the rest pose first).
pub(crate) fn hair_json(h: &TesseraHair, baked_frames: usize) -> Value {
    let solver: serde_json::Map<String, Value> = h.solver.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
    json!({
        "stiffness": h.stiffness, "damping": h.damping, "wind_response": h.wind_response,
        "collisions": h.collisions,
        "solver": solver,
        "guides": {"count": h.count(), "points_per_guide": h.points_per_guide.max(1), "baked_frames": baked_frames},
    })
}

pub(crate) fn environment_json(e: &TesseraEnvironment) -> Value {
    let w = &e.wind;
    json!({
        "gravity": v3(e.gravity),
        "gravity_on": e.gravity_on,
        "air_drag": e.air_drag,
        "wind": {
            "on": w.on, "direction": v3(w.direction), "speed": w.speed, "gust": w.gust,
            "gust_rate": w.gust_rate, "turbulence": w.turbulence, "swirl_size": w.swirl_size,
            "seed": w.seed,
            "zone": w.zone.map(|(c, r, i)| json!({"center": v3(c), "radius": r, "inner": i})),
        },
        "floor": {"on": e.floor.is_some(), "height": e.floor.unwrap_or(0.0)},
        "quality": e.quality,
        "substeps": e.substeps,
    })
}

/// Export `pieces` with `scene`'s physics to a `.glb` (or self-contained `.gltf`).
/// Pieces are matched to `scene.pieces` by place in `pieces`. Pieces without visible faces
/// are left out (with their physics).
pub fn export_with_physics(
    pieces: &[ExportPiece],
    scene: &TesseraScene,
    path: &Path,
    compression: crate::GltfCompression,
) -> Result<ExportStats> {
    let ext = crate::extension(path);
    if !matches!(ext.as_str(), "glb" | "gltf") {
        return Err(Error::Format("physics and animation export needs a .glb or .gltf file".into()));
    }
    let bytes = encode_with_physics(pieces, scene, &ext, compression)?;
    crate::write_atomic(path, &bytes.0)?;
    Ok(bytes.1)
}

/// [`export_with_physics`] to bytes; `ext` is "glb" or "gltf".
pub fn encode_with_physics(
    pieces: &[ExportPiece],
    scene: &TesseraScene,
    ext: &str,
    compression: crate::GltfCompression,
) -> Result<(Vec<u8>, ExportStats)> {
    let posed = pose(pieces, scene, None);
    let geoms = posed.geoms;
    if geoms.is_empty() {
        return Err(Error::Format("nothing to export (no visible faces)".into()));
    }
    let stats = ExportStats { pieces: geoms.len(), triangles: geoms.iter().map(|g| g.triangles.len()).sum() };
    let around = crate::gltf::Around { physics: Some(&posed.physics), ..Default::default() };
    let bytes = if ext == "gltf" {
        crate::gltf::write_gltf_embedded_with(&geoms, compression, &around).into_bytes()
    } else {
        crate::gltf::glb_parts(&geoms, compression, &around)?.concat()
    };
    Ok((bytes, stats))
}

/// Pieces with their physics, ready for the glTF writer.
pub(crate) struct Posed {
    pub geoms: Vec<crate::scene::Geometry>,
    /// Per geometry, its place in the pieces.
    pub pieces: Vec<usize>,
    pub physics: PhysicsOut,
}

/// The pieces' geometry with baked cloth as shapes, and the extension's data. `shown`: the frame
/// a file shows when nothing plays (none: the rest pose).
pub(crate) fn pose(pieces: &[ExportPiece], scene: &TesseraScene, shown: Option<u32>) -> Posed {
    let step = frame_step(scene);
    let total_frames = scene.frame_end.saturating_sub(scene.frame_start) as usize;
    // Samples: frame_start + k·step for k = 0, 1, ... (sample 0 is the rest pose), as the
    // Tessera side reads them (`frame_start, +step, ... <= frame_end`).
    let picked: Vec<usize> = (0..=total_frames).filter(|k| (*k as u32).is_multiple_of(step)).collect();
    let exported_end = scene.frame_start + picked.last().map_or(0, |&k| k as u32);
    let shown = shown.filter(|&f| f > scene.frame_start && f <= scene.frame_end).and_then(|f| {
        let k = (f - scene.frame_start) as usize;
        picked.iter().rposition(|&p| p <= k)
    });
    let mut geoms = Vec::new();
    let mut from = Vec::new();
    let mut outs = Vec::new();
    for (i, piece) in pieces.iter().enumerate() {
        let (mut g, remap, tri_remap) = visible_geometry_mapped(piece, None);
        if g.triangles.is_empty() {
            continue;
        }
        let geom = geoms.len();
        for p in scene.pieces.iter().filter(|p| p.piece == i) {
            let mut out = json!({"name": piece.name, "role": p.role.key()});
            let mut hair_out = None;
            match &p.role {
                TesseraRole::Cloth(c) => {
                    let m = piece.mesh;
                    let n = m.positions.len();
                    let baked = c.frames.len() >= total_frames && c.frames.iter().all(|f| f.len() == n);
                    let frames: Vec<&Vec<Vec3>> = if baked && total_frames > 0 {
                        picked.iter().map(|&k| if k == 0 { &m.positions } else { &c.frames[k - 1] }).collect()
                    } else {
                        Vec::new()
                    };
                    if !frames.is_empty() {
                        // The piece's other shapes stay, after the frames. A frame is the whole
                        // surface, so the first one has them added to the mesh without them.
                        let others = std::mem::take(&mut g.shapes);
                        let mut now = vec![Vec3::ZERO; g.positions.len()];
                        for (_, deltas, w) in &others {
                            now.iter_mut().zip(deltas).for_each(|(n, d)| *n += *d * *w);
                        }
                        g.shapes = frames
                            .iter()
                            .enumerate()
                            .map(|(t, f)| {
                                let mut dense = vec![Vec3::ZERO; g.positions.len()];
                                if picked[t] == 0 {
                                    dense.clone_from(&now);
                                } else {
                                    for (v, &r) in remap.iter().enumerate() {
                                        if r != u32::MAX {
                                            dense[r as usize] = f[v] - m.positions[v];
                                        }
                                    }
                                }
                                let frame = scene.frame_start + picked[t] as u32;
                                (format!("Frame {frame}"), dense, 0.0)
                            })
                            .chain(others)
                            .collect();
                        g.frames = Some(crate::scene::FrameTrack {
                            times: picked.iter().map(|&k| k as f32 / scene.fps.max(1) as f32).collect(),
                            hold: true,
                            shown,
                        });
                    }
                    if c.pin_weights.len() == n {
                        let mut pins = vec![Vec3::ZERO; g.positions.len()];
                        for (v, &r) in remap.iter().enumerate() {
                            if r != u32::MAX {
                                pins[r as usize].x = c.pin_weights[v];
                            }
                        }
                        g.pins = Some(pins);
                    }
                    out["cloth"] = cloth_json(c, frames.len());
                }
                TesseraRole::Hair(h) => {
                    let ppg = h.points_per_guide.max(1);
                    let count = h.count();
                    let per_frame = count * ppg;
                    let baked: Vec<Vec3> = if per_frame > 0
                        && total_frames > 0
                        && h.baked_points.len() >= total_frames * per_frame
                        && h.rest_points.len() >= per_frame
                    {
                        picked
                            .iter()
                            .flat_map(|&k| {
                                let frame = if k == 0 {
                                    &h.rest_points[..per_frame]
                                } else {
                                    &h.baked_points[(k - 1) * per_frame..k * per_frame]
                                };
                                frame.iter().copied()
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    out["hair"] = hair_json(h, baked.len() / per_frame.max(1));
                    hair_out = Some(HairOut {
                        rest_points: h.rest_points[..per_frame].to_vec(),
                        root_face: h
                            .root_face
                            .iter()
                            .map(|&t| tri_remap.get(t as usize).copied().unwrap_or(u32::MAX))
                            .collect(),
                        root_bary: h.root_bary.clone(),
                        baked_points: baked,
                    });
                }
                TesseraRole::None | TesseraRole::Collider => {}
            }
            outs.push(PieceOut { geom, json: out, hair: hair_out });
        }
        geoms.push(g);
        from.push(i);
    }
    let root = json!({
        "version": VERSION,
        "generator": format!("Meadow Sculpt {}", env!("CARGO_PKG_VERSION")),
        "units": "meter",
        "up": "+Y",
        "fps": scene.fps,
        "frame_start": scene.frame_start,
        "frame_end": exported_end.max(scene.frame_start),
        "frame_step": step,
        "environment": environment_json(&scene.environment),
    });
    Posed { geoms, pieces: from, physics: PhysicsOut { root, pieces: outs } }
}

/// What the importer knows about each piece it made, to place the extension's data.
pub(crate) struct NodeMeta {
    pub node: usize,
    pub mesh: usize,
    pub world: Mat4,
    /// The first primitive's POSITION values (node space).
    pub local: Vec<Vec3>,
    /// The first primitive's points: each one's point in the piece's mesh.
    pub map: Vec<u32>,
}

fn f(v: &Value, key: &str, default: f32) -> f32 {
    v.get(key).and_then(Value::as_f64).map_or(default, |x| x as f32)
}

fn vec3(v: &Value, default: Vec3) -> Vec3 {
    match v.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect::<Vec<_>>()) {
        Some(a) if a.len() == 3 => Vec3::new(a[0] as f32, a[1] as f32, a[2] as f32),
        _ => default,
    }
}

fn boolean(v: &Value, key: &str, default: bool) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(default)
}

/// Read the extension of `doc` for the imported pieces. `floats(accessor)` gives an
/// accessor's values and component count; `rest[i]` is piece `i`'s mesh positions.
/// Unknown or damaged parts are skipped; a newer major version is ignored.
pub(crate) fn read(
    doc: &Value,
    metas: &[NodeMeta],
    rest: &[&[Vec3]],
    floats: &dyn Fn(usize) -> Result<(Vec<f32>, usize)>,
) -> Option<TesseraScene> {
    let ext = doc.get("extensions")?.get(EXTENSION)?;
    if ext.get("version").and_then(Value::as_u64).is_none_or(|v| v != VERSION) {
        log::warn!("skipping {EXTENSION} of an unsupported version");
        return None;
    }
    let u = |key: &str, default: u32| ext.get(key).and_then(Value::as_u64).map_or(default, |x| x as u32);
    let fps = u("fps", 30).max(1);
    let frame_start = u("frame_start", 1);
    let frame_end = u("frame_end", frame_start).max(frame_start);
    let step = u("frame_step", 1).max(1);
    // Samples at frame_start + k·step, the first being the rest pose; read back as every
    // frame after the first.
    let exported = ((frame_end - frame_start) / step) as usize + 1;
    let total = (frame_end - frame_start) as usize;
    let env = ext.get("environment").unwrap_or(&Value::Null);
    let wind = env.get("wind").unwrap_or(&Value::Null);
    let floor = env.get("floor").unwrap_or(&Value::Null);
    let zone = wind
        .get("zone")
        .filter(|z| z.is_object())
        .map(|z| (vec3(z.get("center").unwrap_or(&Value::Null), Vec3::ZERO), f(z, "radius", 1.0), f(z, "inner", 0.5)));
    let environment = TesseraEnvironment {
        gravity: vec3(env.get("gravity").unwrap_or(&Value::Null), Vec3::new(0.0, -9.81, 0.0)),
        gravity_on: boolean(env, "gravity_on", true),
        air_drag: f(env, "air_drag", 0.05),
        wind: TesseraWind {
            on: boolean(wind, "on", wind.is_object()),
            direction: vec3(wind.get("direction").unwrap_or(&Value::Null), Vec3::Z),
            speed: f(wind, "speed", 0.0),
            gust: f(wind, "gust", 0.0),
            gust_rate: f(wind, "gust_rate", 0.5),
            turbulence: f(wind, "turbulence", 0.0),
            swirl_size: f(wind, "swirl_size", 0.5),
            seed: wind.get("seed").and_then(Value::as_u64).map_or(1, |s| s as u32),
            zone,
        },
        floor: boolean(floor, "on", false).then(|| f(floor, "height", 0.0)),
        quality: env
            .get("quality")
            .and_then(Value::as_str)
            .filter(|q| QUALITIES.contains(q))
            .unwrap_or("balanced")
            .to_owned(),
        substeps: env.get("substeps").and_then(Value::as_u64).map_or(2, |s| s as u32),
    };
    let accessor = |v: &Value, key: &str| v.get(key).and_then(Value::as_u64).map(|a| a as usize);
    let mut pieces = Vec::new();
    for p in ext.get("pieces").and_then(Value::as_array).map_or(&[][..], Vec::as_slice) {
        let Some(node) = p.get("node").and_then(Value::as_u64).map(|n| n as usize) else { continue };
        let Some(index) = metas.iter().position(|m| m.node == node) else { continue };
        let meta = &metas[index];
        let to_world = |points: Vec<f32>| -> Vec<Vec3> {
            points.as_chunks::<3>().0.iter().map(|c| meta.world.transform_point3(Vec3::new(c[0], c[1], c[2]))).collect()
        };
        let role = match p.get("role").and_then(Value::as_str) {
            Some("none") => TesseraRole::None,
            Some("collider") => TesseraRole::Collider,
            Some("cloth") => {
                let c = p.get("cloth").unwrap_or(&Value::Null);
                let pins = c.get("pins").unwrap_or(&Value::Null);
                let n = rest[index].len();
                let mut pin_weights = Vec::new();
                if let Some((w, 1)) = accessor(c, "pin_weights").and_then(|a| floats(a).ok())
                    && w.len() == meta.map.len()
                {
                    pin_weights = vec![0.0f32; n];
                    for (j, &m) in meta.map.iter().enumerate() {
                        if let Some(slot) = pin_weights.get_mut(m as usize) {
                            *slot = slot.max(w[j].clamp(0.0, 1.0));
                        }
                    }
                }
                // The node's morph targets are the baked frames.
                let mut frames = Vec::new();
                if boolean(c, "baked_morph_targets", false) {
                    let targets = doc
                        .get("meshes")
                        .and_then(|m| m.get(meta.mesh))
                        .and_then(|m| m.get("primitives"))
                        .and_then(|p| p.get(0))
                        .and_then(|p| p.get("targets"))
                        .and_then(Value::as_array)
                        .map_or(&[][..], Vec::as_slice);
                    for t in targets.iter().take(exported) {
                        let Some((d, 3)) = accessor(t, "POSITION").and_then(|a| floats(a).ok()) else { break };
                        if d.len() != meta.local.len() * 3 {
                            break;
                        }
                        let mut frame = rest[index].to_vec();
                        for (j, &m) in meta.map.iter().enumerate() {
                            let local = meta.local[j] + Vec3::new(d[3 * j], d[3 * j + 1], d[3 * j + 2]);
                            if let Some(slot) = frame.get_mut(m as usize) {
                                *slot = meta.world.transform_point3(local);
                            }
                        }
                        frames.push(frame);
                    }
                    if frames.len() != exported || exported < 2 {
                        if exported > 1 {
                            log::warn!("{EXTENSION}: cloth on node {node} has {} of {exported} frames", frames.len());
                        }
                        frames.clear();
                    }
                }
                let fabric = Fabric {
                    density: f(c, "density", 0.0),
                    stretch: f(c, "stretch", 0.0),
                    shear: f(c, "shear", 0.0),
                    bend: f(c, "bend", 0.0),
                    damping: f(c, "damping", 0.0),
                    friction: f(c, "friction", 0.0),
                    drag: f(c, "drag", 0.0),
                    lift: f(c, "lift", 0.0),
                };
                TesseraRole::Cloth(TesseraCloth {
                    preset: c.get("preset").and_then(Value::as_str).unwrap_or("cotton").to_owned(),
                    fabric,
                    thickness: f(c, "thickness", 0.0),
                    self_collision: boolean(c, "self_collision", false),
                    pin_mask: boolean(pins, "mask", false),
                    pin_above: pins.get("above_height").and_then(Value::as_f64).map(|x| x as f32),
                    pin_group: pins.get("face_group").and_then(Value::as_u64).map(|g| g as u32),
                    pin_weights,
                    frames: expand(frames, step as usize, total),
                })
            }
            Some("hair") => {
                let h = p.get("hair").unwrap_or(&Value::Null);
                let g = h.get("guides").unwrap_or(&Value::Null);
                let count = g.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
                let ppg = g.get("points_per_guide").and_then(Value::as_u64).unwrap_or(0) as usize;
                let per = count * ppg;
                let read3 = |key: &str| match accessor(g, key).and_then(|a| floats(a).ok()) {
                    Some((v, 3)) => to_world(v),
                    _ => Vec::new(),
                };
                let rest_points = read3("rest_points");
                if per == 0 || rest_points.len() != per {
                    log::warn!("{EXTENSION}: hair on node {node} has no usable guides");
                    continue;
                }
                let root_face = match accessor(g, "root_face").and_then(|a| floats(a).ok()) {
                    Some((v, 1)) if v.len() == count => v.into_iter().map(|x| x as u32).collect(),
                    _ => Vec::new(),
                };
                let root_bary = match accessor(g, "root_bary").and_then(|a| floats(a).ok()) {
                    Some((v, 2)) if v.len() == 2 * count => {
                        v.as_chunks::<2>().0.iter().map(|c| Vec2::new(c[0], c[1])).collect()
                    }
                    _ => Vec::new(),
                };
                let mut baked = read3("baked_points");
                if baked.len() != exported * per || exported < 2 {
                    baked.clear();
                }
                let frames: Vec<Vec<Vec3>> = baked.chunks(per.max(1)).map(<[Vec3]>::to_vec).collect();
                let baked_points = expand(frames, step as usize, total).concat();
                let solver = h
                    .get("solver")
                    .and_then(Value::as_object)
                    .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_f64()? as f32))).collect())
                    .unwrap_or_default();
                TesseraRole::Hair(TesseraHair {
                    stiffness: f(h, "stiffness", 0.35),
                    damping: f(h, "damping", 0.08),
                    wind_response: f(h, "wind_response", 1.0),
                    collisions: boolean(h, "collisions", true),
                    solver,
                    points_per_guide: ppg,
                    rest_points,
                    root_face,
                    root_bary,
                    baked_points,
                })
            }
            _ => continue,
        };
        pieces.push(TesseraPiece { piece: index, role });
    }
    Some(TesseraScene {
        fps,
        frame_start,
        frame_end: if exported == 0 { frame_start } else { frame_end },
        environment,
        pieces,
    })
}

/// Samples taken every `step` frames from the first (sample 0 the rest pose) back to every
/// frame after the first, each held until the next sample (STEP), so `total` frames.
/// Empty stays empty.
fn expand<T: Clone>(samples: Vec<T>, step: usize, total: usize) -> Vec<T> {
    if samples.is_empty() {
        return samples;
    }
    let step = step.max(1);
    (1..=total).map(|k| samples[(k / step).min(samples.len() - 1)].clone()).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{ExportPiece, GltfCompression};
    use oxy_mesh::primitives;

    fn wavy(rest: &[Vec3], k: usize) -> Vec<Vec3> {
        rest.iter().map(|p| *p + Vec3::new(0.0, -0.02 * k as f32 * (p.x + 0.5), 0.01 * k as f32)).collect()
    }

    /// A towel (cloth, 6 frames) and a ball (hair, 2 guides of 4 points).
    pub(crate) fn sample() -> (oxy_mesh::Mesh, oxy_mesh::Mesh, TesseraScene) {
        let towel = primitives::plane(6, 1.0);
        let ball = primitives::icosphere(2, 0.5);
        let rest = towel.positions.clone();
        let frames: Vec<Vec<Vec3>> = (1..=6).map(|k| wavy(&rest, k)).collect();
        let pins = rest.iter().map(|p| if p.z < -0.45 { 1.0 } else { 0.0 }).collect();
        let guide = |root: Vec3, lean: Vec3| -> Vec<Vec3> { (0..4).map(|i| root + lean * i as f32 * 0.05).collect() };
        let a = ball.positions[ball.triangles[3][0] as usize];
        let b = ball.positions[ball.triangles[9][0] as usize];
        let rest_points = [guide(a, a.normalize()), guide(b, b.normalize())].concat();
        let baked_points = (1..=6)
            .flat_map(|k| [guide(a, a.normalize() + Vec3::X * 0.1 * k as f32), guide(b, b.normalize())].concat())
            .collect();
        let scene = TesseraScene {
            fps: 24,
            frame_start: 1,
            frame_end: 7,
            environment: TesseraEnvironment {
                gravity: Vec3::new(0.0, -9.81, 0.0),
                gravity_on: true,
                air_drag: 0.05,
                wind: TesseraWind {
                    on: true,
                    direction: Vec3::X,
                    speed: 3.5,
                    gust: 0.4,
                    gust_rate: 0.5,
                    turbulence: 0.3,
                    swirl_size: 1.0,
                    seed: 7,
                    zone: Some((Vec3::new(1.0, 2.0, 3.0), 4.0, 0.5)),
                },
                floor: Some(-0.25),
                quality: "high".into(),
                substeps: 3,
            },
            pieces: vec![
                TesseraPiece {
                    piece: 0,
                    role: TesseraRole::Cloth(TesseraCloth {
                        preset: "denim".into(),
                        fabric: Fabric { stretch: 8.0e4, bend: 180.0, ..Default::default() },
                        thickness: 0.01,
                        self_collision: true,
                        pin_mask: false,
                        pin_above: Some(0.95),
                        pin_group: None,
                        pin_weights: pins,
                        frames,
                    }),
                },
                TesseraPiece {
                    piece: 1,
                    role: TesseraRole::Hair(TesseraHair {
                        stiffness: 0.2,
                        damping: 0.1,
                        wind_response: 1.5,
                        collisions: true,
                        solver: vec![("rest_shape".into(), 0.014)],
                        points_per_guide: 4,
                        rest_points,
                        root_face: vec![3, 9],
                        root_bary: vec![Vec2::ZERO, Vec2::ZERO],
                        baked_points,
                    }),
                },
            ],
        };
        (towel, ball, scene)
    }

    fn glb_json(glb: &[u8]) -> Value {
        let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        serde_json::from_slice(&glb[20..20 + len]).unwrap()
    }

    #[test]
    fn physics_glb_has_frames_as_morph_targets_a_step_animation_and_the_extension() {
        let (towel, ball, scene) = sample();
        let pieces = [ExportPiece::new("Towel", &towel), ExportPiece::new("Ball", &ball)];
        let (glb, stats) = encode_with_physics(&pieces, &scene, "glb", GltfCompression::None).unwrap();
        assert_eq!(stats.pieces, 2);
        let doc = glb_json(&glb);
        assert_eq!(doc["extensionsUsed"], json!([EXTENSION]));
        assert!(doc.get("extensionsRequired").is_none(), "never required: plain viewers still open it");
        let ext = &doc["extensions"][EXTENSION];
        assert_eq!(ext["version"], 1);
        assert_eq!(
            (ext["fps"].as_u64(), ext["frame_start"].as_u64(), ext["frame_end"].as_u64()),
            (Some(24), Some(1), Some(7))
        );
        assert_eq!(ext["environment"]["wind"]["zone"]["radius"], 4.0);
        let cloth = &ext["pieces"][0];
        assert_eq!((cloth["node"].as_u64(), cloth["role"].as_str()), (Some(0), Some("cloth")));
        assert_eq!(cloth["cloth"]["morph_targets"], 7, "one per frame, the first (rest) included");
        let prim = &doc["meshes"][0]["primitives"][0];
        assert_eq!(prim["targets"].as_array().unwrap().len(), 7);
        assert_eq!(prim["attributes"]["_MEADOW_PIN_WEIGHT"], cloth["cloth"]["pin_weights"]);
        assert_eq!(doc["meshes"][0]["extras"]["targetNames"][0], "Frame 1");
        let anim = &doc["animations"][0];
        assert_eq!(anim["name"], "Meadow physics");
        assert_eq!(anim["samplers"][0]["interpolation"], "STEP");
        assert_eq!(anim["channels"][0]["target"], json!({"node": 0, "path": "weights"}));
        let input = &doc["accessors"][anim["samplers"][0]["input"].as_u64().unwrap() as usize];
        assert_eq!(input["count"], 7);
        assert!((input["max"][0].as_f64().unwrap() - 6.0 / 24.0).abs() < 1e-6);
        let output = &doc["accessors"][anim["samplers"][0]["output"].as_u64().unwrap() as usize];
        assert_eq!(output["count"], 7 * 7);
        let hair = &ext["pieces"][1]["hair"]["guides"];
        assert_eq!((hair["count"].as_u64(), hair["points_per_guide"].as_u64()), (Some(2), Some(4)));
        assert_eq!(doc["accessors"][hair["baked_points"].as_u64().unwrap() as usize]["count"], 7 * 8);
    }

    #[test]
    fn extension_data_stays_plain_when_meshes_are_meshopt_compressed() {
        let (towel, ball, scene) = sample();
        let pieces = [ExportPiece::new("Towel", &towel), ExportPiece::new("Ball", &ball)];
        let (glb, _) = encode_with_physics(&pieces, &scene, "glb", GltfCompression::Meshopt).unwrap();
        let doc = glb_json(&glb);
        let ext = &doc["extensions"][EXTENSION];
        let guides = &ext["pieces"][1]["hair"]["guides"];
        let plain = |a: &Value| {
            let acc = &doc["accessors"][a.as_u64().unwrap() as usize];
            assert!(acc.get("sparse").is_none());
            let view = &doc["bufferViews"][acc["bufferView"].as_u64().unwrap() as usize];
            assert!(view.get("extensions").is_none(), "{view}");
            assert_eq!(view["buffer"], 0);
        };
        for key in ["rest_points", "root_face", "root_bary", "baked_points"] {
            plain(&guides[key]);
        }
        plain(&ext["pieces"][0]["cloth"]["pin_weights"]);
        // The mesh itself is still compressed.
        let pos = doc["meshes"][0]["primitives"][0]["attributes"]["POSITION"].as_u64().unwrap() as usize;
        let view = doc["accessors"][pos]["bufferView"].as_u64().unwrap() as usize;
        assert!(doc["bufferViews"][view]["extensions"]["EXT_meshopt_compression"].is_object());
    }

    #[test]
    fn physics_round_trips_through_glb_import() {
        let dir = std::env::temp_dir().join(format!("meadow-tessera-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (towel, ball, scene) = sample();
        let pieces = [ExportPiece::new("Towel", &towel), ExportPiece::new("Ball", &ball)];
        for compression in GltfCompression::ALL {
            let path = dir.join(format!("phys-{}.glb", compression.key()));
            export_with_physics(&pieces, &scene, &path, compression).unwrap();
            let (imported, physics) = crate::import_gltf_with_physics(&path).unwrap();
            let back = physics.expect("extension read back");
            assert_eq!(imported.len(), 2);
            assert_eq!((back.fps, back.frame_start, back.frame_end), (24, 1, 7));
            assert_eq!(back.environment, scene.environment);
            let tol = if compression == GltfCompression::None { 1e-5 } else { 2e-4 };
            let TesseraRole::Cloth(c) = &back.pieces[0].role else { panic!("cloth") };
            let TesseraRole::Cloth(orig) = &scene.pieces[0].role else { unreachable!() };
            assert_eq!(c.frames.len(), 6, "{compression:?}");
            let mesh = &imported[0].1;
            // Imported points are matched to the original by position.
            for (v, p) in mesh.positions.iter().enumerate() {
                let o = towel.positions.iter().position(|q| q.distance(*p) < tol).expect("same point");
                assert!(c.frames[4][v].distance(orig.frames[4][o]) < tol, "{compression:?}");
                assert_eq!(c.pin_weights[v], orig.pin_weights[o]);
            }
            assert_eq!(c.pin_above, Some(0.95));
            assert!(c.self_collision);
            let TesseraRole::Hair(h) = &back.pieces[1].role else { panic!("hair") };
            let TesseraRole::Hair(oh) = &scene.pieces[1].role else { unreachable!() };
            assert_eq!(h.root_face, oh.root_face);
            assert_eq!(h.baked_points.len(), oh.baked_points.len());
            for (a, b) in h.rest_points.iter().zip(&oh.rest_points).chain(h.baked_points.iter().zip(&oh.baked_points)) {
                assert!(a.distance(*b) < tol, "{a} vs {b} ({compression:?})");
            }
            assert_eq!(h.solver, oh.solver);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn big_bakes_write_every_nth_frame_and_import_holds_them() {
        let (_, _, scene) = sample();
        assert_eq!(frame_step(&scene), 1);
        // 2 million points over 600 frames: 14 GB of floats, written every 54th frame.
        assert_eq!(step_for(2_000_000 * 12, 600), 54);
        assert_eq!(step_for(MAX_FRAME_BYTES / 10, 10), 1);
        assert_eq!(step_for(MAX_FRAME_BYTES / 10, 11), 2);
        // Samples at frames 0, 2, 4, 6 (0 the rest): each held until the next.
        assert_eq!(expand(vec![0, 10, 20, 30], 2, 6), vec![0, 10, 10, 20, 20, 30]);
        assert_eq!(expand(vec![0, 10, 20], 3, 7), vec![0, 0, 10, 10, 10, 20, 20]);
        assert_eq!(expand(vec![0, 1, 2], 1, 2), vec![1, 2]);
    }

    #[test]
    fn plain_glb_import_has_no_physics_and_files_without_it_still_open() {
        let dir = std::env::temp_dir().join(format!("meadow-tessera-plain-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cube = primitives::cube(1, 1.0);
        let path = dir.join("plain.glb");
        crate::export_pieces(&[ExportPiece::new("Cube", &cube)], &path).unwrap();
        let (pieces, physics) = crate::import_gltf_with_physics(&path).unwrap();
        assert_eq!(pieces.len(), 1);
        assert!(physics.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
