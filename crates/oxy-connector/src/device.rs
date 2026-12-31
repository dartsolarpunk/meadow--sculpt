//! The app's side of the relay protocol: the small JSON envelopes on the
//! WebSocket, and answering forwarded MCP requests through the app's tools.
//!
//! ```text
//! relay -> app  {"t":"registered","device":ID,"device_token":TOKEN}   first connection only
//!               {"t":"hello","device":ID,"grants":N,"protocol":1}
//!               {"t":"pairing","code":"ABCD-EFGH","expires_in":600}   (code null: cancelled)
//!               {"t":"grants","count":N}                             a Claude app paired or was removed
//!               {"t":"call","cid":N,"body":{JSON-RPC request}}
//!               {"t":"error","message":"..."}  {"t":"pong"}
//! app -> relay  {"t":"reply","cid":N,"body":{JSON-RPC response}}
//!               {"t":"pair"} {"t":"unpair"} {"t":"revoke"} {"t":"forget"} {"t":"ping"}
//! ```

use oxy_mcp::ToolResult;
use serde_json::{Value, json};
use std::time::{Duration, SystemTime};

/// What the remote connector may do in the app. The app implements it with
/// the same in-process tool layer as the Claude panel.
pub trait Tools: Send {
    /// Tool definitions in MCP's shape (`name`, `description`, `inputSchema`).
    fn list(&self) -> Vec<Value>;
    fn call(&mut self, name: &str, arguments: &Value) -> ToolResult;
}

/// What the user asked for from the app's UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Show a fresh pairing code.
    Pair,
    /// Stop showing the code (it stops working).
    CancelPair,
    /// End every Claude app's access now (the device stays registered).
    Revoke,
    /// Remove this device from the relay entirely.
    Forget,
}

impl Command {
    pub fn frame(self) -> String {
        let t = match self {
            Command::Pair => "pair",
            Command::CancelPair => "unpair",
            Command::Revoke => "revoke",
            Command::Forget => "forget",
        };
        json!({ "t": t }).to_string()
    }
}

/// Something the relay told us, for the app's status line.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A new device token to keep (first connection).
    Registered {
        device: String,
        token: String,
    },
    Hello {
        device: String,
        grants: usize,
    },
    Pairing {
        code: Option<String>,
        expires_at: Option<SystemTime>,
    },
    Grants(usize),
    /// A call from Claude came in (its tool name, for the activity line).
    Call {
        tool: Option<String>,
    },
    RelayError(String),
}

/// One frame from the relay: what to send back and what happened.
pub fn handle_frame(text: &str, tools: &mut dyn Tools, now: SystemTime) -> (Option<String>, Vec<Event>) {
    let Ok(msg) = serde_json::from_str::<Value>(text) else {
        return (None, vec![Event::RelayError("the relay sent something that isn't JSON".into())]);
    };
    match msg["t"].as_str().unwrap_or("") {
        "registered" => {
            let (Some(device), Some(token)) = (msg["device"].as_str(), msg["device_token"].as_str()) else {
                return (None, vec![Event::RelayError("registration without a token".into())]);
            };
            (None, vec![Event::Registered { device: device.to_owned(), token: token.to_owned() }])
        }
        "hello" => (
            None,
            vec![Event::Hello {
                device: msg["device"].as_str().unwrap_or("").to_owned(),
                grants: msg["grants"].as_u64().unwrap_or(0) as usize,
            }],
        ),
        "pairing" => {
            let code = msg["code"].as_str().map(str::to_owned);
            let expires_at =
                code.as_ref().and_then(|_| msg["expires_in"].as_u64()).map(|s| now + Duration::from_secs(s));
            (None, vec![Event::Pairing { code, expires_at }])
        }
        "grants" => (None, vec![Event::Grants(msg["count"].as_u64().unwrap_or(0) as usize)]),
        "call" => {
            let cid = msg["cid"].clone();
            let body = &msg["body"];
            let tool =
                (body["method"] == "tools/call").then(|| body["params"]["name"].as_str().unwrap_or("").to_owned());
            let reply = answer(body, tools);
            (Some(json!({ "t": "reply", "cid": cid, "body": reply }).to_string()), vec![Event::Call { tool }])
        }
        "error" => (None, vec![Event::RelayError(msg["message"].as_str().unwrap_or("relay error").to_owned())]),
        _ => (None, Vec::new()), // "pong" and anything newer than this app
    }
}

