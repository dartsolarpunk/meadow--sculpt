//! File > Export. A `.glb` (or `.gltf`) holds everything in the scene; the other types hold
//! what their format can ([`oxy_io::full`], `oxy_io::export_pieces_with`, `blend_export`).
//!
//! [`Editor::export_in_background`] copies what the file needs and writes it on a thread of its
//! own, so a heavy scene doesn't freeze the app, and [`Report`] tells the person what came of
//! it (`export_ui` shows it). [`Editor::export`] is the same without the thread, for scripts
//! and the connector.

use crate::editor::{Editor, ExportFormat};
use crate::physics_anim::{self, BakeView};
use glam::{Mat4, Vec3};
use oxy_doc::Piece;
use oxy_doc::physics::Physics;
use oxy_io::full::{
    self, ExportCamera, ExportCopies, ExportFur, ExportGlass, ExportLight, ExportMaterial, FullScene, FullStats,
};
use oxy_mesh::Mesh;
use oxy_mesh::render_material::RenderMaterial;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// A visible piece as it goes into the file.
struct Shown {
    /// Only what exports read is filled in. Its mesh is without the stroke groups in `shapes`.
    piece: Piece,
    shapes: Vec<oxy_io::ExportShape>,
    group_path: Vec<String>,
    material: ExportMaterial,
    /// The surface the fur grows on, where that isn't the piece's mesh above.
    skin: Option<Mesh>,
}

struct Copies {
    name: String,
    mesh: Mesh,
    material: ExportMaterial,
    group_path: Vec<String>,
    places: Arc<Vec<Mat4>>,
}

/// Everything an export needs, apart from the editor.
pub(crate) struct Prepared {
    path: PathBuf,
    format: ExportFormat,
    pieces: Vec<Shown>,
    physics: Option<Physics<u64>>,
    bake: Option<BakeView>,
    frame: Option<u32>,
    copies: Vec<Copies>,
    cameras: Vec<ExportCamera>,
    lights: Vec<ExportLight>,
    compression: oxy_io::GltfCompression,
    mm_per_unit: f32,
    notes: Vec<String>,
}

/// What came of an export.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Report {
    pub path: PathBuf,
    /// For the status line and scripts: "Exported …" or "Export failed: …".
    pub status: String,
    /// Why there is no file.
    pub failed: Option<String>,
    pub bytes: u64,
    /// What is in the file, a line each.
    pub contents: Vec<String>,
    /// What isn't, or is different, a line each.
    pub notes: Vec<String>,
}

/// An export under way.
pub(crate) struct Run {
    pub path: PathBuf,
    done: mpsc::Receiver<Report>,
}

/// 58000 as "58,000".
pub(crate) fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", grouped(n), if n == 1 { one } else { many })
}

/// `dir/stem.ext`, or `dir/stem 2.ext` and so on while that name is taken.
pub(crate) fn free_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let named = |n: usize| dir.join(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} {n}.{ext}") });
    (1..10_000).map(named).find(|p| !p.exists()).unwrap_or_else(|| named(1))
}

/// Android doesn't let an app replace a file that another app, or this one before it was
/// reinstalled, put in the shared folder. RETURNS: `path`, or a free name beside it.
fn replaceable(path: PathBuf) -> PathBuf {
    let locked = path.exists() && std::fs::OpenOptions::new().append(true).open(&path).is_err();
    if !locked {
        return path;
    }
    let part = |p: Option<&std::ffi::OsStr>| p.map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    free_name(path.parent().unwrap_or(Path::new("")), &part(path.file_stem()), &part(path.extension()))
}

fn material(piece: &Piece, scene_tint: [u8; 3]) -> ExportMaterial {
    let glass = piece.material.as_deref().and_then(oxy_render::GlassMaterial::from_key).map(|g| ExportGlass {
        tint: g.tint,
        roughness: g.roughness,
        ior: g.ior,
    });
    let mut look = piece.render_material;
    // Without a render color of its own the piece takes the tint it has in the viewport.
    let tint = piece.matcap_color.map_or(scene_tint, |c| c.tint);
    if look.base_color == RenderMaterial::default().base_color && tint != [255; 3] {
        look.base_color = tint;
    }
    ExportMaterial { name: piece.name.clone(), look, glass, textures: piece.render_textures.clone() }
}

