//! AI SVG drawings.
//!
//! Renders model-generated SVGs via `resvg`/`usvg` with:
//! - Live CSS variable substitution (`var(--ink)`, `var(--paper)`, `var(--riddle-wash)`, fonts, etc.)
//! - Injected arrowhead `<defs>` (`#arrow` and `#arrow-quiet`)
//! - Paper halo `<style>` behind `<text>` labels
//! - Embedded Newsreader & Instrument Sans fonts loaded into `usvg::fontdb`
//! - Vertical viewBox cropping to the drawn bounding box + 6px padding
//! - Theme-fingerprinted raster cache (re-renders automatically on theme/ink change)
//! - Per-step playback controls (Previous, `n/total`, Next, Replay) and `DrawingDialog` (`Modal::Drawing`).
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

pub mod stroke;

use crate::ui::KeyStop;
use duragon_core::model::DrawingState;
use gpui_kit::base::FocusTrapElement;
use gpui_kit::*;
use smallvec::smallvec;

use crate::cursors;
use crate::effects;
use crate::fonts;
use crate::motion::{presence, Ease, Enter, VisualExt};
use crate::state::{Layer, Modal, Models};
use crate::theme::{self, theme, to_hex, Theme, ThemeState};
use crate::ui::{self, close_button, icon_with_stroke, r, shadows, Icon, Stroke};
use crate::verify::test_id::{TestId, TestIdExt};

const RASTER_SCALE: f32 = 2.0;
const VIEWBOX_PAD: f32 = 6.0;
const MAX_CACHE_ENTRIES: usize = 64;
const MAX_DRAWING_CACHE_BYTES: usize = 32 << 20;
const STEP_INITIAL_MS: u64 = 120;
const STEP_INTERVAL_MS: u64 = 1300;
const STEP_FADE_MS: f32 = 450.0;
const STEP_HIDE_MS: f32 = 150.0;

/// Size preset for `margin | large | dialog`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DrawingSize {
    Margin,
    Large,
    Dialog,
}

/// Fingerprint of every theme property that affects SVG drawing pixels.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct ThemeFingerprint {
    dark: bool,
    paper: [u8; 4],
    shelf: [u8; 4],
    code: [u8; 4],
    ink: [u8; 4],
    graphite: [u8; 4],
    faint: [u8; 4],
    rule: [u8; 4],
    riddle: [u8; 4],
    riddle_wash: [u8; 4],
    riddle_line: [u8; 4],
}

impl ThemeFingerprint {
    pub fn of(t: &Theme) -> Self {
        let q = |c: Rgba| {
            [
                (c.r * 255.0).round() as u8,
                (c.g * 255.0).round() as u8,
                (c.b * 255.0).round() as u8,
                (c.a * 255.0).round() as u8,
            ]
        };
        Self {
            dark: t.dark,
            paper: q(t.c.paper),
            shelf: q(t.c.shelf),
            code: q(t.c.code),
            ink: q(t.c.ink),
            graphite: q(t.c.graphite),
            faint: q(t.c.faint),
            rule: q(t.c.rule),
            riddle: q(t.c.riddle),
            riddle_wash: q(t.c.riddle_wash),
            riddle_line: q(t.c.riddle_line),
        }
    }
}

/// Rasterized SVG drawing + logical dimensions + extracted step captions.
#[derive(Clone)]
pub struct RenderedDrawing {
    pub image: Arc<RenderImage>,
    /// Logical width in SVG user units.
    pub width: f32,
    /// Logical height in SVG user units.
    pub height: f32,
    /// Step captions extracted from `<g data-step data-caption="...">`.
    pub captions: Vec<String>,
    /// Raw RGBA bytes (2x scale) for testing theme pixel changes.
    #[cfg(any(test, feature = "test-support"))]
    pub rgba: Arc<[u8]>,
}

/// Instrument Sans and Newsreader lack arrows, math operators and non-Latin scripts. a browser would let fontconfig pick a
/// face per missing glyph; usvg only looks inside its own database, so the faces fontconfig would pick are added to it.
/// usvg takes the first face that has a glyph, so the symbol faces come before the CJK one (which also has arrows) and a
/// last-resort face covering the whole plane (unifont) comes last, where it only answers glyphs nothing else has.
#[cfg(target_os = "linux")]
fn load_symbol_fallbacks(db: &mut resvg::usvg::fontdb::Database) {
    const COVERAGE: &[&str] = &["2190-21ff", "2200-22ff", "2000-206f", "25a0-25ff", "4e00-9fff"];
    let mut files: Vec<String> = Vec::new();
    for charset in COVERAGE {
        let Ok(out) = std::process::Command::new("fc-match")
            .args(["--format=%{file}", &format!("sans-serif:charset={charset}")])
            .output()
        else {
            return;
        };
        let file = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status.success() && !file.is_empty() && !files.contains(&file) {
            files.push(file);
        }
    }
    order_fallbacks(&mut files);
    for file in files {
        let _ = db.load_font_file(&file);
    }
}

#[cfg(target_os = "linux")]
fn order_fallbacks(files: &mut [String]) {
    files.sort_by_key(|f| is_last_resort_face(f));
}

#[cfg(target_os = "linux")]
fn is_last_resort_face(path: &str) -> bool {
    std::path::Path::new(path).file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains("unifont"))
}

#[cfg(not(target_os = "linux"))]
fn load_symbol_fallbacks(db: &mut resvg::usvg::fontdb::Database) {
    db.load_system_fonts();
}

struct StaticFont(&'static [u8]);

impl AsRef<[u8]> for StaticFont {
    fn as_ref(&self) -> &[u8] {
        self.0
    }
}

static FONT_DB: LazyLock<Arc<resvg::usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut db = resvg::usvg::fontdb::Database::new();
    for bytes in fonts::FILES {
        db.load_font_source(resvg::usvg::fontdb::Source::Binary(Arc::new(StaticFont(bytes))));
    }
    load_symbol_fallbacks(&mut db);
    db.set_serif_family(fonts::SERIF);
    db.set_sans_serif_family(fonts::SANS);
    db.set_monospace_family(fonts::mono());
    Arc::new(db)
});

#[derive(Clone, PartialEq, Eq, Hash)]
struct DrawingCacheKey {
    svg_hash: u64,
    theme: ThemeFingerprint,
    shown_steps: Option<usize>,
}

/// Rasterized SVG drawing split into a base layer plus one transparent layer per `<g data-step>`,
/// all sharing the exact same cropped viewBox so steps fade in smoothly on the GPU without per-frame
/// SVG re-rasterization.
#[derive(Clone)]
pub struct LayeredDrawing {
    pub base: Arc<RenderImage>,
    pub steps: Vec<Arc<RenderImage>>,
    pub width: f32,
    pub height: f32,
    pub captions: Vec<String>,
}

/// Callback invoked when the user clicks "See it larger" on a drawing card.
pub type OnLarger = Arc<dyn Fn(&mut Window, &mut App) + 'static>;

fn image_bytes(width: f32, height: f32) -> usize {
    let pw = (width * RASTER_SCALE).ceil().max(1.0) as usize;
    let ph = (height * RASTER_SCALE).ceil().max(1.0) as usize;
    pw * ph * 4
}

struct CacheEntry<V> {
    value: Result<Arc<V>, String>,
    bytes: usize,
    last_used: u64,
}

