//! Builds the Coral demo project that ships in the app (File > Open the Coral demo).
//!
//! `python3 packaging/demo/make-demo.py /path/to/coral` runs this after it has read
//! Coral out of her game: `coral_demo WORK_DIR OUT.oxb`.
//!
//! Everything is made with the app's own features, so people can take it apart: the
//! coat is live fur with guides, the pattern is vertex color, the body parts are face
//! groups, and the bare sculpt has real subdivision levels.

use glam::Vec3;
use oxy_doc::cameras::Shot;
use oxy_doc::viewport::{SavedViewport, SplitLayout, ViewportCamera};
use oxy_doc::{Piece, Scene, format};
use oxy_mesh::fur::{Coat, Colors, Root, Settings};
use oxy_mesh::multires::Multires;
use oxy_mesh::render_material::RenderMaterial;
use oxy_mesh::{Mesh, MeshData};
use oxy_topo::tessera::{ProjectionRemeshSettings, SymmetryMode, projection_remesh};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// One mesh of the export: its numbers by name.
struct Source {
    data: MeshData,
    /// Fur length in metres and the way it lies, per point (her body only).
    fur: Vec<(f32, Vec3)>,
}

/// The export's header is flat JSON written by our own script, so a small reader is enough.
fn read_sources(dir: &Path) -> Result<HashMap<String, Source>> {
    let header = std::fs::read_to_string(dir.join("coral.json"))?;
    let bytes = std::fs::read(dir.join("coral.bin"))?;
    let floats = |at: usize, n: usize| -> Vec<f32> {
        bytes[at..at + n * 4].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
    };
    let vectors = |at: usize, n: usize| -> Vec<Vec3> {
        floats(at, n * 3).as_chunks::<3>().0.iter().map(|v| Vec3::from_array(*v)).collect()
    };
    let words = |at: usize, n: usize| -> Vec<u32> {
        bytes[at..at + n * 4].as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect()
    };
    let mut out = HashMap::new();
    for item in header.split("{\"name\":\"").skip(1) {
        let name = item.split('"').next().unwrap_or_default().to_owned();
        let number = |key: &str| -> Option<usize> {
            let rest = item.split(&format!("\"{key}\":")).nth(1)?;
            rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
        };
        let need = |key: &str| number(key).ok_or_else(|| format!("{name} has no {key}"));
        let (points, triangles) = (need("points")?, need("triangles")?);
        let data = MeshData {
            positions: vectors(need("positions")?, points),
            triangles: words(need("indices")?, triangles * 3).as_chunks::<3>().0.to_vec(),
            mask: vec![0.0; points],
            groups: words(need("groups")?, triangles),
            hidden: vec![false; triangles],
            color: vectors(need("colors")?, points),
            uv: Vec::new(),
        };
        let fur = match (number("fur_length"), number("fur_lie")) {
            (Some(length), Some(lie)) => floats(length, points).into_iter().zip(vectors(lie, points)).collect(),
            _ => Vec::new(),
        };
        out.insert(name, Source { data, fur });
    }
    Ok(out)
}

fn piece(sources: &mut HashMap<String, Source>, key: &str, name: &str) -> Result<Piece> {
    let source = sources.remove(key).ok_or_else(|| format!("the export has no {key}"))?;
    Ok(Piece::new(name, Mesh::from_data(source.data)))
}

fn blend(values: &[(f32, Vec3)], [a, b, c]: [u32; 3], w: [f32; 3]) -> (f32, Vec3) {
    let at = |v: u32| values[v as usize];
    (at(a).0 * w[0] + at(b).0 * w[1] + at(c).0 * w[2], at(a).1 * w[0] + at(b).1 * w[1] + at(c).1 * w[2])
}

