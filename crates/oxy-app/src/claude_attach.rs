//! Pictures and clips the user attaches to a message in the Claude panel.
//!
//! Claude reads still pictures (JPEG, PNG, WebP, GIF's first frame) and has no
//! video or sound input, so a clip becomes evenly spaced stills with their
//! times, and the panel says so. Everything is scaled down first: a phone
//! photo would cost many times more to send and Claude would shrink it anyway.

use oxy_claude::{Attachment, Picture};
use std::path::Path;

/// The longest side a picture is sent at.
pub const PICTURE_EDGE: u32 = 1568;
/// The most one message carries, counting each still of a clip.
pub const MOST_PICTURES: usize = 40;
const THUMB: u32 = 128;

/// What the picker offers on a computer.
#[cfg(not(target_os = "android"))]
pub const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp"];

/// One picture or clip in the message being written.
pub struct Attached {
    pub send: Attachment,
    pub thumb: Thumb,
    /// Where Android can find the original again, to hand it to another app.
    pub source: Option<String>,
}

/// A small copy for the panel. The texture is made when it first shows.
#[derive(Clone)]
pub struct Thumb {
    image: std::sync::Arc<egui::ColorImage>,
    texture: std::sync::Arc<std::sync::OnceLock<egui::TextureHandle>>,
}

impl PartialEq for Thumb {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.image, &other.image)
    }
}

impl std::fmt::Debug for Thumb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Thumb({:?})", self.image.size)
    }
}

impl std::fmt::Debug for Attached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Attached({:?}, {:?})", self.send.name, self.thumb)
    }
}

impl Thumb {
    pub fn new(rgb: &image::RgbImage) -> Self {
        let (w, h) = fit(rgb.width(), rgb.height(), THUMB);
        let small = image::imageops::thumbnail(rgb, w, h);
        let image = egui::ColorImage::from_rgb([w as usize, h as usize], small.as_raw());
        Self { image: std::sync::Arc::new(image), texture: std::sync::Arc::default() }
    }

    /// The picture inside a square of `side` points.
    pub fn show(&self, ui: &mut egui::Ui, side: f32) -> egui::Response {
        let texture = self.texture.get_or_init(|| {
            ui.ctx().load_texture("claude_attachment", (*self.image).clone(), egui::TextureOptions::LINEAR)
        });
        ui.add(egui::Image::new(texture).max_size(egui::vec2(side, side)).corner_radius(6))
    }
}

fn fit(w: u32, h: u32, edge: u32) -> (u32, u32) {
    let s = (f64::from(edge) / f64::from(w.max(h).max(1))).min(1.0);
    (((f64::from(w) * s).round() as u32).max(1), ((f64::from(h) * s).round() as u32).max(1))
}

/// Read a picture file the way it is meant to be seen (phones save the
/// turn separately), scaled to what Claude is sent.
fn load(path: &Path) -> Result<(Picture, image::RgbImage), String> {
    use image::ImageDecoder;
    let bad = |e: &dyn std::fmt::Display| format!("it could not be read as a picture ({e})");
    let bytes = std::fs::read(path).map_err(|e| bad(&e))?;
    let (rgb, media_type) = if bytes.starts_with(b"\x89PNG") {
        (from_png(&bytes).map_err(|e| bad(&e))?, Some("image/png"))
    } else {
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(1 << 30);
        let mut reader =
            image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().map_err(|e| bad(&e))?;
        let kind = match reader.format() {
            Some(image::ImageFormat::Jpeg) => "image/jpeg",
            Some(image::ImageFormat::WebP) => "image/webp",
            _ => return Err("it isn't a JPEG, PNG or WebP picture".into()),
        };
        reader.limits(limits);
        let mut decoder = reader.into_decoder().map_err(|e| bad(&e))?;
        let turn = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
        let mut picture = image::DynamicImage::from_decoder(decoder).map_err(|e| bad(&e))?;
        picture.apply_orientation(turn);
        let as_is = turn == image::metadata::Orientation::NoTransforms;
        (on_white(&picture), as_is.then_some(kind))
    };
    let (w, h) = fit(rgb.width(), rgb.height(), PICTURE_EDGE);
    // Already right: send the file's own bytes.
    if let Some(media_type) = media_type
        && (w, h) == rgb.dimensions()
        && bytes.len() < 1 << 20
    {
        return Ok((Picture { media_type, bytes, at_ms: None }, rgb));
    }
    let small = image::imageops::resize(&rgb, w, h, image::imageops::FilterType::Triangle);
    let bytes = crate::snapshot::encode_image(w, h, small.as_raw(), crate::snapshot::Format::Jpeg)?;
    Ok((Picture { media_type: "image/jpeg", bytes, at_ms: None }, small))
}

fn on_white(picture: &image::DynamicImage) -> image::RgbImage {
    if !picture.color().has_alpha() {
        return picture.to_rgb8();
    }
    let rgba = picture.to_rgba8();
    image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0.map(u32::from);
        image::Rgb([r, g, b].map(|c| ((c * a + 255 * (255 - a)) / 255) as u8))
    })
}