#[derive(Default)]
struct DrawingCaches {
    single: HashMap<DrawingCacheKey, CacheEntry<RenderedDrawing>>,
    layered: HashMap<(u64, ThemeFingerprint), CacheEntry<LayeredDrawing>>,
    bytes: usize,
    tick: u64,
    evicted: Vec<Arc<RenderImage>>,
}

impl DrawingCaches {
    fn total_entries(&self) -> usize {
        self.single.len() + self.layered.len()
    }

    fn evict_until(&mut self, incoming_bytes: usize) {
        while self.total_entries() > 0
            && (self.total_entries() >= MAX_CACHE_ENTRIES || self.bytes + incoming_bytes > MAX_DRAWING_CACHE_BYTES)
        {
            let oldest_single = self.single.iter().min_by_key(|(_, e)| e.last_used).map(|(k, e)| (k.clone(), e.last_used));
            let oldest_layered = self.layered.iter().min_by_key(|(_, e)| e.last_used).map(|(k, e)| (k.clone(), e.last_used));
            match (oldest_single, oldest_layered) {
                (Some((sk, st)), Some((_, lt))) if st <= lt => {
                    if let Some(old) = self.single.remove(&sk) {
                        self.bytes = self.bytes.saturating_sub(old.bytes);
                        if let Ok(d) = old.value {
                            self.evicted.push(d.image.clone());
                        }
                    }
                }
                (Some((sk, _)), None) => {
                    if let Some(old) = self.single.remove(&sk) {
                        self.bytes = self.bytes.saturating_sub(old.bytes);
                        if let Ok(d) = old.value {
                            self.evicted.push(d.image.clone());
                        }
                    }
                }
                (_, Some((lk, _))) => {
                    if let Some(old) = self.layered.remove(&lk) {
                        self.bytes = self.bytes.saturating_sub(old.bytes);
                        if let Ok(d) = old.value {
                            self.evicted.push(d.base.clone());
                            for step in &d.steps {
                                self.evicted.push(step.clone());
                            }
                        }
                    }
                }
                (None, None) => break,
            }
        }
    }

    fn get_single(&mut self, key: &DrawingCacheKey) -> Option<Result<Arc<RenderedDrawing>, String>> {
        let entry = self.single.get_mut(key)?;
        entry.last_used = self.tick;
        self.tick += 1;
        Some(entry.value.clone())
    }

    fn insert_single(&mut self, key: DrawingCacheKey, value: Result<Arc<RenderedDrawing>, String>) {
        if let Some(old) = self.single.remove(&key) {
            self.bytes = self.bytes.saturating_sub(old.bytes);
            if let Ok(d) = old.value {
                self.evicted.push(d.image.clone());
            }
        }
        let bytes = value.as_ref().map_or(0, |d| image_bytes(d.width, d.height));
        if bytes > MAX_DRAWING_CACHE_BYTES {
            return;
        }
        self.evict_until(bytes);
        let last_used = self.tick;
        self.tick += 1;
        self.bytes += bytes;
        self.single.insert(key, CacheEntry { value, bytes, last_used });
    }

    fn get_layered(&mut self, key: &(u64, ThemeFingerprint)) -> Option<Result<Arc<LayeredDrawing>, String>> {
        let entry = self.layered.get_mut(key)?;
        entry.last_used = self.tick;
        self.tick += 1;
        Some(entry.value.clone())
    }

    fn insert_layered(&mut self, key: (u64, ThemeFingerprint), value: Result<Arc<LayeredDrawing>, String>) {
        if let Some(old) = self.layered.remove(&key) {
            self.bytes = self.bytes.saturating_sub(old.bytes);
            if let Ok(d) = old.value {
                self.evicted.push(d.base.clone());
                for step in &d.steps {
                    self.evicted.push(step.clone());
                }
            }
        }
        let bytes = value.as_ref().map_or(0, |d| (1 + d.steps.len()) * image_bytes(d.width, d.height));
        self.evict_until(bytes);
        let last_used = self.tick;
        self.tick += 1;
        self.bytes += bytes;
        self.layered.insert(key, CacheEntry { value, bytes, last_used });
    }
}

static DRAWING_CACHES: LazyLock<Mutex<DrawingCaches>> = LazyLock::new(|| Mutex::new(DrawingCaches::default()));

/// Removes evicted drawing rasters from `window`'s sprite atlas so GPU tiles do not pile up.
pub fn release_evicted_images(window: &mut Window) {
    let evicted = std::mem::take(&mut DRAWING_CACHES.lock().unwrap_or_else(|e| e.into_inner()).evicted);
    for image in evicted {
        let _ = window.drop_image(image);
    }
}

#[cfg(feature = "test-support")]
pub fn cache_bytes() -> usize {
    DRAWING_CACHES.lock().unwrap_or_else(|e| e.into_inner()).bytes
}

#[cfg(feature = "test-support")]
type DrawingCanvasState = (Bounds<Pixels>, bool);

#[cfg(feature = "test-support")]
static LAST_DRAWING_CANVAS: LazyLock<Mutex<Option<DrawingCanvasState>>> =
    LazyLock::new(|| Mutex::new(None));

#[cfg(feature = "test-support")]
fn record_last_drawing_canvas(bounds: Bounds<Pixels>, hovered: bool) {
    if let Ok(mut guard) = LAST_DRAWING_CANVAS.lock() {
        *guard = Some((bounds, hovered));
    }
}

/// Returns `(canvas_bounds, expand_icon_visible)` recorded on the most recent prepaint of an
/// interactive `render_drawing_card` (available under `test-support`).
#[cfg(feature = "test-support")]
pub fn last_drawing_canvas_state() -> Option<DrawingCanvasState> {
    LAST_DRAWING_CANVAS.lock().ok().and_then(|g| *g)
}

#[cfg(feature = "test-support")]
pub fn clear_last_drawing_canvas_state() {
    if let Ok(mut guard) = LAST_DRAWING_CANVAS.lock() {
        *guard = None;
    }
}

fn hash_svg(svg: &str) -> u64 {
    let mut h = DefaultHasher::new();
    svg.hash(&mut h);
    h.finish()
}

fn rgba_css(c: Rgba) -> String {
    let r = (c.r * 255.0).round().clamp(0.0, 255.0) as u8;
    let g = (c.g * 255.0).round().clamp(0.0, 255.0) as u8;
    let b = (c.b * 255.0).round().clamp(0.0, 255.0) as u8;
    if (c.a - 1.0).abs() < 0.004 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("rgba({r}, {g}, {b}, {:.3})", c.a)
    }
}

/// Extracts `data-caption` strings from `<g ... data-step ...>` elements in document order.
pub fn extract_step_captions(svg: &str) -> Vec<String> {
    let mut captions = Vec::new();
    let mut rest = svg;
    while let Some(g_idx) = rest.find("<g") {
        let after = &rest[g_idx + 2..];
        let Some(end_tag) = after.find('>') else {
            break;
        };
        let attrs = &after[..end_tag];
        if attrs.contains("data-step") {
            let cap = extract_attr(attrs, "data-caption").unwrap_or_default();
            captions.push(decode_xml_entities(&cap));
        }
        rest = &after[end_tag + 1..];
    }
    captions
}

