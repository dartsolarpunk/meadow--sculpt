//! Feed the activity log (`oxy_mcp::activity`) from what the editor does:
//! called once per frame, it compares the editor with what it saw last time
//! and records operations starting and finishing, undo steps, status
//! messages and tabs opening, closing or being saved. Agents read it with
//! the `activity` tool to follow along without a picture of the screen.

use crate::editor::Editor;
use oxy_mcp::activity::ActivityLog;
use serde_json::{Value, json};
use std::time::Instant;

/// The log plus what was seen last frame.
#[derive(Debug, Default)]
pub struct Activity {
    pub log: ActivityLog,
    status: String,
    /// Per tab: (id, undo revision, undo step count, path).
    docs: Vec<(u64, u64, usize, Option<std::path::PathBuf>)>,
    /// Running operations: (tab id, label, started).
    jobs: Vec<(u64, String, Instant)>,
    primed: bool,
}

impl Activity {
    pub fn push(&mut self, kind: &'static str, text: impl Into<String>, data: Value) {
        self.log.push(kind, text, data);
    }
}

/// Record what changed since the last call.
pub fn observe(ed: &mut Editor) {
    let mut a = std::mem::take(&mut ed.activity);
    if !a.primed {
        a.primed = true;
        a.status.clone_from(&ed.status);
        a.docs = snapshot_docs(ed);
        a.push("document", format!("Session started with {} tab(s)", ed.documents.len()), docs_json(ed));
    }
    // Operations (background jobs): started and finished.
    for doc in &ed.documents {
        if let Some(job) = &doc.job
            && !a.jobs.iter().any(|(id, label, _)| *id == doc.id && *label == job.label)
        {
            a.jobs.push((doc.id, job.label.clone(), job.started));
            a.log.push("operation_started", job.label.clone(), json!({"tab": doc.id}));
        }
    }
    let mut finished = Vec::new();
    a.jobs.retain(|(id, label, started)| {
        let running = ed.documents.iter().any(|d| d.id == *id && d.job.as_ref().is_some_and(|j| j.label == *label));
        if !running {
            finished.push((*id, label.clone(), started.elapsed().as_secs_f32()));
        }
        running
    });
    for (id, label, seconds) in finished {
        let failed = ed.status.contains("failed") || ed.status.starts_with("Could not");
        a.log.push(
            "operation_finished",
            format!("{label}: {}", ed.status),
            json!({"tab": id, "seconds": (seconds * 100.0).round() / 100.0, "ok": !failed, "result": ed.status}),
        );
    }
    // Undo history: steps recorded, undone or redone, per tab.
    let now = snapshot_docs(ed);
    for (id, revision, steps, path) in &now {
        let before = a.docs.iter().find(|(d, ..)| d == id);
        let Some(doc) = ed.documents.iter().find(|d| d.id == *id) else { continue };
        match before {
            None => {
                a.log.push("document", format!("Tab opened: {}", doc_name(doc)), json!({"tab": id, "path": path}));
            }
            Some((_, old_rev, old_steps, old_path)) => {
                if revision != old_rev {
                    let latest = doc.history.undo_labels().last().unwrap_or("").to_owned();
                    let (kind, text) = if steps > old_steps {
                        ("edit", latest.clone())
                    } else if steps < old_steps {
                        ("undo", format!("Undo (now at: {})", if latest.is_empty() { "start" } else { &latest }))
                    } else {
                        ("edit", latest.clone())
                    };
                    a.log.push(kind, text, json!({"tab": id, "steps": steps, "pieces": doc.scene.pieces.len()}));
                }
                if path != old_path && path.is_some() {
                    a.log.push("document", format!("Saved as {}", doc_name(doc)), json!({"tab": id, "path": path}));
                }
            }
        }
    }
    for (id, ..) in &a.docs {
        if !now.iter().any(|(d, ..)| d == id) {
            a.log.push("document", "Tab closed", json!({"tab": id}));
        }
    }
    a.docs = now;
    // The status line, when it changes (bursts fold into one entry).
    if ed.status != a.status {
        a.status.clone_from(&ed.status);
        if !ed.status.is_empty() {
            a.log.push("status", ed.status.clone(), Value::Null);
        }
    }
    ed.activity = a;
}

fn snapshot_docs(ed: &Editor) -> Vec<(u64, u64, usize, Option<std::path::PathBuf>)> {
    ed.documents.iter().map(|d| (d.id, d.history.revision(), d.history.undo_labels().count(), d.path.clone())).collect()
}

fn doc_name(doc: &crate::document::Document) -> String {
    doc.path
        .as_ref()
        .and_then(|p| p.file_name())
        .map_or_else(|| "Untitled".to_owned(), |n| n.to_string_lossy().into_owned())
}

fn docs_json(ed: &Editor) -> Value {
    json!(ed.documents.iter().map(|d| json!({"tab": d.id, "name": doc_name(d), "path": d.path})).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(ed: &Editor) -> Vec<(String, String)> {
        ed.activity.log.entries().map(|e| (e.kind.to_owned(), e.text.clone())).collect()
    }

    #[test]
    fn edits_undo_and_status_messages_reach_the_feed() {
        let mut ed = Editor::default();
        observe(&mut ed);
        assert_eq!(kinds(&ed)[0].0, "document");
        ed.add_primitive("cube");
        observe(&mut ed);
        let seen = kinds(&ed);
        assert!(seen.iter().any(|(k, t)| k == "edit" && t.contains("Cube")), "{seen:?}");
        ed.undo();
        observe(&mut ed);
        assert!(kinds(&ed).iter().any(|(k, _)| k == "undo"), "{:?}", kinds(&ed));
        ed.status = "Hello from a test".into();
        observe(&mut ed);
        assert!(kinds(&ed).iter().any(|(k, t)| k == "status" && t == "Hello from a test"));
    }

    #[test]
    fn a_background_operation_is_reported_when_it_starts_and_finishes() {
        let mut ed = Editor::default();
        observe(&mut ed);
        ed.remesh_active();
        assert!(ed.job.is_some(), "remesh should run in the background");
        observe(&mut ed);
        assert!(kinds(&ed).iter().any(|(k, _)| k == "operation_started"));
        let deadline = Instant::now() + std::time::Duration::from_secs(60);
        while ed.job.is_some() && Instant::now() < deadline {
            ed.poll_job();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        observe(&mut ed);
        let finished: Vec<_> = ed.activity.log.entries().filter(|e| e.kind == "operation_finished").collect();
        assert_eq!(finished.len(), 1);
        assert!(finished[0].data["seconds"].as_f64().is_some());
    }
}