fn from_png(bytes: &[u8]) -> Result<image::RgbImage, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    // Palettes and 16-bit files become plain 8-bit samples.
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h, size) = (info.width, info.height, info.buffer_size());
    buf.truncate(size);
    let picture = match info.color_type {
        png::ColorType::Rgb => image::RgbImage::from_raw(w, h, buf).map(image::DynamicImage::from),
        png::ColorType::Rgba => image::RgbaImage::from_raw(w, h, buf).map(image::DynamicImage::from),
        png::ColorType::Grayscale => image::GrayImage::from_raw(w, h, buf).map(image::DynamicImage::from),
        png::ColorType::GrayscaleAlpha => image::GrayAlphaImage::from_raw(w, h, buf).map(image::DynamicImage::from),
        png::ColorType::Indexed => None,
    };
    picture.map(|p| on_white(&p)).ok_or_else(|| "an unusual PNG".into())
}

/// Get picked pictures and clips ready to send, in order. What can't be read
/// is told by name, and the rest still go.
pub fn prepare(picked: Vec<crate::dialogs::Media>) -> (Vec<Attached>, Vec<String>) {
    let (mut out, mut problems) = (Vec::new(), Vec::new());
    for media in picked {
        let mut pictures = Vec::new();
        let mut thumb = None;
        let mut problem = media.problem;
        for (path, seconds) in &media.pictures {
            match load(path) {
                Ok((mut picture, rgb)) => {
                    picture.at_ms = media.clip_seconds.map(|_| (seconds * 1000.0) as u32);
                    pictures.push(picture);
                    // A clip's first still is often black: show its middle one.
                    if pictures.len() <= media.pictures.len().div_ceil(2) {
                        thumb = Some(Thumb::new(&rgb));
                    }
                }
                Err(e) => problem = Some(e),
            }
            if media.temporary {
                let _ = std::fs::remove_file(path);
            }
        }
        match thumb {
            Some(thumb) => out.push(Attached {
                send: Attachment { name: media.name, clip_seconds: media.clip_seconds, pictures },
                thumb,
                source: media.source,
            }),
            None => problems.push(format!(
                "{} wasn't attached: {}.",
                media.name,
                problem.unwrap_or_else(|| "there is nothing to see in it".into())
            )),
        }
    }
    (out, problems)
}

/// "12 s clip, sent as 12 pictures without sound", or nothing for a picture.
pub fn about(a: &Attachment) -> Option<String> {
    let seconds = a.clip_seconds?;
    let length = if seconds >= 60.0 {
        format!("{}:{:02}", seconds as u32 / 60, seconds as u32 % 60)
    } else {
        format!("{} s", seconds.round().max(1.0) as u32)
    };
    Some(format!("{length} clip, sent as {} pictures, no sound", a.pictures.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::Media;

    fn file(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("meadow-attach-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn media(path: std::path::PathBuf) -> Media {
        Media { name: "ref.jpg".into(), pictures: vec![(path, 0.0)], ..Media::default() }
    }

    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        crate::snapshot::encode_image(w, h, &vec![90; (w * h * 3) as usize], crate::snapshot::Format::Jpeg).unwrap()
    }

    #[test]
    fn big_photos_shrink_and_small_pictures_go_as_they_are() {
        let (got, problems) = prepare(vec![media(file("big.jpg", &jpeg(4000, 3000)))]);
        assert!(problems.is_empty(), "{problems:?}");
        let sent = &got[0].send.pictures[0];
        let size = image::load_from_memory(&sent.bytes).unwrap();
        assert_eq!((size.width(), size.height()), (1568, 1176));
        assert_eq!(about(&got[0].send), None);

        let small = jpeg(300, 200);
        let (got, _) = prepare(vec![media(file("small.jpg", &small))]);
        assert_eq!(got[0].send.pictures[0].bytes, small);

        // Transparent PNGs land on white.
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.write_header().unwrap().write_image_data(&[0, 0, 0, 0, 10, 20, 30, 255]).unwrap();
        let rgb = load(&file("clear.png", &bytes)).unwrap().1;
        assert_eq!(rgb.as_raw(), &[255, 255, 255, 10, 20, 30]);
    }

    /// A photo taken upright on a phone is stored lying down with a note to turn it.
    #[test]
    fn photos_are_turned_the_way_they_were_taken() {
        let plain = jpeg(40, 20);
        // An EXIF segment with only the orientation tag: turn right.
        let exif: &[u8] = &[
            0xFF, 0xE1, 0x00, 0x22, b'E', b'x', b'i', b'f', 0, 0, b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 1, 0x12, 0, 3,
            0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0,
        ];
        let turned = [&plain[..2], exif, &plain[2..]].concat();
        let (picture, rgb) = load(&file("upright.jpg", &turned)).unwrap();
        assert_eq!(rgb.dimensions(), (20, 40));
        assert_ne!(picture.bytes, turned, "sent turned, not with the note");
    }

    #[test]
    fn clips_say_what_is_sent_and_unreadable_files_are_named() {
        let stills = (0..4).map(|i| (file(&format!("s{i}.jpg"), &jpeg(64, 36)), i as f32 * 3.0)).collect();
        let clip = Media {
            name: "turntable.mp4".into(),
            clip_seconds: Some(12.4),
            pictures: stills,
            temporary: true,
            ..Media::default()
        };
        let kept = clip.pictures[0].0.clone();
        let broken = Media { name: "notes.txt".into(), ..media(file("notes.txt", b"hello")) };
        let (got, problems) = prepare(vec![clip, broken]);
        assert_eq!(got.len(), 1);
        assert_eq!(about(&got[0].send).unwrap(), "12 s clip, sent as 4 pictures, no sound");
        assert_eq!(got[0].send.pictures[2].at_ms, Some(6000));
        assert!(!kept.exists(), "stills made for this are cleaned up");
        assert_eq!(problems, ["notes.txt wasn't attached: it isn't a JPEG, PNG or WebP picture."]);
    }
}
