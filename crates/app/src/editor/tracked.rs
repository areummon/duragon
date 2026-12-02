//! Text with letter-spacing, for the title and the headings (spec 1.5). gpui has no tracking, so each line is shaped once
//! and its glyphs are painted one by one with the spacing added to every advance, as S1 proved. The wrapping is ours too:
//! gpui's would use the untracked advances.
//!
//! CSS adds the spacing after every character, the last one included. A tracked line is therefore `n * tracking`
//! narrower than the shaped one. Ligatures are off under letter-spacing in CSS and shaping gives them one glyph, which
//! this spaces as one; it does not matter for the headings' faces.
use std::ops::Range;
use std::sync::{Arc, Mutex};

use gpui_kit::{
    fill, point, px, size, App, Bounds, Element, ElementId, FontFeatures, FontId, FontStyle, FontWeight, GlobalElementId,
    GlyphId, Hsla, InspectorElementId, LayoutId, Pixels, Point, SharedString, Style, TextRun, Window,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::project::Flat;
use crate::theme::Theme;

#[derive(Clone, Debug)]
struct TRun {
    bytes: Range<usize>,
    weight: f32,
    italic: bool,
    mono: bool,
    color: Hsla,
    strike: bool,
}

struct Inner {
    text: SharedString,
    runs: Vec<TRun>,
    family: &'static str,
    mono: &'static str,
    weight: f32,
    code_bg: Hsla,
    size: f32,
    line_height: f32,
    tracking: f32,
    cache: Mutex<Option<(u32, Arc<Laid>)>>,
}

/// Text to paint with tracking. Cheap to clone; the layout it computes is kept for the last width.
#[derive(Clone)]
pub struct TrackedText(Arc<Inner>);

impl std::fmt::Debug for TrackedText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TrackedText({:?})", self.0.text)
    }
}

#[derive(Clone, Copy, Debug)]
struct Glyph {
    byte: usize,
    /// Left edge from the line's left, tracked.
    x: f32,
    font: FontId,
    id: GlyphId,
    emoji: bool,
    run: usize,
}

#[derive(Debug)]
struct Line {
    bytes: Range<usize>,
    top: f32,
    glyphs: Vec<Glyph>,
    width: f32,
}

/// Where the lines of a text broke at one width.
#[derive(Debug)]
pub struct Laid {
    lines: Vec<Line>,
    pub height: f32,
    pub width: f32,
    ascent: f32,
    descent: f32,
}

impl TrackedText {
    /// `base` colours text that has no colour of its own. `tracking` is in pixels per character.
    pub fn new(flat: &Flat, t: &Theme, size: f32, weight: f32, tracking: f32, line_height: f32, base: Hsla) -> Self {
        let runs = flat
            .runs
            .iter()
            .map(|r| TRun {
                bytes: r.bytes.clone(),
                weight: if r.style.bold { weight.max(700.0) } else { weight },
                italic: r.style.italic,
                mono: r.style.code,
                color: if r.style.link {
                    t.c.ink.into()
                } else {
                    r.style.color.map(|c| t.c.text(super::project::text_color_of(c)).into()).unwrap_or(base)
                },
                strike: r.style.strike,
            })
            .collect();
        Self(Arc::new(Inner {
            text: flat.text.clone().into(),
            runs,
            family: t.font.sans,
            mono: t.font.mono,
            weight,
            code_bg: t.c.code.into(),
            size,
            line_height: size * line_height,
            tracking,
            cache: Mutex::new(None),
        }))
    }

    pub fn text(&self) -> &str {
        &self.0.text
    }

    pub fn size(&self) -> f32 {
        self.0.size
    }

    pub fn line_height(&self) -> f32 {
        self.0.line_height
    }

