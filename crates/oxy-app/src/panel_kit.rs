//! Layout helpers for side panels and tool windows: label and control rows
//! that line up, and buttons in even columns.
//!
//! Panels scroll up and down only, so nothing in them may be wider than the
//! panel. Every helper here takes the width there is and divides it: labels
//! share one column, controls fill the rest to the same right edge, and a row
//! of buttons becomes equal cells. When the panel gets narrower they go to
//! fewer columns instead of running off the edge.

use egui::{Align, Direction, Layout, RichText, TextStyle, TextWrapMode, Ui, UiBuilder, WidgetText, vec2};

/// Keep a floating window on the screen: never wider or taller than there is
/// room for, its contents scrolling up and down past that.
pub(crate) trait FitScreen {
    fn fit_screen(self, ctx: &egui::Context) -> Self;
}

impl FitScreen for egui::Window<'_> {
    fn fit_screen(self, ctx: &egui::Context) -> Self {
        let screen = ctx.content_rect().size();
        // Room for the title bar and the window's own margins.
        self.max_width((screen.x - 40.0).max(200.0)).max_height((screen.y - 84.0).max(120.0)).vscroll(true)
    }
}

/// Share of a form row taken by its label.
const LABEL_SHARE: f32 = 0.34;
/// Asked for as the slider width inside a form: "all there is" (see `widgets::Bar`).
pub(crate) const FILL: f32 = 4096.0;

/// Width of the label column in a form `avail` points wide.
fn label_width(avail: f32) -> f32 {
    (avail * LABEL_SHARE).clamp(56.0, 132.0)
}

/// Smallest width of a number box, so the boxes of a form line up.
fn value_width(ui: &Ui) -> f32 {
    ui.spacing().interact_size.y * 1.3 + 14.0
}

/// One row: `label` in the label column, then `add` in what is left. Sliders
/// and menus inside fill to the right edge; several small controls wrap.
pub(crate) fn row<R>(ui: &mut Ui, label: impl Into<WidgetText>, add: impl FnOnce(&mut Ui) -> R) -> R {
    let avail = ui.available_width();
    let h = ui.spacing().interact_size.y;
    let gap = ui.spacing().item_spacing.x.min(8.0);
    let label_w = label_width(avail);
    let rest = (avail - label_w - gap).max(40.0);
    let value_w = value_width(ui);
    let label = label.into();
    ui.allocate_ui_with_layout(vec2(avail, h), Layout::left_to_right(Align::Min), |ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.allocate_ui_with_layout(vec2(label_w, h), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_size(vec2(label_w, h));
            ui.set_max_width(label_w);
            ui.add(egui::Label::new(label).wrap_mode(TextWrapMode::Wrap));
        });
        ui.allocate_ui_with_layout(vec2(rest, h), Layout::left_to_right(Align::Center).with_main_wrap(true), |ui| {
            ui.set_max_width(rest);
            let s = ui.spacing_mut();
            s.slider_width = FILL;
            s.combo_width = rest;
            s.interact_size.x = value_w;
            s.item_spacing.y = s.item_spacing.y.min(6.0);
            ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
            add(ui)
        })
        .inner
    })
    .inner
}

/// Equal cells across the width, filled left to right, top to bottom.
pub(crate) struct Cells<'a> {
    ui: &'a mut Ui,
    cols: usize,
    next: usize,
    row: egui::Rect,
}

