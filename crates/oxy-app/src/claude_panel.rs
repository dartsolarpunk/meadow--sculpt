//! The Claude panel (RFC 0092): chat with Claude, who drives the app through
//! the same tools as the local MCP server. Typed with the desktop keyboard or
//! the on-screen one (focusing the text box raises it on a tablet).
//!
//! Claude is off by default. Setup (in the panel) turns it on and saves the
//! user's own Anthropic API key on this device. "Share view with Claude"
//! sends a picture of the viewport with each message and lets Claude ask for
//! one; it is off at every launch and shows a badge on the viewport while on.

use crate::editor::Editor;
use egui::{Color32, RichText, Ui, pos2, vec2};
use oxy_claude::ChatEvent;
use oxy_claude::Effort;
use oxy_claude::stream::Delta;
use serde_json::Value;

/// What the panel asks the engine (`claude_host::tick`) to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Send(String),
    Stop,
    NewChat,
    SaveKey(String),
    ForgetKey,
    SavePrefs,
}

/// One row of the transcript.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    User { text: String, with_view: bool },
    Assistant { text: String },
    Thinking { summary: Option<String> },
    Tool { id: String, name: String, input: String, result: Option<(String, bool)>, image: bool },
    Notice { text: String, error: bool },
}

#[derive(Debug, Default)]
pub struct ClaudeState {
    pub open: bool,
    /// Claude may use the network (the user turned it on in Setup).
    pub enabled: bool,
    pub model: String,
    pub effort: Effort,
    /// Send viewport snapshots. Not saved: off at every launch.
    pub share_view: bool,
    pub input: String,
    pub transcript: Vec<Item>,
    pub running: bool,
    /// The saved key, masked (`sk-ant-…abcd`), when there is one.
    pub key_hint: Option<String>,
    pub key_entry: String,
    pub show_setup: bool,
    pub requests: Vec<Request>,
    /// Tokens used in this chat (input, output).
    pub usage: (u64, u64),
    /// The model answering right now (a fallback model after a refusal).
    pub answering_model: String,
    /// "Connect to Claude (remote)": the user's own Claude app drives the app.
    pub remote: RemoteState,
}

