//! The conversation and the tool-use loop.
//!
//! One user message runs [`run_turn`]: send the conversation, stream the
//! reply, run the tools Claude asks for through the [`ToolHost`] (the app's
//! own tool layer, so every edit is labelled and undoable), send the results
//! back, and repeat until Claude answers without a tool call, the user
//! stops it, or something fails. The history is append-only: turns go back
//! to the API exactly as they came.

use crate::api::{self, RequestConfig};
use crate::keystore::ApiKey;
use crate::sse::SseReader;
use crate::stream::{Accumulator, Delta, ToolCall};
use crate::{HttpResponse, Transport};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Tool rounds in one user turn before the loop gives up.
pub const MAX_TOOL_ROUNDS: usize = 40;
/// Tries for a request that failed with a retryable status or no connection.
const ATTEMPTS: u32 = 3;

/// What a tool call returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    pub text: String,
    pub image_png: Option<Vec<u8>>,
    pub is_error: bool,
}

impl ToolOutput {
    pub fn ok(text: impl Into<String>) -> Self {
        Self { text: text.into(), image_png: None, is_error: false }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self { text: text.into(), image_png: None, is_error: true }
    }
}

/// The app's side of the loop: its tools, run on its own thread.
pub trait ToolHost {
    /// Tool definitions in the Messages API's shape ([`api::api_tool`]).
    fn tools(&self) -> Vec<Value>;
    fn call(&mut self, name: &str, input: &Value) -> ToolOutput;
}

/// One picture, ready to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// `image/jpeg`, `image/png` or `image/webp`.
    pub media_type: &'static str,
    pub bytes: Vec<u8>,
    /// When it was in the clip it comes from, in milliseconds.
    pub at_ms: Option<u32>,
}

/// A picture the user attached, or a clip as still pictures: the Messages API
/// has image blocks and no video or audio ones.
#[derive(Debug, Clone, PartialEq)]
pub struct Attachment {
    pub name: String,
    /// The clip's length. `None`: a picture.
    pub clip_seconds: Option<f32>,
    pub pictures: Vec<Picture>,
}

/// One message from the user, with an optional viewport snapshot.
#[derive(Debug, Clone, Default)]
pub struct UserMessage {
    pub text: String,
    /// Reference pictures and clips, in the order they were attached.
    pub attached: Vec<Attachment>,
    pub image_png: Option<Vec<u8>>,
    /// Says what the image is and how its pixels map to the viewport.
    pub image_note: Option<String>,
}

/// What the panel shows as a turn runs.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatEvent {
    Delta(Delta),
    ToolRunning {
        id: String,
        name: String,
        input: Value,
    },
    ToolDone {
        id: String,
        name: String,
        text: String,
        is_error: bool,
        image: bool,
    },
    /// Waiting before trying the request again.
    Retrying {
        seconds: u64,
        reason: String,
    },
    /// Claude finished answering. `usage` sums the turn's requests.
    Finished {
        stop_reason: String,
        input_tokens: u64,
        output_tokens: u64,
    },
    /// Safety systems or Claude declined; the partial reply was discarded.
    Refused {
        category: Option<String>,
        explanation: Option<String>,
    },
    Error(String),
    /// The user pressed Stop.
    Stopped,
}

/// The messages sent on every request of this chat.
#[derive(Debug, Clone, Default)]
pub struct Conversation {
    pub messages: Vec<Value>,
}

impl Conversation {
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    fn push_user(&mut self, user: &UserMessage) {
        let mut content = Vec::new();
        for (i, a) in user.attached.iter().enumerate() {
            // File names are data: quoted, and cut so they can't run on.
            let name: String = a.name.chars().filter(|c| !c.is_control()).take(80).collect();
            let what = match a.clip_seconds {
                None => format!("Attached picture {}: {name:?}", i + 1),
                Some(s) => format!(
                    "Attached clip {}: {name:?}, {s:.1} s long, as {} still pictures with their times. Its sound is not included.",
                    i + 1,
                    a.pictures.len()
                ),
            };
            content.push(json!({"type": "text", "text": what}));
            for p in &a.pictures {
                if let Some(ms) = p.at_ms {
                    content.push(json!({"type": "text", "text": format!("At {:.1} s:", f64::from(ms) / 1000.0)}));
                }
                content.push(picture_block(p.media_type, &p.bytes));
            }
        }
        if let Some(png) = &user.image_png {
            content.push(image_block(png));
            if let Some(note) = &user.image_note {
                content.push(json!({"type": "text", "text": note}));
            }
        }
        content.push(json!({"type": "text", "text": user.text}));
        self.messages.push(json!({"role": "user", "content": content}));
    }

