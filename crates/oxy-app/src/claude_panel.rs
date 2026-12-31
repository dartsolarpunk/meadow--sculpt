//! The Claude panel (RFC 0092): chat with Claude, who drives the app through
//! the same tools as the local MCP server. Typed with the desktop keyboard or
//! the on-screen one (focusing the text box raises it on a tablet).
//!
//! Claude is off by default. Setup (in the panel) turns it on and saves the
//! user's own Anthropic API key on this device. "Let Claude see the model"
//! sends a picture of the viewport with each message and lets Claude ask for
//! one; it is off at every launch and shows a badge on the viewport while on.

use crate::claude_attach::{Attached, Thumb};
use crate::editor::Editor;
use crate::panel_kit::{cells, note, row};
use crate::widgets::SwitchExt as _;
use egui::{Color32, RichText, Ui, pos2, vec2};
use oxy_claude::ChatEvent;
use oxy_claude::Effort;
use oxy_claude::stream::Delta;
use serde_json::Value;

/// Which part of the panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    /// The two ways to work with Claude, and which one to pick.
    #[default]
    Start,
    /// The user's own Claude app drives Meadow Sculpt.
    MyClaude,
    /// Chat in this window with the user's own API key.
    ChatHere,
}

/// Where a custom connector is added in Claude.
const CONNECTORS_PAGE: &str = "https://claude.ai/customize/connectors";
/// Where an API key is made.
const KEYS_PAGE: &str = "https://platform.claude.com/settings/keys";

/// What the panel asks the engine (`claude_host::tick`) to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Send(String),
    /// Pick pictures or clips for the message being written.
    Attach,
    Stop,
    NewChat,
    SaveKey(String),
    ForgetKey,
    SavePrefs,
}

/// One row of the transcript.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    User { text: String, with_view: bool, attached: Vec<(Thumb, String)> },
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
    /// Pictures and clips for the message being written.
    pub attached: Vec<Attached>,
    /// The picker is open, or what was picked is being made ready.
    pub attaching: bool,
    /// Put the cursor in the message box on the next frame.
    pub focus_input: bool,
    /// A key is saved on this device. The key itself never shows.
    pub has_key: bool,
    pub key_entry: String,
    pub page: Page,
    /// The options (model, key, new chat) show in place of the chat.
    pub show_options: bool,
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
    pub view: RemoteView,
    pub requests: Vec<RemoteRequest>,
    /// The address was copied (says so under the button).
    pub copied: bool,
    /// So was the code.
    pub code_copied: bool,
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
        let c = &mut self.claude;
        c.open = true;
        if c.page == Page::Start {
            // Straight to the way that is already set up.
            if c.remote.on {
                c.page = Page::MyClaude;
            } else if c.enabled && c.has_key {
                c.page = Page::ChatHere;
            }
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
    let touch = ed.layout == crate::settings::UiLayout::Touch;
    let screen = ctx.content_rect();
    if touch && ed.canvas_full[3] < 100.0 {
        return; // Not laid out yet, so there is no telling where the view is.
    }
    let mut pos = crate::ui::tool_window_pos(ctx, ed);
    // The conversation needs the room: on a tablet, the whole height of the view.
    let height = if touch {
        pos.y = ed.canvas_full[1] / ctx.pixels_per_point().max(0.01) + 8.0;
        (screen.bottom() - pos.y - 12.0).max(200.0)
    } else {
        crate::ui::tool_window_max_height(ctx, ed).max(260.0).min(screen.height() - 84.0)
    };
    let window = egui::Window::new("Claude").open(&mut open).default_pos(pos);
    let window = if touch {
        // Turning the tablet, or the keyboard coming up, sets it back in its place.
        let id = egui::Id::unique("claude_place");
        let moved = ctx.data(|d| d.get_temp(id)) != Some((pos, height));
        ctx.data_mut(|d| d.insert_temp(id, (pos, height)));
        let window = if moved { window.current_pos(pos) } else { window };
        // An attachment makes the page taller for one frame, which must not push the window up.
        let mut hold = screen;
        hold.max.y += height;
        window.constrain_to(hold).fixed_size(egui::vec2(460.0_f32.min(screen.width() - 40.0), height))
    } else {
        window
            .default_width(380.0)
            .min_width(280.0)
            .default_height(height.min(720.0))
            .max_height(height)
            .resizable(true)
    };
    window.show(ctx, |ui| panel(ui, ed, if touch { height - 70.0 } else { f32::INFINITY }));
    if !open {
        ed.claude.open = false;
    }
}

