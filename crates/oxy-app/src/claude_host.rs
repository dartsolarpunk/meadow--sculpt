//! The Claude panel's engine (RFC 0092): it turns the panel's requests into
//! a chat running on a worker thread, gives that chat the app's own tools
//! in-process (the same tool layer as the local MCP server, labelled
//! "Claude:" in the undo history), and brings the streamed reply back to
//! the panel each frame.
//!
//! Nothing here touches the network until the user has turned Claude on and
//! saved their own Anthropic API key, and never in automated runs. The key
//! lives in its own file beside the settings (`oxy_claude::KeyStore`).

use crate::claude_attach::MOST_PICTURES;
use crate::claude_panel::{ClaudeState, Item, Request};
use crate::editor::Editor;
use oxy_claude::{ChatEvent, Conversation, Effort, KeyStore, ToolHost, ToolOutput, UserMessage};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

/// Undo label prefix for Claude's edits from the panel.
pub const CLAUDE_LABEL: &str = "Claude: ";

/// Tools the panel does not offer Claude: raw geometry files and overlays are
/// for local programs, `screenshot` is replaced by the gated `view_snapshot`,
/// and the structural `changes`/`scene_state` by `activity`/`scene_summary`.
const HIDDEN_TOOLS: &[&str] = &[
    "screenshot",
    "scene_state",
    "changes",
    "get_geometry",
    "set_geometry",
    "patch_geometry",
    "get_viewport_state",
    "set_viewport_image",
    "clear_viewport_image",
];

/// What the picker brought: ready attachments, and what couldn't be used.
type Picked = Result<(Vec<crate::claude_attach::Attached>, Vec<String>), String>;

/// The worker, the in-process tool inbox and the chat history.
#[derive(Default)]
pub struct Session {
    pub inbox: Option<crate::agent::Inbox>,
    worker: Option<Worker>,
    conversation: Arc<Mutex<Conversation>>,
    loaded: bool,
    store: Option<KeyStore>,
    attaching: Option<Receiver<Picked>>,
    /// "Connect to Claude (remote)": the relay connection (RFC 0092 §6).
    pub(crate) remote: crate::claude_remote::Remote,
}

struct Worker {
    events: Receiver<ChatEvent>,
    cancel: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
}

/// Saved panel preferences (not the key): `claude.txt` beside the settings.
fn prefs_path(store: &KeyStore) -> Option<std::path::PathBuf> {
    Some(store.path().parent()?.join("claude.txt"))
}

fn load_prefs(state: &mut ClaudeState, store: &KeyStore) {
    let Some(text) = prefs_path(store).and_then(|p| std::fs::read_to_string(p).ok()) else { return };
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        match (k.trim(), v.trim()) {
            ("enabled", v) => state.enabled = v == "true",
            ("model", v) if !v.is_empty() => state.model = v.to_owned(),
            ("effort", v) => state.effort = Effort::from_key(v).unwrap_or_default(),
            ("remote", v) => state.remote.on = v == "true",
            ("relay_url", v) => state.remote.relay_url = v.to_owned(),
            _ => {}
        }
    }
}

