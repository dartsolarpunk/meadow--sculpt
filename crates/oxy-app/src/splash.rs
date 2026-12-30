//! The start splash: a card over the app with the night meadow from the Meadow Sculpt icon
//! coming to life, the wordmark and version, and a panel of ways to begin (new sculpt from a
//! base shape, open, import, recover unsaved work, recent files) plus a few help links.
//!
//! It opens every time the app starts while `show_splash` is on (Settings), and from
//! Help > Show splash screen. A click or tap beside the card, Esc (Back on Android) or any of its
//! actions closes it; a tap on the picture skips to the settled scene. The "Don't show this
//! again" box at its bottom left turns `show_splash` off.
//!
//! The scene's layers (tree, meadow, bloom with the mantis, hummingbird, two butterflies) are
//! rendered offline from the icon's point clouds by `packaging/meadow/intro/` and embedded as
//! WebP. The sky, its glow, the stars and the fireflies are drawn live with egui's painter. The
//! layers become textures only while the card is open, and it repaints only then.

use crate::editor::{Editor, Pending};
use crate::ui::UiAction;
use crate::widgets::SwitchExt as _;
use crate::widgets::{self, Icon};
use egui::{Color32, Pos2, Rect, Ui, Vec2, pos2, vec2};
use std::sync::{Arc, Mutex};

/// When the scene's arrival has finished and it settles into a gentle loop, in seconds.
pub const SETTLED: f32 = 4.4;
/// How long the card takes to fade in.
const FADE_IN: f32 = 0.25;
/// The size of the frame the layers were rendered in (art pixels).
const ART: Vec2 = vec2(1536.0, 1024.0);
/// The picture's shape: 16:10.
const IMAGE_ASPECT: f32 = 1.6;
/// The lower panel's height when it sits under the picture with its two columns side by side.
const PANEL_HEIGHT: f32 = 252.0;
/// Below this width the panel's columns stack (and scroll).
const TWO_COLUMNS_MIN: f32 = 500.0;

/// The splash while it is open.
#[derive(Clone, Debug, PartialEq)]
pub struct Splash {
    /// Seconds into the scene. Advances only once the layers are loaded, and by at most a tenth
    /// of a second a frame, so a pause (the app sent to the background) doesn't jump.
    pub t: f32,
    /// Seconds since the card opened (its fade-in).
    pub shown: f32,
    /// Held at `t` (automated screenshots, `--splash-at`).
    pub frozen: bool,
}

impl Default for Splash {
    fn default() -> Self {
        Self::new()
    }
}

impl Splash {
    pub fn new() -> Self {
        Self { t: 0.0, shown: 0.0, frozen: false }
    }

    /// A splash held at `t` seconds, for screenshots.
    pub fn frozen_at(t: f32) -> Self {
        Self { t: t.max(0.0), shown: FADE_IN, frozen: true }
    }

    pub fn advance(&mut self, dt: f32) {
        if !self.frozen && dt.is_finite() {
            let dt = dt.clamp(0.0, 0.1);
            self.t += dt;
            self.shown += dt;
        }
    }

    /// A tap on the picture: skip the arrival to the settled scene.
    pub fn skip_arrival(&mut self) {
        if !self.frozen && self.t < SETTLED {
            self.t = SETTLED;
        }
    }

    /// How opaque the card and the dim behind it are.
    pub fn opacity(&self) -> f32 {
        if self.frozen { 1.0 } else { smooth(self.shown / FADE_IN) }
    }
}

impl Editor {
    /// Open the splash (Help > Show splash screen, or the start).
    pub fn open_splash(&mut self) {
        self.splash = Some(Splash::new());
    }

    /// Close the splash. Its textures are freed by the next `draw`.
    pub fn close_splash(&mut self) {
        self.splash = None;
    }

    /// At startup: open the splash while it is wanted. `saves_settings` is false for runs that
    /// neither read nor write the settings file (automated screenshots), which never show it.
    /// Only called when the app starts, never when Android brings the running app back.
    pub fn startup_splash(&mut self, saves_settings: bool) {
        if saves_settings && self.show_splash {
            self.open_splash();
        }
    }
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn ease_out(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
}

/// 0 before `start`, rising smoothly to 1 over `len` seconds.
fn ramp(t: f32, start: f32, len: f32) -> f32 {
    smooth((t - start) / len)
}

/// Where the card's parts go on a screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardLayout {
    pub card: Rect,
    /// The animated picture (16:10).
    pub image: Rect,
    /// The actions and links.
    pub panel: Rect,
    /// The panel is beside the picture (a short, wide screen) rather than under it.
    pub side: bool,
}

/// Lay the card out on `screen`: centred, as large as fits up to a comfortable size, with the
/// panel under the picture, or beside it on short wide screens (phones held sideways).
pub fn layout(screen: Rect) -> CardLayout {
    let margin = (screen.width().min(screen.height()) * 0.04).clamp(8.0, 32.0);
    let avail = screen.shrink(margin);
    let pad = 8.0;
    let side = avail.height() < 600.0 && avail.width() > avail.height() * 1.5;
    let (card_size, image_size, panel_size) = if side {
        let panel_w = (avail.width() * 0.4).clamp(260.0, 360.0);
        let image_w = (avail.width() - panel_w - pad * 2.0).min((avail.height() - pad * 2.0) * IMAGE_ASPECT).max(80.0);
        let image_h = image_w / IMAGE_ASPECT;
        let h = (image_h + pad * 2.0).max(avail.height().min(300.0));
        (vec2(image_w + panel_w + pad * 2.0, h), vec2(image_w, image_h), vec2(panel_w, h - pad * 2.0))
    } else {
        let narrow = avail.width() < TWO_COLUMNS_MIN + pad * 2.0;
        // Stacked columns scroll, so the panel takes about half of a narrow screen.
        let panel_h = if narrow { (avail.height() * 0.5).clamp(200.0, 420.0) } else { PANEL_HEIGHT };
        let w =
            (avail.width() - pad * 2.0).min(840.0).min((avail.height() - panel_h - pad * 2.0) * IMAGE_ASPECT).max(80.0);
        let image_h = w / IMAGE_ASPECT;
        (vec2(w + pad * 2.0, image_h + panel_h + pad * 2.0), vec2(w, image_h), vec2(w, panel_h))
    };
    let card = Rect::from_center_size(screen.center(), card_size);
    let image = Rect::from_min_size(card.min + vec2(pad, pad), image_size);
    let panel = if side {
        Rect::from_min_size(pos2(image.right() + pad, card.top() + pad), panel_size)
    } else {
        Rect::from_min_size(pos2(image.left(), image.bottom()), panel_size)
    };
    CardLayout { card, image, panel, side }
}

