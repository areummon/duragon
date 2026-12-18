//! RaTeX LaTeX math rendering, caching, and `\color` symbol-box locating.
//!
//! Renders LaTeX to SVG via `ratex-parser` + `ratex-layout` + `ratex-svg` (with embedded KaTeX
//! glyph outlines), rasterizes with `resvg` at 2x scale, and recolors black ink to the active
//! theme's `ink` or `graphite` color in BGRA `RenderImage` format. Invalid LaTeX returns `Err`
//! without panicking so the editor can show red source text.
use std::borrow::Borrow;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex};

use gpui_kit::base::text::{InlineElement, InlineRenderContext, MarkdownExtensions, MarkdownNode, MarkdownPlugin};
use gpui_kit::{img, px, ImageSource, RenderImage, Rgba, Styled as _, Window};
use ratex_layout::{layout, to_display_list, LayoutOptions};
use ratex_parser::parser::parse;
use ratex_svg::{render_to_svg, SvgOptions};
use ratex_types::display_item::DisplayItem;
use ratex_types::math_style::MathStyle;
use smallvec::smallvec;

/// Rasterization scale factor for crisp HiDPI rendering.
const RASTER_SCALE: f32 = 2.0;

/// Maximum cached rendered formulas before eviction.
const MAX_CACHE_ENTRIES: usize = 512;

const MAX_CACHE_BYTES: usize = 32 << 20;

/// Default SVG padding in logical pixels.
const SVG_PADDING: f32 = 1.0;

/// Scales `note_size` (15/16/18px) to RaTeX `font_size` for KaTeX visual parity.
pub fn math_font_size(note_size: f32) -> f32 {
    note_size * 1.01
}

/// Ink bounding box of a marker-coloured symbol group, in the logical pixels of the painted image (used by `InkText` tooltips).
#[derive(Clone, Debug, PartialEq)]
pub struct SymbolBox {
    pub marker: u8,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Rasterized GPUI `RenderImage` + layout metrics for a LaTeX formula.
#[derive(Clone)]
pub struct RenderedMath {
    pub image: Arc<RenderImage>,
    /// Logical width in pixels.
    pub width: f32,
    /// Logical height in pixels.
    pub height: f32,
    /// Logical ascent (distance from top of image to math baseline) in pixels.
    pub ascent: f32,
    /// Logical depth (distance from math baseline to bottom of image) in pixels.
    pub depth: f32,
    /// Located `\color` symbol boxes in logical pixels relative to image top-left.
    pub symbol_boxes: Vec<SymbolBox>,
}

impl RenderedMath {
    /// Image pixels per layout unit. `ratex-svg` sizes the SVG in `pt`, which rasterizes 4/3 larger than the
    /// `ascent`, `depth` and `symbol_boxes` units they are measured in.
    pub fn px_per_unit(&self) -> f32 {
        self.height / (self.ascent + self.depth).max(1.0)
    }
}

/// Output of SVG-only math rendering (`render_math_svg`).
#[derive(Clone, Debug)]
pub struct MathSvg {
    pub svg: String,
    pub width: f32,
    pub height: f32,
    pub ascent: f32,
    pub depth: f32,
    pub symbol_boxes: Vec<SymbolBox>,
}

struct LaidOutMath {
    svg: String,
    width: f32,
    height: f32,
    ascent: f32,
    depth: f32,
    has_markers: bool,
}

fn layout_math_svg(tex: &str, display: bool, font_size: f32) -> Result<LaidOutMath, String> {
    let tex_owned = tex.to_string();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || -> Result<LaidOutMath, String> {
        let nodes = parse(&tex_owned).map_err(|e| format!("{e:?}"))?;
        let style = if display { MathStyle::Display } else { MathStyle::Text };
        let lbox = layout(&nodes, &LayoutOptions::default().with_style(style));
        let dl = to_display_list(&lbox);
        let opts = SvgOptions {
            font_size: f64::from(font_size),
            padding: f64::from(SVG_PADDING),
            embed_glyphs: true,
            ..Default::default()
        };
        let svg = render_to_svg(&dl, &opts);
        let width = (dl.width as f32) * font_size + 2.0 * SVG_PADDING;
        let ascent = (dl.height as f32) * font_size + SVG_PADDING;
        let depth = (dl.depth as f32) * font_size + SVG_PADDING;
        let height = (ascent + depth).max(1.0);
        let has_markers = dl.items.iter().any(|it| marker_tag(item_color(it)).is_some());
        Ok(LaidOutMath { svg, width: width.max(1.0), height, ascent, depth, has_markers })
    }));
    match result {
        Ok(inner) => inner,
        Err(_) => Err("LaTeX layout panicked".to_string()),
    }
}

