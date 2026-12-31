//! Tool catalogue and argument parsing.
//!
//! Parsing fails before any mesh is touched, with a message the agent can
//! act on. Execution lives in the host (the headless session or the app).

use crate::stroke::{MaskOp, Space, local_path};
use oxy_sculpt::BrushKind;
use oxy_sculpt::preset::kind_from_key;
use serde_json::{Map, Value, json};

/// Brush by key (`clay_strips`) or label (`Clay Strips`).
pub fn brush_from_name(name: &str) -> Option<BrushKind> {
    let trimmed = name.trim();
    let key = trimmed.to_ascii_lowercase().replace([' ', '-'], "_");
    kind_from_key(&key).or_else(|| BrushKind::ALL.into_iter().find(|k| k.label().eq_ignore_ascii_case(trimmed)))
}

pub fn brush_index(kind: BrushKind) -> usize {
    BrushKind::ALL.iter().position(|k| *k == kind).unwrap_or(0)
}

/// Text plus an optional PNG. `is_error` is the MCP tool-error flag: the
/// call was understood, and the text says why it did not change the scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolResult {
    pub text: String,
    pub image_png: Option<Vec<u8>>,
    pub is_error: bool,
}

impl ToolResult {
    pub fn ok(text: impl Into<String>) -> Self {
        Self { text: text.into(), image_png: None, is_error: false }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self { text: text.into(), image_png: None, is_error: true }
    }

    pub fn with_image(text: impl Into<String>, png: Vec<u8>) -> Self {
        Self { text: text.into(), image_png: Some(png), is_error: false }
    }
}

/// A validated tool call.
#[derive(Debug, Clone)]
pub enum Action {
    SceneInfo,
    ListPieces,
    PieceInfo {
        id: Option<u64>,
        index: Option<usize>,
        name: Option<String>,
    },
    SelectPiece {
        id: Option<u64>,
        index: Option<usize>,
        name: Option<String>,
    },
    Open {
        path: std::path::PathBuf,
        discard: bool,
    },
    Save {
        path: Option<std::path::PathBuf>,
    },
    Import {
        path: std::path::PathBuf,
    },
    Export {
        path: std::path::PathBuf,
    },
    AddPrimitive {
        kind: String,
    },
    SelectBrush {
        name: String,
    },
    SetBrush {
        size: Option<f32>,
        strength: Option<f32>,
    },
    SetSymmetry {
        x: Option<bool>,
        y: Option<bool>,
        z: Option<bool>,
        radial: Option<u32>,
        axis: Option<String>,
    },
    Stroke {
        space: Space,
        points: Vec<glam::Vec3>,
        invert: bool,
        pressure: f32,
    },
    Mask {
        op: MaskOp,
    },
    Remesh {
        resolution: Option<u32>,
    },
    Decimate {
        keep_percent: Option<f32>,
        triangles: Option<u32>,
    },
    Subdivide {
        smooth: bool,
    },
    Undo,
    Redo,
    SetCamera(CameraSet),
    Screenshot,
    /// The document, pieces and camera as JSON (see [`crate::state`]).
    SceneState,
    /// Changes after `since`, waiting up to `timeout_ms` for one.
    Changes {
        since: Option<u64>,
        timeout_ms: u32,
    },
    /// The active piece's living strokes and their groups (RFC 0017).
    ListStrokes,
    /// A Strokes window action (see [`crate::strokes`]).
    EditStrokes(crate::strokes::StrokeOp),
    /// A piece's arrays as an `OXYG` file.
    GetGeometry {
        id: Option<u64>,
        index: Option<usize>,
        name: Option<String>,
        fields: Option<Vec<crate::state::Field>>,
    },
    /// Apply positions, colors and/or mask from an `OXYG` file onto a piece.
    SetGeometry {
        path: std::path::PathBuf,
        id: Option<u64>,
        index: Option<usize>,
        name: Option<String>,
        /// When set, must match the piece's current topology version.
        topology_version: Option<u64>,
        undo_group: Option<String>,
    },
    /// The camera and pixel dimensions a viewport overlay must match.
    GetViewportState,
    /// Display local raw RGBA8 pixels while the view still matches.
    SetViewportImage {
        path: std::path::PathBuf,
        view_token: String,
    },
    ClearViewportImage,
    /// Apply absolute values to a subset of the current piece's vertices.
    PatchGeometry {
        id: Option<u64>,
        index: Option<usize>,
        name: Option<String>,
        topology_version: u64,
        undo_group: Option<String>,
        patch: crate::state::GeometryPatch,
    },
    /// Commands, menus, the scene summary, activity, snapshots, transforms,
    /// piece edits and physics (see [`crate::control`]). Desktop app only.
    Control(crate::control::ControlAction),
}

