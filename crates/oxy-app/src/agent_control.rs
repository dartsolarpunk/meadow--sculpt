//! Running the control tools (`oxy_mcp::control`) on the editor: commands and
//! menus through the app's own palette and menu model, the scene summary,
//! the activity feed, gated viewport snapshots, typed transforms, piece edits
//! and physics. Every change goes through the same editor calls as the UI,
//! so it is in the undo history, labelled with the caller ("Agent: ",
//! "Claude: ").

use crate::agent::{Apply, background_started, find_piece, tag};
use crate::agent_screen::Task;
use crate::editor::Editor;
use crate::menu_model::{MenuId, Node};
use crate::tips::Cmd;
use oxy_doc::physics::{ClothRole, HairRole, Physics, Role};
use oxy_mcp::ToolResult;
use oxy_mcp::control::{ControlAction, PhysicsOp, PieceOp, PieceRef, PinArea, matches_query, normalize_path};
use serde_json::{Value, json};

pub(crate) fn apply(ed: &mut Editor, action: ControlAction, ctx: Option<&egui::Context>) -> Apply {
    match action {
        ControlAction::SceneSummary => done(Ok(scene_summary(ed).to_string())),
        ControlAction::Activity { since, limit } => {
            let mut reply = ed.activity.log.since(since, limit);
            reply["hint"] = json!("Pass `cursor` back as `since` to get only what happens next.");
            done(Ok(reply.to_string()))
        }
        ControlAction::ViewSnapshot => {
            if ed.claude.share_view {
                Apply::Screenshot
            } else {
                done(Err(
                    "The user has not switched on 'Let Claude see the model', so the viewport can't be seen. Use scene_summary and activity, or ask the user to turn sharing on in the Claude panel."
                        .into(),
                ))
            }
        }
        ControlAction::ListCommands { query } => done(Ok(list_commands(ed, query.as_deref()).to_string())),
        ControlAction::RunCommand { id } => run_command(ed, &id),
        ControlAction::ListMenus { menu } => done(Ok(list_menus(ed, menu.as_deref()).to_string())),
        ControlAction::RunMenu { path } => run_menu(ed, &path, ctx),
        ControlAction::TransformPiece { piece, translate, rotate_deg, scale } => {
            done(transform(ed, &piece, translate, rotate_deg, scale))
        }
        ControlAction::PieceEdit { piece, op } => piece_edit(ed, &piece, op),
        ControlAction::Physics(op) => physics(ed, op),
        ControlAction::SelectPieces { pieces, group, mode, make_group } => {
            let before = ed.history.revision();
            let result = select_pieces(ed, &pieces, group.as_deref(), &mode, make_group.as_deref());
            tag(ed, before);
            done(result)
        }
        ControlAction::ClothPins { piece, cloth, area, fade, strength } => {
            let before = ed.history.revision();
            let result = cloth_pins(ed, &piece, cloth.as_ref(), area, fade, strength);
            tag(ed, before);
            done(result)
        }
        ControlAction::ScreenControls { window, query } => Apply::Screen(Box::new(Task::list(ed, window, query))),
        ControlAction::UseControl(call) => Apply::Screen(Box::new(Task::control(ed, call))),
        ControlAction::ViewportGesture { points, button, keys, clicks } => {
            Apply::Screen(Box::new(Task::gesture(ed, points, button, keys, clicks)))
        }
    }
}

/// The names of the menu items [`refused`] keeps from an agent, as
/// [`normalize_path`] writes them: the same items can be pressed in a menu.
pub(crate) fn refused_items(ed: &Editor) -> std::collections::HashSet<String> {
    fn gather(nodes: &[Node], out: &mut std::collections::HashSet<String>) {
        for node in nodes {
            match node {
                Node::Item(item) if refused(&item.id).is_some() => {
                    out.insert(normalize_path(&item.label));
                }
                Node::Sub { items, .. } => gather(items, out),
                _ => {}
            }
        }
    }
    let mut out = std::collections::HashSet::new();
    for menu in crate::menu_model::menus(ed) {
        gather(&menu.items, &mut out);
    }
    out
}

fn done(r: Result<String, String>) -> Apply {
    Apply::Done(match r {
        Ok(text) => ToolResult::ok(text),
        Err(e) => ToolResult::error(e),
    })
}

fn select(ed: &mut Editor, piece: &PieceRef) -> Result<usize, String> {
    let i = find_piece(ed, piece.id, piece.index, piece.name.as_deref())?;
    ed.scene.set_active(i);
    Ok(i)
}

// ---------------------------------------------------------------------------
// Scene summary

