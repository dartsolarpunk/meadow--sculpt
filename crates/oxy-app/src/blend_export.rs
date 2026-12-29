//! File > Export as "Blender .blend": the visible pieces as a file Blender 4.2 LTS and later
//! open directly (written by `oxy_io::blend_write`), with each piece's parent, group (as
//! nested collections), material, UVs, vertex colour, mask and face groups, and the scene's
//! physics: roles and settings as the Tessera add-on's custom properties, a baked cloth as
//! stepped shape keys, fur guides as hair curves with their baked frames.

use crate::editor::Editor;
use oxy_doc::Piece;
use oxy_io::tessera::TesseraRole;

/// What the `.blend` writer needs for each of `visible` (in order).
pub(crate) fn piece_info(visible: &[&Piece]) -> Vec<oxy_io::BlendPieceInfo> {
    visible
        .iter()
        .map(|p| oxy_io::BlendPieceInfo {
            parent: p.parent.and_then(|id| visible.iter().position(|q| q.id == id)),
            // Groups (nested collections) are filled in from the scene's groups once they exist.
            group_path: Vec::new(),
            material: Some(p.render_material),
        })
        .collect()
}

/// Write `pieces` (made from `visible`, in order, with `keys` living-stroke shape keys) to the
/// `.blend` at `path`; returns the status line.
pub(crate) fn export(
    ed: &Editor,
    path: &std::path::Path,
    pieces: &[oxy_io::ExportPiece],
    visible: &[&Piece],
    keys: usize,
) -> Result<String, String> {
    let info = piece_info(visible);
    let physics = crate::physics_interop::has_physics(ed).then(|| crate::physics_interop::tessera_scene(ed, visible));
    let stats = oxy_io::export_blend(pieces, &info, physics.as_ref(), path).map_err(|e| e.to_string())?;
    let mut note = String::new();
    if keys > 0 {
        note = format!(", {keys} stroke group(s) as shape keys");
    }
    if let Some(scene) = &physics {
        let baked = |p: &&oxy_io::tessera::TesseraPiece| match &p.role {
            TesseraRole::Cloth(c) => !c.frames.is_empty(),
            TesseraRole::Hair(h) => !h.baked_points.is_empty(),
            _ => false,
        };
        let n = scene.pieces.iter().filter(baked).count();
        note.push_str(&if n > 0 {
            format!(", physics: frames {}–{} of {n} piece(s) and Tessera settings", scene.frame_start, scene.frame_end)
        } else {
            ", Tessera physics settings (bake first to include the motion)".into()
        });
    }
    Ok(format!(
        "Exported {} ({} pieces, {} triangles{note}) for Blender 4.2 or later",
        path.display(),
        stats.pieces,
        stats.triangles
    ))
}

#[cfg(test)]
mod tests {
    use crate::editor::{Editor, ExportFormat};

    #[test]
    fn export_menu_writes_a_blend_with_materials_parents_and_physics() {
        let mut e = Editor::for_tests();
        e.demo_physics("clothesline", None);
        assert!(e.timeline.cache.is_some(), "{}", e.status);
        let dir = std::env::temp_dir().join(format!("meadow-blend-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        e.export_format = ExportFormat::Blend;
        let path = ExportFormat::Blend.with_default_extension(&dir.join("line"));
        assert_eq!(path.extension().unwrap(), "blend");
        e.export(&path);
        assert!(e.status.contains("for Blender 4.2 or later") && e.status.contains("physics: frames"), "{}", e.status);
        let bytes = std::fs::read(&path).unwrap();
        let summary = oxy_io::inspect_blend(&bytes).unwrap();
        assert_eq!(summary.header.version, 402);
        let visible = e.scene.pieces.iter().filter(|p| p.visible).count();
        assert!(summary.mesh_objects >= visible, "{summary:?}");
        let has = |s: &str| bytes.windows(s.len()).any(|w| w == s.as_bytes());
        assert!(has("meadow_role") && has("meadow_piece") && has("meadow_tessera_env"), "Tessera properties");
        assert!(has("meadow_bake_cloth") && has("key_blocks[\"Frame "), "cloth bake as shape keys");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parents_map_to_places_in_the_export() {
        let a = oxy_doc::Piece::new("A", oxy_mesh::primitives::cube(1, 1.0));
        let mut b = oxy_doc::Piece::new("B", oxy_mesh::primitives::cube(1, 1.0));
        b.parent = Some(a.id);
        let info = super::piece_info(&[&b, &a]);
        assert_eq!(info[0].parent, Some(1));
        assert_eq!(info[1].parent, None);
        assert!(info[0].material.is_some());
    }

    /// `OXY_BLEND_SAMPLES=<dir>`: the clothesline and furry-ball demo scenes, baked, as
    /// `.blend` and as the Tessera `.glb`, which `scripts/blender_blend_check.py` compares.
    #[test]
    fn write_blend_samples_when_asked() {
        let Some(dir) = std::env::var_os("OXY_BLEND_SAMPLES") else { return };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (kind, name) in [("clothesline", "clothesline"), ("hair", "furry_ball")] {
            let mut e = Editor::for_tests();
            e.demo_physics(kind, None);
            assert!(e.timeline.cache.is_some(), "{kind}: {}", e.status);
            e.export_format = ExportFormat::Blend;
            e.export(&dir.join(format!("{name}.blend")));
            assert!(e.status.starts_with("Exported"), "{}", e.status);
            eprintln!("{}", e.status);
            e.export_format = ExportFormat::BlenderGlb;
            e.export(&dir.join(format!("{name}.glb")));
            assert!(e.status.contains("Blender (Tessera)"), "{}", e.status);
        }
    }
}