fn camera(shot: &oxy_doc::cameras::Shot) -> ExportCamera {
    let c = crate::shot_camera::raster_camera(shot);
    ExportCamera {
        name: shot.name.clone(),
        place: c.view().inverse(),
        fov_y: c.fov_y,
        ortho: shot.orthographic.then_some(shot.ortho_height * 0.5),
        aspect: shot.output[0].max(1) as f32 / shot.output[1].max(1) as f32,
        near: shot.distance * 0.01,
    }
}

/// The viewport's lights as they stand around the scene, those that follow the view included.
fn lights(ed: &Editor) -> Vec<ExportLight> {
    use oxy_render::lighting::LightKind as K;
    let rig = &ed.view.lighting;
    if !rig.enabled {
        return Vec::new();
    }
    let (scene, view) = ed.light_frames();
    let on = rig.lights.iter().filter(|l| l.on && l.intensity > 0.0);
    on.enumerate()
        .map(|(i, l)| {
            let at = if l.kind == K::Sun {
                scene.center + l.sun_direction(&view) * scene.size * 2.0
            } else {
                l.world_position(&scene, &view)
            };
            let toward = match l.kind {
                K::Sun => -l.sun_direction(&view),
                K::Point => Vec3::NEG_Y,
                K::Spot | K::Area => (l.world_aim(&scene, &view) - at).normalize_or(Vec3::NEG_Y),
            };
            let place = Mat4::look_to_rh(at, toward, toward.any_orthonormal_vector()).inverse();
            let outer = l.cone.to_radians();
            // A surface lit with 1 in the viewport is as bright as its color: that is pi lux.
            // The others are as bright as set at one scene size away.
            let lux = l.intensity * std::f32::consts::PI;
            let (kind, intensity) = match l.kind {
                K::Sun => (full::LightKind::Sun, lux),
                K::Point => (full::LightKind::Point, lux * scene.size * scene.size),
                K::Spot => (
                    full::LightKind::Spot { inner: outer * (1.0 - l.cone_edge.clamp(0.0, 1.0)), outer },
                    lux * scene.size * scene.size,
                ),
                // glTF has no lights with a size. This shines the same way without the soft edges.
                K::Area => (
                    full::LightKind::Spot { inner: 0.0, outer: std::f32::consts::FRAC_PI_2 },
                    lux * scene.size * scene.size,
                ),
            };
            ExportLight { name: format!("{} light {}", l.kind.label(), i + 1), place, kind, color: l.color, intensity }
        })
        .collect()
}

fn list(names: &[&str]) -> String {
    match names {
        [first, second, third, _, ..] => format!("{first}, {second}, {third} and {} more", names.len() - 3),
        _ => names.join(", "),
    }
}

