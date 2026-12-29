//! A stand-in for the app in the end-to-end test (`relay/test/e2e.mjs`):
//! connects to a relay with the real connector and network code, asks for a
//! pairing code, and answers Claude's calls with the headless sculpting
//! session (the same tools the CLI serves).
//!
//! ```text
//! cargo run -p oxy-connector --features network --example fake_device -- http://127.0.0.1:8787 /tmp/state
//! ```
//!
//! With `MEADOW_E2E_CA=<pem>` it also trusts that certificate authority (for a
//! local relay served over https with a test certificate).
//!
//! Prints `PAIRING <code>`, `GRANTS <n>`, `CALL <tool>`, `STATE <state>` lines
//! on stdout. Reads `pair`, `revoke` and `quit` lines on stdin.

use oxy_connector::{Command, DeviceStore, RelayUrl, State, Tools};
use oxy_mcp::{HeadlessSession, Host, ToolResult};
use serde_json::Value;
use std::io::BufRead;
use std::sync::Arc;
use std::time::Duration;

struct Headless(HeadlessSession);

impl Tools for Headless {
    fn list(&self) -> Vec<Value> {
        oxy_mcp::tool_defs()
    }
    fn call(&mut self, name: &str, arguments: &Value) -> ToolResult {
        self.0.call_tool(name, arguments)
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let relay = RelayUrl::parse(&args.next().unwrap_or_else(|| "http://127.0.0.1:8787".into())).expect("relay URL");
    let store = args.next().map(|dir| DeviceStore::in_dir(std::path::Path::new(&dir)));
    let tools = Box::new(Headless(HeadlessSession::new()));
    let connector = match std::env::var_os("MEADOW_E2E_CA") {
        Some(ca) => {
            let dialer = oxy_connector::net::NetDialer::with_extra_root_pem(std::path::Path::new(&ca)).expect("CA");
            oxy_connector::Connector::start(dialer, relay, store, tools, Arc::new(|| {}))
        }
        None => oxy_connector::connect(relay, store, tools, Arc::new(|| {})),
    }
    .expect("start");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let mut last = connector.status();
    let mut asked = false;
    loop {
        let st = connector.status();
        if st.state != last.state {
            println!("STATE {:?}", st.state);
        }
        if st.state == State::Online && !asked {
            asked = true;
            connector.send(Command::Pair);
        }
        if st.pairing != last.pairing
            && let Some((code, _)) = &st.pairing
        {
            println!("PAIRING {code}");
        }
        if st.grants != last.grants {
            println!("GRANTS {}", st.grants);
        }
        if st.calls != last.calls {
            println!("CALL {}", st.last_tool.clone().unwrap_or_default());
        }
        if let State::Stopped(why) = &st.state {
            println!("STOPPED {why}");
            return;
        }
        last = st;
        match rx.try_recv().as_deref() {
            Ok("pair") => connector.send(Command::Pair),
            Ok("revoke") => connector.send(Command::Revoke),
            Ok("forget") => connector.send(Command::Forget),
            Ok("quit") => return,
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