/// The remote connector's switch, settings and what the UI shows of it.
#[derive(Debug, Default)]
pub struct RemoteState {
    /// The switch. Off by default, saved, and forced off in automated runs.
    pub on: bool,
    /// The relay's address, e.g. `https://meadow-sculpt-relay.you.workers.dev`.
    pub relay_url: String,
    /// The section is open in the panel.
    pub show: bool,
    pub view: RemoteView,
    pub requests: Vec<RemoteRequest>,
    /// A canned view for screenshots (`MEADOW_DEMO_CLAUDE=remote`); never connects.
    pub demo: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteRequest {
    /// The switch or the address changed: save, and connect or disconnect.
    Changed,
    Pair,
    CancelPair,
    /// End every Claude app's access now.
    Revoke,
    /// Remove this device from the relay (pair again from scratch).
    Forget,
}

/// What the remote connector shows while it is still reaching the relay.
pub const SPINNING_UP: &str = "Spinning things up…";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum RemotePhase {
    #[default]
    Off,
    Connecting,
    Online,
    Retrying(String),
    /// Can't run: no network in this build, a bad address, an automated run…
    Unavailable(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteView {
    pub phase: RemotePhase,
    /// Claude apps paired with this device.
    pub grants: usize,
    /// The pairing code to show, and the seconds it has left.
    pub code: Option<(String, u64)>,
    pub calls: u64,
    pub last_tool: Option<String>,
    /// A Claude app called within the last minute.
    pub active: bool,
    pub notice: Option<String>,
    /// What to add in Claude: `https://…/mcp`.
    pub mcp_url: String,
}

impl RemoteView {
    /// Online with at least one paired Claude app.
    pub fn connected(&self) -> bool {
        self.phase == RemotePhase::Online && self.grants > 0
    }
}

impl ClaudeState {
    pub fn notice(&mut self, text: impl Into<String>, error: bool) {
        self.transcript.push(Item::Notice { text: text.into(), error });
    }

    /// Fold one streamed event into the transcript.
    pub fn apply(&mut self, event: ChatEvent) {
        match event {
            ChatEvent::Delta(Delta::Model(m)) => self.answering_model = m,
            ChatEvent::Delta(Delta::Text(t)) => match self.transcript.last_mut() {
                Some(Item::Assistant { text }) => text.push_str(&t),
                _ => self.transcript.push(Item::Assistant { text: t }),
            },
            ChatEvent::Delta(Delta::Thinking) => self.transcript.push(Item::Thinking { summary: None }),
            ChatEvent::Delta(Delta::ThinkingSummary(s)) => {
                if let Some(Item::Thinking { summary }) =
                    self.transcript.iter_mut().rev().find(|i| matches!(i, Item::Thinking { summary: None }))
                {
                    *summary = Some(s);
                }
            }
            ChatEvent::Delta(Delta::ToolStart { .. }) => {}
            ChatEvent::Delta(Delta::Fallback { from, to }) => {
                self.notice(format!("{from} declined part of this; {to} continued."), false);
            }
            ChatEvent::ToolRunning { id, name, input } => {
                self.transcript.push(Item::Tool { id, name, input: brief(&input), result: None, image: false });
            }
            ChatEvent::ToolDone { id, text, is_error, image, .. } => {
                if let Some(Item::Tool { result, image: img, .. }) =
                    self.transcript.iter_mut().rev().find(|i| matches!(i, Item::Tool { id: t, .. } if *t == id))
                {
                    *result = Some((first_lines(&text, 6), is_error));
                    *img = image;
                }
            }
            ChatEvent::Retrying { seconds, reason } => {
                self.notice(format!("{reason} Trying again in {seconds} s…"), false);
            }
            ChatEvent::Finished { stop_reason, input_tokens, output_tokens } => {
                self.usage.0 += input_tokens;
                self.usage.1 += output_tokens;
                if stop_reason == "max_tokens" {
                    self.notice("The reply hit its length limit.", false);
                }
            }
            ChatEvent::Refused { category, explanation } => {
                let mut text = "Claude declined this request".to_owned();
                if let Some(c) = category {
                    text.push_str(&format!(" ({c})"));
                }
                if let Some(e) = explanation {
                    text.push_str(&format!(": {e}"));
                }
                self.notice(format!("{text}. Try rephrasing it."), true);
            }
            ChatEvent::Error(e) => self.notice(e, true),
            ChatEvent::Stopped => self.notice("Stopped.", false),
        }
    }
}

fn brief(input: &Value) -> String {
    let text = if input.as_object().is_some_and(|o| o.is_empty()) { String::new() } else { input.to_string() };
    let mut short: String = text.chars().take(160).collect();
    if text.chars().count() > 160 {
        short.push('…');
    }
    short
}

fn first_lines(text: &str, n: usize) -> String {
    let mut out: String = text.lines().take(n).collect::<Vec<_>>().join("\n");
    if text.lines().count() > n {
        out.push_str("\n…");
    }
    out.chars().take(600).collect()
}

impl Editor {
    pub(crate) fn claude_open(&mut self) {
        self.claude.open = true;
        if !self.claude.enabled || self.claude.key_hint.is_none() {
            self.claude.show_setup = true;
        }
    }
}

/// The panel, the sharing badge and the working badge. Called every frame.
pub(crate) fn show(ctx: &egui::Context, ed: &mut Editor) {
    badges(ctx, ed);
    if !ed.claude.open {
        return;
    }
    let mut open = true;
    let height = crate::ui::tool_window_max_height(ctx, ed).max(260.0);
    let touch = ed.layout == crate::settings::UiLayout::Touch;
    egui::Window::new("Claude")
        .open(&mut open)
        .default_pos(crate::ui::tool_window_pos(ctx, ed))
        .default_width(360.0)
        .min_width(280.0)
        .default_height(if touch { height } else { height.min(620.0) })
        .max_height(height)
        .resizable(true)
        .show(ctx, |ui| panel(ui, ed));
    if !open {
        ed.claude.open = false;
    }
}

fn panel(ui: &mut Ui, ed: &mut Editor) {
    let touch = ed.layout == crate::settings::UiLayout::Touch;
    let c = &mut ed.claude;
    ui.horizontal_wrapped(|ui| {
        let label = if c.share_view { "● Sharing view" } else { "Share view with Claude" };
        let share = ui.toggle_value(&mut c.share_view, label).on_hover_text(
            "Send a picture of the viewport with each message, and let Claude look when it needs to. \
                 Pictures go to Anthropic with your messages. Off at every launch.",
        );
        if share.changed() && c.share_view {
            c.notice("Sharing the view: each message now includes a picture of the viewport.", false);
        }
        if ui.add_enabled(!c.running && !c.transcript.is_empty(), egui::Button::new("New chat")).clicked() {
            c.requests.push(Request::NewChat);
        }
        if ui.selectable_label(c.show_setup, "Setup").clicked() {
            c.show_setup = !c.show_setup;
        }
        let remote_label = if c.remote.view.connected() { "● Claude app" } else { "Claude app" };
        if ui
            .selectable_label(c.remote.show, remote_label)
            .on_hover_text("Connect to Claude (remote): control Meadow Sculpt from your own Claude app or Claude Code")
            .clicked()
        {
            c.remote.show = !c.remote.show;
        }
    });
    if c.show_setup {
        setup(ui, c);
        ui.separator();
    }
    if c.remote.show {
        remote_section(ui, &mut c.remote, touch);
        ui.separator();
    }
    // The transcript fills what the input row leaves.
    let input_height = if touch { 110.0 } else { 86.0 };
    let avail = (ui.available_height() - input_height).max(80.0);
    egui::ScrollArea::vertical().max_height(avail).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
        if c.transcript.is_empty() {
            ui.weak(
                "Ask Claude to do anything in the app: \"add a torus and drape a cloth over it\", \
                 \"smooth the left ear\", \"export the visible pieces as GLB\". Every change is an \
                 undo step labelled Claude.",
            );
        }
        for item in &c.transcript {
            transcript_row(ui, item);
        }
        if c.running {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(if c.answering_model.is_empty() {
                    "Claude is working…".to_owned()
                } else {
                    format!("{} is working…", c.answering_model)
                });
            });
        }
    });
    ui.separator();
    let edit = egui::TextEdit::multiline(&mut c.input)
        .hint_text(if c.share_view { "Message Claude (the view is shared)…" } else { "Message Claude…" })
        .desired_rows(if touch { 3 } else { 2 })
        .desired_width(f32::INFINITY);
    let response = ui.add(edit);
    // Enter sends, Shift+Enter is a new line (desktop keyboards).
    let enter = response.has_focus()
        && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift && !i.modifiers.command);
    ui.horizontal(|ui| {
        let size = vec2(if touch { 92.0 } else { 70.0 }, if touch { 40.0 } else { 24.0 });
        if c.running {
            if ui
                .add(egui::Button::new("Stop").min_size(size))
                .on_hover_text("Stop Claude after the current step")
                .clicked()
            {
                c.requests.push(Request::Stop);
            }
        } else {
            let can_send = !c.input.trim().is_empty();
            if (ui.add_enabled(can_send, egui::Button::new("Send").min_size(size)).clicked() || enter) && can_send {
                let text = std::mem::take(&mut c.input).trim().to_owned();
                c.requests.push(Request::Send(text));
            }
        }
        ui.add_enabled(false, egui::Button::new("Voice").min_size(size)).on_disabled_hover_text(
            "Voice isn't in this build yet: hands-free talk needs Android's speech services wired in (see RFC 0092). \
             You can use the keyboard's own dictation key meanwhile.",
        );
        if c.usage != (0, 0) {
            ui.weak(format!("{}k in · {}k out", c.usage.0 / 1000, c.usage.1 / 1000));
        }
    });
    if enter {
        // Drop the newline the Enter key typed.
        while c.input.ends_with('\n') {
            c.input.pop();
        }
    }
}

