//! The stroke draw-on of a revealed step: every drawable in the step runs
//! `stroke-dashoffset` 1 to 0 over 600ms `ease-out`, on top of the step's own fade. gpui draws a step as a raster, so
//! each frame of the draw-on is the step re-rendered with that dash offset, and skipped under reduced motion.
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use resvg::usvg::{self, tiny_skia_path::PathSegment, Node};

use super::*;
use crate::motion::Ease;

pub const DRAW_MS: f32 = 600.0;
/// A frame of the draw-on is re-rendered every 20ms of it.
const FRAME_MS: f32 = 20.0;
const KEPT_FRAMES: usize = 3;
const DRAWABLE: [&str; 7] = ["path", "line", "polyline", "polygon", "rect", "circle", "ellipse"];
const TAG: &str = "__dr";

/// How much of every stroke is drawn `elapsed_ms` after the step is revealed.
pub fn draw_fraction(elapsed_ms: f32) -> f32 {
    Ease::Settle.sample((elapsed_ms / DRAW_MS).clamp(0.0, 1.0))
}

fn quantised(elapsed_ms: f32) -> u32 {
    (elapsed_ms.clamp(0.0, DRAW_MS) / FRAME_MS).floor() as u32
}

/// The `stroke-dashoffset` of a stroke of `length`, which hides the part not yet drawn.
pub fn dash_offset(length: f32, elapsed_ms: f32) -> f32 {
    length * (1.0 - draw_fraction(elapsed_ms))
}

struct Tags<'a> {
    rest: &'a str,
}

/// Splits `svg` into text and tags, treating `>` inside a quoted attribute as part of the tag.
impl<'a> Iterator for Tags<'a> {
    type Item = (bool, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() {
            return None;
        }
        if !self.rest.starts_with('<') {
            let end = self.rest.find('<').unwrap_or(self.rest.len());
            let (text, rest) = self.rest.split_at(end);
            self.rest = rest;
            return Some((false, text));
        }
        let mut quote = None;
        let mut end = self.rest.len();
        for (i, c) in self.rest.char_indices() {
            match (quote, c) {
                (None, '"' | '\'') => quote = Some(c),
                (Some(q), c) if c == q => quote = None,
                (None, '>') => {
                    end = i + 1;
                    break;
                }
                _ => {}
            }
        }
        let (tag, rest) = self.rest.split_at(end);
        self.rest = rest;
        Some((true, tag))
    }
}

fn tag_name(tag: &str) -> &str {
    let body = tag.trim_start_matches('<').trim_start_matches('/');
    body.split(|c: char| c.is_whitespace() || c == '>' || c == '/').next().unwrap_or("")
}

fn remove_attr(tag: &str, name: &str) -> String {
    let mut out = tag.to_string();
    for quote in ['"', '\''] {
        let needle = format!(" {name}={quote}");
        while let Some(start) = out.find(&needle) {
            let value_from = start + needle.len();
            let Some(len) = out[value_from..].find(quote) else { break };
            out.replace_range(start..value_from + len + 1, "");
        }
    }
    out
}

/// The step layer with an id on every drawable of the visible step, and no dashes of its own, so the draw-on can name
/// each stroke and set its dash. Drawables outside the step are left as they are.
fn tag_drawables(step_svg: &str) -> String {
    let mut out = String::with_capacity(step_svg.len() + 256);
    let mut depth = 0usize;
    let mut done = false;
    let mut n = 0usize;
    for (is_tag, piece) in (Tags { rest: step_svg }) {
        if !is_tag || piece.starts_with("<!") || piece.starts_with("<?") {
            out.push_str(piece);
            continue;
        }
        let name = tag_name(piece);
        let closing = piece.starts_with("</");
        let selfclosing = piece.trim_end_matches('>').ends_with('/');
        if depth == 0 && !done {
            if name == "g" && !closing && piece.contains("data-step") && piece.contains("visibility=\"visible\"") && !selfclosing {
                depth = 1;
            }
            out.push_str(piece);
            continue;
        }
        if depth > 0 {
            if name == "g" {
                if closing {
                    depth -= 1;
                    done = depth == 0;
                } else if !selfclosing {
                    depth += 1;
                }
            } else if !closing && DRAWABLE.contains(&name) {
                let mut tag = remove_attr(piece, "id");
                for attr in ["stroke-dasharray", "stroke-dashoffset"] {
                    tag = remove_attr(&tag, attr);
                }
                let at = 1 + name.len();
                out.push_str(&tag[..at]);
                out.push_str(&format!(" id=\"{TAG}{n}\""));
                out.push_str(&tag[at..]);
                n += 1;
                continue;
            }
        }
        out.push_str(piece);
    }
    out
}