pub(crate) fn scene_summary(ed: &Editor) -> Value {
    let physics = ed.scene.physics.clone();
    let active = ed.scene.try_active().map(|p| p.id);
    let pieces: Vec<Value> = ed
        .scene
        .pieces
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let b = p.mesh.bounds();
            let mut v = json!({
                "index": i, "id": p.id, "name": p.name, "visible": p.visible, "active": Some(p.id) == active,
                "triangles": p.mesh.triangle_count(), "vertices": p.mesh.vertex_count(),
                "bounds": [b.min.to_array(), b.max.to_array()],
            });
            if let Some(m) = &p.multires {
                v["subdivision"] = json!({"levels": m.level_count(), "active": m.active()});
            }
            if p.fur.is_some() {
                v["fur"] = json!(true);
            }
            if let Some(parent) = p.parent {
                v["parent"] = json!(parent);
            }
            if p.link.is_some() {
                v["linked_copy"] = json!(true);
            }
            if let Some(ph) = &physics {
                v["physics_role"] = json!(ph.role_of(p.id).label());
            }
            v
        })
        .collect();
    let tabs: Vec<Value> = ed
        .documents
        .iter()
        .enumerate()
        .map(|(i, d)| {
            json!({
                "index": i, "active": i == ed.active_document,
                "file": d.path.as_ref().map(|p| p.display().to_string()),
                "unsaved_changes": d.is_dirty(), "pieces": d.scene.pieces.len(),
            })
        })
        .collect();
    let undo: Vec<&str> = ed.history.undo_labels().collect();
    let recent: Vec<&str> = undo.iter().rev().take(8).copied().collect();
    let job = ed
        .documents
        .iter()
        .find_map(|d| d.job.as_ref())
        .map(|j| json!({"label": j.label, "seconds": (j.started.elapsed().as_secs_f32() * 10.0).round() / 10.0}));
    let mut summary = json!({
        "app": format!("Meadow Sculpt {}", env!("CARGO_PKG_VERSION")),
        "tabs": tabs,
        "pieces": pieces,
        "active_piece": active,
        "brush": {
            "name": ed.brush_kind.label(),
            "size_pt": ed.brush_radius_pt,
            "strength": ed.strength(ed.brush_kind),
            "falloff": format!("{:?}", ed.falloff),
        },
        "symmetry": oxy_mcp::symmetry_label(&ed.symmetry()),
        "undo": {"steps": undo.len(), "recent": recent},
        "status": ed.status,
        "running_operation": job,
        "view": {
            "viewport_px": [ed.canvas[2].round(), ed.canvas[3].round()],
            "orthographic": ed.camera.orthographic,
            "yaw_deg": ed.camera.yaw.to_degrees(), "pitch_deg": ed.camera.pitch.to_degrees(),
        },
        "sharing_view_with_claude": ed.claude.share_view,
        "activity_cursor": ed.activity.log.cursor(),
    });
    if physics.is_some() || ed.timeline.cache.is_some() {
        summary["physics"] = physics_json(ed);
    }
    summary
}

// ---------------------------------------------------------------------------
// Commands and menus

/// Menu items an agent may not choose: they open web pages or the file
/// manager, copy to the clipboard, or run outside programs.
fn refused(id: &MenuId) -> Option<&'static str> {
    match id {
        MenuId::ReportBug | MenuId::Feedback | MenuId::TestingGuide | MenuId::Changelog | MenuId::Privacy => {
            Some("opens a web page; ask the user to open it")
        }
        MenuId::OpenLogFolder | MenuId::OpenPluginsFolder => Some("opens the file manager; ask the user"),
        MenuId::CopySystemInfo => Some("writes to the clipboard; ask the user"),
        MenuId::PythonPlugin(_) | MenuId::InstallAddon => Some("runs or installs outside code; ask the user"),
        _ => None,
    }
}

fn list_commands(ed: &Editor, query: Option<&str>) -> Value {
    let paths = crate::menu_model::command_paths(ed);
    let list: Vec<Value> = crate::palette::entries(ed, crate::palette::PaletteMode::Everything)
        .into_iter()
        .filter_map(|e| {
            let cmd = e.cmd?;
            let menu = paths.get(&cmd).cloned();
            let hay = format!("{} {} {} {}", cmd.stable_id(), e.label, e.keywords, cmd.what());
            if query.is_some_and(|q| !matches_query(q, &hay)) {
                return None;
            }
            let mut v = json!({"id": cmd.stable_id(), "name": e.label, "what": cmd.what()});
            if let Some(m) = menu {
                v["menu"] = json!(m);
            }
            if !e.detail.is_empty() {
                v["shortcut"] = json!(e.detail);
            }
            Some(v)
        })
        .collect();
    json!({"count": list.len(), "commands": list})
}

fn find_cmd(id: &str) -> Option<Cmd> {
    Cmd::from_stable_id(id).or_else(|| {
        let want = normalize_path(id);
        Cmd::ALL.iter().copied().find(|c| normalize_path(c.label()) == want || c.stable_id().eq_ignore_ascii_case(id))
    })
}

fn run_command(ed: &mut Editor, id: &str) -> Apply {
    let Some(cmd) = find_cmd(id) else {
        return done(Err(format!("no command `{id}`; list_commands shows the ids")));
    };
    let before = ed.history.revision();
    let had_job = ed.documents.iter().any(|d| d.job.is_some());
    ed.finish_released_stroke();
    let run = crate::palette::run_cmd(ed, cmd);
    // Some commands only ask for the next frame to open a chooser.
    if std::mem::take(&mut ed.request_run_script) | std::mem::take(&mut ed.request_install_addon) {
        return done(Err(format!("{} runs or installs outside code; ask the user to do it", cmd.label())));
    }
    match run {
        None => done(Err(format!("{} isn't available right now", cmd.label()))),
        Some(Some(_)) => done(Err(format!(
            "{} needs the user to choose a file; use open, import, save or export with a path, or ask the user",
            cmd.label()
        ))),
        Some(None) => {
            tag(ed, before);
            if !had_job && let Some(apply) = background_started(ed) {
                return apply;
            }
            done(Ok(format!("{}: {}", cmd.label(), if ed.status.is_empty() { "done" } else { &ed.status })))
        }
    }
}