fn extract_attr(attrs: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=");
    let idx = attrs.find(&needle)?;
    let val = &attrs[idx + needle.len()..];
    let quote = val.as_bytes().first().copied()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let inner = &val[1..];
    let end = inner.find(quote as char)?;
    Some(inner[..end].to_string())
}

fn decode_xml_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

/// Substitutes CSS `var(--...)` tokens, injects `#arrow`/`#arrow-quiet` `<defs>` and text halo `<style>`,
/// and optionally hides `<g data-step>` groups beyond `shown_steps` with `opacity="0"`.
pub fn preprocess_svg(svg: &str, t: &Theme, shown_steps: Option<usize>) -> String {
    let paper_hex = to_hex(t.c.paper);
    let ink_hex = to_hex(t.c.ink);
    let graphite_hex = to_hex(t.c.graphite);
    let faint_hex = to_hex(t.c.faint);
    let rule_hex = to_hex(t.c.rule);
    let riddle_hex = to_hex(t.c.riddle);
    let shelf_hex = to_hex(t.c.shelf);
    let code_hex = to_hex(t.c.code);
    let wash_css = rgba_css(theme::over(t.c.riddle_wash, t.c.paper));
    let line_css = rgba_css(t.c.riddle_line);

    let mut out = String::with_capacity(svg.len() + 640);
    let mut rest = svg;
    while let Some(idx) = rest.find("var(--") {
        out.push_str(&rest[..idx]);
        let after = &rest[idx + 6..];
        if let Some(close) = after.find(')') {
            let replacement = match &after[..close] {
                "ink" => Some(ink_hex.as_str()),
                "paper" => Some(paper_hex.as_str()),
                "graphite" => Some(graphite_hex.as_str()),
                "faint" => Some(faint_hex.as_str()),
                "rule" => Some(rule_hex.as_str()),
                "riddle" => Some(riddle_hex.as_str()),
                "riddle-wash" => Some(wash_css.as_str()),
                "riddle-line" => Some(line_css.as_str()),
                "shelf" => Some(shelf_hex.as_str()),
                "code" => Some(code_hex.as_str()),
                "font-voice" | "font-serif" => Some(fonts::SERIF),
                "font-sans" => Some(fonts::SANS),
                "font-mono" => Some(fonts::mono()),
                _ => None,
            };
            if let Some(rep) = replacement {
                out.push_str(rep);
                rest = &after[close + 1..];
                continue;
            }
        }
        out.push_str("var(--");
        rest = after;
    }
    out.push_str(rest);

    // Inject arrowhead markers and paper halo behind text right after the opening `<svg ...>` tag.
    let defs_and_style = format!(
        concat!(
            "<defs>",
            "<marker id=\"arrow\" viewBox=\"0 0 8 8\" refX=\"7\" refY=\"4\" markerWidth=\"7\" markerHeight=\"7\" orient=\"auto-start-reverse\">",
            "<path d=\"M 1 1 L 7 4 L 1 7\" fill=\"none\" stroke=\"{ink}\" stroke-width=\"1.2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
            "</marker>",
            "<marker id=\"arrow-quiet\" viewBox=\"0 0 8 8\" refX=\"7\" refY=\"4\" markerWidth=\"7\" markerHeight=\"7\" orient=\"auto-start-reverse\">",
            "<path d=\"M 1 1 L 7 4 L 1 7\" fill=\"none\" stroke=\"{graphite}\" stroke-width=\"1.2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
            "</marker>",
            "</defs>",
            "<style>text {{ paint-order: stroke; stroke: {paper}; stroke-width: 4px; stroke-linejoin: round; font-weight: 420; }}</style>"
        ),
        ink = ink_hex,
        graphite = graphite_hex,
        paper = paper_hex,
    );

    if let Some(svg_start) = out.find("<svg") {
        if let Some(rel_end) = out[svg_start..].find('>') {
            let insert_at = svg_start + rel_end + 1;
            out.insert_str(insert_at, &defs_and_style);
        }
    }

    if let Some(limit) = shown_steps {
        out = hide_steps_after(&out, limit);
    }

    out
}

fn hide_steps_after(svg: &str, shown: usize) -> String {
    let mut result = String::with_capacity(svg.len() + 64);
    let mut rest = svg;
    let mut step_idx = 0usize;
    while let Some(g_idx) = rest.find("<g") {
        result.push_str(&rest[..g_idx]);
        let after = &rest[g_idx..];
        let Some(end_tag) = after.find('>') else {
            result.push_str(after);
            return result;
        };
        let tag = &after[..=end_tag];
        if tag.contains("data-step") {
            step_idx += 1;
            if step_idx > shown {
                result.push_str(&tag[..tag.len() - 1]);
                result.push_str(" opacity=\"0\">");
            } else {
                result.push_str(tag);
            }
        } else {
            result.push_str(tag);
        }
        rest = &after[end_tag + 1..];
    }
    result.push_str(rest);
    result
}

fn parse_viewbox(svg: &str) -> Option<(f32, f32, f32, f32)> {
    let start = svg.find("<svg")?;
    let end = svg[start..].find('>')? + start;
    let attrs = &svg[start..end];
    let vb = extract_attr(attrs, "viewBox")?;
    let nums: Vec<f32> = vb
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f32>().ok())
        .collect();
    if nums.len() == 4 {
        Some((nums[0], nums[1], nums[2], nums[3]))
    } else {
        None
    }
}

fn replace_viewbox(svg: &str, x: f32, y: f32, w: f32, h: f32) -> String {
    let Some(start) = svg.find("<svg") else {
        return svg.to_string();
    };
    let Some(rel_end) = svg[start..].find('>') else {
        return svg.to_string();
    };
    let tag = &svg[start..start + rel_end];
    let Some(vb_idx) = tag.find("viewBox=") else {
        return svg.to_string();
    };
    let after_eq = &tag[vb_idx + 8..];
    let Some(quote) = after_eq.as_bytes().first().copied() else {
        return svg.to_string();
    };
    let Some(close_rel) = after_eq[1..].find(quote as char) else {
        return svg.to_string();
    };
    let abs_start = start + vb_idx;
    let abs_end = abs_start + 8 + 1 + close_rel + 1;
    let replacement = format!("viewBox=\"{x:.2} {y:.2} {w:.2} {h:.2}\"");
    let mut out = String::with_capacity(svg.len() + 16);
    out.push_str(&svg[..abs_start]);
    out.push_str(&replacement);
    out.push_str(&svg[abs_end..]);
    out
}

fn usvg_options() -> resvg::usvg::Options<'static> {
    resvg::usvg::Options {
        fontdb: FONT_DB.clone(),
        font_family: fonts::SERIF.to_string(),
        ..Default::default()
    }
}

/// Renders an AI SVG drawing with theme substitution, arrowhead defs, viewBox cropping, and step visibility.
/// Results are cached by `(svg_hash, ThemeFingerprint, shown_steps)`.
pub fn render_drawing(svg: &str, t: &Theme, shown_steps: Option<usize>) -> Result<Arc<RenderedDrawing>, String> {
    let key = DrawingCacheKey {
        svg_hash: hash_svg(svg),
        theme: ThemeFingerprint::of(t),
        shown_steps,
    };
    {
        let mut cache = DRAWING_CACHES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache.get_single(&key) {
            return hit;
        }
    }

    let result = rasterize_drawing(svg, t, shown_steps);
    let mut cache = DRAWING_CACHES.lock().unwrap_or_else(|e| e.into_inner());
    cache.insert_single(key, result.clone());
    result
}

