//! Everything in a scene in one glTF file: what File > Export everything writes.
//!
//! The file is plain glTF 2.0. Pieces are named meshes with their paint, UVs, materials,
//! textures, groups, parents and shape keys. Around them come:
//!
//! * baked cloth as morph targets with an animation (see [`crate::tessera`]), at rest in the
//!   pose the viewport shows;
//! * fur as thin ribbons in the coat's colors, the shape the viewport draws, hung from the
//!   piece it grows on, and moving when it was baked;
//! * copies on a surface as nodes that share one mesh;
//! * saved views as cameras, and the viewport's lights.
//!
//! What a scene doesn't have is left out, so there is nothing to choose.

use crate::gltf::{Around, srgb_to_linear};
use crate::scene::{FrameTrack, Geometry, visible_geometry, write_atomic_parts};
use crate::tessera::TesseraScene;
use crate::{Error, ExportPiece, GltfCompression, Result};
use glam::{Mat4, Vec2, Vec3};
use oxy_mesh::Mesh;
use oxy_mesh::fur::{Coat, Colors, GuideRig, StrandPath, profile_taper};
use oxy_mesh::render_material::{RenderMaterial, RenderTexture, RenderTextures};
use serde_json::{Value, json};
use std::path::Path;

/// More copies than this become one mesh: programs slow down with thousands of objects.
const MAX_COPY_NODES: usize = 500;
/// The moving fur of a file stays under about this many bytes by writing every Nth frame.
const MAX_FUR_BYTES: usize = 64 << 20;
/// Half the width of a strand's ribbon at its four guide heights, as the viewport draws it.
const HALF_WIDTHS: [f32; 4] = [0.50, 0.39, 0.22, 0.015];

/// How a piece looks.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportMaterial {
    pub name: String,
    pub look: RenderMaterial,
    pub glass: Option<ExportGlass>,
    pub textures: RenderTextures,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExportGlass {
    pub tint: [u8; 3],
    pub roughness: f32,
    pub ior: f32,
}

/// A coat of fur on one of the pieces.
pub struct ExportFur<'a> {
    /// Its place in [`FullScene::pieces`].
    pub piece: usize,
    /// The surface it grows on, at rest.
    pub host: &'a Mesh,
    pub coat: &'a Coat,
    pub colors: Option<Colors>,
    /// Baked headings, one list per frame after the first.
    pub motion: Option<(&'a GuideRig, &'a [Vec<Vec2>])>,
    /// Where the host's points are on baked frame `k` (0 is the one after the first), when the
    /// host moves.
    pub host_at: Option<&'a (dyn Fn(usize) -> Option<Vec<Vec3>> + Sync)>,
}

/// Copies of a piece, in place of the piece itself.
pub struct ExportCopies<'a> {
    pub source: ExportPiece<'a>,
    pub material: ExportMaterial,
    pub places: Vec<Mat4>,
}

/// A saved view. It looks along its own -Z.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportCamera {
    pub name: String,
    pub place: Mat4,
    /// Vertical field of view in radians.
    pub fov_y: f32,
    /// Half the height of the view, for one without perspective.
    pub ortho: Option<f32>,
    pub aspect: f32,
    pub near: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    Sun,
    Point,
    /// Half angles of the bright core and of the edge, in radians.
    Spot {
        inner: f32,
        outer: f32,
    },
}

/// A light. It shines along its own -Z.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportLight {
    pub name: String,
    pub place: Mat4,
    pub kind: LightKind,
    /// Linear RGB, 0..=1.
    pub color: [f32; 3],
    /// Lux for a sun, candela for the others.
    pub intensity: f32,
}

#[derive(Default)]
pub struct FullScene<'a> {
    pub pieces: Vec<ExportPiece<'a>>,
    /// The look of each piece.
    pub materials: Vec<ExportMaterial>,
    /// The piece that each piece hangs from.
    pub parents: Vec<Option<usize>>,
    pub physics: Option<TesseraScene>,
    /// The frame on the timeline: what the file shows until its animation plays.
    pub frame: Option<u32>,
    pub fur: Vec<ExportFur<'a>>,
    pub copies: Vec<ExportCopies<'a>>,
    pub cameras: Vec<ExportCamera>,
    pub lights: Vec<ExportLight>,
}

/// What went into the file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FullStats {
    pub pieces: usize,
    pub triangles: usize,
    pub painted: usize,
    pub materials: usize,
    pub textures: usize,
    pub shape_keys: usize,
    pub strands: usize,
    pub copies: usize,
    pub cameras: usize,
    pub lights: usize,
    /// Pieces of cloth and coats of fur that move.
    pub moving: usize,
    /// First and last frame of the animation.
    pub frames: Option<(u32, u32)>,
    pub bytes: usize,
}

