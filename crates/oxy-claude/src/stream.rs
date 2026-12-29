//! Builds one assistant message from the stream's events, and reports what
//! the panel should show as they arrive.
//!
//! Every content block is kept as the API sent it (thinking blocks with their
//! signatures, `fallback` blocks, block types this client doesn't know), so
//! the next request echoes the turn back unchanged, as the API requires.

use crate::sse::SseEvent;
use serde_json::{Value, json};

/// What the panel shows while a reply streams.
#[derive(Debug, Clone, PartialEq)]
pub enum Delta {
    /// The model that is answering (a fallback model after a refusal).
    Model(String),
    Text(String),
    /// Claude started thinking (the summary arrives at the block's end).
    Thinking,
    ThinkingSummary(String),
    /// A tool call began; its arguments are still streaming.
    ToolStart {
        id: String,
        name: String,
    },
    /// A safety fallback switched models mid-reply.
    Fallback {
        from: String,
        to: String,
    },
}

/// A tool call Claude asked for in a finished turn.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// The parsed arguments, or the raw text when it was not valid JSON.
    pub input: Result<Value, String>,
}

/// The finished assistant turn.
#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    /// The content to append to the conversation, exactly as echoed back.
    pub content: Vec<Value>,
    pub stop_reason: Option<String>,
    pub stop_details: Option<Value>,
    pub model: String,
    /// Calls to run (only those after the last fallback boundary).
    pub tool_calls: Vec<ToolCall>,
    pub usage: Value,
}

impl Turn {
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("")
    }
}

#[derive(Default)]
pub struct Accumulator {
    blocks: Vec<Value>,
    /// Raw `input_json_delta` text per block index.
    partial_json: Vec<Option<String>>,
    stop_reason: Option<String>,
    stop_details: Option<Value>,
    model: String,
    usage: Value,
    done: bool,
}

impl Accumulator {
    pub fn new() -> Self {
        Self { usage: json!({}), ..Self::default() }
    }

    /// Whether `message_stop` arrived.
    pub fn is_done(&self) -> bool {
        self.done
    }

