//! The app's own controls and pointer, for an agent.
//!
//! The typed tools and commands cover the common work. Everything else in the
//! app is a panel with buttons, sliders and lists, or a tool worked by hand
//! in the viewport: fur settings, the cloth filter, Tessera, handles, cut
//! lines, tube points. `screen_controls` lists what is on the screen from the
//! interface's accessibility tree, `use_control` works one of them, and
//! `viewport_gesture` presses and drags in the view. So a panel added to the
//! app is in Claude's reach without a line here.
//!
//! What stays with the user: their key and switches in the Claude window,
//! installing or running outside code, updates, the local agent's settings,
//! file choosers, web pages, and the questions about unsaved work.

use crate::editor::{Editor, SettingsTab};
use egui::accesskit::{self, Role, Toggled};
use oxy_mcp::ToolResult;
use oxy_mcp::control::{ControlUse, GestureButton, normalize_path};
use serde_json::{Value, json};
use std::collections::VecDeque;

/// Most controls one reply lists.
const MOST: usize = 250;
/// Most of the controls that a press brought up.
const MOST_FRESH: usize = 60;
/// Frames for a press to work through: a new window is laid out unseen first.
const SETTLE: u64 = 4;
/// Most frames a gesture takes.
const GESTURE_FRAMES: usize = 90;

/// One thing on the screen.
#[derive(Debug, Clone, PartialEq)]
struct Control {
    node: accesskit::NodeId,
    kind: &'static str,
    name: String,
    /// The label egui ties to it.
    words: Option<String>,
    /// Its tip, where the name is the words beside it.
    about: Option<String>,
    /// What it stands beside, where several have its name.
    near: Option<String>,
    /// The window it is in, or "Main screen".
    window: String,
    value: Option<String>,
    range: Option<(f64, f64)>,
    on: Option<bool>,
    enabled: bool,
    rect: egui::Rect,
}

impl Control {
    fn id(&self) -> String {
        format!("{:x}", self.node.0)
    }

    fn json(&self) -> Value {
        let mut v = json!({"id": self.id(), "kind": self.kind, "name": self.name, "window": self.window});
        for (key, text) in [("near", &self.near), ("about", &self.about), ("value", &self.value)] {
            if let Some(text) = text {
                v[key] = json!(text);
            }
        }
        if let Some((min, max)) = self.range {
            v["range"] = json!([plain(min), plain(max)]);
        }
        if let Some(on) = self.on {
            v["on"] = json!(on);
        }
        if !self.enabled {
            v["enabled"] = json!(false);
        }
        v
    }
}

enum Pointer {
    Move(egui::Pos2),
    Press(egui::PointerButton),
    Release(egui::PointerButton),
}

/// Where in the interface the pointer steps go.
#[derive(Clone, Copy, PartialEq)]
enum Reach {
    Panel,
    View,
}

/// The link between the agent's calls and the app's frames.
#[derive(Default)]
pub struct Screen {
    controls: Vec<Control>,
    windows: Vec<String>,
    /// Frames whose controls were read since the app started.
    frame: u64,
    /// Read the controls on the coming frames.
    wanted: bool,
    /// The accessibility tree was turned on for this, not for a screen reader.
    ours: bool,
    /// The last frame had one.
    live: bool,
    events: Vec<egui::Event>,
    pointer: VecDeque<Pointer>,
    reach: Option<Reach>,
    held: Option<crate::editor::Modifiers>,
    at: egui::Pos2,
    /// An agent's press is working through the interface.
    acting: bool,
    refused: Option<&'static str>,
    chooser: bool,
}

#[cfg(test)]
impl Screen {
    /// The controls an agent couldn't tell from each other.
    pub fn nameless(&self) -> Vec<String> {
        let unknown = |c: &&Control| c.window != "Claude" && c.name.is_empty() && !matches!(c.kind, "list" | "number");
        self.controls.iter().filter(unknown).map(|c| format!("{} in {} at {:?}", c.kind, c.window, c.rect)).collect()
    }
}