fn save_prefs(state: &ClaudeState, store: &KeyStore) {
    let Some(path) = prefs_path(store) else { return };
    let text = format!(
        "enabled = {}\nmodel = {}\neffort = {}\nremote = {}\nrelay_url = {}\n",
        state.enabled,
        state.model,
        state.effort.key(),
        state.remote.on,
        state.remote.relay_url.trim()
    );
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// Where the key and preferences live: the settings folder.
fn default_store() -> Option<KeyStore> {
    let settings = crate::settings::Settings::default_path()?;
    Some(KeyStore::in_dir(settings.parent()?))
}

/// The tools Claude gets in the panel, in the Messages API's shape.
pub fn panel_tools() -> Vec<Value> {
    oxy_mcp::tool_defs()
        .iter()
        .filter(|t| t["name"].as_str().is_some_and(|n| !HIDDEN_TOOLS.contains(&n)))
        .filter_map(oxy_claude::api::api_tool)
        .collect()
}

/// Runs Claude's tool calls through the in-process inbox (on the UI thread).
struct PanelHost {
    host: Box<dyn oxy_mcp::Host>,
    tools: Vec<Value>,
}

impl ToolHost for PanelHost {
    fn tools(&self) -> Vec<Value> {
        self.tools.clone()
    }

    fn call(&mut self, name: &str, input: &Value) -> ToolOutput {
        let result = run_tool(self.host.as_mut(), name, input);
        ToolOutput { text: result.text, image_png: result.image_png, is_error: result.is_error }
    }
}

/// One of Claude's tool calls, from the panel or from a Claude app through
/// the remote connector: refuse the tools Claude isn't offered, run the rest
/// on the UI thread, and fit viewport pictures to what Claude reads.
pub(crate) fn run_tool(host: &mut dyn oxy_mcp::Host, name: &str, input: &Value) -> oxy_mcp::ToolResult {
    if HIDDEN_TOOLS.contains(&name) {
        return oxy_mcp::ToolResult::error(format!("`{name}` isn't available to Claude"));
    }
    let mut out = host.call_tool(name, input);
    if let Some(png) = out.image_png.take() {
        match fit_snapshot(&png) {
            Ok((png, note)) => {
                out.image_png = Some(png);
                out.text = format!("{}\n{note}", out.text);
            }
            Err(e) => {
                out.text = format!("{}\n(the snapshot could not be prepared: {e})", out.text);
                out.is_error = true;
            }
        }
    }
    out
}

/// The tools Claude gets, in MCP's own shape (for the remote connector).
pub(crate) fn mcp_tools() -> Vec<Value> {
    oxy_mcp::tool_defs()
        .into_iter()
        .filter(|t| t["name"].as_str().is_some_and(|n| !HIDDEN_TOOLS.contains(&n)))
        .collect()
}

/// Scale a viewport PNG to the size Claude reads images at, so coordinates
/// Claude gives back are in this image, and say how they map to the viewport.
pub fn fit_snapshot(png: &[u8]) -> Result<(Vec<u8>, String), String> {
    let decoder = png::Decoder::new(std::io::Cursor::new(png));
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("image too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width, info.height);
    let (tw, th) = oxy_claude::image_size::snapshot_size(w, h);
    if (tw, th) == (w, h) {
        return Ok((png.to_vec(), format!("Image pixels are viewport pixels ({w}×{h}).")));
    }
    let rgb: Vec<u8> = match info.color_type {
        png::ColorType::Rgb => buf[..(w * h * 3) as usize].to_vec(),
        png::ColorType::Rgba => {
            buf[..(w * h * 4) as usize].as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect()
        }
        other => return Err(format!("unexpected snapshot format {other:?}")),
    };
    let image = image::RgbImage::from_raw(w, h, rgb).ok_or("bad snapshot size")?;
    let small = image::imageops::resize(&image, tw, th, image::imageops::FilterType::Triangle);
    let bytes = crate::snapshot::encode_image(tw, th, small.as_raw(), crate::snapshot::Format::Png)?;
    let s = w as f32 / tw as f32;
    Ok((
        bytes,
        format!(
            "This image is {tw}×{th}; the viewport is {w}×{h} pixels. For a screen-space stroke, multiply image coordinates by {s:.4}."
        ),
    ))
}

/// Once per frame: load preferences, act on the panel's requests, start or
/// stop the worker, and move streamed events into the transcript.
pub fn tick(session: &mut Session, ed: &mut Editor, wake: Option<Arc<dyn Fn() + Send + Sync>>, automated: bool) {
    if !session.loaded {
        session.loaded = true;
        if !automated {
            session.store = default_store();
        }
        if let Some(store) = &session.store {
            load_prefs(&mut ed.claude, store);
            ed.claude.has_key = store.load().is_some();
        }
        if ed.claude.model.is_empty() {
            ed.claude.model = oxy_claude::DEFAULT_MODEL.into();
        }
    }
    if automated {
        // Screenshots and tests never connect anywhere.
        ed.claude.enabled = false;
    }
    if ed.claude.remote.relay_url.is_empty()
        && let Some(url) = crate::claude_remote::DEFAULT_RELAY_URL
    {
        ed.claude.remote.relay_url = url.to_owned();
    }
    let dir = session.store.as_ref().and_then(|s| s.path().parent().map(std::path::Path::to_path_buf));
    if crate::claude_remote::tick(&mut session.remote, &mut session.inbox, dir.as_deref(), ed, wake.clone(), automated)
        && let Some(store) = &session.store
    {
        save_prefs(&ed.claude, store);
    }
    let requests = std::mem::take(&mut ed.claude.requests);
    for request in requests {
        handle(session, ed, request, wake.clone(), automated);
    }
    take_attached(session, ed);
    // Drain the worker.
    if let Some(worker) = &session.worker {
        while let Ok(event) = worker.events.try_recv() {
            ed.claude.apply(event);
        }
        if worker.done.load(Ordering::Acquire) {
            while let Ok(event) = worker.events.try_recv() {
                ed.claude.apply(event);
            }
            session.worker = None;
            ed.claude.running = false;
        }
    }
    if session.worker.is_some() || !automated {
        ed.claude.running = session.worker.is_some();
    }
}

/// Bring picked pictures into the message being written, once they are ready.
fn take_attached(session: &mut Session, ed: &mut Editor) {
    use std::sync::mpsc::TryRecvError;
    let result = match session.attaching.as_ref().map(Receiver::try_recv) {
        None | Some(Err(TryRecvError::Empty)) => return,
        Some(Err(TryRecvError::Disconnected)) => Err("the picker closed".to_owned()),
        Some(Ok(result)) => result,
    };
    session.attaching = None;
    let c = &mut ed.claude;
    c.attaching = false;
    let (picked, mut problems) = match result {
        Ok(got) => got,
        Err(e) => (Vec::new(), vec![format!("Nothing was attached: {e}.")]),
    };
    let mut count: usize = c.attached.iter().map(|a| a.send.pictures.len()).sum();
    for a in picked {
        count += a.send.pictures.len();
        if count > MOST_PICTURES {
            problems.push(format!("One message carries at most {MOST_PICTURES} pictures. Send these first."));
            break;
        }
        c.attached.push(a);
    }
    for problem in problems {
        c.notice(problem, true);
    }
}

fn handle(
    session: &mut Session,
    ed: &mut Editor,
    request: Request,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    automated: bool,
) {
    match request {
        Request::SavePrefs => {
            if let Some(store) = &session.store {
                save_prefs(&ed.claude, store);
            }
        }
        Request::SaveKey(raw) => match oxy_claude::ApiKey::new(&raw) {
            Ok(key) => match &session.store {
                Some(store) => match store.save(&key) {
                    Ok(()) => {
                        ed.claude.has_key = true;
                        ed.claude.notice("API key saved on this device.", false);
                    }
                    Err(e) => ed.claude.notice(format!("Couldn't save the key: {e}"), true),
                },
                None => ed.claude.notice("Keys can't be saved in this run.", true),
            },
            Err(e) => ed.claude.notice(e, true),
        },
        Request::ForgetKey => {
            if let Some(store) = &session.store {
                match store.clear() {
                    Ok(()) => {
                        ed.claude.has_key = false;
                        ed.claude.show_options = false;
                        ed.claude.notice("API key removed from this device.", false);
                    }
                    Err(e) => ed.claude.notice(format!("Couldn't remove the key: {e}"), true),
                }
            }
        }
        Request::Stop => {
            if let Some(worker) = &session.worker {
                worker.cancel.store(true, Ordering::Relaxed);
            }
        }
        Request::Attach => {
            if session.attaching.is_none() && !automated {
                let pick = crate::dialogs::pick_media();
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let _ = tx.send(pick().map(crate::claude_attach::prepare));
                    if let Some(wake) = wake {
                        wake();
                    }
                });
                session.attaching = Some(rx);
                ed.claude.attaching = true;
            }
        }
        Request::NewChat => {
            if session.worker.is_none() {
                if let Ok(mut c) = session.conversation.lock() {
                    *c = Conversation::default();
                }
                ed.claude.transcript.clear();
                ed.claude.usage = (0, 0);
            }
        }
        Request::Send(text) => {
            if session.worker.is_some() || (text.trim().is_empty() && ed.claude.attached.is_empty()) {
                return;
            }
            if automated || !ed.claude.enabled {
                ed.claude.notice("Turn Claude on first, under Chat here.", true);
                return;
            }
            let Some(key) = session.store.as_ref().and_then(KeyStore::load) else {
                ed.claude.notice("Add your Anthropic API key first, under Chat here.", true);
                return;
            };
            let Some(wake) = wake else { return };
            if session.inbox.is_none() {
                session.inbox = Some(crate::agent::Inbox::in_process(CLAUDE_LABEL, Arc::clone(&wake)));
            }
            let Some(host) = session.inbox.as_ref().map(crate::agent::Inbox::client) else { return };
            let attached = std::mem::take(&mut ed.claude.attached);
            ed.claude.transcript.push(Item::User {
                text: text.clone(),
                with_view: ed.claude.share_view,
                attached: attached.iter().map(|a| (a.thumb.clone(), a.send.name.clone())).collect(),
            });
            ed.claude.running = true;
            let user = UserMessage {
                text,
                attached: attached.into_iter().map(|a| a.send).collect(),
                ..UserMessage::default()
            };
            start_worker(session, ed, key, user, host, wake);
        }
    }
}

