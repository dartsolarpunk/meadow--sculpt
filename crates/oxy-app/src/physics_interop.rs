//! Physics & animation to and from Blender (the Tessera Projection add-on): the scene's
//! physics settings, piece roles and baked frames as the `MEADOW_tessera_physics` glTF
//! extension (`oxy_io::tessera`, specified in docs/formats/meadow-tessera-gltf.md).
//!
//! Export: File > Export with "Include physics & animation" (or the "Blender (Tessera) .glb"
//! export type) writes the bake as morph targets plus a STEP animation, so the cloth plays
//! in Blender without the add-on, and the extension, so the add-on can set the simulation up
//! again. Import: a `.glb`/`.gltf` with the extension gets its roles and settings back (one
//! undo step after the import), fur grown on hair pieces that have none, combed along the
//! file's guides, and its baked frames on the timeline.

use crate::editor::Editor;
use crate::physics_anim::{self, GUIDE_POINTS};
use glam::{Vec2, Vec3};
use oxy_doc::Piece;
use oxy_doc::bake::{ClothBake, HairBake, Quantized, SavedBake};
use oxy_doc::physics::{ClothRole, HairRole, Physics, Role};
use oxy_io::tessera::{
    Fabric, TesseraCloth, TesseraEnvironment, TesseraHair, TesseraPiece, TesseraRole, TesseraScene, TesseraWind,
};
use oxy_mesh::fur::{Coat, GuideRig};
use std::sync::Arc;

const QUALITY: [&str; 3] = ["fast", "balanced", "high"];

fn preset_key(preset: u8) -> String {
    meadow_sim::Preset::ALL[usize::from(preset.min(4))].label().to_lowercase()
}

/// Whether the scene has anything for the extension: a cloth or hair role, or a bake.
pub(crate) fn has_physics(ed: &Editor) -> bool {
    ed.scene.physics.as_ref().is_some_and(|p| p.roles.iter().any(|(_, r)| matches!(r, Role::Cloth(_) | Role::Hair(_))))
        || ed.live_cache().is_some()
}

fn environment(p: &Physics<u64>) -> TesseraEnvironment {
    TesseraEnvironment {
        gravity: p.gravity_dir.normalize_or(Vec3::NEG_Y) * p.gravity_strength,
        gravity_on: p.gravity,
        air_drag: p.air_drag,
        wind: TesseraWind {
            on: p.wind,
            direction: p.wind_dir,
            speed: p.wind_speed,
            gust: p.gust,
            gust_rate: p.gust_rate,
            turbulence: p.turbulence,
            swirl_size: p.turbulence_scale,
            seed: p.seed,
            zone: p.wind_zone.map(|z| (z.center, z.radius, z.inner)),
        },
        floor: p.floor.then_some(p.floor_height),
        quality: QUALITY[usize::from(p.quality.min(2))].into(),
        substeps: u32::from(p.substeps),
    }
}

/// A guide's root triangle and barycentric (b1, b2) on the piece's mesh.
fn guide_roots(coat: &Coat, rig: &GuideRig) -> (Vec<u32>, Vec<Vec2>) {
    let roots = coat.groom.as_ref().map(|g| Arc::clone(&g.guide_roots));
    rig.guides
        .iter()
        .map(|&g| match roots.as_ref().and_then(|r| r.get(g as usize)).and_then(|&r| coat.roots.get(r as usize)) {
            Some(root) => (root.triangle, Vec2::new(root.weights[1], root.weights[2])),
            None => (u32::MAX, Vec2::ZERO),
        })
        .unzip()
}

/// Straight guide polylines for a set of headings (what the viewport draws for a frame).
fn strands_for(coat: &Coat, mesh: &oxy_mesh::Mesh, rig: &GuideRig, directions: &[Vec2]) -> Vec<Vec3> {
    let mut posed = rig.clone();
    posed.rest_directions = directions.to_vec();
    posed.rest_strands(coat, mesh).concat()
}