/// Before the interface runs: hand it what the agent presses.
pub fn before(ctx: &egui::Context, ed: &mut Editor, events: &mut Vec<egui::Event>) {
    if ed.screen.wanted && !ed.screen.live {
        ed.screen.ours = true;
        ctx.enable_accesskit();
    }
    events.append(&mut ed.screen.events);
    let ppp = ctx.pixels_per_point();
    if let Some(step) = ed.screen.pointer.pop_front() {
        let view = ed.screen.reach == Some(Reach::View);
        let (at, modifiers) = (ed.screen.at, ed.screen.held.unwrap_or_default());
        let keys = egui::Modifiers {
            shift: modifiers.shift,
            ctrl: modifiers.ctrl,
            command: modifiers.ctrl,
            alt: modifiers.alt,
            ..Default::default()
        };
        if view {
            ed.modifiers = modifiers;
        }
        let editor_button = |b| match b {
            egui::PointerButton::Secondary => crate::editor::PointerButton::Secondary,
            _ => crate::editor::PointerButton::Primary,
        };
        match step {
            Pointer::Move(p) => {
                ed.screen.at = p;
                events.push(egui::Event::PointerMoved(p));
                if view {
                    ed.pointer_moved(glam::vec2(p.x, p.y) * ppp);
                }
            }
            Pointer::Press(button) => {
                events.push(egui::Event::PointerButton { pos: at, button, pressed: true, modifiers: keys });
                if view {
                    ed.set_pointer_pressure(Some(1.0));
                    ed.pointer_down(editor_button(button));
                }
            }
            Pointer::Release(button) => {
                events.push(egui::Event::PointerButton { pos: at, button, pressed: false, modifiers: keys });
                if view {
                    ed.pointer_released();
                }
            }
        }
        if ed.screen.pointer.is_empty() {
            if view {
                ed.modifiers = Default::default();
            }
            ed.screen.held = None;
        }
    }
}

/// After it: read the controls, and stop what is the user's to do.
pub fn after(
    ctx: &egui::Context,
    ed: &mut Editor,
    out: &mut egui::PlatformOutput,
    action: &mut Option<crate::ui::UiAction>,
) {
    use crate::ui::UiAction;
    if ed.screen.acting {
        let before = out.commands.len();
        out.commands.retain(|c| !matches!(c, egui::OutputCommand::OpenUrl(_) | egui::OutputCommand::CopyText(_)));
        if out.commands.len() < before {
            ed.screen.refused = Some("opens a web page or writes to the clipboard; ask the user to do it");
        }
        let outside = std::mem::take(&mut ed.request_run_script)
            | std::mem::take(&mut ed.request_install_addon)
            | ed.request_run_plugin.take().is_some()
            | matches!(action, Some(UiAction::RunScript | UiAction::InstallAddon));
        if outside {
            *action = None;
            ed.screen.refused = Some("runs or installs outside code; ask the user to do it");
        }
        ed.screen.chooser |= action.is_some();
    }
    let s = &mut ed.screen;
    s.live = out.accesskit_update.is_some();
    if s.wanted
        && let Some(update) = &out.accesskit_update
    {
        (s.controls, s.windows) = read(update);
        s.frame += 1;
    }
    if !s.wanted && s.ours {
        s.ours = false;
        ctx.disable_accesskit();
    }
}

