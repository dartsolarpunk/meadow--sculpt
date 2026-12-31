//! "Connect to Claude (remote)" (RFC 0092 §6): with the switch on, the app
//! dials out to the relay and answers the tool calls of the Claude app the
//! user paired (claude.ai, desktop, mobile, Claude Code).
//!
//! Calls run through the panel's own in-process inbox, so they are exactly
//! the panel's tools: same refusals (file choosers, outside code), the same
//! Share view gate for pictures, and every edit is an undo step labelled
//! "Claude:". Off by default, never in automated runs, and only in builds
//! with the `connector` feature.

use crate::claude_panel::{RemotePhase, RemoteRequest, RemoteView};
use crate::editor::Editor;
use oxy_connector::{Command, RelayUrl, State};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

type Wake = Arc<dyn Fn() + Send + Sync>;

/// Meadow Sculpt's own relay on Cloudflare Workers (relay/, RFC 0092 §6).
pub const MEADOW_RELAY: &str = "https://meadow-sculpt-relay.dartmeadow.workers.dev";

/// The relay address used until the user types one: `MEADOW_RELAY_URL` at build time
/// (`MEADOW_RELAY_URL=https://… cargo build`), or Meadow Sculpt's own relay.
pub const DEFAULT_RELAY_URL: Option<&str> = match option_env!("MEADOW_RELAY_URL") {
    Some(url) => Some(url),
    None => Some(MEADOW_RELAY),
};

/// Whether this build can reach a relay at all (the `connector` feature).
pub const NETWORK_BUILT_IN: bool = cfg!(feature = "connector");

/// How long after a call the badge says "Claude app is working".
const ACTIVE_FOR: Duration = Duration::from_secs(60);

/// The running connection, if any.
#[derive(Default)]
pub struct Remote {
    connector: Option<oxy_connector::Connector>,
    url: Option<RelayUrl>,
    /// A code was asked for on its own once this connection came up unpaired.
    auto_paired: bool,
}

/// The remote Claude's tools: the panel's, through the panel's inbox.
struct RemoteTools {
    host: Box<dyn oxy_mcp::Host>,
}

impl oxy_connector::Tools for RemoteTools {
    fn list(&self) -> Vec<Value> {
        crate::claude_host::mcp_tools()
    }

    fn call(&mut self, name: &str, arguments: &Value) -> oxy_mcp::ToolResult {
        crate::claude_host::run_tool(self.host.as_mut(), name, arguments)
    }
}

#[cfg(feature = "connector")]
fn start(
    url: RelayUrl,
    dir: Option<&Path>,
    tools: Box<dyn oxy_connector::Tools>,
    wake: Wake,
) -> Result<oxy_connector::Connector, String> {
    oxy_connector::connect(url, dir.map(oxy_connector::DeviceStore::in_dir), tools, wake)
}

#[cfg(not(feature = "connector"))]
fn start(
    _url: RelayUrl,
    _dir: Option<&Path>,
    _tools: Box<dyn oxy_connector::Tools>,
    _wake: Wake,
) -> Result<oxy_connector::Connector, String> {
    Err("This build of Meadow Sculpt has no network access for the remote connector.".into())
}

/// Once per frame. Returns whether the saved preferences changed.
pub(crate) fn tick(
    remote: &mut Remote,
    inbox: &mut Option<crate::agent::Inbox>,
    dir: Option<&Path>,
    ed: &mut Editor,
    wake: Option<Wake>,
    automated: bool,
) -> bool {
    tick_with(remote, inbox, dir, ed, wake, automated, &mut |url, dir, tools, wake| start(url, dir, tools, wake))
}

type Starter<'a> = dyn FnMut(RelayUrl, Option<&Path>, Box<dyn oxy_connector::Tools>, Wake) -> Result<oxy_connector::Connector, String>
    + 'a;

