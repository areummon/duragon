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

/// What is known without asking the server. The CLIs and ACP agents say No until their runners carry images; an Ollama
/// server is asked for its model's capabilities by `local`, so it is `Unknown` here.
pub fn sees_images(provider: &ProviderConfig, model: &str) -> Sight {
    if remembered_blind(&provider.id, model) {
        return Sight::No;
    }
    match provider.kind {
        ProviderKind::Anthropic | ProviderKind::Gemini => Sight::Yes,
        ProviderKind::ClaudeCli | ProviderKind::AgyAcp | ProviderKind::CodexCli | ProviderKind::Acp => Sight::No,
        ProviderKind::Ollama => Sight::Unknown,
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

fn text_with_intro(payload: &str, images: &[PreparedImage]) -> String {
    format!("{}\n{payload}", intro(images))
}

fn b64(image: &PreparedImage) -> String {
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