/// `tall`: the room inside the window as it is meant to be. What egui says is left
/// includes whatever a frame spilled over, and would keep it.
fn panel(ui: &mut Ui, ed: &mut Editor, tall: f32) {
    let bottom = ui.cursor().top() + tall;
    let touch = ed.layout == crate::settings::UiLayout::Touch;
    let c = &mut ed.claude;
    // Over the on-screen keyboard only the conversation and the message box fit.
    let short = ui.available_height() < 330.0;
    let chatting = c.page == Page::ChatHere && c.enabled && c.has_key;
    if !(short && chatting) {
        tabs(ui, c);
        ui.separator();
    }
    match c.page {
        Page::Start => scrolled(ui, "claude_start", touch, |ui| start(ui, c)),
        Page::MyClaude => scrolled(ui, "claude_mine", touch, |ui| my_claude(ui, c, touch)),
        Page::ChatHere if !chatting => scrolled(ui, "claude_setup", touch, |ui| first_setup(ui, c)),
        Page::ChatHere if c.show_options => scrolled(ui, "claude_options", touch, |ui| options(ui, c)),
        Page::ChatHere => {
            let room = ui.available_height().min(bottom - ui.cursor().top());
            chat(ui, c, room, short);
        }
    }
}

fn tabs(ui: &mut Ui, c: &mut ClaudeState) {
    cells(ui, 3, |cells| {
        let mine = if c.remote.view.connected() { "● My Claude" } else { "My Claude" };
        for (page, label, tip) in [
            (Page::Start, "Start here", "The two ways to work with Claude"),
            (Page::MyClaude, mine, "Connect the Claude you already use, on your phone, computer or the web"),
            (Page::ChatHere, "Chat here", "Chat in this window with your own API key"),
        ] {
            if cells.choice(c.page == page, label, tip) {
                c.page = page;
                c.show_options = false;
            }
        }
    });
}

fn scrolled(ui: &mut Ui, id: &str, full: bool, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, !full]).show(ui, |ui| {
        // Clear of the scroll bar.
        ui.set_max_width(ui.available_width() - 8.0);
        add(ui);
    });
}

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::group(ui.style()).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    ui.add_space(4.0);
}

/// A wide button. RETURNS: whether it was pressed.
fn wide(ui: &mut Ui, on: bool, label: &str) -> bool {
    cells(ui, 1, |c| c.button(on, label, ""))
}

/// The two ways side by side, in plain words.
fn start(ui: &mut Ui, c: &mut ClaudeState) {
    ui.label("Ask Claude to add pieces, sculpt, run tools or set up physics. There are two ways.");
    ui.add_space(4.0);
    card(ui, |ui| {
        ui.label(RichText::new("Use my Claude account").strong());
        ui.label("Talk to Claude in the Claude app or on claude.ai, and it works here. Uses your own Claude plan.");
        if wide(ui, true, "Connect my Claude account") {
            c.page = Page::MyClaude;
        }
    });
    card(ui, |ui| {
        ui.label(RichText::new("Chat in this window").strong());
        ui.label("Type to Claude right here. Needs an API key, paid by use; a Claude plan doesn't cover it.");
        if wide(ui, true, "Chat here with an API key") {
            c.page = Page::ChatHere;
        }
    });
    note(ui, "Both are off until you turn them on. Every change Claude makes is an undo step.");
}