impl Editor {
    /// Copy what exporting to `path` needs.
    pub(crate) fn prepare_export(&mut self, path: &Path) -> Result<Prepared, String> {
        self.restore_light_pieces(None);
        if !self.scene.pieces.iter().any(|p| p.visible) {
            return Err("Nothing to export: the scene has no visible pieces.".into());
        }
        let format = ExportFormat::of(path).ok_or_else(|| {
            let kinds: Vec<String> = ExportFormat::ALL.iter().map(|f| format!(".{}", f.extension())).collect();
            format!("Export failed: {} isn't a file type for this. Use {}.", path.display(), kinds.join(", "))
        })?;
        self.living_sync();
        let everything = matches!(format, ExportFormat::Glb | ExportFormat::Gltf);
        let keyed = everything || format == ExportFormat::Blend;
        let has_physics = crate::physics_interop::has_physics(self);
        let mut bake = if keyed && has_physics { physics_anim::fitting_bake(self) } else { None };
        let mut notes = Vec::new();
        let copies = if everything { self.export_copies(&mut notes) } else { Vec::new() };
        let tint = self.scene.matcap_color.tint;
        let mut pieces = Vec::new();
        for p in self.scene.pieces.iter().filter(|p| p.visible) {
            let finer = bake.as_mut().and_then(|b| b.cloth.iter_mut().find(|t| t.piece == p.id)?.finer.clone());
            let shaped = if keyed && finer.is_none() { self.living_export_shapes(p) } else { None };
            let other = finer.is_some() || shaped.is_some();
            let (mesh, shapes) = match (finer, shaped) {
                (Some(mesh), _) => (mesh, Vec::new()),
                (None, Some(split)) => split,
                (None, None) => (p.mesh.clone(), Vec::new()),
            };
            let mut piece = Piece::new(&p.name, mesh);
            piece.id = p.id;
            piece.parent = p.parent;
            piece.render_material = p.render_material;
            piece.fur = p.fur.clone();
            piece.fur_colors = p.fur_colors;
            let skin = (other && everything && p.fur.is_some()).then(|| p.mesh.clone());
            let group_path = self.export_group_path(p.id);
            pieces.push(Shown { piece, shapes, group_path, material: material(p, tint), skin });
        }
        self.export_notes(format, bake.is_some(), &mut notes);
        Ok(Prepared {
            path: path.to_path_buf(),
            format,
            pieces,
            physics: (keyed && has_physics).then(|| self.physics()),
            frame: bake.is_some().then_some(self.timeline.frame),
            bake,
            copies,
            cameras: if everything { self.scene.cameras.shots.iter().map(camera).collect() } else { Vec::new() },
            lights: if everything { lights(self) } else { Vec::new() },
            compression: self.gltf_compression,
            mm_per_unit: self.print_scale_mm_per_unit,
            notes,
        })
    }