fn menu_json(nodes: &[Node], parent: &str, out: &mut Vec<Value>) {
    for node in nodes {
        match node {
            Node::Item(item) => {
                let path = format!("{parent} › {}", item.label);
                let mut v = json!({"path": path, "enabled": item.enabled && refused(&item.id).is_none()});
                if let Some(checked) = item.checked {
                    v["checked"] = json!(checked);
                }
                out.push(v);
            }
            Node::Sub { label, enabled, items } => {
                let path = format!("{parent} › {label}");
                if *enabled {
                    menu_json(items, &path, out);
                } else {
                    out.push(json!({"path": path, "enabled": false, "submenu": true}));
                }
            }
            Node::Separator => {}
        }
    }
}

fn list_menus(ed: &Editor, menu: Option<&str>) -> Value {
    let mut out = Vec::new();
    for m in crate::menu_model::menus(ed) {
        if menu.is_some_and(|want| !m.title.eq_ignore_ascii_case(want.trim())) {
            continue;
        }
        menu_json(&m.items, m.title, &mut out);
    }
    json!({"count": out.len(), "items": out})
}

fn find_item(nodes: &[Node], parent: &str, want: &str) -> Option<(MenuId, bool)> {
    for node in nodes {
        match node {
            Node::Item(item) if normalize_path(&format!("{parent} › {}", item.label)) == want => {
                return Some((item.id, item.enabled));
            }
            Node::Sub { label, items, enabled } => {
                let path = format!("{parent} › {label}");
                if let Some((id, on)) = find_item(items, &path, want) {
                    return Some((id, on && *enabled));
                }
            }
            _ => {}
        }
    }
    None
}

fn run_menu(ed: &mut Editor, path: &str, ctx: Option<&egui::Context>) -> Apply {
    let want = normalize_path(path);
    let found = crate::menu_model::menus(ed).iter().find_map(|m| find_item(&m.items, m.title, &want));
    let Some((id, enabled)) = found else {
        return done(Err(format!("no menu item `{path}`; list_menus shows the paths")));
    };
    if let Some(why) = refused(&id) {
        return done(Err(format!("`{path}` {why}")));
    }
    if !enabled {
        return done(Err(format!("`{path}` is disabled right now")));
    }
    let fallback;
    let ctx = match ctx {
        Some(c) => c,
        None => {
            fallback = egui::Context::default();
            &fallback
        }
    };
    let before = ed.history.revision();
    let had_job = ed.documents.iter().any(|d| d.job.is_some());
    if crate::menu_model::activate(ed, ctx, id).is_some() {
        return done(Err(format!(
            "`{path}` needs the user to choose a file; use open, import, save or export with a path, or ask the user"
        )));
    }
    tag(ed, before);
    if !had_job && let Some(apply) = background_started(ed) {
        return apply;
    }
    done(Ok(format!("{path}: {}", if ed.status.is_empty() { "done" } else { &ed.status })))
}

// ---------------------------------------------------------------------------
// Transforms and piece edits

fn transform(ed: &mut Editor, piece: &PieceRef, t: [f32; 3], r: [f32; 3], s: [f32; 3]) -> Result<String, String> {
    let i = select(ed, piece)?;
    let name = ed.scene.pieces[i].name.clone();
    let verb = match (t != [0.0; 3], r != [0.0; 3], s != [1.0; 3]) {
        (true, false, false) => "Move",
        (false, true, false) => "Rotate",
        (false, false, true) => "Scale",
        _ => "Transform",
    };
    let label = format!("{}{verb} {name}", ed.agent_label);
    let transform = crate::pose::numeric_transform(
        glam::Mat3::IDENTITY,
        glam::Vec3::from(t),
        glam::Vec3::from(r),
        glam::Vec3::from(s),
    );
    if ed.apply_gizmo_transform(&label, transform) {
        let b = ed.scene.pieces[i].mesh.bounds();
        Ok(format!("{label}: bounds now {:?} .. {:?}", b.min.to_array(), b.max.to_array()))
    } else {
        Err(ed.status.clone())
    }
}

fn piece_edit(ed: &mut Editor, piece: &PieceRef, op: PieceOp) -> Apply {
    let i = match select(ed, piece) {
        Ok(i) => i,
        Err(e) => return done(Err(e)),
    };
    let before = ed.history.revision();
    let name = ed.scene.pieces[i].name.clone();
    let result = match op {
        // Names and visibility are view state in the Pieces list too (not
        // undo steps there either); the reply says so.
        PieceOp::Rename(to) => {
            ed.scene.pieces[i].name.clone_from(&to);
            Ok(format!("Renamed {name} to {to} (like the Pieces list, not an undo step)"))
        }
        PieceOp::Show | PieceOp::Hide => {
            let show = op == PieceOp::Show;
            ed.scene.end_solo();
            ed.scene.pieces[i].visible = show;
            Ok(format!("{} {name}", if show { "Showing" } else { "Hid" }))
        }
        PieceOp::Solo => {
            ed.isolate_piece(i);
            Ok(ed.status.clone())
        }
        PieceOp::Delete => {
            let count = ed.scene.pieces.len();
            ed.delete_active();
            if ed.scene.pieces.len() < count { Ok(format!("Deleted {name}")) } else { Err(ed.status.clone()) }
        }
        PieceOp::Duplicate => {
            let count = ed.scene.pieces.len();
            ed.duplicate_active(None);
            if ed.scene.pieces.len() > count { Ok(ed.status.clone()) } else { Err(ed.status.clone()) }
        }
    };
    tag(ed, before);
    done(result)
}

// ---------------------------------------------------------------------------
// Whole objects and cloth pins