fn tick_with(
    remote: &mut Remote,
    inbox: &mut Option<crate::agent::Inbox>,
    dir: Option<&Path>,
    ed: &mut Editor,
    wake: Option<Wake>,
    automated: bool,
    starter: &mut Starter<'_>,
) -> bool {
    let r = &mut ed.claude.remote;
    if automated {
        // Screenshots and tests never connect anywhere.
        remote.connector = None;
        if r.demo {
            return false; // a canned view for screenshots; nothing runs
        }
        r.on = false;
        r.requests.clear();
        remote.connector = None;
        r.view = RemoteView { phase: RemotePhase::Off, ..RemoteView::default() };
        return false;
    }
    let mut save = false;
    for request in std::mem::take(&mut r.requests) {
        let command = match request {
            RemoteRequest::Changed => {
                save = true;
                continue;
            }
            RemoteRequest::Pair => Command::Pair,
            RemoteRequest::CancelPair => Command::CancelPair,
            RemoteRequest::Revoke => Command::Revoke,
            RemoteRequest::Forget => Command::Forget,
        };
        match &remote.connector {
            Some(c) if c.status().state == State::Online => c.send(command),
            _ => r.view.notice = Some("Not connected to the relay right now.".into()),
        }
    }

    // What should be running.
    let wanted = if r.on {
        match RelayUrl::parse(&r.relay_url) {
            Ok(url) => Ok(Some(url)),
            Err(e) => Err(e),
        }
    } else {
        Ok(None)
    };
    match wanted {
        Err(e) => {
            remote.connector = None;
            r.view.phase = RemotePhase::Unavailable(e);
            r.view.code = None;
            return save;
        }
        Ok(None) => {
            remote.connector = None;
            remote.url = None;
            r.view.phase = RemotePhase::Off;
            r.view.code = None;
            r.view.mcp_url = RelayUrl::parse(&r.relay_url).map(|u| u.mcp_url).unwrap_or_default();
            return save;
        }
        Ok(Some(url)) => {
            r.view.mcp_url = url.mcp_url.clone();
            if remote.url.as_ref() != Some(&url) {
                remote.connector = None;
            }
            if remote.connector.is_none() {
                let Some(wake) = wake else { return save };
                let inbox = inbox.get_or_insert_with(|| {
                    crate::agent::Inbox::in_process(crate::claude_host::CLAUDE_LABEL, Arc::clone(&wake))
                });
                let tools = Box::new(RemoteTools { host: inbox.client() });
                match starter(url.clone(), dir, tools, wake) {
                    Ok(c) => {
                        remote.connector = Some(c);
                        remote.url = Some(url);
                        remote.auto_paired = false;
                        r.view.phase = RemotePhase::Connecting;
                    }
                    Err(e) => {
                        r.view.phase = RemotePhase::Unavailable(e);
                        return save;
                    }
                }
            }
        }
    }

    // Show what the connection says.
    let Some(connector) = &remote.connector else { return save };
    let st = connector.status();
    let now = Instant::now();
    let v = &mut r.view;
    v.grants = st.grants;
    v.calls = st.calls;
    v.last_tool.clone_from(&st.last_tool);
    v.active = st.last_call.is_some_and(|t| now.duration_since(t) < ACTIVE_FOR);
    v.code = st
        .pairing
        .as_ref()
        .and_then(|(code, until)| Some((code.clone(), until.duration_since(SystemTime::now()).ok()?.as_secs())));
    if st.notice.is_some() {
        v.notice.clone_from(&st.notice);
    }
    // Nothing paired yet: show a code straight away rather than make the
    // user find the button.
    if st.state == State::Online && !remote.auto_paired {
        remote.auto_paired = true;
        if st.grants == 0 && st.pairing.is_none() {
            connector.send(Command::Pair);
        }
    }
    v.phase = match &st.state {
        State::Connecting => RemotePhase::Connecting,
        State::Online => RemotePhase::Online,
        State::Retrying { error, .. } => RemotePhase::Retrying(error.clone()),
        State::Stopped(why) => {
            // The device was removed (or refused): the switch goes off.
            let why = why.clone();
            remote.connector = None;
            remote.url = None;
            r.on = false;
            r.view = RemoteView { phase: RemotePhase::Off, notice: Some(why), ..RemoteView::default() };
            return true;
        }
    };
    save
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_connector::{Dialer, Status};
    use std::sync::Mutex;

    /// A dialer whose relay is a scripted thread on the other end of a pipe.
    struct ChannelDialer {
        streams: Arc<Mutex<Vec<Duplex>>>,
    }

    /// One end of an in-memory socket pair.
    #[derive(Clone)]
    struct Duplex {
        rx: Arc<Mutex<std::collections::VecDeque<u8>>>,
        tx: Arc<Mutex<std::collections::VecDeque<u8>>>,
    }

    fn pair() -> (Duplex, Duplex) {
        let (a, b) = (Arc::default(), Arc::default());
        (Duplex { rx: Arc::clone(&a), tx: Arc::clone(&b) }, Duplex { rx: b, tx: a })
    }

    impl std::io::Read for Duplex {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let mut q = self.rx.lock().unwrap();
            if q.is_empty() {
                drop(q);
                std::thread::sleep(Duration::from_millis(2));
                return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "empty"));
            }
            let n = buf.len().min(q.len());
            for b in buf.iter_mut().take(n) {
                *b = q.pop_front().unwrap();
            }
            Ok(n)
        }
    }

    impl std::io::Write for Duplex {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.tx.lock().unwrap().extend(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Dialer for ChannelDialer {
        type Stream = Duplex;
        fn dial(&mut self, _relay: &RelayUrl) -> Result<Duplex, String> {
            self.streams.lock().unwrap().pop().ok_or_else(|| "offline".to_owned())
        }
    }

    /// The relay's side: answer the upgrade, then exchange JSON text frames.
    struct FakeRelay {
        sock: Duplex,
        buf: Vec<u8>,
    }

    impl FakeRelay {
        fn accept(mut sock: Duplex) -> FakeRelay {
            let mut head = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(10);
            while !head.ends_with(b"\r\n\r\n") {
                assert!(Instant::now() < deadline, "no upgrade request");
                let mut b = [0u8; 1];
                if std::io::Read::read(&mut sock, &mut b).is_ok() {
                    head.push(b[0]);
                }
            }
            let text = String::from_utf8(head).unwrap();
            let key = text.lines().find_map(|l| l.strip_prefix("Sec-WebSocket-Key: ")).unwrap();
            let answer = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                oxy_connector::ws::accept_key(key)
            );
            std::io::Write::write_all(&mut sock, answer.as_bytes()).unwrap();
            FakeRelay { sock, buf: Vec::new() }
        }

        fn send(&mut self, v: Value) {
            let payload = v.to_string().into_bytes();
            let mut f = vec![0x81];
            if payload.len() < 126 {
                f.push(payload.len() as u8);
            } else {
                f.push(126);
                f.extend_from_slice(&(payload.len() as u16).to_be_bytes());
            }
            f.extend(payload);
            std::io::Write::write_all(&mut self.sock, &f).unwrap();
        }

        /// The next text frame from the app (masked, maybe 16-bit length).
        fn recv(&mut self) -> Value {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                assert!(Instant::now() < deadline, "no frame from the app");
                let mut chunk = [0u8; 4096];
                if let Ok(n) = std::io::Read::read(&mut self.sock, &mut chunk) {
                    self.buf.extend_from_slice(&chunk[..n]);
                }
                let b = &self.buf;
                if b.len() < 2 {
                    continue;
                }
                let (len, mut i) = match b[1] & 0x7F {
                    126 if b.len() >= 4 => (usize::from(u16::from_be_bytes([b[2], b[3]])), 4),
                    127 if b.len() >= 10 => (u64::from_be_bytes(b[2..10].try_into().unwrap()) as usize, 10),
                    126 | 127 => continue,
                    n => (usize::from(n), 2),
                };
                if b.len() < i + 4 + len {
                    continue;
                }
                let mask = [b[i], b[i + 1], b[i + 2], b[i + 3]];
                i += 4;
                let opcode = b[0] & 0x0F;
                let payload: Vec<u8> = b[i..i + len].iter().enumerate().map(|(j, x)| x ^ mask[j % 4]).collect();
                self.buf.drain(..i + len);
                if opcode == 1 {
                    return serde_json::from_slice(&payload).unwrap();
                }
            }
        }
    }

    fn frame_until(
        ed: &mut Editor,
        remote: &mut Remote,
        inbox: &mut Option<crate::agent::Inbox>,
        mut done: impl FnMut(&Editor) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(30);
        let wake: Wake = Arc::new(|| {});
        while !done(ed) {
            assert!(Instant::now() < deadline, "timed out; view {:?}", ed.claude.remote.view);
            tick_with(remote, inbox, None, ed, Some(Arc::clone(&wake)), false, &mut |_, _, _, _| {
                Err("no new connections in this test".into())
            });
            if let Some(i) = inbox.as_mut() {
                let _ = i.poll(ed, None);
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    #[test]
    fn a_remote_claude_drives_the_editor_through_the_panels_tool_layer() {
        let mut ed = Editor::default();
        ed.claude.remote.on = true;
        ed.claude.remote.relay_url = "https://relay.test".into();
        let before = ed.scene.pieces.len();
        let (app_end, relay_end) = pair();
        let streams = Arc::new(Mutex::new(vec![app_end]));
        let mut remote = Remote::default();
        let mut inbox = None;
        let wake: Wake = Arc::new(|| {});
        let s = Arc::clone(&streams);
        let started =
            tick_with(&mut remote, &mut inbox, None, &mut ed, Some(wake), false, &mut |url, dir, tools, wake| {
                oxy_connector::Connector::start(
                    ChannelDialer { streams: Arc::clone(&s) },
                    url,
                    dir.map(oxy_connector::DeviceStore::in_dir),
                    tools,
                    wake,
                )
            });
        assert!(!started);
        assert!(inbox.is_some(), "the panel's inbox carries remote calls");
        assert_eq!(ed.claude.remote.view.mcp_url, "https://relay.test/mcp");

        let relay = std::thread::spawn(move || {
            let mut relay = FakeRelay::accept(relay_end);
            relay.send(serde_json::json!({"t": "hello", "device": "d", "grants": 1}));
            // tools/list: the panel's tools, not the raw-geometry ones.
            relay.send(
                serde_json::json!({"t": "call", "cid": 1, "body": {"jsonrpc": "2.0", "id": 1, "method": "tools/list"}}),
            );
            let list = relay.recv();
            relay.send(serde_json::json!({"t": "call", "cid": 2, "body": {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "add_primitive", "arguments": {"kind": "cube"}}}}));
            let added = relay.recv();
            relay.send(serde_json::json!({"t": "call", "cid": 3, "body": {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "view_snapshot", "arguments": {}}}}));
            let snap = relay.recv();
            relay.send(serde_json::json!({"t": "call", "cid": 4, "body": {"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "get_geometry", "arguments": {}}}}));
            let hidden = relay.recv();
            (relay, list, added, snap, hidden)
        });
        frame_until(&mut ed, &mut remote, &mut inbox, |ed| ed.claude.remote.view.calls >= 4);
        let (mut relay, list, added, snap, hidden) = relay.join().unwrap();
        let names: Vec<&str> =
            list["body"]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"run_command") && names.contains(&"view_snapshot"), "{names:?}");
        assert!(!names.contains(&"get_geometry") && !names.contains(&"screenshot"));
        // What Claude's connector directory asks of every tool: a title and
        // a read-only or destructive hint (docs/connector-directory.md).
        for t in list["body"]["result"]["tools"].as_array().unwrap() {
            assert!(t["title"].as_str().is_some_and(|s| !s.is_empty()), "{t}");
            assert!(t["annotations"]["readOnlyHint"].is_boolean() && t["annotations"]["destructiveHint"].is_boolean());
        }
        let hint = |name: &str, key: &str| {
            list["body"]["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == name).unwrap()
                ["annotations"][key]
                .clone()
        };
        assert_eq!(hint("scene_summary", "readOnlyHint"), true);
        assert_eq!(hint("run_command", "destructiveHint"), true);
        assert_eq!(hint("run_menu", "destructiveHint"), true);
        assert_eq!(added["cid"], 2);
        assert_eq!(added["body"]["result"]["isError"], false, "{added}");
        assert_eq!(ed.scene.pieces.len(), before + 1);
        let last = ed.history.undo_labels().last().unwrap().to_owned();
        assert!(last.starts_with("Claude: "), "{last}");
        // Pictures need Share view, as in the panel.
        assert_eq!(snap["body"]["result"]["isError"], true);
        assert!(snap["body"]["result"]["content"][0]["text"].as_str().unwrap().contains("see the model"));
        assert_eq!(hidden["body"]["result"]["isError"], true);
        let v = &ed.claude.remote.view;
        assert!(v.connected() && v.active, "{v:?}");
        assert_eq!(v.last_tool.as_deref(), Some("get_geometry"));

        // Revoke from the app: the request reaches the relay.
        ed.claude.remote.requests.push(RemoteRequest::Revoke);
        frame_until(&mut ed, &mut remote, &mut inbox, |ed| ed.claude.remote.requests.is_empty());
        assert_eq!(relay.recv(), serde_json::json!({"t": "revoke"}));
        relay.send(serde_json::json!({"t": "grants", "count": 0}));
        frame_until(&mut ed, &mut remote, &mut inbox, |ed| ed.claude.remote.view.grants == 0);
        assert!(!ed.claude.remote.view.connected());

        // Switching off closes the connection.
        ed.claude.remote.on = false;
        frame_until(&mut ed, &mut remote, &mut inbox, |ed| ed.claude.remote.view.phase == RemotePhase::Off);
        assert!(remote.connector.is_none());
    }

    /// The real app tool layer over the real network code, against a relay
    /// running locally: `node relay/test/e2e.mjs --app` runs this with
    /// `MEADOW_E2E_RELAY` set and plays Claude. Prints `PAIRING <code>`.
    #[test]
    #[ignore = "needs a relay; run by relay/test/e2e.mjs --app"]
    #[cfg(feature = "connector")]
    fn live_relay() {
        let Ok(url) = std::env::var("MEADOW_E2E_RELAY") else { return };
        let dir = std::env::temp_dir().join(format!("meadow-e2e-app-{}", std::process::id()));
        let mut ed = Editor::default();
        ed.claude.remote.on = true;
        ed.claude.remote.relay_url = url;
        let mut remote = Remote::default();
        let mut inbox = None;
        let wake: Wake = Arc::new(|| {});
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut shown = None;
        let before = ed.scene.pieces.len();
        while Instant::now() < deadline {
            tick(&mut remote, &mut inbox, Some(&dir), &mut ed, Some(Arc::clone(&wake)), false);
            if let Some(i) = inbox.as_mut() {
                let _ = i.poll(&mut ed, None);
            }
            let v = ed.claude.remote.view.clone();
            if let Some((code, _)) = &v.code
                && shown.as_ref() != Some(code)
            {
                println!("PAIRING {code}");
                shown = Some(code.clone());
            }
            if v.calls >= 3 && ed.scene.pieces.len() > before {
                let last = ed.history.undo_labels().last().unwrap_or_default().to_owned();
                println!("APP-EDIT {last}");
                assert!(last.starts_with("Claude: "));
                let _ = std::fs::remove_dir_all(&dir);
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no Claude calls arrived; view {:?}", ed.claude.remote.view);
    }

    #[test]
    fn automated_runs_and_bad_addresses_never_connect() {
        let mut ed = Editor::default();
        ed.claude.remote.on = true;
        ed.claude.remote.relay_url = "https://relay.test".into();
        let mut remote = Remote::default();
        let mut inbox = None;
        let wake: Wake = Arc::new(|| {});
        let mut dialed = false;
        tick_with(&mut remote, &mut inbox, None, &mut ed, Some(Arc::clone(&wake)), true, &mut |_, _, _, _| {
            dialed = true;
            Err("x".into())
        });
        assert!(!dialed && !ed.claude.remote.on && inbox.is_none());

        ed.claude.remote.on = true;
        ed.claude.remote.relay_url = "http://relay.example".into();
        tick_with(&mut remote, &mut inbox, None, &mut ed, Some(wake), false, &mut |_, _, _, _| {
            dialed = true;
            Err("x".into())
        });
        assert!(!dialed);
        assert!(matches!(ed.claude.remote.view.phase, RemotePhase::Unavailable(_)));
        // Off by default.
        assert!(!crate::claude_panel::RemoteState::default().on);
        let _ = Status::default();
    }
}