#[cfg(feature = "claude")]
fn transport() -> Option<Box<dyn oxy_claude::Transport>> {
    Some(Box::new(oxy_claude::net::HttpsTransport::new(&format!("MeadowSculpt/{}", env!("CARGO_PKG_VERSION")))))
}

#[cfg(not(feature = "claude"))]
fn transport() -> Option<Box<dyn oxy_claude::Transport>> {
    None
}

/// Whether this build can reach the API at all (the `claude` feature).
pub const NETWORK_BUILT_IN: bool = cfg!(feature = "claude");

fn start_worker(
    session: &mut Session,
    ed: &mut Editor,
    key: oxy_claude::ApiKey,
    mut user: UserMessage,
    host: Box<dyn oxy_mcp::Host>,
    wake: Arc<dyn Fn() + Send + Sync>,
) {
    let Some(transport) = transport() else {
        ed.claude.notice(
            "This build of Meadow Sculpt has no network access for Claude (built without the `claude` feature).",
            true,
        );
        ed.claude.running = false;
        return;
    };
    let cfg = oxy_claude::RequestConfig {
        model: ed.claude.model.clone(),
        effort: ed.claude.effort,
        ..oxy_claude::RequestConfig::default()
    };
    let share = ed.claude.share_view;
    let (tx, rx): (Sender<ChatEvent>, Receiver<ChatEvent>) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    let conversation = Arc::clone(&session.conversation);
    let (cancel_w, done_w) = (Arc::clone(&cancel), Arc::clone(&done));
    let spawned = std::thread::Builder::new().name("claude-chat".into()).spawn(move || {
        let mut host = PanelHost { host, tools: panel_tools() };
        // With sharing on, each message carries what the viewport shows now.
        if share {
            let snap = host.call("view_snapshot", &Value::Object(Default::default()));
            if !snap.is_error
                && let Some(png) = snap.image_png
            {
                user.image_png = Some(png);
                user.image_note = Some(format!("The user's viewport as they sent this message. {}", snap.text));
            }
        }
        let wake_events = Arc::clone(&wake);
        let mut sink = |event: ChatEvent| {
            let _ = tx.send(event);
            wake_events();
        };
        match conversation.lock() {
            Ok(mut convo) => {
                let api = oxy_claude::Api { transport: &*transport, key: &key, config: &cfg };
                oxy_claude::run_turn(&api, &mut convo, user, &mut host, &mut sink, &cancel_w);
            }
            Err(_) => sink(ChatEvent::Error("the chat history is unavailable; start a new chat".into())),
        }
        done_w.store(true, Ordering::Release);
        wake();
    });
    match spawned {
        Ok(_) => session.worker = Some(Worker { events: rx, cancel, done }),
        Err(e) => {
            ed.claude.notice(format!("Couldn't start Claude: {e}"), true);
            ed.claude.running = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn the_panel_offers_the_control_tools_but_not_raw_geometry_or_ungated_screenshots() {
        let names: Vec<String> = panel_tools().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect();
        for n in [
            "scene_summary",
            "activity",
            "view_snapshot",
            "run_command",
            "run_menu",
            "physics_get",
            "physics_bake",
            "delete_piece",
            "remove_strokes",
            "stroke",
            "undo",
        ] {
            assert!(names.contains(&n.to_owned()), "{n}");
        }
        for n in HIDDEN_TOOLS {
            assert!(!names.contains(&(*n).to_owned()), "{n}");
        }
        assert!(
            panel_tools().iter().all(|t| t["input_schema"]["type"] == "object" && t["eager_input_streaming"] == true)
        );
    }

    #[test]
    fn snapshots_are_scaled_to_what_claude_reads_with_the_mapping_stated() {
        let (w, h) = (3000u32, 1000u32);
        let rgb = vec![128u8; (w * h * 3) as usize];
        let png = crate::snapshot::encode_image(w, h, &rgb, crate::snapshot::Format::Png).unwrap();
        let (small, note) = fit_snapshot(&png).unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(small));
        let info = decoder.read_info().unwrap().info().clone();
        assert!(info.width < w && info.height < h, "{}x{}", info.width, info.height);
        assert!(note.contains("multiply"), "{note}");
        let tiny = crate::snapshot::encode_image(4, 4, &[0; 48], crate::snapshot::Format::Png).unwrap();
        assert!(fit_snapshot(&tiny).unwrap().1.contains("are viewport pixels"));
    }

    /// Replays canned event streams and keeps every request body.
    struct Replay {
        replies: Mutex<Vec<String>>,
        bodies: Mutex<Vec<Value>>,
    }

    impl oxy_claude::Transport for Replay {
        fn post(&self, _url: &str, _h: &[(String, String)], body: Vec<u8>) -> Result<oxy_claude::HttpResponse, String> {
            self.bodies.lock().unwrap().push(serde_json::from_slice(&body).unwrap());
            let next = self.replies.lock().unwrap().remove(0);
            Ok(oxy_claude::HttpResponse {
                status: 200,
                retry_after: None,
                body: Box::new(std::io::Cursor::new(next.into_bytes())),
            })
        }
    }

    fn sse(events: &[Value]) -> String {
        events.iter().map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap())).collect()
    }

    fn reply(blocks: &[Value], stop: &str) -> String {
        let mut ev = vec![
            serde_json::json!({"type": "message_start", "message": {"model": "claude-opus-5-6", "usage": {"input_tokens": 5}}}),
        ];
        for (i, b) in blocks.iter().enumerate() {
            let mut start = b.clone();
            let partial = start.as_object_mut().and_then(|o| o.remove("partial_json"));
            ev.push(serde_json::json!({"type": "content_block_start", "index": i, "content_block": start}));
            if let Some(p) = partial {
                ev.push(serde_json::json!({"type": "content_block_delta", "index": i, "delta": {"type": "input_json_delta", "partial_json": p}}));
            }
            ev.push(serde_json::json!({"type": "content_block_stop", "index": i}));
        }
        ev.push(
            serde_json::json!({"type": "message_delta", "delta": {"stop_reason": stop}, "usage": {"output_tokens": 9}}),
        );
        ev.push(serde_json::json!({"type": "message_stop"}));
        sse(&ev)
    }

    #[test]
    fn a_chat_turn_drives_the_editor_through_the_in_process_inbox() {
        let mut ed = Editor::default();
        ed.claude.share_view = false;
        let before = ed.scene.pieces.len();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let mut inbox = crate::agent::Inbox::in_process(CLAUDE_LABEL, wake);
        let host = inbox.client();
        let transport = Arc::new(Replay {
            replies: Mutex::new(vec![
                reply(
                    &[
                        serde_json::json!({"type": "text", "text": "Adding a cube."}),
                        serde_json::json!({"type": "tool_use", "id": "toolu_a", "name": "add_primitive", "input": {}, "partial_json": "{\"kind\":\"cube\"}"}),
                        serde_json::json!({"type": "tool_use", "id": "toolu_b", "name": "view_snapshot", "input": {}}),
                    ],
                    "tool_use",
                ),
                reply(&[serde_json::json!({"type": "text", "text": "Done: there is a cube."})], "end_turn"),
            ]),
            bodies: Mutex::new(Vec::new()),
        });
        let t = Arc::clone(&transport);
        let worker = std::thread::spawn(move || {
            let mut panel = PanelHost { host, tools: panel_tools() };
            let mut convo = Conversation::default();
            let mut events = Vec::new();
            let key = oxy_claude::ApiKey::new("sk-ant-api03-e2e-test-0000").unwrap();
            let cancel = AtomicBool::new(false);
            let user = UserMessage { text: "add a cube".into(), ..UserMessage::default() };
            let cfg = oxy_claude::RequestConfig::default();
            let api = oxy_claude::Api { transport: &*t, key: &key, config: &cfg };
            oxy_claude::run_turn(&api, &mut convo, user, &mut panel, &mut |e| events.push(e), &cancel);
            events
        });
        // The "UI thread": apply queued calls until the chat ends.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !worker.is_finished() && std::time::Instant::now() < deadline {
            assert!(inbox.poll(&mut ed, None).is_none(), "no screenshot without sharing");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let events = worker.join().unwrap();
        assert!(matches!(events.last(), Some(ChatEvent::Finished { .. })), "{events:?}");
        assert_eq!(ed.scene.pieces.len(), before + 1);
        assert!(
            ed.history.undo_labels().last().unwrap().starts_with("Claude: "),
            "{:?}",
            ed.history.undo_labels().last()
        );
        let bodies = transport.bodies.lock().unwrap();
        let results = &bodies[1]["messages"][2]["content"];
        assert_eq!(results[0]["tool_use_id"], "toolu_a");
        assert!(results[0].get("is_error").is_none());
        // The snapshot was refused: sharing is off.
        assert_eq!(results[1]["is_error"], true);
        assert!(results[1]["content"][0]["text"].as_str().unwrap().contains("see the model"));
        assert!(bodies[0]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "run_menu"));
    }

    #[test]
    fn sending_needs_claude_turned_on_and_never_runs_in_automated_runs() {
        let mut session = Session::default();
        let mut ed = Editor::default();
        ed.claude.requests.push(Request::Send("hello".into()));
        tick(&mut session, &mut ed, None, true);
        assert!(!ed.claude.running && session.worker.is_none() && session.inbox.is_none());
        assert!(matches!(ed.claude.transcript.last(), Some(Item::Notice { error: true, .. })));
    }
}