    fn export_copies(&mut self, notes: &mut Vec<String>) -> Vec<Copies> {
        let mut draws = self.instance_draws();
        // Scattering runs in the background. It is done by the time copies are on the screen.
        let limit = Instant::now() + Duration::from_secs(5);
        while self.instance_scatter_pending() && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(5));
            draws = self.instance_draws();
        }
        if self.instance_scatter_pending() {
            notes.push("Copies still being placed were left out. Export again once they show.".into());
        }
        let tint = self.scene.matcap_color.tint;
        draws
            .into_iter()
            .filter(|d| !d.transforms.is_empty())
            .filter_map(|d| {
                let source = self.scene.get(d.source)?;
                Some(Copies {
                    name: format!("{} copies", source.name),
                    mesh: source.mesh.clone(),
                    material: material(source, tint),
                    group_path: self.export_group_path(d.host),
                    places: d.transforms,
                })
            })
            .collect()
    }

    /// What the file won't have, for the person to know.
    fn export_notes(&self, format: ExportFormat, baked: bool, notes: &mut Vec<String>) {
        let visible = || self.scene.pieces.iter().filter(|p| p.visible);
        let names: Vec<&str> = self
            .scene
            .pieces
            .iter()
            .filter(|p| !p.visible && !self.is_instance_source(p.id))
            .map(|p| p.name.as_str())
            .collect();
        if !names.is_empty() {
            let what = if names.len() == 1 { "A hidden piece was" } else { "Hidden pieces were" };
            notes.push(format!("{what} left out: {}. Show it first to include it.", list(&names)));
        }
        if visible().any(|p| p.mesh.hidden().contains(&true)) {
            notes.push("Hidden faces were left out.".into());
        }
        let everything = matches!(format, ExportFormat::Glb | ExportFormat::Gltf);
        if (everything || format == ExportFormat::Blend) && !baked && self.timeline.cache.is_some() {
            notes.push(
                "The movement was left out because a piece changed shape since it was baked. Bake again to include it."
                    .into(),
            );
        }
        if everything {
            let loose: Vec<&str> = visible()
                .filter(|p| p.fur.as_ref().is_some_and(|c| !c.fits(&p.mesh)))
                .map(|p| p.name.as_str())
                .collect();
            if !loose.is_empty() {
                notes
                    .push(format!("The fur of {} was left out: Rebind it to the changed surface first.", list(&loose)));
            }
            return;
        }
        // What only the full file holds, when the scene has it.
        let mut only = Vec::new();
        if visible().any(|p| p.fur.is_some()) {
            only.push("fur");
        }
        if visible().any(|p| !p.instancers.is_empty()) {
            only.push("copies");
        }
        if self.timeline.cache.is_some() && format != ExportFormat::Blend {
            only.push("movement");
        }
        if !self.scene.cameras.shots.is_empty() {
            only.push("cameras");
        }
        if self.view.lighting.enabled {
            only.push("lights");
        }
        if !only.is_empty() {
            let ext = format.extension();
            notes.push(format!(
                "A .{ext} file can't hold the {}. Export everything (.glb) has it all.",
                only.join(", ")
            ));
        }
    }

    /// Export the visible pieces (hidden faces left out) and wait for it. A `.glb` or `.gltf`
    /// has everything in the scene, with each piece's living stroke groups as shape keys (morph
    /// targets), so the layers can be dialled in Blender or a game engine; the file shows the
    /// surface as it is now.
    pub fn export(&mut self, path: &Path) {
        self.status = match self.prepare_export(path) {
            Ok(prepared) => prepared.run().status,
            Err(why) => why,
        };
    }

    /// [`Self::export`] on a thread of its own. What comes of it is in `export_report`.
    pub(crate) fn export_in_background(&mut self, path: &Path) {
        if self.export_run.is_some() {
            self.show_toast("One export at a time: the last one is still being saved.");
            return;
        }
        self.export_report = None;
        let path = if cfg!(target_os = "android") { replaceable(path.to_path_buf()) } else { path.to_path_buf() };
        let prepared = match self.prepare_export(&path) {
            Ok(prepared) => prepared,
            Err(why) => {
                self.finish_export(Report { path, status: why.clone(), failed: Some(why), ..Report::default() });
                return;
            }
        };
        let (tx, done) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("export".into()).spawn(move || {
            let _ = tx.send(prepared.run());
        });
        match spawned {
            Ok(_) => self.export_run = Some(Run { path, done }),
            Err(e) => {
                let why = format!("Export failed: {e}");
                self.finish_export(Report { path, status: why.clone(), failed: Some(why), ..Report::default() });
            }
        }
    }

    /// Take in a finished export. Call often. RETURNS: whether one finished.
    pub(crate) fn poll_export(&mut self) -> bool {
        let Some(run) = &self.export_run else { return false };
        let report = match run.done.try_recv() {
            Ok(report) => report,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => {
                let why = "Export failed: it stopped unexpectedly. Nothing was saved.".to_owned();
                Report { path: run.path.clone(), status: why.clone(), failed: Some(why), ..Report::default() }
            }
        };
        self.export_run = None;
        self.finish_export(report);
        true
    }

    fn finish_export(&mut self, report: Report) {
        self.status = report.status.clone();
        log::info!("{}", report.status);
        self.export_report = Some(report);
    }
}