/// Parses and lays out `tex` with RaTeX, returning the embedded-glyph SVG, logical dimensions,
/// baseline ascent/depth, and any `\color` symbol bounding boxes.
pub fn render_math_svg(tex: &str, display: bool, font_size: f32) -> Result<MathSvg, String> {
    let laid = layout_math_svg(tex, display, font_size)?;
    let symbol_boxes = if laid.has_markers {
        let tree = resvg::usvg::Tree::from_str(&laid.svg, &resvg::usvg::Options::default()).map_err(|e| e.to_string())?;
        locate_symbol_boxes_from_tree(&tree)?
    } else {
        Vec::new()
    };
    Ok(MathSvg {
        svg: laid.svg,
        width: laid.width,
        height: laid.height,
        ascent: laid.ascent,
        depth: laid.depth,
        symbol_boxes,
    })
}

/// Red channel of a marker colour `#fe00XX`: `XX` tags a symbol group so its ink can be found in the raster.
pub const MARKER_RED: u8 = 0xfe;

/// Raster scale at which marker ink is measured, so a thin marked line still has fully covered pixels.
const INK_SCALE: f32 = 4.0;

fn marker_tag(c: &ratex_types::color::Color) -> Option<u8> {
    let byte = |v: f32| (v * 255.0).round() as u8;
    (byte(c.r) == MARKER_RED && byte(c.g) == 0 && byte(c.b) > 0).then(|| byte(c.b))
}

fn item_color(it: &DisplayItem) -> &ratex_types::color::Color {
    match it {
        DisplayItem::GlyphPath { color, .. } | DisplayItem::Line { color, .. } | DisplayItem::Path { color, .. } | DisplayItem::Rect { color, .. } => color,
    }
}

fn locate_symbol_boxes_from_tree(tree: &resvg::usvg::Tree) -> Result<Vec<SymbolBox>, String> {
    let sz = tree.size();
    let (pw, ph) = ((sz.width() * INK_SCALE).ceil().max(1.0) as u32, (sz.height() * INK_SCALE).ceil().max(1.0) as u32);
    let mut pm = resvg::tiny_skia::Pixmap::new(pw, ph).ok_or_else(|| "pixmap allocation failed".to_string())?;
    resvg::render(tree, resvg::tiny_skia::Transform::from_scale(INK_SCALE, INK_SCALE), &mut pm.as_mut());
    let mut ink: BTreeMap<u8, (u32, u32, u32, u32)> = BTreeMap::new();
    for (i, px) in pm.data().as_chunks::<4>().0.iter().enumerate() {
        if px[3] != 255 || px[0] != MARKER_RED || px[1] != 0 || px[2] == 0 {
            continue;
        }
        let (x, y) = (i as u32 % pw, i as u32 / pw);
        let e = ink.entry(px[2]).or_insert((x, y, x, y));
        *e = (e.0.min(x), e.1.min(y), e.2.max(x), e.3.max(y));
    }
    Ok(ink
        .into_iter()
        .map(|(marker, (x0, y0, x1, y1))| SymbolBox {
            marker,
            x: x0 as f32 / INK_SCALE,
            y: y0 as f32 / INK_SCALE,
            width: (x1 + 1 - x0) as f32 / INK_SCALE,
            height: (y1 + 1 - y0) as f32 / INK_SCALE,
        })
        .collect())
}