fn path_length(path: &usvg::tiny_skia_path::Path) -> f32 {
    const STEPS: usize = 24;
    let mut total = 0.0f32;
    let (mut start, mut last) = (None, None);
    let dist = |a: usvg::tiny_skia_path::Point, b: usvg::tiny_skia_path::Point| ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
    for seg in path.segments() {
        match seg {
            PathSegment::MoveTo(p) => {
                start = Some(p);
                last = Some(p);
            }
            PathSegment::LineTo(p) => {
                if let Some(a) = last {
                    total += dist(a, p);
                }
                last = Some(p);
            }
            PathSegment::QuadTo(c, p) => {
                if let Some(a) = last {
                    let mut prev = a;
                    for i in 1..=STEPS {
                        let t = i as f32 / STEPS as f32;
                        let u = 1.0 - t;
                        let q = usvg::tiny_skia_path::Point::from_xy(u * u * a.x + 2.0 * u * t * c.x + t * t * p.x, u * u * a.y + 2.0 * u * t * c.y + t * t * p.y);
                        total += dist(prev, q);
                        prev = q;
                    }
                }
                last = Some(p);
            }
            PathSegment::CubicTo(c1, c2, p) => {
                if let Some(a) = last {
                    let mut prev = a;
                    for i in 1..=STEPS {
                        let t = i as f32 / STEPS as f32;
                        let u = 1.0 - t;
                        let x = u * u * u * a.x + 3.0 * u * u * t * c1.x + 3.0 * u * t * t * c2.x + t * t * t * p.x;
                        let y = u * u * u * a.y + 3.0 * u * u * t * c1.y + 3.0 * u * t * t * c2.y + t * t * t * p.y;
                        let q = usvg::tiny_skia_path::Point::from_xy(x, y);
                        total += dist(prev, q);
                        prev = q;
                    }
                }
                last = Some(p);
            }
            PathSegment::Close => {
                if let (Some(a), Some(s)) = (last, start) {
                    total += dist(a, s);
                    last = Some(s);
                }
            }
        }
    }
    total
}

fn collect_lengths(group: &usvg::Group, out: &mut Vec<(usize, f32)>) {
    for node in group.children() {
        match node {
            Node::Group(g) => collect_lengths(g, out),
            Node::Path(p) => {
                let Some(n) = p.id().strip_prefix(TAG).and_then(|s| s.parse::<usize>().ok()) else { continue };
                if p.stroke().is_some() {
                    out.push((n, path_length(p.data())));
                }
            }
            _ => {}
        }
    }
}

/// A step's tagged SVG and the length of each stroke the draw-on animates.
struct StepStrokes {
    tagged: String,
    lengths: Vec<(usize, f32)>,
}

impl StepStrokes {
    fn heap_bytes(&self) -> usize {
        self.tagged.len() + self.lengths.len() * std::mem::size_of::<(usize, f32)>()
    }
}

const MAX_STEP_STROKES_BYTES: usize = 4 << 20;

type StepKey = (u64, ThemeFingerprint, usize);

#[derive(Default)]
struct StepStrokesCache {
    entries: HashMap<StepKey, (Arc<StepStrokes>, usize, u64)>,
    bytes: usize,
    tick: u64,
}