fn setup(ui: &mut Ui, c: &mut ClaudeState) {
    ui.label(RichText::new("Setup").strong());
    if !crate::claude_host::NETWORK_BUILT_IN {
        ui.colored_label(ui.visuals().warn_fg_color, "This build has no network access for Claude.");
    }
    let was = c.enabled;
    ui.checkbox(&mut c.enabled, "Let Claude use the internet (api.anthropic.com)").on_hover_text(
        "Off by default. When on, your messages, tool results and (only while sharing) viewport pictures \
         go to Anthropic's API with your own key. Nothing goes to Meadow Sculpt's servers.",
    );
    if was != c.enabled {
        c.requests.push(Request::SavePrefs);
    }
    ui.horizontal_wrapped(|ui| {
        ui.label("API key");
        match &c.key_hint {
            Some(hint) => {
                ui.monospace(hint);
                if ui.small_button("Remove").clicked() {
                    c.requests.push(Request::ForgetKey);
                }
            }
            None => {
                ui.add(
                    egui::TextEdit::singleline(&mut c.key_entry)
                        .password(true)
                        .hint_text("sk-ant-…")
                        .desired_width(170.0),
                );
                if ui.add_enabled(!c.key_entry.trim().is_empty(), egui::Button::new("Save")).clicked() {
                    c.requests.push(Request::SaveKey(std::mem::take(&mut c.key_entry)));
                }
            }
        }
    });
    ui.weak(
        "Use your own key from the Anthropic Console (platform.claude.com, API keys). It is stored only on this \
         device and billed to your Console account. Claude.ai subscriptions can't sign in to other apps.",
    );
    ui.horizontal(|ui| {
        ui.label("Model");
        let before = (c.model.clone(), c.effort);
        let label = oxy_claude::api::model_info(&c.model).map_or(c.model.clone(), |m| m.label.to_owned());
        egui::ComboBox::from_id_salt("claude_model").selected_text(label).show_ui(ui, |ui| {
            for m in oxy_claude::MODELS {
                ui.selectable_value(&mut c.model, m.id.to_owned(), m.label);
            }
        });
        egui::ComboBox::from_id_salt("claude_effort").selected_text(c.effort.label()).show_ui(ui, |ui| {
            for e in Effort::ALL {
                ui.selectable_value(&mut c.effort, e, e.label());
            }
        });
        if before != (c.model.clone(), c.effort) {
            c.requests.push(Request::SavePrefs);
        }
    });
}