/// The layers, back to front, with where each sits in the art frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Layer {
    Tree,
    Meadow,
    Bloom,
    Bird,
    ButterflyA,
    ButterflyB,
}

const LAYERS: [(Layer, &[u8], [f32; 2]); 6] = [
    (Layer::Tree, include_bytes!("../assets/intro/tree.webp"), [733.0, 9.0]),
    (Layer::Meadow, include_bytes!("../assets/intro/meadow.webp"), [0.0, 490.0]),
    (Layer::Bloom, include_bytes!("../assets/intro/bloom.webp"), [665.0, 199.0]),
    (Layer::Bird, include_bytes!("../assets/intro/bird.webp"), [235.0, 107.0]),
    (Layer::ButterflyA, include_bytes!("../assets/intro/bfly_a.webp"), [638.0, 108.0]),
    (Layer::ButterflyB, include_bytes!("../assets/intro/bfly_b.webp"), [378.0, 568.0]),
];

/// The hummingbird layer is a grid of `BIRD_FRAMES` frames of one wing stroke (`BIRD_COLUMNS`
/// a row), rendered with the studio site's hovering figure-eight and motion smear.
const BIRD_FRAMES: usize = 8;
const BIRD_COLUMNS: usize = 4;
/// Wing beats per second: far faster than the eye can follow, like a real hummingbird.
const WING_BEATS: f32 = 19.0;

/// The wing-stroke frame to draw at `t`, the frame just before it (drawn faintly over it so
/// the stroke reads as a blur at any frame rate), and that ghost's opacity.
fn bird_frames(t: f32) -> (usize, usize, f32) {
    let at = (t.max(0.0) * WING_BEATS * BIRD_FRAMES as f32).rem_euclid(BIRD_FRAMES as f32);
    let frame = (at as usize).min(BIRD_FRAMES - 1);
    let ghost = (frame + BIRD_FRAMES - 1) % BIRD_FRAMES;
    (frame, ghost, 0.45 * (1.0 - at.fract()) + 0.15)
}

/// The texture coordinates of wing-stroke frame `i` in the bird grid.
fn bird_uv(i: usize) -> Rect {
    let rows = BIRD_FRAMES.div_ceil(BIRD_COLUMNS);
    let (w, h) = (1.0 / BIRD_COLUMNS as f32, 1.0 / rows as f32);
    let (c, r) = ((i % BIRD_COLUMNS) as f32, (i / BIRD_COLUMNS) as f32);
    Rect::from_min_size(pos2(c * w, r * h), vec2(w, h))
}

/// Where the art frame goes in the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    /// Picture points per art pixel.
    scale: f32,
    /// The position of the art frame's top-left corner.
    origin: Pos2,
    /// The centre of the wordmark.
    title: Pos2,
    /// The wordmark's text height.
    title_size: f32,
}

fn place(image: Rect) -> Placement {
    let (w, h) = (image.width().max(1.0), image.height().max(1.0));
    // The scene takes most of the height with the wordmark in the sky above it; the meadow
    // repeats (mirrored) out to the sides.
    let scale = (h * 0.80 / ART.y).min(w / 1100.0);
    let origin = pos2(image.center().x - 768.0 * scale, image.bottom() - ART.y * scale);
    let sky = origin.y - image.top();
    let title_size = (h * 0.075).min(w * 0.05);
    let title = pos2(image.center().x, image.top() + (sky * 0.42).max(title_size * 0.9));
    Placement { scale, origin, title, title_size }
}

/// The decoded layers, and the GPU textures made from them on the UI thread.
enum Textures {
    Decoding(std::sync::mpsc::Receiver<Vec<egui::ColorImage>>),
    Ready(Vec<egui::TextureHandle>),
    Failed,
}

type Shared = Arc<Mutex<Option<Textures>>>;

fn textures_id() -> egui::Id {
    egui::Id::unique("meadow_splash_textures")
}

fn decode_layers() -> Vec<egui::ColorImage> {
    LAYERS
        .iter()
        .filter_map(|(layer, bytes, _)| match image::load_from_memory_with_format(bytes, image::ImageFormat::WebP) {
            Ok(img) => {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                Some(egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
            }
            Err(e) => {
                log::warn!("splash layer {layer:?} could not be decoded: {e}");
                None
            }
        })
        .collect()
}

/// The layer textures once they are ready. Decoding starts on a worker thread on the first call
/// (or right here for a frozen screenshot splash, which has only a few frames).
fn textures(ctx: &egui::Context, now: bool) -> Option<Vec<egui::TextureHandle>> {
    let shared: Shared = ctx.data_mut(|d| d.get_temp_mut_or_insert_with(textures_id(), Shared::default).clone());
    let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
    if state.is_none() {
        *state = Some(if now {
            Textures::Ready(upload(ctx, decode_layers()))
        } else {
            let (tx, rx) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new().name("splash-decode".into()).spawn(move || {
                let _ = tx.send(decode_layers());
            });
            match spawned {
                Ok(_) => Textures::Decoding(rx),
                Err(_) => Textures::Failed,
            }
        });
    }
    let next = match state.as_ref() {
        Some(Textures::Decoding(rx)) => match rx.try_recv() {
            Ok(images) => Some(Textures::Ready(upload(ctx, images))),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Textures::Failed),
        },
        _ => None,
    };
    if let Some(next) = next {
        *state = Some(next);
    }
    match state.as_ref() {
        Some(Textures::Ready(t)) => Some(t.clone()),
        // Without the layers the sky, stars and wordmark still play.
        Some(Textures::Failed) => Some(Vec::new()),
        _ => None,
    }
}