    /// Apply one event. `Err` is an `error` event from the server.
    pub fn on_event(&mut self, ev: &SseEvent) -> Result<Vec<Delta>, String> {
        let Ok(data) = serde_json::from_str::<Value>(&ev.data) else {
            return Ok(Vec::new());
        };
        let kind = data["type"].as_str().unwrap_or(ev.event.as_str()).to_owned();
        let mut out = Vec::new();
        match kind.as_str() {
            "message_start" => {
                let message = &data["message"];
                self.model = message["model"].as_str().unwrap_or_default().to_owned();
                self.usage = message["usage"].clone();
                out.push(Delta::Model(self.model.clone()));
            }
            "content_block_start" => {
                let index = data["index"].as_u64().unwrap_or(self.blocks.len() as u64) as usize;
                let block = data["content_block"].clone();
                match block["type"].as_str() {
                    Some("thinking") => out.push(Delta::Thinking),
                    Some("tool_use") => out.push(Delta::ToolStart {
                        id: block["id"].as_str().unwrap_or_default().to_owned(),
                        name: block["name"].as_str().unwrap_or_default().to_owned(),
                    }),
                    Some("fallback") => out.push(Delta::Fallback {
                        from: block["from"]["model"].as_str().unwrap_or_default().to_owned(),
                        to: block["to"]["model"].as_str().unwrap_or_default().to_owned(),
                    }),
                    Some("text") => {
                        if let Some(t) = block["text"].as_str().filter(|t| !t.is_empty()) {
                            out.push(Delta::Text(t.to_owned()));
                        }
                    }
                    _ => {}
                }
                if self.blocks.len() <= index {
                    self.blocks.resize(index + 1, Value::Null);
                    self.partial_json.resize(index + 1, None);
                }
                self.blocks[index] = block;
            }
            "content_block_delta" => {
                let index = data["index"].as_u64().unwrap_or(0) as usize;
                let delta = &data["delta"];
                let Some(block) = self.blocks.get_mut(index) else { return Ok(out) };
                match delta["type"].as_str() {
                    Some("text_delta") => {
                        let piece = delta["text"].as_str().unwrap_or_default();
                        append(block, "text", piece);
                        out.push(Delta::Text(piece.to_owned()));
                    }
                    Some("thinking_delta") => append(block, "thinking", delta["thinking"].as_str().unwrap_or_default()),
                    Some("signature_delta") => {
                        append(block, "signature", delta["signature"].as_str().unwrap_or_default());
                    }
                    Some("input_json_delta") => {
                        let piece = delta["partial_json"].as_str().unwrap_or_default();
                        self.partial_json[index].get_or_insert_with(String::new).push_str(piece);
                    }
                    Some("citations_delta") => {
                        if let Some(list) = block.get_mut("citations").and_then(Value::as_array_mut) {
                            list.push(delta["citation"].clone());
                        } else {
                            block["citations"] = json!([delta["citation"].clone()]);
                        }
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {
                let index = data["index"].as_u64().unwrap_or(0) as usize;
                if let Some(block) = self.blocks.get(index)
                    && block["type"] == "thinking"
                    && let Some(summary) = block["thinking"].as_str().filter(|s| !s.is_empty())
                {
                    out.push(Delta::ThinkingSummary(summary.to_owned()));
                }
            }
            "message_delta" => {
                if let Some(reason) = data["delta"]["stop_reason"].as_str() {
                    self.stop_reason = Some(reason.to_owned());
                }
                if !data["delta"]["stop_details"].is_null() {
                    self.stop_details = Some(data["delta"]["stop_details"].clone());
                }
                if let Some(usage) = data["usage"].as_object() {
                    for (k, v) in usage {
                        self.usage[k] = v.clone();
                    }
                }
            }
            "message_stop" => self.done = true,
            "error" => {
                let e = &data["error"];
                return Err(format!(
                    "{}: {}",
                    e["type"].as_str().unwrap_or("error"),
                    e["message"].as_str().unwrap_or("the stream reported an error")
                ));
            }
            _ => {}
        }
        Ok(out)
    }

    /// The finished turn. Tool inputs are parsed strictly; a call whose
    /// arguments are not valid JSON is kept with the raw text (and `{}` in
    /// the echoed block) so the loop can answer it with an error result.
    pub fn finish(mut self) -> Turn {
        let mut calls = Vec::new();
        for (i, block) in self.blocks.iter_mut().enumerate() {
            if block["type"] != "tool_use" {
                continue;
            }
            let raw = self.partial_json.get(i).cloned().flatten();
            let input = match raw {
                None => Ok(block["input"].clone()),
                Some(text) if text.trim().is_empty() => Ok(json!({})),
                Some(text) => match serde_json::from_str::<Value>(&text) {
                    Ok(v) if v.is_object() => Ok(v),
                    _ => Err(text),
                },
            };
            block["input"] = input.clone().unwrap_or_else(|_| json!({}));
            calls.push((
                i,
                ToolCall {
                    id: block["id"].as_str().unwrap_or_default().to_owned(),
                    name: block["name"].as_str().unwrap_or_default().to_owned(),
                    input,
                },
            ));
        }
        // A safety fallback mid-reply: what the declining model produced
        // before the last `fallback` block is not part of the answer. Its
        // thinking and tool calls are dropped (text stays; this client uses no
        // server tools, so there are no paired server blocks to keep), the block itself
        // stays where it was, and only later tool calls run.
        let boundary = self.blocks.iter().rposition(|b| b["type"] == "fallback");
        let mut content = Vec::new();
        for (i, block) in self.blocks.into_iter().enumerate() {
            if block.is_null() {
                continue;
            }
            let kind = block["type"].as_str().unwrap_or_default();
            if kind == "text" && block["text"].as_str().is_none_or(str::is_empty) {
                // The API rejects empty text blocks in a request.
                continue;
            }
            if boundary.is_some_and(|b| i < b) && kind != "text" {
                continue;
            }
            content.push(block);
        }
        let tool_calls = calls.into_iter().filter(|(i, _)| boundary.is_none_or(|b| *i > b)).map(|(_, c)| c).collect();
        Turn {
            content,
            stop_reason: self.stop_reason,
            stop_details: self.stop_details,
            model: self.model,
            tool_calls,
            usage: self.usage,
        }
    }
}

fn append(block: &mut Value, field: &str, piece: &str) {
    let mut s = block[field].as_str().unwrap_or_default().to_owned();
    s.push_str(piece);
    block[field] = Value::String(s);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Server-sent events for a test stream, one JSON object per event.
    pub fn events(data: &[Value]) -> String {
        let mut s = String::new();
        for d in data {
            s.push_str(&format!("event: {}\ndata: {}\n\n", d["type"].as_str().unwrap(), d));
        }
        s
    }

    pub fn start(model: &str) -> Value {
        json!({"type": "message_start", "message": {"id": "msg_1", "model": model, "role": "assistant", "content": [], "usage": {"input_tokens": 10, "output_tokens": 1}}})
    }

    fn feed(acc: &mut Accumulator, data: &[Value]) -> Vec<Delta> {
        let text = events(data);
        let mut r = crate::sse::SseReader::new(text.as_bytes());
        let mut out = Vec::new();
        while let Some(ev) = r.next_event().unwrap() {
            out.extend(acc.on_event(&ev).unwrap());
        }
        out
    }

    #[test]
    fn text_thinking_and_tool_calls_accumulate_and_echo_back() {
        let mut acc = Accumulator::new();
        let deltas = feed(
            &mut acc,
            &[
                start("claude-opus-5-6"),
                json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": "", "signature": ""}}),
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "Plan."}}),
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "sig"}}),
                json!({"type": "content_block_stop", "index": 0}),
                json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}),
                json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "Adding "}}),
                json!({"type": "content_block_delta", "index": 1, "delta": {"type": "text_delta", "text": "a cube."}}),
                json!({"type": "content_block_stop", "index": 1}),
                json!({"type": "content_block_start", "index": 2, "content_block": {"type": "tool_use", "id": "toolu_1", "name": "add_primitive", "input": {}}}),
                json!({"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": "{\"kind\": "}}),
                json!({"type": "content_block_delta", "index": 2, "delta": {"type": "input_json_delta", "partial_json": "\"cube\"}"}}),
                json!({"type": "content_block_stop", "index": 2}),
                json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}, "usage": {"output_tokens": 42}}),
                json!({"type": "message_stop"}),
            ],
        );
        assert!(deltas.contains(&Delta::Thinking));
        assert!(deltas.contains(&Delta::ThinkingSummary("Plan.".into())));
        assert!(deltas.contains(&Delta::ToolStart { id: "toolu_1".into(), name: "add_primitive".into() }));
        assert!(acc.is_done());
        let turn = acc.finish();
        assert_eq!(turn.text(), "Adding a cube.");
        assert_eq!(turn.stop_reason.as_deref(), Some("tool_use"));
        assert_eq!(turn.usage["output_tokens"], 42);
        assert_eq!(turn.content[0]["signature"], "sig");
        assert_eq!(turn.content[2]["input"]["kind"], "cube");
        assert_eq!(turn.tool_calls.len(), 1);
        assert_eq!(turn.tool_calls[0].input.as_ref().unwrap()["kind"], "cube");
    }

    #[test]
    fn invalid_tool_json_is_kept_raw_and_echoed_as_an_empty_object() {
        let mut acc = Accumulator::new();
        feed(
            &mut acc,
            &[
                start("claude-opus-5-6"),
                json!({"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": "toolu_2", "name": "stroke", "input": {}}}),
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": "{\"points\": [[1,2"}}),
                json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}}),
            ],
        );
        let turn = acc.finish();
        assert_eq!(turn.tool_calls[0].input, Err("{\"points\": [[1,2".into()));
        assert_eq!(turn.content[0]["input"], json!({}));
    }

    #[test]
    fn a_mid_reply_fallback_drops_the_declined_thinking_and_calls() {
        let mut acc = Accumulator::new();
        let deltas = feed(
            &mut acc,
            &[
                start("claude-opus-5-6"),
                json!({"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": "x", "signature": "s"}}),
                json!({"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": "Part"}}),
                json!({"type": "content_block_start", "index": 2, "content_block": {"type": "tool_use", "id": "toolu_old", "name": "undo", "input": {}}}),
                json!({"type": "content_block_start", "index": 3, "content_block": {"type": "fallback", "from": {"model": "claude-opus-5-6"}, "to": {"model": "claude-opus-4-8"}}}),
                json!({"type": "content_block_start", "index": 4, "content_block": {"type": "tool_use", "id": "toolu_new", "name": "redo", "input": {}}}),
                json!({"type": "message_delta", "delta": {"stop_reason": "tool_use"}}),
            ],
        );
        assert!(deltas.contains(&Delta::Fallback { from: "claude-opus-5-6".into(), to: "claude-opus-4-8".into() }));
        let turn = acc.finish();
        let kinds: Vec<_> = turn.content.iter().map(|b| b["type"].as_str().unwrap().to_owned()).collect();
        assert_eq!(kinds, ["text", "fallback", "tool_use"]);
        assert_eq!(turn.tool_calls.len(), 1);
        assert_eq!(turn.tool_calls[0].id, "toolu_new");
    }

    #[test]
    fn a_stream_error_event_is_reported() {
        let mut acc = Accumulator::new();
        let ev = SseEvent {
            event: "error".into(),
            data: json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}).to_string(),
        };
        assert_eq!(acc.on_event(&ev), Err("overloaded_error: Overloaded".into()));
    }
}