/// The controls in reading order, and the titles of the open windows.
fn read(update: &accesskit::TreeUpdate) -> (Vec<Control>, Vec<String>) {
    let index: std::collections::HashMap<_, _> = update.nodes.iter().enumerate().map(|(i, (id, _))| (*id, i)).collect();
    let mut parents = vec![None; update.nodes.len()];
    for (i, (_, node)) in update.nodes.iter().enumerate() {
        for child in node.children() {
            if let Some(&c) = index.get(child) {
                parents[c] = Some(i);
            }
        }
    }
    let root = update.tree.as_ref().and_then(|t| index.get(&t.root).copied());
    let title = |i: usize| update.nodes[i].1.label().unwrap_or_default().to_owned();
    let window_of = |mut i: usize| {
        while let Some(p) = parents[i] {
            i = p;
            if update.nodes[i].1.role() == Role::Window && Some(i) != root {
                return title(i);
            }
        }
        MAIN.to_owned()
    };
    let title_bar = |mut i: usize, rect: egui::Rect| {
        while let Some(p) = parents[i] {
            i = p;
            if update.nodes[i].1.role() == Role::Window && Some(i) != root {
                let top = update.nodes[i].1.bounds().map_or(f32::MIN, |b| b.y0 as f32);
                return (rect.top() - top).abs() < 12.0 && rect.height() < 60.0;
            }
        }
        false
    };
    let mut windows = Vec::new();
    let mut labels: Vec<(String, egui::Rect, String)> = Vec::new();
    let mut controls = Vec::new();
    for (i, (id, node)) in update.nodes.iter().enumerate() {
        let Some(b) = node.bounds() else { continue };
        let rect = egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32));
        let label = node.label().unwrap_or_default().trim();
        let kind = match node.role() {
            Role::Window if Some(i) != root => {
                windows.push(title(i));
                continue;
            }
            Role::Label => {
                let text = if label.is_empty() { node.value().unwrap_or_default().trim() } else { label };
                if !text.is_empty() {
                    labels.push((window_of(i), rect, text.to_owned()));
                }
                continue;
            }
            Role::Button | Role::DefaultButton => "button",
            Role::CheckBox | Role::Switch => "checkbox",
            Role::RadioButton => "choice",
            Role::Slider => "slider",
            Role::SpinButton => "number",
            Role::TextInput | Role::MultilineTextInput => "text",
            Role::PasswordInput => "password",
            Role::ComboBox => "list",
            Role::DisclosureTriangle => "section",
            Role::Link => "link",
            Role::ColorWell => "color",
            // Drawn by the app itself, like a curve editor: these say what they are.
            // One with no words takes those beside it, or is left out.
            // A window's title bar is no control.
            Role::Unknown if node.supports_action(accesskit::Action::Click) && !title_bar(i, rect) => "area",
            _ => continue,
        };
        let value = match node.role() {
            Role::PasswordInput => None,
            Role::SpinButton if node.value().is_none() && !label.is_empty() => Some(label.to_owned()),
            _ => node
                .value()
                .filter(|_| node.role() != Role::Slider)
                .map(str::to_owned)
                .or_else(|| node.numeric_value().map(|v| plain(v).to_string())),
        };
        controls.push(Control {
            node: *id,
            kind,
            name: short(label),
            words: node.labelled_by().first().and_then(|l| {
                let l = &update.nodes[*index.get(l)?].1;
                l.label().or(l.value()).map(short)
            }),
            about: None,
            near: None,
            window: window_of(i),
            value: value.filter(|v| !v.is_empty()),
            range: node.min_numeric_value().zip(node.max_numeric_value()),
            on: match node.toggled() {
                Some(Toggled::True) => Some(true),
                Some(Toggled::False) => Some(false),
                _ => node.is_selected().or_else(|| node.is_expanded()),
            },
            enabled: !node.is_disabled(),
            rect,
        });
    }
    name_values(&mut controls, &labels);
    controls.sort_by(|a, b| {
        let row = |r: &egui::Rect| (r.center().y / 16.0).round() as i64;
        (&a.window, row(&a.rect), a.rect.left() as i64).cmp(&(&b.window, row(&b.rect), b.rect.left() as i64))
    });
    tell_apart(&mut controls, &labels);
    (controls, windows)
}

