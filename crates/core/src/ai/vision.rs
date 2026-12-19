//! Images for models that can see them. The writer opts in; a note's `[image: alt]` text never changes, the pixels
//! ride beside it. Pictures are shrunk and re-encoded first, which also strips their EXIF (location, camera).
use std::collections::HashSet;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use serde_json::{json, Value};

use super::budget::SectionImage;
use crate::attachments::{self, MAX_PIXELS};
use crate::doc::ImageAttr;
use crate::model::{ProviderConfig, ProviderKind};

/// The longest side a model is sent, in pixels. Larger pictures are only downscaled again on the provider's side.
const LONGEST_EDGE: u32 = 1568;
/// The most pixels a model is sent, which keeps one picture near `budget::IMAGE_TOKENS`.
const MAX_SENT_PIXELS: f64 = 1_150_000.0;
const JPEG_QUALITY: u8 = 85;

/// An image as a model gets it.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedImage {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    /// How the note's text shows it, such as "Image 2, shown as [image: cat]".
    pub label: String,
}

/// Whether a model reads pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sight {
    Yes,
    No,
    /// Send them, and fall back to text when the server refuses.
    Unknown,
}

static BLIND: LazyLock<Mutex<HashSet<(String, String)>>> = LazyLock::new(Mutex::default);

/// Remembers, until Duragon closes, that this provider's model refused images.
pub fn remember_blind(provider_id: &str, model: &str) {
    BLIND.lock().unwrap_or_else(|e| e.into_inner()).insert((provider_id.into(), model.trim().into()));
}

fn remembered_blind(provider_id: &str, model: &str) -> bool {
    BLIND.lock().unwrap_or_else(|e| e.into_inner()).contains(&(provider_id.to_string(), model.trim().to_string()))
}

/// What is known without asking. An ACP agent says at start whether it takes images, so its runner decides then; an Ollama
/// server is asked for its model's capabilities by `local`, so it is `Unknown` here.
pub fn sees_images(provider: &ProviderConfig, model: &str) -> Sight {
    if remembered_blind(&provider.id, model) {
        return Sight::No;
    }
    match provider.kind {
        ProviderKind::Anthropic | ProviderKind::Gemini | ProviderKind::ClaudeCli | ProviderKind::CodexCli => Sight::Yes,
        ProviderKind::AgyAcp | ProviderKind::Acp | ProviderKind::Ollama => Sight::Unknown,
        ProviderKind::OpenAi | ProviderKind::Local => by_name(model),
    }
}

/// OpenAI-compatible servers name their models freely, so only families known to see or not are told apart.
fn by_name(model: &str) -> Sight {
    let lower = model.trim().to_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    const SEES: [&str; 11] =
        ["vision", "-vl", "4.5v", "4.6v", "llava", "gemma3", "qwen2.5vl", "qwen2.5-vl", "qwen3vl", "qwen3-vl", "-omni"];
    if SEES.iter().any(|m| name.contains(m)) {
        return Sight::Yes;
    }
    const BLIND_FAMILIES: [&str; 6] = ["deepseek-chat", "deepseek-reasoner", "glm-4.5", "glm-4.6", "o3-mini", "o1-mini"];
    if BLIND_FAMILIES.iter().any(|p| name.starts_with(p)) {
        return Sight::No;
    }
    const SEES_FAMILIES: [&str; 5] = ["gpt-4o", "gpt-4.1", "gpt-5", "o3", "o4"];
    if SEES_FAMILIES.iter().any(|p| name.starts_with(p)) {
        return Sight::Yes;
    }
    Sight::Unknown
}

/// The line that tells a model which attached picture is which.
pub fn intro(images: &[PreparedImage]) -> String {
    let mut out = String::from(
        "The note's images are attached after this message, in note order. `[image: description]` in the note text marks where each one sits.\n",
    );
    for image in images {
        out.push_str(&image.label);
        out.push('\n');
    }
    out
}

pub fn text_with_intro(payload: &str, images: &[PreparedImage]) -> String {
    format!("{}\n{payload}", intro(images))
}

pub fn b64(image: &PreparedImage) -> String {
    STANDARD.encode(&image.bytes)
}