/// Camera fields a `set_camera` call may change. Omitted JSON fields stay `None`.
#[derive(Debug, Clone)]
pub struct CameraSet {
    pub view: Option<String>,
    pub yaw_deg: Option<f32>,
    pub pitch_deg: Option<f32>,
    pub distance: Option<f32>,
    pub target: Option<[f32; 3]>,
    pub orthographic: Option<bool>,
    pub frame: bool,
}

/// Names that only read the document. The app runs these even mid-stroke.
pub fn is_read_only(name: &str) -> bool {
    matches!(
        name,
        "scene_info"
            | "list_pieces"
            | "piece_info"
            | "screenshot"
            | "scene_state"
            | "changes"
            | "get_geometry"
            | "get_viewport_state"
            | "list_strokes"
    ) || crate::control::is_read_only(name)
}

pub fn parse_action(name: &str, args: &Value) -> Result<Action, String> {
    let args = if args.is_null() { &Value::Object(Map::new()) } else { args };
    if !args.is_object() {
        return Err("tool arguments must be an object".into());
    }
    match name {
        "scene_info" => Ok(Action::SceneInfo),
        "list_pieces" => Ok(Action::ListPieces),
        "piece_info" => Ok(Action::PieceInfo {
            id: opt_u64(args, "id")?,
            index: opt_usize(args, "index")?,
            name: opt_string(args, "name")?,
        }),
        "select_piece" => {
            let action = Action::SelectPiece {
                id: opt_u64(args, "id")?,
                index: opt_usize(args, "index")?,
                name: opt_string(args, "name")?,
            };
            if matches!(action, Action::SelectPiece { id: None, index: None, name: None }) {
                return Err("select_piece needs id, index or name".into());
            }
            Ok(action)
        }
        "open" => Ok(Action::Open {
            path: required_path(args, "path")?,
            discard: opt_bool(args, "discard")?.unwrap_or(false),
        }),
        "save" => Ok(Action::Save { path: opt_path(args, "path")? }),
        "import" => Ok(Action::Import { path: required_path(args, "path")? }),
        "export" => Ok(Action::Export { path: required_path(args, "path")? }),
        "add_primitive" => Ok(Action::AddPrimitive { kind: required_string(args, "kind")? }),
        "select_brush" => Ok(Action::SelectBrush { name: required_string(args, "name")? }),
        "set_brush" => Ok(Action::SetBrush { size: opt_f32(args, "size")?, strength: opt_f32(args, "strength")? }),
        "set_symmetry" => Ok(Action::SetSymmetry {
            x: opt_bool(args, "x")?,
            y: opt_bool(args, "y")?,
            z: opt_bool(args, "z")?,
            radial: opt_u32(args, "radial")?,
            axis: opt_string(args, "radial_axis")?,
        }),
        "stroke" => parse_stroke(args),
        "mask" => {
            let name = required_string(args, "op")?;
            let op = MaskOp::parse(&name).ok_or_else(|| {
                format!("unknown mask op `{name}` (clear, fill, invert, blur, sharpen, grow, shrink, cavities, peaks)")
            })?;
            Ok(Action::Mask { op })
        }
        "remesh" => Ok(Action::Remesh { resolution: opt_u32(args, "resolution")? }),
        "decimate" => {
            let action = Action::Decimate {
                keep_percent: opt_f32(args, "keep_percent")?,
                triangles: opt_u32(args, "triangles")?,
            };
            if matches!(action, Action::Decimate { keep_percent: None, triangles: None }) {
                return Err("decimate needs keep_percent or triangles".into());
            }
            Ok(action)
        }
        "subdivide" => Ok(Action::Subdivide { smooth: opt_bool(args, "smooth")?.unwrap_or(true) }),
        "undo" => Ok(Action::Undo),
        "redo" => Ok(Action::Redo),
        "set_camera" => Ok(Action::SetCamera(CameraSet {
            view: opt_string(args, "view")?,
            yaw_deg: opt_f32(args, "yaw_deg")?,
            pitch_deg: opt_f32(args, "pitch_deg")?,
            distance: opt_f32(args, "distance")?,
            target: opt_vec3(args, "target")?,
            orthographic: opt_bool(args, "orthographic")?,
            frame: opt_bool(args, "frame")?.unwrap_or(false),
        })),
        "screenshot" => Ok(Action::Screenshot),
        "scene_state" => Ok(Action::SceneState),
        "changes" => Ok(Action::Changes {
            since: opt_u64(args, "since")?,
            timeout_ms: opt_u32(args, "timeout_ms")?.unwrap_or(0),
        }),
        "list_strokes" => Ok(Action::ListStrokes),
        // One parser for both tools (and the plugin API), split by whether
        // the op removes strokes, so each tool's annotations are true.
        "edit_strokes" | "remove_strokes" => {
            let op = crate::strokes::parse_stroke_op(args)?;
            match (name, op.removes()) {
                ("edit_strokes", true) => Err(format!(
                    "`{}` removes strokes, which is remove_strokes",
                    args["op"].as_str().unwrap_or_default()
                )),
                ("remove_strokes", false) => Err(format!(
                    "`{}` doesn't remove strokes, which is edit_strokes (remove_strokes: delete, delete_group, keep_unmasked, bake)",
                    args["op"].as_str().unwrap_or_default()
                )),
                _ => Ok(Action::EditStrokes(op)),
            }
        }
        "get_geometry" => {
            let fields = match args.get("fields") {
                None | Some(Value::Null) => None,
                Some(Value::Array(items)) => {
                    let mut out = Vec::new();
                    for item in items {
                        let name = item.as_str().ok_or("`fields` must be an array of strings")?;
                        let field = crate::state::Field::parse(name).ok_or_else(|| {
                            format!(
                                "unknown field `{name}` (positions, normals, indices, colors, mask, groups, hidden)"
                            )
                        })?;
                        if !out.contains(&field) {
                            out.push(field);
                        }
                    }
                    if out.is_empty() {
                        return Err("`fields` is empty".into());
                    }
                    Some(out)
                }
                Some(_) => return Err("`fields` must be an array of strings".into()),
            };
            Ok(Action::GetGeometry {
                id: opt_u64(args, "id")?,
                index: opt_usize(args, "index")?,
                name: opt_string(args, "name")?,
                fields,
            })
        }
        "set_geometry" => Ok(Action::SetGeometry {
            path: required_path(args, "path")?,
            id: opt_u64(args, "id")?,
            index: opt_usize(args, "index")?,
            name: opt_string(args, "name")?,
            topology_version: opt_u64(args, "topology_version")?,
            undo_group: undo_group(args)?,
        }),
        "get_viewport_state" => Ok(Action::GetViewportState),
        "set_viewport_image" => Ok(Action::SetViewportImage {
            path: required_path(args, "path")?,
            view_token: required_string(args, "view_token")?.to_string(),
        }),
        "clear_viewport_image" => Ok(Action::ClearViewportImage),
        "patch_geometry" => Ok(Action::PatchGeometry {
            id: opt_u64(args, "id")?,
            index: opt_usize(args, "index")?,
            name: opt_string(args, "name")?,
            topology_version: opt_u64(args, "topology_version")?.ok_or("missing topology_version")?,
            undo_group: undo_group(args)?,
            patch: serde_json::from_value(args.get("patch").ok_or("missing patch")?.clone())
                .map_err(|e| format!("invalid geometry patch: {e}"))?,
        }),
        other => match crate::control::parse(other, args) {
            Some(parsed) => parsed.map(Action::Control),
            None => Err(format!("unknown tool `{other}`")),
        },
    }
}