/// "Connect to Claude (remote)": the switch, the relay address, the pairing
/// code, who is connected, and the ways to end it.
fn remote_section(ui: &mut Ui, r: &mut RemoteState, touch: bool) {
    ui.label(RichText::new("Connect to Claude (remote)").strong());
    if !crate::claude_remote::NETWORK_BUILT_IN {
        ui.colored_label(ui.visuals().warn_fg_color, "This build has no network access for the remote connector.");
    }
    let was = r.on;
    ui.checkbox(&mut r.on, "Let my Claude app control Meadow Sculpt").on_hover_text(
        "Off by default. When on, Meadow Sculpt connects out to the relay below (it never listens for \
         connections) so the Claude app you pair can use the same tools as this panel. Every change is an undo \
         step labelled Claude. Viewport pictures go only while Share view is on.",
    );
    ui.horizontal(|ui| {
        ui.label("Relay");
        let edit = ui.add(
            egui::TextEdit::singleline(&mut r.relay_url)
                .hint_text("https://meadow-sculpt-relay.you.workers.dev")
                .desired_width(if touch { 230.0 } else { 210.0 }),
        );
        if edit.lost_focus() {
            r.requests.push(RemoteRequest::Changed);
        }
    });
    if was != r.on {
        r.requests.push(RemoteRequest::Changed);
    }
    let v = r.view.clone();
    let (text, color) = match &v.phase {
        RemotePhase::Off => ("Off".to_owned(), ui.visuals().weak_text_color()),
        RemotePhase::Connecting => (SPINNING_UP.to_owned(), ui.visuals().text_color()),
        RemotePhase::Online if v.grants == 0 => {
            ("Online, no Claude app paired yet".to_owned(), ui.visuals().text_color())
        }
        RemotePhase::Online => (
            format!("Connected: {} Claude app{}", v.grants, if v.grants == 1 { "" } else { "s" }),
            Color32::from_rgb(110, 190, 120),
        ),
        RemotePhase::Retrying(e) => (format!("{e} Retrying…"), ui.visuals().warn_fg_color),
        RemotePhase::Unavailable(e) => (e.clone(), ui.visuals().warn_fg_color),
    };
    if v.phase == RemotePhase::Connecting {
        // Until the relay answers: the owner wants it to read as starting up, not stuck.
        ui.horizontal(|ui| {
            ui.spinner();
            ui.colored_label(color, text);
        });
    } else {
        ui.colored_label(color, text);
    }
    if let Some(n) = &v.notice {
        ui.weak(n);
    }
    if v.phase == RemotePhase::Online {
        match &v.code {
            Some((code, secs)) => {
                ui.horizontal(|ui| {
                    ui.label("Pairing code");
                    ui.label(RichText::new(code).monospace().size(if touch { 26.0 } else { 20.0 }).strong());
                    ui.weak(format!("{}:{:02} left", secs / 60, secs % 60));
                });
                if ui.small_button("Cancel code").clicked() {
                    r.requests.push(RemoteRequest::CancelPair);
                }
            }
            None => {
                if ui.button("Get pairing code").clicked() {
                    r.requests.push(RemoteRequest::Pair);
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(v.grants > 0, egui::Button::new("Disconnect all Claude apps"))
                .on_hover_text("Ends access for every paired Claude app at once. Pair again with a new code.")
                .clicked()
            {
                r.requests.push(RemoteRequest::Revoke);
            }
            if ui
                .small_button("Forget this device")
                .on_hover_text("Removes this device from the relay entirely and turns the switch off.")
                .clicked()
            {
                r.requests.push(RemoteRequest::Forget);
            }
        });
        if let Some(tool) = &v.last_tool {
            ui.weak(format!("{} call{} so far; last: {tool}", v.calls, if v.calls == 1 { "" } else { "s" }));
        }
    }
    if !v.mcp_url.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.weak("In Claude: Settings › Connectors › Add custom connector, URL");
            ui.monospace(&v.mcp_url);
        });
        ui.weak(format!("In Claude Code: claude mcp add --transport http meadow-sculpt {}", v.mcp_url));
    }
}