/// Sliders, numbers and lists go by the words on the screen; what egui names
/// them is their tip, or the number they show. A slider and the number field
/// beside it are one control.
fn name_values(controls: &mut Vec<Control>, labels: &[(String, egui::Rect, String)]) {
    for i in 0..controls.len() {
        let c = &controls[i];
        if !c.name.is_empty() && !matches!(c.kind, "slider" | "number" | "list") {
            continue;
        }
        let found = c
            .words
            .clone()
            .or_else(|| beside(labels, c))
            .or_else(|| on_left(controls, c, |o| !o.name.is_empty() && o.kind == "checkbox"));
        let c = &mut controls[i];
        // "4.0 m/s" is no name, nor is its "m/s"; "Seed 1" has one.
        if let Some(v) = c.value.as_ref().filter(|v| c.kind == "number" && v.contains(&c.name)) {
            let digits = v.find(|ch: char| ch.is_ascii_digit() || ch == '-').unwrap_or(0);
            c.name = v[..digits].trim().to_owned();
        }
        if let Some(name) = found
            && name != c.name
        {
            let tip = std::mem::replace(&mut c.name, name);
            c.about = Some(tip).filter(|t| !t.is_empty());
        }
    }
    let twin = |c: &Control| {
        let row = |o: &&Control| o.window == c.window && (o.rect.center().y - c.rect.center().y).abs() < 6.0;
        controls
            .iter()
            .enumerate()
            .filter(|(_, o)| row(o) && o.kind == "number" && o.range == c.range && c.range.is_some())
            .filter(|(_, o)| o.rect.left() >= c.rect.right() - 2.0 && o.rect.left() - c.rect.right() < 24.0)
            .map(|(i, _)| i)
            .next()
    };
    let pairs: Vec<(usize, usize)> = (0..controls.len())
        .filter(|&i| controls[i].kind == "slider")
        .filter_map(|i| Some((i, twin(&controls[i])?)))
        .collect();
    for &(slider, number) in &pairs {
        controls[slider].value = controls[number].value.take();
        if controls[slider].name.is_empty() {
            controls[slider].name = std::mem::take(&mut controls[number].name);
        }
    }
    let gone: std::collections::HashSet<_> = pairs.iter().map(|&(_, n)| controls[n].node).collect();
    controls.retain(|c| !gone.contains(&c.node));
}

/// Several controls of one name in a window (the X, Y and Z of every deformer)
/// each say what they stand beside.
fn tell_apart(controls: &mut [Control], labels: &[(String, egui::Rect, String)]) {
    let mut count = std::collections::HashMap::new();
    for c in controls.iter() {
        *count.entry((c.window.clone(), c.name.clone())).or_insert(0) += 1;
    }
    let twins = |c: &Control| count[&(c.window.clone(), c.name.clone())] > 1;
    let near: Vec<Option<String>> = controls
        .iter()
        .map(|c| {
            if c.name.is_empty() || !twins(c) {
                return None;
            }
            on_left(controls, c, |o| !o.name.is_empty() && !twins(o) && o.kind != "button")
                .or_else(|| beside(labels, c))
                .or_else(|| {
                    let above = |o: &&Control| {
                        o.window == c.window && o.kind == "section" && o.rect.bottom() <= c.rect.top() + 2.0
                    };
                    let section =
                        controls.iter().filter(above).max_by(|a, b| a.rect.bottom().total_cmp(&b.rect.bottom()))?;
                    Some(section.name.clone())
                })
                .filter(|n| *n != c.name)
        })
        .collect();
    for (c, near) in controls.iter_mut().zip(near) {
        c.near = near;
    }
}

/// The name of the nearest fitting control on the left in the same row.
fn on_left(controls: &[Control], c: &Control, fits: impl Fn(&Control) -> bool) -> Option<String> {
    controls
        .iter()
        .filter(|o| o.window == c.window && o.rect.right() <= c.rect.left() + 4.0 && fits(o))
        .filter(|o| (o.rect.center().y - c.rect.center().y).abs() < c.rect.height().max(12.0) * 0.5)
        .max_by(|a, b| a.rect.right().total_cmp(&b.rect.right()))
        .map(|o| o.name.clone())
}

/// The app's numbers are single precision: 0.01, not 0.009999999776482582.
fn plain(n: f64) -> f64 {
    (n as f32).to_string().parse().unwrap_or(n)
}

const MAIN: &str = "Main screen";