/// Fur on `mesh`: denser where the hair is short (her face and paws), none where the
/// game grows none, combed along the lie of the game's coat.
fn grow(mesh: &Mesh, fur: &[(f32, Vec3)], spacing: [f32; 2], settings: Settings) -> Result<Coat> {
    const SHORT: f32 = 0.0105;
    let data = mesh.to_data();
    let mean = |tri: &[u32; 3]| tri.iter().map(|&v| fur[v as usize].0).sum::<f32>() / 3.0;
    // As dense as one coat can be: open the spacing up until both parts fit in its limit.
    let mut roots: Vec<Root> = Vec::new();
    let mut scale = 1.0;
    let mut hidden_parts = Vec::new();
    for short in [true, false] {
        let mut part = data.clone();
        for (hidden, tri) in part.hidden.iter_mut().zip(&part.triangles) {
            let length = mean(tri);
            *hidden = length < 0.0006 || (length < SHORT) != short;
        }
        hidden_parts.push(part);
    }
    while roots.is_empty() || roots.len() > oxy_mesh::fur::MAX_ROOTS {
        roots.clear();
        for (part, spacing) in hidden_parts.iter().zip(spacing) {
            let grown = Coat::generate(part, Settings { spacing: spacing * scale, ..settings });
            println!("  {} strands {:.4} apart", grown.roots.len(), spacing * scale);
            roots.extend(grown.roots.iter());
        }
        scale *= 1.02;
    }
    // From further off the app draws only the first part of the list, so mix the two densities.
    let shuffled = |key: u32| (key.wrapping_mul(0x9e37_79b9) ^ (key >> 7)).wrapping_mul(0x85eb_ca6b);
    roots.sort_by_key(|root| (shuffled(root.key ^ root.triangle), root.triangle));
    for (key, root) in roots.iter_mut().enumerate() {
        root.key = key as u32;
    }
    let lengths: Vec<f32> = roots
        .iter()
        .map(|root| {
            let (length, _) = blend(fur, mesh.triangles[root.triangle as usize], root.weights);
            let vary = 0.85 + 0.35 * (shuffled(root.key) >> 16) as f32 / 65535.0;
            if length < 0.0006 { 0.0 } else { length * vary * settings.length / 0.0185 }
        })
        .collect();
    let mut coat = Coat {
        settings,
        topology: oxy_mesh::fur::topology_signature(mesh.vertex_count(), &mesh.triangles),
        roots: roots.into(),
        groom: None,
        locks: Arc::default(),
        styles: Arc::default(),
        lengths: Some(lengths.into()),
        rebind_source: None,
    };
    coat.groom = coat.bind_groom(&mesh.positions, &mesh.normals, &mesh.triangles);
    let groom = coat.groom.as_ref().ok_or("no guides")?;
    let headings: Vec<Vec3> = groom
        .guide_roots
        .iter()
        .map(|&root| {
            let root = &coat.roots[root as usize];
            blend(fur, mesh.triangles[root.triangle as usize], root.weights).1.normalize_or_zero()
        })
        .collect();
    println!("  {} strands on {} guides", coat.roots.len(), headings.len());
    coat.comb_strand_guides(mesh, &headings);
    Ok(coat)
}

/// Her body again without fur, from a light quad cage up to the full sculpt, one subdivision level at a time.
fn with_levels(body: &Mesh, quads: usize, levels: usize) -> Result<Piece> {
    let settings = ProjectionRemeshSettings {
        target_quads: quads,
        all_quads: true,
        symmetry: SymmetryMode::X,
        ..Default::default()
    };
    let mut mesh = projection_remesh(body, &settings).map_err(|e| format!("{e:?}"))?;
    let mut stack = Multires::new_catmull_clark(&mesh, None);
    let sources = [body];
    let projector = oxy_topo::SurfaceProjector::new(&sources);
    println!("  level 0: {} triangles", mesh.triangle_count());
    for level in 1..=levels {
        mesh = Mesh::from_data(stack.add_level(&mesh));
        stack.bind(&mesh);
        projector.project_detail(&mut mesh, true);
        stack.set_projected_positions(&mesh);
        println!("  level {level}: {} triangles", mesh.triangle_count());
    }
    let mut piece = Piece::new("Coral, bare sculpt with levels", mesh);
    piece.multires = Some(stack);
    piece.visible = false;
    Ok(piece)
}