impl Prepared {
    /// Write the file.
    pub(crate) fn run(self) -> Report {
        let path = self.path.clone();
        let notes = self.notes.clone();
        match self.write() {
            Ok((status, contents)) => {
                let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
                Report {
                    status: format!("Exported {} ({status})", path.display()),
                    path,
                    failed: None,
                    bytes,
                    contents,
                    notes,
                }
            }
            Err(e) => {
                let why = match &e {
                    oxy_io::Error::Io(e) if e.kind() == std::io::ErrorKind::StorageFull => {
                        "Export failed: there isn't enough free space on this device.".to_owned()
                    }
                    oxy_io::Error::Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                        format!("Export failed: this device doesn't let the app save {} there.", path.display())
                    }
                    // The words for reading a file don't fit here.
                    oxy_io::Error::Format(e) => format!("Export failed: {e}"),
                    e => format!("Export failed: {e}"),
                };
                Report { path, status: why.clone(), failed: Some(why), ..Report::default() }
            }
        }
    }

    fn write(self) -> oxy_io::Result<(String, Vec<String>)> {
        let visible: Vec<&Piece> = self.pieces.iter().map(|s| &s.piece).collect();
        let physics = self
            .physics
            .as_ref()
            .map(|physics| crate::physics_interop::tessera_scene(physics, self.bake.as_ref(), &visible));
        let pieces: Vec<oxy_io::ExportPiece> = self
            .pieces
            .iter()
            .map(|s| oxy_io::ExportPiece {
                shapes: s.shapes.clone(),
                group_path: s.group_path.clone(),
                ..oxy_io::ExportPiece::new(&s.piece.name, &s.piece.mesh)
            })
            .collect();
        let shape =
            |n: usize, t: usize| format!("{}, {}", counted(n, "piece", "pieces"), counted(t, "triangle", "triangles"));
        match self.format {
            ExportFormat::Glb | ExportFormat::Gltf => self.write_everything(pieces, physics),
            ExportFormat::Blend => {
                let keys = pieces.iter().map(|p| p.shapes.len()).sum();
                let (s, note) = crate::blend_export::export(&self.path, &pieces, &visible, physics.as_ref(), keys)?;
                let mut contents = vec![shape(s.pieces, s.triangles)];
                if keys > 0 {
                    contents.push(counted(keys, "sculpt layer as a shape key", "sculpt layers as shape keys"));
                }
                if self.bake.is_some() {
                    contents.push("Movement and physics".into());
                }
                let status = format!("{} pieces, {} triangles{note}, for Blender 4.2 or later", s.pieces, s.triangles);
                Ok((status, contents))
            }
            _ => {
                let options = oxy_io::ExportOptions { gltf: self.compression, mm_per_unit: self.mm_per_unit };
                let s = oxy_io::export_pieces_with(&pieces, &self.path, options)?;
                let mut status = format!("{} pieces, {} triangles", s.pieces, s.triangles);
                let mut contents = vec![shape(s.pieces, s.triangles)];
                if self.format == ExportFormat::Threemf {
                    status.push_str(&format!(", {} mm per unit", self.mm_per_unit));
                    contents.push(format!("Sized at {} mm per unit", self.mm_per_unit));
                }
                Ok((status, contents))
            }
        }
    }

    fn write_everything(
        &self,
        pieces: Vec<oxy_io::ExportPiece>,
        physics: Option<oxy_io::tessera::TesseraScene>,
    ) -> oxy_io::Result<(String, Vec<String>)> {
        let place = |id: u64| self.pieces.iter().position(|s| s.piece.id == id);
        // Fur on baked cloth moves with it. Its roots are on the piece's own points.
        type HostAt<'a> = Box<dyn Fn(usize) -> Option<Vec<Vec3>> + Sync + 'a>;
        let moving: Vec<Option<HostAt>> = self
            .pieces
            .iter()
            .map(|s| {
                let cloth = self.bake.as_ref()?.cloth.iter().find(|t| t.piece == s.piece.id)?;
                Some(Box::new(move |k| cloth.own_at(k)) as HostAt)
            })
            .collect();
        let fur: Vec<ExportFur> = self
            .pieces
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let baked = self.bake.as_ref().and_then(|b| b.hair.iter().find(|h| h.0 == s.piece.id));
                Some(ExportFur {
                    piece: i,
                    host: s.skin.as_ref().unwrap_or(&s.piece.mesh),
                    coat: baked.map(|h| &*h.1).or(s.piece.fur.as_deref())?,
                    colors: s.piece.fur_colors,
                    motion: baked.map(|h| (&h.2, h.3.as_slice())),
                    host_at: moving[i].as_deref(),
                })
            })
            .collect();
        let copies = self
            .copies
            .iter()
            .map(|c| ExportCopies {
                source: oxy_io::ExportPiece {
                    group_path: c.group_path.clone(),
                    ..oxy_io::ExportPiece::new(&c.name, &c.mesh)
                },
                material: c.material.clone(),
                places: c.places.to_vec(),
            })
            .collect();
        let step = physics.as_ref().map_or(1, oxy_io::tessera::frame_step);
        let scene = FullScene {
            pieces,
            materials: self.pieces.iter().map(|s| s.material.clone()).collect(),
            parents: self.pieces.iter().map(|s| s.piece.parent.and_then(place)).collect(),
            physics,
            frame: self.frame,
            fur,
            copies,
            cameras: self.cameras.clone(),
            lights: self.lights.clone(),
        };
        let s = full::export_full(&scene, &self.path, self.compression)?;
        let mut status = format!("{} pieces, {} triangles", s.pieces, s.triangles);
        if s.shape_keys > 0 {
            status.push_str(&format!(", {} stroke group(s) as shape keys", s.shape_keys));
        }
        if let Some((first, last)) = s.frames {
            status.push_str(&format!(", moving in frames {first}–{last}"));
        }
        if scene.physics.is_some() {
            status.push_str(", physics for Blender (Tessera)");
        }
        match self.compression {
            oxy_io::GltfCompression::None => {}
            oxy_io::GltfCompression::Quantized => status.push_str(", quantized"),
            oxy_io::GltfCompression::Meshopt => status.push_str(", meshopt-compressed"),
        }
        Ok((status, everything_in(&s, step)))
    }
}