/// Write everything in `scene` to a `.glb` or a self-contained `.gltf`.
pub fn export_full(scene: &FullScene, path: &Path, compression: GltfCompression) -> Result<FullStats> {
    let ext = crate::extension(path);
    if !matches!(ext.as_str(), "glb" | "gltf") {
        return Err(Error::Unsupported(format!(".{ext} (everything in one file needs .glb or .gltf)")));
    }
    let (geoms, around_parts, mut stats) = gather(scene);
    if stats.triangles == 0 {
        return Err(Error::Format("nothing to export (no visible faces)".into()));
    }
    let around = around_parts.around();
    if ext == "gltf" {
        let text = crate::gltf::write_gltf_embedded_with(&geoms, compression, &around);
        stats.bytes = text.len();
        drop(geoms);
        write_atomic_parts(path, &[text.as_bytes()])?;
    } else {
        let [head, data] = crate::gltf::glb_parts(&geoms, compression, &around)?;
        stats.bytes = head.len() + data.len();
        drop(geoms);
        write_atomic_parts(path, &[&head, &data])?;
    }
    Ok(stats)
}

/// What goes around the geometry, owned.
#[derive(Default)]
struct Parts {
    physics: Option<crate::tessera::PhysicsOut>,
    looks: Looks,
    cameras: Vec<(Value, String, Mat4)>,
    lights: Vec<(Value, String, Mat4)>,
}

impl Parts {
    fn around(&self) -> Around<'_> {
        Around {
            physics: self.physics.as_ref(),
            materials: self.looks.json.clone(),
            images: self.looks.images.iter().map(|(_, png)| png.clone()).collect(),
            cameras: self.cameras.clone(),
            lights: self.lights.clone(),
        }
    }
}

fn gather(scene: &FullScene) -> (Vec<Geometry>, Parts, FullStats) {
    let mut stats = FullStats::default();
    let mut parts = Parts::default();
    let (mut geoms, from) = match &scene.physics {
        Some(physics) => {
            let posed = crate::tessera::pose(&scene.pieces, physics, scene.frame);
            parts.physics = Some(posed.physics);
            (posed.geoms, posed.pieces)
        }
        None => scene
            .pieces
            .iter()
            .enumerate()
            .map(|(i, p)| (visible_geometry(p), i))
            .filter(|(g, _)| !g.triangles.is_empty())
            .unzip(),
    };
    stats.pieces = geoms.len();
    let node_of = |piece: usize| from.iter().position(|&i| i == piece);
    for (n, g) in geoms.iter_mut().enumerate() {
        let i = from[n];
        if let Some(m) = scene.materials.get(i) {
            g.material = Some(parts.looks.add(m, g.colors.is_some(), g.uvs.is_some()));
        }
        // Up past parents that are hidden or empty.
        let mut up = scene.parents.get(i).copied().flatten();
        for _ in 0..scene.pieces.len() {
            let Some(p) = up else { break };
            g.parent = node_of(p);
            if g.parent.is_some() {
                break;
            }
            up = scene.parents.get(p).copied().flatten();
        }
        stats.painted += usize::from(g.colors.is_some());
        let frames = g.frames.as_ref().map_or(0, |t| t.times.len());
        stats.shape_keys += g.shapes.len() - frames;
        stats.moving += usize::from(frames > 0);
    }
    let coats: Vec<Geometry> = fur(scene, &node_of, &geoms, &mut parts.looks, &mut stats);
    geoms.extend(coats);
    for c in &scene.copies {
        let mut g = copies(c);
        if g.triangles.is_empty() || c.places.is_empty() {
            continue;
        }
        g.material = Some(parts.looks.add(&c.material, g.colors.is_some(), g.uvs.is_some()));
        stats.copies += c.places.len();
        geoms.push(g);
    }
    stats.triangles = geoms.iter().map(|g| g.triangles.len() * g.copies.as_ref().map_or(1, Vec::len)).sum::<usize>();
    if stats.moving > 0 {
        stats.frames = scene.physics.as_ref().map(|p| (p.frame_start, p.frame_end));
    }
    parts.cameras = scene.cameras.iter().map(|c| (camera_json(c), c.name.clone(), c.place)).collect();
    parts.lights = scene.lights.iter().map(|l| (light_json(l), l.name.clone(), l.place)).collect();
    (stats.materials, stats.textures) = (parts.looks.json.len(), parts.looks.images.len());
    (stats.cameras, stats.lights) = (parts.cameras.len(), parts.lights.len());
    (geoms, parts, stats)
}