fn transcript_row(ui: &mut Ui, item: &Item) {
    let accent = ui.visuals().selection.bg_fill;
    match item {
        Item::User { text, with_view } => {
            egui::Frame::new()
                .fill(accent.gamma_multiply(0.25))
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(text);
                    if *with_view {
                        ui.weak("+ view snapshot");
                    }
                });
        }
        Item::Assistant { text } => {
            ui.label(text);
        }
        Item::Thinking { summary } => match summary {
            Some(s) => {
                egui::CollapsingHeader::new(RichText::new("Thought").weak()).id_salt(s.as_ptr()).show(ui, |ui| {
                    ui.weak(s);
                });
            }
            None => {
                ui.weak("Thinking…");
            }
        },
        Item::Tool { id, name, input, result, image } => {
            // Words and colour, not symbol glyphs (the interface font lacks some).
            let (suffix, color) = match result {
                None => (" …", ui.visuals().weak_text_color()),
                Some((_, false)) => ("", Color32::from_rgb(110, 190, 120)),
                Some((_, true)) => (" (failed)", ui.visuals().error_fg_color),
            };
            egui::CollapsingHeader::new(RichText::new(format!("{name}{suffix}")).monospace().color(color))
                .id_salt(id)
                .show(ui, |ui| {
                    if !input.is_empty() {
                        ui.monospace(input);
                    }
                    if let Some((text, _)) = result {
                        ui.weak(text);
                    }
                    if *image {
                        ui.weak("(sent a viewport picture)");
                    }
                });
        }
        Item::Notice { text, error } => {
            if *error {
                ui.colored_label(ui.visuals().error_fg_color, text);
            } else {
                ui.weak(text);
            }
        }
    }
    ui.add_space(2.0);
}