/// The words that name a control with no name of its own: on its left in the
/// same row, or right above it.
fn beside(labels: &[(String, egui::Rect, String)], c: &Control) -> Option<String> {
    let (window, r) = (&c.window, c.rect);
    let here = || labels.iter().filter(move |(w, _, _)| w == window);
    here()
        .filter(|(_, l, _)| l.right() <= r.left() + 4.0 && l.center().y > r.top() && l.center().y < r.bottom())
        .min_by(|a, b| (r.left() - a.1.right()).total_cmp(&(r.left() - b.1.right())))
        .or_else(|| {
            here()
                .filter(|(_, l, _)| l.bottom() <= r.top() + 4.0 && r.top() - l.bottom() < 14.0 && l.left() < r.right())
                .min_by(|a, b| (r.top() - a.1.bottom()).total_cmp(&(r.top() - b.1.bottom())))
        })
        .map(|(_, _, text)| short(text))
}

/// Icon buttons are named by their whole tip: the first of it will do.
fn short(label: &str) -> String {
    let first = label.lines().next().unwrap_or_default().trim();
    if first.chars().count() <= 110 {
        return first.to_owned();
    }
    first.chars().take(109).collect::<String>() + "…"
}

/// Why a control is the user's own, if it is.
fn users_own(ctx: &egui::Context, ed: &Editor, c: &Control) -> Option<&'static str> {
    const PROMPTS: [&str; 6] =
        ["revert", "unsaved", "unsaved_quit_multi", "bridge_open_tab", "recover", "recover_multi"];
    if let Some(layer) = ctx.memory(|m| m.top_modal_layer())
        && PROMPTS.iter().any(|p| layer.id == egui::Id::unique(*p))
    {
        return Some("the app is asking the user about their unsaved work");
    }
    if c.kind == "password" {
        return Some("only the user types passwords and keys");
    }
    if crate::dialogs::chooser_title().is_some_and(|t| t == c.window) {
        return Some("the user picks the file; open, import, save and export take a path");
    }
    match c.window.as_str() {
        "Claude" => return Some("the user's own chat, key and switches"),
        "Updates" => return Some("updating the app is the user's to do"),
        "Install this plugin?" | "Update this plugin?" => return Some("installing outside code is the user's to do"),
        "Preferences" => {
            let theirs = matches!(ed.settings_tab, SettingsTab::Plugins | SettingsTab::Agent | SettingsTab::Updates);
            let tab = SettingsTab::ALL.iter().any(|t| t.label() == c.name);
            if theirs && !tab {
                return Some("plugins, agents and updates are the user's to set up");
            }
            if c.name == "Listen for Blender sends" {
                return Some("letting other programs in is the user's to do");
            }
        }
        _ => {}
    }
    let name = normalize_path(&c.name);
    if c.kind == "button" && !name.is_empty() && crate::agent_control::refused_items(ed).contains(&name) {
        return Some("opens a web page or runs outside code; ask the user");
    }
    None
}

/// A call that takes a few frames.
pub(crate) struct Task {
    what: What,
    since: u64,
    started: std::time::Instant,
    pressed: bool,
    /// The windows and controls there were before.
    windows: Vec<String>,
    seen: std::collections::HashSet<accesskit::NodeId>,
    target: Option<Control>,
    done: String,
}

enum What {
    List { window: Option<String>, query: Option<String> },
    Use(ControlUse),
    Gesture { points: Vec<[f32; 2]>, button: GestureButton, modifiers: crate::editor::Modifiers, clicks: u32 },
}

impl Task {
    fn new(ed: &mut Editor, what: What) -> Self {
        ed.screen.wanted = true;
        Self {
            what,
            since: ed.screen.frame,
            started: std::time::Instant::now(),
            pressed: false,
            windows: Vec::new(),
            seen: Default::default(),
            target: None,
            done: String::new(),
        }
    }

    pub fn list(ed: &mut Editor, window: Option<String>, query: Option<String>) -> Self {
        Self::new(ed, What::List { window, query })
    }

