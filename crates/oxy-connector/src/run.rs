//! The connection loop: dial the relay, keep the socket, answer calls,
//! reconnect with backoff. Runs on its own thread; the app reads [`Status`]
//! each frame and sends [`Command`]s.

use crate::config::{DeviceStore, RelayUrl, SavedCode};
use crate::device::{Command, Event, Tools, handle_frame};
use crate::ws::{self, Message, WsError};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

/// Keep-alive ping interval (also keeps NAT mappings open on a tablet).
pub const PING_EVERY: Duration = Duration::from_secs(25);
const MAX_BACKOFF: Duration = Duration::from_secs(60);

/// Opens a byte stream to the relay. The app uses TCP + rustls
/// ([`crate::net::NetDialer`]); tests use in-memory pipes.
pub trait Dialer: Send {
    type Stream: Read + Write;
    fn dial(&mut self, relay: &RelayUrl) -> Result<Self::Stream, String>;
    /// After the upgrade: make reads time out quickly so the loop can send
    /// pings and commands between them.
    fn ready(&mut self, _stream: &mut Self::Stream) {}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Connecting,
    Online,
    /// Lost or refused; trying again at `next`.
    Retrying {
        error: String,
        next: Instant,
    },
    /// Ended for good (stopped, or the device was removed).
    Stopped(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    pub device: Option<String>,
    /// Claude apps paired with this device and not revoked.
    pub grants: usize,
    /// The code to show, and when it stops working (on the clock: the device
    /// may sleep meanwhile). It stays through a lost connection, because the
    /// relay keeps it too.
    pub pairing: Option<(String, SystemTime)>,
    pub last_call: Option<Instant>,
    pub last_tool: Option<String>,
    pub calls: u64,
    pub notice: Option<String>,
}

impl Default for Status {
    fn default() -> Self {
        Status {
            state: State::Connecting,
            device: None,
            grants: 0,
            pairing: None,
            last_call: None,
            last_tool: None,
            calls: 0,
            notice: None,
        }
    }
}

/// A running connection. Dropping it closes the socket and joins the thread.
pub struct Connector {
    commands: Sender<Command>,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<Status>>,
    thread: Option<JoinHandle<()>>,
}

type Wake = Arc<dyn Fn() + Send + Sync>;

impl Connector {
    pub fn start<D: Dialer + 'static>(
        dialer: D,
        relay: RelayUrl,
        store: Option<DeviceStore>,
        tools: Box<dyn Tools>,
        wake: Wake,
    ) -> Result<Connector, String> {
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(Status::default()));
        let (stop_t, status_t) = (Arc::clone(&stop), Arc::clone(&status));
        let thread = std::thread::Builder::new()
            .name("claude-connector".into())
            .spawn(move || {
                let mut run = Run {
                    dialer,
                    relay,
                    store,
                    tools,
                    wake,
                    stop: stop_t,
                    status: status_t,
                    commands: rx,
                    token: None,
                    code_grants: 0,
                };
                run.main();
            })
            .map_err(|e| e.to_string())?;
        Ok(Connector { commands: tx, stop, status, thread: Some(thread) })
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Connector {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

enum End {
    Stopped,
    Forgotten,
}

enum Fail {
    /// The relay doesn't know this device token (removed or another relay).
    BadToken,
    Other(String, Duration),
}

struct Run<D: Dialer> {
    dialer: D,
    relay: RelayUrl,
    store: Option<DeviceStore>,
    tools: Box<dyn Tools>,
    wake: Wake,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<Status>>,
    commands: Receiver<Command>,
    token: Option<String>,
    /// Claude apps paired when the shown code was made.
    code_grants: usize,
}

impl<D: Dialer> Run<D> {
    fn set(&self, f: impl FnOnce(&mut Status)) {
        f(&mut self.status.lock().unwrap_or_else(|e| e.into_inner()));
        (self.wake)();
    }

    fn main(&mut self) {
        self.token = self.store.as_ref().and_then(|s| s.load(&self.relay));
        // Closed while the code was being typed into the browser: show it again.
        if self.token.is_some()
            && let Some(kept) = self.store.as_ref().and_then(|s| s.load_code(&self.relay, SystemTime::now()))
        {
            self.code_grants = kept.grants;
            self.set(|s| s.pairing = Some((kept.code, kept.expires)));
        }
        let mut backoff = Duration::from_secs(1);
        let mut retried_token = false;
        while !self.stop.load(Ordering::Relaxed) {
            self.set(|s| s.state = State::Connecting);
            let started = Instant::now();
            let wait = match self.session() {
                Ok(End::Stopped) => break,
                Ok(End::Forgotten) => {
                    if let Some(store) = &self.store {
                        let _ = store.clear();
                    }
                    self.token = None;
                    self.set(|s| {
                        *s = Status {
                            state: State::Stopped("This device was removed from the relay.".into()),
                            ..Status::default()
                        }
                    });
                    return;
                }
                Err(Fail::BadToken) if self.token.is_some() && !retried_token => {
                    // The relay forgot this device: register again (Claude apps
                    // paired with the old one have to pair again).
                    retried_token = true;
                    if let Some(store) = &self.store {
                        let _ = store.clear();
                    }
                    self.token = None;
                    self.show_code(None);
                    self.set(|s| s.notice = Some("The relay didn't know this device; registered it again.".into()));
                    continue;
                }
                Err(Fail::BadToken) => {
                    self.set(|s| s.state = State::Stopped("The relay refused this device.".into()));
                    return;
                }
                Err(Fail::Other(error, at_least)) => {
                    if started.elapsed() > Duration::from_secs(30) {
                        backoff = Duration::from_secs(1);
                    }
                    let wait = backoff.max(at_least);
                    backoff = (backoff * 2).min(MAX_BACKOFF);
                    let next = Instant::now() + wait;
                    self.set(|s| s.state = State::Retrying { error, next });
                    wait
                }
            };
            let until = Instant::now() + wait;
            while Instant::now() < until && !self.stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        self.set(|s| s.state = State::Stopped("Disconnected.".into()));
    }

    fn session(&mut self) -> Result<End, Fail> {
        let stream = self.dialer.dial(&self.relay).map_err(|e| Fail::Other(e, Duration::ZERO))?;
        let auth = self.token.as_ref().map(|t| format!("Bearer {t}"));
        let headers: Vec<(&str, &str)> = auth.iter().map(|a| ("Authorization", a.as_str())).collect();
        let mut ws = match ws::connect(stream, &self.relay.host_header(), &self.relay.path, &headers) {
            Ok(ws) => ws,
            Err(WsError::Http(401)) => return Err(Fail::BadToken),
            Err(WsError::Http(429)) => {
                return Err(Fail::Other(
                    "The relay is busy with new devices from this network; trying again later.".into(),
                    Duration::from_secs(10 * 60),
                ));
            }
            Err(e) => return Err(Fail::Other(e.to_string(), Duration::ZERO)),
        };
        self.dialer.ready(ws.get_mut());
        self.set(|s| s.state = State::Online);
        let mut last_ping = Instant::now();
        loop {
            if self.stop.load(Ordering::Relaxed) {
                let _ = ws.close(1000);
                return Ok(End::Stopped);
            }
            while let Ok(command) = self.commands.try_recv() {
                ws.send_text(&command.frame()).map_err(|e| Fail::Other(e.to_string(), Duration::ZERO))?;
                if command == Command::CancelPair {
                    self.show_code(None);
                }
            }
            if last_ping.elapsed() >= PING_EVERY {
                last_ping = Instant::now();
                ws.send_text(r#"{"t":"ping"}"#).map_err(|e| Fail::Other(e.to_string(), Duration::ZERO))?;
            }
            match ws.poll() {
                Ok(Some(Message::Text(text))) => {
                    let (reply, events) = handle_frame(&text, self.tools.as_mut(), SystemTime::now());
                    if let Some(reply) = reply {
                        ws.send_text(&reply).map_err(|e| Fail::Other(e.to_string(), Duration::ZERO))?;
                    }
                    for event in events {
                        self.apply(event);
                    }
                }
                Ok(Some(Message::Binary(_)) | None) => {}
                Err(WsError::Closed(Some(4001))) => return Ok(End::Forgotten),
                Err(WsError::Closed(Some(4000))) => {
                    return Err(Fail::Other(
                        "Another copy of Meadow Sculpt connected as this device.".into(),
                        Duration::from_secs(30),
                    ));
                }
                Err(e) => return Err(Fail::Other(e.to_string(), Duration::ZERO)),
            }
        }
    }

    /// Show `code` (or none), and keep it for when the app comes back.
    fn show_code(&mut self, code: Option<(String, SystemTime)>) {
        self.code_grants = self.status.lock().unwrap_or_else(|e| e.into_inner()).grants;
        if let Some(store) = &self.store {
            let kept = code.clone().map(|(code, expires)| SavedCode { code, expires, grants: self.code_grants });
            if let Err(e) = store.save_code(&self.relay, kept.as_ref()) {
                self.set(|s| s.notice = Some(format!("Couldn't keep the code: {e}")));
            }
        }
        self.set(|s| s.pairing = code);
    }

    /// How many Claude apps are paired now. One more than when the code was
    /// made means the code was used, also when that happened while offline.
    fn grants(&mut self, n: usize) {
        let used = n > self.code_grants;
        self.set(|s| s.grants = n);
        if used {
            self.show_code(None);
        }
        self.code_grants = self.code_grants.min(n);
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Registered { device, token } => {
                if let Some(store) = &self.store
                    && let Err(e) = store.save(&self.relay, &token)
                {
                    self.set(|s| s.notice = Some(format!("Couldn't save the device token: {e}")));
                }
                self.token = Some(token);
                self.set(|s| s.device = Some(device));
            }
            Event::Hello { device, grants } => {
                self.set(|s| s.device = Some(device));
                self.grants(grants);
            }
            Event::Pairing { code, expires_at } => self.show_code(code.zip(expires_at)),
            Event::Grants(n) => self.grants(n),
            Event::Call { tool } => self.set(|s| {
                s.calls += 1;
                s.last_call = Some(Instant::now());
                if tool.is_some() {
                    s.last_tool = tool;
                }
            }),
            Event::RelayError(e) => self.set(|s| s.notice = Some(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ws::mock::{Pipe, client_frames, frame};
    use oxy_mcp::ToolResult;
    use serde_json::{Value, json};

    /// Each dial hands out the next scripted pipe; a "server" thread plays the relay.
    struct PipeDialer {
        pipes: Arc<Mutex<Vec<Pipe>>>,
    }

    impl Dialer for PipeDialer {
        type Stream = Pipe;
        fn dial(&mut self, _relay: &RelayUrl) -> Result<Pipe, String> {
            let mut pipes = self.pipes.lock().unwrap();
            if pipes.is_empty() { Err("no network".into()) } else { Ok(pipes.remove(0)) }
        }
    }

    struct Tool;
    impl Tools for Tool {
        fn list(&self) -> Vec<Value> {
            vec![json!({"name": "scene_summary"})]
        }
        fn call(&mut self, name: &str, _args: &Value) -> ToolResult {
            ToolResult::ok(format!("ran {name}"))
        }
    }

    fn wait_for(mut f: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !f() {
            assert!(Instant::now() < deadline, "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Answer the client's upgrade request on `pipe`, then send `frames`.
    fn accept(pipe: &Pipe, frames: &[Value]) -> String {
        let mut request = String::new();
        wait_for(|| {
            request = String::from_utf8_lossy(&pipe.output.lock().unwrap()).into_owned();
            request.ends_with("\r\n\r\n")
        });
        let key = request.lines().find_map(|l| l.strip_prefix("Sec-WebSocket-Key: ")).unwrap().to_owned();
        pipe.output.lock().unwrap().clear();
        let mut bytes = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
            ws::accept_key(&key)
        )
        .into_bytes();
        for f in frames {
            bytes.extend(frame(true, 1, f.to_string().as_bytes()));
        }
        pipe.input.lock().unwrap().extend(bytes);
        request
    }

    fn sent(pipe: &Pipe) -> Vec<Value> {
        client_frames(&pipe.output.lock().unwrap())
            .into_iter()
            .filter(|(op, _)| *op == 1)
            .map(|(_, p)| serde_json::from_slice(&p).unwrap())
            .collect()
    }

    #[test]
    fn registers_saves_the_token_pairs_answers_calls_and_reconnects_with_it() {
        let dir = std::env::temp_dir().join(format!("oxy-connector-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = DeviceStore::in_dir(&dir);
        let relay = RelayUrl::parse("https://relay.test").unwrap();
        let (first, second) = (Pipe::default(), Pipe::default());
        let pipes = Arc::new(Mutex::new(vec![first.clone(), second.clone()]));
        let token = format!("msd_{}_{}", "1".repeat(32), "2".repeat(64));
        let connector = Connector::start(
            PipeDialer { pipes: Arc::clone(&pipes) },
            relay.clone(),
            Some(store.clone()),
            Box::new(Tool),
            Arc::new(|| {}),
        )
        .unwrap();

        // First connection: no token, so the relay registers the device.
        let request = accept(
            &first,
            &[
                json!({"t": "registered", "device": "1".repeat(32), "device_token": token}),
                json!({"t": "hello", "device": "1".repeat(32), "grants": 0}),
            ],
        );
        assert!(!request.contains("Authorization"), "{request}");
        assert!(request.starts_with("GET /device HTTP/1.1\r\nHost: relay.test\r\n"));
        wait_for(|| connector.status().state == State::Online && connector.status().device.is_some());
        assert_eq!(store.load(&relay), Some(token.clone()));

        connector.send(Command::Pair);
        wait_for(|| sent(&first).contains(&json!({"t": "pair"})));
        first.input.lock().unwrap().extend(frame(
            true,
            1,
            json!({"t": "pairing", "code": "ABCD-EFGH", "expires_in": 600}).to_string().as_bytes(),
        ));
        wait_for(|| connector.status().pairing.is_some_and(|(c, _)| c == "ABCD-EFGH"));
        // Claude paired and calls a tool.
        let call = json!({"t": "call", "cid": 5, "body": {"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": "scene_summary"}}});
        let mut bytes = frame(true, 1, json!({"t": "grants", "count": 1}).to_string().as_bytes());
        bytes.extend(frame(true, 1, call.to_string().as_bytes()));
        first.input.lock().unwrap().extend(bytes);
        wait_for(|| sent(&first).iter().any(|m| m["t"] == "reply"));
        let reply = sent(&first).into_iter().find(|m| m["t"] == "reply").unwrap();
        assert_eq!(reply["cid"], 5);
        assert_eq!(reply["body"]["id"], 9);
        assert_eq!(reply["body"]["result"]["content"][0]["text"], "ran scene_summary");
        let st = connector.status();
        assert_eq!((st.grants, st.calls, st.last_tool.as_deref()), (1, 1, Some("scene_summary")));
        assert!(st.pairing.is_none(), "the code was used");

        // The connection drops; the app reconnects with its saved token.
        *first.eof.lock().unwrap() = true;
        wait_for(|| matches!(connector.status().state, State::Retrying { .. }));
        let request = accept(&second, &[json!({"t": "hello", "device": "1".repeat(32), "grants": 1})]);
        assert!(request.contains(&format!("Authorization: Bearer {token}\r\n")), "{request}");
        wait_for(|| connector.status().state == State::Online);

        // Forget: the relay closes with 4001 and the saved token goes.
        connector.send(Command::Forget);
        wait_for(|| sent(&second).contains(&json!({"t": "forget"})));
        second.input.lock().unwrap().extend(frame(true, 8, &4001u16.to_be_bytes()));
        wait_for(|| matches!(connector.status().state, State::Stopped(_)));
        assert!(store.load(&relay).is_none());
        wait_for(|| connector.is_finished());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The user leaves for the browser to type the code: Android drops the
    /// connection, or closes the app altogether. The code stays until it is used.
    #[test]
    fn the_code_stays_through_a_lost_connection_and_a_restart_until_it_is_used() {
        let dir = std::env::temp_dir().join(format!("oxy-connector-code-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = DeviceStore::in_dir(&dir);
        let relay = RelayUrl::parse("https://relay.test").unwrap();
        store.save(&relay, &format!("msd_{}_{}", "5".repeat(32), "6".repeat(64))).unwrap();
        let hello = |grants: usize| json!({"t": "hello", "device": "5".repeat(32), "grants": grants});
        let start = |pipes: Vec<Pipe>| {
            let dialer = PipeDialer { pipes: Arc::new(Mutex::new(pipes)) };
            Connector::start(dialer, relay.clone(), Some(store.clone()), Box::new(Tool), Arc::new(|| {})).unwrap()
        };
        let shown = |c: &Connector| c.status().pairing.map(|(code, _)| code);

        let (first, second) = (Pipe::default(), Pipe::default());
        let connector = start(vec![first.clone(), second.clone()]);
        accept(&first, &[hello(1), json!({"t": "pairing", "code": "ABCD-EFGH", "expires_in": 600})]);
        wait_for(|| shown(&connector).as_deref() == Some("ABCD-EFGH"));
        *first.eof.lock().unwrap() = true;
        wait_for(|| matches!(connector.status().state, State::Retrying { .. }));
        assert_eq!(shown(&connector).as_deref(), Some("ABCD-EFGH"), "still shown while reconnecting");
        accept(&second, &[hello(1)]);
        wait_for(|| connector.status().state == State::Online);
        assert_eq!(shown(&connector).as_deref(), Some("ABCD-EFGH"), "and after");
        drop(connector);

        // Android closed the app. It opens again before the code was used, then after.
        let third = Pipe::default();
        let connector = start(vec![third.clone()]);
        wait_for(|| shown(&connector).as_deref() == Some("ABCD-EFGH"));
        accept(&third, &[hello(2)]);
        wait_for(|| connector.status().grants == 2);
        wait_for(|| shown(&connector).is_none());
        assert!(store.load_code(&relay, SystemTime::now()).is_none(), "used, so not kept");
        drop(connector);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_refused_token_registers_again_once() {
        let relay = RelayUrl::parse("https://relay.test").unwrap();
        let dir = std::env::temp_dir().join(format!("oxy-connector-refused-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = DeviceStore::in_dir(&dir);
        store.save(&relay, &format!("msd_{}_{}", "3".repeat(32), "4".repeat(64))).unwrap();
        let (first, second) = (Pipe::default(), Pipe::default());
        first.input.lock().unwrap().extend_from_slice(b"HTTP/1.1 401 Unauthorized\r\n\r\n");
        let pipes = Arc::new(Mutex::new(vec![first, second.clone()]));
        let connector =
            Connector::start(PipeDialer { pipes }, relay.clone(), Some(store.clone()), Box::new(Tool), Arc::new(|| {}))
                .unwrap();
        let request = accept(&second, &[json!({"t": "hello", "device": "x", "grants": 0})]);
        assert!(!request.contains("Authorization"));
        wait_for(|| connector.status().state == State::Online);
        assert!(connector.status().notice.unwrap().contains("registered it again"));
        drop(connector);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stopping_closes_the_socket_and_offline_retries_back_off() {
        let relay = RelayUrl::parse("https://relay.test").unwrap();
        let connector = Connector::start(
            PipeDialer { pipes: Arc::new(Mutex::new(Vec::new())) },
            relay,
            None,
            Box::new(Tool),
            Arc::new(|| {}),
        )
        .unwrap();
        wait_for(|| matches!(connector.status().state, State::Retrying { .. }));
        let State::Retrying { error, .. } = connector.status().state else { unreachable!() };
        assert_eq!(error, "no network");
        let t = Instant::now();
        drop(connector);
        assert!(t.elapsed() < Duration::from_secs(2), "stop doesn't wait out the backoff");
    }
}
