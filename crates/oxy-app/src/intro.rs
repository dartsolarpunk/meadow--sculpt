//! The first-run intro: the night meadow from the Meadow Sculpt icon coming to life for a few
//! seconds over the app, then fading into it. It plays once after install (`intro_seen` in the
//! settings) and again from Help > Play intro again; a tap, click or key skips it.
//!
//! The scene's layers (tree, meadow, bloom with the mantis, hummingbird, two butterflies) are
//! rendered offline from the icon's point clouds by `packaging/meadow/intro/` and
//! embedded as WebP. The sky, its glow, the stars and the fireflies are drawn live with egui's
//! painter, so they fill any screen shape and twinkle.

use egui::{Color32, Pos2, Rect, Vec2, pos2, vec2};
use std::sync::{Arc, Mutex};

/// When the overlay has faded out completely, in seconds after the scene starts.
pub const LENGTH: f32 = 5.8;
/// How long the closing fade into the app lasts.
const FADE_OUT: f32 = 0.9;
/// How long the fade lasts after a tap skips the intro.
const SKIP_FADE: f32 = 0.35;
/// The size of the frame the layers were rendered in (art pixels).
const ART: Vec2 = vec2(1536.0, 1024.0);
/// The Dark Meadow backdrop, the same colour as the Android launch splash.
const BACKDROP: Color32 = Color32::from_rgb(0x08, 0x09, 0x0B);

/// The intro's clock while it plays.
#[derive(Clone, Debug, PartialEq)]
pub struct Intro {
    /// Seconds into the scene. Advances only once the layers are loaded, and by at most a tenth
    /// of a second a frame, so a pause (the app sent to the background) doesn't skip it.
    pub t: f32,
    /// When a tap skipped it, the time of the tap.
    pub skipped_at: Option<f32>,
    /// Held at `t` (automated screenshots of the intro, `--intro-at`).
    pub frozen: bool,
}

impl Default for Intro {
    fn default() -> Self {
        Self::new()
    }
}

impl Intro {
    pub fn new() -> Self {
        Self { t: 0.0, skipped_at: None, frozen: false }
    }

    /// An intro held at `t` seconds, for screenshots.
    pub fn frozen_at(t: f32) -> Self {
        Self { t: t.clamp(0.0, LENGTH), skipped_at: None, frozen: true }
    }

    pub fn advance(&mut self, dt: f32) {
        if !self.frozen && dt.is_finite() {
            self.t += dt.clamp(0.0, 0.1);
        }
    }

    /// Start the short fade into the app (a tap or key during the intro).
    pub fn skip(&mut self) {
        if self.skipped_at.is_none() {
            self.skipped_at = Some(self.t);
        }
    }

    /// How opaque the whole overlay is: 1 while the scene plays, down to 0 as it fades into the app.
    pub fn opacity(&self) -> f32 {
        let closing = 1.0 - smooth((self.t - (LENGTH - FADE_OUT)) / FADE_OUT);
        let skipped = self.skipped_at.map_or(1.0, |at| 1.0 - smooth((self.t - at) / SKIP_FADE));
        closing.min(skipped)
    }

    pub fn finished(&self) -> bool {
        self.opacity() <= 0.0
    }
}

impl crate::editor::Editor {
    /// Play the intro (Help > Play intro again, or the first start).
    pub fn start_intro(&mut self) {
        self.intro = Some(Intro::new());
        self.intro_seen = true;
    }