/// "Sharing view with Claude" while the switch is on, and "Claude is
/// working" while a turn runs with the panel closed: always visible on the
/// viewport, so the user knows.
fn badges(ctx: &egui::Context, ed: &mut Editor) {
    let c = &ed.claude;
    let remote = &c.remote.view;
    let remote_on = matches!(remote.phase, RemotePhase::Connecting | RemotePhase::Online | RemotePhase::Retrying(_));
    if !c.share_view && !(c.running && !c.open) && !remote_on {
        return;
    }
    // Bottom-right of the viewport: clear of the stroke bar, the axis gizmo,
    // status toasts (bottom centre) and the play bar when it shows.
    let [x, y, w, h] = ed.canvas_full;
    let ppp = ed.pixels_per_point.max(0.1);
    let play_bar = if ed.timeline.show_bar && !ed.timeline.collapsed { 64.0 } else { 0.0 };
    let corner = pos2((x + w) / ppp - 14.0, (y + h) / ppp - 14.0 - play_bar);
    let mut stop = false;
    let mut open = false;
    let mut disconnect = false;
    egui::Area::new(egui::Id::unique("claude_badges"))
        .fixed_pos(corner)
        .pivot(egui::Align2::RIGHT_BOTTOM)
        .order(egui::Order::Foreground)
        .interactable(true)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(Color32::from_black_alpha(190))
                .corner_radius(12)
                .inner_margin(egui::Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if c.share_view {
                            ui.label(RichText::new("●").color(Color32::from_rgb(235, 80, 70)));
                            ui.label(RichText::new("Sharing view with Claude").color(Color32::WHITE));
                        }
                        if remote.phase == RemotePhase::Connecting {
                            ui.spinner();
                            if ui.link(RichText::new(SPINNING_UP).color(Color32::WHITE)).clicked() {
                                open = true;
                            }
                        } else if remote_on {
                            let (dot, text) = match &remote.phase {
                                RemotePhase::Online if remote.active => {
                                    (Color32::from_rgb(110, 190, 120), "Claude app is working")
                                }
                                RemotePhase::Online if remote.grants > 0 => {
                                    (Color32::from_rgb(110, 190, 120), "Claude app connected")
                                }
                                RemotePhase::Online => {
                                    (Color32::from_rgb(200, 200, 200), "Remote Claude on, not paired")
                                }
                                _ => (Color32::from_rgb(230, 180, 70), "Remote Claude reconnecting"),
                            };
                            ui.label(RichText::new("●").color(dot));
                            if ui.link(RichText::new(text).color(Color32::WHITE)).clicked() {
                                open = true;
                            }
                            if remote.grants > 0
                                && ui
                                    .small_button("Disconnect")
                                    .on_hover_text("End every Claude app's access now")
                                    .clicked()
                            {
                                disconnect = true;
                            }
                        }
                        if c.running && !c.open {
                            ui.spinner();
                            if ui.link(RichText::new("Claude is working").color(Color32::WHITE)).clicked() {
                                open = true;
                            }
                            if ui.small_button("Stop").clicked() {
                                stop = true;
                            }
                        }
                    });
                });
        });
    if stop {
        ed.claude.requests.push(Request::Stop);
    }
    if disconnect {
        ed.claude.remote.requests.push(RemoteRequest::Revoke);
    }
    if open {
        ed.claude.open = true;
        if remote_on {
            ed.claude.remote.show = true;
        }
    }
}