/// OpenAI chat-completions `content` of the user turn. Without images it is the payload string, as before.
pub fn openai_content(payload: &str, images: &[PreparedImage]) -> Value {
    if images.is_empty() {
        return json!(payload);
    }
    let mut parts = vec![json!({ "type": "text", "text": text_with_intro(payload, images) })];
    for image in images {
        let url = format!("data:{};base64,{}", image.mime, b64(image));
        parts.push(json!({ "type": "image_url", "image_url": { "url": url } }));
    }
    Value::Array(parts)
}

/// Anthropic Messages `content` of the user turn.
pub fn anthropic_content(payload: &str, images: &[PreparedImage]) -> Value {
    if images.is_empty() {
        return json!(payload);
    }
    let mut parts = Vec::new();
    for image in images {
        parts.push(json!({ "type": "image", "source": { "type": "base64", "media_type": image.mime, "data": b64(image) } }));
    }
    parts.push(json!({ "type": "text", "text": text_with_intro(payload, images) }));
    Value::Array(parts)
}

/// Gemini `parts` of the user turn.
pub fn gemini_parts(payload: &str, images: &[PreparedImage]) -> Value {
    if images.is_empty() {
        return json!([{ "text": payload }]);
    }
    let mut parts = vec![json!({ "text": text_with_intro(payload, images) })];
    for image in images {
        parts.push(json!({ "inlineData": { "mimeType": image.mime, "data": b64(image) } }));
    }
    Value::Array(parts)
}

/// ACP `session/prompt` content blocks: the text, then each picture as an `image` block.
pub fn acp_prompt(text: &str, images: &[PreparedImage]) -> Value {
    let mut blocks = vec![json!({ "type": "text", "text": text })];
    for image in images {
        blocks.push(json!({ "type": "image", "mimeType": image.mime, "data": b64(image) }));
    }
    Value::Array(blocks)
}

/// An Ollama chat message: `content` as text, and `images` as base64 only when there are any.
pub fn ollama_message(payload: &str, images: &[PreparedImage]) -> Value {
    if images.is_empty() {
        return json!({ "role": "user", "content": payload });
    }
    json!({ "role": "user", "content": text_with_intro(payload, images), "images": images.iter().map(b64).collect::<Vec<_>>() })
}

/// Prepares `picks` one after another, so only one picture is decoded at a time. A missing or unreadable file is
/// skipped, and the note's `[image: alt]` text still stands in for it. Labels number the pictures that made it.
pub async fn prepare(root: &Path, picks: Vec<SectionImage>) -> Vec<PreparedImage> {
    let mut out: Vec<PreparedImage> = Vec::new();
    for pick in picks {
        let root: PathBuf = root.to_path_buf();
        let attr = pick.attr.clone();
        let made = tokio::task::spawn_blocking(move || prepare_one(&root, &attr)).await.ok().flatten();
        if let Some((bytes, mime)) = made {
            let label = format!("Image {}, shown as {}", out.len() + 1, pick.marker);
            out.push(PreparedImage { bytes, mime, label });
        }
    }
    out
}

fn mime_of(ext: &str) -> &'static str {
    if ext == "png" { "image/png" } else { "image/jpeg" }
}

/// The picture a model is sent for `attr`, from the cache when it is there.
pub fn prepare_one(root: &Path, attr: &ImageAttr) -> Option<(Vec<u8>, &'static str)> {
    let source = attachments::path(root, &attr.id, &attr.ext)?;
    let cache = attachments::dir(root).join("ai");
    for ext in ["png", "jpg"] {
        if let Ok(bytes) = std::fs::read(cache.join(format!("{}.{ext}", attr.id))) {
            if !bytes.is_empty() {
                return Some((bytes, mime_of(ext)));
            }
        }
    }
    let (bytes, ext) = shrink(&attachments::read_file(&source).ok()?)?;
    let target = cache.join(format!("{}.{ext}", attr.id));
    // A cache that can't be written costs a re-encode next time, not the picture.
    let _ = attachments::write_durably(&cache, &target, &attr.id, &bytes);
    Some((bytes, mime_of(ext)))
}