/// Whether the layer textures (or their decoding) are held.
fn holds_textures(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Shared>(textures_id()).is_some())
}

fn upload(ctx: &egui::Context, images: Vec<egui::ColorImage>) -> Vec<egui::TextureHandle> {
    if images.len() != LAYERS.len() {
        return Vec::new();
    }
    images
        .into_iter()
        .enumerate()
        .map(|(i, img)| ctx.load_texture(format!("splash_layer_{i}"), img, egui::TextureOptions::LINEAR))
        .collect()
}

/// A small deterministic random sequence for the stars and fireflies.
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
}

/// `c` at opacity `a` (premultiplied).
fn fade(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}

/// An additive glow colour: premultiplied with zero alpha, it brightens what is beneath.
fn glow(r: u8, g: u8, b: u8, a: f32) -> Color32 {
    let a = a.clamp(0.0, 1.0);
    Color32::from_rgba_premultiplied((r as f32 * a) as u8, (g as f32 * a) as u8, (b as f32 * a) as u8, 0)
}

/// What the splash's panel asked for this frame.
#[derive(Clone, Debug, PartialEq)]
enum Choice {
    New(&'static str),
    Platform(UiAction),
    Recover,
    Recent(std::path::PathBuf),
    Demo,
    Guide,
    Shortcuts,
    WhatsNew,
    About,
}

/// Draw the splash over the app if it is open, and do what it was asked. RETURNS: an action for
/// the platform layer (a file dialog), if one was chosen.
pub fn draw(ctx: &egui::Context, ed: &mut Editor) -> Option<UiAction> {
    let Some(splash) = ed.splash.as_mut() else {
        // Closed: free the layers until it opens again.
        if holds_textures(ctx) {
            ctx.data_mut(|d| d.remove::<Shared>(textures_id()));
        }
        return None;
    };
    let screen = ctx.content_rect();
    let frozen = splash.frozen;
    let layer_textures = textures(ctx, frozen);
    let loaded = layer_textures.is_some();
    if loaded {
        splash.advance(ctx.input(|i| i.stable_dt));
    }
    let splash = splash.clone();
    let opacity = splash.opacity();
    let l = layout(screen);
    let mut close = false;
    let mut choice = None;
    let mut show_again = ed.show_splash;
    let mut skip = false;
    egui::Area::new(egui::Id::unique("meadow_splash"))
        .order(egui::Order::Debug)
        .fixed_pos(screen.min)
        .constrain(false)
        .show(ctx, |ui| {
            // Beside the card: a light dim over the app; a click or tap there closes the splash.
            let outside = ui.allocate_rect(screen, egui::Sense::click_and_drag());
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha((115.0 * opacity) as u8));
            if outside.clicked() || outside.drag_started() {
                close = true;
            }
            paint_card_frame(ui, l.card, opacity);
            // The card itself takes clicks so they don't fall through to "outside".
            ui.allocate_rect(l.card, egui::Sense::click());
            let picture = ui.allocate_rect(l.image, egui::Sense::click());
            if picture.clicked() {
                skip = true;
            }
            let painter = ui.painter().with_clip_rect(l.image);
            paint_scene(&painter, l.image, &splash, layer_textures.as_deref().unwrap_or(&[]), loaded, opacity);
            paint_badge(ui, l.image, opacity);
            let mut panel =
                ui.new_child(egui::UiBuilder::new().max_rect(l.panel).layout(egui::Layout::top_down(egui::Align::Min)));
            panel.set_clip_rect(l.panel.intersect(screen));
            panel.multiply_opacity(opacity);
            panel_ui(&mut panel, ed, l, &mut show_again, &mut choice);
        });
    ed.show_splash = show_again;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close = true;
    }
    if skip && let Some(s) = ed.splash.as_mut() {
        s.skip_arrival();
    }
    let mut action = None;
    if let Some(choice) = choice {
        close = true;
        match choice {
            Choice::New(which) => {
                ed.request(Pending::New(which));
                // The welcome window's starting shapes were just used.
                ed.show_welcome = false;
            }
            Choice::Platform(a) => {
                action = Some(a);
                ed.show_welcome = false;
            }
            Choice::Recover => {
                if ed.recoverable.len() == 1 {
                    let r = ed.recoverable[0].clone();
                    ed.recover(&r);
                } else {
                    ed.recover_all();
                }
                ed.show_welcome = false;
            }
            Choice::Recent(p) => {
                ed.open_recent(&p);
                ed.show_welcome = false;
            }
            Choice::Demo => {
                ed.open_demo();
            }
            Choice::Guide => ed.guide.open = true,
            Choice::Shortcuts => ed.show_shortcuts = true,
            Choice::WhatsNew => {
                ctx.open_url(egui::OpenUrl::new_tab(format!("{}/blob/main/CHANGELOG.md", crate::support::REPO_URL)))
            }
            Choice::About => ed.show_about = true,
        }
    }
    if close {
        ed.close_splash();
        ctx.data_mut(|d| d.remove::<Shared>(textures_id()));
    } else if !frozen {
        // Animate only while the card is open.
        ctx.request_repaint();
    }
    action
}

/// The card's shadow and brushed-metal body (the theme's window colours elsewhere).
fn paint_card_frame(ui: &Ui, card: Rect, opacity: f32) {
    let p = ui.painter();
    let corner = 12.0;
    let shadow = egui::epaint::Shadow {
        offset: [0, 10],
        blur: 36,
        spread: 2,
        color: Color32::from_black_alpha((150.0 * opacity) as u8),
    };
    p.add(shadow.as_shape(card, corner));
    let v = ui.visuals();
    let base = fade(v.window_fill, opacity);
    if widgets::metal_style() {
        widgets::metal_surface(p, card, corner, base);
    } else {
        p.rect_filled(card, corner, base);
    }
    let stroke = egui::Stroke::new(1.0, fade(v.window_stroke.color, opacity));
    p.rect_stroke(card, corner, stroke, egui::StrokeKind::Inside);
}

