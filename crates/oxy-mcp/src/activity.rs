//! The activity feed: what the app is doing, as a log an agent can follow
//! without seeing the screen (operations starting and finishing with their
//! results, undo steps, status messages, files, tool calls).
//!
//! The app pushes entries from the UI thread; `activity {since}` reads them
//! back from a cursor. Bursts of status messages (a slider being dragged)
//! fold into one entry.

use serde_json::{Value, json};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Entries kept; older ones fall off (a reader that falls behind sees `truncated`).
pub const CAPACITY: usize = 2048;
/// Status messages this close together replace each other.
const FOLD_WINDOW: Duration = Duration::from_millis(750);

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub seq: u64,
    /// Milliseconds since the log started (the app launched).
    pub at_ms: u64,
    pub kind: &'static str,
    pub text: String,
    pub data: Value,
}

impl Entry {
    fn to_json(&self) -> Value {
        let mut v = json!({"seq": self.seq, "at_ms": self.at_ms, "kind": self.kind, "text": self.text});
        if !self.data.is_null() {
            v["data"] = self.data.clone();
        }
        v
    }
}

#[derive(Debug)]
pub struct ActivityLog {
    entries: VecDeque<Entry>,
    next: u64,
    start: Instant,
    last_push: Option<Instant>,
}

impl Default for ActivityLog {
    fn default() -> Self {
        Self { entries: VecDeque::new(), next: 1, start: Instant::now(), last_push: None }
    }
}

impl ActivityLog {
    /// Add an entry; returns its sequence number.
    pub fn push(&mut self, kind: &'static str, text: impl Into<String>, data: Value) -> u64 {
        let now = Instant::now();
        let text = text.into();
        if kind == "status"
            && let Some(last) = self.entries.back_mut()
            && last.kind == "status"
            && self.last_push.is_some_and(|t| now.duration_since(t) < FOLD_WINDOW)
        {
            // Keep the sequence moving so a reader at the old cursor sees it.
            last.text = text;
            last.data = data;
            last.seq = self.next;
            last.at_ms = now.duration_since(self.start).as_millis() as u64;
            self.next += 1;
            self.last_push = Some(now);
            return last.seq;
        }
        let seq = self.next;
        self.next += 1;
        self.entries.push_back(Entry {
            seq,
            at_ms: now.duration_since(self.start).as_millis() as u64,
            kind,
            text,
            data,
        });
        while self.entries.len() > CAPACITY {
            self.entries.pop_front();
        }
        self.last_push = Some(now);
        seq
    }

    /// The newest sequence number (0 before anything happened).
    pub fn cursor(&self) -> u64 {
        self.next - 1
    }

    pub fn entries(&self) -> impl DoubleEndedIterator<Item = &Entry> {
        self.entries.iter()
    }

    /// Entries after `since` (oldest first, at most `limit`), or the latest
    /// `limit` when `since` is `None`. `cursor` is what to pass next time.
    pub fn since(&self, since: Option<u64>, limit: usize) -> Value {
        let limit = limit.max(1);
        let picked: Vec<&Entry> = match since {
            Some(s) => self.entries.iter().filter(|e| e.seq > s).take(limit).collect(),
            None => {
                let skip = self.entries.len().saturating_sub(limit);
                self.entries.iter().skip(skip).collect()
            }
        };
        let oldest = self.entries.front().map_or(self.next, |e| e.seq);
        let truncated = since.is_some_and(|s| s + 1 < oldest);
        let cursor = picked.last().map_or_else(|| since.unwrap_or(self.cursor()).min(self.cursor()), |e| e.seq);
        let more = picked.last().is_some_and(|e| e.seq < self.cursor());
        json!({
            "cursor": cursor,
            "entries": picked.iter().map(|e| e.to_json()).collect::<Vec<_>>(),
            "truncated": truncated,
            "more": more,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readers_follow_from_a_cursor_and_see_what_fell_off() {
        let mut log = ActivityLog::default();
        assert_eq!(log.since(None, 10)["cursor"], 0);
        log.push("operation_started", "Remesh", json!({"resolution": 128}));
        log.push("operation_finished", "Remeshed: 20480 triangles", json!({"seconds": 1.2}));
        let first = log.since(None, 10);
        assert_eq!(first["entries"].as_array().unwrap().len(), 2);
        assert_eq!(first["entries"][0]["data"]["resolution"], 128);
        let cursor = first["cursor"].as_u64().unwrap();
        assert_eq!(log.since(Some(cursor), 10)["entries"].as_array().unwrap().len(), 0);
        log.push("edit", "Clay stroke", Value::Null);
        let next = log.since(Some(cursor), 10);
        assert_eq!(next["entries"][0]["text"], "Clay stroke");
        assert_eq!(next["truncated"], false);
        for i in 0..CAPACITY + 10 {
            log.push("edit", format!("step {i}"), Value::Null);
        }
        let late = log.since(Some(cursor), 5);
        assert_eq!(late["truncated"], true);
        assert_eq!(late["more"], true);
        assert_eq!(late["entries"].as_array().unwrap().len(), 5);
    }

    #[test]
    fn status_bursts_fold_into_one_entry_with_a_new_sequence() {
        let mut log = ActivityLog::default();
        let a = log.push("status", "Size 40", Value::Null);
        let b = log.push("status", "Size 41", Value::Null);
        assert!(b > a);
        let all = log.since(Some(0), 10);
        assert_eq!(all["entries"].as_array().unwrap().len(), 1);
        assert_eq!(all["entries"][0]["text"], "Size 41");
        assert_eq!(log.since(Some(a), 10)["entries"][0]["text"], "Size 41");
    }
}