/// `bytes` decoded upright, scaled down to `LONGEST_EDGE` and `MAX_SENT_PIXELS`, and encoded again as PNG when it has
/// see-through pixels and JPEG otherwise. Nothing of the original file's metadata survives.
fn shrink(bytes: &[u8]) -> Option<(Vec<u8>, &'static str)> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    if !matches!(reader.format()?, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Gif) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut img = DynamicImage::from_decoder(decoder).ok()?;
    img.apply_orientation(orientation);
    let (w, h) = (img.width(), img.height());
    let scale = (f64::from(LONGEST_EDGE) / f64::from(w.max(h))).min((MAX_SENT_PIXELS / (f64::from(w) * f64::from(h))).sqrt()).min(1.0);
    if scale < 1.0 {
        let to = |n: u32| ((f64::from(n) * scale).floor() as u32).max(1);
        img = img.resize_exact(to(w), to(h), FilterType::Lanczos3);
    }
    let mut out = Cursor::new(Vec::new());
    if has_see_through_pixels(&img) {
        img.to_rgba8().write_to(&mut out, ImageFormat::Png).ok()?;
        Some((out.into_inner(), "png"))
    } else {
        JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY).encode_image(&img.to_rgb8()).ok()?;
        Some((out.into_inner(), "jpg"))
    }
}