fn copies(c: &ExportCopies) -> Geometry {
    let one = visible_geometry(&c.source);
    if c.places.len() <= MAX_COPY_NODES {
        return Geometry { copies: Some(c.places.clone()), ..one };
    }
    let mut all = Geometry {
        name: one.name.clone(),
        colors: one.colors.as_ref().map(|_| Vec::new()),
        uvs: one.uvs.as_ref().map(|_| Vec::new()),
        group_path: one.group_path.clone(),
        ..Geometry::default()
    };
    let mut points = one.positions.clone();
    for (_, deltas, weight) in &one.shapes {
        points.iter_mut().zip(deltas).for_each(|(p, d)| *p += *d * *weight);
    }
    for at in &c.places {
        let first = all.positions.len() as u32;
        // A mirroring transform would turn faces inside out.
        let flip = at.determinant() < 0.0;
        let turn = |t: [u32; 3]| if flip { [t[0], t[2], t[1]] } else { t };
        // Copies scale evenly, so the matrix turns normals too.
        all.positions.extend(points.iter().map(|&p| at.transform_point3(p)));
        all.normals.extend(one.normals.iter().map(|&n| at.transform_vector3(n)));
        all.triangles.extend(one.triangles.iter().map(|&t| turn(t.map(|v| v + first))));
        if let (Some(to), Some(from)) = (&mut all.colors, &one.colors) {
            to.extend_from_slice(from);
        }
        if let (Some(to), Some(from)) = (&mut all.uvs, &one.uvs) {
            to.extend(from.iter().map(|t| if flip { [t[0], t[2], t[1]] } else { *t }));
        }
    }
    all
}

/// The materials and images of a file, each once.
#[derive(Default)]
struct Looks {
    seen: Vec<(ExportMaterial, bool, bool)>,
    json: Vec<Value>,
    images: Vec<(RenderTexture, Vec<u8>)>,
}

impl Looks {
    /// RETURNS: the material's place in the file.
    fn add(&mut self, m: &ExportMaterial, painted: bool, mapped: bool) -> usize {
        if let Some(i) = self.seen.iter().position(|(s, p, u)| s == m && *p == painted && *u == mapped) {
            return i;
        }
        let look = m.look;
        // The gray of a piece that was given no color would dull its paint.
        let plain = look.base_color == RenderMaterial::default().base_color && painted;
        let base = linear(if plain { [255; 3] } else { look.base_color });
        let mut pbr = json!({"baseColorFactor": [base[0], base[1], base[2], 1.0],
            "metallicFactor": look.metallic, "roughnessFactor": look.roughness});
        // Shells such as cloth show both sides, as they do in the viewport.
        let mut out = json!({"name": m.name, "doubleSided": true});
        let mut extensions = serde_json::Map::new();
        if let Some(glass) = m.glass {
            let tint = linear(glass.tint);
            pbr["baseColorFactor"] = json!([tint[0], tint[1], tint[2], 1.0]);
            pbr["metallicFactor"] = json!(0.0);
            pbr["roughnessFactor"] = json!(glass.roughness);
            extensions.insert("KHR_materials_transmission".into(), json!({"transmissionFactor": 1.0}));
            extensions.insert("KHR_materials_ior".into(), json!({"ior": glass.ior}));
        }
        if look.emission > 0.0 {
            // The factor stops at 1, so a brighter glow goes in the extension.
            out["emissiveFactor"] = json!(base.map(|c| (c * look.emission.min(1.0)).min(1.0)));
            if look.emission > 1.0 {
                extensions.insert("KHR_materials_emissive_strength".into(), json!({"emissiveStrength": look.emission}));
            }
        }
        if mapped {
            if let Some(t) = &m.textures.base_color
                && let Some(i) = self.image(t)
            {
                pbr["baseColorTexture"] = json!({ "index": i });
            }
            if let Some(t) = &m.textures.metallic_roughness
                && let Some(i) = self.image(t)
            {
                pbr["metallicRoughnessTexture"] = json!({ "index": i });
            }
        }
        out["pbrMetallicRoughness"] = pbr;
        if !extensions.is_empty() {
            out["extensions"] = Value::Object(extensions);
        }
        self.seen.push((m.clone(), painted, mapped));
        self.json.push(out);
        self.json.len() - 1
    }

    fn image(&mut self, t: &RenderTexture) -> Option<usize> {
        if let Some(i) = self.images.iter().position(|(seen, _)| seen == t) {
            return Some(i);
        }
        let png = png_rgb(t)?;
        self.images.push((t.clone(), png));
        Some(self.images.len() - 1)
    }
}

fn png_rgb(t: &RenderTexture) -> Option<Vec<u8>> {
    if !t.valid() {
        return None;
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, t.size[0], t.size[1]);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&t.rgb).ok()?;
    writer.finish().ok()?;
    Some(out)
}

fn linear(c: [u8; 3]) -> [f32; 3] {
    c.map(|c| srgb_to_linear(f32::from(c) / 255.0))
}

fn camera_json(c: &ExportCamera) -> Value {
    let aspect = if c.aspect.is_finite() && c.aspect > 0.0 { c.aspect } else { 16.0 / 9.0 };
    let near = c.near.max(1e-5);
    match c.ortho {
        Some(half) => json!({"name": c.name, "type": "orthographic", "orthographic":
            {"ymag": half, "xmag": half * aspect, "znear": near, "zfar": near * 1e5}}),
        None => json!({"name": c.name, "type": "perspective", "perspective":
            {"yfov": c.fov_y, "aspectRatio": aspect, "znear": near, "zfar": near * 1e5}}),
    }
}