    /// At startup: play the intro the first time the app runs. `saves_settings` is false for runs
    /// that neither read nor write the settings file (automated screenshots), which never show it.
    pub fn startup_intro(&mut self, saves_settings: bool) {
        if saves_settings && !self.intro_seen {
            self.start_intro();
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
    (Layer::Bird, include_bytes!("../assets/intro/bird.webp"), [346.0, 32.0]),
    (Layer::ButterflyA, include_bytes!("../assets/intro/bfly_a.webp"), [638.0, 108.0]),
    (Layer::ButterflyB, include_bytes!("../assets/intro/bfly_b.webp"), [378.0, 568.0]),
];

/// Where the art frame goes on a screen.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    /// Screen points per art pixel.
    scale: f32,
    /// The screen position of the art frame's top-left corner.
    origin: Pos2,
    /// A tall screen: the bird and tree move in towards the bloom so the scene fits.
    portrait: bool,
    /// The centre of the wordmark.
    title: Pos2,
    /// The wordmark's text height.
    title_size: f32,
}

fn place(screen: Rect) -> Placement {
    let (w, h) = (screen.width().max(1.0), screen.height().max(1.0));
    let portrait = h > w * 1.1;
    // On a tall screen the scene takes the lower part, with the wordmark in the sky above it;
    // otherwise most of the height, with the wordmark at the top. The meadow repeats (mirrored)
    // out to the sides when the screen is wider than the art.
    let (height_share, center_x, needed_width) = if portrait { (0.58, 866.0, 860.0) } else { (0.80, 768.0, 1100.0) };
    let scale = (h * height_share / ART.y).min(w / needed_width);
    let origin = pos2(screen.center().x - center_x * scale, screen.bottom() - ART.y * scale);
    let sky = origin.y - screen.top();
    let title_size = if portrait { (w * 0.105).min(sky * 0.22) } else { (h * 0.07).min(w * 0.05) };
    let title = if portrait {
        pos2(screen.center().x, screen.top() + sky * 0.58)
    } else {
        pos2(screen.center().x, screen.top() + (sky * 0.45).max(title_size * 1.1))
    };
    Placement { scale, origin, portrait, title, title_size }
}

/// The decoded layers, and the GPU textures made from them on the UI thread.
enum Textures {
    Decoding(std::sync::mpsc::Receiver<Vec<egui::ColorImage>>),
    Ready(Vec<egui::TextureHandle>),
    Failed,
}

type Shared = Arc<Mutex<Option<Textures>>>;

fn textures_id() -> egui::Id {
    egui::Id::unique("meadow_intro_textures")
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
                log::warn!("intro layer {layer:?} could not be decoded: {e}");
                None
            }
        })
        .collect()
}