fn undo_group(args: &Value) -> Result<Option<String>, String> {
    let group = opt_string(args, "undo_group")?;
    if group.as_ref().is_some_and(|g| g.trim().is_empty() || g.len() > 128) {
        return Err("undo_group must contain 1–128 bytes and cannot be blank".into());
    }
    Ok(group)
}

fn parse_stroke(args: &Value) -> Result<Action, String> {
    let space = match required_string(args, "space")?.to_ascii_lowercase().as_str() {
        "world" => Space::World,
        "screen" => Space::Screen,
        other => return Err(format!("stroke space must be \"world\" or \"screen\", not `{other}`")),
    };
    let raw =
        args.get("points").and_then(Value::as_array).ok_or("stroke needs points: an array of [x, y] or [x, y, z]")?;
    if raw.is_empty() {
        return Err("stroke needs at least one point".into());
    }
    let mut points = Vec::with_capacity(raw.len());
    for (i, p) in raw.iter().enumerate() {
        let coords = p.as_array().ok_or_else(|| format!("point {i} must be an array of numbers"))?;
        if coords.len() < 2 || coords.len() > 3 {
            return Err(format!("point {i} must have 2 or 3 numbers"));
        }
        let num = |n: usize| -> Result<f32, String> {
            coords.get(n).and_then(Value::as_f64).map(|v| v as f32).ok_or_else(|| format!("point {i} must be numbers"))
        };
        let x = num(0)?;
        let y = num(1)?;
        let z = if coords.len() == 3 { num(2)? } else { 0.0 };
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            return Err(format!("point {i} is not a finite number"));
        }
        points.push(glam::Vec3::new(x, y, z));
    }
    Ok(Action::Stroke {
        space,
        points,
        invert: opt_bool(args, "invert")?.unwrap_or(false),
        pressure: opt_f32(args, "pressure")?.unwrap_or(1.0),
    })
}

