//! `NoteEditor`: a note's document, read only. Only the blocks in view plus an overscan are projected and rendered: with
//! 2,000 blocks all rendered a frame took 43 ms, with 16 it took 1.1 ms (editor-host spike). Everything above and below
//! is a height the view remembers or, before the block has been drawn, estimates.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use duragon_editor::{BlockKey, EditorState, Node, Pos};
use gpui_kit::base::text::editor_host::{FlowPosition, RenderContext};
use gpui_kit::base::text::TextViewStyle;
use gpui_kit::*;

use super::element::{EditorElement, LeafInfo};
use super::geometry::FrameGeometry;
use super::layout::{estimate, gap, Ctx, ITEM_GAP};
use super::project::{heading_metrics, Container, Leaf, Projected, Projection, Style, TextRole, TITLE_SIZE};
use crate::theme::{theme, Theme};

/// How far past the viewport blocks are rendered, so a scroll does not show unrendered space.
const OVERSCAN: f32 = 300.0;

/// What a test or a benchmark can read about the last frame.
#[derive(Default, Clone, Debug)]
pub struct Stats {
    pub blocks: usize,
    pub rendered: BlockRange,
    pub projected: usize,
    pub frames: Vec<Duration>,
}

#[derive(Default, Clone, Debug, PartialEq)]
pub struct BlockRange {
    pub first: usize,
    pub end: usize,
}

pub struct NoteEditor {
    state: EditorState,
    projection: Projection,
    geometry: Rc<RefCell<FrameGeometry>>,
    heights: HashMap<BlockKey, f32>,
    estimates: HashMap<BlockKey, ((u32, u32), f32)>,
    /// Per-code-block horizontal scroll handles, keyed by leaf key.
    code_scrolls: HashMap<u64, ScrollHandle>,
    /// The blocks the last render laid out, and what the last prepaint measured for them.
    rendered: Vec<BlockKey>,
    measured: Rc<RefCell<Vec<(BlockKey, f32)>>>,
    viewport: Rc<Cell<Option<Size<Pixels>>>>,
    scroll_y: f32,
    /// When embedded inside `Page`'s scroll container, `Page` owns scrolling and this view sizes to `total`.
    embedded: bool,
    /// Below the last block, so the end of a note can scroll up to the middle of the screen (spec 1.6: 34vh).
    pad_bottom_vh: f32,
    /// Draw every block, for the benchmark that shows what virtualization saves.
    render_all: bool,
    render_context: Option<(Arc<Theme>, RenderContext)>,
    last_doc: Option<Node>,
    pub stats: Rc<RefCell<Stats>>,
}

impl NoteEditor {
    pub fn new(doc: Node) -> Self {
        Self {
            state: EditorState::new(doc),
            projection: Projection::default(),
            geometry: Rc::default(),
            heights: HashMap::new(),
            estimates: HashMap::new(),
            code_scrolls: HashMap::new(),
            rendered: Vec::new(),
            measured: Rc::default(),
            viewport: Rc::default(),
            scroll_y: 0.0,
            embedded: false,
            pad_bottom_vh: 0.0,
            render_all: false,
            render_context: None,
            last_doc: None,
            stats: Rc::default(),
        }
    }

    pub fn embedded(mut self) -> Self {
        self.embedded = true;
        self
    }

    pub fn code_scroll(&self, leaf_key: u64) -> Option<ScrollHandle> {
        self.code_scrolls.get(&leaf_key).cloned()
    }

    /// Sets the horizontal scroll position (`x >= 0`, in pixels scrolled right) of the `index`-th
    /// code block in document order, returning whether a code block was found.
    pub fn scroll_code(&mut self, index: usize, x: f32, cx: &mut Context<Self>) -> bool {
        let mut keys = Vec::new();
        collect_code_keys(&self.state.doc, &mut keys);
        let Some(&key) = keys.get(index) else { return false };
        let handle = self.code_scrolls.entry(key).or_default();
        handle.set_offset(point(px(-x.max(0.0)), px(0.0)));
        cx.notify();
        true
    }