fn select_pieces(
    ed: &mut Editor,
    pieces: &[PieceRef],
    group: Option<&str>,
    mode: &str,
    make_group: Option<&str>,
) -> Result<String, String> {
    use crate::select_tool::SelectCombine;
    let mut ids = Vec::new();
    for p in pieces {
        let i = find_piece(ed, p.id, p.index, p.name.as_deref())?;
        ids.push(ed.scene.pieces[i].id);
    }
    if let Some(name) = group {
        let found: Vec<u64> =
            ed.scene.groups.list.iter().filter(|g| g.name.eq_ignore_ascii_case(name)).map(|g| g.id).collect();
        match found.as_slice() {
            [g] => ids.extend(ed.scene.pieces_in_group(*g)),
            [] => return Err(format!("no group named {name}")),
            _ => return Err(format!("more than one group named {name}")),
        }
    }
    if let Some(&id) = ids.iter().find(|id| ed.scene.get(**id).is_some_and(|p| !p.visible)) {
        let name = ed.scene.get(id).map(|p| p.name.clone()).unwrap_or_default();
        return Err(format!("{name} is hidden: show it first (piece_edit)"));
    }
    ed.pointer_up();
    ed.pick_objects(
        &ids,
        match mode {
            "add" => SelectCombine::Add,
            "remove" => SelectCombine::Remove,
            _ => SelectCombine::New,
        },
    );
    if let Some(name) = make_group
        && let Some(g) = ed.add_group()
    {
        ed.rename_group(g, name);
    }
    let picked: Vec<Value> = ed
        .selected_piece_ids()
        .iter()
        .filter_map(|id| ed.scene.get(*id).map(|p| json!({"id": p.id, "name": p.name})))
        .collect();
    Ok(json!({"selected": picked, "status": ed.status}).to_string())
}

fn cloth_pins(
    ed: &mut Editor,
    piece: &PieceRef,
    cloth: Option<&PieceRef>,
    area: PinArea,
    fade: f32,
    strength: f32,
) -> Result<String, String> {
    let i = find_piece(ed, piece.id, piece.index, piece.name.as_deref())?;
    let (id, name) = (ed.scene.pieces[i].id, ed.scene.pieces[i].name.clone());
    if !ed.pin_target_ok(id) {
        return Err(format!("{name} can't hold pins: it has to be a visible object that isn't cloth itself"));
    }
    let cloth = match cloth {
        Some(c) => {
            let c = find_piece(ed, c.id, c.index, c.name.as_deref())?;
            let (cid, cname) = (ed.scene.pieces[c].id, ed.scene.pieces[c].name.clone());
            if !matches!(ed.physics().role_of(cid), Role::Cloth(_)) {
                return Err(format!("{cname} isn't cloth: give it that role first (physics_set)"));
            }
            Some((cid, cname))
        }
        None => None,
    };
    if strength > 0.0 {
        ed.pin_refine(id);
    }
    let mut weights = ed.pin_weights_of(id);
    let positions = &ed.scene.get(id).ok_or("the object is gone")?.mesh.positions;
    let mut touched = 0usize;
    for (w, p) in weights.iter_mut().zip(positions) {
        // How far outside the area it is.
        let out = match area {
            PinArea::Ball { center, radius } => (p.distance(glam::Vec3::from(center)) - radius).max(0.0),
            PinArea::Band { low, high } => (low - p.y).max(p.y - high).max(0.0),
            PinArea::Everywhere => 0.0,
        };
        let k = if out <= 0.0 {
            1.0
        } else if out < fade {
            1.0 - out / fade
        } else {
            continue;
        };
        *w = if strength > 0.0 { w.max(strength * k) } else { *w * (1.0 - k) };
        touched += 1;
    }
    if touched == 0 {
        let b = ed.scene.get(id).map(|p| p.mesh.bounds()).ok_or("the object is gone")?;
        return Err(format!("no part of {name} is there; it spans {:?} to {:?}", b.min.to_array(), b.max.to_array()));
    }
    ed.pin_set(id, if strength > 0.0 { "Paint pins" } else { "Erase pins" }, &weights);
    if let Some((cid, _)) = &cloth {
        ed.pin_link(*cid, Some(id));
    }
    let share = |least: f32| weights.iter().filter(|w| **w >= least).count() as f32 / weights.len().max(1) as f32;
    Ok(json!({
        "object": name,
        "pins_cloth": cloth.map(|(_, name)| name),
        "fully_pinned_share": share(0.95),
        "pinned_share": share(0.02),
        "note": stale_note(ed).trim(),
    })
    .to_string())
}

// ---------------------------------------------------------------------------
// Physics

fn v3(v: glam::Vec3) -> Value {
    json!(v.to_array())
}