impl StepStrokesCache {
    fn get(&mut self, key: &StepKey) -> Option<Arc<StepStrokes>> {
        let entry = self.entries.get_mut(key)?;
        entry.2 = self.tick;
        self.tick += 1;
        Some(entry.0.clone())
    }

    fn insert(&mut self, key: StepKey, built: Arc<StepStrokes>) {
        if let Some((_, old_bytes, _)) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(old_bytes);
        }
        let bytes = built.heap_bytes();
        if bytes > MAX_STEP_STROKES_BYTES {
            return;
        }
        while !self.entries.is_empty() && (self.entries.len() >= MAX_CACHE_ENTRIES || self.bytes + bytes > MAX_STEP_STROKES_BYTES) {
            let Some(oldest) = self.entries.iter().min_by_key(|(_, (_, _, t))| *t).map(|(k, _)| k.clone()) else {
                break;
            };
            if let Some((_, old_bytes, _)) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(old_bytes);
            }
        }
        let stamp = self.tick;
        self.tick += 1;
        self.bytes += bytes;
        self.entries.insert(key, (built, bytes, stamp));
    }
}

static STEPS: LazyLock<Mutex<StepStrokesCache>> = LazyLock::new(|| Mutex::new(StepStrokesCache::default()));

fn step_strokes(svg: &str, t: &Theme, step: usize) -> Result<Arc<StepStrokes>, String> {
    let key = (hash_svg(svg), ThemeFingerprint::of(t), step);
    if let Some(hit) = STEPS.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Ok(hit);
    }
    let opts = usvg_options();
    let prepared = prepared_svg(svg, t, &opts)?;
    let tagged = tag_drawables(&isolate_step_layer(&prepared, Some(step + 1)));
    let tree = usvg::Tree::from_str(&tagged, &opts).map_err(|e| e.to_string())?;
    let mut lengths = Vec::new();
    collect_lengths(tree.root(), &mut lengths);
    let built = Arc::new(StepStrokes { tagged, lengths });
    STEPS.lock().unwrap_or_else(|e| e.into_inner()).insert(key, built.clone());
    Ok(built)
}

/// The step (0-based) as SVG with every stroke dashed `elapsed_ms` into its draw-on.
pub fn frame_svg(svg: &str, t: &Theme, step: usize, elapsed_ms: f32) -> Result<String, String> {
    let strokes = step_strokes(svg, t, step)?;
    let at = quantised(elapsed_ms) as f32 * FRAME_MS;
    let mut out = strokes.tagged.clone();
    for (n, length) in &strokes.lengths {
        let needle = format!(" id=\"{TAG}{n}\"");
        let dashes = format!("{needle} stroke-dasharray=\"{length} {length}\" stroke-dashoffset=\"{}\"", dash_offset(*length, at));
        out = out.replacen(&needle, &dashes, 1);
    }
    Ok(out)
}

type FrameKey = (u64, ThemeFingerprint, usize, u32);
type Frames = Vec<(FrameKey, Arc<RenderImage>)>;
static FRAMES: LazyLock<Mutex<Frames>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// The raster of the step `elapsed_ms` into its draw-on. Only the newest few frames are kept, and the ones dropped are
/// released from the atlas.
pub fn frame_image(svg: &str, t: &Theme, step: usize, elapsed_ms: f32, window: &mut Window) -> Option<Arc<RenderImage>> {
    let key = (hash_svg(svg), ThemeFingerprint::of(t), step, quantised(elapsed_ms));
    if let Some((_, hit)) = FRAMES.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == key) {
        return Some(hit.clone());
    }
    let frame = frame_svg(svg, t, step, elapsed_ms).ok()?;
    let image = rasterize_svg_tree(&frame, &usvg_options(), false).ok()?.image;
    let mut frames = FRAMES.lock().unwrap_or_else(|e| e.into_inner());
    frames.push((key, image.clone()));
    while frames.len() > KEPT_FRAMES {
        let (_, old) = frames.remove(0);
        let _ = window.drop_image(old);
    }
    Some(image)
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;
    use crate::theme::ThemeInputs;

    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100" style="fill:none;stroke-linecap:round">