/// One numbered step of a walkthrough, ticked once it is done.
fn step(ui: &mut Ui, n: usize, done: bool, title: &str) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), egui::Sense::hover());
        let v = ui.visuals();
        let green = Color32::from_rgb(110, 190, 120);
        let fill = if done { green } else { v.selection.bg_fill };
        ui.painter().circle_filled(rect.center(), 11.0, fill);
        let color = if done { Color32::BLACK } else { v.selection.stroke.color };
        if done {
            let at = |x: f32, y: f32| rect.center() + vec2(x, y);
            let tick = vec![at(-4.5, 0.5), at(-1.5, 3.5), at(5.0, -3.5)];
            ui.painter().add(egui::Shape::line(tick, egui::Stroke::new(2.0, color)));
        } else {
            let font = egui::FontId::proportional(14.0);
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, n.to_string(), font, color);
        }
        ui.add(egui::Label::new(RichText::new(title).strong()).wrap());
    });
}

fn share_view(ui: &mut Ui, c: &mut ClaudeState) {
    ui.switch(&mut c.share_view, "Let Claude see the model").on_hover_text(SHARE_TIP);
}

/// Chatting here needs a key first: where to get one, and the switch.
fn first_setup(ui: &mut Ui, c: &mut ClaudeState) {
    if !crate::claude_host::NETWORK_BUILT_IN {
        ui.colored_label(ui.visuals().warn_fg_color, "This build has no network access for Claude.");
    }
    ui.label("Three steps, once. The key stays on this device, and Anthropic bills its use to you.");
    step(ui, 1, c.has_key, "Make an API key");
    note(ui, "Sign in on Anthropic's page, make a key and copy it. It starts with sk-ant.");
    if wide(ui, true, "Open the API keys page") {
        ui.ctx().open_url(egui::OpenUrl::new_tab(KEYS_PAGE));
    }
    step(ui, 2, c.has_key, "Put the key here");
    key_row(ui, c);
    step(ui, 3, c.enabled, "Turn it on");
    internet_switch(ui, c);
    if !c.has_key {
        note(ui, "No API key? Use My Claude instead: it works with the Claude account you already have.");
    }
}

fn internet_switch(ui: &mut Ui, c: &mut ClaudeState) {
    let was = c.enabled;
    ui.switch(&mut c.enabled, "Let Claude use the internet").on_hover_text(
        "Off by default. When on, your messages, tool results and (only while sharing) viewport pictures \
         go to Anthropic (api.anthropic.com) with your own key. Nothing goes to Meadow Sculpt's servers.",
    );
    if was != c.enabled {
        c.requests.push(Request::SavePrefs);
    }
}

fn key_row(ui: &mut Ui, c: &mut ClaudeState) {
    if c.has_key {
        row(ui, "API key", |ui| {
            ui.label("Saved");
            if ui.button("Remove").on_hover_text("Forget the key on this device").clicked() {
                c.requests.push(Request::ForgetKey);
            }
        });
        return;
    }
    ui.add(
        egui::TextEdit::singleline(&mut c.key_entry).password(true).hint_text("sk-ant-…").desired_width(f32::INFINITY),
    );
    cells(ui, if crate::dialogs::CAN_PASTE { 2 } else { 1 }, |cells| {
        if crate::dialogs::CAN_PASTE
            && cells.button(true, "Paste", "Paste the key you copied")
            && let Some(text) = crate::dialogs::clipboard_text()
        {
            c.key_entry = text.trim().to_owned();
        }
        if cells.button(!c.key_entry.trim().is_empty(), "Save key", "Keep the key on this device") {
            c.requests.push(Request::SaveKey(std::mem::take(&mut c.key_entry)));
        }
    });
}

/// The conversation, then the message box: everything else is under Options.
fn chat(ui: &mut Ui, c: &mut ClaudeState, height: f32, short: bool) {
    // The conversation fills what the message box left last frame.
    let id = ui.scope_id().with("compose_height");
    let compose_height = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(150.0);
    let room = (height - compose_height - 2.0 * ui.spacing().item_spacing.y).max(48.0);
    egui::ScrollArea::vertical()
        .id_salt("claude_transcript")
        .max_height(room)
        .min_scrolled_height(room)
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            // Clear of the scroll bar.
            ui.set_max_width(ui.available_width() - 8.0);
            transcript(ui, c);
        });
    let top = ui.cursor().top();
    ui.separator();
    compose(ui, c, short);
    let used = ui.cursor().top() - top;
    if (used - compose_height).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(id, used));
        ui.ctx().request_repaint();
    }
}