    pub fn control(ed: &mut Editor, call: ControlUse) -> Self {
        Self::new(ed, What::Use(call))
    }

    pub fn gesture(
        ed: &mut Editor,
        points: Vec<[f32; 2]>,
        button: GestureButton,
        [shift, ctrl, alt]: [bool; 3],
        clicks: u32,
    ) -> Self {
        Self::new(
            ed,
            What::Gesture { points, button, modifiers: crate::editor::Modifiers { shift, ctrl, alt }, clicks },
        )
    }

    /// Between frames: go on with the call. RETURNS: its result, once there is one.
    pub fn step(&mut self, ed: &mut Editor, ctx: Option<&egui::Context>) -> Option<ToolResult> {
        let Some(ctx) = ctx else { return Some(ToolResult::error("the app has no window here")) };
        let result = self.next(ed, ctx);
        if result.is_some() {
            let s = &mut ed.screen;
            (s.wanted, s.acting, s.refused, s.chooser, s.reach) = (false, false, None, false, None);
        } else {
            ctx.request_repaint();
        }
        result
    }

    fn next(&mut self, ed: &mut Editor, ctx: &egui::Context) -> Option<ToolResult> {
        if self.started.elapsed().as_secs() > 60 {
            ed.screen.pointer.clear();
            return Some(ToolResult::error("the app did not answer; is it on the screen?"));
        }
        let settled = if self.pressed { SETTLE } else { 1 };
        if !ed.screen.pointer.is_empty() || !ed.screen.events.is_empty() {
            self.since = ed.screen.frame;
            return None;
        }
        if ed.screen.frame < self.since + settled {
            return None;
        }
        if self.pressed {
            return Some(self.report(ed, ctx));
        }
        let begun = match &self.what {
            What::List { window, query } => {
                return Some(ToolResult::ok(list(ctx, ed, window.as_deref(), query.as_deref()).to_string()));
            }
            What::Use(call) => {
                let call = call.clone();
                self.press(ed, ctx, &call)
            }
            What::Gesture { points, button, modifiers, clicks } => {
                let done = gesture(ed, ctx, points, *button, *modifiers, *clicks);
                done.map(|()| self.done = "Done in the viewport".into())
            }
        };
        if let Err(e) = begun {
            return Some(ToolResult::error(e));
        }
        self.pressed = true;
        self.windows.clone_from(&ed.screen.windows);
        self.seen = ed.screen.controls.iter().map(|c| c.node).collect();
        self.since = ed.screen.frame;
        ed.screen.acting = true;
        ed.screen.refused = None;
        ed.screen.chooser = false;
        None
    }