/// The scene's physics for the pieces in `visible` (in that order, as exported).
pub(crate) fn tessera_scene(ed: &Editor, visible: &[&Piece]) -> TesseraScene {
    let physics = ed.physics();
    let up = physics_anim::environment(&physics).up;
    let bake = physics_anim::live_bake(ed);
    let (start, end) = match &bake {
        Some(b) => (b.start, b.end),
        None => (physics.start, physics.end),
    };
    let mut pieces = Vec::new();
    for (i, p) in visible.iter().enumerate() {
        let role = match physics.role_of(p.id) {
            Role::None => TesseraRole::None,
            Role::Collider => TesseraRole::Collider,
            Role::Cloth(c) => {
                let f = crate::physics_anim::cloth_fabric(&c);
                let frames = bake
                    .as_ref()
                    .and_then(|b| b.cloth.iter().find(|(id, _)| *id == p.id))
                    .map(|(_, f)| f.clone())
                    .unwrap_or_default();
                TesseraRole::Cloth(TesseraCloth {
                    preset: preset_key(c.preset),
                    fabric: Fabric {
                        density: f.density,
                        stretch: f.stretch,
                        shear: f.shear,
                        bend: f.bend,
                        damping: f.damping,
                        friction: f.friction,
                        drag: f.drag,
                        lift: f.lift,
                    },
                    thickness: c.thickness,
                    self_collision: c.self_collision,
                    pin_mask: c.pin_mask,
                    pin_above: c.pin_above,
                    pin_group: c.pin_group,
                    pin_weights: physics_anim::pin_weights(&p.mesh, &c, up),
                    frames,
                })
            }
            Role::Hair(h) => {
                let baked = bake.as_ref().and_then(|b| b.hair.iter().find(|t| t.0 == p.id));
                let rigged = match baked {
                    Some((_, coat, rig, _)) => Some(((**coat).clone(), rig.clone())),
                    None => p.fur.as_ref().and_then(|c| c.with_groom(&p.mesh)).and_then(|coat| {
                        let rig = coat.guide_rig(&p.mesh, GUIDE_POINTS).filter(|r| !r.is_empty())?;
                        Some((coat, rig))
                    }),
                };
                let Some((coat, rig)) = rigged else {
                    pieces.push(TesseraPiece { piece: i, role: TesseraRole::Collider });
                    continue;
                };
                let rest_points = rig.rest_strands(&coat, &p.mesh).concat();
                let (root_face, root_bary) = guide_roots(&coat, &rig);
                let baked_points = baked
                    .map(|(_, _, _, frames)| {
                        frames.iter().flat_map(|dirs| strands_for(&coat, &p.mesh, &rig, dirs)).collect()
                    })
                    .unwrap_or_default();
                TesseraRole::Hair(TesseraHair {
                    stiffness: h.stiffness,
                    damping: h.damping,
                    wind_response: h.wind_response,
                    collisions: h.collide,
                    solver: physics_anim::hair_solver(&h, &rig, physics.air_drag),
                    points_per_guide: rig.points_per_strand(),
                    rest_points,
                    root_face,
                    root_bary,
                    baked_points,
                })
            }
        };
        pieces.push(TesseraPiece { piece: i, role });
    }
    TesseraScene {
        fps: u32::from(physics.fps),
        frame_start: start,
        frame_end: end,
        environment: environment(&physics),
        pieces,
    }
}

/// Write `pieces` (made from `visible`, in order) with the physics to `path`.
pub(crate) fn export(
    ed: &Editor,
    path: &std::path::Path,
    pieces: &[oxy_io::ExportPiece],
    visible: &[&Piece],
) -> Result<String, String> {
    let scene = tessera_scene(ed, visible);
    // The Blender export type avoids meshopt: Blender builds without its decoder library (the
    // `bpy` Python package) can't open such files. Quantized meshes import everywhere.
    let compression = match ed.gltf_compression {
        oxy_io::GltfCompression::Meshopt if ed.export_format == crate::editor::ExportFormat::BlenderGlb => {
            oxy_io::GltfCompression::Quantized
        }
        c => c,
    };
    let stats = oxy_io::tessera::export_with_physics(pieces, &scene, path, compression).map_err(|e| e.to_string())?;
    let cloth =
        scene.pieces.iter().filter(|p| matches!(&p.role, TesseraRole::Cloth(c) if !c.frames.is_empty())).count();
    let hair =
        scene.pieces.iter().filter(|p| matches!(&p.role, TesseraRole::Hair(h) if !h.baked_points.is_empty())).count();
    let step = oxy_io::tessera::frame_step(&scene);
    let mut note = if cloth + hair > 0 {
        format!(
            ", physics: frames {}–{} of {cloth} cloth and {hair} hair piece(s) for Blender (Tessera)",
            scene.frame_start, scene.frame_end
        )
    } else {
        ", physics settings for Blender (Tessera); bake first to include the animation".into()
    };
    if step > 1 {
        note.push_str(&format!(", every {step}th frame to keep the file under 256 MB"));
    }
    Ok(format!("Exported {} ({} pieces, {} triangles{note})", path.display(), stats.pieces, stats.triangles))
}