pub(crate) fn required_string(args: &Value, key: &str) -> Result<String, String> {
    opt_string(args, key)?.ok_or_else(|| format!("missing `{key}`"))
}

pub(crate) fn opt_string(args: &Value, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().map(|s| Some(s.to_owned())).ok_or_else(|| format!("`{key}` must be a string")),
    }
}

pub(crate) fn required_path(args: &Value, key: &str) -> Result<std::path::PathBuf, String> {
    local_path(&required_string(args, key)?)
}

pub(crate) fn opt_path(args: &Value, key: &str) -> Result<Option<std::path::PathBuf>, String> {
    match opt_string(args, key)? {
        None => Ok(None),
        Some(s) => local_path(&s).map(Some),
    }
}

pub(crate) fn opt_bool(args: &Value, key: &str) -> Result<Option<bool>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_bool().map(Some).ok_or_else(|| format!("`{key}` must be a boolean")),
    }
}

pub(crate) fn opt_f32(args: &Value, key: &str) -> Result<Option<f32>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let n = v.as_f64().ok_or_else(|| format!("`{key}` must be a number"))? as f32;
            if n.is_finite() { Ok(Some(n)) } else { Err(format!("`{key}` must be finite")) }
        }
    }
}

pub(crate) fn opt_u32(args: &Value, key: &str) -> Result<Option<u32>, String> {
    match opt_f32(args, key)? {
        None => Ok(None),
        Some(n) if n >= 0.0 && n <= u32::MAX as f32 => Ok(Some(n as u32)),
        Some(_) => Err(format!("`{key}` is out of range")),
    }
}

pub(crate) fn opt_u64(args: &Value, key: &str) -> Result<Option<u64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| format!("`{key}` must be a non-negative integer")),
    }
}

pub(crate) fn opt_usize(args: &Value, key: &str) -> Result<Option<usize>, String> {
    Ok(opt_u64(args, key)?.map(|n| n as usize))
}

pub(crate) fn opt_vec3(args: &Value, key: &str) -> Result<Option<[f32; 3]>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let arr = v.as_array().ok_or_else(|| format!("`{key}` must be [x, y, z]"))?;
            if arr.len() != 3 {
                return Err(format!("`{key}` must be [x, y, z]"));
            }
            let mut out = [0.0; 3];
            for (i, slot) in out.iter_mut().enumerate() {
                let n = arr[i].as_f64().ok_or_else(|| format!("`{key}` must be numbers"))? as f32;
                if !n.is_finite() {
                    return Err(format!("`{key}` must be finite"));
                }
                *slot = n;
            }
            Ok(Some(out))
        }
    }
}

fn schema(properties: &Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
    })
}

/// What a tool does to the user's work, for MCP's tool annotations
/// (`readOnlyHint` / `destructiveHint`). Clients use them to decide whether
/// to ask the user before a call, so they must be the honest reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    /// Only reads the document, the app or its state.
    Read,
    /// Changes state, but only adds to the scene or changes view, tool or
    /// selection settings: nothing the user made is changed or removed.
    Write,
    /// Changes or removes the user's sculpt data or files, even when the
    /// change is undoable.
    Destructive,
}

pub(crate) use Effect::{Destructive as D, Read as R, Write as W};

/// One `tools/list` entry. `title` is the human-readable name clients show;
/// `idempotent` says that repeating the call with the same arguments has no
/// further effect (read tools always are). Every tool acts only inside the
/// app on the user's own machine, so `openWorldHint` is false.
pub(crate) fn tool(
    name: &str,
    title: &str,
    effect: Effect,
    idempotent: bool,
    description: &str,
    properties: &Value,
    required: &[&str],
) -> Value {
    let read = effect == Effect::Read;
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": schema(properties, required),
        "annotations": {
            "title": title,
            "readOnlyHint": read,
            "destructiveHint": effect == Effect::Destructive,
            "idempotentHint": read || idempotent,
            "openWorldHint": false,
        },
    })
}