    pub fn state(&self) -> &EditorState {
        &self.state
    }

    pub fn geometry(&self) -> Rc<RefCell<FrameGeometry>> {
        self.geometry.clone()
    }

    pub fn scroll_y(&self) -> f32 {
        self.scroll_y
    }

    pub fn set_scroll_y(&mut self, y: f32, cx: &mut Context<Self>) {
        self.scroll_y = y.max(0.0);
        cx.notify();
    }

    pub fn rendering_everything(mut self) -> Self {
        self.render_all = true;
        self
    }

    pub fn with_bottom_pad(mut self, vh: f32) -> Self {
        self.pad_bottom_vh = vh;
        self
    }

    /// The pixel offset of the top of block `i` from the top of the note, and the total, from remembered heights.
    fn layout(&mut self, width: f32, size: f32) -> (Vec<f32>, Vec<f32>, f32) {
        let blocks = self.state.doc.children();
        let mut tops = Vec::with_capacity(blocks.len());
        let mut heights = Vec::with_capacity(blocks.len());
        let mut y = 0.0;
        let mut prev: Option<Container> = None;
        for (i, b) in blocks.iter().enumerate() {
            let h = match self.heights.get(&b.key()) {
                Some(h) => *h,
                None => {
                    let key = (width.to_bits(), size.to_bits());
                    match self.estimates.get(&b.key()) {
                        Some((k, e)) if *k == key => *e,
                        _ => {
                            let e = estimate(b, width, size);
                            self.estimates.insert(b.key(), (key, e));
                            e
                        }
                    }
                }
            };
            // A block's gap needs its container kind, which the projection knows. Projecting only for the gap would
            // defeat the point, so the kind is read from the node.
            let kind = container_of(b);
            y += match (&prev, i) {
                (_, 0) => super::layout::margin_top(&kind, Ctx::Top),
                (Some(p), _) => gap(p, &kind, Ctx::Top),
                _ => 0.0,
            };
            tops.push(y);
            heights.push(h);
            y += h;
            prev = Some(kind);
        }
        (tops, heights, y)
    }
}

/// Collects leaf keys of all code blocks in `node` (including nested inside quotes/lists) in document order.
fn collect_code_keys(node: &Node, out: &mut Vec<u64>) {
    if matches!(node.ty(), duragon_editor::NodeType::CodeBlock { .. }) {
        out.push(node.key().get());
    } else {
        for c in node.children() {
            collect_code_keys(c, out);
        }
    }
}

/// The layout kind of a top-level node, without projecting its text.
fn container_of(b: &Node) -> Container {
    use duragon_editor::NodeType;
    match b.ty() {
        NodeType::Title => Container::Text { leaf: 0, role: TextRole::Title },
        NodeType::Heading(l) => Container::Text { leaf: 0, role: TextRole::Heading(l.get()) },
        NodeType::Paragraph => Container::Text { leaf: 0, role: TextRole::Paragraph },
        NodeType::CodeBlock { language } => Container::Code { leaf: 0, language: language.clone() },
        NodeType::HorizontalRule => Container::Rule,
        NodeType::Blockquote => Container::Quote(Vec::new()),
        NodeType::BulletList | NodeType::OrderedList { .. } => Container::List { start: None, items: Vec::new() },
        _ => Container::Unknown,
    }
}

fn render_context(t: &Theme) -> RenderContext {
    let size = f32::from(t.size.note);
    let style = TextViewStyle::default()
        .with_foreground(t.c.ink.into())
        .with_selection(hsla(0., 0., 0., 0.))
        .with_inline_code_style(
            StyleRefinement::default().font_family(t.font.mono).text_size(px(size * 0.88)).bg(Hsla::from(t.c.code)).rounded(px(5.)).px(px(5.)).py(px(1.)),
        );
    RenderContext::new(style).with_body_font_size(px(size))
}