impl Cells<'_> {
    pub(crate) fn ui(&self) -> &Ui {
        self.ui
    }

    /// The next cell. A button added in it fills it.
    pub(crate) fn cell<R>(&mut self, add: impl FnOnce(&mut Ui) -> R) -> R {
        let gap = cell_gap(self.ui);
        let col = self.next % self.cols;
        if col == 0 {
            let size = vec2(self.ui.available_width(), self.ui.spacing().interact_size.y);
            self.row = self.ui.allocate_space(size).1;
        }
        let w = (self.row.width() - gap * (self.cols - 1) as f32) / self.cols as f32;
        let rect = egui::Rect::from_min_size(
            self.row.min + vec2(col as f32 * (w + gap), 0.0),
            vec2(w.max(1.0), self.row.height()),
        );
        self.next += 1;
        let builder = UiBuilder::new()
            .id_salt(("cell", self.next))
            .max_rect(rect)
            .layout(Layout::centered_and_justified(Direction::TopDown));
        let mut child = self.ui.new_child(builder);
        compact_buttons(&mut child);
        child.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
        add(&mut child)
    }

    /// A plain button in the next cell; `on` greys it.
    pub(crate) fn button(&mut self, on: bool, label: &str, tip: impl Into<String>) -> bool {
        let tip = tip.into();
        self.cell(|ui| crate::tips::hover(ui.add_enabled(on, egui::Button::new(label)), tip).clicked())
    }

    /// A choice in the next cell, filled while `selected`.
    pub(crate) fn choice(&mut self, selected: bool, label: &str, tip: impl Into<String>) -> bool {
        let tip = tip.into();
        self.cell(|ui| {
            // With a frame, so an unselected choice still looks like a button.
            let r = crate::widgets::choice_button(ui, selected, RichText::new(label), |b| {
                b.frame_when_inactive(true).frame(true)
            });
            crate::tips::hover(r, tip).clicked()
        })
    }
}

fn cell_gap(ui: &Ui) -> f32 {
    ui.spacing().item_spacing.x.min(8.0)
}

/// Text size and side padding of buttons in cells: a little under the panel's
/// own, so two fit side by side in a tablet's settings panel.
fn compact_buttons(ui: &mut Ui) {
    let size = cell_text(ui);
    if let Some(f) = ui.style_mut().text_styles.get_mut(&TextStyle::Button) {
        f.size = size;
    }
    ui.spacing_mut().button_padding.x = 5.0;
}

fn cell_text(ui: &Ui) -> f32 {
    let body = TextStyle::Button.resolve(ui.style()).size;
    if crate::widgets::touch_sized(ui) { body.min(12.5) } else { body }
}

/// How many columns (at most `max`) hold every one of `labels` in full.
pub(crate) fn columns_for(ui: &Ui, labels: &[&str], max: usize) -> usize {
    let mut font = TextStyle::Button.resolve(ui.style());
    font.size = cell_text(ui);
    let widest = labels
        .iter()
        .map(|l| ui.painter().layout_no_wrap((*l).to_owned(), font.clone(), egui::Color32::WHITE).size().x)
        .fold(0.0, f32::max)
        + 10.0;
    let gap = cell_gap(ui);
    (((ui.available_width() + gap) / (widest + gap)).floor() as usize).clamp(1, max.max(1))
}

/// Lay out `add`'s cells in `cols` equal columns.
pub(crate) fn cells<R>(ui: &mut Ui, cols: usize, add: impl FnOnce(&mut Cells<'_>) -> R) -> R {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = ui.spacing().item_spacing.y.min(8.0);
        let mut c = Cells { ui, cols: cols.max(1), next: 0, row: egui::Rect::NOTHING };
        add(&mut c)
    })
    .inner
}

/// `text` cut with "…" to fit a collapsing header in `ui`: headers never wrap
/// or shorten their title themselves, so a long one widens its window.
pub(crate) fn header_text(ui: &Ui, text: &str) -> String {
    let font = TextStyle::Button.resolve(ui.style());
    let room = ui.available_width() - ui.spacing().indent - 2.0 * ui.spacing().button_padding.x - 4.0;
    let width = |s: &str| ui.painter().layout_no_wrap(s.to_owned(), font.clone(), egui::Color32::WHITE).size().x;
    if width(text) <= room {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut fits, mut too_long) = (0, chars.len());
    while fits + 1 < too_long {
        let n = (fits + too_long) / 2;
        let cut: String = chars[..n].iter().collect::<String>() + "…";
        if width(&cut) <= room { fits = n } else { too_long = n }
    }
    chars[..fits].iter().collect::<String>() + "…"
}

/// A small heading over a group of rows.
pub(crate) fn caption(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).strong().small());
}

/// A short explanation under a control.
pub(crate) fn note(ui: &mut Ui, text: impl Into<String>) {
    ui.add(egui::Label::new(RichText::new(text).weak().small()).wrap());
}