fn transcript(ui: &mut Ui, c: &mut ClaudeState) {
    if c.transcript.is_empty() {
        ui.weak(
            "Ask Claude to do anything in the app: \"add a torus and drape a cloth over it\", \
             \"smooth the left ear\", \"make this head from my picture\". Every change is an \
             undo step labelled Claude.",
        );
    }
    let mut i = 0;
    while i < c.transcript.len() {
        // What Claude thought and did between two messages is one line, so the
        // messages themselves stay in view.
        let is_work = |item: &Item| matches!(item, Item::Tool { .. } | Item::Thinking { .. });
        let end = i + c.transcript[i..].iter().take_while(|item| is_work(item)).count();
        if end > i {
            work(ui, i, &c.transcript[i..end], c.running && end == c.transcript.len());
            i = end;
        } else {
            transcript_row(ui, &c.transcript[i]);
            i += 1;
        }
    }
    if c.running {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.weak("Claude is working…");
        });
    }
}

/// A run of steps as one line that opens to show each.
fn work(ui: &mut Ui, at: usize, items: &[Item], now: bool) {
    let steps = items.iter().filter(|i| matches!(i, Item::Tool { .. })).count();
    let failed = items.iter().filter(|i| matches!(i, Item::Tool { result: Some((_, true)), .. })).count();
    let mut title = match (now, steps) {
        (true, 0) => "Thinking".to_owned(),
        (true, n) => format!("Working, step {n}"),
        (false, 0) => "Thought about it".to_owned(),
        (false, 1) => "1 step".to_owned(),
        (false, n) => format!("{n} steps"),
    };
    if failed > 0 {
        title.push_str(&format!(", {failed} didn't work"));
    }
    egui::CollapsingHeader::new(RichText::new(title).weak()).id_salt(("claude_work", at)).show(ui, |ui| {
        for item in items {
            transcript_row(ui, item);
        }
    });
    ui.add_space(2.0);
}

fn compose(ui: &mut Ui, c: &mut ClaudeState, short: bool) {
    attached_row(ui, c, short);
    let rows = if short { 1 } else { 2 };
    let line = ui.text_style_height(&egui::TextStyle::Body);
    let id = egui::Id::unique("claude_message");
    let response = egui::ScrollArea::vertical()
        .id_salt("claude_message_scroll")
        .max_height(line * if short { 2.5 } else { 6.5 } + 12.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut c.input)
                    .id(id)
                    .hint_text("Message Claude…")
                    .desired_rows(rows)
                    .desired_width(f32::INFINITY),
            )
        })
        .inner;
    if std::mem::take(&mut c.focus_input) {
        response.request_focus();
    }
    // Enter sends, Shift+Enter is a new line.
    let enter = response.has_focus()
        && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift && !i.modifiers.command);
    let ready = !c.running && !c.attaching && !(c.input.trim().is_empty() && c.attached.is_empty());
    let mut send = enter;
    let mut requests = Vec::new();
    cells(ui, 4, |cells| {
        let tip = if crate::dialogs::CLIPS {
            "Attach pictures or video clips. Claude gets a clip as still pictures, without its sound."
        } else {
            "Attach pictures for Claude to work from"
        };
        if cells.button(!c.attaching, "Attach", tip) {
            requests.push(Request::Attach);
        }
        if cells.choice(c.share_view, "See model", SHARE_TIP) {
            c.share_view = !c.share_view;
        }
        if cells.button(true, "Options", "A new chat, the model, and your API key") {
            c.show_options = true;
        }
        if c.running {
            if cells.button(true, "Stop", "Stop Claude after the current step") {
                requests.push(Request::Stop);
            }
        } else {
            send |= cells.button(ready, "Send", "Send the message (Enter)");
        }
    });
    if send && ready {
        requests.push(Request::Send(std::mem::take(&mut c.input).trim().to_owned()));
    }
    c.requests.append(&mut requests);
    if enter {
        // Drop the newline the Enter key typed.
        while c.input.ends_with('\n') {
            c.input.pop();
        }
    }
}