fn physics_json(ed: &Editor) -> Value {
    let p = ed.physics();
    let roles: Vec<Value> = ed
        .scene
        .pieces
        .iter()
        .map(|piece| {
            let role = p.role_of(piece.id);
            let mut v = json!({"piece": piece.id, "name": piece.name, "role": role.label()});
            if let Some(body) = p.pin_target(piece.id).and_then(|b| ed.scene.get(b)) {
                v["pinned_to"] = json!(body.name);
            }
            if p.paint_of(piece.id).is_some() {
                let w = ed.pin_weights_of(piece.id);
                v["painted_pins_share"] =
                    json!(w.iter().filter(|w| **w > 0.0).count() as f32 / w.len().max(1) as f32);
            }
            match role {
                Role::Cloth(c) => {
                    v["cloth"] = json!({
                        "preset": c.preset, "pin_mask": c.pin_mask, "pin_above": c.pin_above, "pin_group": c.pin_group,
                        "thickness": c.thickness, "self_collision": c.self_collision,
                        "friction": c.friction, "stiffness": c.stiffness,
                    });
                }
                Role::Hair(h) => {
                    v["hair"] = json!({"stiffness": h.stiffness, "damping": h.damping, "wind_response": h.wind_response, "collide": h.collide});
                }
                _ => {}
            }
            v
        })
        .collect();
    let cache = ed.timeline.cache.as_ref().map(|c| json!({"start": c.start, "end": c.end, "fps": c.fps}));
    json!({
        "settings": {
            "gravity": p.gravity, "gravity_strength": p.gravity_strength, "gravity_dir": v3(p.gravity_dir),
            "wind": p.wind, "wind_dir": v3(p.wind_dir), "wind_speed": p.wind_speed, "gust": p.gust,
            "gust_rate": p.gust_rate, "turbulence": p.turbulence, "turbulence_scale": p.turbulence_scale,
            "seed": p.seed, "air_drag": p.air_drag, "floor": p.floor, "floor_height": p.floor_height,
            "quality": p.quality, "substeps": p.substeps, "fps": p.fps, "start": p.start, "end": p.end,
        },
        "roles": roles,
        "baked": cache,
        "stale": ed.physics_stale_reason(),
        "baking": ed.physics_baking().map(|g| json!({"frame": g.frame, "total": g.total})),
        "frame": ed.timeline.frame,
        "playing": ed.timeline.playing,
    })
}

fn set_f32(obj: &Value, key: &str, slot: &mut f32) -> Result<(), String> {
    if let Some(v) = obj.get(key) {
        let n = v.as_f64().ok_or_else(|| format!("`{key}` must be a number"))? as f32;
        if !n.is_finite() {
            return Err(format!("`{key}` must be finite"));
        }
        *slot = n;
    }
    Ok(())
}

fn set_bool(obj: &Value, key: &str, slot: &mut bool) -> Result<(), String> {
    if let Some(v) = obj.get(key) {
        *slot = v.as_bool().ok_or_else(|| format!("`{key}` must be true or false"))?;
    }
    Ok(())
}

fn set_vec3(obj: &Value, key: &str, slot: &mut glam::Vec3) -> Result<(), String> {
    if let Some(v) = obj.get(key) {
        let a = v.as_array().filter(|a| a.len() == 3).ok_or_else(|| format!("`{key}` must be [x, y, z]"))?;
        let n: Option<Vec<f32>> = a.iter().map(|x| x.as_f64().map(|f| f as f32)).collect();
        let n = n.ok_or_else(|| format!("`{key}` must be numbers"))?;
        *slot = glam::Vec3::new(n[0], n[1], n[2]);
    }
    Ok(())
}

fn set_int<T: TryFrom<u64>>(obj: &Value, key: &str, slot: &mut T) -> Result<(), String> {
    if let Some(v) = obj.get(key) {
        let n = v.as_u64().ok_or_else(|| format!("`{key}` must be a whole number"))?;
        *slot = T::try_from(n).map_err(|_| format!("`{key}` is out of range"))?;
    }
    Ok(())
}

const SETTINGS_KEYS: &[&str] = &[
    "gravity",
    "gravity_strength",
    "gravity_dir",
    "wind",
    "wind_dir",
    "wind_speed",
    "gust",
    "gust_rate",
    "turbulence",
    "turbulence_scale",
    "seed",
    "air_drag",
    "floor",
    "floor_height",
    "quality",
    "substeps",
    "fps",
    "start",
    "end",
];

fn merge_settings(p: &mut Physics<u64>, s: &Value) -> Result<(), String> {
    if let Some(unknown) = s.as_object().and_then(|o| o.keys().find(|k| !SETTINGS_KEYS.contains(&k.as_str()))) {
        return Err(format!("unknown physics setting `{unknown}`"));
    }
    set_bool(s, "gravity", &mut p.gravity)?;
    set_f32(s, "gravity_strength", &mut p.gravity_strength)?;
    set_vec3(s, "gravity_dir", &mut p.gravity_dir)?;
    set_bool(s, "wind", &mut p.wind)?;
    set_vec3(s, "wind_dir", &mut p.wind_dir)?;
    set_f32(s, "wind_speed", &mut p.wind_speed)?;
    set_f32(s, "gust", &mut p.gust)?;
    set_f32(s, "gust_rate", &mut p.gust_rate)?;
    set_f32(s, "turbulence", &mut p.turbulence)?;
    set_f32(s, "turbulence_scale", &mut p.turbulence_scale)?;
    set_int(s, "seed", &mut p.seed)?;
    set_f32(s, "air_drag", &mut p.air_drag)?;
    set_bool(s, "floor", &mut p.floor)?;
    set_f32(s, "floor_height", &mut p.floor_height)?;
    set_int(s, "quality", &mut p.quality)?;
    set_int(s, "substeps", &mut p.substeps)?;
    set_int(s, "fps", &mut p.fps)?;
    set_int(s, "start", &mut p.start)?;
    set_int(s, "end", &mut p.end)?;
    Ok(())
}