fn isolate_step_layer(preprocessed_svg: &str, target_step: Option<usize>) -> String {
    match target_step {
        None => {
            // Base layer: hide every `<g data-step>` group, keeping all non-step elements visible.
            hide_steps_after(preprocessed_svg, 0)
        }
        Some(target) => {
            // Step layer: wrap the body after `</style>` in `<g visibility="hidden">...</g>` and
            // reveal only the `target`-th (1-indexed) `<g data-step>` with `visibility="visible"`.
            let Some(style_end) = preprocessed_svg.find("</style>") else {
                return preprocessed_svg.to_string();
            };
            let body_start = style_end + "</style>".len();
            let Some(svg_close) = preprocessed_svg.rfind("</svg>") else {
                return preprocessed_svg.to_string();
            };
            if svg_close <= body_start {
                return preprocessed_svg.to_string();
            }
            let prefix = &preprocessed_svg[..body_start];
            let body = &preprocessed_svg[body_start..svg_close];
            let suffix = &preprocessed_svg[svg_close..];

            let mut out = String::with_capacity(preprocessed_svg.len() + 96);
            out.push_str(prefix);
            out.push_str("<g visibility=\"hidden\">");
            let mut rest = body;
            let mut step_idx = 0usize;
            while let Some(g_idx) = rest.find("<g") {
                out.push_str(&rest[..g_idx]);
                let after = &rest[g_idx..];
                let Some(end_tag) = after.find('>') else {
                    out.push_str(after);
                    rest = "";
                    break;
                };
                let tag = &after[..=end_tag];
                if tag.contains("data-step") {
                    step_idx += 1;
                    out.push_str(&tag[..tag.len() - 1]);
                    if step_idx == target {
                        out.push_str(" visibility=\"visible\">");
                    } else {
                        out.push_str(" visibility=\"hidden\">");
                    }
                } else {
                    out.push_str(tag);
                }
                rest = &after[end_tag + 1..];
            }
            out.push_str(rest);
            out.push_str("</g>");
            out.push_str(suffix);
            out
        }
    }
}

struct RasterizedTree {
    image: Arc<RenderImage>,
    #[cfg(any(test, feature = "test-support"))]
    rgba: Arc<[u8]>,
    width: f32,
    height: f32,
}

fn rasterize_parsed_tree(tree: &resvg::usvg::Tree, need_rgba: bool) -> Result<RasterizedTree, String> {
    let sz = tree.size();
    let logical_w = sz.width().max(1.0);
    let logical_h = sz.height().max(1.0);
    let pw = (logical_w * RASTER_SCALE).ceil().max(1.0) as u32;
    let ph = (logical_h * RASTER_SCALE).ceil().max(1.0) as u32;

    let mut pm = resvg::tiny_skia::Pixmap::new(pw, ph).ok_or_else(|| "pixmap allocation failed".to_string())?;
    resvg::render(tree, resvg::tiny_skia::Transform::from_scale(RASTER_SCALE, RASTER_SCALE), &mut pm.as_mut());

    // Convert premultiplied tiny_skia RGBA to unpremultiplied BGRA for GPUI RenderImage.
    let src = pm.data();
    let mut bgra = vec![0u8; src.len()];
    #[cfg(any(test, feature = "test-support"))]
    let mut rgba = if need_rgba { vec![0u8; src.len()] } else { Vec::new() };
    #[cfg(not(any(test, feature = "test-support")))]
    let _ = need_rgba;
    for (i, (s, d_bgra)) in src
        .as_chunks::<4>()
        .0
        .iter()
        .zip(bgra.as_chunks_mut::<4>().0.iter_mut())
        .enumerate()
    {
        let a = s[3];
        if a == 0 {
            continue;
        }
        let af = f32::from(a) / 255.0;
        let ur = (f32::from(s[0]) / af).round().clamp(0.0, 255.0) as u8;
        let ug = (f32::from(s[1]) / af).round().clamp(0.0, 255.0) as u8;
        let ub = (f32::from(s[2]) / af).round().clamp(0.0, 255.0) as u8;
        d_bgra[0] = ub;
        d_bgra[1] = ug;
        d_bgra[2] = ur;
        d_bgra[3] = a;
        #[cfg(any(test, feature = "test-support"))]
        if need_rgba {
            let base = i * 4;
            rgba[base] = ur;
            rgba[base + 1] = ug;
            rgba[base + 2] = ub;
            rgba[base + 3] = a;
        }
        #[cfg(not(any(test, feature = "test-support")))]
        let _ = i;
    }

    let img = image::RgbaImage::from_raw(pw, ph, bgra).ok_or_else(|| "image buffer mismatch".to_string())?;
    let render_img = Arc::new(RenderImage::new(smallvec![image::Frame::new(img)]));
    Ok(RasterizedTree {
        image: render_img,
        #[cfg(any(test, feature = "test-support"))]
        rgba: Arc::from(rgba),
        width: logical_w,
        height: logical_h,
    })
}

fn rasterize_svg_tree(active_svg: &str, opts: &resvg::usvg::Options<'static>, need_rgba: bool) -> Result<RasterizedTree, String> {
    let tree = resvg::usvg::Tree::from_str(active_svg, opts).map_err(|e| e.to_string())?;
    rasterize_parsed_tree(&tree, need_rgba)
}

/// Renders an AI SVG drawing into cached per-step layers (`base` + `steps[0..N]`) sharing a single
/// cropped viewBox, so step appearance animates smoothly via GPU layer opacity with 0 per-frame
/// rasterization.
pub fn render_layered_drawing(svg: &str, t: &Theme) -> Result<Arc<LayeredDrawing>, String> {
    let key = (hash_svg(svg), ThemeFingerprint::of(t));
    {
        let mut cache = DRAWING_CACHES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache.get_layered(&key) {
            return hit;
        }
    }

    let result = rasterize_layered_drawing(svg, t);
    let mut cache = DRAWING_CACHES.lock().unwrap_or_else(|e| e.into_inner());
    cache.insert_layered(key, result.clone());
    result
}

/// The drawing with its theme substituted and its viewBox cropped to what is drawn, which every layer of it shares.
fn prepared_svg(svg: &str, t: &Theme, opts: &resvg::usvg::Options<'static>) -> Result<String, String> {
    let mut full_svg = preprocess_svg(svg, t, None);
    let full_tree = resvg::usvg::Tree::from_str(&full_svg, opts).map_err(|e| e.to_string())?;
    if let Some((vx, _vy, vw, _vh)) = parse_viewbox(&full_svg) {
        let bbox = full_tree.root().bounding_box();
        if bbox.height() > 0.0 && vw > 0.0 {
            full_svg = replace_viewbox(&full_svg, vx, bbox.top() - VIEWBOX_PAD, vw, bbox.height() + VIEWBOX_PAD * 2.0);
        }
    }
    Ok(full_svg)
}