/// What goes with the message being written: tap one to take it off.
fn attached_row(ui: &mut Ui, c: &mut ClaudeState, short: bool) {
    if c.attaching {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.weak("Waiting for your pictures…");
        });
    }
    if c.attached.is_empty() {
        return;
    }
    let mut remove = None;
    let mut to_app = None;
    egui::ScrollArea::horizontal().id_salt("claude_attached").auto_shrink([false, true]).show(ui, |ui| {
        ui.horizontal(|ui| {
            for (i, a) in c.attached.iter().enumerate() {
                // One line over the keyboard, where there is no room for more.
                let layout = if short {
                    egui::Layout::left_to_right(egui::Align::Center)
                } else {
                    egui::Layout::top_down(egui::Align::Min)
                };
                ui.with_layout(layout, |ui| {
                    ui.set_max_width(124.0);
                    let picture = a.thumb.show(ui, if short { 24.0 } else { 64.0 });
                    let about = crate::claude_attach::about(&a.send);
                    let tip = about.map_or(a.send.name.clone(), |b| format!("{}\n{b}", a.send.name));
                    crate::tips::hover(picture, tip);
                    if ui.small_button("Remove").clicked() {
                        remove = Some(i);
                    }
                    if !short && a.source.is_some() && ui.small_button("Claude app").on_hover_text(TO_APP_TIP).clicked()
                    {
                        to_app = a.source.clone();
                    }
                });
            }
        });
    });
    for a in c.attached.iter().filter(|_| !short) {
        if let Some(about) = crate::claude_attach::about(&a.send) {
            note(ui, format!("{}: {about}.", a.send.name));
        }
    }
    if let Some(i) = remove {
        c.attached.remove(i);
    }
    if let Some(source) = to_app
        && let Err(e) = crate::dialogs::send_to_claude_app(&source)
    {
        c.notice(format!("The Claude app didn't open: {e}"), true);
    }
}

const TO_APP_TIP: &str = "Open it in your Claude app too, where it stays with that chat. An API key can't put \
     files in your Claude account.";

const SHARE_TIP: &str = "Let Claude see the model: sends pictures of the viewport to Anthropic with your messages, \
     and lets Claude look when it needs to. Off at every launch.";

/// A new chat, the model and the key, in place of the chat until Done.
fn options(ui: &mut Ui, c: &mut ClaudeState) {
    cells(ui, 2, |cells| {
        if cells.button(!c.running && !c.transcript.is_empty(), "New chat", "Start again with an empty chat") {
            c.requests.push(Request::NewChat);
            c.show_options = false;
        }
        if cells.button(true, "Back to the chat", "") {
            c.show_options = false;
        }
    });
    share_view(ui, c);
    internet_switch(ui, c);
    let before = (c.model.clone(), c.effort);
    let label = oxy_claude::api::model_info(&c.model).map_or(c.model.clone(), |m| m.label.to_owned());
    row(ui, "Model", |ui| {
        egui::ComboBox::from_id_salt("claude_model").selected_text(label).show_ui(ui, |ui| {
            for m in oxy_claude::MODELS {
                ui.selectable_value(&mut c.model, m.id.to_owned(), m.label);
            }
        });
    });
    row(ui, "Effort", |ui| {
        egui::ComboBox::from_id_salt("claude_effort").selected_text(c.effort.label()).show_ui(ui, |ui| {
            for e in Effort::ALL {
                ui.selectable_value(&mut c.effort, e, e.label());
            }
        });
    });
    if before != (c.model.clone(), c.effort) {
        c.requests.push(Request::SavePrefs);
    }
    key_row(ui, c);
    note(ui, "The key stays on this device and never shows. To see or replace it, use Anthropic's API keys page.");
    if c.usage != (0, 0) {
        note(
            ui,
            format!(
                "This chat has used {}k tokens in and {}k out.",
                c.usage.0.div_ceil(1000),
                c.usage.1.div_ceil(1000)
            ),
        );
    }
}