fn rasterize_tree(tree: &resvg::usvg::Tree, ink: Rgba) -> Result<(Arc<RenderImage>, f32, f32), String> {
    let sz = tree.size();
    let logical_w = sz.width().max(1.0);
    let logical_h = sz.height().max(1.0);
    let pw = (logical_w * RASTER_SCALE).ceil().max(1.0) as u32;
    let ph = (logical_h * RASTER_SCALE).ceil().max(1.0) as u32;
    let mut pm = resvg::tiny_skia::Pixmap::new(pw, ph).ok_or_else(|| "pixmap allocation failed".to_string())?;
    resvg::render(tree, resvg::tiny_skia::Transform::from_scale(RASTER_SCALE, RASTER_SCALE), &mut pm.as_mut());

    let tr = (ink.r * 255.0).round().clamp(0.0, 255.0) as u8;
    let tg = (ink.g * 255.0).round().clamp(0.0, 255.0) as u8;
    let tb = (ink.b * 255.0).round().clamp(0.0, 255.0) as u8;

    let src = pm.data();
    let mut bgra = vec![0u8; src.len()];
    for (s, d) in src.as_chunks::<4>().0.iter().zip(bgra.as_chunks_mut::<4>().0.iter_mut()) {
        let a = s[3];
        if a == 0 {
            continue;
        }
        // Unpremultiply tiny_skia RGBA.
        let af = f32::from(a) / 255.0;
        let ur = (f32::from(s[0]) / af).round().clamp(0.0, 255.0) as u8;
        let ug = (f32::from(s[1]) / af).round().clamp(0.0, 255.0) as u8;
        let ub = (f32::from(s[2]) / af).round().clamp(0.0, 255.0) as u8;
        // Neutral dark pixels (black glyphs from RaTeX) recolor to theme ink; explicit \color stays.
        let is_black = ur <= 4 && ug <= 4 && ub <= 4;
        if is_black {
            d[0] = tb;
            d[1] = tg;
            d[2] = tr;
            d[3] = a;
        } else {
            d[0] = ub;
            d[1] = ug;
            d[2] = ur;
            d[3] = a;
        }
    }
    let img = image::RgbaImage::from_raw(pw, ph, bgra).ok_or_else(|| "image buffer size mismatch".to_string())?;
    let render_img = Arc::new(RenderImage::new(smallvec![image::Frame::new(img)]));
    Ok((render_img, logical_w, logical_h))
}

fn render_math_uncached(tex: &str, display: bool, font_size: f32, ink: Rgba) -> Result<Arc<RenderedMath>, String> {
    let laid = layout_math_svg(tex, display, font_size)?;
    let tree = resvg::usvg::Tree::from_str(&laid.svg, &resvg::usvg::Options::default()).map_err(|e| e.to_string())?;
    let symbol_boxes = if laid.has_markers { locate_symbol_boxes_from_tree(&tree)? } else { Vec::new() };
    let (image, width, height) = rasterize_tree(&tree, ink)?;
    Ok(Arc::new(RenderedMath {
        image,
        width,
        height,
        ascent: laid.ascent.min(height),
        depth: laid.depth,
        symbol_boxes,
    }))
}

trait CacheKeyRef {
    fn parts(&self) -> (&str, bool, u32, [u8; 4]);
}

impl PartialEq for dyn CacheKeyRef + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl Eq for dyn CacheKeyRef + '_ {}

impl Hash for dyn CacheKeyRef + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.parts().hash(state);
    }
}

#[derive(Clone)]
struct CacheKey {
    tex: Arc<str>,
    display: bool,
    font_size_bits: u32,
    ink_rgba: [u8; 4],
}

struct LookupKey<'a> {
    tex: &'a str,
    display: bool,
    font_size_bits: u32,
    ink_rgba: [u8; 4],
}