    fn press(&mut self, ed: &mut Editor, ctx: &egui::Context, call: &ControlUse) -> Result<(), String> {
        let c = find(&ed.screen.controls, call)?.clone();
        if let Some(why) = users_own(ctx, ed, &c) {
            return Err(format!("{:?} is not yours to use: {why}", c.name));
        }
        if !c.enabled {
            return Err(format!("{:?} is greyed out right now", c.name));
        }
        let request = |action, data| {
            egui::Event::AccessKitActionRequest(accesskit::ActionRequest {
                action,
                target_tree: accesskit::TreeId::ROOT,
                target_node: c.node,
                data,
            })
        };
        let events = &mut ed.screen.events;
        match (&call.drag, &call.value) {
            (Some([from, to]), _) => {
                let at = |[x, y]: [f32; 2]| c.rect.lerp_inside(egui::vec2(x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)));
                let (a, b) = (at(*from), at(*to));
                if !ctx.content_rect().contains(a) {
                    return Err(format!("{:?} is scrolled out of view", c.name));
                }
                ed.screen.reach = Some(Reach::Panel);
                ed.screen.pointer = path(&[a, b], egui::PointerButton::Primary, 1);
                self.done = format!("Dragged in {:?}", c.name);
            }
            (None, None) => {
                events.push(request(accesskit::Action::Click, None));
                self.done = format!("Pressed {:?}", c.name);
            }
            (None, Some(value)) => {
                self.done = format!("Set {:?} to {}", c.name, value.to_string().trim_matches('"'));
                match (c.kind, value) {
                    ("checkbox" | "choice" | "section" | "button", Value::Bool(on)) => {
                        if c.on.unwrap_or(false) != *on {
                            events.push(request(accesskit::Action::Click, None));
                        }
                    }
                    ("slider" | "number", _) if c.value.is_none() && c.range.is_none() => {
                        return Err("this one is worked by dragging: pass `drag`".into());
                    }
                    ("slider" | "number", value) => {
                        let n = value.as_f64().or_else(|| value.as_str()?.trim().parse().ok());
                        let n = n.filter(|n| n.is_finite()).ok_or("`value` must be a number for this control")?;
                        events.push(request(accesskit::Action::SetValue, Some(accesskit::ActionData::NumericValue(n))));
                    }
                    ("text", Value::String(text)) => {
                        let data = accesskit::ActionData::Value(text.as_str().into());
                        events.push(request(accesskit::Action::SetValue, Some(data)));
                    }
                    ("list", _) => {
                        return Err("press the list to open it, then press one of the choices it shows".into());
                    }
                    (kind, _) => return Err(format!("a {kind} can't take that value")),
                }
            }
        }
        self.target = Some(c);
        Ok(())
    }

    /// What came of it.
    fn report(&mut self, ed: &mut Editor, ctx: &egui::Context) -> ToolResult {
        if let Some(why) = ed.screen.refused {
            return ToolResult::error(format!("Not done: that {why}"));
        }
        let mut v = json!({"done": self.done});
        if !ed.status.is_empty() {
            v["status"] = json!(ed.status);
        }
        let now = self.target.as_ref().and_then(|t| ed.screen.controls.iter().find(|c| c.node == t.node));
        if let Some(now) = now {
            v["control"] = now.json();
        }
        let opened: Vec<&String> = ed.screen.windows.iter().filter(|w| !self.windows.contains(w)).collect();
        let closed: Vec<&String> = self.windows.iter().filter(|w| !ed.screen.windows.contains(w)).collect();
        if !opened.is_empty() {
            v["windows_opened"] = json!(opened);
        }
        if !closed.is_empty() {
            v["windows_closed"] = json!(closed);
        }
        if ed.screen.chooser || crate::dialogs::chooser_title().is_some() {
            v["ask_user"] = json!("A file chooser is open on the user's screen: ask them to pick the file.");
        }
        // A list's choices, a menu's items, what a section holds.
        let fresh: Vec<Value> = ed
            .screen
            .controls
            .iter()
            .filter(|c| !self.seen.contains(&c.node) && !opened.contains(&&c.window))
            .filter(|c| !c.name.is_empty() && users_own(ctx, ed, c).is_none())
            .take(MOST_FRESH)
            .map(Control::json)
            .collect();
        if !fresh.is_empty() {
            v["appeared"] = json!(fresh);
        }
        ToolResult::ok(v.to_string())
    }
}

fn list(ctx: &egui::Context, ed: &Editor, window: Option<&str>, query: Option<&str>) -> Value {
    let s = &ed.screen;
    let mut out = Vec::new();
    let mut more = 0;
    for c in &s.controls {
        let inside = window.is_none_or(|w| c.window.to_lowercase().contains(&w.trim().to_lowercase()));
        let hay =
            [&*c.window, c.kind, &*c.name, c.near.as_deref().unwrap_or(""), c.about.as_deref().unwrap_or("")].join(" ");
        let nameless = c.name.is_empty() && matches!(c.kind, "button" | "area");
        if !inside || nameless || query.is_some_and(|q| !oxy_mcp::control::matches_query(q, &hay)) {
            continue;
        }
        if users_own(ctx, ed, c).is_some() {
            continue;
        }
        if out.len() == MOST {
            more += 1;
            continue;
        }
        out.push(c.json());
    }
    let mut v = json!({"windows": s.windows, "count": out.len(), "controls": out});
    if more > 0 {
        v["more"] = json!(format!("{more} more; narrow it with window or query"));
    }
    v
}