/// Connect the user's own Claude: the steps, each ticked as it is done, then
/// who is connected and the ways to end it.
fn my_claude(ui: &mut Ui, c: &mut ClaudeState, touch: bool) {
    let r = &mut c.remote;
    let v = r.view.clone();
    if !crate::claude_remote::NETWORK_BUILT_IN {
        ui.colored_label(ui.visuals().warn_fg_color, "This build has no network access for the connector.");
    }
    if v.connected() {
        ui.label(RichText::new("Your Claude is connected").strong().color(Color32::from_rgb(110, 190, 120)));
        ui.label(
            "In a Claude chat, ask for something like \"In Meadow Sculpt, add a torus above the sphere\". Keep this app open while Claude works.",
        );
    } else {
        ui.label("Four steps, once. After that you just ask Claude, and it works here.");
    }
    step(ui, 1, v.phase == RemotePhase::Online, "Turn it on");
    let was = r.on;
    ui.switch(&mut r.on, "Let my Claude work in Meadow Sculpt").on_hover_text(
        "Off by default. When on, Meadow Sculpt connects out to its relay (it never listens for connections), \
         so only a Claude you pair with a code can use the same tools as this panel. Every change is an undo \
         step labelled Claude. Viewport pictures go only while \"Let Claude see the model\" is on.",
    );
    if was != r.on {
        r.requests.push(RemoteRequest::Changed);
    }
    remote_status(ui, &v);

    step(ui, 2, v.connected(), "Add Meadow Sculpt to your Claude");
    let url =
        if v.mcp_url.is_empty() { format!("{}/mcp", r.relay_url.trim_end_matches('/')) } else { v.mcp_url.clone() };
    note(
        ui,
        "Open Claude's connectors page and sign in. Tap Add, then Add custom connector, and paste this address. Name it Meadow Sculpt.",
    );
    ui.add(egui::Label::new(RichText::new(&url).monospace().small()).wrap());
    cells(ui, 2, |cells| {
        if cells.button(true, "Copy address", "Copy the connector's address") {
            cells.ui().ctx().copy_text(url.clone());
            r.copied = true;
        }
        if cells.button(true, "Open Claude", "Open Claude's connectors page in your browser") {
            cells.ui().ctx().open_url(egui::OpenUrl::new_tab(CONNECTORS_PAGE));
        }
    });
    if r.copied {
        note(ui, "Address copied.");
    }

    step(ui, 3, v.connected(), "Get a code");
    match &v.code {
        Some((code, secs)) => {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(code).monospace().size(if touch { 28.0 } else { 22.0 }).strong());
                ui.weak(format!("{}:{:02} left", secs / 60, secs % 60));
            });
            cells(ui, 2, |cells| {
                let label = if r.code_copied { "Copied" } else { "Copy code" };
                if cells.button(true, label, "Copy the code, to paste it in the browser") {
                    cells.ui().ctx().copy_text(code.clone());
                    r.code_copied = true;
                }
                if cells.button(true, "Cancel code", "Stop this code from working") {
                    r.requests.push(RemoteRequest::CancelPair);
                }
            });
            note(ui, "It stays here while you are in your browser, until it is used or runs out.");
            // The clock counts down while nothing else moves.
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
        }
        None => {
            r.code_copied = false;
            let ready = v.phase == RemotePhase::Online;
            let label = if v.connected() { "Get a code for another Claude" } else { "Get a code" };
            if wide(ui, ready, label) {
                r.requests.push(RemoteRequest::Pair);
            }
            if !ready {
                note(ui, "This works once step 1 says it's online.");
            }
        }
    }
    step(ui, 4, v.connected(), "Tap Connect in Claude and enter the code");
    note(ui, "That's it. This page says so when your Claude is connected.");
    note(
        ui,
        "Reference pictures: attach them in that chat, in the Claude app itself. They stay in your account there.",
    );
    if touch {
        note(
            ui,
            "Meadow Sculpt has to stay on screen while Claude works. Put the two apps side by side (split screen), or use Claude on your phone or computer.",
        );
    }

    ui.add_space(6.0);
    share_view(ui, c);
    let r = &mut c.remote;
    if v.grants > 0 && wide(ui, true, "Disconnect every Claude") {
        r.requests.push(RemoteRequest::Revoke);
    }
    if let Some(tool) = &v.last_tool {
        note(
            ui,
            format!("Claude has done {} thing{} here. Last: {tool}", v.calls, if v.calls == 1 { "" } else { "s" }),
        );
    }
    crate::widgets::section(ui, "Good to know", "Plans, Claude Code and the relay's address", false, |ui| {
        note(
            ui,
            "Works with every Claude plan. The free plan allows one custom connector. On a Team or Enterprise plan, an owner adds it for everyone first.",
        );
        note(ui, format!("In Claude Code: claude mcp add --transport http meadow-sculpt {url}"));
        ui.label("Relay address");
        let edit = ui.add(
            egui::TextEdit::singleline(&mut r.relay_url)
                .hint_text("https://meadow-sculpt-relay.you.workers.dev")
                .desired_width(f32::INFINITY),
        );
        if edit.lost_focus() {
            r.requests.push(RemoteRequest::Changed);
        }
        if cells(ui, 1, |cells| {
            cells.button(
                v.phase == RemotePhase::Online,
                "Forget this device",
                "Removes this device from the relay entirely and turns the switch off.",
            )
        }) {
            r.requests.push(RemoteRequest::Forget);
        }
    });
}