/// A canned conversation for screenshots (`MEADOW_DEMO_CLAUDE` = chat, running,
/// closed (working with the panel shut), private (not sharing), setup, or
/// remote / pairing / connecting (Connect to Claude: paired, showing a code, or
/// still reaching the relay)): never sends anything.
pub(crate) fn demo(ed: &mut Editor, mode: &str) {
    use serde_json::json;
    let c = &mut ed.claude;
    if mode == "remote" || mode == "pairing" || mode == "connecting" {
        c.open = true;
        c.enabled = true;
        c.key_hint = Some("sk-ant-…demo".into());
        c.model = oxy_claude::DEFAULT_MODEL.into();
        let r = &mut c.remote;
        r.demo = true;
        r.on = true;
        r.show = true;
        r.relay_url = "https://meadow-sculpt-relay.example.workers.dev".into();
        r.view = RemoteView {
            phase: if mode == "connecting" { RemotePhase::Connecting } else { RemotePhase::Online },
            grants: if mode == "remote" { 1 } else { 0 },
            code: (mode == "pairing").then(|| ("K7QM-3XWP".to_owned(), 597)),
            calls: if mode == "remote" { 12 } else { 0 },
            last_tool: (mode == "remote").then(|| "run_command".to_owned()),
            active: mode == "remote",
            notice: None,
            mcp_url: "https://meadow-sculpt-relay.example.workers.dev/mcp".into(),
        };
        return;
    }
    c.open = mode != "closed";
    c.model = oxy_claude::DEFAULT_MODEL.into();
    c.key_hint = Some("sk-ant-…demo".into());
    c.enabled = true;
    c.share_view = mode != "private";
    c.show_setup = mode == "setup";
    if mode == "setup" {
        c.key_hint = None;
        c.enabled = false;
        c.share_view = false;
        return;
    }
    c.transcript.push(Item::User {
        text: "Add a torus above the sphere and drape a cloth over both".into(),
        with_view: c.share_view,
    });
    c.transcript.push(Item::Thinking { summary: Some("Read the scene, add the torus, then set up cloth.".into()) });
    for (id, name, input, result) in [
        ("t1", "scene_summary", json!({}), "1 tab, 1 piece (Sphere, 20480 triangles); no physics yet"),
        ("t2", "run_command", json!({"id": "AddTorus"}), "Added Torus (undo: Claude: Add torus)"),
        ("t3", "transform_piece", json!({"name": "Torus", "translate": [0, 1.4, 0]}), "Claude: Move Torus"),
        (
            "t4",
            "physics_bake",
            json!({"op": "bake"}),
            "Bake started in the background; activity and physics_get show its progress.",
        ),
    ] {
        c.transcript.push(Item::Tool {
            id: id.into(),
            name: name.into(),
            input: brief(&input),
            result: Some((result.into(), false)),
            image: false,
        });
    }
    c.transcript.push(Item::Assistant {
        text: "Added a torus 1.4 units above the sphere and started a cloth bake over both. It's baking now; \
               press play when it finishes, or undo any step (each is labelled Claude)."
            .into(),
    });
    c.input = "Make the cloth silk and rebake".into();
    c.running = mode == "running" || mode == "closed";
    c.usage = (18_400, 1_200);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn streamed_events_build_the_transcript() {
        let mut c = ClaudeState::default();
        c.apply(ChatEvent::Delta(Delta::Thinking));
        c.apply(ChatEvent::Delta(Delta::ThinkingSummary("plan".into())));
        c.apply(ChatEvent::Delta(Delta::Text("Hel".into())));
        c.apply(ChatEvent::Delta(Delta::Text("lo".into())));
        c.apply(ChatEvent::ToolRunning { id: "t".into(), name: "undo".into(), input: json!({}) });
        c.apply(ChatEvent::ToolDone {
            id: "t".into(),
            name: "undo".into(),
            text: "Undid".into(),
            is_error: false,
            image: false,
        });
        c.apply(ChatEvent::Finished { stop_reason: "end_turn".into(), input_tokens: 10, output_tokens: 3 });
        assert_eq!(c.transcript[0], Item::Thinking { summary: Some("plan".into()) });
        assert_eq!(c.transcript[1], Item::Assistant { text: "Hello".into() });
        assert!(matches!(&c.transcript[2], Item::Tool { result: Some((t, false)), .. } if t == "Undid"));
        assert_eq!(c.usage, (10, 3));
        c.apply(ChatEvent::Refused { category: Some("cyber".into()), explanation: None });
        assert!(matches!(c.transcript.last(), Some(Item::Notice { error: true, .. })));
    }

    #[test]
    fn connecting_to_the_relay_says_spinning_things_up_in_the_panel_and_on_the_viewport() {
        let mut ed = Editor::default();
        demo(&mut ed, "connecting");
        assert_eq!(ed.claude.remote.view.phase, RemotePhase::Connecting);
        ed.canvas_full = [0.0, 0.0, 1280.0, 800.0];
        ed.pixels_per_point = 1.0;
        // Whether a frame (the second: egui lays out new areas unseen first) shows the text.
        let shows_spinning_up = |ed: &mut Editor| {
            let ctx = egui::Context::default();
            let mut seen = false;
            for _ in 0..2 {
                let raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(raw, |ui| show(ui.ctx(), ed));
                out.textures_delta.clear();
                seen = out.shapes.iter().any(|s| match &s.shape {
                    egui::Shape::Text(t) => t.galley.text().contains(SPINNING_UP),
                    _ => false,
                });
            }
            seen
        };
        // The viewport badge, with the panel closed.
        ed.claude.open = false;
        assert!(shows_spinning_up(&mut ed), "the badge says it is spinning things up");
        // The panel's Claude app section.
        ed.claude.open = true;
        ed.claude.remote.show = true;
        assert!(shows_spinning_up(&mut ed), "the Claude app section says it is spinning things up");
        // Once the relay answers, neither does.
        ed.claude.remote.view.phase = RemotePhase::Online;
        assert!(!shows_spinning_up(&mut ed));
        ed.claude.open = false;
        assert!(!shows_spinning_up(&mut ed));
    }

    #[test]
    fn opening_without_a_key_shows_setup() {
        let mut ed = Editor::default();
        ed.claude_open();
        assert!(ed.claude.open && ed.claude.show_setup);
    }
}