fn role_from(name: &str, o: &Value, current: Role) -> Result<Role, String> {
    Ok(match name {
        "none" => Role::None,
        "collider" => Role::Collider,
        "cloth" => {
            let mut c = if let Role::Cloth(c) = current { c } else { ClothRole::default() };
            set_int(o, "preset", &mut c.preset)?;
            set_bool(o, "pin_mask", &mut c.pin_mask)?;
            set_f32(o, "thickness", &mut c.thickness)?;
            set_bool(o, "self_collision", &mut c.self_collision)?;
            for (key, slot) in
                [("pin_above", &mut c.pin_above), ("friction", &mut c.friction), ("stiffness", &mut c.stiffness)]
            {
                if let Some(v) = o.get(key) {
                    *slot = if v.is_null() {
                        None
                    } else {
                        Some(v.as_f64().ok_or_else(|| format!("`{key}` must be a number"))? as f32)
                    };
                }
            }
            if let Some(v) = o.get("pin_group") {
                c.pin_group = if v.is_null() {
                    None
                } else {
                    Some(v.as_u64().and_then(|g| u32::try_from(g).ok()).ok_or("`pin_group` must be a group number")?)
                };
            }
            if usize::from(c.preset) >= meadow_sim::Preset::ALL.len() {
                return Err(format!("`preset` must be 0–{}", meadow_sim::Preset::ALL.len() - 1));
            }
            Role::Cloth(c)
        }
        "hair" => {
            let mut h = if let Role::Hair(h) = current { h } else { HairRole::default() };
            set_f32(o, "stiffness", &mut h.stiffness)?;
            set_f32(o, "damping", &mut h.damping)?;
            set_f32(o, "wind_response", &mut h.wind_response)?;
            set_bool(o, "collide", &mut h.collide)?;
            Role::Hair(h)
        }
        other => return Err(format!("unknown role `{other}`")),
    })
}

fn physics(ed: &mut Editor, op: PhysicsOp) -> Apply {
    let before = ed.history.revision();
    let result = match op {
        PhysicsOp::Get => return done(Ok(physics_json(ed).to_string())),
        PhysicsOp::Set(settings) => {
            let mut next = ed.physics();
            if let Err(e) = merge_settings(&mut next, &settings) {
                return done(Err(e));
            }
            ed.physics_set(next, false);
            Ok(format!("Physics settings changed{}", stale_note(ed)))
        }
        PhysicsOp::SetRole { piece, role, options } => {
            let i = match find_piece(ed, piece.id, piece.index, piece.name.as_deref()) {
                Ok(i) => i,
                Err(e) => return done(Err(e)),
            };
            let id = ed.scene.pieces[i].id;
            let current = ed.physics().role_of(id);
            match role_from(&role, &options, current) {
                Ok(r) => {
                    ed.status.clear();
                    ed.physics_set_role(id, r);
                    if ed.physics().role_of(id) == r {
                        Ok(format!("{} is now {}{}", ed.scene.pieces[i].name, r.label(), stale_note(ed)))
                    } else {
                        Err(ed.status.clone())
                    }
                }
                Err(e) => Err(e),
            }
        }
        PhysicsOp::Bake => {
            if ed.documents.iter().any(|d| d.job.is_some()) {
                return done(Err("another operation is still running".into()));
            }
            ed.physics_bake();
            if ed.job.is_some() {
                let prefix = ed.agent_label.clone();
                if let Some(job) = ed.job.as_mut()
                    && !job.label.starts_with(&prefix)
                {
                    job.label.insert_str(0, &prefix);
                }
                Ok("Bake started in the background; activity and physics_get show its progress.".into())
            } else {
                Err(ed.status.clone())
            }
        }
        PhysicsOp::StopBake => {
            if ed.physics_baking().is_none() {
                Err("no bake is running".into())
            } else {
                ed.physics_stop_bake();
                Ok("Stopping the bake; the frames finished so far are kept.".into())
            }
        }
        PhysicsOp::Play => {
            ed.anim_play();
            Ok(format!("Playing from frame {}", ed.timeline.frame))
        }
        PhysicsOp::Pause => {
            ed.anim_pause();
            Ok(format!("Paused at frame {}", ed.timeline.frame))
        }
        PhysicsOp::Frame(n) => {
            ed.anim_set_frame(n);
            Ok(format!("Showing frame {}", ed.timeline.frame))
        }
        PhysicsOp::ApplyFrame => {
            ed.physics_apply_frame();
            if ed.history.revision() != before { Ok(ed.status.clone()) } else { Err(ed.status.clone()) }
        }
        PhysicsOp::ClearCache => {
            ed.physics_clear_cache();
            Ok(ed.status.clone())
        }
    };
    tag(ed, before);
    done(result)
}

fn stale_note(ed: &Editor) -> &'static str {
    if ed.physics_stale_reason().is_some() { " (the bake is out of date: bake again to see it)" } else { "" }
}

