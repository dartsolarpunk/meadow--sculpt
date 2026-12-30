//! Tools that drive the whole app, not just the mesh: its commands and
//! menus, a scene summary and an activity feed to follow along without a
//! picture, viewport snapshots behind the user's "Let Claude see the model"
//! switch, typed transforms, piece edits and physics.
//!
//! `list_commands` / `run_command` and `list_menus` / `run_menu` work over
//! the app's own command palette and menu model, so a feature added there is
//! reachable by an agent with no change here. Parsing happens here (fails
//! before anything is touched); the app executes.

use crate::tools::{
    D, R, W, opt_bool, opt_f32, opt_string, opt_u32, opt_u64, opt_usize, opt_vec3, required_string, tool,
};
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

/// Where cloth pins go on an object, in world units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PinArea {
    /// Around a point.
    Ball {
        center: [f32; 3],
        radius: f32,
    },
    /// Between two heights (Y): a belt round a waist.
    Band {
        low: f32,
        high: f32,
    },
    Everywhere,
}

/// One control on the screen and what to do with it. No `value` and no
/// `drag`: press it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ControlUse {
    pub id: Option<String>,
    pub name: Option<String>,
    pub window: Option<String>,
    pub value: Option<Value>,
    /// From and to, as fractions of the control's width and height.
    pub drag: Option<[[f32; 2]; 2]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureButton {
    Primary,
    Secondary,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ControlAction {
    ScreenControls {
        window: Option<String>,
        query: Option<String>,
    },
    UseControl(ControlUse),
    /// Press and drag in the viewport with the tool in hand. `keys`: Shift, Ctrl, Alt.
    ViewportGesture {
        points: Vec<[f32; 2]>,
        button: GestureButton,
        keys: [bool; 3],
        clicks: u32,
    },
    ListCommands {
        query: Option<String>,
    },
    RunCommand {
        id: String,
    },
    ListMenus {
        menu: Option<String>,
    },
    RunMenu {
        path: String,
    },
    SceneSummary,
    Activity {
        since: Option<u64>,
        limit: usize,
    },
    ViewSnapshot,
    TransformPiece {
        piece: PieceRef,
        translate: [f32; 3],
        rotate_deg: [f32; 3],
        scale: [f32; 3],
    },
    PieceEdit {
        piece: PieceRef,
        op: PieceOp,
    },
    Physics(PhysicsOp),
    /// Pick whole objects, as with the Select tool's pointer; optionally put them in a group.
    SelectPieces {
        pieces: Vec<PieceRef>,
        group: Option<String>,
        mode: String,
        make_group: Option<String>,
    },
    /// Paint how strongly an object holds cloth: `strength` 0 erases.
    ClothPins {
        piece: PieceRef,
        cloth: Option<PieceRef>,
        area: PinArea,
        fade: f32,
        strength: f32,
    },
}

/// Most activity entries one call returns.
pub const ACTIVITY_LIMIT: usize = 200;

pub fn is_read_only(name: &str) -> bool {
    matches!(
        name,
        "list_commands"
            | "list_menus"
            | "scene_summary"
            | "activity"
            | "view_snapshot"
            | "physics_get"
            | "screen_controls"
    )
}

fn piece_ref(args: &Value) -> Result<PieceRef, String> {
    Ok(PieceRef { id: opt_u64(args, "id")?, index: opt_usize(args, "index")?, name: opt_string(args, "name")? })
}

/// A piece given as a name or an id.
fn one_piece(v: &Value) -> Result<PieceRef, String> {
    match (v.as_u64(), v.as_str()) {
        (Some(id), _) => Ok(PieceRef { id: Some(id), ..Default::default() }),
        (_, Some(name)) => Ok(PieceRef { name: Some(name.to_owned()), ..Default::default() }),
        _ => Err("a piece is its name or its id".into()),
    }
}

fn point(v: &Value) -> Option<[f32; 2]> {
    let [x, y] = v.as_array()?.as_slice() else { return None };
    let p = [x.as_f64()? as f32, y.as_f64()? as f32];
    p.iter().all(|n| n.is_finite()).then_some(p)
}

fn control_use(args: &Value) -> Result<ControlUse, String> {
    let call = ControlUse {
        id: opt_string(args, "id")?,
        name: opt_string(args, "name")?.filter(|n| !n.trim().is_empty()),
        window: opt_string(args, "window")?,
        value: args.get("value").filter(|v| !v.is_null()).cloned(),
        drag: match args.get("drag").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => {
                let ends: Option<Vec<[f32; 2]>> = v.as_array().and_then(|a| a.iter().map(point).collect());
                let ends = ends.and_then(|e| <[[f32; 2]; 2]>::try_from(e).ok());
                Some(ends.ok_or("`drag` must be [[x, y], [x, y]], from and to, each 0 to 1")?)
            }
        },
    };
    if call.id.is_none() && call.name.is_none() {
        return Err("use_control needs `id` or `name`".into());
    }
    if call.value.is_some() && call.drag.is_some() {
        return Err("pass `value` or `drag`, not both".into());
    }
    Ok(call)
}