fn shot(id: u32, name: &str, target: Vec3, distance: f32, yaw: f32, pitch: f32) -> Shot {
    Shot { id, name: name.into(), target, distance, yaw, pitch, focus_depth: distance, ..Default::default() }
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [work, out] = args.as_slice() else { return Err("usage: coral_demo WORK_DIR OUT.oxb".into()) };
    let mut sources = read_sources(Path::new(work))?;

    // ---- her body, with the coat
    let source = sources.remove("body").ok_or("the export has no body")?;
    let mesh = Mesh::from_data(source.data);
    // `from_data` reorders the points; bring the fur values along.
    let fur: Vec<(f32, Vec3)> = mesh.source_vertices().iter().map(|&v| source.fur[v as usize]).collect();
    println!("body: {} triangles", mesh.triangle_count());
    let number = |key: &str, default: f32| std::env::var(key).ok().and_then(|v| v.parse().ok()).unwrap_or(default);
    let settings = Settings {
        length: number("FUR_LENGTH", 0.021),
        width: number("FUR_WIDTH", 0.0017),
        spacing: number("FUR_SPACING", 0.0050),
        ..Settings::for_span(1.0)
    };
    let coat = grow(&mesh, &fur, [number("FUR_SHORT", 0.0033), settings.spacing], settings)?;
    let study = with_levels(&mesh, 2500, 2)?;
    let mut body = Piece::new("Coral's body and fur", mesh);
    body.material = Some("preset:pearl".into());
    body.fur = Some(Arc::new(coat));
    body.fur_colors = Some(Colors { surface: true, center: 25, ..Colors::new([232, 232, 238], Some([255; 3])) });

    let metal = RenderMaterial { base_color: [235; 3], roughness: 0.3, metallic: 1.0, ..Default::default() };
    let gloss = RenderMaterial { base_color: [255; 3], roughness: 0.18, ..Default::default() };
    let mut head = vec![body];
    for (key, name) in [
        ("eyes", "Eyes"),
        ("eyelids", "Eyelids"),
        ("teeth", "Teeth and gums"),
        ("tongue", "Tongue"),
        ("claws", "Claws"),
        ("whiskers", "Whiskers"),
    ] {
        let mut p = piece(&mut sources, key, name)?;
        if key == "whiskers" {
            // The game's whiskers are hair-thin; here they must hold a pixel on a tablet.
            let thicker = p.mesh.positions.iter().zip(&p.mesh.normals).map(|(p, n)| *p + *n * 0.0011).collect();
            p.mesh.replace_positions(thicker);
        }
        p.render_material = gloss;
        p.material = Some("preset:pearl".into());
        head.push(p);
    }
    let mut headset = Vec::new();
    for (key, name) in [
        ("headset_strap", "Strap"),
        ("headset_clasp", "Strap clasp"),
        ("headset_mount", "Temple mount"),
        ("headset_laser", "Laser barrel"),
        ("headset_fins", "Cooling fins"),
        ("headset_lens", "Laser lens"),
        ("headset_light", "Pilot light"),
        ("headset_cable", "Power cable"),
        ("headset_arm", "Display arm"),
        ("headset_frame", "Display frame"),
        ("headset_glass", "Display glass"),
    ] {
        let mut p = piece(&mut sources, key, name)?;
        p.render_material = if key == "headset_strap" { RenderMaterial::default() } else { metal };
        p.material = match key {
            // Clear blue glass: tint, roughness, index of refraction, no frost.
            "headset_glass" => Some("glass:1:110:190:255:0.05:1.45:0".into()),
            _ => Some("preset:pearl".into()),
        };
        if key == "headset_glass" {
            p.render_material.use_viewport_glass = true;
        }
        headset.push(p);
    }
    if let Some(left) = sources.keys().next() {
        return Err(format!("{left} is in the export but not in the demo").into());
    }

    // ---- the scene: three folders, named after what there is to learn in them
    let mut scene = Scene::empty();
    for (name, pieces) in [
        ("1. Coral: sculpt, paint and fur", head),
        ("2. Laser headset: hard parts", headset),
        ("3. How she's built: subdivision levels", vec![study]),
    ] {
        let group = scene.groups.add(name, None);
        for p in pieces {
            scene.groups.members.insert(p.id, group);
            scene.pieces.push(p);
        }
    }
    scene.set_active(0);
    let head = Vec3::new(0.0, 0.73, 0.78);
    scene.cameras.shots = vec![
        shot(1, "Coral", Vec3::new(0.0, 0.42, 0.0), 5.0, 0.62, 0.10),
        shot(2, "Face and fur", head, 1.0, 0.62, 0.08),
        shot(3, "Laser headset", Vec3::new(0.06, 0.755, 0.80), 0.7, 1.05, 0.12),
        shot(4, "Front paw", Vec3::new(0.11, 0.06, 0.38), 0.75, 0.75, 0.35),
        shot(5, "Coat along the back", Vec3::new(0.0, 0.62, -0.05), 1.7, 1.9, 0.65),
    ];
    scene.cameras.selected = Some(1);

    let mut data = scene.to_data();
    let first = &data.cameras.shots[number("SHOT", 1.0) as usize - 1];
    let camera = ViewportCamera {
        target: first.target,
        distance: first.distance,
        yaw: first.yaw,
        pitch: first.pitch,
        roll: 0.0,
        fov_y: first.fov_y(),
        orthographic: false,
    };
    data.viewport = Some(SavedViewport { cameras: [camera; 2], split: SplitLayout::Off, divider: 0.5, active_pane: 0 });
    format::save(&data, Path::new(out))?;
    // Read it back: what isn't in the file isn't in the demo.
    let back = format::load(Path::new(out))?;
    let coat = back.pieces[0].fur.as_ref().ok_or("the fur was not saved")?;
    println!(
        "{} pieces, {} groups, {} strands, {} levels",
        back.pieces.len(),
        back.groups.groups.len(),
        coat.roots.len(),
        back.pieces.last().and_then(|p| p.multires.as_ref()).map_or(0, Multires::level_count)
    );
    Ok(())
}