fn light_json(l: &ExportLight) -> Value {
    let mut out =
        json!({"name": l.name, "color": l.color.map(|c| c.clamp(0.0, 1.0)), "intensity": l.intensity.max(0.0)});
    match l.kind {
        LightKind::Sun => out["type"] = json!("directional"),
        LightKind::Point => out["type"] = json!("point"),
        LightKind::Spot { inner, outer } => {
            let outer = outer.clamp(0.01, std::f32::consts::FRAC_PI_2);
            out["type"] = json!("spot");
            out["spot"] = json!({"innerConeAngle": inner.clamp(0.0, outer * 0.999), "outerConeAngle": outer});
        }
    }
    out
}

/// A strand's place in its coat's geometry.
struct Placed {
    root: usize,
    first: usize,
    /// Pairs of points along it.
    pairs: usize,
}

/// The ribbons of `coat` on `mesh`: calls `strand(root, points along it, their pairs of points)`.
fn ribbons(coat: &Coat, mesh: &Mesh, mut strand: impl FnMut(usize, &[f32], &[Vec3])) {
    let styles = coat.style_profiles(mesh);
    let (mut along, mut points) = (Vec::new(), Vec::new());
    for s in coat.strands(mesh) {
        let style = s.lock.and_then(|i| styles.get(i)?.as_ref());
        let (at, path) = s.shape(style);
        along.clear();
        points.clear();
        match path {
            StrandPath::Ribbon(_) => {
                for (height, center) in path.samples() {
                    let half = Vec3::X * profile_taper(height, HALF_WIDTHS);
                    along.push(height);
                    points.extend([center - half, center + half].map(|p| at.transform_point3(p)));
                }
            }
            StrandPath::Styled(samples) => {
                let width = style.map_or(1.0, |s| s.width);
                let mut side = Vec3::X;
                for (i, (height, center)) in path.samples().enumerate() {
                    let before = samples[i.saturating_sub(1)];
                    let after = samples[(i + 1).min(samples.len() - 1)];
                    let tangent = (after - before).normalize_or(Vec3::Y);
                    side = (side - tangent * side.dot(tangent)).normalize_or(tangent.any_orthonormal_vector());
                    let half = side * profile_taper(height, HALF_WIDTHS) * width;
                    along.push(height);
                    points.extend([center - half, center + half].map(|p| at.transform_point3(p)));
                }
            }
        }
        if points.iter().all(|p| p.is_finite()) {
            strand(s.root, &along, &points);
        }
    }
}

/// The coats as geometry of their own, each hung from its piece.
fn fur(
    scene: &FullScene,
    node_of: &dyn Fn(usize) -> Option<usize>,
    pieces: &[Geometry],
    looks: &mut Looks,
    stats: &mut FullStats,
) -> Vec<Geometry> {
    let mut out = Vec::new();
    for f in &scene.fur {
        let Some(node) = node_of(f.piece).filter(|_| f.coat.fits(f.host)) else { continue };
        let mut g = Geometry {
            name: format!("{} fur", pieces[node].name),
            colors: f.colors.map(|_| Vec::new()),
            group_path: pieces[node].group_path.clone(),
            parent: Some(node),
            short_colors: true,
            node_extras: Some(json!({ "meadow_fur": node })),
            ..Geometry::default()
        };
        let mut strands = Vec::new();
        ribbons(f.coat, f.host, |root, along, points| {
            let first = g.positions.len();
            let (skin, normal) = f.coat.surface_look(f.host, root);
            g.positions.extend_from_slice(points);
            g.normals.extend(std::iter::repeat_n(normal, points.len()));
            if let (Some(colors), Some(c)) = (&mut g.colors, f.colors) {
                colors.extend(along.iter().flat_map(|&h| [strand_color(c, h, skin); 2]));
            }
            for i in (first as u32..(first + points.len()) as u32 - 2).step_by(2) {
                g.triangles.extend([[i, i + 1, i + 2], [i + 1, i + 3, i + 2]]);
            }
            strands.push(Placed { root, first, pairs: along.len() });
        });
        if strands.is_empty() {
            continue;
        }
        let host = scene.materials.get(f.piece).map_or(RenderMaterial::default().base_color, |m| m.look.base_color);
        let look = RenderMaterial {
            base_color: if f.colors.is_some() { [255; 3] } else { host },
            ..RenderMaterial::default()
        };
        let material = ExportMaterial { name: "Fur".into(), look, glass: None, textures: RenderTextures::default() };
        g.material = Some(looks.add(&material, f.colors.is_some(), false));
        stats.strands += strands.len();
        if let Some(physics) = &scene.physics {
            stats.moving += usize::from(fur_motion(f, physics, scene, &strands, &mut g));
        }
        out.push(g);
    }
    out
}