fn rasterize_layered_drawing(svg: &str, t: &Theme) -> Result<Arc<LayeredDrawing>, String> {
    let captions = extract_step_captions(svg);
    let opts = usvg_options();
    let full_svg = prepared_svg(svg, t, &opts)?;

    if captions.is_empty() {
        let r = rasterize_svg_tree(&full_svg, &opts, false)?;
        return Ok(Arc::new(LayeredDrawing { base: r.image, steps: Vec::new(), width: r.width, height: r.height, captions }));
    }

    let base_svg = isolate_step_layer(&full_svg, None);
    let base = rasterize_svg_tree(&base_svg, &opts, false)?;
    let mut steps = Vec::with_capacity(captions.len());
    for step_idx in 1..=captions.len() {
        let step_svg = isolate_step_layer(&full_svg, Some(step_idx));
        steps.push(rasterize_svg_tree(&step_svg, &opts, false)?.image);
    }

    Ok(Arc::new(LayeredDrawing { base: base.image, steps, width: base.width, height: base.height, captions }))
}

fn rasterize_drawing(svg: &str, t: &Theme, shown_steps: Option<usize>) -> Result<Arc<RenderedDrawing>, String> {
    let captions = extract_step_captions(svg);
    let opts = usvg_options();

    // Measure full-visibility bounding box so vertical cropping stays identical across all steps.
    let full_svg = preprocess_svg(svg, t, None);
    let full_tree = resvg::usvg::Tree::from_str(&full_svg, &opts).map_err(|e| e.to_string())?;
    let crop_vb = if let Some((vx, vy, vw, vh)) = parse_viewbox(&full_svg) {
        let bbox = full_tree.root().bounding_box();
        if bbox.height() > 0.0 && vw > 0.0 {
            let ny = bbox.top() - VIEWBOX_PAD;
            let nh = bbox.height() + VIEWBOX_PAD * 2.0;
            if (ny - vy).abs() < 1e-3 && (nh - vh).abs() < 1e-3 {
                None
            } else {
                Some((vx, ny, vw, nh))
            }
        } else {
            None
        }
    } else {
        None
    };

    let need_rgba = cfg!(any(test, feature = "test-support"));
    let r = if shown_steps.is_none() && crop_vb.is_none() {
        rasterize_parsed_tree(&full_tree, need_rgba)?
    } else {
        let mut active_svg = match shown_steps {
            Some(limit) => hide_steps_after(&full_svg, limit),
            None => full_svg,
        };
        if let Some((x, y, w, h)) = crop_vb {
            active_svg = replace_viewbox(&active_svg, x, y, w, h);
        }
        rasterize_svg_tree(&active_svg, &opts, need_rgba)?
    };
    Ok(Arc::new(RenderedDrawing {
        image: r.image,
        width: r.width,
        height: r.height,
        captions,
        #[cfg(any(test, feature = "test-support"))]
        rgba: r.rgba,
    }))
}

#[derive(Clone, Copy, Debug)]
enum StepTransition {
    Reveal(Instant),
    Hide(Instant),
}

#[derive(Clone, Debug)]
struct PlaybackState {
    svg_hash: u64,
    captions: Arc<[String]>,
    shown: usize,
    playing: bool,
    started_at: Instant,
    transitions: Vec<Option<StepTransition>>,
    /// The step whose reveal a timer is already set to wake the window for.
    waking_for: Option<usize>,
}

impl PlaybackState {
    /// `goto()` stops the autoplay timer but lets the reveals already running finish, so each step still in its fade or
    /// draw-on keeps going on its own clock.
    fn stop_autoplay(&mut self, now: Instant) {
        self.waking_for = None;
        if !self.playing {
            return;
        }
        self.playing = false;
        let elapsed = now.saturating_duration_since(self.started_at).as_secs_f32() * 1000.0;
        for i in 0..self.shown.min(self.transitions.len()) {
            let reveal_at = STEP_INITIAL_MS as f32 + i as f32 * STEP_INTERVAL_MS as f32;
            if elapsed < reveal_at + STEP_FADE_MS.max(stroke::DRAW_MS) && self.transitions[i].is_none() {
                self.transitions[i] = Some(StepTransition::Reveal(self.started_at + std::time::Duration::from_secs_f32(reveal_at / 1000.0)));
            }
        }
    }
}

fn fit_drawing_size(w: f32, h: f32, max_w: f32, max_h: f32) -> (f32, f32) {
    let scale = (max_w / w).min(max_h / h).min(2.0);
    ((w * scale).round(), (h * scale).round())
}

