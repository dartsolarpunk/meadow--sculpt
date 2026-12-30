//! Android's on-screen keyboard, talking to a real text field.
//!
//! A keyboard only offers its microphone, suggestions and corrections to a
//! field it can read and edit. The app draws its own text fields, so Android
//! gets a stand-in (`MeadowActivity`) with the same text and cursor. What the
//! keyboard does there is repeated here as the smallest change that gives the
//! same text, and what changes here goes back to the stand-in.

use egui::accesskit;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

/// The text field being typed in. Offsets count UTF-16 units, as Android does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// Goes up whenever the app changes the text, so an edit the keyboard
    /// made before it knew is dropped.
    pub version: i32,
    pub text: String,
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
    /// Bring the keyboard up (again).
    pub show: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Line = 0,
    Paragraph = 1,
    Password = 2,
}

/// What the keyboard did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typed {
    Text {
        version: i32,
        text: String,
        start: usize,
        end: usize,
    },
    Enter {
        version: i32,
    },
    /// It covers this many pixels at the bottom of the window (0: it's away).
    Covers(u32),
}

/// What the keyboard covers now, in pixels.
static COVERED: AtomicU32 = AtomicU32::new(0);

static TYPED: Mutex<VecDeque<Typed>> = Mutex::new(VecDeque::new());

/// Called on the thread that waits for the keyboard.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn typed(what: Typed) {
    if let Typed::Covers(px) = what {
        COVERED.store(px, Ordering::Relaxed);
        return;
    }
    TYPED.lock().unwrap_or_else(|e| e.into_inner()).push_back(what);
}

/// The interface keeps above the keyboard, so the field being typed in shows.
pub(crate) fn make_room(raw: &mut egui::RawInput, ppp: f32) {
    let bottom = COVERED.load(Ordering::Relaxed) as f32 / ppp.max(0.01);
    let height = raw.screen_rect.map_or(f32::INFINITY, |r| r.height());
    // Never less than a strip, whatever a keyboard claims.
    let bottom = bottom.min((height - 160.0).max(0.0));
    raw.safe_area_insets = Some(egui::SafeAreaInsets(egui::epaint::MarginF32 { bottom, ..Default::default() }));
}

/// The app's side: which field has the keyboard, and what both sides last agreed on.
#[derive(Default)]
pub struct Keyboard {
    now: Option<Now>,
    version: i32,
    queue: VecDeque<Typed>,
    /// Where the keyboard put the cursor in the edit applied this frame.
    caret: Option<(usize, usize)>,
}

struct Now {
    id: egui::Id,
    kind: Kind,
    /// In characters, as egui counts.
    text: String,
    sel: (usize, usize),
}

impl Keyboard {
    /// Before the UI runs: repeat what the keyboard did in the focused field.
    pub fn before(&mut self, ctx: &egui::Context, events: &mut Vec<egui::Event>) {
        self.queue.extend(std::mem::take(&mut *TYPED.lock().unwrap_or_else(|e| e.into_inner())));
        self.replay(ctx, events);
    }