    fn text_runs(&self, range: Range<usize>) -> Vec<TextRun> {
        let i = &self.0;
        let mut out: Vec<TextRun> = Vec::new();
        let mut covered = range.start;
        let mut push = |len: usize, r: Option<&TRun>| {
            if len == 0 {
                return;
            }
            let (family, weight, italic) = match r {
                Some(r) => (if r.mono { i.mono } else { i.family }, r.weight, r.italic),
                None => (i.family, 400.0, false),
            };
            out.push(TextRun {
                len,
                font: gpui_kit::Font {
                    family: family.into(),
                    features: FontFeatures::default(),
                    fallbacks: None,
                    weight: FontWeight(weight),
                    style: if italic { FontStyle::Italic } else { FontStyle::Normal },
                },
                color: r.map(|r| r.color).unwrap_or_default(),
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        };
        for r in i.runs.iter().filter(|r| r.bytes.end > range.start && r.bytes.start < range.end) {
            let (s, e) = (r.bytes.start.max(range.start), r.bytes.end.min(range.end));
            push(s.saturating_sub(covered), None);
            push(e - s, Some(r));
            covered = e;
        }
        push(range.end.saturating_sub(covered), None);
        out
    }

    /// The lines at `width`, from the cache when the width has not changed.
    pub fn layout(&self, window: &Window, width: f32) -> Arc<Laid> {
        let key = width.to_bits();
        if let Some((k, laid)) = self.0.cache.lock().ok().and_then(|c| c.clone()) {
            if k == key {
                return laid;
            }
        }
        let laid = Arc::new(self.compute(window, width));
        if let Ok(mut c) = self.0.cache.lock() {
            *c = Some((key, laid.clone()));
        }
        laid
    }

    fn compute(&self, window: &Window, width: f32) -> Laid {
        let i = &self.0;
        let ts = window.text_system();
        let mut lines: Vec<Line> = Vec::new();
        let (mut ascent, mut descent) = (0.0f32, 0.0f32);
        let mut base = 0;
        for para in i.text.split('\n') {
            let range = base..base + para.len();
            base = range.end + 1;
            if para.is_empty() {
                lines.push(Line { bytes: range.clone(), top: 0.0, glyphs: Vec::new(), width: 0.0 });
                continue;
            }
            let shaped = ts.shape_line(para.to_string().into(), px(i.size), &self.text_runs(range.clone()), None);
            ascent = ascent.max(f32::from(shaped.ascent));
            descent = descent.max(f32::from(shaped.descent));
            let mut glyphs: Vec<Glyph> = Vec::new();
            for run in &shaped.runs {
                for g in &run.glyphs {
                    let byte = range.start + g.index;
                    let run_ix = i.runs.iter().position(|r| r.bytes.contains(&byte)).unwrap_or(usize::MAX);
                    glyphs.push(Glyph { byte, x: f32::from(g.position.x), font: run.font_id, id: g.id, emoji: g.is_emoji, run: run_ix });
                }
            }
            glyphs.sort_by_key(|g| g.byte);
            for (k, g) in glyphs.iter_mut().enumerate() {
                g.x += k as f32 * i.tracking;
            }
            let total = f32::from(shaped.width) + glyphs.len() as f32 * i.tracking;
            lines.extend(self.wrap(&glyphs, total, range, width));
        }
        if ascent == 0.0 && descent == 0.0 {
            let font = gpui_kit::Font {
                family: i.family.into(),
                features: FontFeatures::default(),
                fallbacks: None,
                weight: FontWeight(i.weight),
                style: FontStyle::Normal,
            };
            let id = ts.resolve_font(&font);
            ascent = f32::from(ts.ascent(id, px(i.size)));
            descent = f32::from(ts.descent(id, px(i.size)));
        }
        let mut y = 0.0;
        for l in &mut lines {
            l.top = y;
            y += i.line_height;
        }
        let w = lines.iter().map(|l| l.width).fold(0.0, f32::max);
        Laid { height: y.max(i.line_height), width: w, lines, ascent, descent }
    }

    /// Breaks one paragraph's glyphs into lines after spaces, the way a browser does: a long word goes on a line of its
    /// own, and a space may hang past the edge.
    fn wrap(&self, glyphs: &[Glyph], total: f32, para: Range<usize>, width: f32) -> Vec<Line> {
        let text = &self.0.text;
        let is_space = |g: &Glyph| text[g.byte..].chars().next().is_some_and(|c| c == ' ' || c == '\t');
        let end_of = |j: usize| glyphs.get(j + 1).map_or(total, |g| g.x);
        let mut out = Vec::new();
        let (mut s, mut candidate) = (0usize, None::<usize>);
        let mut j = 0;
        while j < glyphs.len() {
            let x0 = glyphs[s].x;
            if is_space(&glyphs[j]) {
                candidate = Some(j);
            } else if end_of(j) - x0 > width + 0.01 {
                let cut = match candidate.filter(|c| *c >= s) {
                    Some(c) => c + 1,
                    None if j > s => j,
                    None => j + 1,
                };
                out.push(self.line(glyphs, s, cut, total, &para));
                s = cut;
                candidate = None;
                j = s;
                continue;
            }
            j += 1;
        }
        out.push(self.line(glyphs, s, glyphs.len(), total, &para));
        out
    }

    fn line(&self, glyphs: &[Glyph], s: usize, e: usize, total: f32, para: &Range<usize>) -> Line {
        let x0 = glyphs.get(s).map_or(0.0, |g| g.x);
        let end_x = glyphs.get(e).map_or(total, |g| g.x);
        let start = glyphs.get(s).map_or(para.end, |g| g.byte);
        let end = glyphs.get(e).map_or(para.end, |g| g.byte);
        Line { bytes: start..end, top: 0.0, glyphs: glyphs[s..e].iter().map(|g| Glyph { x: g.x - x0, ..*g }).collect(), width: end_x - x0 }
    }
}

/// Where a tracked leaf was laid out in a frame, with the questions the editor asks of a leaf's geometry.
#[derive(Clone, Debug)]
pub struct TrackedGeometry {
    laid: Arc<Laid>,
    origin: Point<Pixels>,
    bounds_width: Pixels,
    line_height: Pixels,
    len: usize,
}

impl TrackedGeometry {
    pub fn bounds(&self) -> Bounds<Pixels> {
        Bounds::new(self.origin, size(self.bounds_width.max(px(self.laid.width)), px(self.laid.height)))
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn line_height(&self) -> Pixels {
        self.line_height
    }
    pub fn caret_height(&self) -> Pixels {
        px(self.laid.ascent + self.laid.descent)
    }
    pub fn ascent(&self) -> Pixels {
        px(self.laid.ascent)
    }
    fn caret_top(&self, line: &Line) -> f32 {
        line.top + (f32::from(self.line_height) - self.laid.ascent - self.laid.descent) / 2.0
    }
    fn line_of(&self, byte: usize) -> &Line {
        let lines = &self.laid.lines;
        lines.iter().find(|l| byte >= l.bytes.start && byte < l.bytes.end).or_else(|| lines.iter().rev().find(|l| byte >= l.bytes.start)).unwrap_or(&lines[0])
    }
    fn x_in(line: &Line, byte: usize) -> f32 {
        line.glyphs.iter().find(|g| g.byte >= byte).map_or(line.width, |g| g.x)
    }
    /// The top of the line box a caret before leaf byte `index` sits on.
    pub fn position_for_index(&self, index: usize) -> Point<Pixels> {
        let line = self.line_of(index.min(self.len));
        point(self.origin.x + px(Self::x_in(line, index)), self.origin.y + px(line.top))
    }
    /// The byte index of the caret position nearest `at`.
    pub fn index_for_position(&self, at: Point<Pixels>) -> usize {
        let y = f32::from(at.y - self.origin.y);
        let lines = &self.laid.lines;
        let lh = f32::from(self.line_height);
        let line = lines.iter().find(|l| y < l.top + lh).unwrap_or(&lines[lines.len() - 1]);
        let x = f32::from(at.x - self.origin.x);
        let mut best = (line.bytes.end, f32::INFINITY);
        for (k, g) in line.glyphs.iter().enumerate() {
            let right = line.glyphs.get(k + 1).map_or(line.width, |n| n.x);
            for (byte, gx) in [(g.byte, g.x), (line.glyphs.get(k + 1).map_or(line.bytes.end, |n| n.byte), right)] {
                let d = (gx - x).abs();
                if d < best.1 {
                    best = (byte, d);
                }
            }
        }
        best.0
    }
    /// The rectangles of a byte range, one per line it touches.
    pub fn line_rects(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let mut out = Vec::new();
        for line in &self.laid.lines {
            let (s, e) = (range.start.max(line.bytes.start), range.end.min(line.bytes.end));
            if s >= e {
                continue;
            }
            let (x0, x1) = (Self::x_in(line, s), if e >= line.bytes.end { line.width } else { Self::x_in(line, e) });
            out.push(Bounds::new(
                point(self.origin.x + px(x0), self.origin.y + px(self.caret_top(line))),
                size(px(x1 - x0), px(self.laid.ascent + self.laid.descent)),
            ));
        }
        out
    }
}

/// Where tracked leaves report to, shared with the editor element of the frame.
pub type Sink = Rc<RefCell<HashMap<u64, TrackedGeometry>>>;

pub struct TrackedEl {
    key: u64,
    text: TrackedText,
    sink: Sink,
}

impl TrackedEl {
    pub fn new(key: u64, text: TrackedText, sink: Sink) -> Self {
        Self { key, text, sink }
    }
}

impl Element for TrackedEl {
    type RequestLayoutState = ();
    type PrepaintState = Arc<Laid>;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, _: &mut App) -> (LayoutId, ()) {
        let text = self.text.clone();
        let mut style = Style::default();
        style.size.width = gpui_kit::relative(1.).into();
        let id = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.map(f32::from).or(match available.width {
                gpui_kit::AvailableSpace::Definite(w) => Some(f32::from(w)),
                _ => None,
            });
            let laid = text.layout(window, width.unwrap_or(f32::MAX / 4.0));
            size(px(width.unwrap_or(laid.width)), px(laid.height))
        });
        (id, ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, _: &mut App) -> Arc<Laid> {
        let laid = self.text.layout(window, f32::from(bounds.size.width));
        self.sink.borrow_mut().insert(
            self.key,
            TrackedGeometry {
                laid: laid.clone(),
                origin: bounds.origin,
                bounds_width: bounds.size.width,
                line_height: px(self.text.line_height()),
                len: self.text.text().len(),
            },
        );
        laid
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), laid: &mut Arc<Laid>, window: &mut Window, _: &mut App) {
        let i = &self.text.0;
        let pad = (i.line_height - laid.ascent - laid.descent) / 2.0;
        for line in &laid.lines {
            let baseline = bounds.origin.y + px(line.top + pad + laid.ascent);
            let mut code_bg: Option<(f32, f32)> = None;
            let paint_code = |a: f32, b: f32, window: &mut Window| {
                let mut q = fill(
                    Bounds::new(
                        point(bounds.origin.x + px(a - 5.0), bounds.origin.y + px(line.top + pad - 1.0)),
                        size(px(b - a + 10.0), px(laid.ascent + laid.descent + 2.0)),
                    ),
                    i.code_bg,
                );
                q.corner_radii = gpui_kit::Corners::all(px(5.0));
                window.paint_quad(q);
            };
            for (k, g) in line.glyphs.iter().enumerate() {
                let r = i.runs.get(g.run);
                let right = line.glyphs.get(k + 1).map_or(line.width, |n| n.x);
                match (code_bg.take(), r.is_some_and(|r| r.mono)) {
                    (Some((a, _)), true) => code_bg = Some((a, right)),
                    (None, true) => code_bg = Some((g.x, right)),
                    (Some((a, b)), false) => paint_code(a, b, window),
                    (None, false) => {}
                }
            }
            if let Some((a, b)) = code_bg {
                paint_code(a, b, window);
            }
            let mut strike: Option<(f32, f32, Hsla)> = None;
            for (k, g) in line.glyphs.iter().enumerate() {
                let r = i.runs.get(g.run);
                let color = r.map(|r| r.color).unwrap_or_default();
                let origin = point(bounds.origin.x + px(g.x), baseline);
                let _ = if g.emoji { window.paint_emoji(origin, g.font, g.id, px(i.size)) } else { window.paint_glyph(origin, g.font, g.id, px(i.size), color) };
                let right = line.glyphs.get(k + 1).map_or(line.width, |n| n.x);
                match (strike.take(), r.is_some_and(|r| r.strike)) {
                    (Some((a, _, c)), true) => strike = Some((a, right, c)),
                    (None, true) => strike = Some((g.x, right, color)),
                    (Some((a, b, c)), false) => {
                        window.paint_quad(fill(Bounds::new(point(bounds.origin.x + px(a), baseline - px(i.size * 0.3)), size(px(b - a), px(1.))), c));
                    }
                    (None, false) => {}
                }
            }
            if let Some((a, b, c)) = strike {
                window.paint_quad(fill(Bounds::new(point(bounds.origin.x + px(a), baseline - px(i.size * 0.3)), size(px(b - a), px(1.))), c));
            }
        }
    }
}