/// Renders an AI drawing card (`pending` / `failed` / `done`) with step playback controls and optional
/// "See it larger" button.
#[allow(clippy::too_many_arguments)]
pub fn render_drawing_card(
    id: impl Into<ElementId>,
    status: DrawingState,
    svg: Option<&str>,
    fresh: bool,
    size: DrawingSize,
    forced_step: Option<usize>,
    on_larger: Option<OnLarger>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id: ElementId = id.into();
    let t = theme(cx);

    match status {
        DrawingState::None => div().into_any_element(),
        DrawingState::Pending => div()
            .flex()
            .items_center()
            .gap(px(9.))
            .py(px(6.))
            .font_family(t.font.serif)
            .text_size(px(15.))
            .text_color(t.c.faint)
            .child(effects::blot_waiting((id, "sketch-blot"), "sketch", r(16.), t.c.riddle, window, cx))
            .child("Sketching it…")
            .into_any_element(),
        DrawingState::Failed => div()
            .py(px(6.))
            .font_family(t.font.serif)
            .text_size(px(14.))
            .text_color(t.c.faint)
            .child("Couldn’t sketch that.")
            .into_any_element(),
        DrawingState::Done => {
            let Some(svg_str) = svg else {
                return div().into_any_element();
            };
            let svg_h = hash_svg(svg_str);
            let now = cx.background_executor().now();
            let should_play = fresh && forced_step.is_none();

            let state = window.use_keyed_state((id.clone(), "playback"), cx, |_, _| {
                let captions: Arc<[String]> = extract_step_captions(svg_str).into();
                let total = captions.len();
                PlaybackState {
                    svg_hash: svg_h,
                    captions,
                    shown: if should_play { 0 } else { total },
                    playing: should_play,
                    started_at: now,
                    transitions: vec![None; total],
                    waking_for: None,
                }
            });

            let rm = t.reduced_motion;
            let (captions, total, shown, step_opacities, step_draws, fading, wake) = {
                let mut st = state.read(cx).clone();
                let mut mutated = false;
                if st.svg_hash != svg_h {
                    let captions: Arc<[String]> = extract_step_captions(svg_str).into();
                    let total = captions.len();
                    st.svg_hash = svg_h;
                    st.captions = captions;
                    st.shown = if should_play { 0 } else { total };
                    st.playing = should_play;
                    st.started_at = now;
                    st.transitions = vec![None; total];
                    st.waking_for = None;
                    mutated = true;
                }
                let captions = st.captions.clone();
                let total = captions.len();
                if st.transitions.len() != total {
                    st.transitions = vec![None; total];
                    mutated = true;
                }

                let mut opacities = vec![0.0f32; total];
                let mut draws: Vec<Option<f32>> = vec![None; total];
                let mut animating = false;
                let mut fading = false;
                let mut wake: Option<(usize, f32)> = None;

                if let Some(step) = forced_step {
                    let clamped = step.min(total);
                    if st.shown != clamped || st.playing || st.waking_for.is_some() || st.transitions.iter().any(Option::is_some) {
                        st.shown = clamped;
                        st.playing = false;
                        st.transitions.fill(None);
                        st.waking_for = None;
                        mutated = true;
                    }
                    for op in opacities.iter_mut().take(st.shown) {
                        *op = 1.0;
                    }
                } else if st.playing {
                    let elapsed_ms = now.saturating_duration_since(st.started_at).as_secs_f32() * 1000.0;
                    if total == 0 {
                        st.playing = false;
                        st.waking_for = None;
                        mutated = true;
                    } else {
                        let target = if elapsed_ms < STEP_INITIAL_MS as f32 {
                            0
                        } else {
                            (1 + ((elapsed_ms - STEP_INITIAL_MS as f32) / STEP_INTERVAL_MS as f32).floor() as usize)
                                .min(total)
                        };
                        if target != st.shown {
                            st.shown = target;
                            mutated = true;
                        }
                        for (i, op) in opacities.iter_mut().enumerate() {
                            let reveal_at = STEP_INITIAL_MS as f32 + (i as f32) * (STEP_INTERVAL_MS as f32);
                            if elapsed_ms < reveal_at {
                                *op = 0.0;
                                animating = true;
                                if wake.is_none() {
                                    wake = Some((i, reveal_at - elapsed_ms));
                                }
                            } else {
                                let p = ((elapsed_ms - reveal_at) / STEP_FADE_MS).clamp(0.0, 1.0);
                                *op = Ease::Step.sample(p).clamp(0.0, 1.0);
                                if p < 1.0 {
                                    animating = true;
                                    fading = true;
                                }
                                if !rm && elapsed_ms - reveal_at < stroke::DRAW_MS {
                                    draws[i] = Some(elapsed_ms - reveal_at);
                                    animating = true;
                                    fading = true;
                                }
                            }
                        }
                        if !animating {
                            st.playing = false;
                            st.waking_for = None;
                            mutated = true;
                        }
                    }
                } else {
                    for (i, op) in opacities.iter_mut().enumerate() {
                        match st.transitions[i] {
                            Some(StepTransition::Reveal(at)) => {
                                let ms = now.saturating_duration_since(at).as_secs_f32() * 1000.0;
                                let p = (ms / STEP_FADE_MS).clamp(0.0, 1.0);
                                *op = Ease::Step.sample(p).clamp(0.0, 1.0);
                                if !rm && ms < stroke::DRAW_MS {
                                    draws[i] = Some(ms);
                                }
                                if p < 1.0 || (!rm && ms < stroke::DRAW_MS) {
                                    fading = true;
                                } else {
                                    st.transitions[i] = None;
                                    mutated = true;
                                }
                            }
                            Some(StepTransition::Hide(at)) => {
                                let p = (now.saturating_duration_since(at).as_secs_f32() * 1000.0 / STEP_HIDE_MS)
                                    .clamp(0.0, 1.0);
                                *op = (1.0 - p).clamp(0.0, 1.0);
                                if p < 1.0 {
                                    fading = true;
                                } else {
                                    st.transitions[i] = None;
                                    mutated = true;
                                }
                            }
                            None => {
                                *op = if i < st.shown { 1.0 } else { 0.0 };
                            }
                        }
                    }
                }

                if mutated {
                    state.update(cx, |s, _| *s = st.clone());
                }
                (captions, total, st.shown, opacities, draws, fading, wake)
            };

            if fading {
                window.request_animation_frame();
            } else if let Some((step, ms)) = wake {
                if state.read(cx).waking_for != Some(step) {
                    state.update(cx, |s, _| s.waking_for = Some(step));
                    let view = window.current_view();
                    window
                        .spawn(cx, async move |cx| {
                            cx.background_executor().timer(Duration::from_millis(ms.ceil() as u64)).await;
                            let _ = cx.update(|_, cx| cx.notify(view));
                        })
                        .detach();
                }
            }

            let (max_w, max_h) = match size {
                DrawingSize::Margin => (320.0, 320.0),
                DrawingSize::Large => (416.0, 440.0),
                DrawingSize::Dialog => (640.0, 560.0),
            };

            let settled = !fading
                && wake.is_none()
                && step_opacities
                    .iter()
                    .enumerate()
                    .all(|(i, &op)| if i < shown { op >= 0.999 } else { op <= 0.001 });

            let failed_fallback = || {
                div()
                    .py(px(6.))
                    .font_family(t.font.serif)
                    .text_size(px(14.))
                    .text_color(t.c.faint)
                    .child("Couldn’t sketch that.")
                    .into_any_element()
            };

            let stack = if settled {
                let Ok(rendered) = render_drawing(svg_str, &t, if shown == total { None } else { Some(shown) }) else {
                    return failed_fallback();
                };
                let (draw_w, draw_h) = fit_drawing_size(rendered.width, rendered.height, max_w, max_h);
                div().relative().w(px(draw_w)).h(px(draw_h)).child(
                    div()
                        .absolute()
                        .inset_0()
                        .child(img(ImageSource::Render(rendered.image.clone())).w(px(draw_w)).h(px(draw_h))),
                )
            } else {
                let Ok(rendered) = render_layered_drawing(svg_str, &t) else {
                    return failed_fallback();
                };
                let (draw_w, draw_h) = fit_drawing_size(rendered.width, rendered.height, max_w, max_h);
                let mut stack = div().relative().w(px(draw_w)).h(px(draw_h)).child(
                    div()
                        .absolute()
                        .inset_0()
                        .child(img(ImageSource::Render(rendered.base.clone())).w(px(draw_w)).h(px(draw_h))),
                );
                for (i, (step_img, &op)) in rendered.steps.iter().zip(&step_opacities).enumerate() {
                    if op > 0.001 {
                        let source = step_draws[i].and_then(|ms| stroke::frame_image(svg_str, &t, i, ms, window)).unwrap_or_else(|| step_img.clone());
                        stack = stack.child(
                            div()
                                .absolute()
                                .inset_0()
                                .opacity(op)
                                .child(
                                    img(ImageSource::Render(source))
                                        .w(px(draw_w))
                                        .h(px(draw_h)),
                                ),
                        );
                    }
                }
                stack
            };

            let mut figure = div().flex().flex_col().w_full();
            figure = match size {
                DrawingSize::Margin => figure.max_w(px(320.)),
                DrawingSize::Large => figure,
                DrawingSize::Dialog => figure.max_w(px(640.)).mx_auto(),
            };

            let canvas_el: AnyElement = if let Some(ref cb) = on_larger {
                if size != DrawingSize::Dialog {
                    let canvas_id: ElementId = (id.clone(), "canvas").into();
                    let (canvas_hovered, on_canvas_hover) = ui::hover(&canvas_id, window, cx);
                    let cb_canvas = cb.clone();
                    let mut interactive = stack
                        .id(canvas_id)
                        .cursor(cursors::hand())
                        .on_hover(on_canvas_hover)
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            cb_canvas(window, cx);
                        });

                    #[cfg(feature = "test-support")]
                    {
                        interactive = interactive.child(
                            canvas(
                                move |bounds, _, _| {
                                    record_last_drawing_canvas(bounds, canvas_hovered);
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        );
                    }

                    if canvas_hovered {
                        let expand_id: ElementId = (id.clone(), "expand").into();
                        let (exp_hovered, on_exp_hover) = ui::hover(&expand_id, window, cx);
                        let cb_expand = cb.clone();
                        let icon_color = if exp_hovered { t.c.ink } else { t.c.graphite };
                        interactive = interactive.child(
                            div()
                                .id(expand_id)
                                .absolute()
                                .top(px(6.))
                                .right(px(6.))
                                .size(px(28.))
                                .rounded_full()
                                .bg(Hsla::from(t.c.paper).opacity(0.9))
                                .border_1()
                                .border_color(t.c.rule)
                                .shadow(shadows(&t.shadow.lift))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor(cursors::hand())
                                .text_color(icon_color)
                                .on_hover(on_exp_hover)
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cx.stop_propagation();
                                    cb_expand(window, cx);
                                })
                                .child(icon_with_stroke(Icon::Maximize2, r(14.), Stroke::W16).text_color(icon_color)),
                        );
                    }
                    interactive.into_any_element()
                } else {
                    stack.into_any_element()
                }
            } else {
                stack.into_any_element()
            };

            figure = figure.child(div().w_full().flex().justify_center().child(canvas_el));

            if total > 0 {
                let display_idx = shown.max(1);
                let caption = captions.get(display_idx.saturating_sub(1)).cloned().unwrap_or_default();
                let prev_disabled = shown <= 1;
                let next_disabled = shown >= total;

                let st_prev = state.clone();
                let st_next = state.clone();
                let st_replay = state.clone();
                let view = window.current_view();

                let controls = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .font_family(t.font.sans)
                    .text_size(px(12.))
                    .line_height(px(24.))
                    .text_color(t.c.faint)
                    .child(step_button(
                        (id.clone(), "prev"),
                        Icon::ChevronLeft,
                        14.0,
                        prev_disabled,
                        window,
                        cx,
                        move |_, _, cx| {
                            let now = cx.background_executor().now();
                            let mut changed = false;
                            st_prev.update(cx, |s, cx| {
                                let prev = s.shown;
                                s.stop_autoplay(now);
                                s.shown = s.shown.saturating_sub(1).max(1);
                                if s.shown < prev {
                                    if let Some(slot) = s.transitions.get_mut(s.shown) {
                                        *slot = Some(StepTransition::Hide(now));
                                    }
                                    changed = true;
                                }
                                cx.notify();
                            });
                            if changed {
                                cx.notify(view);
                            }
                        },
                    ))
                    .child(
                        div()
                            .min_w(px(28.))
                            .text_center()
                            .child(format!("{display_idx}/{total}")),
                    )
                    .child(step_button(
                        (id.clone(), "next"),
                        Icon::ChevronRight,
                        14.0,
                        next_disabled,
                        window,
                        cx,
                        move |_, _, cx| {
                            let now = cx.background_executor().now();
                            let mut changed = false;
                            st_next.update(cx, |s, cx| {
                                let prev = s.shown;
                                s.stop_autoplay(now);
                                s.shown = (s.shown + 1).min(total);
                                if s.shown > prev {
                                    if let Some(slot) = s.transitions.get_mut(prev) {
                                        *slot = Some(StepTransition::Reveal(now));
                                    }
                                    changed = true;
                                }
                                cx.notify();
                            });
                            if changed {
                                cx.notify(view);
                            }
                        },
                    ))
                    .child(step_button(
                        (id.clone(), "replay"),
                        Icon::RotateCcw,
                        13.0,
                        false,
                        window,
                        cx,
                        move |_, _, cx| {
                            let now = cx.background_executor().now();
                            st_replay.update(cx, |s, cx| {
                                s.transitions.fill(None);
                                s.shown = 0;
                                s.playing = true;
                                s.started_at = now;
                                s.waking_for = None;
                                cx.notify();
                            });
                            cx.notify(view);
                        },
                    ));

                figure = figure.child(
                    div()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap(px(12.))
                        .mt(px(10.))
                        .min_h(px(24.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(t.font.serif)
                                .text_size(px(15.))
                                .line_height(relative(1.4))
                                .text_color(t.c.graphite)
                                .child(caption),
                        )
                        .child(controls),
                );
            }

            if let Some(cb) = on_larger {
                if size != DrawingSize::Dialog {
                    let larger_id: ElementId = (id, "larger").into();
                    let (larger_hot, on_hover) = ui::hot(&larger_id, window, cx);
                    let larger_ink = larger_hot.color("fg", t.c.faint, t.c.graphite, crate::motion::tokens::UI, window, cx);
                    figure = figure.child(
                        div()
                            .id(larger_id)
                            .mt(px(4.))
                            .self_start()
                            .font_family(t.font.sans)
                            .text_size(px(12.5))
                            .line_height(relative(1.55))
                            .text_color(larger_ink)
                            .cursor(cursors::hand())
                            .on_hover(on_hover)
                            .button_stop(&t).on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                cb(window, cx);
                            })
                            .child("See it larger"),
                    );
                }
            }

            figure.into_any_element()
        }
    }
}