fn remote_status(ui: &mut Ui, v: &RemoteView) {
    let (text, color) = match &v.phase {
        RemotePhase::Off => ("Off".to_owned(), ui.visuals().weak_text_color()),
        RemotePhase::Connecting => (SPINNING_UP.to_owned(), ui.visuals().text_color()),
        RemotePhase::Online if v.grants == 0 => {
            ("Online, waiting for your Claude".to_owned(), ui.visuals().text_color())
        }
        RemotePhase::Online => (
            format!("Connected: {} Claude app{}", v.grants, if v.grants == 1 { "" } else { "s" }),
            Color32::from_rgb(110, 190, 120),
        ),
        RemotePhase::Retrying(e) => (format!("{e} Retrying…"), ui.visuals().warn_fg_color),
        RemotePhase::Unavailable(e) => (e.clone(), ui.visuals().warn_fg_color),
    };
    if v.phase == RemotePhase::Off {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        if v.phase == RemotePhase::Connecting {
            // Until the relay answers: the owner wants it to read as starting up, not stuck.
            ui.spinner();
        }
        ui.colored_label(color, text);
    });
    if let Some(n) = &v.notice {
        note(ui, n.clone());
    }
}

fn transcript_row(ui: &mut Ui, item: &Item) {
    let accent = ui.visuals().selection.bg_fill;
    match item {
        Item::User { text, with_view, attached } => {
            ui.add_space(4.0);
            // Set in from the left, so the two sides tell apart at a glance.
            let inset = (ui.available_width() * 0.12).min(48.0);
            let margin = egui::Margin { left: inset as i8, ..egui::Margin::ZERO };
            egui::Frame::new()
                .outer_margin(margin)
                .fill(accent.gamma_multiply(0.25))
                .corner_radius(10)
                .inner_margin(10)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("You").small().strong());
                    if !text.is_empty() {
                        ui.add(egui::Label::new(text).wrap());
                    }
                    if !attached.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            for (thumb, name) in attached {
                                thumb.show(ui, 72.0).on_hover_text(name);
                            }
                        });
                    }
                    if *with_view {
                        ui.label(RichText::new("With a picture of the model").small().weak());
                    }
                });
            ui.add_space(4.0);
        }
        Item::Assistant { text } => {
            ui.label(RichText::new("Claude").small().strong());
            ui.add(egui::Label::new(text).wrap());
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
                problem(ui, text);
            } else {
                ui.weak(text);
            }
        }
    }
    ui.add_space(2.0);
}