/// The logo and the version in the picture's corners.
fn paint_badge(ui: &Ui, image: Rect, opacity: f32) {
    let size = (image.height() * 0.085).clamp(18.0, 34.0);
    let logo = Rect::from_min_size(image.min + vec2(size * 0.4, size * 0.4), Vec2::splat(size));
    if opacity > 0.99 {
        crate::title_bar::paint_logo(ui, logo);
    }
    let p = ui.painter().with_clip_rect(image);
    let font = egui::FontId::proportional((size * 0.42).clamp(10.0, 13.0));
    let text = format!("v{}", env!("CARGO_PKG_VERSION"));
    let at = image.right_bottom() - vec2(size * 0.4, size * 0.3);
    p.text(
        at + vec2(1.0, 1.0),
        egui::Align2::RIGHT_BOTTOM,
        &text,
        font.clone(),
        Color32::from_black_alpha((160.0 * opacity) as u8),
    );
    p.text(at, egui::Align2::RIGHT_BOTTOM, &text, font, fade(Color32::from_rgb(0xD8, 0xD2, 0xEC), opacity * 0.85));
    p.rect_stroke(
        image,
        6.0,
        egui::Stroke::new(1.0, Color32::from_white_alpha((22.0 * opacity) as u8)),
        egui::StrokeKind::Inside,
    );
}

/// One row in the panel: an icon and a label, highlighted under the pointer.
fn entry(ui: &mut Ui, icon: Option<Icon>, label: &str, width: f32) -> egui::Response {
    let h = 30.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, h), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        if response.hovered() || response.is_pointer_button_down_on() {
            ui.painter().rect_filled(rect, 6.0, v.widgets.hovered.weak_bg_fill);
            ui.painter().rect_stroke(
                rect,
                6.0,
                egui::Stroke::new(1.0, v.selection.stroke.color.gamma_multiply(0.6)),
                egui::StrokeKind::Inside,
            );
        }
        let mut x = rect.left() + 8.0;
        if let Some(icon) = icon {
            let ir = Rect::from_center_size(pos2(x + 9.0, rect.center().y), Vec2::splat(21.0));
            widgets::paint_icon(ui.painter(), ir, icon, v.text_color());
            x += 26.0;
        }
        let galley = ui.painter().layout_no_wrap(label.to_owned(), egui::FontId::proportional(14.0), v.text_color());
        let clip = Rect::from_min_max(pos2(x, rect.top()), pos2(rect.right() - 4.0, rect.bottom()));
        ui.painter().with_clip_rect(clip.intersect(ui.clip_rect())).galley(
            pos2(x, rect.center().y - galley.size().y * 0.5),
            galley,
            v.text_color(),
        );
    }
    response
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).strong().size(13.0).color(ui.visuals().weak_text_color()));
    ui.add_space(2.0);
}

const NEW_SHAPES: [(Icon, &str, &str); 6] = [
    (Icon::Sphere, "Sphere", "sphere"),
    (Icon::Cube, "Cube", "cube"),
    (Icon::Plane, "Plane", "plane"),
    (Icon::HumanFemale, "Human (female)", "human_female"),
    (Icon::HumanMale, "Human (male)", "human_male"),
    (Icon::Empty, "Empty scene", "empty"),
];

fn new_column(ui: &mut Ui, ed: &Editor, width: f32, choice: &mut Option<Choice>) {
    heading(ui, "New sculpt");
    let half = (width - 6.0) * 0.5;
    for pair in NEW_SHAPES.chunks(2) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (icon, label, which) in pair {
                if entry(ui, Some(*icon), label, half).clicked() {
                    *choice = Some(Choice::New(which));
                }
            }
        });
    }
    ui.add_space(6.0);
    heading(ui, "Open");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if entry(ui, Some(Icon::Open), "Open…", half).clicked() {
            *choice = Some(Choice::Platform(UiAction::Open));
        }
        if entry(ui, Some(Icon::Import), "Import mesh…", half).clicked() {
            *choice = Some(Choice::Platform(UiAction::Import));
        }
    });
    if !ed.recoverable.is_empty() {
        let label = if ed.recoverable.len() == 1 {
            "Recover unsaved work".to_string()
        } else {
            format!("Recover {} unsaved projects", ed.recoverable.len())
        };
        if entry(ui, Some(Icon::Undo), &label, width).clicked() {
            *choice = Some(Choice::Recover);
        }
    }
}

/// The demo project, then up to `rows` recent files.
fn recent_column(ui: &mut Ui, ed: &Editor, width: f32, rows: usize, choice: &mut Option<Choice>) {
    heading(ui, "Learn from a finished sculpt");
    if entry(ui, Some(Icon::Sphere), "Explore the Coral demo", width).clicked() {
        *choice = Some(Choice::Demo);
    }
    ui.add_space(6.0);
    heading(ui, "Recent files");
    if ed.recent_files.is_empty() {
        ui.label(egui::RichText::new("Projects you save or open will be listed here.").weak().size(13.0));
        return;
    }
    for p in ed.recent_files.iter().take(rows) {
        let name = p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned());
        if entry(ui, Some(Icon::Open), &name, width).on_hover_text(p.display().to_string()).clicked() {
            *choice = Some(Choice::Recent(p.clone()));
        }
    }
}

/// The help links, in reading order (or reversed, for a right-to-left row).
fn links(ui: &mut Ui, reversed: bool, choice: &mut Option<Choice>) {
    ui.spacing_mut().item_spacing.x = 4.0;
    let mut all = [
        ("Guide", Choice::Guide),
        ("Shortcuts", Choice::Shortcuts),
        ("What's new", Choice::WhatsNew),
        ("About", Choice::About),
    ];
    if reversed {
        all.reverse();
    }
    let last = all.len() - 1;
    for (i, (label, c)) in all.into_iter().enumerate() {
        let text = egui::RichText::new(label).size(13.0).color(ui.visuals().hyperlink_color);
        if ui.add(egui::Button::new(text).frame(false).min_size(vec2(0.0, 24.0))).clicked() {
            *choice = Some(c);
        }
        if i != last {
            ui.label(egui::RichText::new("·").size(13.0).weak());
        }
    }
}