<g data-step="1" data-caption="A line"><path d="M20 30 L180 30" stroke="#000" stroke-width="4" stroke-dasharray="3 3"/><circle id="c" cx="100" cy="70" r="10" stroke="#000" stroke-width="2"/></g>
<g data-step="2" data-caption="Another"><line x1="20" y1="90" x2="180" y2="90" stroke="#000" stroke-width="4"/></g>
</svg>"##;

    fn theme() -> Theme {
        Theme::resolve(&ThemeInputs::default(), false)
    }

    fn alpha_coverage(svg: &str) -> usize {
        let image = rasterize_svg_tree(svg, &usvg_options(), true).expect("raster");
        image.rgba.chunks(4).filter(|px| px[3] > 128).count()
    }

    fn offsets(svg: &str) -> Vec<f32> {
        svg.split("stroke-dashoffset=\"").skip(1).map(|rest| rest.split('"').next().unwrap().parse().unwrap()).collect()
    }

    #[test]
    fn the_draw_fraction_is_ease_out_over_600ms() {
        for ms in [0.0, 150.0, 300.0, 450.0, 600.0, 900.0] {
            let want = Ease::Settle.sample((ms / 600.0f32).min(1.0));
            assert!((draw_fraction(ms) - want).abs() < 1e-5, "{ms}ms");
        }
        assert_eq!(draw_fraction(0.0), 0.0);
        assert_eq!(draw_fraction(600.0), 1.0);
    }

    #[test]
    fn every_drawable_of_the_step_gets_a_dash_set_to_its_own_length() {
        let t = theme();
        let step = step_strokes(SVG, &t, 0).expect("step");
        let lengths: Vec<f32> = step.lengths.iter().map(|(_, l)| *l).collect();
        assert_eq!(lengths.len(), 2, "the line and the circle: {lengths:?}");
        assert!((lengths[0] - 160.0).abs() < 0.5, "line length {}", lengths[0]);
        assert!((lengths[1] - 62.83).abs() < 0.8, "circle length {}", lengths[1]);
        assert!(!step.tagged.contains("stroke-dasharray=\"3 3\""), "the author's dash is held back while drawing");

        for ms in [0.0, 100.0, 300.0, 600.0] {
            let frame = frame_svg(SVG, &t, 0, ms).expect("frame");
            let got = offsets(&frame);
            let at = quantised(ms) as f32 * FRAME_MS;
            for (g, l) in got.iter().zip(&lengths) {
                assert!((g - l * (1.0 - draw_fraction(at))).abs() < 1e-2, "offset at {ms}ms: {g} of {l}");
            }
        }
        assert!(frame_svg(SVG, &t, 1, 0.0).unwrap().contains("stroke-dasharray=\"160 160\""), "the second step's line");
    }

    #[test]
    fn the_stroke_is_revealed_in_proportion_to_the_curve_and_complete_at_600ms() {
        let t = theme();
        let opts = usvg_options();
        let prepared = prepared_svg(SVG, &t, &opts).expect("prepared");
        let full = alpha_coverage(&isolate_step_layer(&prepared, Some(2)));
        assert!(full > 500, "the line has ink: {full}");
        let at = |ms: f32| alpha_coverage(&frame_svg(SVG, &t, 1, ms).unwrap()) as f32 / full as f32;
        assert!(at(0.0) < 0.05, "nothing drawn at 0ms: {}", at(0.0));
        for ms in [100.0, 200.0, 300.0, 400.0] {
            let want = draw_fraction(ms);
            assert!((at(ms) - want).abs() < 0.08, "coverage at {ms}ms: {} want {want}", at(ms));
        }
        assert!((at(600.0) - 1.0).abs() < 0.02, "complete at 600ms: {}", at(600.0));
    }
}