impl CacheKeyRef for CacheKey {
    fn parts(&self) -> (&str, bool, u32, [u8; 4]) {
        (&self.tex, self.display, self.font_size_bits, self.ink_rgba)
    }
}

impl CacheKeyRef for LookupKey<'_> {
    fn parts(&self) -> (&str, bool, u32, [u8; 4]) {
        (self.tex, self.display, self.font_size_bits, self.ink_rgba)
    }
}

impl PartialEq for CacheKey {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl Eq for CacheKey {}

impl Hash for CacheKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.parts().hash(state);
    }
}

impl<'a> Borrow<dyn CacheKeyRef + 'a> for CacheKey {
    fn borrow(&self) -> &(dyn CacheKeyRef + 'a) {
        self
    }
}

struct MathCacheEntry {
    value: Result<Arc<RenderedMath>, String>,
    bytes: usize,
    last_used: u64,
}

fn rgba_key(c: Rgba) -> [u8; 4] {
    [
        (c.r * 255.0).round() as u8,
        (c.g * 255.0).round() as u8,
        (c.b * 255.0).round() as u8,
        (c.a * 255.0).round() as u8,
    ]
}

/// Bounded cache of rendered RaTeX formulas, safe to share across editor leaves and `InkText`.
#[derive(Default)]
pub struct MathCache {
    entries: HashMap<CacheKey, MathCacheEntry>,
    tick: u64,
    bytes: usize,
    /// Images evicted but not yet removed from the sprite atlas, which only a window can do.
    evicted: Vec<Arc<RenderImage>>,
}

impl RenderedMath {
    fn heap_bytes(&self) -> usize {
        let pixels = (self.width * RASTER_SCALE).ceil() as usize * (self.height * RASTER_SCALE).ceil() as usize;
        pixels * 4 + self.symbol_boxes.len() * std::mem::size_of::<SymbolBox>()
    }
}

impl MathCache {
    /// Heap held by the cached rasters.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn get_or_render(&mut self, tex: &str, display: bool, font_size: f32, ink: Rgba) -> Result<Arc<RenderedMath>, String> {
        let font_size_bits = font_size.to_bits();
        let ink_rgba = rgba_key(ink);
        let lookup = LookupKey { tex, display, font_size_bits, ink_rgba };
        if let Some(entry) = self.entries.get_mut(&lookup as &dyn CacheKeyRef) {
            entry.last_used = self.tick;
            self.tick += 1;
            return entry.value.clone();
        }
        let res = render_math_uncached(tex, display, font_size, ink);
        #[cfg(feature = "test-support")]
        if let (Ok(m), Some(log)) = (&res, TRACKED_IMAGES.lock().unwrap_or_else(|e| e.into_inner()).as_mut()) {
            log.push(m.image.clone());
        }
        let size = res.as_ref().map_or(0, |m| m.heap_bytes());
        while !self.entries.is_empty() && (self.entries.len() >= MAX_CACHE_ENTRIES || self.bytes + size > MAX_CACHE_BYTES) {
            let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(old) = self.entries.remove(&oldest_key) {
                self.bytes -= old.bytes;
                if let Ok(m) = old.value {
                    self.evicted.push(m.image.clone());
                }
            }
        }
        let last_used = self.tick;
        self.tick += 1;
        self.bytes += size;
        let key = CacheKey {
            tex: Arc::from(tex),
            display,
            font_size_bits,
            ink_rgba,
        };
        self.entries.insert(key, MathCacheEntry { value: res.clone(), bytes: size, last_used });
        res
    }
}

static GLOBAL_MATH_CACHE: LazyLock<Mutex<MathCache>> = LazyLock::new(|| Mutex::new(MathCache::default()));

/// Every image the process-wide cache rasterized since `track_images`, so a test can ask the sprite atlas about each.
#[cfg(feature = "test-support")]
static TRACKED_IMAGES: Mutex<Option<Vec<Arc<RenderImage>>>> = Mutex::new(None);