/// Control tools that may run while a background operation is going (to
/// watch it or stop it). Everything else that changes the scene waits.
pub(crate) fn runs_during_jobs(name: &str, args: &Value) -> bool {
    oxy_mcp::control::is_read_only(name) || (name == "physics_playback" && args["op"].as_str() == Some("stop_bake"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_mcp::Action;

    fn run(ed: &mut Editor, name: &str, args: Value) -> ToolResult {
        ed.agent_label = "Claude: ".into();
        let action = match oxy_mcp::parse_action(name, &args) {
            Ok(Action::Control(c)) => c,
            other => panic!("{name}: {other:?}"),
        };
        match apply(ed, action, None) {
            Apply::Done(r) => r,
            Apply::Screenshot => ToolResult::ok("<screenshot>"),
            Apply::PendingJob => ToolResult::ok("<job>"),
            Apply::Background(f) => f(),
            Apply::Screen(_) => ToolResult::ok("<screen>"),
        }
    }

    #[test]
    fn commands_are_listed_from_the_palette_and_run_with_labelled_undo() {
        let mut ed = Editor::default();
        let list: Value = serde_json::from_str(&run(&mut ed, "list_commands", json!({"query": "torus"})).text).unwrap();
        assert!(list["commands"].as_array().unwrap().iter().any(|c| c["id"] == "AddTorus"), "{list}");
        let all: Value = serde_json::from_str(&run(&mut ed, "list_commands", json!({})).text).unwrap();
        assert!(all["count"].as_u64().unwrap() > 100);
        let before = ed.scene.pieces.len();
        let r = run(&mut ed, "run_command", json!({"id": "AddCube"}));
        assert!(!r.is_error, "{}", r.text);
        // Add-piece commands may open their options window first; either way nothing is lost.
        assert!(ed.scene.pieces.len() >= before);
        let r = run(&mut ed, "run_command", json!({"id": "Duplicate"}));
        assert!(!r.is_error, "{}", r.text);
        assert!(
            ed.history.undo_labels().last().unwrap().starts_with("Claude: "),
            "{:?}",
            ed.history.undo_labels().last()
        );
        assert!(run(&mut ed, "run_command", json!({"id": "NoSuchThing"})).is_error);
        let open = run(&mut ed, "run_command", json!({"id": "Open"}));
        assert!(open.is_error && open.text.contains("choose a file"), "{}", open.text);
    }

    #[test]
    fn menus_are_listed_by_path_and_chosen_like_a_click() {
        let mut ed = Editor::default();
        let menus: Value = serde_json::from_str(&run(&mut ed, "list_menus", json!({"menu": "view"})).text).unwrap();
        let items = menus["items"].as_array().unwrap();
        assert!(!items.is_empty() && items.iter().all(|i| i["path"].as_str().unwrap().starts_with("View ›")));
        let xray =
            items.iter().find(|i| i["path"].as_str().unwrap().to_lowercase().contains("x-ray")).expect("x-ray item");
        let before = xray["checked"].as_bool();
        let path = xray["path"].as_str().unwrap().replace('›', ">");
        let r = run(&mut ed, "run_menu", json!({"path": path}));
        assert!(!r.is_error, "{}", r.text);
        let after: Value = serde_json::from_str(&run(&mut ed, "list_menus", json!({"menu": "View"})).text).unwrap();
        let now =
            after["items"].as_array().unwrap().iter().find(|i| i["path"] == xray["path"]).unwrap()["checked"].as_bool();
        assert_ne!(before, now);
        assert!(run(&mut ed, "run_menu", json!({"path": "File > Nope"})).is_error);
        let help = run(&mut ed, "list_menus", json!({})).text;
        if help.contains("Report") {
            let bug: Value = serde_json::from_str(&help).unwrap();
            let report = bug["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["path"].as_str().unwrap().contains("Report"))
                .unwrap();
            assert!(run(&mut ed, "run_menu", json!({"path": report["path"]})).is_error);
        }
    }

    #[test]
    fn snapshots_need_the_share_switch() {
        let mut ed = Editor::default();
        let r = run(&mut ed, "view_snapshot", json!({}));
        assert!(r.is_error && r.text.contains("see the model"));
        ed.claude.share_view = true;
        assert_eq!(run(&mut ed, "view_snapshot", json!({})).text, "<screenshot>");
    }

    #[test]
    fn the_scene_summary_and_activity_describe_the_scene() {
        let mut ed = Editor::default();
        crate::activity::observe(&mut ed);
        ed.add_primitive("cube");
        crate::activity::observe(&mut ed);
        let s: Value = serde_json::from_str(&run(&mut ed, "scene_summary", json!({})).text).unwrap();
        assert_eq!(s["pieces"].as_array().unwrap().len(), ed.scene.pieces.len());
        assert!(s["brush"]["name"].is_string() && s["tabs"][0]["active"] == true);
        assert_eq!(s["sharing_view_with_claude"], false);
        let a: Value = serde_json::from_str(&run(&mut ed, "activity", json!({"since": 0})).text).unwrap();
        assert!(a["entries"].as_array().unwrap().iter().any(|e| e["kind"] == "edit"), "{a}");
        let cursor = a["cursor"].as_u64().unwrap();
        let none: Value = serde_json::from_str(&run(&mut ed, "activity", json!({"since": cursor})).text).unwrap();
        assert!(none["entries"].as_array().unwrap().is_empty());
    }

    #[test]
    fn transforms_and_piece_edits_are_undoable_and_labelled() {
        let mut ed = Editor::default();
        let before = ed.scene.active().mesh.bounds();
        let r = run(&mut ed, "transform_piece", json!({"translate": [1.0, 0.0, 0.0]}));
        assert!(!r.is_error, "{}", r.text);
        let after = ed.scene.active().mesh.bounds();
        assert!((after.min.x - before.min.x - 1.0).abs() < 1e-3);
        assert!(ed.history.undo_labels().last().unwrap().starts_with("Claude: Move"));
        ed.undo();
        assert!((ed.scene.active().mesh.bounds().min.x - before.min.x).abs() < 1e-3);
        let count = ed.scene.pieces.len();
        assert!(!run(&mut ed, "piece_edit", json!({"op": "duplicate"})).is_error);
        assert_eq!(ed.scene.pieces.len(), count + 1);
        assert!(ed.history.undo_labels().last().unwrap().starts_with("Claude: "));
        assert!(!run(&mut ed, "piece_edit", json!({"op": "rename", "new_name": "Head", "index": 0})).is_error);
        assert_eq!(ed.scene.pieces[0].name, "Head");
        assert!(!run(&mut ed, "piece_edit", json!({"op": "hide", "name": "Head"})).is_error);
        assert!(!ed.scene.pieces[0].visible);
        assert!(run(&mut ed, "piece_edit", json!({"op": "show", "name": "Nobody"})).is_error);
        let count = ed.scene.pieces.len();
        let r = run(&mut ed, "delete_piece", json!({"name": "Head"}));
        assert!(!r.is_error, "{}", r.text);
        assert_eq!(ed.scene.pieces.len(), count - 1);
        assert!(ed.history.undo_labels().last().unwrap().starts_with("Claude: "));
        ed.undo();
        assert_eq!(ed.scene.pieces.len(), count);
    }

    #[test]
    fn physics_settings_and_roles_change_through_undo() {
        let mut ed = Editor::default();
        let r = run(&mut ed, "physics_set", json!({"settings": {"wind_speed": 9.5, "floor": true}}));
        assert!(!r.is_error, "{}", r.text);
        assert_eq!(ed.physics().wind_speed, 9.5);
        assert!(ed.physics().floor);
        assert!(ed.history.undo_labels().last().unwrap().starts_with("Claude: "));
        assert!(run(&mut ed, "physics_set", json!({"settings": {"warp": 1}})).is_error);
        let r = run(&mut ed, "physics_set", json!({"role": "cloth", "options": {"preset": 0, "friction": 0.3}}));
        assert!(!r.is_error, "{}", r.text);
        let id = ed.scene.active().id;
        assert!(matches!(ed.physics().role_of(id), Role::Cloth(c) if c.preset == 0 && c.friction == Some(0.3)));
        let got: Value = serde_json::from_str(&run(&mut ed, "physics_get", json!({})).text).unwrap();
        assert_eq!(got["settings"]["wind_speed"], 9.5);
        assert_eq!(got["roles"][0]["role"], "Cloth");
        ed.undo();
        assert!(!matches!(ed.physics().role_of(id), Role::Cloth(_)));
        assert!(runs_during_jobs("physics_get", &json!({})));
        assert!(runs_during_jobs("physics_playback", &json!({"op": "stop_bake"})));
        assert!(!runs_during_jobs("physics_playback", &json!({"op": "play"})));
        assert!(!runs_during_jobs("physics_bake", &json!({"op": "bake"})));
        let r = run(&mut ed, "physics_playback", json!({"op": "frame", "frame": 3}));
        assert!(!r.is_error, "{}", r.text);
        assert!(run(&mut ed, "physics_playback", json!({"op": "stop_bake"})).is_error, "no bake is running");
    }

    #[test]
    fn objects_are_selected_grouped_and_painted_with_pins() {
        let mut ed = Editor::default();
        assert!(!run(&mut ed, "piece_edit", json!({"op": "rename", "new_name": "Ball"})).is_error);
        assert!(!run(&mut ed, "piece_edit", json!({"op": "duplicate"})).is_error);
        assert!(!run(&mut ed, "piece_edit", json!({"op": "rename", "new_name": "Sheet", "index": 1})).is_error);
        let r = run(&mut ed, "select_pieces", json!({"pieces": ["Ball", "Sheet"], "make_group": "Set"}));
        assert!(!r.is_error, "{}", r.text);
        assert_eq!(ed.selected_piece_ids().len(), 2);
        assert!(ed.history.undo_labels().last().unwrap().starts_with("Claude: "));
        assert!(!run(&mut ed, "select_pieces", json!({"pieces": ["Ball"]})).is_error);
        assert!(!run(&mut ed, "select_pieces", json!({"group": "set"})).is_error);
        assert_eq!(ed.selected_piece_ids().len(), 2, "a whole group");
        assert!(run(&mut ed, "select_pieces", json!({"pieces": ["Nobody"]})).is_error);
        let (ball, sheet) = (ed.scene.pieces[0].id, ed.scene.pieces[1].id);
        let pins = json!({"name": "Ball", "cloth": "Sheet", "low": 0.0, "high": 0.1, "fade": 0.2});
        assert!(run(&mut ed, "cloth_pins", pins.clone()).is_error, "the sheet isn't cloth yet");
        assert!(!run(&mut ed, "physics_set", json!({"name": "Sheet", "role": "cloth"})).is_error);
        let r = run(&mut ed, "cloth_pins", pins);
        assert!(!r.is_error, "{}", r.text);
        assert_eq!(ed.physics().pin_target(sheet), Some(ball));
        let w = ed.pin_weights_of(ball);
        let y = |i: usize| ed.scene.pieces[0].mesh.positions[i].y;
        // A byte per weight, so right at the edge 1.0 and 0.998 look the same.
        let edge = |i: usize| y(i).abs() < 1e-3 || (y(i) - 0.1).abs() < 1e-3;
        assert!((0..w.len()).all(|i| edge(i) || (0.0..=0.1).contains(&y(i)) == (w[i] > 0.999)));
        assert!(w.iter().any(|w| *w > 0.1 && *w < 0.9), "it fades out");
        let got: Value = serde_json::from_str(&run(&mut ed, "physics_get", json!({})).text).unwrap();
        assert_eq!(got["roles"][1]["pinned_to"], "Ball");
        let r = run(&mut ed, "cloth_pins", json!({"name": "Ball", "everywhere": true, "strength": 0}));
        assert!(!r.is_error, "{}", r.text);
        assert!(ed.physics().paint_of(ball).is_none());
        ed.undo();
        assert_eq!(ed.pin_weights_of(ball), w);
    }
}