/// Most points one gesture follows.
const MAX_GESTURE_POINTS: usize = 256;

fn viewport_gesture(args: &Value) -> Result<ControlAction, String> {
    let points: Option<Vec<[f32; 2]>> =
        args.get("points").and_then(Value::as_array).and_then(|a| a.iter().map(point).collect());
    let points = points.ok_or("`points` must be a list of [x, y] viewport pixels")?;
    if points.is_empty() || points.len() > MAX_GESTURE_POINTS {
        return Err(format!("`points` takes 1 to {MAX_GESTURE_POINTS} points"));
    }
    let button = match opt_string(args, "button")?.as_deref() {
        None | Some("primary") => GestureButton::Primary,
        Some("secondary") => GestureButton::Secondary,
        Some(other) => return Err(format!("unknown button `{other}` (primary, secondary)")),
    };
    let key = |name| opt_bool(args, name).map(|b| b.unwrap_or(false));
    Ok(ControlAction::ViewportGesture {
        points,
        button,
        keys: [key("shift")?, key("ctrl")?, key("alt")?],
        clicks: opt_u32(args, "clicks")?.unwrap_or(1).clamp(1, 3),
    })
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
        "screen_controls" => (|| {
            Ok(ControlAction::ScreenControls { window: opt_string(args, "window")?, query: opt_string(args, "query")? })
        })(),
        "use_control" => control_use(args).map(ControlAction::UseControl),
        "viewport_gesture" => viewport_gesture(args),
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
                "duplicate" => PieceOp::Duplicate,
                "solo" => PieceOp::Solo,
                "delete" => return Err("deleting a piece is delete_piece".into()),
                other => return Err(format!("unknown op `{other}` (rename, show, hide, duplicate, solo)")),
            };
            Ok(ControlAction::PieceEdit { piece, op })
        })(),
        "delete_piece" => piece_ref(args).map(|piece| ControlAction::PieceEdit { piece, op: PieceOp::Delete }),
        "select_pieces" => (|| {
            let pieces = match args.get("pieces") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(list)) => list.iter().map(one_piece).collect::<Result<_, _>>()?,
                Some(_) => return Err("`pieces` must be a list of names or ids".into()),
            };
            let group = opt_string(args, "group")?;
            if pieces.is_empty() && group.is_none() {
                return Err("select_pieces needs `pieces` or `group`".into());
            }
            let mode = opt_string(args, "mode")?.unwrap_or_else(|| "new".into());
            if !matches!(mode.as_str(), "new" | "add" | "remove") {
                return Err(format!("unknown mode `{mode}` (new, add, remove)"));
            }
            Ok(ControlAction::SelectPieces { pieces, group, mode, make_group: opt_string(args, "make_group")? })
        })(),
        "cloth_pins" => (|| {
            let finite = |key: &str| -> Result<Option<f32>, String> {
                let v = opt_f32(args, key)?;
                if v.is_some_and(|v| !v.is_finite()) { Err(format!("`{key}` must be finite")) } else { Ok(v) }
            };
            let area = match (opt_vec3(args, "center")?, finite("low")?, finite("high")?) {
                (Some(center), None, None) => {
                    let radius = finite("radius")?.filter(|r| *r > 0.0).ok_or("`center` needs a `radius` above 0")?;
                    PinArea::Ball { center, radius }
                }
                (None, Some(low), Some(high)) if low <= high => PinArea::Band { low, high },
                (None, None, None) if args.get("everywhere").and_then(Value::as_bool) == Some(true) => {
                    PinArea::Everywhere
                }
                _ => return Err("say where: `center` and `radius`, `low` and `high`, or `everywhere`: true".into()),
            };
            let cloth = args.get("cloth").filter(|v| !v.is_null()).map(one_piece).transpose()?;
            Ok(ControlAction::ClothPins {
                piece: piece_ref(args)?,
                cloth,
                area,
                fade: finite("fade")?.unwrap_or(0.0).max(0.0),
                strength: finite("strength")?.unwrap_or(1.0).clamp(0.0, 1.0),
            })
        })(),
        "physics_get" => Ok(ControlAction::Physics(PhysicsOp::Get)),
        "physics_set" => (|| {
            let settings = args.get("settings").filter(|v| !v.is_null());
            let role = opt_string(args, "role")?;
            let op = match (settings, role) {
                (Some(_), Some(_)) => return Err("pass `settings` or `role`, not both".into()),
                (None, None) => return Err("physics_set needs `settings` or `role`".into()),
                (Some(settings), None) => {
                    if !settings.is_object() {
                        return Err("`settings` must be an object of the fields to change".into());
                    }
                    PhysicsOp::Set(settings.clone())
                }
                (None, Some(role)) => {
                    let role = role.to_ascii_lowercase();
                    if !matches!(role.as_str(), "none" | "collider" | "cloth" | "hair") {
                        return Err(format!("unknown role `{role}` (none, collider, cloth, hair)"));
                    }
                    let options = args.get("options").cloned().unwrap_or_else(|| json!({}));
                    if !options.is_object() {
                        return Err("`options` must be an object".into());
                    }
                    PhysicsOp::SetRole { piece: piece_ref(args)?, role, options }
                }
            };
            Ok(ControlAction::Physics(op))
        })(),
        "physics_playback" => (|| {
            let op = match required_string(args, "op")?.as_str() {
                "play" => PhysicsOp::Play,
                "pause" => PhysicsOp::Pause,
                "frame" => PhysicsOp::Frame(opt_u32(args, "frame")?.ok_or("missing `frame`")?),
                "stop_bake" => PhysicsOp::StopBake,
                other => return Err(format!("unknown op `{other}` (play, pause, frame, stop_bake)")),
            };
            Ok(ControlAction::Physics(op))
        })(),
        "physics_bake" => (|| {
            let op = match required_string(args, "op")?.as_str() {
                "bake" => PhysicsOp::Bake,
                "clear_cache" => PhysicsOp::ClearCache,
                other => return Err(format!("unknown op `{other}` (bake, clear_cache)")),
            };
            Ok(ControlAction::Physics(op))
        })(),
        "physics_apply_frame" => Ok(ControlAction::Physics(PhysicsOp::ApplyFrame)),
        // The old mixed read/write tool, split so each part's annotations are
        // true (docs/connector-directory.md). Named here so a script still
        // calling it learns where its ops went.
        "physics" => Err("`physics` was split: physics_get (get), physics_set (set, set_role), \
             physics_playback (play, pause, frame, stop_bake), physics_bake (bake, clear_cache) and \
             physics_apply_frame (apply_frame)"
            .into()),
        _ => return None,
    };
    Some(parsed)
}

