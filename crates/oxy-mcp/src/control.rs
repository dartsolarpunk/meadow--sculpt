//! Tools that drive the whole app, not just the mesh: its commands and
//! menus, a scene summary and an activity feed to follow along without a
//! picture, viewport snapshots behind the user's "Share view with Claude"
//! switch, typed transforms, piece edits and physics.
//!
//! `list_commands` / `run_command` and `list_menus` / `run_menu` work over
//! the app's own command palette and menu model, so a feature added there is
//! reachable by an agent with no change here. Parsing happens here (fails
//! before anything is touched); the app executes.

use crate::tools::{opt_f32, opt_string, opt_u32, opt_u64, opt_usize, opt_vec3, required_string, tool};
use serde_json::{Value, json};

/// Which piece a call means. All empty: the active piece.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PieceRef {
    pub id: Option<u64>,
    pub index: Option<usize>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PieceOp {
    Rename(String),
    Show,
    Hide,
    Delete,
    Duplicate,
    /// Show only this piece.
    Solo,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PhysicsOp {
    /// Settings, roles and the bake/play state as JSON.
    Get,
    /// Change scene settings: any of the fields `get` returns under `settings`.
    Set(Value),
    /// `role`: none, collider, cloth or hair, with optional role fields.
    SetRole {
        piece: PieceRef,
        role: String,
        options: Value,
    },
    Bake,
    StopBake,
    Play,
    Pause,
    Frame(u32),
    /// Keep the shown frame as the pieces' shape (one undo step).
    ApplyFrame,
    ClearCache,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ControlAction {
    ListCommands { query: Option<String> },
    RunCommand { id: String },
    ListMenus { menu: Option<String> },
    RunMenu { path: String },
    SceneSummary,
    Activity { since: Option<u64>, limit: usize },
    ViewSnapshot,
    TransformPiece { piece: PieceRef, translate: [f32; 3], rotate_deg: [f32; 3], scale: [f32; 3] },
    PieceEdit { piece: PieceRef, op: PieceOp },
    Physics(PhysicsOp),
}

/// Most activity entries one call returns.
pub const ACTIVITY_LIMIT: usize = 200;

pub fn is_read_only(name: &str) -> bool {
    matches!(name, "list_commands" | "list_menus" | "scene_summary" | "activity" | "view_snapshot")
}

fn piece_ref(args: &Value) -> Result<PieceRef, String> {
    Ok(PieceRef { id: opt_u64(args, "id")?, index: opt_usize(args, "index")?, name: opt_string(args, "name")? })
}

fn scale(args: &Value) -> Result<[f32; 3], String> {
    match args.get("scale") {
        None | Some(Value::Null) => Ok([1.0; 3]),
        Some(Value::Number(_)) => {
            let s = opt_f32(args, "scale")?.unwrap_or(1.0);
            Ok([s; 3])
        }
        Some(_) => opt_vec3(args, "scale").map(|v| v.unwrap_or([1.0; 3])),
    }
}

/// Parse a control tool. `None`: not one of these tools.
pub fn parse(name: &str, args: &Value) -> Option<Result<ControlAction, String>> {
    let parsed = match name {
        "list_commands" => opt_string(args, "query").map(|query| ControlAction::ListCommands { query }),
        "run_command" => required_string(args, "id").map(|id| ControlAction::RunCommand { id }),
        "list_menus" => opt_string(args, "menu").map(|menu| ControlAction::ListMenus { menu }),
        "run_menu" => required_string(args, "path").map(|path| ControlAction::RunMenu { path }),
        "scene_summary" => Ok(ControlAction::SceneSummary),
        "activity" => (|| {
            let limit = opt_u32(args, "limit")?.map_or(50, |n| n as usize).clamp(1, ACTIVITY_LIMIT);
            Ok(ControlAction::Activity { since: opt_u64(args, "since")?, limit })
        })(),
        "view_snapshot" => Ok(ControlAction::ViewSnapshot),
        "transform_piece" => (|| {
            let piece = piece_ref(args)?;
            let translate = opt_vec3(args, "translate")?.unwrap_or([0.0; 3]);
            let rotate_deg = opt_vec3(args, "rotate_deg")?.unwrap_or([0.0; 3]);
            let scale = scale(args)?;
            if scale.iter().any(|s| s.abs() < 1e-4) {
                return Err("`scale` can't be zero".into());
            }
            if translate == [0.0; 3] && rotate_deg == [0.0; 3] && scale == [1.0; 3] {
                return Err("transform_piece needs translate, rotate_deg or scale".into());
            }
            Ok(ControlAction::TransformPiece { piece, translate, rotate_deg, scale })
        })(),
        "piece_edit" => (|| {
            let piece = piece_ref(args)?;
            let op = match required_string(args, "op")?.as_str() {
                "rename" => {
                    let to = required_string(args, "new_name")?;
                    let to = to.trim();
                    if to.is_empty() || to.chars().count() > 120 {
                        return Err("`new_name` must be 1–120 characters".into());
                    }
                    PieceOp::Rename(to.to_owned())
                }
                "show" => PieceOp::Show,
                "hide" => PieceOp::Hide,
                "delete" => PieceOp::Delete,
                "duplicate" => PieceOp::Duplicate,
                "solo" => PieceOp::Solo,
                other => return Err(format!("unknown op `{other}` (rename, show, hide, delete, duplicate, solo)")),
            };
            Ok(ControlAction::PieceEdit { piece, op })
        })(),
        "physics" => (|| {
            let op = match required_string(args, "op")?.as_str() {
                "get" => PhysicsOp::Get,
                "set" => {
                    let settings = args.get("settings").cloned().unwrap_or(Value::Null);
                    if !settings.is_object() {
                        return Err("`settings` must be an object of the fields to change".into());
                    }
                    PhysicsOp::Set(settings)
                }
                "set_role" => {
                    let role = required_string(args, "role")?.to_ascii_lowercase();
                    if !matches!(role.as_str(), "none" | "collider" | "cloth" | "hair") {
                        return Err(format!("unknown role `{role}` (none, collider, cloth, hair)"));
                    }
                    let options = args.get("options").cloned().unwrap_or_else(|| json!({}));
                    if !options.is_object() {
                        return Err("`options` must be an object".into());
                    }
                    PhysicsOp::SetRole { piece: piece_ref(args)?, role, options }
                }
                "bake" => PhysicsOp::Bake,
                "stop_bake" => PhysicsOp::StopBake,
                "play" => PhysicsOp::Play,
                "pause" => PhysicsOp::Pause,
                "frame" => PhysicsOp::Frame(opt_u32(args, "frame")?.ok_or("missing `frame`")?),
                "apply_frame" => PhysicsOp::ApplyFrame,
                "clear_cache" => PhysicsOp::ClearCache,
                other => {
                    return Err(format!(
                        "unknown op `{other}` (get, set, set_role, bake, stop_bake, play, pause, frame, apply_frame, clear_cache)"
                    ));
                }
            };
            Ok(ControlAction::Physics(op))
        })(),
        _ => return None,
    };
    Some(parsed)
}

/// Definitions for `tools/list`.
pub fn tool_defs() -> Vec<Value> {
    let piece = json!({"id": {"type": "integer"}, "index": {"type": "integer"}, "name": {"type": "string", "description": "Piece name (id or index win if given)"}});
    let with_piece = |extra: Value| {
        let mut p = piece.clone();
        if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(e.clone());
        }
        p
    };
    vec![
        tool(
            "scene_summary",
            "Everything loaded and running, as JSON: open tabs (file, unsaved changes), pieces (id, name, visible, triangles, bounds, subdivision levels, fur, physics role), the active piece, brush, symmetry, physics settings and bake/play state, a running operation and its progress, recent undo steps, the status line, and whether the user is sharing the view. Read this first.",
            &json!({}),
            &[],
        ),
        tool(
            "activity",
            "What happened since `since` (a cursor from an earlier reply; omit for the latest entries): operations started and finished with their results and timings, undo steps recorded by the user or an agent, status messages, tabs opened, and tool calls. Returns {cursor, entries}. Poll it to follow along while the user works.",
            &json!({"since": {"type": "integer"}, "limit": {"type": "integer", "description": "1-200, default 50"}}),
            &[],
        ),
        tool(
            "view_snapshot",
            "A PNG of the viewport as the user sees it, only while the user has switched on Share view with Claude (otherwise an error says so). The reply says how image pixels map to viewport pixels for screen-space strokes.",
            &json!({}),
            &[],
        ),
        tool(
            "list_commands",
            "Every command in the app's command palette: id, name, what it does, menu location and shortcut. Optional `query` filters by words. Run one with run_command.",
            &json!({"query": {"type": "string"}}),
            &[],
        ),
        tool(
            "run_command",
            "Run a command by its id from list_commands, exactly as choosing it in the command palette does. Changes are undoable and labelled as yours. Commands that open a file chooser can't run here: use open/import/save/export with a path.",
            &json!({"id": {"type": "string"}}),
            &["id"],
        ),
        tool(
            "list_menus",
            "The app's menus as a tree: each item's path (\"View › Shading › X-ray\"), whether it is enabled, and its check mark. Optional `menu` (a top-level title such as File or View) limits the tree.",
            &json!({"menu": {"type": "string"}}),
            &[],
        ),
        tool(
            "run_menu",
            "Choose a menu item by its path from list_menus (› or > between levels, case-insensitive), as clicking it does. Disabled items are refused.",
            &json!({"path": {"type": "string"}}),
            &["path"],
        ),
        tool(
            "transform_piece",
            "Move, rotate and/or scale a piece about its centre (the transform gizmo's pivot), as one undo step: scale first, then rotate_deg around X, Y, Z, then translate in world units. Omit id/index/name for the active piece.",
            &with_piece(json!({
                "translate": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                "rotate_deg": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                "scale": {"description": "A number, or [x, y, z]", "type": ["number", "array"]}
            })),
            &[],
        ),
        tool(
            "piece_edit",
            "Change a piece: op rename (with new_name), show, hide, delete, duplicate, or solo (show only it). One undo step. Omit id/index/name for the active piece.",
            &with_piece(json!({
                "op": {"type": "string", "enum": ["rename", "show", "hide", "delete", "duplicate", "solo"]},
                "new_name": {"type": "string"}
            })),
            &["op"],
        ),
        tool(
            "physics",
            "Physics & animation (cloth and hair on the timeline). op get: settings, roles and bake/play state. set: change settings (gravity, gravity_strength, gravity_dir, wind, wind_dir, wind_speed, gust, gust_rate, turbulence, turbulence_scale, air_drag, floor, floor_height, quality 0-2, substeps, fps 24/30/60, start, end, seed). set_role: role none/collider/cloth/hair for a piece, options for cloth {preset 0 silk..4 cape, pin_mask, pin_above, pin_group, thickness, self_collision, friction, stiffness} or hair {stiffness, damping, wind_response, collide}. bake (runs in the background; follow it with activity), stop_bake, play, pause, frame (with `frame`), apply_frame (keep the shown frame, one undo step), clear_cache. Settings and roles are undoable.",
            &with_piece(json!({
                "op": {"type": "string", "enum": ["get", "set", "set_role", "bake", "stop_bake", "play", "pause", "frame", "apply_frame", "clear_cache"]},
                "settings": {"type": "object"},
                "role": {"type": "string", "enum": ["none", "collider", "cloth", "hair"]},
                "options": {"type": "object"},
                "frame": {"type": "integer"}
            })),
            &["op"],
        ),
    ]
}

/// Menu paths compare without case, accepting `>` or `›` between levels.
pub fn normalize_path(path: &str) -> String {
    path.replace('>', "›")
        .split('›')
        .map(|part| part.trim().trim_end_matches('…').trim_end_matches("...").trim().to_lowercase())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" › ")
}