    fn replay(&mut self, ctx: &egui::Context, events: &mut Vec<egui::Event>) {
        let mut latest = None;
        let mut enter = false;
        while let Some(next) = self.queue.pop_front() {
            match next {
                Typed::Text { version, text, start, end } if version == self.version => {
                    latest = Some((text, start, end));
                }
                Typed::Enter { version } if version == self.version => {
                    enter = true;
                    break;
                }
                _ => {}
            }
        }
        if !self.queue.is_empty() {
            ctx.request_repaint();
        }
        let Some(now) = &mut self.now else { return };
        if let Some((text, start, end)) = latest {
            let sel = (chars(&text, start), chars(&text, end));
            let (from, to, with) = change(&now.text, &text);
            if from != to || !with.is_empty() {
                select(ctx, now.id, from, to);
                events.push(egui::Event::AccessKitActionRequest(accesskit::ActionRequest {
                    action: accesskit::Action::ReplaceSelectedText,
                    target_tree: accesskit::TreeId::ROOT,
                    target_node: now.id.accesskit_id(),
                    data: Some(accesskit::ActionData::Value(with.into())),
                }));
            }
            now.text = text;
            now.sel = sel;
            self.caret = Some(sel);
        }
        if enter {
            for pressed in [true, false] {
                events.push(egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
    }

    /// After the UI ran: what Android has to be told, if anything. The outer
    /// `None` is nothing new; `Some(None)` puts the keyboard away.
    pub fn after(&mut self, ctx: &egui::Context, out: &egui::PlatformOutput) -> Option<Option<Field>> {
        let caret = self.caret.take();
        let focused = ctx.memory(|m| m.focused());
        let (Some(ime), Some(id)) = (&out.ime, focused) else {
            return self.now.take().map(|_| None);
        };
        if let Some((start, end)) = caret {
            select(ctx, id, start, end);
        }
        // The text as the field shows it, from the accessibility tree.
        let node = out
            .accesskit_update
            .as_ref()
            .and_then(|u| u.nodes.iter().find(|(n, _)| *n == id.accesskit_id()))
            .map(|(_, node)| node);
        let Some(node) = node else {
            ctx.enable_accesskit();
            ctx.request_repaint();
            return None;
        };
        let kind = match node.role() {
            accesskit::Role::PasswordInput => Kind::Password,
            accesskit::Role::MultilineTextInput => Kind::Paragraph,
            _ => Kind::Line,
        };
        let shown = node.value().unwrap_or_default();
        let count = shown.chars().count();
        let sel = egui::TextEdit::load_state(ctx, id)
            .and_then(|s| s.cursor.char_range())
            .map(|r| r.sorted_cursors().map(|c| usize::from(c.index).min(count)))
            .map_or((count, count), |[a, b]| (a, b));
        let tapped = ctx.input(|i| i.pointer.any_click())
            && ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| ime.rect.contains(p));
        let same_text = |now: &Now| match kind {
            // Dots stand for what was typed.
            Kind::Password => now.text.chars().count() == count,
            _ => now.text == shown,
        };
        let (new, agreed) = match &self.now {
            Some(now) if now.id == id => (false, same_text(now) && now.sel == sel),
            _ => (true, false),
        };
        if agreed && !tapped {
            return None;
        }
        if !agreed {
            self.version = self.version.wrapping_add(1);
            self.now = Some(Now { id, kind, text: shown.to_owned(), sel });
        }
        let now = self.now.as_ref()?;
        Some(Some(Field {
            version: self.version,
            start: utf16(&now.text, now.sel.0),
            end: utf16(&now.text, now.sel.1),
            text: now.text.clone(),
            kind: now.kind,
            show: new || tapped,
        }))
    }
}

fn select(ctx: &egui::Context, id: egui::Id, from: usize, to: usize) {
    use egui::text::{CCursor, CCursorRange};
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(from), CCursor::new(to))));
    egui::TextEdit::store_state(ctx, id, state);
}

/// The one change that turns `old` into `new`: replace characters
/// `from..to` of `old` with the returned text.
fn change(old: &str, new: &str) -> (usize, usize, String) {
    let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let front = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let back = a[front..].iter().rev().zip(b[front..].iter().rev()).take_while(|(x, y)| x == y).count();
    (front, a.len() - back, b[front..b.len() - back].iter().collect())
}

/// Characters before UTF-16 offset `at`.
fn chars(text: &str, at: usize) -> usize {
    let mut units = 0;
    text.chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= at
        })
        .count()
}