#[cfg(feature = "test-support")]
pub fn track_images() {
    *TRACKED_IMAGES.lock().unwrap_or_else(|e| e.into_inner()) = Some(Vec::new());
}

#[cfg(feature = "test-support")]
pub fn tracked_images() -> Vec<Arc<RenderImage>> {
    TRACKED_IMAGES.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
}

/// The images the process-wide cache still holds.
#[cfg(feature = "test-support")]
pub fn cached_images() -> Vec<Arc<RenderImage>> {
    let guard = GLOBAL_MATH_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    guard.entries.values().filter_map(|e| e.value.as_ref().ok().map(|m| m.image.clone())).collect()
}

/// Heap held by the process-wide cache.
#[cfg(feature = "test-support")]
pub fn cache_bytes() -> usize {
    GLOBAL_MATH_CACHE.lock().unwrap_or_else(|e| e.into_inner()).bytes()
}

/// Removes the images the cache evicted from `window`'s sprite atlas, which keeps a tile per image until told to drop it.
pub fn release_evicted_images(window: &mut Window) {
    let evicted = std::mem::take(&mut GLOBAL_MATH_CACHE.lock().unwrap_or_else(|e| e.into_inner()).evicted);
    for image in evicted {
        let _ = window.drop_image(image);
    }
}

/// Renders `tex` through the process-wide `MathCache`.
pub fn render_math(tex: &str, display: bool, font_size: f32, ink: Rgba) -> Result<Arc<RenderedMath>, String> {
    let mut guard = GLOBAL_MATH_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    guard.get_or_render(tex, display, font_size, ink)
}

/// Name of the custom `MarkdownNode` used for inline RaTeX math atoms in `editor_host`.
pub const MATH_NODE_NAME: &str = "duragon-math";

/// Name of the custom `MarkdownNode` used for inline `q-mark` widgets in marks mode (E7 follow-up 1).
pub const QMARK_NODE_NAME: &str = "duragon-qmark";

/// Name of the custom `MarkdownNode` used for book-style first-line paragraph indents.
pub const INDENT_NODE_NAME: &str = "duragon_indent";

/// Payload carried by a `QMARK_NODE_NAME` custom `MarkdownNode`.
#[derive(Clone)]
pub struct QMarkInlineAtom(pub gpui_kit::AnyView);

/// Payload carried by an `INDENT_NODE_NAME` custom `MarkdownNode`: width of the indent in pixels.
#[derive(Clone, Copy, Debug)]
pub struct IndentInlineAtom(pub f32);

struct MathInlinePlugin;

impl MarkdownPlugin for MathInlinePlugin {
    fn name(&self) -> &str {
        MATH_NODE_NAME
    }

    fn parse(
        &self,
        _node: &gpui_kit::base::text::markdown_ast::Node,
        _cx: &gpui_kit::base::text::MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        None
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        _context: &InlineRenderContext,
        _window: &mut Window,
        _cx: &mut gpui_kit::App,
    ) -> Option<InlineElement> {
        let rendered = node.data::<Arc<RenderedMath>>()?;
        let el = img(ImageSource::Render(rendered.image.clone()))
            .w(px(rendered.width))
            .h(px(rendered.height));
        Some(InlineElement::new(el).with_baseline(px(rendered.ascent)))
    }
}

struct QMarkInlinePlugin;

impl MarkdownPlugin for QMarkInlinePlugin {
    fn name(&self) -> &str {
        QMARK_NODE_NAME
    }

    fn parse(
        &self,
        _node: &gpui_kit::base::text::markdown_ast::Node,
        _cx: &gpui_kit::base::text::MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        None
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        _context: &InlineRenderContext,
        _window: &mut Window,
        _cx: &mut gpui_kit::App,
    ) -> Option<InlineElement> {
        let atom = node.data::<QMarkInlineAtom>()?;
        Some(InlineElement::new(atom.0.clone()).with_baseline(px(11.0)))
    }
}

struct IndentInlinePlugin;

