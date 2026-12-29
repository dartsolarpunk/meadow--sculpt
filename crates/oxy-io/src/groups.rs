//! Reading back the groups that [`crate::export_pieces`] writes, so a file
//! exported from a project with groups opens with the same groups.
//!
//! - glTF/GLB: nodes without a mesh that hold other nodes are groups; a
//!   piece's path is the names of the group nodes above it, outermost first.
//! - OBJ: a `g Body/Arms` line directly before an `o Name` line puts that
//!   object in the groups `Body` > `Arms`. A `g` line anywhere else (other
//!   programs use them for material or smoothing groups) is ignored.
//!
//! Pieces are matched by name, in file order: the importers name pieces the
//! same way.

use crate::{Error, Result};
use serde_json::Value;
use std::path::Path;

/// `(piece name, group path outermost first)` for every piece in the file
/// that is in a group, in file order. Formats without groups give none.
pub fn read_group_paths(path: &Path) -> Result<Vec<(String, Vec<String>)>> {
    let bytes = std::fs::read(path)?;
    Ok(match crate::extension(path).as_str() {
        "glb" | "gltf" => group_paths_gltf(&bytes)?,
        "obj" => group_paths_obj(&bytes),
        _ => Vec::new(),
    })
}

/// The JSON of a `.glb` or `.gltf` file.
fn gltf_json(bytes: &[u8]) -> Result<Value> {
    let bad = |m: &str| Error::Format(format!("glTF: {m}"));
    let json = if bytes.starts_with(b"glTF") {
        let len = bytes.get(12..16).ok_or_else(|| bad("truncated header"))?;
        let len = u32::from_le_bytes(len.try_into().expect("4 bytes")) as usize;
        if bytes.get(16..20) != Some(b"JSON") {
            return Err(bad("first chunk isn't JSON"));
        }
        bytes.get(20..20 + len).ok_or_else(|| bad("truncated JSON chunk"))?
    } else {
        bytes
    };
    serde_json::from_slice(json).map_err(|e| bad(&e.to_string()))
}

/// Group paths in a glTF document, walking the default scene's node tree
/// depth first as the importer does.
pub fn group_paths_gltf(bytes: &[u8]) -> Result<Vec<(String, Vec<String>)>> {
    let doc = gltf_json(bytes)?;
    let empty = Vec::new();
    let nodes = doc.get("nodes").and_then(Value::as_array).unwrap_or(&empty);
    let scene = doc.get("scene").and_then(Value::as_u64).unwrap_or(0) as usize;
    let roots: Vec<usize> = doc
        .get("scenes")
        .and_then(|s| s.get(scene))
        .and_then(|s| s.get("nodes"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_u64).map(|x| x as usize).collect())
        .unwrap_or_default();
    let meshes = doc.get("meshes").and_then(Value::as_array).unwrap_or(&empty);
    let mut out = Vec::new();
    let mut stack: Vec<(usize, Vec<String>)> = roots.into_iter().rev().map(|r| (r, Vec::new())).collect();
    let mut visits = 0usize;
    while let Some((ni, path)) = stack.pop() {
        visits += 1;
        if visits > 1_000_000 || path.len() > 256 {
            return Err(Error::Format("glTF: the node tree loops or is too deep".into()));
        }
        let Some(node) = nodes.get(ni) else { continue };
        let children: Vec<usize> = node
            .get("children")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_u64).map(|x| x as usize).collect())
            .unwrap_or_default();
        let name = node.get("name").and_then(Value::as_str);
        match node.get("mesh").and_then(Value::as_u64) {
            Some(mi) => {
                let name = name.or_else(|| meshes.get(mi as usize)?.get("name")?.as_str());
                if let Some(name) = name.filter(|_| !path.is_empty()) {
                    out.push((name.to_owned(), path.clone()));
                }
                for &c in children.iter().rev() {
                    stack.push((c, path.clone()));
                }
            }
            None => {
                let mut inner = path.clone();
                if !children.is_empty() {
                    inner.push(name.unwrap_or("Group").to_owned());
                }
                for &c in children.iter().rev() {
                    stack.push((c, inner.clone()));
                }
            }
        }
    }
    Ok(out)
}