fn has_see_through_pixels(img: &DynamicImage) -> bool {
    img.color().has_alpha() && img.to_rgba8().pixels().any(|p| p.0[3] < 255)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb, Rgba};

    fn encode(img: DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn rgb(w: u32, h: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(ImageBuffer::from_pixel(w, h, Rgb([200u8, 40, 40])))
    }

    fn size_of(bytes: &[u8]) -> (u32, u32) {
        let img = image::load_from_memory(bytes).unwrap();
        (img.width(), img.height())
    }

    /// A jpeg with an EXIF segment spliced in after the SOI marker: an orientation tag, and a GPS pointer.
    fn jpeg_with_exif(w: u32, h: u32, orientation: u16) -> Vec<u8> {
        let plain = encode(rgb(w, h), ImageFormat::Jpeg);
        let mut tiff = b"MM\0\x2a\0\0\0\x08".to_vec();
        tiff.extend([0, 2, 0x01, 0x12, 0, 3, 0, 0, 0, 1]);
        tiff.extend(orientation.to_be_bytes());
        tiff.extend([0, 0]);
        tiff.extend([0x88, 0x25, 0, 4, 0, 0, 0, 1, 0, 0, 0, 0x40]);
        tiff.extend([0, 0, 0, 0, 0, 0]);
        let mut seg = b"Exif\0\0".to_vec();
        seg.extend(tiff);
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        out.extend(((seg.len() + 2) as u16).to_be_bytes());
        out.extend(seg);
        out.extend(&plain[2..]);
        out
    }

    #[test]
    fn a_big_picture_is_scaled_under_both_limits() {
        let (bytes, ext) = shrink(&encode(rgb(4000, 1000), ImageFormat::Png)).unwrap();
        assert_eq!(ext, "jpg");
        let (w, h) = size_of(&bytes);
        assert!(w.max(h) <= LONGEST_EDGE, "{w}x{h}");
        assert_eq!(w * 1000, h * 4000, "the shape is kept, within a pixel");
        let (bytes, _) = shrink(&encode(rgb(2000, 2000), ImageFormat::Png)).unwrap();
        let (w, h) = size_of(&bytes);
        assert!(f64::from(w) * f64::from(h) <= MAX_SENT_PIXELS, "{w}x{h}");
    }

    #[test]
    fn a_small_picture_is_not_enlarged() {
        let (bytes, _) = shrink(&encode(rgb(300, 200), ImageFormat::Png)).unwrap();
        assert_eq!(size_of(&bytes), (300, 200));
    }

    #[test]
    fn a_turned_jpeg_is_sent_upright_and_its_exif_is_gone() {
        let source = jpeg_with_exif(8, 4, 6);
        assert!(source.windows(4).any(|w| w == b"Exif"));
        let (bytes, ext) = shrink(&source).unwrap();
        assert_eq!(ext, "jpg");
        assert_eq!(size_of(&bytes), (4, 8), "orientation 6 shows the picture turned a quarter");
        assert!(!bytes.windows(4).any(|w| w == b"Exif"), "no EXIF segment survives");
        assert!(!bytes.windows(2).any(|w| w == [0x88, 0x25]), "no GPS pointer survives");
    }

    #[test]
    fn see_through_pixels_keep_a_png_and_opaque_ones_become_a_jpeg() {
        let mut glass = ImageBuffer::from_pixel(6, 6, Rgba([10u8, 20, 30, 255]));
        glass.put_pixel(0, 0, Rgba([10, 20, 30, 0]));
        let (bytes, ext) = shrink(&encode(DynamicImage::ImageRgba8(glass), ImageFormat::Png)).unwrap();
        assert_eq!(ext, "png");
        assert_eq!(image::load_from_memory(&bytes).unwrap().to_rgba8().get_pixel(0, 0).0[3], 0);
        let solid = DynamicImage::ImageRgba8(ImageBuffer::from_pixel(6, 6, Rgba([10u8, 20, 30, 255])));
        assert_eq!(shrink(&encode(solid, ImageFormat::Png)).unwrap().1, "jpg", "an alpha channel nobody uses costs nothing");
    }

    #[test]
    fn a_gif_is_sent_as_its_first_frame_and_junk_is_refused() {
        let (bytes, ext) = shrink(&encode(rgb(5, 5), ImageFormat::Gif)).unwrap();
        assert_eq!((ext, size_of(&bytes)), ("jpg", (5, 5)));
        assert!(shrink(b"not an image").is_none());
        assert!(shrink(br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#).is_none());
    }

    #[test]
    fn a_picture_is_prepared_once_and_then_read_from_the_cache() {
        let root = tempfile::tempdir().unwrap();
        let stored = attachments::store(root.path(), &encode(rgb(3000, 3000), ImageFormat::Png)).unwrap();
        let attr = ImageAttr { id: stored.id.clone(), ext: stored.ext.into() };
        let first = prepare_one(root.path(), &attr).unwrap();
        let cached = attachments::dir(root.path()).join("ai").join(format!("{}.jpg", stored.id));
        assert_eq!(std::fs::read(&cached).unwrap(), first.0);
        std::fs::remove_file(attachments::path(root.path(), &stored.id, stored.ext).unwrap()).unwrap();
        assert_eq!(prepare_one(root.path(), &attr).unwrap(), first, "served from the cache, so the original is not read");
        let files: Vec<_> = std::fs::read_dir(attachments::dir(root.path()).join("ai")).unwrap().collect();
        assert_eq!(files.len(), 1, "no tmp file is left behind");
    }

    #[test]
    fn a_missing_or_badly_named_file_is_skipped() {
        let root = tempfile::tempdir().unwrap();
        assert!(prepare_one(root.path(), &ImageAttr { id: "a".repeat(64), ext: "png".into() }).is_none());
        assert!(prepare_one(root.path(), &ImageAttr { id: "../x".into(), ext: "png".into() }).is_none());
    }

    #[test]
    fn models_are_told_apart_by_name_where_that_is_safe() {
        let provider = |kind| ProviderConfig {
            id: "p".into(),
            name: "P".into(),
            kind,
            base_url: None,
            command: None,
            args: vec![],
            env_var: None,
            models: vec![],
            builtin: false,
        };
        let sees = |m| sees_images(&provider(ProviderKind::OpenAi), m);
        for m in ["gpt-4o", "gpt-4.1-mini", "gpt-5", "o3", "o4-mini", "openai/gpt-4o", "glm-4.5v", "glm-4.6V", "llava:13b", "gemma3:12b", "qwen2.5vl-7b", "qwen3-vl-8b", "some-vision-model", "x-VL-y"] {
            assert_eq!(sees(m), Sight::Yes, "{m}");
        }
        for m in ["deepseek-chat", "deepseek-reasoner", "glm-4.5", "glm-4.6", "o3-mini"] {
            assert_eq!(sees(m), Sight::No, "{m}");
        }
        assert_eq!(sees("mystery-7b"), Sight::Unknown);
        assert_eq!(sees_images(&provider(ProviderKind::Anthropic), "claude-x"), Sight::Yes);
        assert_eq!(sees_images(&provider(ProviderKind::Gemini), "gemini-x"), Sight::Yes);
        for kind in [ProviderKind::ClaudeCli, ProviderKind::CodexCli] {
            assert_eq!(sees_images(&provider(kind), "sonnet"), Sight::Yes);
        }
        for kind in [ProviderKind::Acp, ProviderKind::AgyAcp] {
            assert_eq!(sees_images(&provider(kind), "default"), Sight::Unknown);
        }
        assert_eq!(sees_images(&provider(ProviderKind::Ollama), "llama3"), Sight::Unknown);
    }
}