/// Draws containers, which is our layout: gaps, markers, the quote rule and the code box.
struct Draw<'a> {
    leaves: &'a [Leaf],
    rc: &'a RenderContext,
    code_scrolls: &'a mut HashMap<u64, ScrollHandle>,
    t: &'a Theme,
    window: &'a mut Window,
    cx: &'a mut App,
}

impl Draw<'_> {
    fn leaf(&mut self, i: usize) -> AnyElement {
        let leaf = &self.leaves[i];
        leaf.node.render_with_id(("leaf", leaf.key), FlowPosition::at(&[&leaf.node], 0, true), self.rc, self.window, self.cx)
    }

    fn stack(&mut self, children: &[Container], ctx: Ctx) -> Vec<AnyElement> {
        let mut out = Vec::with_capacity(children.len());
        for (i, c) in children.iter().enumerate() {
            let top = if i == 0 { 0.0 } else { gap(&children[i - 1], c, ctx) };
            out.push(div().mt(px(top)).child(self.container(c)).into_any_element());
        }
        out
    }

    fn container(&mut self, c: &Container) -> AnyElement {
        let t = self.t;
        let size = f32::from(t.size.note);
        match c {
            Container::Text { leaf, role } => {
                let el = self.leaf(*leaf);
                match role {
                    TextRole::Paragraph => div()
                        .w_full()
                        .font_family(t.font.sans)
                        .line_height(relative(1.8))
                        .text_size(px(size))
                        .letter_spacing(relative(-0.004))
                        .child(el)
                        .into_any_element(),
                    TextRole::Title => div()
                        .w_full()
                        .font_family(t.font.sans)
                        .font_weight(FontWeight(500.0))
                        .text_size(px(TITLE_SIZE))
                        .line_height(relative(1.15))
                        .letter_spacing(relative(-0.032))
                        .child(el)
                        .into_any_element(),
                    TextRole::Heading(level) => {
                        let (em, weight, tracking) = heading_metrics(*level);
                        div()
                            .w_full()
                            .font_family(t.font.sans)
                            .font_weight(FontWeight(weight))
                            .text_size(px(em * size))
                            .line_height(relative(1.3))
                            .letter_spacing(relative(tracking))
                            .child(el)
                            .into_any_element()
                    }
                }
            }
            Container::Code { leaf, .. } => {
                let key = self.leaves[*leaf].key;
                let handle = self.code_scrolls.entry(key).or_default().clone();
                div()
                    .w_full()
                    .rounded(px(10.))
                    .bg(t.c.code)
                    .overflow_hidden()
                    .child(
                        div()
                            .id(("code-scroll", key))
                            .w_full()
                            .flex()
                            .overflow_x_scroll()
                            .restrict_scroll_to_axis()
                            .track_scroll(&handle)
                            .font_family(t.font.mono)
                            .text_size(px(13.5))
                            .line_height(relative(1.6))
                            .letter_spacing(px(0.))
                            .text_color(t.c.ink)
                            .whitespace_nowrap()
                            .child(div().flex_none().min_w_full().px(px(18.)).py(px(16.)).child(self.leaf(*leaf))),
                    )
                    .into_any_element()
            }
            Container::Rule => div().w_full().h(px(1.)).bg(t.c.rule).into_any_element(),
            Container::Quote(children) => {
                let inner = self.stack(children, Ctx::Quote);
                div().w_full().pl(px(18.)).border_l(px(2.)).border_color(t.c.rule).flex().flex_col().children(inner).into_any_element()
            }
            Container::List { start, items } => {
                let mut rows = Vec::with_capacity(items.len());
                for (n, item) in items.iter().enumerate() {
                    let marker = match start {
                        None => div()
                            .absolute()
                            .left(px(-14. - 2.7))
                            .top(px(size * 1.8 / 2. - 0.4 - 2.7))
                            .size(px(5.4))
                            .rounded_full()
                            .bg(t.c.faint)
                            .into_any_element(),
                        Some(s) => div()
                            .absolute()
                            .left(px(-size * 1.5))
                            .w(px(size * 1.5 - 5.))
                            .flex()
                            .justify_end()
                            .text_color(t.c.faint)
                            .child(format!("{}.", *s as usize + n))
                            .into_any_element(),
                    };
                    let inner = self.stack(item, Ctx::Item);
                    rows.push(div().relative().mt(px(if n == 0 { 0. } else { ITEM_GAP })).child(marker).children(inner).into_any_element());
                }
                div().w_full().pl(px(size * 1.5)).flex().flex_col().children(rows).into_any_element()
            }
            Container::Unknown => div().into_any_element(),
        }
    }
}