impl MarkdownPlugin for IndentInlinePlugin {
    fn name(&self) -> &str {
        INDENT_NODE_NAME
    }

    fn parse(
        &self,
        _node: &gpui_kit::base::text::markdown_ast::Node,
        _cx: &gpui_kit::base::text::MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        None
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        _context: &InlineRenderContext,
        _window: &mut Window,
        _cx: &mut gpui_kit::App,
    ) -> Option<InlineElement> {
        let atom = node.data::<IndentInlineAtom>()?;
        let el = gpui_kit::div().w(px(atom.0)).h(px(1.0));
        Some(InlineElement::new(el).with_baseline(px(1.0)))
    }
}

/// Shared `MarkdownExtensions` bundle registering inline RaTeX math, marks-mode `q-mark`, and paragraph indent atoms.
pub fn math_markdown_extensions() -> Arc<MarkdownExtensions> {
    static EXT: LazyLock<Arc<MarkdownExtensions>> = LazyLock::new(|| {
        Arc::new(
            MarkdownExtensions::default()
                .plugin(MathInlinePlugin)
                .plugin(QMarkInlinePlugin)
                .plugin(IndentInlinePlugin),
        )
    });
    EXT.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::rgb;

    #[test]
    fn renders_valid_inline_and_display_formulas() {
        let ink = rgb(0x1d1c1a);
        let inline = render_math("E = mc^2", false, 19.36, ink).expect("inline math");
        assert!(inline.width > 10.0 && inline.height > 8.0);
        let inline_svg = render_math_svg("E = mc^2", false, 19.36).expect("inline svg");
        assert!(inline_svg.svg.contains("<svg"));

        let display = render_math(r"\int_0^1 x^2 \, dx = \frac{1}{3}", true, 19.36, ink).expect("display math");
        assert!(display.width > 20.0 && display.height > 20.0);
    }

    #[test]
    fn the_cache_stays_under_its_byte_budget_however_many_formulas_pass_through() {
        let mut cache = MathCache::default();
        let ink = rgb(0x1d1c1a);
        for k in 0..300 {
            let tex = format!(r"\sum_{{n=1}}^{{{k}}} \frac{{(-1)^n \alpha_{{{k}}}}}{{n^2 + \sqrt{{1 + x^{{{k}}}}}}} + \prod_{{j=1}}^{{{k}}} \left(1 + \frac{{1}}{{j}}\right)");
            cache.get_or_render(&tex, true, 19.36, ink).expect("formula");
        }
        assert!(cache.bytes() <= MAX_CACHE_BYTES, "cache holds {} bytes, budget {MAX_CACHE_BYTES}", cache.bytes());
    }

    #[test]
    fn a_formula_in_use_survives_while_many_others_pass_through() {
        let mut cache = MathCache::default();
        let ink = rgb(0x1d1c1a);
        let shown = cache.get_or_render("E = mc^2", false, 19.36, ink).expect("formula");
        for k in 0..(MAX_CACHE_ENTRIES * 2) {
            cache.get_or_render(&format!("x_{{{k}}}"), false, 19.36, ink).expect("formula");
            let again = cache.get_or_render("E = mc^2", false, 19.36, ink).expect("formula");
            assert!(Arc::ptr_eq(&shown, &again), "the formula on screen was evicted and re-rendered after {k} others");
        }
    }

    #[test]
    fn invalid_latex_returns_err_without_panicking() {
        let ink = rgb(0x1d1c1a);
        let err = render_math(r"\frac{1}{", false, 19.36, ink);
        assert!(err.is_err());
    }

    #[test]
    fn locates_colored_symbol_boxes_for_ink_text() {
        let tex = r"\color{#fe0001}{\hat m_t} = \beta_1 \color{#fe0002}{g_t^2}";
        let out = render_math_svg(tex, false, 20.0).expect("colored math");
        assert!(out.symbol_boxes.len() >= 2, "expected >= 2 symbol boxes, got {:?}", out.symbol_boxes);
    }
}