    /// After a stop or an error, answer any tool call that was left without
    /// a result, so the next request is valid. Nothing else is edited.
    fn close_open_turn(&mut self, reason: &str) {
        let Some(last) = self.messages.last() else { return };
        if last["role"] != "assistant" {
            return;
        }
        let open: Vec<Value> = last["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["type"] == "tool_use")
            .map(|b| json!({"type": "tool_result", "tool_use_id": b["id"], "is_error": true, "content": format!("Not run: {reason}")}))
            .collect();
        if !open.is_empty() {
            self.messages.push(json!({"role": "user", "content": open}));
        }
    }
}

fn image_block(png: &[u8]) -> Value {
    picture_block("image/png", png)
}

fn picture_block(media_type: &str, bytes: &[u8]) -> Value {
    json!({"type": "image", "source": {"type": "base64", "media_type": media_type, "data": crate::base64::encode(bytes)}})
}

fn tool_result(call_id: &str, out: &ToolOutput) -> Value {
    let mut content =
        vec![json!({"type": "text", "text": if out.text.is_empty() { "done" } else { out.text.as_str() }})];
    if let Some(png) = &out.image_png {
        content.push(image_block(png));
    }
    let mut block = json!({"type": "tool_result", "tool_use_id": call_id, "content": content});
    if out.is_error {
        block["is_error"] = json!(true);
    }
    block
}

fn run_call(call: &ToolCall, host: &mut dyn ToolHost, cancel: &AtomicBool) -> ToolOutput {
    if cancel.load(Ordering::Relaxed) {
        return ToolOutput::error("Not run: the user stopped Claude.");
    }
    match &call.input {
        // Arguments that were not valid JSON never reach the tool.
        Err(raw) => ToolOutput::error(json!({"INVALID_JSON": raw}).to_string()),
        Ok(input) => host.call(&call.name, input),
    }
}

/// Sleep in short slices so Stop still answers quickly.
fn wait(seconds: u64, cancel: &AtomicBool) -> bool {
    let end = std::time::Instant::now() + Duration::from_secs(seconds);
    while std::time::Instant::now() < end {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

fn send(
    transport: &dyn Transport,
    key: &ApiKey,
    cfg: &RequestConfig,
    body: &Value,
    sink: &mut dyn FnMut(ChatEvent),
    cancel: &AtomicBool,
) -> Result<Option<HttpResponse>, String> {
    let bytes = serde_json::to_vec(body).map_err(|e| e.to_string())?;
    let headers = api::headers(key, cfg);
    let mut attempt = 0;
    loop {
        attempt += 1;
        let (reason, retry_after) = match transport.post(api::MESSAGES_URL, &headers, bytes.clone()) {
            Ok(resp) if resp.status == 200 => return Ok(Some(resp)),
            Ok(mut resp) => {
                let mut text = String::new();
                let _ = std::io::Read::read_to_string(&mut std::io::Read::take(&mut resp.body, 64 * 1024), &mut text);
                let message = api::error_text(resp.status, &text);
                if !api::retryable(resp.status) || attempt >= ATTEMPTS {
                    return Err(message);
                }
                (message, resp.retry_after)
            }
            Err(e) => {
                if attempt >= ATTEMPTS {
                    return Err(format!("Couldn't reach the Claude API: {e}"));
                }
                (format!("Couldn't reach the Claude API: {e}"), None)
            }
        };
        let seconds = retry_after.unwrap_or(1 << attempt).clamp(1, 60);
        sink(ChatEvent::Retrying { seconds, reason });
        if !wait(seconds, cancel) {
            return Ok(None);
        }
    }
}

/// Where requests go and how: the transport, the user's key and the model settings.
pub struct Api<'a> {
    pub transport: &'a dyn Transport,
    pub key: &'a ApiKey,
    pub config: &'a RequestConfig,
}

/// Run one user message to the end. The events go to `sink` as they happen;
/// `conversation` grows by the turns that completed.
pub fn run_turn(
    api: &Api<'_>,
    conversation: &mut Conversation,
    user: UserMessage,
    host: &mut dyn ToolHost,
    sink: &mut dyn FnMut(ChatEvent),
    cancel: &AtomicBool,
) {
    // A turn stopped earlier may have left a call unanswered.
    let (transport, key, cfg) = (api.transport, api.key, api.config);
    conversation.close_open_turn("the user stopped Claude.");
    conversation.push_user(&user);
    let tools = host.tools();
    let (mut input_tokens, mut output_tokens) = (0u64, 0u64);
    for _ in 0..MAX_TOOL_ROUNDS {
        if cancel.load(Ordering::Relaxed) {
            conversation.close_open_turn("the user stopped Claude.");
            sink(ChatEvent::Stopped);
            return;
        }
        let body = api::build_request(cfg, &tools, &conversation.messages);
        let response = match send(transport, key, cfg, &body, sink, cancel) {
            Ok(Some(r)) => r,
            Ok(None) => {
                conversation.close_open_turn("the user stopped Claude.");
                sink(ChatEvent::Stopped);
                return;
            }
            Err(e) => {
                conversation.close_open_turn("the request failed.");
                sink(ChatEvent::Error(e));
                return;
            }
        };
        let mut reader = SseReader::new(std::io::BufReader::new(response.body));
        let mut acc = Accumulator::new();
        let mut failure = None;
        let mut stopped = false;
        loop {
            if cancel.load(Ordering::Relaxed) {
                stopped = true;
                break;
            }
            match reader.next_event() {
                Ok(Some(ev)) => match acc.on_event(&ev) {
                    Ok(deltas) => deltas.into_iter().for_each(|d| sink(ChatEvent::Delta(d))),
                    Err(e) => {
                        failure = Some(format!("The API stopped the reply: {e}"));
                        break;
                    }
                },
                Ok(None) => break,
                Err(e) => {
                    failure = Some(format!("The connection broke during the reply: {e}"));
                    break;
                }
            }
            if acc.is_done() {
                break;
            }
        }
        if stopped {
            // The partial reply is dropped: it may end inside a tool call.
            conversation.close_open_turn("the user stopped Claude.");
            sink(ChatEvent::Stopped);
            return;
        }
        if failure.is_none() && !acc.is_done() {
            failure = Some("The connection closed before the reply finished.".into());
        }
        if let Some(e) = failure {
            conversation.close_open_turn("the request failed.");
            sink(ChatEvent::Error(e));
            return;
        }
        let turn = acc.finish();
        input_tokens += turn.usage["input_tokens"].as_u64().unwrap_or(0)
            + turn.usage["cache_read_input_tokens"].as_u64().unwrap_or(0)
            + turn.usage["cache_creation_input_tokens"].as_u64().unwrap_or(0);
        output_tokens += turn.usage["output_tokens"].as_u64().unwrap_or(0);
        let stop = turn.stop_reason.clone().unwrap_or_default();
        match stop.as_str() {
            "refusal" => {
                // Discard the partial output; the user can rephrase.
                let details = turn.stop_details.unwrap_or(Value::Null);
                sink(ChatEvent::Refused {
                    category: details["category"].as_str().map(str::to_owned),
                    explanation: details["explanation"].as_str().map(str::to_owned),
                });
                return;
            }
            "tool_use" => {
                conversation.messages.push(json!({"role": "assistant", "content": turn.content}));
                let mut results = Vec::new();
                for call in &turn.tool_calls {
                    sink(ChatEvent::ToolRunning {
                        id: call.id.clone(),
                        name: call.name.clone(),
                        input: call.input.clone().unwrap_or(Value::Null),
                    });
                    let out = run_call(call, host, cancel);
                    sink(ChatEvent::ToolDone {
                        id: call.id.clone(),
                        name: call.name.clone(),
                        text: out.text.clone(),
                        is_error: out.is_error,
                        image: out.image_png.is_some(),
                    });
                    results.push(tool_result(&call.id, &out));
                }
                if results.is_empty() {
                    // Every call came before a fallback boundary and was
                    // dropped with it: the reply ends here (sending the
                    // conversation again would end on an assistant turn).
                    sink(ChatEvent::Finished { stop_reason: stop, input_tokens, output_tokens });
                    return;
                }
                conversation.messages.push(json!({"role": "user", "content": results}));
            }
            "pause_turn" => {
                conversation.messages.push(json!({"role": "assistant", "content": turn.content}));
            }
            _ => {
                if !turn.content.is_empty() {
                    conversation.messages.push(json!({"role": "assistant", "content": turn.content}));
                }
                // A reply cut off at max_tokens can end in a tool call that
                // never ran: answer it so the chat can go on.
                conversation.close_open_turn("the reply was cut off before this call finished.");
                sink(ChatEvent::Finished { stop_reason: stop, input_tokens, output_tokens });
                return;
            }
        }
    }
    conversation.close_open_turn("too many steps in one turn.");
    sink(ChatEvent::Error(format!("Stopped after {MAX_TOOL_ROUNDS} tool steps without a final answer.")));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::tests::{events, start};
    use std::sync::Mutex;

    /// Headers and body of one request.
    type Recorded = (Vec<(String, String)>, Value);

    /// Replays canned responses and records every request body.
    #[derive(Default)]
    struct Mock {
        replies: Mutex<Vec<(u16, String)>>,
        requests: Mutex<Vec<Recorded>>,
    }

    impl Mock {
        fn new(mut replies: Vec<(u16, String)>) -> Self {
            replies.reverse();
            Self { replies: Mutex::new(replies), requests: Mutex::default() }
        }
    }

    impl Transport for Mock {
        fn post(&self, url: &str, headers: &[(String, String)], body: Vec<u8>) -> Result<HttpResponse, String> {
            assert_eq!(url, api::MESSAGES_URL);
            self.requests.lock().unwrap().push((headers.to_vec(), serde_json::from_slice(&body).unwrap()));
            let (status, text) = self.replies.lock().unwrap().pop().ok_or("no more replies")?;
            Ok(HttpResponse { status, retry_after: Some(0), body: Box::new(std::io::Cursor::new(text.into_bytes())) })
        }
    }

    /// Counts calls; `undo` fails, the rest succeed.
    #[derive(Default)]
    struct Host {
        calls: Vec<(String, Value)>,
    }

    impl ToolHost for Host {
        fn tools(&self) -> Vec<Value> {
            vec![json!({"name": "add_primitive", "description": "", "input_schema": {"type": "object"}})]
        }

        fn call(&mut self, name: &str, input: &Value) -> ToolOutput {
            self.calls.push((name.to_owned(), input.clone()));
            if name == "undo" { ToolOutput::error("Nothing to undo") } else { ToolOutput::ok("Added Cube") }
        }
    }

    fn text_reply(text: &str) -> String {
        events(&[
            start("claude-opus-5-6"),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 5}}),
            json!({"type": "message_stop"}),
        ])
    }

    fn tool_reply(id: &str, name: &str, json_text: &str) -> String {
        events(&[
            start("claude-opus-5-6"),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": "", "signature": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "sig1"}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "content_block_start", "index": 1, "content_block": {"type": "tool_use", "id": id, "name": name, "input": {}}}),
            json!({"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": json_text}}),
            json!({"type": "content_block_stop", "index": 1}),
            json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}, "usage": {"output_tokens": 7}}),
            json!({"type": "message_stop"}),
        ])
    }

    fn key() -> ApiKey {
        ApiKey::new("sk-ant-api03-test-key-0000").unwrap()
    }

    fn run(mock: &Mock, host: &mut Host, convo: &mut Conversation, user: UserMessage) -> Vec<ChatEvent> {
        let mut seen = Vec::new();
        let cancel = AtomicBool::new(false);
        let (key, cfg) = (key(), RequestConfig::default());
        let api = Api { transport: mock, key: &key, config: &cfg };
        run_turn(&api, convo, user, host, &mut |e| seen.push(e), &cancel);
        seen
    }

    #[test]
    fn a_tool_call_runs_through_the_host_and_its_result_goes_back() {
        let mock = Mock::new(vec![
            (200, tool_reply("toolu_1", "add_primitive", r#"{"kind":"cube"}"#)),
            (200, text_reply("Added a cube.")),
        ]);
        let mut host = Host::default();
        let mut convo = Conversation::default();
        let seen = run(&mock, &mut host, &mut convo, UserMessage { text: "add a cube".into(), ..Default::default() });
        assert_eq!(host.calls, vec![("add_primitive".to_owned(), json!({"kind": "cube"}))]);
        assert!(
            seen.iter().any(|e| matches!(e, ChatEvent::ToolDone { text, is_error: false, .. } if text == "Added Cube"))
        );
        assert!(
            matches!(seen.last(), Some(ChatEvent::Finished { stop_reason, output_tokens: 12, .. }) if stop_reason == "end_turn")
        );
        // user, assistant(tool_use), user(tool_result), assistant(text)
        assert_eq!(convo.messages.len(), 4);
        let requests = mock.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        let second = &requests[1].1["messages"];
        // The thinking block went back unchanged, signature and all.
        assert_eq!(second[1]["content"][0]["signature"], "sig1");
        assert_eq!(second[2]["content"][0]["type"], "tool_result");
        assert_eq!(second[2]["content"][0]["tool_use_id"], "toolu_1");
        assert!(requests[0].0.iter().any(|(k, v)| k == "x-api-key" && v == "sk-ant-api03-test-key-0000"));
    }

    #[test]
    fn invalid_arguments_are_answered_with_an_error_and_never_run() {
        let mock = Mock::new(vec![
            (200, tool_reply("toolu_1", "add_primitive", r#"{"kind": "cu"#)),
            (200, text_reply("Sorry.")),
        ]);
        let mut host = Host::default();
        let mut convo = Conversation::default();
        run(&mock, &mut host, &mut convo, UserMessage { text: "x".into(), ..Default::default() });
        assert!(host.calls.is_empty());
        let result = &convo.messages[2]["content"][0];
        assert_eq!(result["is_error"], true);
        assert!(result["content"][0]["text"].as_str().unwrap().contains("INVALID_JSON"));
    }

    #[test]
    fn snapshots_go_first_in_the_user_message_and_tool_images_as_blocks() {
        let mock = Mock::new(vec![(200, text_reply("I see a sphere."))]);
        let mut host = Host::default();
        let mut convo = Conversation::default();
        let user = UserMessage {
            text: "what's here?".into(),
            image_png: Some(vec![1, 2, 3]),
            image_note: Some("viewport".into()),
            ..Default::default()
        };
        run(&mock, &mut host, &mut convo, user);
        let content = &convo.messages[0]["content"];
        assert_eq!(content[0]["type"], "image");
        assert_eq!(content[0]["source"]["data"], "AQID");
        assert_eq!(content[2]["text"], "what's here?");
        let block = tool_result("t", &ToolOutput { text: "png".into(), image_png: Some(vec![0]), is_error: false });
        assert_eq!(block["content"][1]["source"]["media_type"], "image/png");
    }

    #[test]
    fn attached_pictures_and_clips_go_as_image_blocks_with_what_they_are() {
        let mock = Mock::new(vec![(200, text_reply("A cat."))]);
        let mut convo = Conversation::default();
        let picture = |b: u8, at_ms| Picture { media_type: "image/jpeg", bytes: vec![b], at_ms };
        let user = UserMessage {
            text: "make this head".into(),
            attached: vec![
                Attachment { name: "cat\n.jpg".into(), clip_seconds: None, pictures: vec![picture(1, None)] },
                Attachment {
                    name: "turn.mp4".into(),
                    clip_seconds: Some(6.0),
                    pictures: vec![picture(2, Some(1500)), picture(3, Some(4500))],
                },
            ],
            ..Default::default()
        };
        run(&mock, &mut Host::default(), &mut convo, user);
        let content = convo.messages[0]["content"].as_array().unwrap();
        let kinds: Vec<&str> = content.iter().map(|b| b["type"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["text", "image", "text", "text", "image", "text", "image", "text"]);
        assert_eq!(content[0]["text"], "Attached picture 1: \"cat.jpg\"");
        assert!(content[2]["text"].as_str().unwrap().contains("6.0 s long, as 2 still pictures"));
        assert_eq!(content[3]["text"], "At 1.5 s:");
        assert_eq!(content[4]["source"]["media_type"], "image/jpeg");
        assert_eq!(content[7]["text"], "make this head");
    }

    #[test]
    fn http_errors_are_retried_then_reported_and_the_chat_stays_valid() {
        let err = r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#.to_owned();
        let mock = Mock::new(vec![(529, err.clone()), (200, text_reply("ok"))]);
        let mut host = Host::default();
        let mut convo = Conversation::default();
        let seen = run(&mock, &mut host, &mut convo, UserMessage { text: "hi".into(), ..Default::default() });
        assert!(matches!(seen[0], ChatEvent::Retrying { .. }));
        assert!(matches!(seen.last(), Some(ChatEvent::Finished { .. })));

        let auth = r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#;
        let mock = Mock::new(vec![(401, auth.to_owned())]);
        let seen = run(&mock, &mut host, &mut convo, UserMessage { text: "again".into(), ..Default::default() });
        assert!(matches!(seen.last(), Some(ChatEvent::Error(e)) if e.contains("Anthropic Console")));
    }

    #[test]
    fn a_refusal_discards_the_partial_reply() {
        let reply = events(&[
            start("claude-opus-5-6"),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": "Part"}}),
            json!({"type": "message_delta", "delta": {"stop_reason": "refusal", "stop_details": {"type": "refusal", "category": "cyber", "explanation": null}}}),
            json!({"type": "message_stop"}),
        ]);
        let mock = Mock::new(vec![(200, reply)]);
        let mut host = Host::default();
        let mut convo = Conversation::default();
        let seen = run(&mock, &mut host, &mut convo, UserMessage { text: "x".into(), ..Default::default() });
        assert!(matches!(seen.last(), Some(ChatEvent::Refused { category: Some(c), .. }) if c == "cyber"));
        assert_eq!(convo.messages.len(), 1);
    }

    #[test]
    fn stopping_before_a_request_answers_open_calls_and_sends_nothing() {
        let mock = Mock::new(vec![]);
        let mut host = Host::default();
        let mut convo = Conversation::default();
        convo.messages.push(json!({"role": "user", "content": "go"}));
        convo.messages.push(
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "t1", "name": "undo", "input": {}}]}),
        );
        let cancel = AtomicBool::new(true);
        let mut seen = Vec::new();
        let user = UserMessage { text: "stop".into(), ..Default::default() };
        let (key, cfg) = (key(), RequestConfig::default());
        let api = Api { transport: &mock, key: &key, config: &cfg };
        run_turn(&api, &mut convo, user, &mut host, &mut |e| seen.push(e), &cancel);
        assert_eq!(seen, vec![ChatEvent::Stopped]);
        assert!(mock.requests.lock().unwrap().is_empty());
        // The open call was answered before the new user text.
        assert_eq!(convo.messages[2]["content"][0]["tool_use_id"], "t1");
        assert_eq!(convo.messages[3]["content"][0]["text"], "stop");
        let close = Conversation {
            messages: vec![
                json!({"role": "assistant", "content": [{"type": "tool_use", "id": "t9", "name": "x", "input": {}}]}),
            ],
        };
        let mut close = close;
        close.close_open_turn("stopped");
        assert_eq!(close.messages[1]["content"][0]["tool_use_id"], "t9");
    }

    #[test]
    fn a_dropped_connection_is_an_error_not_a_finished_reply() {
        let cut = events(&[
            start("claude-opus-5-6"),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": "Hal"}}),
        ]);
        let mock = Mock::new(vec![(200, cut)]);
        let mut host = Host::default();
        let mut convo = Conversation::default();
        let seen = run(&mock, &mut host, &mut convo, UserMessage { text: "x".into(), ..Default::default() });
        assert!(matches!(seen.last(), Some(ChatEvent::Error(e)) if e.contains("closed")));
    }
}