/// Answer one forwarded JSON-RPC request.
pub fn answer(request: &Value, tools: &mut dyn Tools) -> Value {
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let result = match request["method"].as_str().unwrap_or("") {
        "tools/list" => json!({ "tools": tools.list() }),
        "tools/call" => {
            let Some(name) = request["params"]["name"].as_str() else {
                return json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": "tools/call needs a name"}});
            };
            let args = match &request["params"]["arguments"] {
                Value::Null => json!({}),
                v => v.clone(),
            };
            if !args.is_object() {
                return json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": "arguments must be an object"}});
            }
            oxy_mcp::call_result(tools.call(name, &args))
        }
        "ping" => json!({}),
        other => {
            return json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("method not found: {other}")}});
        }
    };
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        calls: Vec<(String, Value)>,
    }

    impl Tools for Fake {
        fn list(&self) -> Vec<Value> {
            vec![json!({"name": "scene_summary", "inputSchema": {"type": "object"}})]
        }
        fn call(&mut self, name: &str, arguments: &Value) -> ToolResult {
            self.calls.push((name.to_owned(), arguments.clone()));
            if name == "view_snapshot" {
                ToolResult::with_image("snap", vec![1, 2, 3])
            } else {
                ToolResult::ok(format!("did {name}"))
            }
        }
    }

    #[test]
    fn calls_are_answered_with_mcp_results_and_the_relays_call_id() {
        let mut tools = Fake { calls: Vec::new() };
        let now = SystemTime::now();
        let frame = json!({"t": "call", "cid": 42, "body": {"jsonrpc": "2.0", "id": "x", "method": "tools/call", "params": {"name": "view_snapshot", "arguments": {"a": 1}}}});
        let (reply, events) = handle_frame(&frame.to_string(), &mut tools, now);
        let reply: Value = serde_json::from_str(&reply.unwrap()).unwrap();
        assert_eq!(reply["t"], "reply");
        assert_eq!(reply["cid"], 42);
        assert_eq!(reply["body"]["id"], "x");
        assert_eq!(reply["body"]["result"]["content"][0]["text"], "snap");
        assert_eq!(reply["body"]["result"]["content"][1]["type"], "image");
        assert_eq!(reply["body"]["result"]["content"][1]["data"], "AQID");
        assert_eq!(reply["body"]["result"]["isError"], false);
        assert_eq!(events, vec![Event::Call { tool: Some("view_snapshot".into()) }]);
        assert_eq!(tools.calls, vec![("view_snapshot".to_owned(), json!({"a": 1}))]);

        let list = json!({"t": "call", "cid": 1, "body": {"jsonrpc": "2.0", "id": 3, "method": "tools/list"}});
        let reply: Value = serde_json::from_str(&handle_frame(&list.to_string(), &mut tools, now).0.unwrap()).unwrap();
        assert_eq!(reply["body"]["result"]["tools"][0]["name"], "scene_summary");

        let bad = json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "x", "arguments": [1]}});
        assert_eq!(answer(&bad, &mut tools)["error"]["code"], -32602);
        let unknown = json!({"jsonrpc": "2.0", "id": 5, "method": "resources/list"});
        assert_eq!(answer(&unknown, &mut tools)["error"]["code"], -32601);
        assert_eq!(tools.calls.len(), 1, "bad calls never reach the tools");
    }

    #[test]
    fn relay_events_are_reported() {
        let mut tools = Fake { calls: Vec::new() };
        let now = SystemTime::now();
        let ev = |s: &str| handle_frame(s, &mut Fake { calls: Vec::new() }, now).1;
        assert_eq!(
            ev(r#"{"t":"registered","device":"d","device_token":"msd_x"}"#),
            vec![Event::Registered { device: "d".into(), token: "msd_x".into() }]
        );
        assert_eq!(
            ev(r#"{"t":"hello","device":"d","grants":2}"#),
            vec![Event::Hello { device: "d".into(), grants: 2 }]
        );
        assert_eq!(
            ev(r#"{"t":"pairing","code":"ABCD-EFGH","expires_in":600}"#),
            vec![Event::Pairing { code: Some("ABCD-EFGH".into()), expires_at: Some(now + Duration::from_secs(600)) }]
        );
        assert_eq!(
            ev(r#"{"t":"pairing","code":null,"expires_in":0}"#),
            vec![Event::Pairing { code: None, expires_at: None }]
        );
        assert_eq!(ev(r#"{"t":"grants","count":0}"#), vec![Event::Grants(0)]);
        assert_eq!(ev(r#"{"t":"pong"}"#), vec![]);
        assert!(matches!(ev("nope")[0], Event::RelayError(_)));
        assert!(handle_frame(r#"{"t":"future"}"#, &mut tools, now).0.is_none());
        assert_eq!(Command::Revoke.frame(), r#"{"t":"revoke"}"#);
    }
}