/// Group paths in an OBJ file (see the module notes).
pub fn group_paths_obj(bytes: &[u8]) -> Vec<(String, Vec<String>)> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = Vec::new();
    let mut pending: Option<Vec<String>> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("g ") {
            let path: Vec<String> =
                rest.trim().split('/').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect();
            pending = (!path.is_empty()).then_some(path);
            continue;
        }
        if let Some(name) = line.strip_prefix("o ")
            && let Some(path) = pending.take()
        {
            out.push((name.trim().to_owned(), path));
            continue;
        }
        pending = None;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ExportPiece, export_pieces};
    use oxy_mesh::primitives;

    fn pieces<'a>(meshes: &'a [oxy_mesh::Mesh; 3]) -> Vec<ExportPiece<'a>> {
        let mut head = ExportPiece::new("Head", &meshes[0]);
        head.group_path = vec!["Body".into()];
        let mut arm = ExportPiece::new("Arm L", &meshes[1]);
        arm.group_path = vec!["Body".into(), "Arms".into()];
        let loose = ExportPiece::new("Lamp", &meshes[2]);
        vec![head, arm, loose]
    }

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("oxy-io-groups-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn meshes() -> [oxy_mesh::Mesh; 3] {
        [primitives::icosphere(1, 1.0), primitives::cube(1, 0.5), primitives::cube(1, 0.2)]
    }

    fn expected() -> Vec<(String, Vec<String>)> {
        vec![("Head".into(), vec!["Body".into()]), ("Arm L".into(), vec!["Body".into(), "Arms".into()])]
    }

    #[test]
    fn glb_keeps_the_group_tree_as_nodes() {
        let dir = scratch("glb");
        let m = meshes();
        for ext in ["glb", "gltf"] {
            let path = dir.join(format!("groups.{ext}"));
            export_pieces(&pieces(&m), &path).unwrap();
            assert_eq!(read_group_paths(&path).unwrap(), expected(), "{ext}");
            // The tree itself: Body holds Head and the Arms group; Lamp is a root.
            let doc = gltf_json(&std::fs::read(&path).unwrap()).unwrap();
            let nodes = doc["nodes"].as_array().unwrap();
            let roots: Vec<&str> = doc["scenes"][0]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| nodes[r.as_u64().unwrap() as usize]["name"].as_str().unwrap())
                .collect();
            assert_eq!(roots, ["Body", "Lamp"]);
            let body = nodes.iter().find(|n| n["name"] == "Body").unwrap();
            assert!(body.get("mesh").is_none());
            let kids: Vec<&str> = body["children"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| nodes[c.as_u64().unwrap() as usize]["name"].as_str().unwrap())
                .collect();
            assert_eq!(kids, ["Head", "Arms"]);
            // The pieces still open as before, in place.
            let back = crate::import_pieces(&path).unwrap();
            let names: Vec<&str> = back.iter().map(|(n, _)| n.as_str()).collect();
            assert_eq!(names, ["Head", "Arm L", "Lamp"]);
            assert!((back[0].1.bounds().extent() - m[0].bounds().extent()).length() < 1e-2);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn obj_names_each_part_by_its_group_path() {
        let dir = scratch("obj");
        let path = dir.join("groups.obj");
        let m = meshes();
        export_pieces(&pieces(&m), &path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("g Body\no Head\n"), "{}", &text[..200.min(text.len())]);
        assert!(text.contains("g Body/Arms\no Arm L\n"));
        assert!(text.contains("\no Lamp\n") && !text.contains("g Lamp"));
        assert_eq!(read_group_paths(&path).unwrap(), expected());
        let back = crate::import_pieces(&path).unwrap();
        let names: Vec<&str> = back.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Head", "Arm L", "Lamp"], "pieces keep their own names");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn foreign_group_lines_are_not_taken_for_groups() {
        // A material/smoothing group after the object, as other programs write.
        let obj = b"o Cube\ng Cube_Material\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\no Other\nv 0 0 1\nf 1 2 4\n";
        assert!(group_paths_obj(obj).is_empty());
    }
}