fn step_button(
    id: impl Into<ElementId>,
    ic: Icon,
    size: f32,
    disabled: bool,
    window: &mut Window,
    cx: &mut App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let t = theme(cx);
    let id: ElementId = id.into();
    let opacity = ui::fade((id.clone(), "opacity"), if disabled { 0.35 } else { 1.0 }, crate::motion::tokens::UI, window, cx);
    let mut btn = div()
        .id(id)
        .opacity(opacity)
        .size(px(24.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .text_color(t.c.faint)
        .child(icon_with_stroke(ic, r(size), Stroke::W16).text_color(t.c.faint));
    if disabled {
        btn = btn.cursor(cursors::not_allowed());
    } else {
        btn = btn
            .cursor(cursors::hand())
            .hover(|s| s.text_color(t.c.ink))
            .button_stop(&t).on_click(move |e, window, cx| {
                cx.stop_propagation();
                on_click(e, window, cx);
            });
    }
    btn.into_any_element()
}

/// Full-screen / expanded drawing lightbox.
pub struct DrawingDialog {
    last_svg: Option<String>,
    forced_step: Option<usize>,
    scope: FocusHandle,
    was_open: bool,
}

impl DrawingDialog {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        Self { last_svg: None, forced_step: None, scope: cx.focus_handle(), was_open: false }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.scope.clone()
    }

    /// Pins the dialog's drawing step (used by parity states to match a specific step frame).
    pub fn set_forced_step(&mut self, step: Option<usize>, cx: &mut Context<Self>) {
        self.forced_step = step;
        cx.notify();
    }

    fn close(window: &mut Window, cx: &mut App) {
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.close(|layer| matches!(layer, Layer::Modal(Modal::Drawing(_))), window, cx);
        });
    }
}