/// A strand's color at a height: root to tip, over the paint of the skin it grows from.
fn strand_color(c: Colors, height: f32, skin: Vec3) -> Vec3 {
    let root = Vec3::from(linear(c.root));
    let tip = Vec3::from(linear(c.tip.unwrap_or(c.root)));
    let (center, spread) = (f32::from(c.center) / 100.0, f32::from(c.spread) / 100.0);
    let t = ((height - center) / spread.max(0.001) + 0.5).clamp(0.0, 1.0);
    let mix = root.lerp(tip, t) * if c.surface { skin.map(srgb_to_linear) } else { Vec3::ONE };
    mix.map(|c| if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 })
}

/// Give a coat's geometry its baked poses. RETURNS: whether it moves.
fn fur_motion(f: &ExportFur, physics: &TesseraScene, scene: &FullScene, strands: &[Placed], g: &mut Geometry) -> bool {
    let total = physics.frame_end.saturating_sub(physics.frame_start) as usize;
    let motion = f.motion.filter(|(_, frames)| frames.len() >= total);
    if total == 0 || (motion.is_none() && f.host_at.is_none()) {
        return false;
    }
    let room = (MAX_FUR_BYTES / scene.fur.len().max(1) / (g.positions.len() * 12).max(1)).clamp(2, 4096);
    let step = total.div_ceil(room - 1).max(1);
    // The last frame always ends it, so the fur stops where the cloth does.
    let mut picked: Vec<usize> = (0..=total).step_by(step).collect();
    if picked.last() != Some(&total) {
        picked.push(total);
    }
    let mut host = None;
    let mut moved = false;
    let mut shapes = Vec::with_capacity(picked.len());
    for &k in &picked {
        let mut deltas = vec![Vec3::ZERO; g.positions.len()];
        if k > 0 {
            if let Some(points) = f.host_at.and_then(|at| at(k - 1)).filter(|p| p.len() == f.host.positions.len()) {
                host.get_or_insert_with(|| f.host.clone()).replace_positions(points);
            }
            let posed = motion.map(|(rig, frames)| f.coat.posed(rig, &frames[k - 1]));
            let mut next = 0;
            ribbons(posed.as_ref().unwrap_or(f.coat), host.as_ref().unwrap_or(f.host), |root, along, points| {
                // The same strands in the same order, but for one that a frame can't place.
                while strands.get(next).is_some_and(|s| s.root < root) {
                    next += 1;
                }
                if let Some(s) = strands.get(next).filter(|s| s.root == root && s.pairs == along.len()) {
                    for (i, p) in points.iter().enumerate() {
                        deltas[s.first + i] = *p - g.positions[s.first + i];
                    }
                    moved = true;
                }
            });
        }
        shapes.push((format!("Frame {}", physics.frame_start as usize + k), deltas, 0.0));
    }
    if !moved {
        return false;
    }
    let at = scene.frame.map(|now| now.saturating_sub(physics.frame_start) as usize).filter(|&k| k > 0 && k <= total);
    g.shapes = shapes;
    g.frames = Some(FrameTrack {
        times: picked.iter().map(|&k| k as f32 / physics.fps.max(1) as f32).collect(),
        hold: false,
        shown: at.and_then(|k| picked.iter().rposition(|&p| p <= k)),
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tessera::{
        Fabric, TesseraCloth, TesseraEnvironment, TesseraHair, TesseraPiece, TesseraRole, TesseraWind,
    };
    use oxy_mesh::{fur, primitives};

    fn plain(name: &str) -> ExportMaterial {
        ExportMaterial {
            name: name.into(),
            look: RenderMaterial::default(),
            glass: None,
            textures: RenderTextures::default(),
        }
    }

    fn checker(side: u32) -> RenderTexture {
        let rgb: Vec<u8> = (0..side * side).flat_map(|i| [(i % 251) as u8, 40, 200]).collect();
        RenderTexture { size: [side, side], rgb: rgb.into() }
    }

    fn dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("oxy-io-full-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn read(path: &Path) -> (Value, Vec<u8>) {
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(&bytes[..4], b"glTF");
        assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize, bytes.len(), "the header's length");
        let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        (serde_json::from_slice(&bytes[20..20 + len]).unwrap(), bytes[28 + len..].to_vec())
    }

    fn named<'a>(doc: &'a Value, name: &str) -> (usize, &'a Value) {
        let nodes = doc["nodes"].as_array().unwrap();
        nodes.iter().enumerate().find(|(_, n)| n["name"] == name).unwrap_or_else(|| panic!("no node {name}"))
    }

    fn floats(doc: &Value, bin: &[u8], accessor: &Value) -> Vec<f32> {
        let a = &doc["accessors"][accessor.as_u64().unwrap() as usize];
        assert_eq!(a["componentType"], 5126);
        let v = &doc["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
        let at = v["byteOffset"].as_u64().unwrap() as usize;
        let n = a["count"].as_u64().unwrap() as usize * if a["type"] == "VEC3" { 3 } else { 1 };
        bin[at..at + n * 4].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
    }

    fn towel() -> Mesh {
        primitives::plane(4, 1.0)
    }

    /// Cloth falling by 0.1 a frame, and fur whose guides lean over.
    fn physics(cloth: &Mesh, frames: usize, rig: &GuideRig, coat: &Coat, ball: &Mesh) -> TesseraScene {
        let fall = |k: usize| cloth.positions.iter().map(|p| *p - Vec3::Y * 0.1 * k as f32).collect();
        TesseraScene {
            fps: 10,
            frame_start: 1,
            frame_end: 1 + frames as u32,
            environment: TesseraEnvironment {
                gravity: Vec3::NEG_Y * 9.81,
                gravity_on: true,
                air_drag: 0.0,
                wind: TesseraWind {
                    on: false,
                    direction: Vec3::X,
                    speed: 0.0,
                    gust: 0.0,
                    gust_rate: 0.0,
                    turbulence: 0.0,
                    swirl_size: 1.0,
                    seed: 1,
                    zone: None,
                },
                floor: None,
                quality: "fast".into(),
                substeps: 1,
            },
            pieces: vec![
                TesseraPiece {
                    piece: 0,
                    role: TesseraRole::Hair(TesseraHair {
                        stiffness: 0.5,
                        damping: 0.5,
                        wind_response: 1.0,
                        collisions: false,
                        solver: Vec::new(),
                        points_per_guide: rig.points_per_strand(),
                        rest_points: rig.rest_strands(coat, ball).concat(),
                        root_face: vec![0; rig.len()],
                        root_bary: vec![Vec2::ZERO; rig.len()],
                        baked_points: Vec::new(),
                    }),
                },
                TesseraPiece {
                    piece: 1,
                    role: TesseraRole::Cloth(TesseraCloth {
                        preset: "cotton".into(),
                        fabric: Fabric {
                            density: 0.2,
                            stretch: 1.0,
                            shear: 1.0,
                            bend: 1.0,
                            damping: 0.1,
                            friction: 0.5,
                            drag: 0.1,
                            lift: 0.1,
                        },
                        thickness: 0.01,
                        self_collision: false,
                        pin_mask: false,
                        pin_above: None,
                        pin_group: None,
                        pin_weights: Vec::new(),
                        frames: (1..=frames).map(fall).collect(),
                    }),
                },
            ],
        }
    }

    #[test]
    fn everything_goes_in_one_glb() {
        let mut ball = primitives::icosphere(2, 0.5);
        ball.color = vec![Vec3::new(1.0, 0.0, 0.0); ball.positions.len()];
        ball.mark_all_dirty();
        let cloth = towel();
        let stud = primitives::cone(8, 0.05, 0.1);
        let coat = Coat::generate(&ball.to_data(), fur::Settings { spacing: 0.1, ..fur::Settings::for_span(1.0) })
            .with_groom(&ball)
            .expect("a groom");
        let rig = coat.guide_rig(&ball, 6).expect("guides");
        let lean: Vec<Vec<Vec2>> = (1..=4).map(|k| vec![Vec2::new(0.2 * k as f32, 0.1); rig.len()]).collect();
        let mut mapped = primitives::cube(1, 0.2).to_data();
        mapped.uv = vec![[oxy_mesh::Vec2::ZERO, oxy_mesh::Vec2::X, oxy_mesh::Vec2::Y]; mapped.triangles.len()];
        let mapped = Mesh::from_data(mapped);
        let mut towel_piece = ExportPiece::new("Towel", &cloth);
        towel_piece.shapes =
            vec![crate::ExportShape { name: "Fold".into(), vertices: vec![0], deltas: vec![Vec3::Y], weight: 0.5 }];
        let scene = FullScene {
            pieces: vec![ExportPiece::new("Ball", &ball), towel_piece, ExportPiece::new("Box", &mapped)],
            materials: vec![
                plain("Ball"),
                ExportMaterial {
                    glass: Some(ExportGlass { tint: [255, 128, 0], roughness: 0.1, ior: 1.4 }),
                    ..plain("Glass")
                },
                ExportMaterial {
                    look: RenderMaterial { emission: 3.0, metallic: 1.0, ..RenderMaterial::default() },
                    textures: RenderTextures { base_color: Some(checker(8)), metallic_roughness: Some(checker(4)) },
                    ..plain("Box")
                },
            ],
            parents: vec![None, None, Some(0)],
            physics: Some(physics(&cloth, 4, &rig, &coat, &ball)),
            frame: Some(4),
            fur: vec![ExportFur {
                piece: 0,
                host: &ball,
                coat: &coat,
                colors: Some(Colors { surface: true, ..Colors::new([255; 3], Some([0; 3])) }),
                motion: Some((&rig, &lean)),
                host_at: None,
            }],
            copies: vec![ExportCopies {
                source: ExportPiece::new("Studs", &stud),
                material: plain("Stud"),
                places: (0..3).map(|i| Mat4::from_translation(Vec3::X * i as f32)).collect(),
            }],
            cameras: vec![ExportCamera {
                name: "Front".into(),
                place: Mat4::from_translation(Vec3::Z * 3.0),
                fov_y: 0.8,
                ortho: None,
                aspect: 1.5,
                near: 0.01,
            }],
            lights: vec![ExportLight {
                name: "Lamp".into(),
                place: Mat4::IDENTITY,
                kind: LightKind::Spot { inner: 0.2, outer: 0.5 },
                color: [1.0, 0.5, 0.2],
                intensity: 40.0,
            }],
        };
        let d = dir("all");
        let path = d.join("all.glb");
        let stats = export_full(&scene, &path, GltfCompression::None).unwrap();
        assert_eq!((stats.pieces, stats.painted, stats.shape_keys), (3, 1, 1));
        assert_eq!((stats.copies, stats.cameras, stats.lights, stats.textures), (3, 1, 1, 2));
        assert_eq!((stats.moving, stats.frames), (2, Some((1, 5))));
        assert_eq!(stats.strands, coat.strands(&ball).count());
        assert_eq!(stats.bytes as u64, std::fs::metadata(&path).unwrap().len());
        let (doc, bin) = read(&path);

        // The box and the fur hang from the ball.
        let (box_node, _) = named(&doc, "Box");
        let (fur_node, fur) = named(&doc, "Ball fur");
        assert_eq!(named(&doc, "Ball").1["children"], json!([box_node, fur_node]));
        let fur_mesh = &doc["meshes"][fur["mesh"].as_u64().unwrap() as usize];
        assert!(fur_mesh["primitives"][0]["attributes"]["COLOR_0"].is_u64());

        // Materials: paint isn't dulled, glass lets light through, textures are PNG files.
        let material = |name: &str| {
            let mesh = &doc["meshes"][named(&doc, name).1["mesh"].as_u64().unwrap() as usize];
            &doc["materials"][mesh["primitives"][0]["material"].as_u64().unwrap() as usize]
        };
        assert_eq!(material("Ball")["pbrMetallicRoughness"]["baseColorFactor"], json!([1.0, 1.0, 1.0, 1.0]));
        assert_eq!(material("Towel")["extensions"]["KHR_materials_transmission"]["transmissionFactor"], 1.0);
        let shiny = material("Box");
        assert_eq!(shiny["extensions"]["KHR_materials_emissive_strength"]["emissiveStrength"], 3.0);
        let texture = shiny["pbrMetallicRoughness"]["baseColorTexture"]["index"].as_u64().unwrap() as usize;
        let view = &doc["bufferViews"][doc["images"][texture]["bufferView"].as_u64().unwrap() as usize];
        let at = view["byteOffset"].as_u64().unwrap() as usize;
        assert_eq!(&bin[at..at + 8], b"\x89PNG\r\n\x1a\n");
        for used in
            ["KHR_lights_punctual", "KHR_materials_transmission", "KHR_materials_ior", crate::tessera::EXTENSION]
        {
            assert!(doc["extensionsUsed"].as_array().unwrap().contains(&json!(used)), "{used}");
        }
        assert!(doc.get("extensionsRequired").is_none(), "every program can open it");

        // Copies share one mesh.
        let (_, studs) = named(&doc, "Studs");
        let kids: Vec<usize> =
            studs["children"].as_array().unwrap().iter().map(|c| c.as_u64().unwrap() as usize).collect();
        assert_eq!(kids.len(), 3);
        assert!(kids.iter().all(|&k| doc["nodes"][k]["mesh"] == doc["nodes"][kids[0]]["mesh"]));
        assert_eq!(doc["nodes"][kids[2]]["translation"], json!([2.0, 0.0, 0.0]));
        assert_eq!(named(&doc, "Front").1["camera"], 0);
        assert_eq!(doc["extensions"]["KHR_lights_punctual"]["lights"][0]["type"], "spot");

        // Cloth: five frames and then the shape key; at rest it shows the timeline's frame.
        let towel = &doc["meshes"][named(&doc, "Towel").1["mesh"].as_u64().unwrap() as usize];
        assert_eq!(towel["weights"], json!([0.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
        assert_eq!(towel["extras"]["targetNames"][5], "Fold");
        let first = floats(&doc, &bin, &towel["primitives"][0]["targets"][0]["POSITION"]);
        assert!((first.iter().sum::<f32>() - 0.5).abs() < 1e-6, "the first frame has the fold in it: {first:?}");
        let third = floats(&doc, &bin, &towel["primitives"][0]["targets"][3]["POSITION"]);
        assert!((third[1] + 0.3).abs() < 1e-5, "{third:?}");
        let animation = &doc["animations"][0];
        assert_eq!(animation["channels"].as_array().unwrap().len(), 2);
        assert_eq!(animation["samplers"][0]["interpolation"], "STEP");
        assert_eq!(animation["samplers"][1]["interpolation"], "LINEAR");
        let moved = floats(&doc, &bin, &fur_mesh["primitives"][0]["targets"][4]["POSITION"]);
        assert!(moved.iter().any(|x| x.abs() > 1e-3), "the fur leans over");
        assert_eq!(fur_mesh["weights"], json!([0.0, 0.0, 0.0, 1.0, 0.0]));

        // Back into the app: with the physics the fur grows back, so its ribbons stay out.
        let (pieces, back) = crate::import_gltf_with_physics(&path).unwrap();
        assert!(back.is_some());
        let names: Vec<&str> = pieces.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names.iter().filter(|n| n.contains("fur")).count(), 0, "{names:?}");
        assert_eq!(names.len(), 6, "{names:?}");
        // Every other way to store it holds the same things.
        for (name, c) in [("q.glb", GltfCompression::Quantized), ("m.glb", GltfCompression::Meshopt)] {
            let path = d.join(name);
            let small = export_full(&scene, &path, c).unwrap();
            assert_eq!(FullStats { bytes: 0, ..small }, FullStats { bytes: 0, ..stats });
            assert!(small.bytes < stats.bytes);
            assert_eq!(crate::import_gltf_with_physics(&path).unwrap().0.len(), 6);
        }
        let text = d.join("all.gltf");
        export_full(&scene, &text, GltfCompression::None).unwrap();
        assert_eq!(crate::import_gltf_with_physics(&text).unwrap().0.len(), 6);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_bare_scene_has_nothing_extra_and_an_empty_one_says_so() {
        let ball = primitives::icosphere(1, 0.5);
        let scene = FullScene {
            pieces: vec![ExportPiece::new("Ball", &ball)],
            materials: vec![plain("Ball")],
            parents: vec![None],
            ..Default::default()
        };
        let d = dir("bare");
        let path = d.join("bare.glb");
        let stats = export_full(&scene, &path, GltfCompression::None).unwrap();
        assert_eq!((stats.pieces, stats.moving, stats.frames), (1, 0, None));
        let (doc, _) = read(&path);
        for key in ["animations", "cameras", "extensions", "extensionsUsed", "images", "textures"] {
            assert!(doc.get(key).is_none(), "{key}");
        }
        let empty = FullScene::default();
        let e = export_full(&empty, &d.join("empty.glb"), GltfCompression::None).unwrap_err().to_string();
        assert!(e.contains("nothing to export"), "{e}");
        assert!(!d.join("empty.glb").exists());
        assert!(export_full(&scene, &d.join("ball.stl"), GltfCompression::None).is_err());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_great_many_copies_become_one_mesh() {
        let stud = primitives::cone(8, 0.05, 0.1);
        let ball = primitives::icosphere(1, 0.5);
        let mut places: Vec<Mat4> = (0..600).map(|i| Mat4::from_translation(Vec3::X * i as f32)).collect();
        places[599] = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        let c = ExportCopies { source: ExportPiece::new("Studs", &stud), material: plain("Stud"), places };
        let g = copies(&c);
        assert!(g.copies.is_none());
        assert_eq!(g.triangles.len(), 600 * stud.triangle_count());
        // The mirrored copy still faces outward.
        let n = stud.triangle_count();
        let volume = |ts: &[[u32; 3]]| -> f32 {
            ts.iter()
                .map(|t| {
                    let [a, b, c] = t.map(|v| g.positions[v as usize]);
                    a.dot(b.cross(c))
                })
                .sum()
        };
        assert!(volume(&g.triangles[..n]) * volume(&g.triangles[599 * n..]) > 0.0);
        let scene = FullScene { pieces: vec![ExportPiece::new("Ball", &ball)], copies: vec![c], ..Default::default() };
        assert_eq!(gather(&scene).2.copies, 600);
    }

    #[test]
    fn strands_take_the_coats_colors() {
        let c = Colors { center: 50, spread: 100, ..Colors::new([255; 3], Some([0; 3])) };
        assert!((strand_color(c, 0.0, Vec3::ONE) - Vec3::ONE).length() < 1e-3);
        assert!(strand_color(c, 1.0, Vec3::ONE).length() < 1e-3);
        let painted = Colors { surface: true, ..Colors::new([255; 3], None) };
        let skin = Vec3::new(0.2, 0.4, 0.9);
        assert!((strand_color(painted, 0.7, skin) - skin).length() < 1e-3);
    }
}