fn nearest_rate(fps: u32) -> u8 {
    *oxy_doc::physics::FRAME_RATES.iter().min_by_key(|&&r| (i64::from(r) - i64::from(fps)).abs()).unwrap_or(&30)
}

/// Fur for a hair piece imported from a file: the piece's own coat, or one grown to the
/// guides' length, combed along the file's guides. RETURNS: the coat, its rig and, per rig
/// guide, the file guide it follows.
fn coat_for(piece: &Piece, h: &TesseraHair) -> Option<(Coat, GuideRig, Vec<usize>)> {
    let ppg = h.points_per_guide.max(2);
    let count = h.count();
    if count == 0 {
        return None;
    }
    let guide = |g: usize| &h.rest_points[g * ppg..(g + 1) * ppg];
    let mesh = &piece.mesh;
    let coat = match piece.fur.as_ref() {
        Some(c) => (**c).clone(),
        None => {
            let b = mesh.bounds();
            let mut settings = oxy_mesh::fur::Settings::for_span((b.max - b.min).length());
            let mean = (0..count).map(|g| guide(g)[0].distance(guide(g)[ppg - 1])).sum::<f32>() / count as f32;
            if mean.is_finite() && mean > 0.0 {
                settings.length = mean;
            }
            Coat::generate(&mesh.to_data(), settings)
        }
    };
    let coat = coat.with_groom(mesh)?;
    let rig = coat.guide_rig(mesh, GUIDE_POINTS).filter(|r| !r.is_empty())?;
    let rest = rig.rest_strands(&coat, mesh);
    // Each rig guide follows the file guide whose root is nearest.
    let matched: Vec<usize> = rest
        .iter()
        .map(|s| {
            (0..count)
                .min_by(|&a, &b| guide(a)[0].distance_squared(s[0]).total_cmp(&guide(b)[0].distance_squared(s[0])))
                .unwrap_or(0)
        })
        .collect();
    // Shift each file guide to the rig guide's root, so only its direction matters.
    let shifted = |i: usize, points: &[Vec3]| -> Vec<Vec3> {
        let d = rest[i][0] - points[0];
        points.iter().map(|p| *p + d).collect()
    };
    let wanted: Vec<Vec<Vec3>> = matched.iter().enumerate().map(|(i, &g)| shifted(i, guide(g))).collect();
    let directions = rig.directions(&coat, mesh, &rest, |i| &wanted[i]);
    let combed = coat.posed(&rig, &directions);
    let rig = combed.guide_rig(mesh, GUIDE_POINTS).filter(|r| r.guides == rig.guides)?;
    Some((combed, rig, matched))
}