fn find<'a>(controls: &'a [Control], call: &ControlUse) -> Result<&'a Control, String> {
    if let Some(id) = &call.id {
        return controls
            .iter()
            .find(|c| c.id() == *id)
            .ok_or_else(|| format!("no control `{id}` on the screen now; screen_controls lists what there is"));
    }
    let want = normalize_path(call.name.as_deref().unwrap_or_default());
    let inside = |c: &&Control| {
        call.window.as_deref().is_none_or(|w| c.window.to_lowercase().contains(&w.trim().to_lowercase()))
    };
    let fits = |exact: bool| -> Vec<&'a Control> {
        controls
            .iter()
            .filter(inside)
            .filter(|c| {
                let name = normalize_path(&c.name);
                if exact { name == want } else { !name.is_empty() && name.starts_with(&want) }
            })
            .collect()
    };
    let mut found = fits(true);
    if found.is_empty() {
        found = fits(false);
    }
    match found.as_slice() {
        [one] => Ok(one),
        [] => Err(format!("no control named {want:?} on the screen now; screen_controls lists what there is")),
        many => {
            let one = |c: &&Control| {
                let near = c.near.as_ref().map(|n| format!(" beside {n}")).unwrap_or_default();
                format!("{}{near} in {} ({})", c.name, c.window, c.id())
            };
            let ids: Vec<String> = many.iter().take(12).map(one).collect();
            Err(format!("{} controls have that name; use an id: {}", many.len(), ids.join(", ")))
        }
    }
}

/// Move, press, follow the points and let go, spread over frames.
fn path(points: &[egui::Pos2], button: egui::PointerButton, clicks: u32) -> VecDeque<Pointer> {
    let mut out = VecDeque::from([Pointer::Move(points[0])]);
    let length: f32 = points.windows(2).map(|p| p[0].distance(p[1])).sum();
    let steps = ((length / 6.0) as usize).clamp(points.len().max(2), GESTURE_FRAMES.max(points.len()));
    for click in 0..clicks.max(1) {
        out.push_back(Pointer::Press(button));
        if click == 0 && points.len() > 1 {
            for pair in points.windows(2) {
                let n = ((pair[0].distance(pair[1]) / length.max(1.0) * steps as f32).ceil() as usize).max(1);
                out.extend((1..=n).map(|i| Pointer::Move(pair[0].lerp(pair[1], i as f32 / n as f32))));
            }
        }
        out.push_back(Pointer::Release(button));
    }
    out
}

fn gesture(
    ed: &mut Editor,
    ctx: &egui::Context,
    points: &[[f32; 2]],
    button: GestureButton,
    modifiers: crate::editor::Modifiers,
    clicks: u32,
) -> Result<(), String> {
    // Viewport pixels, as in a snapshot, to the screen's points.
    let [x, y, w, h] = ed.canvas_full;
    if let Some(p) = points.iter().find(|p| p[0] < 0.0 || p[1] < 0.0 || p[0] > w || p[1] > h) {
        return Err(format!("{p:?} is outside the viewport, which is {w:.0}×{h:.0} pixels"));
    }
    let first = glam::vec2(x + points[0][0], y + points[0][1]);
    if crate::touch_input::ui_owns_press(ctx, first, ed.canvas_full) {
        return Err("a window or bar covers that point; start somewhere clear, or close the window".into());
    }
    let ppp = ctx.pixels_per_point().max(0.01);
    let at: Vec<egui::Pos2> = points.iter().map(|p| egui::pos2((x + p[0]) / ppp, (y + p[1]) / ppp)).collect();
    let button = match button {
        GestureButton::Primary => egui::PointerButton::Primary,
        GestureButton::Secondary => egui::PointerButton::Secondary,
    };
    ed.screen.reach = Some(Reach::View);
    ed.screen.held = Some(modifiers);
    ed.screen.pointer = path(&at, button, clicks);
    Ok(())
}