fn utf16(text: &str, chars: usize) -> usize {
    text.chars().take(chars).map(char::len_utf16).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field in the app and Android's stand-in for it.
    struct Pair {
        ctx: egui::Context,
        keyboard: Keyboard,
        text: String,
        single_line: bool,
        password: bool,
        clear: bool,
        android: Option<Field>,
        entered: usize,
    }

    impl Pair {
        fn new() -> Self {
            let mut p = Self {
                ctx: egui::Context::default(),
                keyboard: Keyboard::default(),
                text: String::new(),
                single_line: false,
                password: false,
                clear: false,
                android: None,
                entered: 0,
            };
            p.frame(vec![]);
            p.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("field")));
            p.settle();
            p
        }

        fn frame(&mut self, typed: Vec<Typed>) {
            let mut events = Vec::new();
            self.keyboard.queue.extend(typed);
            self.keyboard.replay(&self.ctx, &mut events);
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))),
                events,
                ..Default::default()
            };
            let (text, single, password) = (&mut self.text, self.single_line, self.password);
            let entered = &mut self.entered;
            let clear = std::mem::take(&mut self.clear);
            let mut out = self.ctx.run_ui(raw, |ui| {
                let edit = if single { egui::TextEdit::singleline(text) } else { egui::TextEdit::multiline(text) };
                ui.add(edit.password(password).id(egui::Id::unique("field")));
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    *entered += 1;
                }
                if clear {
                    text.clear();
                }
            });
            out.textures_delta.clear();
            if let Some(told) = self.keyboard.after(&self.ctx, &out.platform_output) {
                self.android = told;
            }
        }

        fn settle(&mut self) {
            for _ in 0..3 {
                self.frame(vec![]);
            }
        }

        /// The keyboard makes the text `text` with the cursor at its end.
        fn types(&self, text: &str) -> Typed {
            let at = text.encode_utf16().count();
            Typed::Text { version: self.android.as_ref().unwrap().version, text: text.into(), start: at, end: at }
        }
    }

    #[test]
    fn dictation_that_keeps_rewriting_itself_ends_up_the_same_on_both_sides() {
        let mut p = Pair::new();
        let field = p.android.clone().expect("the keyboard comes up");
        assert!(field.show && field.kind == Kind::Paragraph && field.text.is_empty(), "{field:?}");
        for heard in ["make", "make the", "make the years", "make the ears", "Make the ears bigger 🐈"] {
            let typed = p.types(heard);
            p.frame(vec![typed]);
            assert_eq!(p.text, heard);
        }
        p.settle();
        assert_eq!(p.android.as_ref().unwrap(), &field, "nothing to correct, so the keyboard is left alone");
        // Several edits in one slow frame, with the cursor put back in the middle.
        let version = field.version;
        let first = p.types("Make the ears big 🐈");
        let second = Typed::Text { version, text: "Make both ears big 🐈".into(), start: 9, end: 9 };
        p.frame(vec![first, second]);
        assert_eq!(p.text, "Make both ears big 🐈");
        let third = Typed::Text { version, text: "Make both cat ears big 🐈".into(), start: 13, end: 13 };
        p.frame(vec![third]);
        assert_eq!(p.text, "Make both cat ears big 🐈");
        p.settle();
        assert_eq!(p.android.as_ref().unwrap(), &field);
        // Erasing everything.
        let nothing = p.types("");
        p.frame(vec![nothing]);
        assert_eq!(p.text, "");
    }

    #[test]
    fn what_the_app_changes_reaches_the_keyboard_and_older_typing_is_dropped() {
        let mut p = Pair::new();
        let (hello, enter) = (p.types("hello"), Typed::Enter { version: p.android.as_ref().unwrap().version });
        // Enter after the text, both in one frame; the app sends and empties the box.
        p.clear = true;
        let late = p.types("hello there");
        p.frame(vec![hello, enter]);
        assert_eq!((p.entered, p.text.as_str()), (1, ""));
        p.settle();
        let field = p.android.clone().unwrap();
        assert_eq!((field.text.as_str(), field.start, field.show), ("", 0, false));
        p.frame(vec![late]);
        assert_eq!(p.text, "", "typed for the text that was sent");
        // Leaving the field puts the keyboard away.
        p.ctx.memory_mut(|m| m.surrender_focus(egui::Id::unique("field")));
        p.settle();
        assert_eq!(p.android, None);
    }

    #[test]
    fn single_lines_and_passwords_keep_their_rules() {
        let mut p = Pair::new();
        p.single_line = true;
        let two = p.types("one\ntwo");
        p.frame(vec![two]);
        p.settle();
        assert_eq!(p.text, "one two");
        assert_eq!(p.android.as_ref().unwrap().text, "one two");

        let mut p = Pair::new();
        (p.single_line, p.password) = (true, true);
        p.settle();
        let before = p.android.clone().unwrap();
        for typed in ["s", "se", "sec"] {
            let t = p.types(typed);
            p.frame(vec![t]);
        }
        p.settle();
        assert_eq!(p.text, "sec");
        assert_eq!(p.android.unwrap().version, before.version, "fast typing isn't interrupted");
    }

    #[test]
    fn the_smallest_change_and_offsets() {
        assert_eq!(change("abcd", "abXd"), (2, 3, "X".into()));
        assert_eq!(change("aa", "aaa"), (2, 2, "a".into()));
        assert_eq!(change("abc", ""), (0, 3, String::new()));
        assert_eq!((chars("a🐈b", 3), utf16("a🐈b", 2)), (2, 3));
    }
}