impl Render for DrawingDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let models = Models::get(cx).clone();
        let active_svg = models
            .layers
            .read(cx)
            .stack()
            .filter_map(|l| match l {
                Layer::Modal(Modal::Drawing(svg)) => Some(svg.clone()),
                _ => None,
            })
            .last();
        let open = active_svg.is_some();
        ui::take_focus_on_open(&mut self.was_open, open, &self.scope, window, cx);
        let scope = self.scope.clone();
        if let Some(svg) = active_svg {
            self.last_svg = Some(svg);
        }

        let Some(scrim_v) = presence("drawing-dialog-scrim", open, Enter::Veil { ms: 200 }, window, cx) else {
            self.last_svg = None;
            return div().into_any_element();
        };
        let card_v = presence("drawing-dialog-card", open, Enter::Pop { from: 0.98, ms: 200 }, window, cx);

        let vw = f32::from(window.viewport_size().width);
        let vh = f32::from(window.viewport_size().height);
        let card_w = 760.0f32.min((vw - 48.0).max(320.0));

        let mut layer = div()
            .test_id(TestId::DrawingDialog)
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.))
            .child(
                div()
                    .id("drawing-dialog-scrim-bg")
                    .absolute()
                    .inset_0()
                    .bg(t.mix.frosted)
                    .opacity(scrim_v.opacity)
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        cx.stop_propagation();
                        Self::close(window, cx);
                    }),
            );

        if let (Some(v), Some(svg_str)) = (card_v, self.last_svg.as_deref()) {
            let close_btn = close_button(
                "drawing-dialog-close",
                Some(Box::new(|_, window, cx| Self::close(window, cx))),
                window,
                cx,
            );
            let header = div()
                .flex()
                .items_center()
                .justify_end()
                .mb(r(16.))
                .child(close_btn);

            let drawing_el = render_drawing_card(
                "drawing-dialog-canvas",
                DrawingState::Done,
                Some(svg_str),
                true,
                DrawingSize::Dialog,
                self.forced_step,
                None,
                window,
                cx,
            );

            let card = div()
                .id("drawing-dialog-card-box")
                .focus_trap("drawing-dialog-trap", &scope)
                .relative()
                .w(r(card_w))
                .max_h(r((vh - 48.0).max(200.0)))
                .pt(r(22.))
                .px(r(28.))
                .pb(r(30.))
                .rounded(r(14.))
                .bg(t.c.paper)
                .shadow(shadows(&t.shadow.lift))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(header)
                .child(drawing_el);

            layer = layer.child(card.visual("drawing-dialog-card-visual", v));
        }

        layer.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use crate::theme::{Theme, ThemeInputs};
    use duragon_core::model::Appearance;

    #[cfg(target_os = "linux")]
    #[test]
    fn last_resort_font_loads_after_every_other_fallback() {
        let mut files = vec!["/u/unifont.otf".to_string(), "/u/DejaVuSans.ttf".to_string(), "/u/NotoSerifCJK.ttc".to_string()];
        order_fallbacks(&mut files);
        assert_eq!(files, ["/u/DejaVuSans.ttf", "/u/NotoSerifCJK.ttc", "/u/unifont.otf"]);
    }

    const SAMPLE_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 170" style="fill:none;stroke-linecap:round;stroke-linejoin:round">
<g data-step="1" data-caption="Light comes in">
<path d="M20 30 Q40 52 62 74" stroke="var(--ink)" stroke-width="1.3" marker-end="url(#arrow)"/>
<text x="10" y="14" font-size="12" fill="var(--graphite)" style="font-family:var(--font-sans)">sunlight</text>
</g>
<g data-step="2" data-caption="The chloroplast catches it">
<path d="M110 100 Q112 70 160 68 Q208 70 210 100 Q208 130 160 132 Q112 130 110 100 Z" stroke="var(--ink)" stroke-width="1.6" style="fill:var(--riddle-wash)"/>
<text x="124" y="156" font-size="14" fill="var(--ink)" style="font-family:var(--font-voice)">chloroplast</text>
</g>
</svg>"#;

    #[test]
    fn substitutes_css_vars_injects_arrows_and_re_renders_on_theme_change() {
        let light = Theme::resolve(&ThemeInputs { appearance: Appearance::Light, ..Default::default() }, false);
        let dark = Theme::resolve(&ThemeInputs { appearance: Appearance::Dark, ..Default::default() }, false);

        let pre = preprocess_svg(SAMPLE_SVG, &light, Some(2));
        assert!(!pre.contains("var(--"), "all CSS vars must be substituted: {pre}");
        assert!(pre.contains("id=\"arrow\""), "arrow marker def must be injected");
        assert!(pre.contains("paint-order: stroke"), "text halo style must be injected");

        let r_light = render_drawing(SAMPLE_SVG, &light, Some(2)).expect("light render");
        let r_dark = render_drawing(SAMPLE_SVG, &dark, Some(2)).expect("dark render");
        assert_eq!(r_light.captions, vec!["Light comes in", "The chloroplast catches it"]);
        assert!(r_light.width > 100.0 && r_light.height > 50.0);
        assert_ne!(r_light.rgba.as_ref(), r_dark.rgba.as_ref(), "dark theme must produce updated pixels");

        // Step 1 hides step 2 so pixel output differs from step 2.
        let r_step1 = render_drawing(SAMPLE_SVG, &light, Some(1)).expect("step 1 render");
        assert_ne!(r_step1.rgba.as_ref(), r_light.rgba.as_ref(), "step 1 and step 2 must differ");
    }

    fn lettered(glyph: &str) -> Vec<u8> {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 30"><text x="4" y="22" font-size="20" fill="#000000" style="font-family:var(--font-sans)">{glyph}</text></svg>"##
        );
        let light = Theme::resolve(&ThemeInputs { appearance: Appearance::Light, ..Default::default() }, false);
        render_drawing(&svg, &light, None).expect("render").rgba.to_vec()
    }

    #[test]
    fn symbols_missing_from_the_bundled_fonts_fall_back_instead_of_rendering_tofu() {
        let tofu = lettered("\u{e000}");
        for glyph in ["\u{2192}", "\u{2260}", "\u{2022}"] {
            assert_ne!(lettered(glyph), tofu, "{glyph} must draw a real glyph, not the missing-glyph box");
        }
    }

    #[test]
    fn drawing_caches_evict_lru_within_byte_budget_and_queue_atlas_drops() {
        let mut caches = DrawingCaches::default();
        let theme = ThemeFingerprint::of(&Theme::resolve(&ThemeInputs::default(), false));
        let make_img = || {
            let buf = image::RgbaImage::from_raw(1, 1, vec![0, 0, 0, 0]).expect("1x1");
            Arc::new(RenderImage::new(smallvec![image::Frame::new(buf)]))
        };
        for i in 0..3u64 {
            let d = Arc::new(RenderedDrawing {
                image: make_img(),
                width: 1024.0,
                height: 1024.0,
                captions: Vec::new(),
                rgba: Arc::from([]),
            });
            caches.insert_single(DrawingCacheKey { svg_hash: i, theme: theme.clone(), shown_steps: None }, Ok(d));
        }
        assert!(caches.bytes <= MAX_DRAWING_CACHE_BYTES, "bytes {} exceeded cap", caches.bytes);
        assert_eq!(caches.single.len(), 2);
        assert_eq!(caches.evicted.len(), 1);

        let huge = Arc::new(RenderedDrawing {
            image: make_img(),
            width: 2048.0,
            height: 2048.0,
            captions: Vec::new(),
            rgba: Arc::from([]),
        });
        caches.insert_single(DrawingCacheKey { svg_hash: 99, theme, shown_steps: None }, Ok(huge));
        assert!(caches.bytes <= MAX_DRAWING_CACHE_BYTES);
        assert_eq!(caches.single.len(), 2);
    }
}