impl Render for NoteEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let started = Instant::now();
        let t = theme(cx);
        let style = Style { theme: t.clone() };
        let size = style.size();
        let vp = self.viewport.get().unwrap_or_else(|| window.viewport_size());
        let width = f32::from(vp.width);
        let view_h = if self.embedded { f32::from(window.viewport_size().height) } else { f32::from(vp.height) };

        // Heights the last prepaint measured replace estimates. Anchor scroll to the first visible
        // block so measuring a block above the viewport never shifts what is on screen.
        let batch: Vec<(BlockKey, f32)> = self.measured.borrow_mut().drain(..).collect();
        let (tops, hs, total) = if batch.is_empty() {
            self.layout(width, size)
        } else {
            let anchor = if !self.embedded && self.scroll_y > 0.0 {
                let (old_tops, old_hs, _) = self.layout(width, size);
                (0..old_tops.len())
                    .find(|&i| old_tops[i] >= self.scroll_y)
                    .or_else(|| (0..old_tops.len()).find(|&i| old_tops[i] + old_hs[i] > self.scroll_y))
                    .map(|i| (i, old_tops[i]))
            } else {
                None
            };
            let mut moved = false;
            for (k, h) in batch {
                if self.heights.insert(k, h).is_none_or(|old| (old - h).abs() > 0.5) {
                    moved = true;
                }
            }
            let (tops, hs, total) = self.layout(width, size);
            if let Some((i, old_top)) = anchor {
                let delta = tops[i] - old_top;
                if delta.abs() > 0.01 {
                    self.scroll_y = (self.scroll_y + delta).max(0.0);
                }
            }
            if moved {
                cx.notify();
            }
            (tops, hs, total)
        };
        if self.embedded {
            self.scroll_y = self.scroll_y.max(0.0);
        } else {
            let max_scroll = (total + self.pad_bottom_vh * view_h - view_h).max(0.0);
            self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
        }
        let (lo, hi) = (self.scroll_y - OVERSCAN, self.scroll_y + view_h + OVERSCAN);
        let n = tops.len();
        let first = (0..n).find(|&i| tops[i] + hs[i] >= lo).unwrap_or(n);
        let end = (first..n).find(|&i| tops[i] > hi).unwrap_or(n);
        let (first, end) = if self.render_all { (0, n) } else { (first, end) };

        let blocks: Vec<Node> = self.state.doc.children()[first..end].to_vec();
        let mut origins = Vec::with_capacity(blocks.len());
        let mut pos: u32 = self.state.doc.children()[..first].iter().map(Node::size).sum();
        for b in &blocks {
            origins.push(Pos::new(pos));
            pos += b.size();
        }
        let projected: Vec<Rc<Projected>> = blocks.iter().map(|b| self.projection.get(b, &style)).collect();

        if self.render_context.as_ref().is_none_or(|(old, _)| !Arc::ptr_eq(old, &t)) {
            self.render_context = Some((t.clone(), render_context(&t)));
        }
        let mut rc = self.render_context.as_ref().map(|(_, rc)| rc.clone()).unwrap_or_else(|| render_context(&t));
        for p in &projected {
            for l in &p.leaves {
                if !l.foreground.is_empty() {
                    rc = rc.with_foreground_ranges(l.key, l.foreground.clone());
                }
            }
        }

        self.rendered = blocks.iter().map(Node::key).collect();
        let mut leaf_infos = Vec::new();
        let mut items: Vec<AnyElement> = Vec::with_capacity(blocks.len());
        for (k, (b, p)) in blocks.iter().zip(&projected).enumerate() {
            let i = first + k;
            let top_gap = if k == 0 { 0.0 } else { tops[i] - (tops[i - 1] + hs[i - 1]) };
            for l in &p.leaves {
                leaf_infos.push(LeafInfo {
                    key: l.key,
                    block: b.key(),
                    map: l.map.shifted(origins[k]),
                    text: l.text.clone(),
                    underlines: l.underlines.clone(),
                    font: l.font,
                    font_size: l.font_size,
                });
            }
            let mut d = Draw { leaves: &p.leaves, rc: &rc, code_scrolls: &mut self.code_scrolls, t: &t, window, cx };
            items.push(div().id(("block", b.key().get())).mt(px(top_gap)).w_full().child(d.container(&p.tree)).into_any_element());
        }
        if self.last_doc.as_ref().is_none_or(|d| !d.ptr_eq(&self.state.doc)) {
            let live: std::collections::HashSet<BlockKey> = self.state.doc.children().iter().map(Node::key).collect();
            self.projection.retain(|k| live.contains(&k));
            let mut code_keys = Vec::new();
            collect_code_keys(&self.state.doc, &mut code_keys);
            let live_code: std::collections::HashSet<u64> = code_keys.into_iter().collect();
            self.code_scrolls.retain(|k, _| live_code.contains(k));
            self.last_doc = Some(self.state.doc.clone());
        }

        {
            let mut s = self.stats.borrow_mut();
            s.blocks = n;
            s.rendered = BlockRange { first, end };
            s.projected = self.projection.projected;
        }

        let keys = self.rendered.clone();
        let measured = self.measured.clone();
        let geometry = self.geometry.clone();
        let offset = if self.embedded {
            tops.get(first).copied().unwrap_or(0.0)
        } else {
            tops.get(first).copied().unwrap_or(0.0) - self.scroll_y
        };
        let flow = div()
            .w_full()
            .mt(px(offset))
            .flex()
            .flex_col()
            .children(items)
            .on_children_prepainted(move |bounds, _, _| {
                *measured.borrow_mut() = keys.iter().zip(&bounds).map(|(k, b)| (*k, f32::from(b.size.height))).collect();
                geometry.borrow_mut().blocks = keys.iter().copied().zip(bounds).collect();
            });

        let mut el = EditorElement::new(flow.into_any_element(), leaf_infos, self.geometry.clone());
        let stats = self.stats.clone();
        el.frame_done = Some(Rc::new(move || {
            let mut s = stats.borrow_mut();
            s.frames.push(started.elapsed());
            if s.frames.len() > 4000 {
                s.frames.drain(..2000);
            }
        }));

        let viewport = self.viewport.clone();
        let mut root = div()
            .id("note-editor")
            .relative()
            .font_family(t.font.sans)
            .text_color(t.c.ink)
            .text_size(px(size))
            .letter_spacing(relative(-0.004));
        if self.embedded {
            root = root.w_full().h(px(total.max(1.0)));
        } else {
            root = root.size_full().overflow_hidden().on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                let d = e.delta.pixel_delta(px(48.));
                this.scroll_y = (this.scroll_y - f32::from(d.y)).max(0.0);
                cx.notify();
            }));
        }
        root.child(
            canvas(
                move |bounds, _, _| viewport.set(Some(bounds.size)),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(el)
    }
}