fn dont_show(ui: &mut Ui, show_again: &mut bool) {
    let mut dont = !*show_again;
    if ui.switch(&mut dont, egui::RichText::new("Don't show this again").size(13.0)).changed() {
        *show_again = !dont;
    }
}

fn panel_ui(ui: &mut Ui, ed: &Editor, l: CardLayout, show_again: &mut bool, choice: &mut Option<Choice>) {
    // The same compact rows in every layout (the touch layout's roomy spacing would push the
    // last rows out of the card).
    let spacing = &mut ui.style_mut().spacing;
    spacing.interact_size.y = 24.0;
    spacing.item_spacing = vec2(6.0, 3.0);
    let inner = l.panel.shrink2(vec2(if l.side { 4.0 } else { 6.0 }, 10.0));
    let two_columns = !l.side && inner.width() >= TWO_COLUMNS_MIN;
    // The footer: the checkbox at the bottom left, the links on its right (or above it when narrow).
    let footer_rows = if inner.width() >= 470.0 { 1.0 } else { 2.0 };
    let footer_h = 28.0 * footer_rows + 4.0;
    let body = Rect::from_min_max(inner.min, pos2(inner.right(), inner.bottom() - footer_h - 6.0));
    let footer = Rect::from_min_max(pos2(inner.left(), inner.bottom() - footer_h), inner.max);
    ui.painter().line_segment(
        [pos2(inner.left(), footer.top() - 3.0), pos2(inner.right(), footer.top() - 3.0)],
        egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color),
    );
    let mut body_ui =
        ui.new_child(egui::UiBuilder::new().max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)));
    body_ui.set_clip_rect(body.intersect(ui.clip_rect()));
    if two_columns {
        let gap = 24.0;
        let col_w = (body.width() - gap) * 0.5;
        let left = Rect::from_min_size(body.min, vec2(col_w, body.height()));
        let right = Rect::from_min_size(pos2(body.left() + col_w + gap, body.top()), vec2(col_w, body.height()));
        let mut lu =
            body_ui.new_child(egui::UiBuilder::new().max_rect(left).layout(egui::Layout::top_down(egui::Align::Min)));
        lu.spacing_mut().item_spacing.y = 3.0;
        new_column(&mut lu, ed, col_w, choice);
        let mut ru =
            body_ui.new_child(egui::UiBuilder::new().max_rect(right).layout(egui::Layout::top_down(egui::Align::Min)));
        ru.spacing_mut().item_spacing.y = 3.0;
        let rows = ((body.height() - 83.0) / 33.0).floor().max(1.0) as usize;
        recent_column(&mut ru, ed, col_w, rows, choice);
    } else {
        egui::ScrollArea::vertical().id_salt("splash_panel").auto_shrink([false, false]).show(&mut body_ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let w = ui.available_width();
            new_column(ui, ed, w, choice);
            ui.add_space(8.0);
            recent_column(ui, ed, w, 8, choice);
        });
    }
    let row = |ui: &mut Ui, rect: Rect, layout: egui::Layout| {
        ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout))
    };
    let ltr = egui::Layout::left_to_right(egui::Align::Center);
    if footer_rows > 1.0 {
        let (top, bottom) = footer.split_top_bottom_at_fraction(0.5);
        links(&mut row(ui, top, ltr), false, choice);
        dont_show(&mut row(ui, bottom, ltr), show_again);
    } else {
        dont_show(&mut row(ui, footer, ltr), show_again);
        links(&mut row(ui, footer, egui::Layout::right_to_left(egui::Align::Center)), true, choice);
    }
}