/// Whether a command matches every word of a `list_commands` query.
pub fn matches_query(query: &str, haystack: &str) -> bool {
    let hay = haystack.to_lowercase();
    query.split_whitespace().all(|w| hay.contains(&w.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{Action, is_read_only as read_only, parse_action, tool_defs as all_defs};

    #[test]
    fn control_tools_parse_and_are_listed() {
        let names: Vec<String> = all_defs().iter().map(|d| d["name"].as_str().unwrap().to_owned()).collect();
        for n in [
            "scene_summary",
            "activity",
            "view_snapshot",
            "list_commands",
            "run_command",
            "list_menus",
            "run_menu",
            "transform_piece",
            "piece_edit",
            "physics",
        ] {
            assert!(names.iter().any(|x| x == n), "{n} missing");
        }
        assert!(read_only("activity") && read_only("view_snapshot") && !read_only("run_command"));
        let Ok(Action::Control(ControlAction::RunCommand { id })) =
            parse_action("run_command", &json!({"id": "Remesh"}))
        else {
            panic!("run_command did not parse")
        };
        assert_eq!(id, "Remesh");
        assert!(parse_action("run_command", &json!({})).is_err());
        assert!(matches!(
            parse_action("activity", &json!({"limit": 5000})),
            Ok(Action::Control(ControlAction::Activity { since: None, limit: ACTIVITY_LIMIT }))
        ));
    }

    #[test]
    fn transforms_need_a_change_and_accept_a_uniform_scale() {
        assert!(parse("transform_piece", &json!({})).unwrap().is_err());
        assert!(parse("transform_piece", &json!({"scale": 0})).unwrap().is_err());
        let Some(Ok(ControlAction::TransformPiece { scale, translate, piece, .. })) =
            parse("transform_piece", &json!({"scale": 2, "translate": [0, 1, 0], "name": "Cube"}))
        else {
            panic!()
        };
        assert_eq!((scale, translate, piece.name.as_deref()), ([2.0; 3], [0.0, 1.0, 0.0], Some("Cube")));
    }

    #[test]
    fn piece_and_physics_ops_validate_their_arguments() {
        assert!(parse("piece_edit", &json!({"op": "rename"})).unwrap().is_err());
        assert_eq!(
            parse("piece_edit", &json!({"op": "rename", "new_name": " Head ", "index": 1})).unwrap(),
            Ok(ControlAction::PieceEdit {
                piece: PieceRef { index: Some(1), ..PieceRef::default() },
                op: PieceOp::Rename("Head".into())
            })
        );
        assert!(parse("physics", &json!({"op": "fly"})).unwrap().is_err());
        assert!(parse("physics", &json!({"op": "set", "settings": 3})).unwrap().is_err());
        assert!(parse("physics", &json!({"op": "set_role", "role": "jelly"})).unwrap().is_err());
        assert!(matches!(
            parse("physics", &json!({"op": "frame", "frame": 12})).unwrap(),
            Ok(ControlAction::Physics(PhysicsOp::Frame(12)))
        ));
        assert!(parse("not_a_tool", &json!({})).is_none());
    }

    #[test]
    fn menu_paths_and_queries_compare_loosely() {
        assert_eq!(normalize_path("View > Shading>X-ray"), "view › shading › x-ray");
        assert_eq!(normalize_path("File › Export…"), "file › export");
        assert!(matches_query("voxel REMESH", "Remesh — rebuild topology with voxel"));
        assert!(!matches_query("decimate", "Remesh"));
    }
}