/// Definitions for `tools/list` (see [`crate::tools::tool`] for the hints).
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
            "Get scene summary",
            R,
            true,
            "Everything loaded and running, as JSON: open tabs (file, unsaved changes), pieces (id, name, visible, triangles, bounds, subdivision levels, fur, physics role), the active piece, brush, symmetry, physics settings and bake/play state, a running operation and its progress, recent undo steps, the status line, and whether the user is sharing the view.",
            &json!({}),
            &[],
        ),
        tool(
            "activity",
            "Get activity feed",
            R,
            true,
            "What happened since `since` (a cursor from an earlier reply; without it, the latest entries): operations started and finished with their results and timings, undo steps recorded by the user or an agent, status messages, tabs opened, and tool calls. Returns {cursor, entries}; only entries newer than the cursor.",
            &json!({"since": {"type": "integer"}, "limit": {"type": "integer", "description": "1-200, default 50"}}),
            &[],
        ),
        tool(
            "view_snapshot",
            "Get viewport picture",
            R,
            true,
            "A PNG of the viewport as the user sees it, only while the user has switched on 'Let Claude see the model' (otherwise an error says so). The reply says how image pixels map to viewport pixels for screen-space strokes.",
            &json!({}),
            &[],
        ),
        tool(
            "list_commands",
            "List app commands",
            R,
            true,
            "Every command in the app's command palette: id, name, what it does, menu location and shortcut. Optional `query` filters by words. run_command runs one by id.",
            &json!({"query": {"type": "string"}}),
            &[],
        ),
        tool(
            "run_command",
            "Run app command",
            D,
            false,
            "Run a command by its id from list_commands, exactly as choosing it in the command palette does. A command may change or remove the user's work or act on the app itself (Revert, Close project and Quit show the user a confirmation before discarding changes). Edits are undoable and labelled with the caller in the undo history. Commands that open a file chooser are refused; open, import, save and export take a path instead.",
            &json!({"id": {"type": "string"}}),
            &["id"],
        ),
        tool(
            "list_menus",
            "List menus",
            R,
            true,
            "The app's menus as a tree: each item's path (\"View › Shading › X-ray\"), whether it is enabled, and its check mark. Optional `menu` (a top-level title such as File or View) limits the tree.",
            &json!({"menu": {"type": "string"}}),
            &[],
        ),
        tool(
            "run_menu",
            "Choose menu item",
            D,
            false,
            "Choose a menu item by its path from list_menus (› or > between levels, case-insensitive), as clicking it does. An item may change or remove the user's work. Disabled items, and items that open web pages, the file manager or the clipboard or run outside code, are refused.",
            &json!({"path": {"type": "string"}}),
            &["path"],
        ),
        tool(
            "screen_controls",
            "List controls on screen",
            R,
            true,
            "The windows, panels and controls on the app's screen now, as JSON: each control's id, kind (button, checkbox, choice, slider, number, text, list, section, color, area), name, window, value, range and whether it is on. Every tool with settings has its own window or panel section, opened by run_command or run_menu: brushes and their settings, fur, Tessera, cloth filter, garments, hair and physics, retopology, tubes, plugins the user installed, materials, lights, cameras, rendering. `window` limits the list to one window (\"Main screen\" for the bars and side panels), `query` to controls with those words. A closed section or list shows its controls once it is pressed. `near` tells controls of one name apart.",
            &json!({"window": {"type": "string"}, "query": {"type": "string"}}),
            &[],
        ),
        tool(
            "use_control",
            "Use control on screen",
            D,
            false,
            "Work a control from screen_controls as the user would, by id, or by name (with window when several share it). Without `value` it is pressed. `value`: a number for a slider or number, text for a text field, true or false for a checkbox or section. A list, menu or section opens when pressed, and the reply gives what appeared to press next. `drag` moves the pointer across the control, from and to as fractions of its size, for areas such as curve editors and for bars that start from zero wherever they are pressed (Deform and Color Filter: half the width is the full amount). The reply gives the control's new state, the status line and any windows that opened or closed. A control may change or remove the user's work; edits are undo steps labelled with the caller. The user's own controls (their Claude window, plugin installs, updates, file choosers, questions about unsaved work) are refused.",
            &json!({
                "id": {"type": "string"}, "name": {"type": "string"}, "window": {"type": "string"},
                "value": {"type": ["number", "string", "boolean"]},
                "drag": {"type": "array", "items": {"type": "array", "items": {"type": "number"}}, "minItems": 2, "maxItems": 2}
            }),
            &[],
        ),
        tool(
            "viewport_gesture",
            "Press or drag in viewport",
            D,
            false,
            "Press, drag along points and let go in the viewport with whatever tool is in hand, for tools worked by hand: the transform handles, selection shapes, cut lines, tube and curve points, fur combing, placing pieces, picking a piece. Points are viewport pixels (top-left origin), as in a snapshot. One point is a tap. For sculpting strokes, stroke is more exact. shift, ctrl and alt hold those keys; clicks 2 is a double tap; button secondary is the right button. The reply gives the status line.",
            &json!({
                "points": {"type": "array", "items": {"type": "array", "items": {"type": "number"}}},
                "button": {"type": "string", "enum": ["primary", "secondary"]},
                "shift": {"type": "boolean"}, "ctrl": {"type": "boolean"}, "alt": {"type": "boolean"},
                "clicks": {"type": "integer"}
            }),
            &["points"],
        ),
        tool(
            "transform_piece",
            "Move, rotate or scale piece",
            D,
            false,
            "Move, rotate and/or scale a piece about its centre (the transform gizmo's pivot), as one undo step: scale first, then rotate_deg around X, Y, Z, then translate in world units. Without id/index/name, the active piece.",
            &with_piece(json!({
                "translate": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                "rotate_deg": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                "scale": {"description": "A number, or [x, y, z]", "type": ["number", "array"]}
            })),
            &[],
        ),
        tool(
            "piece_edit",
            "Edit piece",
            W,
            false,
            "Change a piece without removing anything: op rename (with new_name), show, hide, duplicate (a new copy, one undo step), or solo (show only it). Rename and visibility are not undo steps, as in the Pieces list. Without id/index/name, the active piece. Deleting is delete_piece.",
            &with_piece(json!({
                "op": {"type": "string", "enum": ["rename", "show", "hide", "duplicate", "solo"]},
                "new_name": {"type": "string"}
            })),
            &["op"],
        ),
        tool(
            "delete_piece",
            "Delete piece",
            D,
            false,
            "Delete a piece from the scene, as one undo step. Without id/index/name, the active piece.",
            &piece,
            &[],
        ),
        tool(
            "select_pieces",
            "Select whole objects",
            W,
            true,
            "Pick whole objects as the Select tool's pointer does: `pieces` (names or ids) and/or every object in `group` (its name). mode new (default) replaces the selection, add and remove change it. The first one becomes the active piece, and the transform handles, groups, Join and the cloth window work on all of them. make_group also puts the selection in a new group with that name (one undo step). Selecting isn't an undo step.",
            &json!({
                "pieces": {"type": "array", "items": {"type": ["string", "integer"]}},
                "group": {"type": "string"},
                "mode": {"type": "string", "enum": ["new", "add", "remove"]},
                "make_group": {"type": "string"}
            }),
            &[],
        ),
        tool(
            "cloth_pins",
            "Paint cloth pins",
            D,
            false,
            "Paint where an object holds the cloth that touches it, as the pin brush does, as one undo step: strength 1 pins it fully (shown red), less holds it softly, 0 erases the pins there. The object is the piece by id/index/name (by default the active one): the thing the cloth lands on, such as a sphere or a character's skin. Where, in world units: center and radius, or low and high (a band between two heights, such as a belt), or everywhere: true. fade: distance over which the hold runs out past that. cloth: the cloth piece (name or id) that gets pinned to this object. Pinned cloth goes along when the object moves; the rest hangs and collides.",
            &with_piece(json!({
                "cloth": {"type": ["string", "integer"]},
                "center": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                "radius": {"type": "number"},
                "low": {"type": "number"},
                "high": {"type": "number"},
                "everywhere": {"type": "boolean"},
                "fade": {"type": "number"},
                "strength": {"type": "number", "description": "0-1, default 1"}
            })),
            &[],
        ),
        tool(
            "physics_get",
            "Get physics settings",
            R,
            true,
            "Physics & animation (cloth and hair on the timeline) as JSON: scene settings, each piece's role and options, and the bake/play state with bake progress.",
            &json!({}),
            &[],
        ),
        tool(
            "physics_set",
            "Set physics settings or role",
            W,
            true,
            "Change physics settings or one piece's role, as one undo step. settings: any of gravity, gravity_strength, gravity_dir, wind, wind_dir, wind_speed, gust, gust_rate, turbulence, turbulence_scale, air_drag, floor, floor_height, quality 0-2, substeps, fps 24/30/60, start, end, seed. Or role for a piece: cloth, hair, collider (solid: what every object is until told otherwise) or none (cloth passes through it) (without id/index/name, the active piece), with options for cloth {preset 0 silk..4 cape, pin_mask, pin_above, pin_group, thickness, self_collision, friction, stiffness} or hair {stiffness, damping, wind_response, collide}. Several pieces can be cloth; they collide with each other and, with self_collision (on by default), with themselves. cloth_pins sets which object holds a cloth. One of settings or role per call. The reply says when this leaves an existing bake out of date.",
            &with_piece(json!({
                "settings": {"type": "object"},
                "role": {"type": "string", "enum": ["none", "collider", "cloth", "hair"]},
                "options": {"type": "object"}
            })),
            &[],
        ),
        tool(
            "physics_playback",
            "Play physics or stop bake",
            W,
            true,
            "Control what the timeline shows: op play, pause, frame (shows frame number `frame`), or stop_bake (stops a running bake, keeping the frames finished so far). Changes no piece.",
            &json!({
                "op": {"type": "string", "enum": ["play", "pause", "frame", "stop_bake"]},
                "frame": {"type": "integer"}
            }),
            &["op"],
        ),
        tool(
            "physics_bake",
            "Bake or clear physics",
            D,
            false,
            "op bake: simulate the frame range in the background, replacing any earlier baked frames; progress appears in activity and physics_get. op clear_cache: discard the baked frames.",
            &json!({"op": {"type": "string", "enum": ["bake", "clear_cache"]}}),
            &["op"],
        ),
        tool(
            "physics_apply_frame",
            "Keep physics frame as shape",
            D,
            false,
            "Make the frame the timeline shows the simulated pieces' shape, as one undo step.",
            &json!({}),
            &[],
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
            "delete_piece",
            "select_pieces",
            "cloth_pins",
            "physics_get",
            "physics_set",
            "physics_playback",
            "physics_bake",
            "physics_apply_frame",
            "screen_controls",
            "use_control",
            "viewport_gesture",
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
        // Deleting is its own (destructive) tool.
        assert!(parse("piece_edit", &json!({"op": "delete"})).unwrap().unwrap_err().contains("delete_piece"));
        assert_eq!(
            parse("delete_piece", &json!({"name": "Head"})).unwrap(),
            Ok(ControlAction::PieceEdit {
                piece: PieceRef { name: Some("Head".into()), ..PieceRef::default() },
                op: PieceOp::Delete
            })
        );
        assert_eq!(parse("physics_get", &json!({})).unwrap(), Ok(ControlAction::Physics(PhysicsOp::Get)));
        assert!(parse("physics_set", &json!({})).unwrap().is_err());
        assert!(parse("physics_set", &json!({"settings": 3})).unwrap().is_err());
        assert!(parse("physics_set", &json!({"role": "jelly"})).unwrap().is_err());
        assert!(parse("physics_set", &json!({"settings": {}, "role": "cloth"})).unwrap().is_err());
        assert!(matches!(
            parse("physics_set", &json!({"role": "Cloth", "index": 0})).unwrap(),
            Ok(ControlAction::Physics(PhysicsOp::SetRole { ref role, .. })) if role == "cloth"
        ));
        assert!(matches!(
            parse("physics_playback", &json!({"op": "frame", "frame": 12})).unwrap(),
            Ok(ControlAction::Physics(PhysicsOp::Frame(12)))
        ));
        // Each op belongs to exactly one tool.
        assert!(parse("physics_playback", &json!({"op": "bake"})).unwrap().is_err());
        assert!(parse("physics_bake", &json!({"op": "play"})).unwrap().is_err());
        assert!(matches!(
            parse("physics_bake", &json!({"op": "clear_cache"})).unwrap(),
            Ok(ControlAction::Physics(PhysicsOp::ClearCache))
        ));
        assert!(matches!(
            parse("physics_apply_frame", &json!({})).unwrap(),
            Ok(ControlAction::Physics(PhysicsOp::ApplyFrame))
        ));
        // The old mixed tool says where its ops went.
        assert!(parse("physics", &json!({"op": "get"})).unwrap().unwrap_err().contains("physics_get"));
        assert!(parse("not_a_tool", &json!({})).is_none());
    }

    #[test]
    fn screen_tools_validate_their_arguments() {
        assert!(parse("use_control", &json!({})).unwrap().is_err());
        assert!(parse("use_control", &json!({"id": "1f", "value": 1, "drag": [[0, 0], [1, 1]]})).unwrap().is_err());
        assert!(parse("use_control", &json!({"id": "1f", "drag": [[0, 0]]})).unwrap().is_err());
        assert!(matches!(
            parse("use_control", &json!({"name": "Strength", "window": "Fur", "value": 0.5})).unwrap(),
            Ok(ControlAction::UseControl(ControlUse { value: Some(_), drag: None, .. }))
        ));
        assert!(parse("viewport_gesture", &json!({"points": []})).unwrap().is_err());
        assert!(parse("viewport_gesture", &json!({"points": [[1]]})).unwrap().is_err());
        assert!(matches!(
            parse("viewport_gesture", &json!({"points": [[1, 2], [3, 4]], "shift": true})).unwrap(),
            Ok(ControlAction::ViewportGesture { keys: [true, false, false], clicks: 1, .. })
        ));
    }

    #[test]
    fn menu_paths_and_queries_compare_loosely() {
        assert_eq!(normalize_path("View > Shading>X-ray"), "view › shading › x-ray");
        assert_eq!(normalize_path("File › Export…"), "file › export");
        assert!(matches_query("voxel REMESH", "Remesh — rebuild topology with voxel"));
        assert!(!matches_query("decimate", "Remesh"));
    }

    #[test]
    fn selection_and_pins_say_which_objects_and_where() {
        let a = parse("select_pieces", &json!({"pieces": ["Belt", 7], "mode": "add"})).unwrap().unwrap();
        let ControlAction::SelectPieces { pieces, mode, .. } = a else { panic!() };
        assert_eq!((pieces.len(), pieces[1].id, mode.as_str()), (2, Some(7), "add"));
        assert!(parse("select_pieces", &json!({})).unwrap().is_err());
        assert!(parse("select_pieces", &json!({"pieces": ["A"], "mode": "toggle"})).unwrap().is_err());
        let a = parse("cloth_pins", &json!({"name": "Body", "cloth": "Belt", "low": 0.1, "high": 0.2, "fade": 0.05}));
        assert!(matches!(
            a.unwrap().unwrap(),
            ControlAction::ClothPins { area: PinArea::Band { .. }, strength: 1.0, cloth: Some(_), .. }
        ));
        for bad in [json!({}), json!({"center": [0, 0, 0]}), json!({"low": 1, "high": 0}), json!({"low": 1})] {
            assert!(parse("cloth_pins", &bad).unwrap().is_err(), "{bad}");
        }
    }
}