fn paint_scene(
    painter: &egui::Painter,
    image: Rect,
    splash: &Splash,
    layers: &[egui::TextureHandle],
    loaded: bool,
    opacity: f32,
) {
    let t = splash.t;
    let p = place(image);
    let art = |x: f32, y: f32| p.origin + vec2(x, y) * p.scale;
    const BACKDROP: Color32 = Color32::from_rgb(0x08, 0x09, 0x0B);

    // Backdrop, then the night sky fading in from it.
    painter.rect_filled(image, 6.0, fade(BACKDROP, opacity));
    if !loaded {
        return;
    }
    let sky = ramp(t, 0.0, 0.9) * opacity;
    let horizon = art(0.0, 1024.0 * 0.55).y.clamp(image.top(), image.bottom());
    let mut mesh = egui::Mesh::default();
    let stops = [
        (image.top(), Color32::from_rgb(0x0a, 0x12, 0x40)),
        (horizon, Color32::from_rgb(0x12, 0x0f, 0x38)),
        (image.bottom(), Color32::from_rgb(0x05, 0x04, 0x0f)),
    ];
    for (i, (y, c)) in stops.iter().enumerate() {
        mesh.colored_vertex(pos2(image.left(), *y), fade(*c, sky));
        mesh.colored_vertex(pos2(image.right(), *y), fade(*c, sky));
        if i > 0 {
            let b = (i as u32 - 1) * 2;
            mesh.add_triangle(b, b + 1, b + 2);
            mesh.add_triangle(b + 1, b + 3, b + 2);
        }
    }
    painter.add(mesh);

    // The lavender glow behind the bloom, swelling as the scene arrives, then breathing slowly.
    let glow_center = art(890.0, 450.0);
    let breathe = 1.0 + 0.03 * ((t - SETTLED).max(0.0) * 0.8).sin();
    let glow_radius = 560.0 * p.scale * (0.85 + 0.15 * ease_out(t / 2.5)) * breathe;
    // Many rings with a smooth falloff, lavender at the heart to violet at the edge, so no ring shows.
    const RINGS: u32 = 12;
    const SEGMENTS: u32 = 48;
    let mut mesh = egui::Mesh::default();
    for ring in 0..RINGS {
        let r = ring as f32 / (RINGS - 1) as f32;
        let k = smooth(r / 0.5);
        let rgb = [190.0 + (120.0 - 190.0) * k, 140.0 + (90.0 - 140.0) * k];
        let a = 0.42 * (1.0 - smooth(r)).powf(1.7) * sky;
        for s in 0..SEGMENTS {
            let ang = s as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
            let pos = glow_center + vec2(ang.cos(), ang.sin()) * glow_radius * r;
            mesh.colored_vertex(
                pos,
                Color32::from_rgba_unmultiplied(rgb[0] as u8, rgb[1] as u8, 255, (a * 255.0) as u8),
            );
        }
    }
    for ring in 0..RINGS - 1 {
        for s in 0..SEGMENTS {
            let (a, b) = (ring * SEGMENTS + s, ring * SEGMENTS + (s + 1) % SEGMENTS);
            mesh.add_triangle(a, b, a + SEGMENTS);
            mesh.add_triangle(b, b + SEGMENTS, a + SEGMENTS);
        }
    }
    painter.add(mesh);

    // Stars over the sky, twinkling.
    let mut rng = Rng(0x9E37_79B9);
    let star_area = Rect::from_min_max(image.min, pos2(image.right(), horizon.max(image.top() + 1.0)));
    let stars = ((star_area.area() / 1400.0) as usize).clamp(40, 260);
    for _ in 0..stars {
        let pos =
            pos2(star_area.left() + rng.next() * star_area.width(), star_area.top() + rng.next() * star_area.height());
        let (size, phase, speed) = (0.5 + rng.next() * 0.9, rng.next() * 6.3, 1.0 + rng.next() * 2.5);
        let appear = ramp(t, 0.2 + rng.next() * 1.2, 0.6);
        let twinkle = 0.55 + 0.45 * (t * speed + phase).sin();
        painter.circle_filled(pos, size, glow(255, 255, 255, (0.25 + 0.6 * twinkle) * appear * opacity));
    }

    // The scene's layers: each fades and drifts into place, then a slow parallax sway.
    let pan = -18.0 * (t * std::f32::consts::PI / 5.8).cos();
    for ((layer, _, at), tex) in LAYERS.iter().zip(layers) {
        let size = if *layer == Layer::Bird {
            // One frame of the grid.
            tex.size_vec2() / vec2(BIRD_COLUMNS as f32, BIRD_FRAMES.div_ceil(BIRD_COLUMNS) as f32)
        } else {
            tex.size_vec2()
        };
        // Where it is, how opaque, how large and how squashed (wing beats) at this moment.
        let (offset, alpha, scale, squash) = match layer {
            Layer::Tree => (vec2(pan * 0.3, (1.0 - ease_out((t - 0.3) / 1.6)) * 30.0), ramp(t, 0.3, 1.3), 1.0, 1.0),
            Layer::Meadow => (vec2(pan * 0.6, (1.0 - ease_out((t - 0.5) / 1.6)) * 90.0), ramp(t, 0.5, 1.2), 1.0, 1.0),
            Layer::Bloom => (vec2(pan, 0.0), ramp(t, 1.1, 1.0), 0.9 + 0.1 * ease_out((t - 1.1) / 1.4), 1.0),
            Layer::Bird => {
                // The hummingbird glides in from the left on a gentle arc, then hovers, its wings
                // beating all the while (the frames are picked below).
                let k = ease_out((t - 1.4) / 1.9);
                let hover = (t * 5.5).sin() * 6.0 * k + (t * 0.7).sin() * 10.0 * k;
                let offset = vec2(
                    pan * 1.2 - (1.0 - k) * 900.0 + (t * 0.45).sin() * 8.0 * k,
                    -(1.0 - k) * (1.0 - k) * 160.0 + (1.0 - k) * 220.0 + hover,
                );
                (offset, ramp(t, 1.4, 0.5), 1.0, 1.0)
            }
            Layer::ButterflyA | Layer::ButterflyB => {
                let (start, seed) = if *layer == Layer::ButterflyA { (1.9, 0.0) } else { (2.3, 2.0) };
                let k = ease_out((t - start) / 1.6);
                let offset = vec2(
                    pan * 1.3 + (t * 0.9 + seed).sin() * 10.0 - (1.0 - k) * 60.0,
                    (t * 1.7 + seed).cos() * 7.0 + (1.0 - k) * 40.0,
                );
                // Wings beating: a quick sideways squash.
                (offset, ramp(t, start, 0.8), 1.0, 0.72 + 0.28 * (t * 11.0 + seed).sin().abs())
            }
        };
        let alpha = alpha * opacity;
        if alpha <= 0.0 {
            continue;
        }
        let min = art(at[0] + offset.x, at[1] + offset.y);
        let rect = Rect::from_min_size(min, size * p.scale);
        // Scale and squash about the layer's base centre (the bloom grows from its stem).
        let anchor = pos2(rect.center().x, rect.bottom());
        let rect = Rect::from_min_max(
            anchor + (rect.min - anchor) * vec2(scale * squash, scale),
            anchor + (rect.max - anchor) * vec2(scale * squash, scale),
        );
        let tint = Color32::from_white_alpha((alpha * 255.0) as u8);
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        if *layer == Layer::Bird {
            // Fast wing beats: this moment of the stroke, with the one before it as a faint
            // trail so the wings smear like the site's hummingbird.
            let (frame, ghost, trail) = bird_frames(t);
            painter.image(tex.id(), rect, bird_uv(frame), tint);
            painter.image(tex.id(), rect, bird_uv(ghost), Color32::from_white_alpha((alpha * trail * 255.0) as u8));
            continue;
        }
        painter.image(tex.id(), rect, uv, tint);
        if *layer == Layer::Meadow {
            // Repeat the meadow, mirrored so the joins match, out to the picture's sides.
            let flipped = Rect::from_min_max(pos2(1.0, 0.0), pos2(0.0, 1.0));
            let mut i = 1;
            while rect.left() - (i - 1) as f32 * rect.width() > image.left()
                || rect.right() + (i - 1) as f32 * rect.width() < image.right()
            {
                let uv = if i % 2 == 1 { flipped } else { uv };
                painter.image(tex.id(), rect.translate(vec2(-(i as f32) * rect.width(), 0.0)), uv, tint);
                painter.image(tex.id(), rect.translate(vec2(i as f32 * rect.width(), 0.0)), uv, tint);
                i += 1;
                if i > 8 {
                    break;
                }
            }
        }
    }

    // Fireflies over the meadow: gold sparks that twinkle and drift.
    let mut rng = Rng(0x2545_F491);
    let meadow_top = art(0.0, 470.0).y;
    let fireflies = ((image.width() / 12.0) as usize).clamp(30, 120);
    for _ in 0..fireflies {
        let x = image.left() + rng.next() * image.width();
        let y = meadow_top + rng.next() * (image.bottom() - meadow_top);
        let (phase, speed, drift) = (rng.next() * 6.3, 1.5 + rng.next() * 3.0, 4.0 + rng.next() * 10.0);
        let appear = ramp(t, 0.9 + rng.next() * 1.5, 0.5);
        let twinkle = (0.5 + 0.5 * (t * speed + phase).sin()).powi(3);
        let a = twinkle * appear * opacity;
        let warm = rng.next() > 0.3;
        if a < 0.01 {
            continue;
        }
        let pos = pos2(x + (t * 0.7 + phase).sin() * 4.0, y + (t * 0.35 + phase).sin() * drift);
        let (r, g, b) = if warm { (255, 205, 120) } else { (200, 180, 255) };
        painter.circle_filled(pos, 5.0 * p.scale.max(0.5), glow(r, g, b, a * 0.18));
        painter.circle_filled(pos, 1.6 * p.scale.max(0.6), glow(r, g, b, a));
    }

    // The wordmark, then the studio credit, rising into the sky.
    let title_alpha = ramp(t, 2.7, 0.9) * opacity;
    if title_alpha > 0.0 {
        let rise = (1.0 - ease_out((t - 2.7) / 1.2)) * p.title_size * 0.35;
        let center = p.title + vec2(0.0, rise);
        // A soft dark halo keeps the text clear over the tree's particles.
        let halo = Rect::from_center_size(
            p.title + vec2(0.0, p.title_size * 0.3),
            vec2(p.title_size * 9.0, p.title_size * 2.8),
        );
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(halo.center(), Color32::from_black_alpha((110.0 * title_alpha) as u8));
        for s in 0..SEGMENTS {
            let ang = s as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
            mesh.colored_vertex(
                halo.center() + vec2(ang.cos() * halo.width() * 0.5, ang.sin() * halo.height() * 0.5),
                Color32::TRANSPARENT,
            );
        }
        for s in 0..SEGMENTS {
            mesh.add_triangle(0, 1 + s, 1 + (s + 1) % SEGMENTS);
        }
        painter.add(mesh);
        let font = egui::FontId::new(p.title_size, egui::FontFamily::Name(crate::ui::HEADING_FONT.into()));
        painter.text(
            center,
            egui::Align2::CENTER_CENTER,
            "Meadow Sculpt",
            font,
            fade(Color32::from_rgb(0xF6, 0xF2, 0xFF), title_alpha),
        );
    }
    let credit_alpha = ramp(t, 3.2, 0.8) * opacity;
    if credit_alpha > 0.0 {
        let rise = (1.0 - ease_out((t - 3.2) / 1.1)) * p.title_size * 0.3;
        let size = (p.title_size * 0.36).max(8.0);
        let mut job = egui::text::LayoutJob::default();
        job.append(
            "BY DART MEADOW",
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::new(size, egui::FontFamily::Name(crate::ui::HEADING_FONT.into())),
                color: fade(Color32::from_rgb(0xFF, 0xC9, 0x8A), credit_alpha),
                extra_letter_spacing: size * 0.32,
                ..Default::default()
            },
        );
        let galley = painter.layout_job(job);
        let at = p.title + vec2(-galley.size().x * 0.5, p.title_size * 0.75 + rise);
        painter.galley(at, galley, Color32::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scene_arrives_then_keeps_moving_gently() {
        let mut s = Splash::new();
        assert_eq!(s.opacity(), 0.0, "the card fades in");
        for _ in 0..30 {
            s.advance(1.0 / 60.0);
        }
        assert!(s.opacity() >= 1.0);
        // A long pause (the app in the background) moves it on by at most a tenth of a second.
        s.advance(30.0);
        assert!((s.t - 0.6).abs() < 1e-3, "{}", s.t);
        // A tap on the picture skips to the settled scene; a second tap changes nothing.
        s.skip_arrival();
        assert_eq!(s.t, SETTLED);
        s.advance(1.0);
        s.skip_arrival();
        assert!(s.t > SETTLED);
    }

    #[test]
    fn a_frozen_splash_holds_still_and_is_fully_shown() {
        let mut s = Splash::frozen_at(3.0);
        s.advance(1.0);
        s.skip_arrival();
        assert_eq!(s.t, 3.0);
        assert_eq!(s.opacity(), 1.0);
    }

    #[test]
    fn the_card_fits_every_screen() {
        for (w, h) in [
            (1920.0, 1200.0),
            (1280.0, 800.0),
            (900.0, 420.0),
            (800.0, 1280.0),
            (412.0, 915.0),
            (915.0, 412.0),
            (2560.0, 1080.0),
            (640.0, 360.0),
        ] {
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(w, h));
            let l = layout(screen);
            assert!(screen.contains_rect(l.card), "{w}x{h}: {:?}", l.card);
            assert!(l.card.contains_rect(l.image) && l.card.contains_rect(l.panel.shrink(0.5)), "{w}x{h}");
            assert!((l.image.width() / l.image.height() - IMAGE_ASPECT).abs() < 1e-3);
            assert!(!l.image.intersects(l.panel.shrink(0.5)), "{w}x{h}");
            assert!(l.panel.width() >= 250.0 && l.panel.height() >= 190.0, "{w}x{h}: {:?}", l.panel);
            assert!(l.image.height() >= 120.0, "{w}x{h}: {:?}", l.image);
            // Room beside the card to tap it away.
            assert!(l.card.width() < w - 8.0 && l.card.height() < h - 8.0, "{w}x{h}");
            // The wordmark is inside the picture.
            let p = place(l.image);
            assert!(l.image.contains(p.title), "{w}x{h}");
            assert!(p.title_size > 10.0, "{w}x{h}: {}", p.title_size);
        }
        assert!(layout(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 420.0))).side, "phone sideways: beside");
        assert!(!layout(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 1280.0))).side, "portrait: under");
    }

    #[test]
    fn every_layer_decodes() {
        let images = decode_layers();
        assert_eq!(images.len(), LAYERS.len());
        for img in &images {
            assert!(img.size[0] > 50 && img.size[1] > 50);
            // Transparent around the subject, opaque in it.
            assert!(img.pixels.iter().any(|p| p.a() == 0));
            assert!(img.pixels.iter().any(|p| p.a() > 200));
        }
        let total: usize = LAYERS.iter().map(|(_, b, _)| b.len()).sum();
        assert!(total < 1_000_000, "splash layers stay small: {total} bytes");
        // The bird is a grid of wing-stroke frames, each with the bird in it, and they differ.
        let bird = &images[LAYERS.iter().position(|(l, ..)| *l == Layer::Bird).unwrap()];
        let rows = BIRD_FRAMES.div_ceil(BIRD_COLUMNS);
        let (w, h) = (bird.size[0] / BIRD_COLUMNS, bird.size[1] / rows);
        assert!(bird.size[0] <= 2048 && bird.size[1] <= 2048, "fits small GPUs: {:?}", bird.size);
        let cell = |i: usize| -> Vec<u8> {
            let (x0, y0) = ((i % BIRD_COLUMNS) * w, (i / BIRD_COLUMNS) * h);
            (y0..y0 + h).flat_map(|y| (x0..x0 + w).map(move |x| bird.pixels[y * bird.size[0] + x].a())).collect()
        };
        let cells: Vec<_> = (0..BIRD_FRAMES).map(cell).collect();
        for (i, c) in cells.iter().enumerate() {
            assert!(c.iter().filter(|a| **a > 200).count() > 2_000, "frame {i} has the bird");
            let next = &cells[(i + 1) % BIRD_FRAMES];
            let differ = c.iter().zip(next).filter(|(a, b)| a.abs_diff(**b) > 80).count();
            assert!(differ > 1_500, "the wings move between frames {i} and the next: {differ} pixels");
        }
    }

    #[test]
    fn the_wings_beat_fast_while_the_bird_glides_in_and_hovers() {
        // At 60 frames a second the stroke moves on every frame, and it cycles many times a second.
        let mut changes = 0;
        let mut seen = std::collections::BTreeSet::new();
        for k in 0..60 {
            let (a, ghost, trail) = bird_frames(1.5 + k as f32 / 60.0);
            let (b, ..) = bird_frames(1.5 + (k + 1) as f32 / 60.0);
            changes += usize::from(a != b);
            seen.insert(a);
            assert_eq!(ghost, (a + BIRD_FRAMES - 1) % BIRD_FRAMES);
            assert!((0.1..=0.65).contains(&trail));
        }
        assert!(changes >= 55, "the wings change on almost every frame: {changes}");
        assert!(seen.len() >= BIRD_FRAMES - 1, "every part of the stroke shows: {seen:?}");
        for i in 0..BIRD_FRAMES {
            let uv = bird_uv(i);
            assert!(uv.min.x >= 0.0 && uv.max.x <= 1.0001 && uv.min.y >= 0.0 && uv.max.y <= 1.0001);
        }
    }

    /// One frame of the app's UI with just the splash, with `events`.
    fn frame(ctx: &egui::Context, ed: &mut Editor, events: Vec<egui::Event>) -> Option<UiAction> {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
            events,
            ..Default::default()
        };
        let mut action = None;
        let mut out = ctx.run_ui(raw, |ui| action = draw(ui.ctx(), ed));
        // No renderer here to upload the layers to.
        out.textures_delta.clear();
        action
    }

    fn click(at: Pos2) -> Vec<Vec<egui::Event>> {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        vec![vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![]]
    }

    #[test]
    fn a_click_beside_the_card_closes_it_and_frees_the_layers() {
        let ctx = egui::Context::default();
        let mut ed = Editor::default();
        ed.splash = Some(Splash::frozen_at(SETTLED));
        frame(&ctx, &mut ed, vec![]);
        assert!(holds_textures(&ctx));
        // A click on the picture skips nothing (frozen) and keeps it open.
        let l = layout(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0)));
        for events in click(l.image.center()) {
            frame(&ctx, &mut ed, events);
        }
        assert!(ed.splash.is_some(), "a tap on the picture keeps the card");
        for events in click(pos2(4.0, 4.0)) {
            frame(&ctx, &mut ed, events);
        }
        assert!(ed.splash.is_none(), "a click beside the card closes it");
        assert!(!holds_textures(&ctx), "and frees its textures");
        assert!(ed.show_splash, "closing it doesn't turn it off");
    }

    #[test]
    fn the_checkbox_at_the_bottom_left_turns_it_off_and_back_on() {
        let ctx = egui::Context::default();
        let mut ed = Editor::default();
        ed.splash = Some(Splash::frozen_at(SETTLED));
        frame(&ctx, &mut ed, vec![]);
        let l = layout(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0)));
        let inner = l.panel.shrink2(vec2(6.0, 10.0));
        let box_at = pos2(inner.left() + 8.0, inner.bottom() - 10.0);
        for events in click(box_at) {
            frame(&ctx, &mut ed, events);
        }
        assert!(!ed.show_splash, "ticking \"Don't show this again\" turns it off");
        assert!(ed.splash.is_some(), "and leaves the card open");
        assert!(!ed.settings().show_splash, "the saved settings follow");
        for events in click(box_at) {
            frame(&ctx, &mut ed, events);
        }
        assert!(ed.show_splash, "unticking turns it back on");
    }

    #[test]
    fn escape_closes_it() {
        let ctx = egui::Context::default();
        let mut ed = Editor::default();
        ed.open_splash();
        frame(&ctx, &mut ed, vec![]);
        frame(
            &ctx,
            &mut ed,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        assert!(ed.splash.is_none());
    }
}