/// The layer textures once they are ready. Decoding starts on a worker thread on the first call
/// (or right here for a frozen screenshot intro, which has only a few frames).
fn textures(ctx: &egui::Context, now: bool) -> Option<Vec<egui::TextureHandle>> {
    let shared: Shared = ctx.data_mut(|d| d.get_temp_mut_or_insert_with(textures_id(), Shared::default).clone());
    let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
    if state.is_none() {
        *state = Some(if now {
            Textures::Ready(upload(ctx, decode_layers()))
        } else {
            let (tx, rx) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new().name("intro-decode".into()).spawn(move || {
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

fn upload(ctx: &egui::Context, images: Vec<egui::ColorImage>) -> Vec<egui::TextureHandle> {
    if images.len() != LAYERS.len() {
        return Vec::new();
    }
    images
        .into_iter()
        .enumerate()
        .map(|(i, img)| ctx.load_texture(format!("intro_layer_{i}"), img, egui::TextureOptions::LINEAR))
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

/// Draw the intro over everything, advance its clock and end it once it has faded out.
pub fn draw(ctx: &egui::Context, ed: &mut crate::editor::Editor) {
    let Some(intro) = ed.intro.as_mut() else { return };
    let screen = ctx.content_rect();
    let layer_textures = textures(ctx, intro.frozen);
    let loaded = layer_textures.is_some();
    if loaded {
        intro.advance(ctx.input(|i| i.stable_dt));
    }
    let response = egui::Area::new(egui::Id::unique("meadow_intro"))
        .order(egui::Order::Debug)
        .fixed_pos(screen.min)
        .constrain(false)
        .show(ctx, |ui| {
            let response = ui.allocate_rect(screen, egui::Sense::click_and_drag());
            paint(ui.painter(), screen, intro, layer_textures.as_deref().unwrap_or(&[]), loaded);
            response
        })
        .inner;
    if loaded && (response.clicked() || response.drag_started()) {
        intro.skip();
    }
    if intro.finished() {
        ed.intro = None;
        // The layers are only needed again if the intro is replayed.
        ctx.data_mut(|d| d.remove::<Shared>(textures_id()));
    } else {
        ctx.request_repaint();
    }
}

fn paint(painter: &egui::Painter, screen: Rect, intro: &Intro, layers: &[egui::TextureHandle], loaded: bool) {
    let t = intro.t;
    let opacity = intro.opacity();
    let p = place(screen);
    let art = |x: f32, y: f32| p.origin + vec2(x, y) * p.scale;

    // Backdrop, then the night sky fading in from it.
    painter.rect_filled(screen, 0.0, fade(BACKDROP, opacity));
    if !loaded {
        return;
    }
    let sky = ramp(t, 0.0, 0.9) * opacity;
    let horizon = art(0.0, 1024.0 * 0.55).y.clamp(screen.top(), screen.bottom());
    let mut mesh = egui::Mesh::default();
    let stops = [
        (screen.top(), Color32::from_rgb(0x0a, 0x12, 0x40)),
        (horizon, Color32::from_rgb(0x12, 0x0f, 0x38)),
        (screen.bottom(), Color32::from_rgb(0x05, 0x04, 0x0f)),
    ];
    for (i, (y, c)) in stops.iter().enumerate() {
        mesh.colored_vertex(pos2(screen.left(), *y), fade(*c, sky));
        mesh.colored_vertex(pos2(screen.right(), *y), fade(*c, sky));
        if i > 0 {
            let b = (i as u32 - 1) * 2;
            mesh.add_triangle(b, b + 1, b + 2);
            mesh.add_triangle(b + 1, b + 3, b + 2);
        }
    }
    painter.add(mesh);

    // The lavender glow behind the bloom, swelling as the scene arrives.
    let glow_center = art(890.0, 450.0);
    let glow_radius = 560.0 * p.scale * (0.85 + 0.15 * ease_out(t / 2.5));
    // Many rings with a smooth falloff, lavender at the heart to violet at the edge, so no ring shows.
    const RINGS: u32 = 12;
    const SEGMENTS: u32 = 48;
    let mut mesh = egui::Mesh::default();
    for ring in 0..RINGS {
        let r = ring as f32 / (RINGS - 1) as f32;
        let k = smooth(r / 0.5);
        let rgb = [190.0 + (120.0 - 190.0) * k, 140.0 + (90.0 - 140.0) * k, 255.0];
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

    // Stars over the whole sky, twinkling.
    let mut rng = Rng(0x9E37_79B9);
    let star_area = Rect::from_min_max(screen.min, pos2(screen.right(), horizon.max(screen.top() + 1.0)));
    let stars = ((star_area.area() / 2600.0) as usize).clamp(60, 400);
    for _ in 0..stars {
        let pos =
            pos2(star_area.left() + rng.next() * star_area.width(), star_area.top() + rng.next() * star_area.height());
        let (size, phase, speed) = (0.5 + rng.next() * 1.1, rng.next() * 6.3, 1.0 + rng.next() * 2.5);
        let appear = ramp(t, 0.2 + rng.next() * 1.2, 0.6);
        let twinkle = 0.55 + 0.45 * (t * speed + phase).sin();
        painter.circle_filled(pos, size, glow(255, 255, 255, (0.25 + 0.6 * twinkle) * appear * opacity));
    }

    // The scene's layers: each fades and drifts into place, with a slow parallax pan.
    let pan = (t / LENGTH - 0.5) * 36.0;
    for ((layer, _, at), tex) in LAYERS.iter().zip(layers) {
        let size = tex.size_vec2();
        // Where it is, how opaque, how large and how squashed (wing beats) at this moment.
        let (offset, alpha, scale, squash) = match layer {
            Layer::Tree => (
                vec2(pan * 0.3 + if p.portrait { -120.0 } else { 0.0 }, (1.0 - ease_out((t - 0.3) / 1.6)) * 30.0),
                ramp(t, 0.3, 1.3),
                1.0,
                1.0,
            ),
            Layer::Meadow => (vec2(pan * 0.6, (1.0 - ease_out((t - 0.5) / 1.6)) * 90.0), ramp(t, 0.5, 1.2), 1.0, 1.0),
            Layer::Bloom => (vec2(pan, 0.0), ramp(t, 1.1, 1.0), 0.9 + 0.1 * ease_out((t - 1.1) / 1.4), 1.0),
            Layer::Bird => {
                // The hummingbird glides in from the left on a gentle arc, then hovers.
                let k = ease_out((t - 1.4) / 1.9);
                let hover = (t * 5.5).sin() * 6.0 * k;
                let home = if p.portrait { 115.0 } else { 0.0 };
                let offset = vec2(
                    home + pan * 1.2 - (1.0 - k) * 900.0,
                    -(1.0 - k) * (1.0 - k) * 160.0 + (1.0 - k) * 220.0 + hover,
                );
                (offset, ramp(t, 1.4, 0.5), 1.0, 1.0)
            }
            Layer::ButterflyA | Layer::ButterflyB => {
                let (start, seed) = if *layer == Layer::ButterflyA { (1.9, 0.0) } else { (2.3, 2.0) };
                // On a tall screen they move in with the bird, clear of its beak and the screen edge.
                let home = match (p.portrait, layer) {
                    (false, _) => Vec2::ZERO,
                    (true, Layer::ButterflyA) => vec2(40.0, -60.0),
                    (true, _) => vec2(150.0, 0.0),
                };
                let k = ease_out((t - start) / 1.6);
                let offset = home
                    + vec2(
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
        painter.image(tex.id(), rect, uv, tint);
        if *layer == Layer::Meadow {
            // Repeat the meadow, mirrored so the joins match, out to the screen's sides.
            let flipped = Rect::from_min_max(pos2(1.0, 0.0), pos2(0.0, 1.0));
            let mut i = 1;
            while rect.left() - (i - 1) as f32 * rect.width() > screen.left()
                || rect.right() + (i - 1) as f32 * rect.width() < screen.right()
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

    // Fireflies over the meadow: gold sparks that twinkle and rise slowly.
    let mut rng = Rng(0x2545_F491);
    let meadow_top = art(0.0, 470.0).y;
    let fireflies = ((screen.width() / 14.0) as usize).clamp(40, 160);
    for _ in 0..fireflies {
        let x = screen.left() + rng.next() * screen.width();
        let y = meadow_top + rng.next() * (screen.bottom() - meadow_top);
        let (phase, speed, rise) = (rng.next() * 6.3, 1.5 + rng.next() * 3.0, 4.0 + rng.next() * 10.0);
        let appear = ramp(t, 0.9 + rng.next() * 1.5, 0.5);
        let twinkle = (0.5 + 0.5 * (t * speed + phase).sin()).powi(3);
        let a = twinkle * appear * opacity;
        if a < 0.01 {
            continue;
        }
        let pos = pos2(x + (t * 0.7 + phase).sin() * 4.0, y - t * rise);
        let warm = rng.next() > 0.3;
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
        let halo = Rect::from_center_size(p.title, vec2(p.title_size * 9.0, p.title_size * 2.6));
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
        let size = p.title_size * 0.36;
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
    fn the_intro_plays_through_and_fades_out() {
        let mut intro = Intro::new();
        assert_eq!(intro.opacity(), 1.0);
        for _ in 0..30 {
            intro.advance(1.0 / 60.0);
        }
        assert!(!intro.finished());
        // A long pause (the app in the background) moves it on by at most a tenth of a second.
        intro.advance(30.0);
        assert!((intro.t - 0.6).abs() < 1e-3, "{}", intro.t);
        let mut frames = 0;
        while !intro.finished() {
            intro.advance(1.0 / 60.0);
            frames += 1;
            assert!(frames < 1000, "the intro ends");
        }
        assert!(intro.t <= LENGTH + 0.02);
    }

    #[test]
    fn a_tap_fades_into_the_app_quickly() {
        let mut intro = Intro::new();
        intro.advance(0.05);
        intro.skip();
        intro.skip();
        let mut frames = 0;
        while !intro.finished() {
            intro.advance(1.0 / 60.0);
            frames += 1;
        }
        assert!(frames as f32 / 60.0 <= SKIP_FADE + 0.05, "{frames} frames");
    }

    #[test]
    fn a_frozen_intro_holds_still() {
        let mut intro = Intro::frozen_at(2.5);
        intro.advance(0.1);
        assert_eq!(intro.t, 2.5);
        assert!(!intro.finished());
    }

    #[test]
    fn the_scene_fits_phones_both_ways_and_desktops() {
        for (w, h) in [(412.0, 915.0), (915.0, 412.0), (1600.0, 1000.0), (800.0, 1280.0), (2560.0, 1080.0)] {
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(w, h));
            let p = place(screen);
            // The art's bottom edge is the screen's bottom, and the wordmark is on screen.
            assert!((p.origin.y + ART.y * p.scale - h).abs() < 1e-3);
            assert!(screen.contains(p.title), "{w}x{h}");
            assert!(p.title_size > 10.0, "{w}x{h}: {}", p.title_size);
            // The bloom with the mantis is on screen.
            let bloom = p.origin + vec2(900.0, 500.0) * p.scale;
            assert!(screen.contains(bloom), "{w}x{h}");
        }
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
        assert!(total < 1_000_000, "intro layers stay small: {total} bytes");
    }
}