/// An error, whole: what to do first, then what the API said.
fn problem(ui: &mut Ui, text: &str) {
    let color = ui.visuals().error_fg_color;
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    egui::Frame::new().stroke(egui::Stroke::new(1.0, color)).corner_radius(8).inner_margin(10).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(RichText::new(first).strong()).wrap());
        if !rest.is_empty() {
            ui.add(egui::Label::new(RichText::new(rest).small().weak()).wrap());
        }
        if text.starts_with(oxy_claude::api::NO_CREDIT) && wide(ui, true, "Open the billing page") {
            ui.ctx().open_url(egui::OpenUrl::new_tab(oxy_claude::api::BILLING_PAGE));
        }
    });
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
            ed.claude.page = Page::MyClaude;
        }
    }
}

/// A canned conversation for screenshots (`MEADOW_DEMO_CLAUDE` = chat, running,
/// closed (working with the panel shut), private (not sharing), start (the two ways), setup, or
/// remote / pairing / connecting (Connect to Claude: paired, showing a code, or
/// still reaching the relay)): never sends anything.
pub(crate) fn demo(ed: &mut Editor, mode: &str) {
    use serde_json::json;
    let c = &mut ed.claude;
    if mode == "remote" || mode == "pairing" || mode == "connecting" {
        c.open = true;
        c.enabled = true;
        c.has_key = true;
        c.model = oxy_claude::DEFAULT_MODEL.into();
        c.page = Page::MyClaude;
        let r = &mut c.remote;
        r.demo = true;
        r.on = true;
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
    if mode == "start" {
        return;
    }
    c.page = Page::ChatHere;
    c.model = oxy_claude::DEFAULT_MODEL.into();
    c.has_key = true;
    c.enabled = true;
    c.share_view = mode != "private";
    c.show_options = mode == "options";
    if mode == "setup" {
        c.has_key = false;
        c.enabled = false;
        c.share_view = false;
        return;
    }
    c.transcript.push(Item::User {
        text: "Add a torus above the sphere and drape a cloth over both".into(),
        with_view: c.share_view,
        attached: Vec::new(),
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
    if mode == "error" {
        c.input.clear();
        c.transcript.push(Item::User { text: "Now make it silk".into(), with_view: false, attached: Vec::new() });
        let body = r#"{"type":"error","error":{"type":"invalid_request_error","message":"Your credit balance is too low to access the Anthropic API. Please go to Plans & Billing to upgrade or purchase credits."}}"#;
        c.notice(oxy_claude::api::error_text(400, body), true);
    }
    if mode == "attached" {
        let picture = |name: &str, clip_seconds, n: usize| {
            let (w, h) = (320, 200);
            let rgb: Vec<u8> = (0..w * h).flat_map(|i| [(i % w) as u8, (i / w) as u8, 140]).collect();
            let bytes = crate::snapshot::encode_image(w, h, &rgb, crate::snapshot::Format::Jpeg).unwrap_or_default();
            let one = oxy_claude::Picture { media_type: "image/jpeg", bytes, at_ms: None };
            Attached {
                thumb: Thumb::new(&image::RgbImage::from_raw(w, h, rgb).unwrap_or_default()),
                send: oxy_claude::Attachment { name: name.into(), clip_seconds, pictures: vec![one; n] },
                source: Some(name.into()),
            }
        };
        c.attached = vec![picture("panther.jpg", None, 1), picture("turntable.mp4", Some(12.0), 12)];
        c.input = "Shape her head like this".into();
    }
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
        ed.claude.page = Page::MyClaude;
        assert!(shows_spinning_up(&mut ed), "the Claude app section says it is spinning things up");
        // Once the relay answers, neither does.
        ed.claude.remote.view.phase = RemotePhase::Online;
        assert!(!shows_spinning_up(&mut ed));
        ed.claude.open = false;
        assert!(!shows_spinning_up(&mut ed));
    }

    #[test]
    fn opening_shows_both_ways_first_and_then_the_one_that_is_set_up() {
        let mut ed = Editor::default();
        ed.claude_open();
        assert!(ed.claude.open);
        assert_eq!(ed.claude.page, Page::Start);
        ed.claude.enabled = true;
        ed.claude.has_key = true;
        ed.claude_open();
        assert_eq!(ed.claude.page, Page::ChatHere);
        ed.claude.page = Page::Start;
        ed.claude.remote.on = true;
        ed.claude_open();
        assert_eq!(ed.claude.page, Page::MyClaude);
    }
}