/// MCP `tools/list` payload. Descriptions say what each tool does and
/// returns, factually: no instructions to the model (Claude's connector
/// directory rejects those; see `docs/connector-directory.md`).
pub fn tool_defs() -> Vec<Value> {
    let none = json!({});
    let stroke_ops = |ops: &[&str]| json!({"type": "string", "enum": ops});
    let stroke_props = |ops: &[&str]| {
        json!({
            "op": stroke_ops(ops),
            "strokes": {"type": "array", "items": {"type": "integer"}},
            "strength": {"type": "number"},
            "group": {"type": "integer"},
            "visible": {"type": "boolean"},
            "name": {"type": "string"},
            "from": {"type": "integer"},
            "into": {"type": "integer"},
            "axis": {"type": "string", "enum": ["x", "y", "z"]},
            "new": {"type": "string"}
        })
    };
    vec![
        tool(
            "list_strokes",
            "List living strokes",
            R,
            true,
            "Living strokes (not in oxybrush-cli): whether recording is on, and the active piece's editable strokes (id, brush, when made, points moved, strength, group) and groups (id, name, strength, visible, stroke ids), newest stroke first.",
            &none,
            &[],
        ),
        tool(
            "edit_strokes",
            "Edit living strokes",
            W,
            false,
            "Change the active piece's living strokes like the Strokes window, as one undo step, without removing any (not in oxybrush-cli): op set_strength (strokes, strength 0..1.5), solo, show_all, group (strokes, optional name), add_to_group (strokes, group), remove_from_group, group_strength (group, strength), group_visible (group, visible), rename_group (group, name), merge_groups (from, into), ungroup, mirror (strokes, optional axis x/y/z: copies them to the other side of the symmetry plane as new strokes), split_by_side (strokes, optional axis: one stroke per side), sculpt_into (group, or new: a name, or neither: the layer later strokes go into; not an undo step). Stroke and group ids are the ones list_strokes reports. Removing strokes is remove_strokes.",
            &stroke_props(&[
                "set_strength",
                "solo",
                "show_all",
                "group",
                "add_to_group",
                "remove_from_group",
                "group_strength",
                "group_visible",
                "rename_group",
                "merge_groups",
                "ungroup",
                "mirror",
                "split_by_side",
                "sculpt_into",
            ]),
            &["op"],
        ),
        tool(
            "remove_strokes",
            "Remove or bake living strokes",
            D,
            false,
            "Remove living strokes from the active piece, as one undo step (not in oxybrush-cli): op delete (strokes: takes their effect off the model), delete_group (group: the group and its strokes), keep_unmasked (strokes: takes them away where the model is masked), bake (fixes every stroke in place; they stop being editable). Ids are the ones list_strokes reports.",
            &stroke_props(&["delete", "delete_group", "keep_unmasked", "bake"]),
            &["op"],
        ),
        tool(
            "scene_info",
            "Get document info",
            R,
            true,
            "Describe the open document: path, whether it has unsaved changes, the active piece, brush, symmetry, camera and viewport size. Screen-space stroke points are pixels in that viewport (top-left origin).",
            &none,
            &[],
        ),
        tool(
            "list_pieces",
            "List pieces",
            R,
            true,
            "List every piece: index, name, id, triangle and vertex counts, bounds, and whether it is active or hidden.",
            &none,
            &[],
        ),
        tool(
            "piece_info",
            "Get piece details",
            R,
            true,
            "Details of one piece: the active piece when no argument is given, otherwise the piece with this id, index or name.",
            &json!({"id": {"type": "integer"}, "index": {"type": "integer"}, "name": {"type": "string"}}),
            &[],
        ),
        tool(
            "select_piece",
            "Select active piece",
            W,
            true,
            "Make a piece active by id, index or name.",
            &json!({"id": {"type": "integer"}, "index": {"type": "integer"}, "name": {"type": "string"}}),
            &[],
        ),
        tool(
            "open",
            "Open project or mesh",
            D,
            false,
            "Open a .oxb project (replaces the open document) or import another mesh into the scene. A project with unsaved changes is replaced only when discard is true, and its unsaved changes are then lost. Local paths only.",
            &json!({"path": {"type": "string"}, "discard": {"type": "boolean"}}),
            &["path"],
        ),
        tool(
            "save",
            "Save project",
            D,
            true,
            "Save the project atomically. Without path, overwrites the current project file. With a new .oxb path, saves a copy there and makes it current.",
            &json!({"path": {"type": "string"}}),
            &[],
        ),
        tool(
            "import",
            "Import mesh file",
            W,
            false,
            "Import a mesh file (glTF/GLB, OBJ, STL, PLY) as one or more new pieces (one undo step). Does not replace the document. Local paths only.",
            &json!({"path": {"type": "string"}}),
            &["path"],
        ),
        tool(
            "export",
            "Export mesh file",
            D,
            true,
            "Export visible pieces; the extension picks the type. .glb (or .gltf) holds everything in the scene: paint, materials, fur, copies, baked movement, cameras and lights. .blend, .obj, .stl, .ply and .3mf hold what they can. Atomic; replaces an existing file at the path, except the open project or a file opened or imported this session, which it refuses to overwrite.",
            &json!({"path": {"type": "string"}}),
            &["path"],
        ),
        tool(
            "add_primitive",
            "Add shape",
            W,
            false,
            "Add a sphere, cube or plane as a new piece and make it active. One undo step.",
            &json!({"kind": {"type": "string", "enum": ["sphere", "cube", "plane"]}}),
            &["kind"],
        ),
        tool(
            "select_brush",
            "Select brush",
            W,
            true,
            "Select a brush by name or key (draw, clay, clay_strips, smooth, inflate, flatten, amplify, scene_project, pinch, crease, layer, grab, snake_hook, topological_move, polish, planar_trim, noise, sharp_crease, kelvin_grab, kelvin_twist, kelvin_scale, curve_move, mask, paint, paint_groups), or a tool from the same shelf (insert_primitive, tube, plane_clip, line_split, cut_away).",
            &json!({"name": {"type": "string"}}),
            &["name"],
        ),
        tool(
            "set_brush",
            "Set brush size and strength",
            W,
            true,
            "Set brush size (same units as the on-screen size slider, logical points) and/or strength (0 to 1). An omitted field keeps its value.",
            &json!({"size": {"type": "number"}, "strength": {"type": "number"}}),
            &[],
        ),
        tool(
            "set_symmetry",
            "Set symmetry",
            W,
            true,
            "Set the active piece’s mirror axes and radial copies (0 or 1 disables) around radial_axis (x, y or z). An omitted field keeps its value.",
            &json!({"x": {"type": "boolean"}, "y": {"type": "boolean"}, "z": {"type": "boolean"}, "radial": {"type": "integer"}, "radial_axis": {"type": "string", "enum": ["x", "y", "z"]}}),
            &[],
        ),
        tool(
            "stroke",
            "Sculpt a stroke",
            D,
            false,
            "Sculpt along a path on the active piece with the current brush, size, strength and symmetry. space is \"screen\" (viewport pixels, top-left origin, matching screenshot) or \"world\" ([x, y, z]). invert flips the brush. One undo step, labelled with who made it.",
            &json!({"space": {"type": "string", "enum": ["world", "screen"]}, "points": {"type": "array", "items": {"type": "array", "items": {"type": "number"}}}, "invert": {"type": "boolean"}, "pressure": {"type": "number"}}),
            &["space", "points"],
        ),
        tool(
            "mask",
            "Edit mask",
            D,
            false,
            "Change the mask on the active piece: op clear (removes it), fill, invert, blur, sharpen, grow, shrink, cavities or peaks. One undo step.",
            &json!({"op": {"type": "string", "enum": ["clear", "fill", "invert", "blur", "sharpen", "grow", "shrink", "cavities", "peaks"]}}),
            &["op"],
        ),
        tool(
            "remesh",
            "Voxel remesh piece",
            D,
            false,
            "Voxel-remesh the active piece, replacing its triangles. resolution is 8 to 320 (default: the current setting, 128). Runs in the background in the app. Drops subdivision levels (undo restores them).",
            &json!({"resolution": {"type": "integer"}}),
            &[],
        ),
        tool(
            "decimate",
            "Reduce piece",
            D,
            false,
            "Reduce the active piece's triangle count to keep_percent (1 to 100) or to a number of triangles. Runs in the background in the app.",
            &json!({"keep_percent": {"type": "number"}, "triangles": {"type": "integer"}}),
            &[],
        ),
        tool(
            "subdivide",
            "Subdivide piece",
            D,
            false,
            "Subdivide the active piece into 4× the triangles. smooth defaults to true. Runs in the background in the app.",
            &json!({"smooth": {"type": "boolean"}}),
            &[],
        ),
        tool(
            "undo",
            "Undo last step",
            D,
            false,
            "Undo the latest step in the shared history, which may be the user's own edit. The reply names the step undone.",
            &none,
            &[],
        ),
        tool("redo", "Redo", D, false, "Redo the step just undone.", &none, &[]),
        tool(
            "set_camera",
            "Set camera view",
            W,
            true,
            "Aim the view. view is front, back, left, right, top or bottom. Or set yaw_deg, pitch_deg, distance, target [x, y, z], orthographic. frame fits the visible pieces.",
            &json!({"view": {"type": "string", "enum": ["front", "back", "left", "right", "top", "bottom"]}, "yaw_deg": {"type": "number"}, "pitch_deg": {"type": "number"}, "distance": {"type": "number"}, "target": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}, "orthographic": {"type": "boolean"}, "frame": {"type": "boolean"}}),
            &[],
        ),
        tool(
            "screenshot",
            "Get viewport screenshot",
            R,
            true,
            "PNG of the 3D viewport in the app (no panels). Screen-space stroke points use this image's pixels. Not available in oxybrush-cli.",
            &none,
            &[],
        ),
        tool(
            "scene_state",
            "Get scene state as data",
            R,
            true,
            "The document as JSON, for programs: every piece (id, name, counts, bounds, levels, symmetry centre, and topology/edit/face versions that change whenever it does), the visible bounds, and the camera as data (eye, target, up, field of view, column-major view and projection matrices, viewport size).",
            &none,
            &[],
        ),
        tool(
            "changes",
            "Get changes since cursor",
            R,
            true,
            "What changed since a cursor, as JSON events (piece_added, piece_removed, geometry_changed, faces_changed, visibility_changed, renamed, active_piece_changed, camera_changed, document_changed). Without since, returns the current cursor and no events. timeout_ms (up to 10000) waits for the next change instead of returning empty. truncated means some changes were dropped; scene_state has the whole current state.",
            &json!({"since": {"type": "integer"}, "timeout_ms": {"type": "integer"}}),
            &[],
        ),
        tool(
            "get_geometry",
            "Get piece geometry file",
            R,
            true,
            "Write a piece's arrays to a binary OXYG file in a temporary folder and return its path and layout (offsets, types, counts). fields: positions, normals, indices (default) plus colors when painted; also mask, groups, hidden. Without id/index/name, the active piece. The folder keeps only the newest few files. Does not change the document.",
            &json!({"id": {"type": "integer"}, "index": {"type": "integer"}, "name": {"type": "string"}, "fields": {"type": "array", "items": {"type": "string"}}}),
            &[],
        ),
        tool(
            "set_geometry",
            "Set piece geometry from file",
            D,
            false,
            "Apply positions, vertex colors and/or mask from an OXYG file onto a piece (same format as get_geometry). One undo step. Vertex and triangle counts must match; normals, indices, groups and hidden in the file are ignored. With topology_version (from get_geometry or scene_state), a stale write is refused. Without id/index/name, the active piece. Consecutive writes with the same undo_group share one undo entry.",
            &json!({"path": {"type": "string"}, "id": {"type": "integer"}, "index": {"type": "integer"}, "name": {"type": "string"}, "topology_version": {"type": "integer"}, "undo_group": {"type": "string"}}),
            &["path"],
        ),
        tool(
            "get_viewport_state",
            "Get viewport camera",
            R,
            true,
            "The camera matrix (column-major), physical pixel dimensions and view_token for a desktop viewport image.",
            &json!({}),
            &[],
        ),
        tool(
            "set_viewport_image",
            "Show image over viewport",
            W,
            true,
            "Display a local file of top-to-bottom RGBA8 pixels (no header, non-premultiplied, sRGB RGB values), at the dimensions and view_token from get_viewport_state. It clears when the view or scene changes. Desktop, single viewport only.",
            &json!({"path": {"type": "string"}, "view_token": {"type": "string"}}),
            &["path", "view_token"],
        ),
        tool(
            "clear_viewport_image",
            "Remove viewport image",
            W,
            true,
            "Remove the temporary desktop viewport image.",
            &json!({}),
            &[],
        ),
        tool(
            "patch_geometry",
            "Patch piece geometry",
            D,
            false,
            "Set sparse absolute positions, colors or mask values as one undo step. Indices and topology_version are the ones get_geometry reports. Omitted arrays and unlisted vertices are untouched. Consecutive writes to one piece with the same undo_group share one undo entry. Without id/index/name, the active piece.",
            &json!({
                "id": {"type": "integer"}, "index": {"type": "integer"},
                "name": {"type": "string"}, "topology_version": {"type": "integer"},
                "undo_group": {"type": "string"},
                "patch": {
                    "type": "object", "required": ["indices"], "additionalProperties": false,
                    "properties": {
                        "indices": {"type": "array", "items": {"type": "integer", "minimum": 0}},
                        "positions": {"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}},
                        "colors": {"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}},
                        "mask": {"type": "array", "items": {"type": "number"}}
                    }
                }
            }),
            &["topology_version", "patch"],
        ),
    ]
    .into_iter()
    .chain(crate::control::tool_defs())
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_brush_is_found_by_key_and_by_label() {
        for k in BrushKind::ALL {
            assert_eq!(brush_from_name(k.label()), Some(k), "{}", k.label());
            assert_eq!(brush_from_name(&k.label().to_ascii_lowercase().replace(' ', "_")), Some(k), "{}", k.label());
        }
        assert_eq!(brush_from_name("sharp_crease"), Some(BrushKind::SharpCrease));
        assert_eq!(brush_from_name(" Sharp Crease "), Some(BrushKind::SharpCrease));
        assert_eq!(brush_from_name("chisel"), None);
    }

    /// Phrases that tell the model how to behave rather than say what the
    /// tool does. Claude's connector directory rejects such descriptions
    /// (docs/connector-directory.md), and the in-app panel and the local
    /// server get the same text.
    const BEHAVIOUR_PHRASES: &[&str] = &[
        "read this first",
        "call this first",
        "start with",
        "poll",
        "follow along",
        "follow it with",
        "you should",
        "you must",
        "you need to",
        "make sure",
        "be sure to",
        "remember to",
        "don't forget",
        "always call",
        "always use",
        "never call",
        "use this tool",
        "prefer this",
        "ask the user",
        "tell the user",
        "right away",
        "important:",
        "re-read",
        "labeled agent",
        "labelled agent",
        "desktop app only",
    ];

    #[test]
    fn every_tool_meets_the_connector_directory_rules() {
        let defs = tool_defs();
        let mut names = std::collections::HashSet::new();
        for def in &defs {
            let name = def["name"].as_str().expect("name");
            assert!(names.insert(name.to_owned()), "{name} is listed twice");
            assert!(!name.is_empty() && name.len() <= 64, "{name}: names are 1-64 characters");
            assert!(name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'), "{name}");
            let title = def["title"].as_str().unwrap_or_default();
            assert!(!title.trim().is_empty(), "{name} has no title");
            let notes = &def["annotations"];
            assert_eq!(notes["title"], def["title"], "{name}");
            let read = notes["readOnlyHint"].as_bool().unwrap_or_else(|| panic!("{name}: readOnlyHint"));
            let destructive = notes["destructiveHint"].as_bool().unwrap_or_else(|| panic!("{name}: destructiveHint"));
            assert!(notes["idempotentHint"].is_boolean() && notes["openWorldHint"] == false, "{name}");
            assert!(!(read && destructive), "{name} can't be read-only and destructive");
            // The app's own list of reads (run mid-stroke and during jobs) must agree.
            assert_eq!(read, is_read_only(name), "{name}: readOnlyHint and is_read_only disagree");
            let description = def["description"].as_str().unwrap_or_default();
            assert!(description.len() >= 20, "{name}: say what it does");
            let lower = description.to_lowercase();
            for phrase in BEHAVIOUR_PHRASES {
                assert!(!lower.contains(phrase), "{name}: description contains {phrase:?}: {description}");
            }
            assert_eq!(def["inputSchema"]["type"], "object", "{name}");
        }
        // The split mixed tools are gone; their parts are listed.
        assert!(!names.contains("physics"));
        for split in ["physics_get", "physics_set", "delete_piece", "remove_strokes", "edit_strokes", "piece_edit"] {
            assert!(names.contains(split), "{split}");
        }
    }

    #[test]
    fn stroke_ops_go_to_the_tool_whose_hint_fits() {
        assert!(matches!(
            parse_action("edit_strokes", &json!({"op": "solo", "strokes": [1]})),
            Ok(Action::EditStrokes(crate::strokes::StrokeOp::Solo { .. }))
        ));
        let err = parse_action("edit_strokes", &json!({"op": "delete", "strokes": [1]})).unwrap_err();
        assert!(err.contains("remove_strokes"), "{err}");
        assert!(matches!(
            parse_action("remove_strokes", &json!({"op": "bake"})),
            Ok(Action::EditStrokes(crate::strokes::StrokeOp::Bake))
        ));
        assert!(parse_action("remove_strokes", &json!({"op": "show_all"})).unwrap_err().contains("edit_strokes"));
    }
}