/// The parts of a full file, a line each. What the scene doesn't have isn't mentioned.
fn everything_in(s: &FullStats, step: u32) -> Vec<String> {
    let mut out =
        vec![format!("{}, {}", counted(s.pieces, "piece", "pieces"), counted(s.triangles, "triangle", "triangles"))];
    if s.painted > 0 {
        out.push(format!("Paint on {}", counted(s.painted, "piece", "pieces")));
    }
    let materials = counted(s.materials, "material", "materials");
    out.push(match s.textures {
        0 => materials,
        n => format!("{materials} with {}", counted(n, "picture", "pictures")),
    });
    if s.shape_keys > 0 {
        out.push(counted(s.shape_keys, "sculpt layer as a shape key", "sculpt layers as shape keys"));
    }
    if s.strands > 0 {
        out.push(format!("Fur: {}", counted(s.strands, "strand", "strands")));
    }
    if s.copies > 0 {
        out.push(counted(s.copies, "copy on a surface", "copies on surfaces"));
    }
    if let Some((first, last)) = s.frames {
        let every = if step > 1 { format!(" (every {step}th, to keep the file small enough)") } else { String::new() };
        out.push(format!("Movement: frames {first} to {last}{every}"));
    }
    if s.cameras > 0 {
        out.push(counted(s.cameras, "camera", "cameras"));
    }
    if s.lights > 0 {
        out.push(counted(s.lights, "light", "lights"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_doc::Scene;
    use oxy_mesh::primitives;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("meadow-export-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn wait(e: &mut Editor) -> Report {
        let limit = Instant::now() + Duration::from_secs(600);
        while !e.poll_export() {
            assert!(Instant::now() < limit, "the export never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
        e.export_report.clone().expect("a report")
    }

    fn json(path: &Path) -> serde_json::Value {
        let bytes = std::fs::read(path).unwrap();
        let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        serde_json::from_slice(&bytes[20..20 + len]).unwrap()
    }

    /// The Coral demo: fur, paint, a hidden sculpt and a headset in groups, in one file.
    #[test]
    fn the_coral_demo_goes_out_whole() {
        let mut e = Editor::for_tests();
        e.open_demo();
        let limit = Instant::now() + Duration::from_secs(300);
        while e.job.is_some() && Instant::now() < limit {
            e.poll_job();
            std::thread::sleep(Duration::from_millis(5));
        }
        let shown = e.scene.pieces.iter().filter(|p| p.visible).count();
        assert!(shown > 1 && e.scene.pieces.len() > shown, "{}", e.status);
        let d = match std::env::var_os("MEADOW_EXPORT_SAMPLES") {
            Some(d) => PathBuf::from(d),
            None => dir("coral"),
        };
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("coral.glb");
        e.export_in_background(&path);
        assert!(e.export_run.is_some(), "the app goes on while it is written");
        let report = wait(&mut e);
        assert_eq!(report.failed, None);
        assert!(report.status.starts_with("Exported"), "{}", report.status);
        assert_eq!(report.bytes, std::fs::metadata(&path).unwrap().len());
        let lines = report.contents.join("\n");
        eprintln!("{} bytes\n{lines}\n{}", report.bytes, report.notes.join("\n"));
        assert!(lines.contains("Fur: ") && lines.contains("Paint on "), "{lines}");
        assert!(report.notes.iter().any(|n| n.contains("left out")), "the hidden sculpt: {:?}", report.notes);
        let doc = json(&path);
        let nodes = doc["nodes"].as_array().unwrap();
        assert!(nodes.iter().any(|n| n["extras"]["meadow_fur"].is_u64()));
        assert_eq!(nodes.iter().filter(|n| n.get("mesh").is_some()).count(), doc["meshes"].as_array().unwrap().len());
        if std::env::var_os("MEADOW_EXPORT_SAMPLES").is_none() {
            std::fs::remove_dir_all(&d).ok();
        }
    }

    /// One of everything, exported as every type.
    fn full_scene() -> Editor {
        let mut e = Editor::for_tests();
        let mut ball = Piece::new("Ball", primitives::icosphere(3, 0.3));
        ball.mesh.color =
            ball.mesh.positions.iter().map(|p| (*p + Vec3::splat(0.5)).clamp(Vec3::ZERO, Vec3::ONE)).collect();
        ball.mesh.mark_all_dirty();
        let settings =
            oxy_mesh::fur::Settings { length: 0.08, spacing: 0.04, ..oxy_mesh::fur::Settings::for_span(0.6) };
        ball.fur = oxy_mesh::fur::Coat::generate(&ball.mesh.to_data(), settings).with_groom(&ball.mesh).map(Arc::new);
        ball.fur_colors = Some(oxy_mesh::fur::Colors { surface: true, ..oxy_mesh::fur::Colors::new([255; 3], None) });
        let mut towel = primitives::plane(8, 0.6);
        let hung = towel.positions.iter().map(|p| Vec3::new(p.x, 0.9 + (p.z - 0.3), 0.4)).collect();
        towel.replace_positions(hung);
        let mut towel = Piece::new("Towel", towel);
        towel.material =
            Some(oxy_render::GlassMaterial { tint: [40, 90, 200], ..oxy_render::GlassMaterial::CLEAR }.key());
        let mut table = Piece::new("Table", primitives::cube(1, 0.5));
        table.mesh.replace_positions(table.mesh.positions.iter().map(|p| *p + Vec3::X).collect());
        table.parent = Some(ball.id);
        table.render_material.emission = 2.0;
        let mut stud = Piece::new("Stud", primitives::cone(8, 0.03, 0.06));
        stud.visible = false;
        let mut hidden = Piece::new("Spare", primitives::cube(1, 0.1));
        hidden.visible = false;
        table.instancers.push(oxy_doc::Instancer {
            source: stud.id,
            settings: oxy_mesh::instances::Settings { place: oxy_mesh::instances::Place::Faces, ..Default::default() },
        });
        let mut physics = Physics::<u64> { start: 1, end: 9, fps: 24, wind_dir: Vec3::X, ..Default::default() };
        let cloth = oxy_doc::physics::ClothRole { pin_mask: false, pin_above: Some(0.95), ..Default::default() };
        physics.set_role(towel.id, oxy_doc::physics::Role::Cloth(cloth));
        let hair = oxy_doc::physics::HairRole { stiffness: 0.2, ..Default::default() };
        physics.set_role(ball.id, oxy_doc::physics::Role::Hair(hair));
        let mut scene = Scene::new(ball);
        scene.pieces.extend([towel, table, stud, hidden]);
        scene.physics = Some(physics);
        scene.cameras.shots.push(oxy_doc::cameras::Shot { name: "Front".into(), ..Default::default() });
        e.replace_document(scene, None);
        e.view.lighting.enabled = true;
        e.physics_bake();
        let limit = Instant::now() + Duration::from_secs(300);
        while e.job.is_some() && Instant::now() < limit {
            e.poll_job();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(e.live_cache().is_some(), "{}", e.status);
        e.anim_set_frame(6);
        e
    }

    #[test]
    fn one_glb_has_everything_and_the_other_types_say_what_they_lack() {
        let mut e = full_scene();
        let sample = std::env::var_os("MEADOW_EXPORT_SAMPLES").map(PathBuf::from);
        let d = sample.clone().unwrap_or_else(|| dir("full"));
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("everything.glb");
        e.export_in_background(&path);
        let report = wait(&mut e);
        assert_eq!(report.failed, None);
        let lines = report.contents.join("\n");
        for part in [
            "3 pieces",
            "Paint on 1 piece",
            "Fur: ",
            "copies on surfaces",
            "Movement: frames 1 to 9",
            "1 camera",
            "lights",
        ] {
            assert!(lines.contains(part), "{part} in {lines}");
        }
        assert_eq!(report.notes.len(), 1, "{:?}", report.notes);
        assert!(report.notes[0].contains("Spare") && !report.notes[0].contains("Stud"), "{:?}", report.notes);
        assert!(e.status.contains("Blender (Tessera)"), "{}", e.status);
        let doc = json(&path);
        let animation = &doc["animations"][0];
        assert_eq!(animation["channels"].as_array().unwrap().len(), 2, "the cloth and the fur move");
        let used = doc["extensionsUsed"].to_string();
        assert!(used.contains("KHR_materials_transmission") && used.contains("KHR_lights_punctual"), "{used}");
        let towel = doc["meshes"].as_array().unwrap().iter().find(|m| m["name"] == "Towel").unwrap();
        assert_eq!(towel["weights"][5], 1.0, "it shows the frame on the timeline");

        for format in ExportFormat::ALL {
            let path = d.join(format!("each.{}", format.extension()));
            e.export_in_background(&path);
            let report = wait(&mut e);
            assert_eq!(report.failed, None, "{format:?}");
            assert!(report.bytes > 100 && path.is_file(), "{format:?}");
            let lacks = report.notes.iter().any(|n| n.contains("can't hold"));
            assert_eq!(
                lacks,
                !matches!(format, ExportFormat::Glb | ExportFormat::Gltf),
                "{format:?}: {:?}",
                report.notes
            );
        }
        if sample.is_none() {
            std::fs::remove_dir_all(&d).ok();
        }
    }

    #[test]
    fn a_failure_is_told_and_leaves_nothing_behind() {
        let mut e = Editor::for_tests();
        let d = dir("fail");
        e.export_in_background(&d.join("missing/folder/ball.glb"));
        let report = wait(&mut e);
        assert!(report.failed.as_ref().is_some_and(|w| w.starts_with("Export failed")), "{report:?}");
        assert!(e.status.starts_with("Export failed"), "{}", e.status);
        e.export_in_background(&d.join("ball.doc"));
        assert!(e.export_report.take().unwrap().failed.unwrap().contains(".glb"), "says what it can write");
        for p in &mut e.scene.pieces {
            p.visible = false;
        }
        e.export_in_background(&d.join("ball.glb"));
        assert!(e.export_report.take().unwrap().failed.unwrap().contains("no visible pieces"));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn names_never_replace_a_file_by_accident() {
        let d = dir("names");
        assert_eq!(free_name(&d, "Bust", "glb"), d.join("Bust.glb"));
        std::fs::write(d.join("Bust.glb"), b"1").unwrap();
        assert_eq!(free_name(&d, "Bust", "glb"), d.join("Bust 2.glb"));
        assert_eq!(replaceable(d.join("Bust.glb")), d.join("Bust.glb"), "its own file can be replaced");
        assert_eq!(grouped(58_000), "58,000");
        assert_eq!((grouped(7), grouped(1_234_567)), ("7".into(), "1,234,567".into()));
        std::fs::remove_dir_all(&d).ok();
    }
}