/// Restore the physics of an imported file on its pieces (`first..first + count` in the
/// scene). `scaled`: the import was resized to fit the scene, so baked frames (in the file's
/// units) are left out. RETURNS: a note for the status line.
pub(crate) fn apply_import(ed: &mut Editor, first: usize, count: usize, scene: TesseraScene, scaled: bool) -> String {
    let mut physics = ed.physics();
    let e = &scene.environment;
    physics.gravity = e.gravity_on;
    if let Some(dir) = e.gravity.try_normalize() {
        physics.gravity_dir = dir;
        physics.gravity_strength = e.gravity.length();
    }
    physics.wind = e.wind.on;
    physics.wind_dir = e.wind.direction;
    physics.wind_speed = e.wind.speed;
    physics.gust = e.wind.gust;
    physics.gust_rate = e.wind.gust_rate;
    physics.turbulence = e.wind.turbulence;
    physics.turbulence_scale = e.wind.swirl_size;
    physics.seed = e.wind.seed;
    physics.wind_zone = e.wind.zone.map(|(center, radius, inner)| oxy_doc::physics::WindZone { center, radius, inner });
    physics.air_drag = e.air_drag;
    physics.floor = e.floor.is_some();
    physics.floor_height = e.floor.unwrap_or(0.0);
    physics.quality = QUALITY.iter().position(|q| *q == e.quality).unwrap_or(1) as u8;
    physics.substeps = e.substeps.clamp(1, 16) as u8;
    physics.fps = nearest_rate(scene.fps);
    physics.start = scene.frame_start;
    physics.end = scene.frame_end.max(scene.frame_start + 1);
    let frames = (scene.frame_end - scene.frame_start) as usize;
    let mut cloth_bakes = Vec::new();
    let mut hair_bakes = Vec::new();
    let mut roles = 0;
    for p in scene.pieces {
        if p.piece >= count {
            continue;
        }
        let index = first + p.piece;
        let Some(id) = ed.scene.pieces.get(index).map(|piece| piece.id) else { continue };
        let role = match p.role {
            TesseraRole::None => Role::None,
            TesseraRole::Collider => Role::Collider,
            TesseraRole::Cloth(c) => {
                let preset = meadow_sim::Preset::ALL
                    .iter()
                    .position(|pr| pr.label().eq_ignore_ascii_case(&c.preset))
                    .unwrap_or(1) as u8;
                let piece = &mut ed.scene.pieces[index];
                let n = piece.mesh.vertex_count();
                let pinned = c.pin_weights.len() == n && c.pin_weights.iter().any(|w| *w > 0.0);
                // The file's pins (from a vertex group in Blender, or Meadow's rules) become
                // the mask, which Meadow pins by.
                if pinned {
                    piece.mesh.mask = c.pin_weights.clone();
                    piece.mesh.mark_all_dirty();
                }
                if !scaled && c.frames.len() == frames && frames > 0 && c.frames.iter().all(|f| f.len() == n) {
                    let q = c.frames.iter().map(|f| Quantized::new(f)).collect();
                    cloth_bakes.push(ClothBake { piece: index as u32, frames: Arc::new(q) });
                }
                // Friction and a stiffness scale where the file's fabric differs from the preset's.
                let base = meadow_sim::Preset::ALL[usize::from(preset)].fabric();
                let friction = (c.fabric.friction.is_finite() && (c.fabric.friction - base.friction).abs() > 1e-3)
                    .then_some(c.fabric.friction);
                let scale = c.fabric.bend / base.bend;
                let stiffness = (scale.is_finite() && scale > 0.0 && (scale - 1.0).abs() > 0.01).then_some(scale);
                Role::Cloth(ClothRole {
                    preset,
                    pin_mask: c.pin_mask || pinned,
                    pin_above: c.pin_above,
                    pin_group: c.pin_group,
                    thickness: c.thickness,
                    self_collision: c.self_collision,
                    friction,
                    stiffness,
                })
            }
            TesseraRole::Hair(h) => {
                let piece = &ed.scene.pieces[index];
                let Some((coat, rig, matched)) = coat_for(piece, &h) else { continue };
                let ppg = h.points_per_guide.max(2);
                let per = h.count() * ppg;
                if !scaled && frames > 0 && h.baked_points.len() == frames * per {
                    let mesh = &piece.mesh;
                    let rest = rig.rest_strands(&coat, mesh);
                    let list: Vec<Vec<Vec2>> = (0..frames)
                        .map(|k| {
                            let frame = &h.baked_points[k * per..(k + 1) * per];
                            let wanted: Vec<Vec<Vec3>> = matched
                                .iter()
                                .enumerate()
                                .map(|(i, &g)| {
                                    let pts = &frame[g * ppg..(g + 1) * ppg];
                                    let d = rest[i][0] - pts[0];
                                    pts.iter().map(|p| *p + d).collect()
                                })
                                .collect();
                            rig.directions(&coat, mesh, &rest, |i| &wanted[i])
                        })
                        .collect();
                    hair_bakes.push(HairBake {
                        piece: index as u32,
                        guides: rig.guides.clone(),
                        lengths: rig.lengths.clone(),
                        rest: rig.rest_directions.clone(),
                        points: rig.points_per_strand() as u32,
                        frames: Arc::new(list),
                    });
                }
                ed.scene.pieces[index].fur = Some(Arc::new(coat));
                Role::Hair(HairRole {
                    stiffness: h.stiffness,
                    damping: h.damping,
                    wind_response: h.wind_response,
                    collide: h.collisions,
                })
            }
        };
        physics.set_role(id, role);
        roles += 1;
    }
    ed.physics_set(physics, false);
    let mut note = format!("physics for {roles} piece(s) restored (Physics & animation)");
    if !cloth_bakes.is_empty() || !hair_bakes.is_empty() {
        let saved = SavedBake {
            fps: nearest_rate(scene.fps),
            start: scene.frame_start,
            end: scene.frame_end,
            cloth: cloth_bakes,
            hair: hair_bakes,
            stale: false,
        };
        note = format!("{note}; {}", physics_anim::restore_bake(ed, saved));
    } else if scaled {
        note.push_str("; the baked frames were left out because the import was resized: Bake again");
    }
    note
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_doc::Scene;
    use oxy_mesh::primitives;
    use std::time::{Duration, Instant};

    fn wait_job(e: &mut Editor) {
        let deadline = Instant::now() + Duration::from_secs(300);
        while e.job.is_some() && Instant::now() < deadline {
            e.poll_job();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(e.job.is_none(), "job did not finish");
    }

    /// A towel pinned at its top over a ball with fur, in wind; baked.
    fn baked_scene(e: &mut Editor) -> (u64, u64) {
        let mut ball = Piece::new("Ball", primitives::icosphere(3, 0.3));
        let mut settings = oxy_mesh::fur::Settings::for_span(0.6);
        settings.length = 0.08;
        settings.spacing = 0.04;
        ball.fur = Coat::generate(&ball.mesh.to_data(), settings).with_groom(&ball.mesh).map(Arc::new);
        let mut towel = primitives::plane(8, 0.6);
        let hung = towel.positions.iter().map(|p| Vec3::new(p.x, 0.9 + (p.z - 0.3), 0.4)).collect();
        towel.replace_positions(hung);
        let towel = Piece::new("Towel", towel);
        let (ball_id, towel_id) = (ball.id, towel.id);
        let mut physics = Physics::<u64> { start: 1, end: 9, fps: 24, wind_dir: Vec3::X, ..Default::default() };
        physics.set_role(
            towel_id,
            Role::Cloth(ClothRole { pin_mask: false, pin_above: Some(0.95), ..Default::default() }),
        );
        physics.set_role(ball_id, Role::Hair(HairRole { stiffness: 0.2, ..Default::default() }));
        let mut scene = Scene::new(ball);
        scene.pieces.push(towel);
        scene.physics = Some(physics);
        e.replace_document(scene, None);
        e.physics_bake();
        wait_job(e);
        assert!(e.timeline.cache.is_some(), "{}", e.status);
        (ball_id, towel_id)
    }

    #[test]
    fn a_bake_saves_with_the_project_and_reopens_playable() {
        let mut e = Editor::for_tests();
        let (_, towel) = baked_scene(&mut e);
        let frame6 = e.timeline.cache.as_ref().unwrap().cloth_at(towel, 6).unwrap();
        let dir = std::env::temp_dir().join(format!("meadow-bake-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("baked.oxb");
        oxy_doc::format::save(&e.scene_data(), &path).unwrap();
        let mut f = Editor::for_tests();
        assert!(f.open_project_for_tests(&path), "{}", f.status);
        assert!(f.status.contains("restored"), "{}", f.status);
        let cache = f.timeline.cache.as_ref().expect("bake reopened");
        assert!(!f.timeline.stale);
        assert_eq!((cache.start, cache.end), (1, 9));
        let towel2 = f.scene.pieces[1].id;
        assert_eq!(cache.cloth_at(towel2, 6).unwrap(), frame6, "frames come back exactly");
        f.anim_set_frame(6);
        assert_eq!(f.anim_posed_pieces(), vec![towel2]);
        assert_eq!(f.anim_fur().len(), 1, "fur frames too");
        // Editing after opening marks it stale, like a bake made in the session.
        let mut p = f.physics();
        p.wind_speed += 3.0;
        f.physics_set(p, false);
        f.anim_poll(Instant::now());
        assert!(f.timeline.stale);
        // A stale bake is saved stale and reopens stale.
        let stale_path = dir.join("stale.oxb");
        oxy_doc::format::save(&f.scene_data(), &stale_path).unwrap();
        let mut g = Editor::for_tests();
        assert!(g.open_project_for_tests(&stale_path));
        assert!(g.timeline.stale, "{}", g.status);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn physics_exports_to_glb_and_imports_back() {
        let mut e = Editor::for_tests();
        let (ball, towel) = baked_scene(&mut e);
        let dir = std::env::temp_dir().join(format!("meadow-interop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("scene.glb");
        e.export_physics = true;
        e.export(&path);
        assert!(e.status.contains("Blender (Tessera)"), "{}", e.status);
        let bytes = std::fs::read(&path).unwrap();
        let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let doc: serde_json::Value = serde_json::from_slice(&bytes[20..20 + len]).unwrap();
        assert_eq!(doc["animations"][0]["name"], "Meadow physics");
        let ext = &doc["extensions"]["MEADOW_tessera_physics"];
        assert_eq!(ext["fps"], 24);
        let roles: Vec<&str> = ext["pieces"].as_array().unwrap().iter().map(|p| p["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["hair", "cloth"]);
        assert_eq!(ext["pieces"][1]["cloth"]["morph_targets"], 9);
        assert_eq!(ext["pieces"][0]["hair"]["guides"]["baked_frames"], 9);
        let _ = (ball, towel);

        // Import into a fresh editor: roles, settings, fur and the bake come back.
        let mut f = Editor::for_tests();
        f.replace_document(Scene::empty(), None);
        f.import(&path);
        assert!(f.status.contains("restored"), "{}", f.status);
        let p = f.physics();
        assert_eq!((p.fps, p.start, p.end), (24, 1, 9));
        let towel2 = f.scene.pieces.iter().find(|p| p.name == "Towel").unwrap().id;
        let ball2 = f.scene.pieces.iter().find(|p| p.name == "Ball").unwrap();
        assert!(matches!(p.role_of(towel2), Role::Cloth(c) if c.pin_above == Some(0.95)));
        assert!(matches!(p.role_of(ball2.id), Role::Hair(h) if h.stiffness == 0.2));
        assert!(ball2.fur.is_some(), "fur grown for the hair piece");
        let cache = f.timeline.cache.as_ref().expect("bake imported");
        assert!(!f.timeline.stale, "{}", f.status);
        assert_eq!((cache.start, cache.end), (1, 9));
        f.anim_set_frame(5);
        assert!(f.anim_posed_pieces().contains(&towel2));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Sample files for the Blender side: `MEADOW_INTEROP_SAMPLES=<dir>` writes the
    /// clothesline and furry-ball demo scenes, baked, as `.glb` (plain and meshopt) and `.oxb`.
    #[test]
    fn write_interop_samples() {
        let Ok(dir) = std::env::var("MEADOW_INTEROP_SAMPLES") else { return };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        for kind in ["clothesline", "hair"] {
            let mut e = Editor::for_tests();
            e.demo_physics(kind, None);
            assert!(e.timeline.cache.is_some(), "{kind}: {}", e.status);
            let name = if kind == "hair" { "furry_ball" } else { "clothesline" };
            e.export_physics = true;
            for (compression, suffix) in [
                (oxy_io::GltfCompression::None, ""),
                (oxy_io::GltfCompression::Quantized, "_quantized"),
                (oxy_io::GltfCompression::Meshopt, "_meshopt"),
            ] {
                e.gltf_compression = compression;
                e.export(&dir.join(format!("{name}{suffix}.glb")));
                assert!(e.status.contains("Blender (Tessera)"), "{}", e.status);
                eprintln!("{}", e.status);
            }
            oxy_doc::format::save(&e.scene_data(), &dir.join(format!("{name}.oxb"))).unwrap();
        }
    }
}
