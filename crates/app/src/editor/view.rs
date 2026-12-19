//! `NoteEditor`: the interactive note document view.
//!
//! Only the blocks in view plus an overscan are projected and rendered. Selection, mouse
//! interaction (click, drag, shift-click, double/triple click), caret blink (530ms timer with
//! zero idle animation frames), keyboard actions, clipboard, IME (`ime.rs`), and 600ms debounced
//! saving via `Saves` all flow through `NoteEditor::dispatch`.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use duragon_editor::clipboard::{self, Copied};
use duragon_editor::commands::{self, Key};
use duragon_editor::find::FindState;
use duragon_editor::keymap::{self, EditorAction, Outcome};
use duragon_editor::menus::{apply_note_link, apply_slash_item, MenuKind};
use duragon_editor::vim::{Vim, VimMode};
use duragon_editor::{BlockKey, EditorState, HeadingLevel, Mark, Node, NodeType, Pos, Selection, Transaction};
use gpui_kit::base::text::editor_host::{FlowPosition, RenderContext};
use gpui_kit::base::text::TextViewStyle;
use gpui_kit::base::{Scrollbar, ScrollbarMode};
use gpui_kit::*;
use gpui_kit::PathPromptOptions;

use super::bindings;
use super::image_paste;
use super::caret::{CaretOverlay, PlaceholderEntry, PlaceholderOverlay, PlaceholderPaint};
use super::element::{EditorElement, LeafInfo};
use super::geometry::FrameGeometry;
use super::layout::{estimate, gap, Ctx, ITEM_GAP, LINE_HEIGHT};
use super::project::{heading_metrics, Container, Leaf, Projected, Projection, Style, TextRole, TITLE_SIZE};
use crate::services::Failure;
use crate::state::saves::SAVE_DEBOUNCE_MS;
use crate::state::Models;
use crate::theme::{theme, Theme};

/// What `Page` should bring into view after a selection or find change, in window coordinates.
pub struct ScrollRequest {
    pub bounds: Bounds<Pixels>,
    /// A find match goes to the middle of the window when it is out of view; the caret only moves in from the edge.
    pub center: bool,
}

/// How far past the viewport blocks are rendered, so a scroll does not show unrendered space.
const OVERSCAN: f32 = 300.0;

/// Caret blink half-period in milliseconds (standard 530ms).
pub const CARET_BLINK_MS: u64 = 530;

/// Events emitted by `NoteEditor` for cross-entity reactions (threads collapse, speech interrupt).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    Typed,
    Changed,
    SelectionChanged,
}

impl EventEmitter<EditorEvent> for NoteEditor {}

/// Where a stored image comes from: a file on disk, or bytes already in memory (a pasted picture).
pub enum ImageInput {
    File(std::path::PathBuf),
    Bytes { bytes: Vec<u8>, alt: String },
}

/// Internal clipboard cache holding the last copied ProseMirror slice across note switches.
#[derive(Default)]
pub struct EditorClipboard(pub Option<Copied>);

impl Global for EditorClipboard {}

#[derive(Clone, Copy, Debug)]
enum DragMode {
    Char,
    Word(Pos, Pos),
    Block(Pos, Pos),
}

/// A press that began inside the selection. Dragged on, it moves the selection (ProseMirror's drag and drop);
/// let go without moving, it puts the caret where it was pressed.
#[derive(Clone, Copy, Debug)]
struct DragMove {
    press: Point<Pixels>,
    pos: Pos,
    active: bool,
    over: Option<Pos>,
}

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

/// Block keys are sequential counters, so spreading their bits is all a map of them needs. SipHash showed up in the
/// per-keystroke layout of long notes, which looks every block up.
#[derive(Default)]
struct KeyHasher(u64);

impl std::hash::Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0.rotate_left(8) ^ u64::from(*b)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0 ^ n).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

type KeyMap<V> = HashMap<BlockKey, V, std::hash::BuildHasherDefault<KeyHasher>>;

#[derive(Clone, Copy)]
struct BlockSpan {
    top: f32,
    height: f32,
}

struct CachedLayout {
    doc: Node,
    width_bits: u32,
    size_bits: u32,
    heights_gen: u64,
    spans: Vec<BlockSpan>,
    total: f32,
}

fn empty_reply_counts() -> &'static HashMap<String, usize> {
    static EMPTY: std::sync::OnceLock<HashMap<String, usize>> = std::sync::OnceLock::new();
    EMPTY.get_or_init(HashMap::new)
}

pub struct NoteEditor {
    note_id: Option<String>,
    pub(crate) state: EditorState,
    projection: Projection,
    pub(crate) geometry: Rc<RefCell<FrameGeometry>>,
    heights: KeyMap<f32>,
    heights_gen: u64,
    estimates: RefCell<KeyMap<((u32, u32), f32)>>,
    layout_cache: RefCell<Option<CachedLayout>>,
    last_view_h: f32,
    /// Per-code-block horizontal scroll handles, keyed by leaf key.
    code_scrolls: HashMap<u64, ScrollHandle>,
    /// The blocks the last render laid out, and what the last prepaint measured for them.
    rendered: Vec<BlockKey>,
    measured: Rc<RefCell<Vec<(BlockKey, f32)>>>,
    viewport: Rc<Cell<Option<Size<Pixels>>>>,
    scroll_y: f32,
    /// When embedded inside `Page`'s scroll container, `Page` owns scrolling and this view sizes to `total`.
    embedded: bool,
    /// V7 scroll-anchoring delta for embedded mode: `Page` consumes and applies this to its scroll handle.
    page_scroll_delta: Cell<f32>,
    /// Below the last block, so the end of a note can scroll up to the middle of the screen (spec 1.6: 34vh).
    pad_bottom_vh: f32,
    /// Draw every block, for the benchmark that shows what virtualization saves.
    render_all: bool,
    render_context: Option<(Arc<Theme>, RenderContext)>,
    pub stats: Rc<RefCell<Stats>>,

    // --- E3 editing state ---
    focus: FocusHandle,
    needs_focus: bool,
    pub(crate) marked_range: Option<Range<Pos>>,
    pub(crate) composition_id: i64,
    goal_x: Option<Pixels>,
    dragging: Option<DragMode>,
    drag_move: Option<DragMove>,
    /// Where a file being dragged over the note would land, for the drop indicator.
    file_over: Option<Pos>,
    /// The note link a left press landed on; released on the same link, it opens that note.
    link_press: Option<String>,
    caret_visible: bool,
    blink_task: Option<Task<()>>,
    was_focused: bool,
    epoch: Instant,
    dirty: bool,
    save_debounce: Option<Task<()>>,
    pending_scroll_caret: Cell<bool>,
    /// A find match to centre, set after the caret scroll request so it takes the place of the caret.
    scroll_find: Cell<Option<Pos>>,
    caret_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    // --- E6 Vim state ---
    pub(crate) vim: Vim,
    pub(crate) vim_override: Option<bool>,

    // --- E5 editor surfaces ---
    find: FindState,
    inline_menu: super::menus::InlineMenuState,
    code_tools: super::code_tools::CodeToolsState,
    selection_pin: Option<Range<Pos>>,
    math_atoms_frame: Vec<(Pos, Pos, u32)>,

    // --- E7 Riddle state ---
    riddle: super::riddle::RiddleState,
    widgets: super::widgets::WidgetHost,
}

impl Focusable for NoteEditor {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl NoteEditor {
    pub fn new(doc: Node, cx: &mut Context<Self>) -> Self {
        let selection = commands::autofocus_selection(&doc, false);
        Self::with_selection(None, doc, selection, cx)
    }

    pub fn for_note(note_id: String, doc: Node, select_title: bool, cx: &mut Context<Self>) -> Self {
        let selection = commands::autofocus_selection(&doc, select_title);
        let mut editor = Self::with_selection(Some(note_id), doc, selection, cx);
        editor.embedded = true;
        editor.needs_focus = true;
        if let Some(models) = cx.try_global::<Models>().cloned() {
            let mut was_on = models.settings.read(cx).value().vim_mode;
            cx.observe(&models.settings, move |editor, settings, cx| {
                let on = settings.read(cx).value().vim_mode;
                if on && !was_on {
                    editor.vim.reset(VimMode::Normal);
                    cx.notify();
                }
                was_on = on;
            })
            .detach();
        }
        editor
    }

    fn with_selection(note_id: Option<String>, doc: Node, selection: Selection, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        cx.observe_global::<crate::theme::ThemeState>(|_, cx| cx.notify()).detach();
        let state = EditorState::load(doc, selection);
        let riddle = super::riddle::RiddleState::new(&state);
        Self {
            note_id,
            state,
            projection: Projection::default(),
            geometry: Rc::default(),
            heights: KeyMap::default(),
            heights_gen: 0,
            estimates: RefCell::new(KeyMap::default()),
            layout_cache: RefCell::new(None),
            last_view_h: 0.0,
            code_scrolls: HashMap::new(),
            rendered: Vec::new(),
            measured: Rc::default(),
            viewport: Rc::default(),
            scroll_y: 0.0,
            embedded: false,
            page_scroll_delta: Cell::new(0.0),
            pad_bottom_vh: 0.0,
            render_all: false,
            render_context: None,
            stats: Rc::default(),
            focus,
            needs_focus: false,
            marked_range: None,
            composition_id: 0,
            goal_x: None,
            dragging: None,
            drag_move: None,
            file_over: None,
            link_press: None,
            caret_visible: true,
            blink_task: None,
            was_focused: false,
            epoch: Instant::now(),
            dirty: false,
            save_debounce: None,
            pending_scroll_caret: Cell::new(false),
            scroll_find: Cell::new(None),
            caret_bounds: Rc::default(),
            vim: Vim::new(),
            vim_override: None,
            find: FindState::default(),
            inline_menu: super::menus::InlineMenuState::default(),
            code_tools: super::code_tools::CodeToolsState::default(),
            selection_pin: None,
            math_atoms_frame: Vec::new(),
            riddle,
            widgets: super::widgets::WidgetHost::default(),
        }
    }

    /// Where `target` sits in the current document, indexed once per document version.
    pub fn quote_range(&self, target: &str) -> Option<std::ops::Range<Pos>> {
        self.riddle.quotes.borrow_mut().find(&self.state.doc, target)
    }

    pub fn widget_cards(&self, cx: &App) -> Vec<Entity<crate::views::thread_card::ThreadCard>> {
        self.widgets.cards(cx)
    }

    pub fn widget_q_marks(&self) -> Vec<Entity<super::widgets::QMarkView>> {
        self.widgets.q_marks()
    }

    pub fn widget_answers(&self) -> Vec<Entity<super::widgets::InlineAnswerView>> {
        self.widgets.answers()
    }

    pub fn close_widget_menus(&mut self, cx: &mut Context<Self>) -> bool {
        self.widgets.close_menus(cx)
    }

    /// The line a read-along is in flight for, until it is answered, cancelled, or its line is deleted.
    pub fn read_target(&self) -> Option<&str> {
        self.riddle.changes.read_target()
    }

    /// Wires this editor to the open note's `Threads` entity (`design.md` §3.3 & §4).
    /// Subscribes `NoteEditor` to `ThreadsEvent` (anchors + quiet line-after-answer) and
    /// subscribes `Threads` to `EditorEvent::Typed` (`collapse_on_type`).
    pub fn attach_threads(&mut self, threads: Entity<crate::state::Threads>, cx: &mut Context<Self>) {
        self.riddle.threads = Some(threads.clone());
        let requests = threads.read(cx).anchor_requests();
        self.riddle.anchors.sync(&self.state.doc, &requests);

        let sub_threads = cx.subscribe(&threads, |editor, threads, event, cx| {
            use crate::state::ThreadsEvent;
            match event {
                ThreadsEvent::Arrived(id) => {
                    let answered_target = threads.read(cx).find(id).map(|t| t.quote.trim().to_string());
                    if answered_target.as_deref() == editor.riddle.changes.read_target() {
                        editor.riddle.changes.clear_read_target();
                    }
                    editor.sync_anchors_and_line_after(&threads, cx);
                }
                ThreadsEvent::Quiet(target) => {
                    if editor.riddle.changes.read_target() == Some(target.trim()) {
                        editor.riddle.changes.clear_read_target();
                    }
                    editor.sync_anchors_and_line_after(&threads, cx);
                }
                ThreadsEvent::Changed => editor.sync_anchors_and_line_after(&threads, cx),
                ThreadsEvent::MessageArrived(_) | ThreadsEvent::RiddledMessage { .. } => {
                    cx.notify();
                }
            }
        });

        let editor_ent = cx.entity();
        let threads_for_type = threads.clone();
        let sub_typed = cx.subscribe(&editor_ent, move |_, _, event: &EditorEvent, cx| {
            if *event == EditorEvent::Typed {
                threads_for_type.update(cx, |th, cx| th.collapse_on_type(cx));
            }
        });

        self.riddle._subs = vec![sub_threads, sub_typed];
        cx.notify();
    }

    /// Re-syncs anchor placements with `threads` and opens the quiet empty line after any
    /// freshly arrived (<4s) `Reply` thread (once per thread id).
    fn sync_anchors_and_line_after(&mut self, threads: &Entity<crate::state::Threads>, cx: &mut Context<Self>) {
        let requests = threads.read(cx).anchor_requests();
        self.riddle.anchors.sync(&self.state.doc, &requests);

        let just_arrived: Vec<(String, String)> = {
            let th = threads.read(cx);
            th.list
                .iter()
                .filter(|t| {
                    t.status == duragon_core::model::ThreadStatus::Open
                        && t.kind == duragon_core::model::ThreadKind::Reply
                        && !self.riddle.placed_line_after.contains(&t.id)
                        && th.is_just_arrived(&t.id, cx)
                })
                .map(|t| (t.id.clone(), t.quote.clone()))
                .collect()
        };

        for (id, quote) in just_arrived {
            if self.riddle.placed_line_after.len() >= 200 {
                self.riddle.placed_line_after.clear();
            }
            self.riddle.placed_line_after.insert(id.clone());
            if let Some(range) = self.riddle.anchors.range(&id) {
                if let Some(tr) = super::riddle::line_after_answer_tx(&self.state, range.end, &quote, self.now_ms()) {
                    self.dispatch(tr, cx);
                }
            }
        }
        cx.notify();
    }

    pub fn active_widgets(&self) -> &[String] {
        &self.riddle.last_widgets
    }

    pub fn anchor_range(&self, thread_id: &str) -> Option<Range<Pos>> {
        self.riddle.anchors.range(thread_id)
    }

    fn ensure_layout(&self, width: f32, size: f32) -> std::cell::Ref<'_, CachedLayout> {
        let width_bits = width.to_bits();
        let size_bits = size.to_bits();
        let hit = self.layout_cache.borrow().as_ref().is_some_and(|c| {
            c.doc.ptr_eq(&self.state.doc)
                && c.width_bits == width_bits
                && c.size_bits == size_bits
                && c.heights_gen == self.heights_gen
        });
        if !hit {
            let blocks = self.state.doc.children();
            let mut spans = Vec::with_capacity(blocks.len());
            let mut estimates = self.estimates.borrow_mut();
            let key = (width_bits, size_bits);
            let mut y = 0.0f32;
            let mut prev: Option<Container> = None;
            for (i, b) in blocks.iter().enumerate() {
                let h = match self.heights.get(&b.key()) {
                    Some(&h) => h,
                    None => match estimates.get(&b.key()) {
                        Some((k, e)) if *k == key => *e,
                        _ => {
                            let e = estimate(b, width, size);
                            estimates.insert(b.key(), (key, e));
                            e
                        }
                    },
                };
                let kind = container_of(b);
                y += match (&prev, i) {
                    (_, 0) => super::layout::margin_top(&kind, Ctx::Top),
                    (Some(p), _) => gap(p, &kind, Ctx::Top),
                    _ => 0.0,
                };
                spans.push(BlockSpan { top: y, height: h });
                y += h;
                prev = Some(kind);
            }
            *self.layout_cache.borrow_mut() = Some(CachedLayout {
                doc: self.state.doc.clone(),
                width_bits,
                size_bits,
                heights_gen: self.heights_gen,
                spans,
                total: y,
            });
        }
        std::cell::Ref::map(self.layout_cache.borrow(), |opt| opt.as_ref().unwrap())
    }

    /// Top-of-block `(BlockKey, y)` in editor-local pixels for the top-level block containing `pos`,
    /// using measured heights where available and estimates elsewhere (matching `NoteEditor::ensure_layout`).
    pub fn block_top_for_pos(&self, pos: Pos, width: f32, size: f32) -> Option<(BlockKey, f32)> {
        let blocks = self.state.doc.children();
        if blocks.is_empty() {
            return None;
        }
        let layout = self.ensure_layout(width, size);
        let (idx, _) = self.state.doc.content().find_index(pos.get().saturating_sub(1));
        if idx < blocks.len() {
            Some((blocks[idx].key(), layout.spans[idx].top))
        } else {
            blocks.last().map(|b| (b.key(), layout.total))
        }
    }

    /// Estimated y in editor-local pixels for `pos` (block top plus intra-block line offset), used
    /// for offscreen virtualized margin thread anchors before their block scrolls into view.
    pub fn estimated_y_for_pos(&self, pos: Pos, width: f32, size: f32) -> Option<f32> {
        let blocks = self.state.doc.children();
        if blocks.is_empty() {
            return None;
        }
        let layout = self.ensure_layout(width, size);
        let (idx, cur) = self.state.doc.content().find_index(pos.get().saturating_sub(1));
        if idx < blocks.len() {
            let BlockSpan { top: y, height: h } = layout.spans[idx];
            let local = pos.get().saturating_sub(cur + 1);
            let intra = super::layout::estimate_pos_offset(&blocks[idx], local, width, size).min((h - size).max(0.0));
            Some(y + intra)
        } else {
            Some(layout.total)
        }
    }

    fn dispatch_riddle_reactions(&mut self, reactions: Vec<duragon_editor::changes::Reaction>, cx: &mut Context<Self>) {
        let Some(note_id) = self.note_id.clone() else {
            return;
        };
        if reactions.is_empty() {
            return;
        }
        let threads = self.riddle.threads.clone();
        for reaction in reactions {
            if matches!(reaction, duragon_editor::changes::Reaction::CancelRead) {
                super::riddle::run_reaction(&note_id, reaction, threads.as_ref(), cx);
            } else {
                // Flush pending doc edits into SQLite before launching the AI task so the core reads
                // the latest typed text.
                let flushed = self.flush(cx);
                let note_id = note_id.clone();
                let threads = threads.clone();
                cx.spawn(async move |_, cx| {
                    let _ = flushed.await;
                    cx.update(|cx| super::riddle::run_reaction(&note_id, reaction, threads.as_ref(), cx));
                })
                .detach();
            }
        }
    }

    fn schedule_riddle_settle(&mut self, cx: &mut Context<Self>) {
        if self.note_id.is_none() || cx.try_global::<Models>().is_none() {
            return;
        }
        let delay = super::riddle::reading_pace_ms(cx);
        self.riddle.settle_debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(delay)).await;
            let _ = this.update(cx, |editor, cx| {
                editor.riddle.settle_debounce = None;
                let mind = super::riddle::active_mind_names(cx);
                let reading = super::riddle::is_reading_along(cx);
                let just_my_words = super::riddle::is_just_my_words(cx);
                let open_blocks = editor.riddle.anchors.covered_top_level_blocks(&editor.state.doc);
                let reply_counts = editor
                    .riddle
                    .threads
                    .as_ref()
                    .map(|t| t.read(cx).reply_counts_by_quote());
                let reactions = editor.riddle.changes.settle(
                    &editor.state,
                    &mind,
                    reading,
                    just_my_words,
                    &open_blocks,
                    reply_counts.as_deref().unwrap_or_else(|| empty_reply_counts()),
                );
                editor.dispatch_riddle_reactions(reactions, cx);
            });
        }));
    }

    pub fn embedded(mut self) -> Self {
        self.embedded = true;
        self
    }

    pub fn note_id(&self) -> Option<&str> {
        self.note_id.as_deref()
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn marked_range(&self) -> Option<Range<Pos>> {
        self.marked_range.clone()
    }

    pub fn caret_visible(&self) -> bool {
        self.caret_visible
    }

    pub fn take_needs_focus(&mut self) -> bool {
        std::mem::take(&mut self.needs_focus)
    }

    pub fn request_focus(&mut self) {
        self.needs_focus = true;
    }

    pub fn select_title(&mut self, cx: &mut Context<Self>) {
        let (start, end) = commands::title_range(&self.state.doc);
        let mut tr = self.state.tr(duragon_editor::Origin::Command, self.now_ms());
        tr.set_selection(Selection::new(start, end));
        self.dispatch(tr, cx);
        self.needs_focus = true;
    }

    /// Focuses the editor at the end of the last writable line without jumping the scroll offset.
    pub fn focus_end_without_scroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let end_sel = commands::move_doc_edge(&self.state, true, false);
        if self.state.selection != end_sel {
            let mut tr = self.state.tr(duragon_editor::Origin::Command, self.now_ms());
            tr.set_selection(end_sel);
            self.dispatch(tr, cx);
        }
        self.pending_scroll_caret.set(false);
        cx.notify();
    }

    /// Consumes any accumulated V7 scroll-anchoring delta for `Page` in embedded mode.
    pub fn take_page_scroll_delta(&self) -> f32 {
        self.page_scroll_delta.replace(0.0)
    }

    /// Consumes the latest measured bounds of what scrolling should bring into view: the caret, or a find match.
    pub fn take_scroll_request(&self) -> Option<ScrollRequest> {
        if self.pending_scroll_caret.get() {
            if let Some(bounds) = self.caret_bounds.take() {
                self.pending_scroll_caret.set(false);
                return Some(ScrollRequest { bounds, center: self.scroll_find.take().is_some() });
            }
        }
        None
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
        let next = y.max(0.0);
        if (self.scroll_y - next).abs() < 0.01 {
            return;
        }
        if self.embedded
            && !self.render_all
            && self.scroll_find.get().is_none()
            && self.measured.borrow().is_empty()
            && self.last_view_h > 0.0
        {
            if let Some(cache) = self.layout_cache.borrow().as_ref() {
                if cache.doc.ptr_eq(&self.state.doc) && cache.heights_gen == self.heights_gen {
                    let (lo, hi) = (next - OVERSCAN, next + self.last_view_h + OVERSCAN);
                    let first = cache.spans.partition_point(|s| s.top + s.height < lo);
                    let end = first + cache.spans[first..].partition_point(|s| s.top <= hi);
                    let stats = self.stats.borrow();
                    if stats.blocks == cache.spans.len()
                        && stats.rendered.first == first
                        && stats.rendered.end == end
                    {
                        self.scroll_y = next;
                        return;
                    }
                }
            }
        }
        self.scroll_y = next;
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

    pub fn now_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    /// The single mutation path: applies `tx`, updates selection/blink/scroll, maps anchors,
    /// runs ChangeWatch, emits events, and schedules a 600ms debounced save via `Saves`.
    pub fn dispatch(&mut self, tx: Transaction, cx: &mut Context<Self>) {
        let applied = self.state.apply(tx);
        self.state = applied.state.clone();
        self.goal_x = None;
        self.pending_scroll_caret.set(true);
        self.scroll_find.set(None);
        self.reset_blink(cx);
        if applied.doc_changed {
            self.dirty = true;
            self.find.remap(&self.state);
            if let Some(ref threads) = self.riddle.threads {
                let requests = threads.read(cx).anchor_requests();
                self.riddle.anchors.update(&requests, &applied);
            }
            self.schedule_save(cx);
            cx.emit(EditorEvent::Changed);
            if applied.typing {
                let mind = super::riddle::active_mind_names(cx);
                let just_my_words = super::riddle::is_just_my_words(cx);
                let reply_counts = self
                    .riddle
                    .threads
                    .as_ref()
                    .map(|t| t.read(cx).reply_counts_by_quote());
                let reactions = self.riddle.changes.on_edit(
                    &self.state,
                    &mind,
                    just_my_words,
                    reply_counts.as_deref().unwrap_or_else(|| empty_reply_counts()),
                );
                self.dispatch_riddle_reactions(reactions, cx);
                self.schedule_riddle_settle(cx);
                cx.emit(EditorEvent::Typed);
            } else {
                self.riddle.changes.sync_baseline(&self.state);
            }
        } else {
            cx.emit(EditorEvent::SelectionChanged);
        }
        self.sync_inline_menu(cx);
        cx.notify();
    }

    fn set_selection(&mut self, sel: Selection, keep_goal_x: bool, cx: &mut Context<Self>) {
        if sel == self.state.selection {
            return;
        }
        let saved_goal = if keep_goal_x { self.goal_x } else { None };
        let mut tr = self.state.tr(duragon_editor::Origin::Command, self.now_ms());
        tr.set_selection(sel);
        self.dispatch(tr, cx);
        self.goal_x = saved_goal;
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.note_id.is_none() || cx.try_global::<Models>().is_none() {
            return;
        }
        self.save_debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(SAVE_DEBOUNCE_MS)).await;
            let _ = this.update(cx, |editor, cx| {
                editor.commit_save(cx);
            });
        }));
    }

    fn commit_save(&mut self, cx: &mut Context<Self>) {
        self.save_debounce = None;
        if !self.dirty {
            return;
        }
        let Some(note_id) = self.note_id.clone() else { return };
        if cx.try_global::<Models>().is_none() {
            return;
        }
        let doc = self.state.doc.clone();
        if Models::cloned(cx).saves.update(cx, |saves, cx| saves.put_node(note_id, doc, cx)) {
            self.dirty = false;
        } else {
            // A hold on the note refused the words: they stay dirty and are offered again.
            self.schedule_save(cx);
        }
    }

    /// Hands what was typed to `Saves` one last time, then stops saving: this editor's note is no longer shown,
    /// and words a hold refuses (a restored draft, a deleted note) are dropped rather than written over it later.
    pub fn retire(&mut self, cx: &mut Context<Self>) {
        self.commit_save(cx);
        self.save_debounce = None;
        self.dirty = false;
        self.note_id = None;
    }

    /// Window close: this note's unsaved words join everything else `Saves` has waiting, and all of it is written
    /// before the process exits. A hold on the note refuses its words, as it does any other write.
    pub fn flush_sync(&mut self, cx: &mut Context<Self>) {
        self.save_debounce = None;
        let last = match self.note_id.clone() {
            Some(note_id) if self.dirty => Some((note_id, self.state.doc.clone())),
            _ => None,
        };
        self.dirty = false;
        if cx.try_global::<Models>().is_some() {
            Models::cloned(cx).saves.update(cx, |saves, cx| saves.store_all_now_node(last, cx));
        }
    }

    /// Cancels any pending debounce timer, immediately queues any unsaved edit into `Saves`,
    /// and returns a task that resolves once the write has landed in SQLite, or fails when it could not.
    pub fn flush(&mut self, cx: &mut Context<Self>) -> Task<Result<(), Failure>> {
        self.commit_save(cx);
        let Some(note_id) = self.note_id.clone() else {
            return Task::ready(Ok(()));
        };
        if cx.try_global::<Models>().is_none() {
            return Task::ready(Ok(()));
        }
        Models::cloned(cx).saves.update(cx, |saves, cx| saves.flushed(&note_id, cx))
    }

    // --- Caret blink (530ms timer, zero idle animation frames) ---

    fn sync_blink(&mut self, focused: bool, reduced_motion: bool, cx: &mut Context<Self>) {
        let should_blink = focused && !reduced_motion && self.state.selection.is_empty(&self.state.doc);
        if !focused {
            self.was_focused = false;
            self.blink_task = None;
            self.caret_visible = false;
            return;
        }
        if !self.was_focused {
            self.was_focused = true;
            self.caret_visible = true;
        }
        if !should_blink {
            self.blink_task = None;
            self.caret_visible = true;
            return;
        }
        if self.blink_task.is_none() {
            self.start_blink_timer(cx);
        }
    }

    fn reset_blink(&mut self, cx: &mut Context<Self>) {
        self.caret_visible = true;
        let reduced = theme(cx).reduced_motion;
        if self.was_focused && !reduced && self.state.selection.is_empty(&self.state.doc) {
            self.start_blink_timer(cx);
        } else {
            self.blink_task = None;
        }
    }

    fn start_blink_timer(&mut self, cx: &mut Context<Self>) {
        self.blink_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(CARET_BLINK_MS)).await;
                let keep_going = this
                    .update(cx, |editor, cx| {
                        if !editor.was_focused || theme(cx).reduced_motion || !editor.state.selection.is_empty(&editor.state.doc) {
                            editor.caret_visible = true;
                            editor.blink_task = None;
                            return false;
                        }
                        editor.caret_visible = !editor.caret_visible;
                        match cx.try_global::<CaretOverlay>().cloned() {
                            Some(overlay) => overlay.set_visible(editor.caret_visible, cx),
                            None => cx.notify(),
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    // --- Clipboard ---

    pub fn copy_selection(&self, cx: &mut Context<Self>) {
        let Some(copied) = clipboard::copy(&self.state) else { return };
        let item = ClipboardItem::new_string_with_json_metadata(copied.plain.clone(), copied.slice_json.clone());
        cx.write_to_clipboard(item);
        cx.set_global(EditorClipboard(Some(copied)));
    }

    pub fn cut_selection(&mut self, cx: &mut Context<Self>) {
        if self.state.selection.is_empty(&self.state.doc) {
            return;
        }
        self.copy_selection(cx);
        let cmd = commands::delete_selection(&self.state, self.now_ms());
        if let Some(tr) = cmd.tr {
            self.dispatch(tr, cx);
        }
    }

    pub fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        let plain = item.text().unwrap_or_default();
        let meta = item.metadata().map(|s| s.to_string());

        let mut slice_json: Option<serde_json::Value> = None;
        let mut html: Option<String> = None;

        if let Some(m) = meta {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&m) {
                if v.get("content").and_then(serde_json::Value::as_array).is_some() {
                    slice_json = Some(v);
                } else if let Some(h) = v.get("html").and_then(serde_json::Value::as_str) {
                    html = Some(h.to_string());
                }
            } else if m.trim_start().starts_with('<') {
                html = Some(m);
            }
        }

        if slice_json.is_none() && html.is_none() {
            if let Some(cached) = cx.try_global::<EditorClipboard>().and_then(|c| c.0.as_ref()) {
                if cached.plain == plain {
                    slice_json = Some(cached.slice_json.clone());
                }
            }
        }

        if slice_json.is_none() && self.paste_images(&item, &plain, html.as_deref(), cx) {
            return;
        }

        if let Some(tr) = clipboard::paste(&self.state, &plain, slice_json.as_ref(), html.as_deref(), self.now_ms()) {
            self.dispatch(tr, cx);
        }
    }

    /// Pastes the pictures a clipboard holds, when it holds any. A copied picture wins when the text beside it is empty
    /// or only points at it (its path or address), otherwise the text wins. Text that is an image file path or a
    /// `file:` URI list becomes those images. Html keeps only `file:` pictures as images and its alt text as text; a
    /// remote picture is never fetched. Returns whether the paste was handled.
    fn paste_images(&mut self, item: &ClipboardItem, plain: &str, html: Option<&str>, cx: &mut Context<Self>) -> bool {
        let copied = item.entries().iter().find_map(|e| match e {
            ClipboardEntry::Image(i) => Some(i.bytes.clone()),
            _ => None,
        });
        if let Some(bytes) = copied.filter(|_| image_paste::text_points_at_image(plain)) {
            self.insert_images(vec![ImageInput::Bytes { bytes, alt: "pasted image".into() }], cx);
            return true;
        }
        let Some(html) = html else {
            return match image_paste::image_files_in_text(plain) {
                Some(files) => {
                    self.insert_images(files.into_iter().map(ImageInput::File).collect(), cx);
                    true
                }
                None => false,
            };
        };
        let (kept, files) = image_paste::split_local_images(html);
        if files.is_empty() {
            return false;
        }
        if !clipboard::parse_html_to_slice(&kept).content.is_empty() {
            if let Some(tr) = clipboard::paste(&self.state, plain, None, Some(&kept), self.now_ms()) {
                self.dispatch(tr, cx);
            }
        }
        self.insert_images(files.into_iter().map(ImageInput::File).collect(), cx);
        true
    }

    /// Directly pastes HTML (with plain-text fallback) into the editor.
    pub fn paste_html(&mut self, html: &str, plain: &str, cx: &mut Context<Self>) {
        if let Some(tr) = clipboard::paste(&self.state, plain, None, Some(html), self.now_ms()) {
            self.dispatch(tr, cx);
        }
    }

    /// Pastes the clipboard's plain text only (stripping formatting/slices), triggering `Origin::Paste`.
    pub fn paste_plain_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        let plain = item.text().unwrap_or_default();
        if let Some(tr) = clipboard::paste(&self.state, &plain, None, None, self.now_ms()) {
            self.dispatch(tr, cx);
        }
    }

    // --- Keyboard actions ---

    fn run_cmd(&mut self, cmd: commands::Cmd, cx: &mut Context<Self>) {
        if let Some(tr) = cmd.tr {
            self.dispatch(tr, cx);
        }
    }

    /// Runs a key action. Returns `true` when the note passed on it.
    fn run_editor_action(&mut self, action: EditorAction, propagate_on_pass: bool, cx: &mut Context<Self>) -> bool {
        match keymap::run(&action, &self.state, self.now_ms()) {
            Outcome::Apply(tr) => self.dispatch(*tr, cx),
            Outcome::Handled => {}
            Outcome::Pass => {
                if propagate_on_pass {
                    cx.propagate();
                }
                return true;
            }
        }
        false
    }

    /// Computes the Duragon placeholder `(text, opacity)` for top-level block `index`, if empty
    /// and eligible.
    pub fn placeholder_for_top_block(&self, index: usize, mind_name: &str) -> Option<(String, f32)> {
        let doc = &self.state.doc;
        let block = doc.children().get(index)?;
        if block.content_size() > 0 {
            return None;
        }
        match block.ty() {
            NodeType::Title => Some(("Untitled".to_string(), 0.7)),
            NodeType::Paragraph => {
                if doc.child_count() == 2 && index == 1 {
                    return Some(("Just start writing.".to_string(), 1.0));
                }
                let origin: u32 = doc.content().offset_of(index);
                let anchor = self.state.selection.anchor().get();
                let has_anchor = anchor >= origin && anchor <= origin + block.size();
                if has_anchor {
                    Some((format!("Write, talk to {mind_name}, or type / for commands\u{2026}"), 1.0))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn move_vertical(&mut self, dir: i32, extend: bool, cx: &mut Context<Self>) {
        if !extend && matches!(self.state.selection, Selection::Node { .. }) {
            let sel = commands::move_char(&self.state, dir, false);
            self.set_selection(sel, false, cx);
            return;
        }
        let doc = &self.state.doc;
        let sel = self.state.selection;
        let head = if !extend && !sel.is_empty(doc) {
            if dir < 0 { sel.from(doc) } else { sel.to(doc) }
        } else {
            sel.head(doc)
        };
        let moved = self.geometry.borrow().move_vertical(head, dir, self.goal_x);
        if !extend {
            let reach = moved.map_or_else(|| commands::move_doc_edge(&self.state, dir > 0, false).head(doc), |(p, _)| p);
            if let Some(image) = commands::image_between(doc, head, reach) {
                self.set_selection(image, false, cx);
                return;
            }
        }
        if let Some((next_pos, gx)) = moved {
            self.goal_x = Some(gx);
            let next_sel = if extend { Selection::new(sel.anchor(), next_pos) } else { Selection::cursor(next_pos) };
            self.set_selection(next_sel, true, cx);
        } else {
            // Fallback when geometry is unavailable (e.g. target block is offscreen): move to doc edge.
            let next_sel = commands::move_doc_edge(&self.state, dir > 0, extend);
            self.set_selection(next_sel, false, cx);
        }
    }

    fn move_line_edge(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        let doc = &self.state.doc;
        let sel = self.state.selection;
        let head = sel.head(doc);
        let target = self
            .geometry
            .borrow()
            .visual_line_edge(head, end)
            .unwrap_or_else(|| commands::move_block_edge(&self.state, end, false).head(doc));
        let next = if extend { Selection::new(sel.anchor(), target) } else { Selection::cursor(target) };
        self.set_selection(next, false, cx);
    }

    /// Returns the open `Question` thread id whose anchor range contains `pos`, if any (E7 follow-up 2).
    fn question_anchor_at(&self, pos: Pos, threads: &Entity<crate::state::Threads>, cx: &App) -> Option<String> {
        let th = threads.read(cx);
        for t in &th.list {
            if t.status == duragon_core::model::ThreadStatus::Open
                && t.kind == duragon_core::model::ThreadKind::Question
            {
                if let Some(range) = self.riddle.anchors.range(&t.id) {
                    if pos >= range.start && pos < range.end {
                        return Some(t.id.clone());
                    }
                }
            }
        }
        None
    }

    // --- Mouse selection ---

    fn on_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.code_tools.close_picker();
        let Some(pos) = self.geometry.borrow().pos_at(e.position) else { return };
        self.link_press = self.note_link_at(e.position);
        self.marked_range = None;
        let (from, to) = (self.state.selection.from(&self.state.doc), self.state.selection.to(&self.state.doc));
        if e.click_count <= 1 && !e.modifiers.shift && from < pos && pos < to {
            self.drag_move = Some(DragMove { press: e.position, pos, active: false, over: None });
            return;
        }
        if e.click_count <= 1 && !e.modifiers.shift {
            if let Some(target) = self.math_click_target(pos) {
                self.set_selection(Selection::cursor(target), false, cx);
                return;
            }
            if !super::riddle::is_just_my_words(cx) {
                if let Some(threads) = self.riddle.threads.clone() {
                    if let Some(tid) = self.question_anchor_at(pos, &threads, cx) {
                        cx.stop_propagation();
                        let closing = super::riddle::is_marks_mode(cx) && threads.read(cx).open.as_deref() == Some(tid.as_str());
                        threads.update(cx, |th, cx| th.open_thread_in((!closing).then_some(tid), window, cx));
                    }
                }
            }
        }
        match e.click_count {
            0 | 1 => {
                let sel = if e.modifiers.shift {
                    Selection::new(self.state.selection.anchor(), pos)
                } else {
                    Selection::cursor(pos)
                };
                self.dragging = Some(DragMode::Char);
                self.set_selection(sel, false, cx);
            }
            2 => {
                let (ws, we) = commands::word_range_at(&self.state.doc, pos);
                self.dragging = Some(DragMode::Word(ws, we));
                self.set_selection(Selection::new(ws, we), false, cx);
            }
            _ => {
                let (bs, be) = commands::block_range_at(&self.state.doc, pos);
                self.dragging = Some(DragMode::Block(bs, be));
                self.set_selection(Selection::new(bs, be), false, cx);
            }
        }
    }

    fn on_mouse_move(&mut self, e: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut dm) = self.drag_move {
            if e.pressed_button != Some(MouseButton::Left) {
                self.drag_move = None;
                cx.notify();
                return;
            }
            let moved = e.position - dm.press;
            dm.active |= moved.x.abs() > px(4.) || moved.y.abs() > px(4.);
            if dm.active {
                dm.over = self.geometry.borrow().pos_at(e.position);
                self.link_press = None;
            }
            self.drag_move = Some(dm);
            cx.notify();
            return;
        }
        let Some(mode) = self.dragging else {
            if !super::riddle::is_just_my_words(cx) {
                if let Some(threads) = self.riddle.threads.clone() {
                    let check_hover = {
                        let th = threads.read(cx);
                        th.hover.is_some() || th.has_open_question_thread()
                    };
                    if check_hover {
                        let hit = self
                            .geometry
                            .borrow()
                            .pos_at(e.position)
                            .and_then(|pos| self.question_anchor_at(pos, &threads, cx));
                        threads.update(cx, |th, cx| {
                            if th.hover != hit {
                                th.set_hover(hit, cx);
                            }
                        });
                    }
                }
            }
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            self.dragging = None;
            return;
        }
        let Some(pos) = self.geometry.borrow().pos_at(e.position) else { return };
        let sel = match mode {
            DragMode::Char => Selection::new(self.state.selection.anchor(), pos),
            DragMode::Word(ws, we) => {
                let (ps, pe) = commands::word_range_at(&self.state.doc, pos);
                if pos < ws {
                    Selection::new(we, ps)
                } else {
                    Selection::new(ws, pe.max(we))
                }
            }
            DragMode::Block(bs, be) => {
                let (ps, pe) = commands::block_range_at(&self.state.doc, pos);
                if pos < bs {
                    Selection::new(be, ps)
                } else {
                    Selection::new(bs, pe.max(be))
                }
            }
        };
        self.set_selection(sel, false, cx);
    }

    // --- E5 editor surfaces ---

    fn block_index_at(&self, pos: Pos) -> usize {
        let (idx, _) = self.state.doc.content().find_index(pos.get());
        idx.min(self.state.doc.child_count().saturating_sub(1))
    }

    pub fn find_state(&self) -> &FindState {
        &self.find
    }

    pub fn open_find(&mut self, cx: &mut Context<Self>) {
        self.find.open(&self.state);
        self.scroll_current_match_into_view(cx);
    }

    /// Vim `/`: opens find with an empty query, whether or not the bar was already showing one.
    pub fn open_find_blank(&mut self, cx: &mut Context<Self>) {
        self.find.open_with_query("", &self.state);
        cx.notify();
    }

    pub fn set_find_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.find.set_query(query, &self.state);
        self.scroll_current_match_into_view(cx);
    }

    pub fn step_find(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.find.step(forward, &self.state);
        self.scroll_current_match_into_view(cx);
    }

    /// Vim `n` / `N`: steps and moves the caret onto the match (`nextMatch({ moveCursor: true })`).
    pub fn step_find_to_cursor(&mut self, forward: bool, cx: &mut Context<Self>) {
        match self.find.step(forward, &self.state) {
            Some(m) => {
                let mut tr = self.state.tr(duragon_editor::Origin::Command, self.now_ms());
                tr.set_selection(Selection::cursor(m.start));
                self.dispatch(tr, cx);
            }
            None => cx.notify(),
        }
    }

    fn scroll_current_match_into_view(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = self.find.current() {
            self.pending_scroll_caret.set(true);
            self.scroll_find.set(Some(m.start));
        }
        cx.notify();
    }

    pub fn confirm_find(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = self.find.current() {
            let mut tr = self.state.tr(duragon_editor::Origin::Command, self.now_ms());
            tr.set_selection(Selection::cursor(m.start));
            self.dispatch(tr, cx);
        }
        self.find.open = false;
        cx.notify();
    }

    pub fn close_find(&mut self, cx: &mut Context<Self>) {
        self.find.close();
        cx.notify();
    }

    pub fn inline_menu(&self) -> &super::menus::InlineMenuState {
        &self.inline_menu
    }

    pub fn sync_inline_menu(&mut self, cx: &App) {
        let allow_menus = !self.vim_blocks_text_input(cx);
        self.inline_menu.sync(&self.state, allow_menus, self.note_id.as_deref(), || {
            super::menus::library_candidates(cx)
        });
    }

    pub fn set_inline_menu_index(&mut self, idx: usize, cx: &mut Context<Self>) {
        if self.inline_menu.index != idx {
            self.inline_menu.index = idx;
            cx.notify();
        }
    }

    pub fn dismiss_inline_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.inline_menu.dismiss() {
            cx.notify();
            return true;
        }
        false
    }

    pub fn choose_inline_menu_item(&mut self, choice: super::menus::MenuChoice, cx: &mut Context<Self>) {
        let Some(m) = self.inline_menu.active.take() else { return };
        self.inline_menu.index = 0;
        let now = self.now_ms();
        if matches!(choice, super::menus::MenuChoice::Slash(duragon_editor::menus::SlashItemId::Image)) {
            // The model cannot make an image on its own: drop the `/query` now, then ask for a file.
            let mut tr = self.state.tr(duragon_editor::Origin::Command, now);
            if tr.delete(m.range.start, m.range.end).is_ok() {
                tr.set_selection(Selection::cursor(m.range.start));
                self.dispatch(tr, cx);
            }
            self.pick_image(cx);
            return;
        }
        let tx = match choice {
            super::menus::MenuChoice::Slash(id) => apply_slash_item(&self.state, m.range, id, now),
            super::menus::MenuChoice::NoteLink { id, title } => apply_note_link(&self.state, m.range, &id, &title, now),
        };
        if let Some(tx) = tx {
            self.dispatch(tx, cx);
        } else {
            cx.notify();
        }
    }

    /// Asks for an image file, then inserts it at the caret.
    fn pick_image(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Insert image".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = receiver.await {
                if let Some(path) = paths.pop() {
                    this.update(cx, |this, cx| this.insert_image_file(path, cx)).ok();
                }
            }
        })
        .detach();
    }

    /// Stores the file as an attachment off the main thread, then inserts an image block (alt text: the file's name
    /// without its extension) at the caret. A file that is not a supported image shows a toast and changes nothing.
    pub fn insert_image_file(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        self.insert_images(vec![ImageInput::File(path)], cx);
    }

    /// Stores every source off the main thread, in one task so they land in order, then places each after the one
    /// before it. A source that fails shows its own toast and the rest still go in.
    pub fn insert_images(&mut self, sources: Vec<ImageInput>, cx: &mut Context<Self>) {
        let Some(root) = cx.try_global::<crate::services::Services>().map(|s| s.dirs.root().to_path_buf()) else { return };
        let stored = cx.background_spawn(async move {
            sources
                .into_iter()
                .map(|source| {
                    let (bytes, alt) = match source {
                        ImageInput::File(path) => {
                            let alt = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                            (duragon_core::attachments::read_file(&path), alt)
                        }
                        ImageInput::Bytes { bytes, alt } => (Ok(bytes), alt),
                    };
                    (bytes.and_then(|b| duragon_core::attachments::store(&root, &b)), alt)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let outcomes = stored.await;
            this.update(cx, |this, cx| {
                let mut placed = false;
                for (outcome, alt) in outcomes {
                    match outcome {
                        Ok(r) => placed = this.place_image_run(&r, &alt, placed, cx),
                        Err(e) => {
                            let msg = e.to_string();
                            Models::get(cx).toasts.clone().update(cx, |t, cx| t.show(msg, None, cx));
                        }
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Files dropped on the note go in at the drop point, in order. Anything that is not a picture is skipped with one
    /// toast. A drop outside the text leaves the caret where it was.
    fn drop_files(&mut self, paths: &[std::path::PathBuf], at: Point<Pixels>, cx: &mut Context<Self>) {
        let (images, others): (Vec<_>, Vec<_>) = paths.iter().cloned().partition(|p| image_paste::is_image_path(p) && p.is_file());
        if !others.is_empty() {
            Models::get(cx).toasts.clone().update(cx, |t, cx| t.show("Only images can be dropped into a note", None, cx));
        }
        if images.is_empty() {
            return;
        }
        let at_pos = self.geometry.borrow().pos_at(at);
        if let Some(pos) = at_pos {
            self.set_selection(Selection::cursor(pos), false, cx);
        }
        self.insert_images(images.into_iter().map(ImageInput::File).collect(), cx);
    }

    /// Inserts an already stored image after the caret's block. When it cannot go in (the note was switched away
    /// while the file was being stored, or the caret is in the title) a toast says so.
    pub fn place_image(&mut self, r: &duragon_core::attachments::ImageRef, alt: &str, cx: &mut Context<Self>) {
        self.place_image_run(r, alt, false, cx);
    }

    /// `place_image`, or with `after_previous` the image goes right after the one the last call placed. Returns whether it went in.
    fn place_image_run(&mut self, r: &duragon_core::attachments::ImageRef, alt: &str, after_previous: bool, cx: &mut Context<Self>) -> bool {
        let note_closed = self.note_id.is_none() && cx.try_global::<Models>().is_some();
        let tr = if note_closed {
            None
        } else {
            let ty = NodeType::Image { id: r.id.as_str().into(), ext: r.ext.into(), alt: alt.into(), w: r.w, h: r.h };
            let cmd = if after_previous { commands::insert_image_before_block } else { commands::insert_image };
            cmd(&self.state, ty, self.now_ms()).tr
        };
        match tr {
            Some(tr) => {
                self.dispatch(tr, cx);
                true
            }
            None => {
                let msg = if note_closed { "That note was closed, so the image was not added" } else { "Move the caret into the note's body to add an image" };
                Models::get(cx).toasts.clone().update(cx, |t, cx| t.show(msg.to_string(), None, cx));
                false
            }
        }
    }

    fn handle_inline_menu_nav(&mut self, delta: i32, cx: &mut Context<Self>) -> bool {
        let Some(m) = self.inline_menu.active.clone() else { return false };
        let notes = if m.kind == MenuKind::NoteLink {
            super::menus::library_candidates(cx)
        } else {
            Vec::new()
        };
        let count = super::menus::display_items(&m, self.note_id.as_deref(), &notes).len();
        if count == 0 {
            return false;
        }
        self.inline_menu.move_selection(delta, count);
        cx.notify();
        true
    }

    fn handle_inline_menu_accept(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(m) = self.inline_menu.active.clone() else { return false };
        let notes = if m.kind == MenuKind::NoteLink {
            super::menus::library_candidates(cx)
        } else {
            Vec::new()
        };
        let items = super::menus::display_items(&m, self.note_id.as_deref(), &notes);
        let Some(item) = items.get(self.inline_menu.index).or_else(|| items.first()) else {
            return false;
        };
        self.choose_inline_menu_item(item.choice.clone(), cx);
        true
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging.is_some()
    }

    pub fn set_selection_pin(&mut self, pin: Option<Range<Pos>>, cx: &mut Context<Self>) {
        if self.selection_pin != pin {
            self.selection_pin = pin;
            cx.notify();
        }
    }

    pub fn apply_cmd(&mut self, cmd: commands::Cmd, cx: &mut Context<Self>) {
        self.run_cmd(cmd, cx);
    }

    pub fn toggle_code_lang_picker(&mut self, leaf_key: u64, cx: &mut Context<Self>) {
        if self.code_tools.open_picker == Some(leaf_key) {
            self.code_tools.open_picker = None;
        } else {
            self.code_tools.open_picker = Some(leaf_key);
        }
        cx.notify();
    }

    pub fn close_code_picker(&mut self, cx: &mut Context<Self>) -> bool {
        if self.code_tools.close_picker() {
            cx.notify();
            return true;
        }
        false
    }

    pub fn set_code_hover(&mut self, leaf_key: u64, hovered: bool, cx: &mut Context<Self>) {
        let next = if hovered {
            Some(leaf_key)
        } else if self.code_tools.hovered_block == Some(leaf_key) {
            None
        } else {
            return;
        };
        if self.code_tools.hovered_block != next {
            self.code_tools.hovered_block = next;
            cx.notify();
        }
    }

    pub fn set_code_block_language(&mut self, block_pos: Pos, language: Option<Arc<str>>, cx: &mut Context<Self>) {
        self.code_tools.open_picker = None;
        let cmd = commands::set_code_block_language(&self.state, block_pos, language, self.now_ms());
        self.run_cmd(cmd, cx);
    }

    pub fn copy_code_block(&mut self, leaf_key: u64, raw_code: Arc<str>, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(raw_code.to_string()));
        self.code_tools.copied.insert(leaf_key);
        super::code_tools::schedule_copied_clear(leaf_key, cx);
        cx.notify();
    }

    pub fn clear_code_copied(&mut self, leaf_key: u64, cx: &mut Context<Self>) {
        if self.code_tools.copied.remove(&leaf_key) {
            cx.notify();
        }
    }

    pub fn is_code_copied(&self, leaf_key: u64) -> bool {
        self.code_tools.copied.contains(&leaf_key)
    }

    fn math_click_target(&self, pos: Pos) -> Option<Pos> {
        for &(from, to, open_len) in &self.math_atoms_frame {
            if pos >= from && pos <= to {
                return Some(Pos::new((from.get() + open_len).min(to.get())));
            }
        }
        None
    }

    /// The target of the note link drawn under `at`, if any.
    fn note_link_at(&self, at: Point<Pixels>) -> Option<String> {
        let geometry = self.geometry.borrow();
        let pos = geometry.pos_at(at)?;
        let candidates = if pos.get() > 0 {
            [Some(pos), Some(Pos::new(pos.get() - 1))]
        } else {
            [Some(pos), None]
        };
        for cand in candidates.into_iter().flatten() {
            if let Some(node) = self.state.doc.node_at(cand) {
                if let NodeType::NoteLink { id, .. } = node.ty() {
                    let range = cand..Pos::new(cand.get() + node.size());
                    if geometry.line_rects(range).iter().any(|r| r.contains(&at)) {
                        return Some(id.to_string());
                    }
                }
            }
        }
        None
    }

    fn on_mouse_up(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.dragging = None;
        if let Some(dm) = self.drag_move.take() {
            if !dm.active {
                self.set_selection(Selection::cursor(dm.pos), false, cx);
            } else if let Some(target) = dm.over {
                let copy = if cfg!(target_os = "macos") { e.modifiers.alt } else { e.modifiers.control };
                if let Some(tr) = clipboard::drop_selection(&self.state, target, copy, self.now_ms()) {
                    self.dispatch(tr, cx);
                }
            }
            cx.notify();
        }
        let Some(id) = self.link_press.take() else { return };
        if self.note_id.is_none() || self.note_link_at(e.position).as_deref() != Some(id.as_str()) {
            return;
        }
        // Opening flushes this editor, so it runs once this listener has let go of it.
        cx.defer(move |cx| {
            if let Some(models) = cx.try_global::<Models>().cloned() {
                models.session.update(cx, |s, cx| s.follow_link(id, cx));
            }
        });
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

/// Calls `f` with the document range and target id of each `NoteLink` inline atom inside `node`.
fn for_each_note_link(node: &Node, base: Pos, f: &mut impl FnMut(Range<Pos>, &str)) {
    let mut pos = base.get() + 1;
    for child in node.children() {
        let sz = child.size();
        if let duragon_editor::NodeType::NoteLink { id, .. } = child.ty() {
            f(Pos::new(pos)..Pos::new(pos + sz), id);
        } else if !child.children().is_empty() {
            for_each_note_link(child, Pos::new(pos), f);
        }
        pos += sz;
    }
}

/// The layout kind of a top-level node, without projecting its text.
fn container_of(b: &Node) -> Container {
    use duragon_editor::NodeType;
    match b.ty() {
        NodeType::Title => Container::Text { leaf: 0, role: TextRole::Title },
        NodeType::Heading(l) => Container::Text { leaf: 0, role: TextRole::Heading(l.get()) },
        NodeType::Paragraph => Container::Text { leaf: 0, role: TextRole::Paragraph },
        NodeType::CodeBlock { language } => Container::Code { leaf: 0, language: language.clone(), rel_pos: 0 },
        NodeType::HorizontalRule => Container::Rule,
        NodeType::Image { id, ext, alt, w, h } => Container::Image { id: id.clone(), ext: ext.clone(), alt: alt.clone(), w: *w, h: *h, rel_pos: 0 },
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
            StyleRefinement::default()
                .font_family(t.font.mono)
                .text_size(px(size * 0.95))
                .letter_spacing(relative(-0.025))
                .bg(Hsla::from(t.c.code))
                .rounded(px(4.))
                .px(px(4.))
                .py(px(1.)),
        );
    RenderContext::new(style)
        .with_body_font_size(px(size))
        .with_markdown_extensions(super::math::math_markdown_extensions())
}

/// Resolves the active mind's display name for the editor placeholder (`riddlerName()`).
fn active_mind_name(cx: &App) -> String {
    let Some(models) = cx.try_global::<Models>() else {
        return "Duragon".to_string();
    };
    let Some(scope) = models.session.read(cx).scope() else {
        return "Duragon".to_string();
    };
    let riddler_id = &scope.note.read(cx).note.riddler_id;
    models
        .library
        .read(cx)
        .minds
        .iter()
        .find(|r| r.id == *riddler_id)
        .map(|r| r.name.clone())
        .unwrap_or_else(|| "Duragon".to_string())
}

/// Draws containers, which is our layout: gaps, markers, the quote rule, math blocks and the code box.
struct Draw<'a, 'b> {
    leaves: &'a [Leaf],
    origin: Pos,
    /// Where a node selection (a selected image) sits.
    node_sel: Option<Pos>,
    rc: &'a RenderContext,
    code_scrolls: &'a mut HashMap<u64, ScrollHandle>,
    code_tools: &'a super::code_tools::CodeToolsState,
    placeholder: Option<(String, f32)>,
    placeholder_overlay: Option<&'a PlaceholderOverlay>,
    t: &'a Theme,
    window: &'a mut Window,
    cx: &'a mut Context<'b, NoteEditor>,
}

impl Draw<'_, '_> {
    fn leaf(&mut self, i: usize) -> AnyElement {
        let leaf = &self.leaves[i];
        leaf.node.render_with_id(("leaf", leaf.key), FlowPosition::at(&[&leaf.node], 0, true), self.rc, self.window, self.cx)
    }

    fn placeholder_overlay(&mut self, leaf_key: u64, text: String, opacity: f32) -> AnyElement {
        if let Some(overlay) = self.placeholder_overlay {
            overlay.slot.0.borrow_mut().entries.push(PlaceholderEntry {
                leaf_key,
                text: SharedString::from(text),
                opacity,
                faint: self.t.c.faint,
                paint: None,
            });
            let slot = overlay.slot.clone();
            return canvas(
                move |bounds, window, _| {
                    let paint = PlaceholderPaint {
                        bounds,
                        mask: window.content_mask(),
                        text_style: window.text_style(),
                        line_height: window.line_height(),
                        rem_size: window.rem_size(),
                        element_opacity: window.element_opacity(),
                    };
                    let mut state = slot.0.borrow_mut();
                    if let Some(entry) = state.entries.iter_mut().find(|e| e.leaf_key == leaf_key) {
                        entry.paint = Some(paint);
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .into_any_element();
        }
        let fade = crate::views::thread_motion::placeholder_in(SharedString::from(format!("placeholder-{leaf_key}")), self.window, self.cx);
        let color = Hsla::from(self.t.c.faint).opacity(opacity * fade);
        div()
            .absolute()
            .top_0()
            .left_0()
            .whitespace_nowrap()
            .text_color(color)
            .child(text)
            .into_any_element()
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
                let leaf_key = self.leaves[*leaf].key;
                let el = self.leaf(*leaf);
                let ph = self.placeholder.take().map(|(text, opacity)| self.placeholder_overlay(leaf_key, text, opacity));
                match role {
                    TextRole::Paragraph => {
                        let mut d = div()
                            .relative()
                            .w_full()
                            .font_family(t.font.serif)
                            .font_weight(FontWeight(450.0))
                            .line_height(relative(LINE_HEIGHT))
                            .text_size(px(size))
                            .letter_spacing(px(0.))
                            .child(el);
                        if let Some(p) = ph {
                            d = d.child(p);
                        }
                        d.into_any_element()
                    }
                    TextRole::Title => {
                        let mut d = div()
                            .relative()
                            .w_full()
                            .font_family(t.font.small_caps)
                            .font_weight(FontWeight(500.0))
                            .text_size(px(TITLE_SIZE))
                            .line_height(relative(1.2))
                            .letter_spacing(relative(0.05))
                            .child(el);
                        if let Some(p) = ph {
                            d = d.child(p);
                        }
                        d.into_any_element()
                    }
                    TextRole::Heading(level) => {
                        let (em, weight, tracking) = heading_metrics(*level);
                        match *level {
                            1 => div()
                                .w_full()
                                .font_family(t.font.small_caps)
                                .font_weight(FontWeight(weight))
                                .text_size(px(em * size))
                                .line_height(relative(LINE_HEIGHT))
                                .letter_spacing(relative(tracking))
                                .pt(px(size * LINE_HEIGHT))
                                .pb(px(size * LINE_HEIGHT - f32::from(t.size.border_thickness)))
                                .border_b(t.size.border_thickness)
                                .border_color(t.c.ink)
                                .child(el)
                                .into_any_element(),
                            2 => div()
                                .w_full()
                                .font_family(t.font.small_caps)
                                .font_weight(FontWeight(weight))
                                .text_size(px(em * size))
                                .line_height(relative(LINE_HEIGHT))
                                .letter_spacing(relative(tracking))
                                .child(el)
                                .into_any_element(),
                            3 => div()
                                .w_full()
                                .font_family(t.font.serif)
                                .italic()
                                .font_weight(FontWeight(weight))
                                .text_size(px(em * size))
                                .line_height(relative(LINE_HEIGHT))
                                .child(el)
                                .into_any_element(),
                            _ => div()
                                .w_full()
                                .font_family(t.font.serif)
                                .font_weight(FontWeight(weight))
                                .text_size(px(em * size))
                                .line_height(relative(LINE_HEIGHT))
                                .letter_spacing(relative(tracking))
                                .child(el)
                                .into_any_element(),
                        }
                    }
                }
            }
            Container::MathBlock { leaf, from, open_len, rendered } => {
                let key = self.leaves[*leaf].key;
                let click_pos = Pos::new(self.origin.get() + from.get() + *open_len);
                div()
                    .id(("math-block", key))
                    .w_full()
                    .pt(px(size * 0.2))
                    .flex()
                    .justify_center()
                    .cursor(crate::cursors::text())
                    .on_mouse_down(MouseButton::Left, self.cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.focus, cx);
                        this.set_selection(Selection::cursor(click_pos), false, cx);
                    }))
                    .child(
                        img(ImageSource::Render(rendered.image.clone()))
                            .w(px(rendered.width))
                            .h(px(rendered.height)),
                    )
                    .into_any_element()
            }
            Container::Code { leaf, language, rel_pos } => {
                let key = self.leaves[*leaf].key;
                let raw_code = self.leaves[*leaf].text.clone();
                let block_pos = Pos::new(self.origin.get() + *rel_pos);
                let handle = self.code_scrolls.entry(key).or_default().clone();
                let tools_el = super::code_tools::render_code_tools(
                    key,
                    block_pos,
                    language.clone(),
                    raw_code,
                    self.code_tools,
                    t,
                    self.window,
                    self.cx,
                );
                let scroll_handle = handle.clone();
                let thumb = Hsla::from(t.c.faint);
                let hover_thumb = Hsla::from(t.c.graphite);
                let active_thumb = Hsla::from(t.c.ink);
                div()
                    .id(("code-box", key))
                    .relative()
                    .w_full()
                    .rounded(px(4.))
                    .bg(t.c.code)
                    .border(t.size.border_thickness)
                    .border_color(t.c.rule)
                    .on_hover(self.cx.listener(move |this, &hovered, _, cx| {
                        this.set_code_hover(key, hovered, cx);
                    }))
                    .child(
                        div()
                            .id(("code-scroll", key))
                            .w_full()
                            .flex()
                            .overflow_x_scroll()
                            .restrict_scroll_to_axis()
                            .track_scroll(&handle)
                            .on_scroll(self.cx.listener(move |_this, e: &ScrollEvent, window, cx| {
                                if !e.modifiers.shift {
                                    return;
                                }
                                let max_x = f32::from(scroll_handle.max_offset().x);
                                if max_x <= 0.5 {
                                    return;
                                }
                                // Linux and macOS already turn Shift+wheel into an x delta, which the
                                // overflow scroll above has applied; only map a bare y delta here.
                                let d = e.delta.pixel_delta(window.line_height());
                                if f32::from(d.x).abs() > 0.01 {
                                    return;
                                }
                                let dx = f32::from(d.y);
                                if dx.abs() <= 0.01 {
                                    return;
                                }
                                let cur = scroll_handle.offset();
                                let next_x = (f32::from(cur.x) + dx).clamp(-max_x, 0.0);
                                scroll_handle.set_offset(point(px(next_x), cur.y));
                                cx.stop_propagation();
                                cx.notify();
                            }))
                            .font_family(t.font.mono)
                            .text_size(px(size * 0.95))
                            .line_height(relative(LINE_HEIGHT))
                            .letter_spacing(relative(-0.025))
                            .text_color(t.c.ink)
                            .whitespace_nowrap()
                            .child(div().flex_none().min_w_full().px(px(12.)).py(px(14.)).child(self.leaf(*leaf))),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .h(px(12.))
                            .child(
                                Scrollbar::horizontal(&handle)
                                    .id(("code-scrollbar", key))
                                    .mode(ScrollbarMode::Always)
                                    .styles(|s| {
                                        s.thumb(|th| th.bg(thumb).width(px(5.)).inset(px(3.)).radius(px(2.5)))
                                            .thumb_hover(|th| th.bg(hover_thumb).width(px(6.)).inset(px(3.)).radius(px(3.)))
                                            .thumb_active(|th| th.bg(active_thumb).width(px(6.)).inset(px(3.)).radius(px(3.)))
                                    }),
                            ),
                    )
                    .child(tools_el)
                    .into_any_element()
            }
            Container::Image { id, alt, w, h, rel_pos, ext } => {
                let pos = Pos::new(self.origin.get() + *rel_pos);
                let selected = self.node_sel == Some(pos);
                let (dw, dh) = super::images::display_size(*w, *h, f32::MAX);
                let pic = match super::images::lookup(id) {
                    Some(p) => p,
                    None => {
                        if super::images::begin(id) {
                            let path = self
                                .cx
                                .try_global::<crate::services::Services>()
                                .and_then(|s| duragon_core::attachments::path(s.dirs.root(), id, ext));
                            match path {
                                Some(path) => {
                                    let id = id.clone();
                                    self.cx
                                        .spawn(async move |this, cx| {
                                            let loaded = cx.background_executor().spawn(async move { super::images::load(&path) }).await;
                                            super::images::finish(&id, loaded);
                                            this.update(cx, |_, cx| cx.notify()).ok();
                                        })
                                        .detach();
                                }
                                None => super::images::finish(id, None),
                            }
                        }
                        super::images::Pic::Loading
                    }
                };
                let body = match pic {
                    super::images::Pic::Ready(im) => img(ImageSource::Render(im)).size_full().into_any_element(),
                    super::images::Pic::Loading => div().size_full().bg(t.c.code).into_any_element(),
                    super::images::Pic::Missing => div()
                        .size_full()
                        .bg(t.c.code)
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(2.))
                        .font_family(t.font.serif)
                        .text_size(px(size * 0.85))
                        .text_color(t.c.faint)
                        .child("Image missing")
                        .child(div().text_size(px(size * 0.7)).child(alt.to_string()))
                        .into_any_element(),
                };
                let mut frame = div().relative().w(px(dw)).max_w_full().aspect_ratio(dw / dh).rounded(px(4.)).overflow_hidden().child(body);
                if selected {
                    frame = frame.child(
                        div().absolute().top_0().left_0().right_0().bottom_0().rounded(px(4.)).border(px(2.)).border_color(t.c.riddle_line),
                    );
                }
                div()
                    .id(("image-block", u64::from(pos.get())))
                    .w_full()
                    .flex()
                    .on_mouse_down(MouseButton::Left, self.cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.focus, cx);
                        this.set_selection(Selection::Node { pos }, false, cx);
                    }))
                    .child(frame)
                    .into_any_element()
            }
            Container::Rule => div()
                .relative()
                .w_full()
                .h(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .child(div().absolute().left_0().right_0().h(t.size.border_thickness).bg(t.c.ink))
                .child(
                    div()
                        .relative()
                        .px(px(8.))
                        .bg(t.c.paper)
                        .font_family(t.font.serif)
                        .text_size(px(24.))
                        .line_height(px(24.))
                        .text_color(t.c.ink)
                        .child("\u{2767}"),
                )
                .into_any_element(),
            Container::Quote(children) => {
                let inner = self.stack(children, Ctx::Quote);
                div().w_full().px(px(24.)).flex().flex_col().children(inner).into_any_element()
            }
            Container::List { start, items } => {
                let mut rows = Vec::with_capacity(items.len());
                for (n, item) in items.iter().enumerate() {
                    let marker = match start {
                        None => div()
                            .absolute()
                            .left(px(-size * 1.5))
                            .w(px(size * 1.5 - 6.))
                            .flex()
                            .justify_end()
                            .font_family(t.font.serif)
                            .text_size(px(size))
                            .line_height(relative(LINE_HEIGHT))
                            .text_color(t.c.ink)
                            .child("\u{2022}")
                            .into_any_element(),
                        Some(s) => div()
                            .absolute()
                            .left(px(-size * 1.5))
                            .w(px(size * 1.5 - 5.))
                            .flex()
                            .justify_end()
                            .font_family(t.font.serif)
                            .text_size(px(size * 0.875))
                            .font_weight(FontWeight(500.0))
                            .line_height(relative(LINE_HEIGHT))
                            .text_color(t.c.ink)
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
        #[cfg(any(test, feature = "test-support"))]
        let started = Instant::now();
        let t = theme(cx);
        let focused = self.focus.is_focused(window);
        self.sync_blink(focused && window.is_window_active(), t.reduced_motion, cx);

        let style = Style { theme: t.clone() };
        let size = style.size();
        let vp = self.viewport.get().unwrap_or_else(|| window.viewport_size());
        let width = f32::from(vp.width);
        let view_h = if self.embedded { f32::from(window.viewport_size().height) } else { f32::from(vp.height) };
        self.last_view_h = view_h;

        // Heights the last prepaint measured replace estimates. Anchor scroll to the first visible
        // block so measuring a block above the viewport never shifts what is on screen (V7).
        let batch: Vec<(BlockKey, f32)> = self.measured.borrow_mut().drain(..).collect();
        if !batch.is_empty() {
            let anchor = if self.scroll_y > 0.0 {
                let layout = self.ensure_layout(width, size);
                let spans = &layout.spans;
                let idx = spans.partition_point(|s| s.top < self.scroll_y);
                if idx < spans.len() {
                    Some((idx, spans[idx].top))
                } else {
                    let idx2 = spans.partition_point(|s| s.top + s.height <= self.scroll_y);
                    (idx2 < spans.len()).then(|| (idx2, spans[idx2].top))
                }
            } else {
                None
            };
            let mut moved = false;
            let mut changed = false;
            for (k, h) in batch {
                let prev = self.heights.insert(k, h);
                if prev != Some(h) {
                    changed = true;
                }
                if prev.is_none_or(|old| (old - h).abs() > 0.5) {
                    moved = true;
                }
            }
            if changed {
                self.heights_gen += 1;
            }
            if let Some((i, old_top)) = anchor {
                let new_top = self.ensure_layout(width, size).spans[i].top;
                let delta = new_top - old_top;
                if delta.abs() > 0.01 {
                    self.scroll_y = (self.scroll_y + delta).max(0.0);
                    if self.embedded {
                        self.page_scroll_delta.set(self.page_scroll_delta.get() + delta);
                    }
                }
            }
            if moved {
                cx.notify();
            }
        }

        let (n, total, scroll_y, first, end, first_top, vis_gaps, find_target_unrendered) = {
            let layout = self.ensure_layout(width, size);
            let spans = &layout.spans;
            let n = spans.len();
            let total = layout.total;
            let scroll_y = if self.embedded {
                self.scroll_y.max(0.0)
            } else {
                let max_scroll = (total + self.pad_bottom_vh * view_h - view_h).max(0.0);
                self.scroll_y.clamp(0.0, max_scroll)
            };
            let (lo, hi) = (scroll_y - OVERSCAN, scroll_y + view_h + OVERSCAN);
            let (first, end) = if self.render_all {
                (0, n)
            } else {
                let first = spans.partition_point(|s| s.top + s.height < lo);
                let end = first + spans[first..].partition_point(|s| s.top <= hi);
                (first, end)
            };
            let mut find_target_unrendered = false;
            if let Some(target) = self.scroll_find.get() {
                let block = self.block_index_at(target);
                if !(first..end).contains(&block) && block < n {
                    find_target_unrendered = true;
                    // Not laid out yet: aim at the block from remembered heights, and the scroll lands near enough for it to render.
                    let BlockSpan { top: btop, height: bh } = spans[block];
                    let top = btop - scroll_y;
                    self.caret_bounds.set(Some(Bounds::new(point(px(0.), px(top)), gpui_kit::size(px(1.), px(bh.min(24.))))));
                }
            }
            let first_top = spans.get(first).map_or(0.0, |s| s.top);
            let mut vis_gaps = Vec::with_capacity(end.saturating_sub(first));
            for k in 0..end.saturating_sub(first) {
                let i = first + k;
                let top_gap = if k == 0 {
                    0.0
                } else {
                    let prev = spans[i - 1];
                    spans[i].top - (prev.top + prev.height)
                };
                vis_gaps.push(top_gap);
            }
            (n, total, scroll_y, first, end, first_top, vis_gaps, find_target_unrendered)
        };
        self.scroll_y = scroll_y;

        let blocks: Vec<Node> = self.state.doc.children()[first..end].to_vec();
        let mut origins = Vec::with_capacity(blocks.len());
        let mut pos: u32 = self.state.doc.content().offset_of(first);
        for b in &blocks {
            origins.push(Pos::new(pos));
            pos += b.size();
        }
        let sel = self.state.selection;
        let sel_endpoints = Some((sel.anchor(), sel.head(&self.state.doc)));
        let projected: Vec<Rc<Projected>> = blocks
            .iter()
            .zip(&origins)
            .map(|(b, &origin)| self.projection.get_with_selection(b, origin, sel_endpoints, &style))
            .collect();

        let mind_name = active_mind_name(cx);

        // Compute pure decorations & sync live widget views (never stored in Doc).
        let decos = super::riddle::compute_decorations(&self.state, &self.find, &self.riddle, self.selection_pin.clone(), cx);
        if let Some(ref threads) = self.riddle.threads {
            self.widgets.sync(&decos.widgets, threads, cx);
        } else {
            self.widgets.clear();
        }
        #[cfg(any(test, feature = "test-support", feature = "driver"))]
        {
            self.riddle.last_widgets = decos.widgets.iter().map(|w| w.key.snap_name()).collect();
        }

        let mut after_block_widgets: HashMap<usize, Vec<AnyView>> = HashMap::new();
        let mut inline_widgets: Vec<(Pos, AnyView)> = Vec::new();
        for w in &decos.widgets {
            match w.slot {
                duragon_editor::decorations::Slot::AfterTopLevel(top_idx) => {
                    if let Some(view) = self.widgets.view(&w.key) {
                        after_block_widgets.entry(top_idx).or_default().push(view);
                    }
                }
                duragon_editor::decorations::Slot::Inline => {
                    if let Some(view) = self.widgets.view(&w.key) {
                        inline_widgets.push((w.at, view));
                    }
                }
            }
        }
        let projected: Vec<Rc<Projected>> = if inline_widgets.is_empty() {
            projected
        } else {
            projected
                .into_iter()
                .enumerate()
                .map(|(k, p)| {
                    let origin = origins[k];
                    let block_end = Pos::new(origin.get() + blocks[k].size());
                    let has_hit = inline_widgets.iter().any(|(pos, _)| *pos >= origin && *pos <= block_end);
                    if has_hit {
                        Rc::new(super::project::splice_inline_widgets(&p, origin, &inline_widgets))
                    } else {
                        p
                    }
                })
                .collect()
        };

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
        self.math_atoms_frame.clear();
        let placeholder_overlay = cx.try_global::<PlaceholderOverlay>().cloned();
        if let Some(ref overlay) = placeholder_overlay {
            overlay.clear();
        }
        let mut leaf_infos = Vec::new();
        let mut items: Vec<AnyElement> = Vec::with_capacity(blocks.len());
        for (k, (b, p)) in blocks.iter().zip(&projected).enumerate() {
            let i = first + k;
            let top_gap = vis_gaps[k];
            for l in &p.leaves {
                for a in &l.math_atoms {
                    self.math_atoms_frame.push((
                        Pos::new(origins[k].get() + a.from.get()),
                        Pos::new(origins[k].get() + a.to.get()),
                        a.open_len,
                    ));
                }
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
            let placeholder = self.placeholder_for_top_block(i, &mind_name);
            let mut d = Draw {
                leaves: &p.leaves,
                origin: origins[k],
                node_sel: match sel { Selection::Node { pos } => Some(pos), _ => None },
                rc: &rc,
                code_scrolls: &mut self.code_scrolls,
                code_tools: &self.code_tools,
                placeholder,
                placeholder_overlay: placeholder_overlay.as_ref(),
                t: &t,
                window,
                cx,
            };
            let mut block_el = div().id(("block", b.key().get())).mt(px(top_gap)).w_full().child(d.container(&p.tree));
            if let Some(views) = after_block_widgets.remove(&i) {
                for v in views {
                    block_el = block_el.child(v);
                }
            }
            items.push(block_el.into_any_element());
        }
        // Entries for blocks that left the document are dropped once they could outnumber the live ones, rather than
        // walking the whole document on every edit.
        let limit = 2 * self.state.doc.children().len() + 64;
        if self.projection.len() + self.code_scrolls.len() > limit
            || self.heights.len() > limit
            || self.estimates.borrow().len() > limit
        {
            let live: std::collections::HashSet<BlockKey> = self.state.doc.children().iter().map(Node::key).collect();
            self.projection.retain(|k| live.contains(&k));
            let before_h = self.heights.len();
            self.heights.retain(|k, _| live.contains(k));
            if self.heights.len() != before_h {
                self.heights_gen += 1;
            }
            self.estimates.borrow_mut().retain(|k, _| live.contains(k));
            let mut code_keys = Vec::new();
            collect_code_keys(&self.state.doc, &mut code_keys);
            let live_code: std::collections::HashSet<u64> = code_keys.into_iter().collect();
            self.code_scrolls.retain(|k, _| live_code.contains(k));
        }

        // Build background decorations and dotted underlines from pure `Decorations`.
        let mut decorations: HashMap<u64, Vec<(Range<usize>, Hsla)>> = HashMap::new();
        let mut dotted_underlines: Vec<super::element::DottedUnderline> = Vec::new();
        let push_range = |decorations: &mut HashMap<u64, Vec<(Range<usize>, Hsla)>>, range: Range<Pos>, color: Hsla| {
            for l in &leaf_infos {
                if l.map.start() < range.end && l.map.end() > range.start {
                    let bs = l.map.to_byte(range.start.max(l.map.start()));
                    let be = l.map.to_byte(range.end.min(l.map.end()));
                    if bs < be {
                        decorations.entry(l.key).or_default().push((bs..be, color));
                    }
                }
            }
        };
        for d in &decos.inline {
            use duragon_editor::anchors::AnchorKind;
            use duragon_editor::decorations::InlineStyle;
            match &d.style {
                InlineStyle::FindMatch => push_range(&mut decorations, d.range.clone(), t.c.riddle_wash.into()),
                InlineStyle::FindCurrent => push_range(&mut decorations, d.range.clone(), t.mix.bulb_highlight.into()),
                InlineStyle::SelPin => push_range(&mut decorations, d.range.clone(), t.c.riddle_wash.into()),
                InlineStyle::Selection => push_range(&mut decorations, d.range.clone(), t.mix.selection.into()),
                InlineStyle::ReadingTarget => {
                    // Painted by `ReadingPencil` in `MarginLayer` (wobbly pencil underline + breathing blot).
                }
                InlineStyle::Anchor { thread, state, active, kind, fresh } => {
                    if *kind == AnchorKind::Question {
                        let wash_id = ElementId::from((ElementId::from(SharedString::from(format!("anchor-{thread}"))), "wash"));
                        let clear = crate::theme::with_alpha(t.c.riddle_wash, 0.0);
                        let wash = crate::ui::color(wash_id, if *active { t.c.riddle_wash } else { clear }, crate::motion::tokens::QUOTE, window, cx);
                        if wash.a > 0.004 {
                            push_range(&mut decorations, d.range.clone(), wash.into());
                        }
                        let mut line: Hsla = t.c.riddle_line.into();
                        if *fresh && !*active && *state == duragon_editor::anchors::AnchorStatus::Open {
                            let arrived = crate::views::thread_motion::anchor_in(SharedString::from(format!("anchor-in-{thread}")), window, cx);
                            line = line.opacity(arrived);
                        }
                        dotted_underlines.push(super::element::DottedUnderline {
                            range: d.range.clone(),
                            color: line,
                            thickness: 1.0,
                            solid: *active,
                        });
                    }
                }
            }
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
            first_top
        } else {
            first_top - self.scroll_y
        };
        let mut flow = div().w_full().flex().flex_col();
        // In embedded mode `offset >= 0` is applied as top padding so `flow` has zero outer margin
        // (preventing Taffy block margin collapse from shifting `editor_bounds` on re-render) and
        // `EditorElement::prepaint`'s `bounds.origin.y` always equals the true document top.
        let flow_offset_y = if self.embedded {
            flow = flow.pt(px(offset));
            0.0
        } else {
            flow = flow.mt(px(offset));
            offset
        };
        let flow = flow.children(items).on_children_prepainted(move |bounds, _, _| {
            *measured.borrow_mut() = keys.iter().zip(&bounds).map(|(k, b)| (*k, f32::from(b.size.height))).collect();
            geometry.borrow_mut().blocks = keys.iter().copied().zip(bounds).collect();
        });

        let mut hand_ranges: Vec<Range<Pos>> = Vec::new();
        for (b, &origin) in blocks.iter().zip(&origins) {
            for_each_note_link(b, origin, &mut |range, _| hand_ranges.push(range));
        }
        for &(from, to, _) in &self.math_atoms_frame {
            hand_ranges.push(from..to);
        }

        let mut el = EditorElement::new(flow.into_any_element(), leaf_infos, self.geometry.clone()).with_decorations(decorations);
        el.flow_offset_y = flow_offset_y;
        el.dotted_underlines = dotted_underlines;
        el.hand_ranges = hand_ranges;
        el.input_handler = Some((self.focus.clone(), cx.entity()));
        let caret_overlay = cx.try_global::<CaretOverlay>().cloned();
        if focused && sel.is_empty(&self.state.doc) && (self.caret_visible || caret_overlay.is_some()) {
            el.caret = Some((sel.head(&self.state.doc), t.c.ink.into()));
            el.caret_block = self.vim_block_caret(cx);
        }
        if let Some(overlay) = caret_overlay {
            el.caret_slot = Some((overlay.slot, self.focus.clone(), self.caret_visible));
        }
        el.drop_cursor = self.drag_move.filter(|d| d.active).and_then(|d| d.over).or(self.file_over.filter(|_| cx.has_active_drag())).map(|p| (p, t.c.ink.into()));
        if let Some(marked) = &self.marked_range {
            el.marked = Some((marked.clone(), t.c.ink.into()));
        }
        if self.pending_scroll_caret.get() && !find_target_unrendered {
            let target = self.scroll_find.get().unwrap_or_else(|| sel.head(&self.state.doc));
            el.caret_bounds_out = Some((target, self.caret_bounds.clone()));
        }
        #[cfg(any(test, feature = "test-support"))]
        {
            let stats = self.stats.clone();
            el.frame_done = Some(Rc::new(move || {
                let mut s = stats.borrow_mut();
                s.frames.push(started.elapsed());
                if s.frames.len() > 4000 {
                    s.frames.drain(..2000);
                }
            }));
        }

        let editor_cursor = if self.vim_block_caret(cx) { crate::cursors::default() } else { crate::cursors::text() };
        let viewport = self.viewport.clone();
        let mut root = div()
            .id("note-editor")
            .relative()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .cursor(editor_cursor)
            .font_family(t.font.serif)
            .text_color(t.c.ink)
            .text_size(px(size))
            .letter_spacing(px(0.))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .can_drop(|v, _, _| v.downcast_ref::<ExternalPaths>().is_some())
            .on_drag_move::<ExternalPaths>(cx.listener(|this, e: &DragMoveEvent<ExternalPaths>, _, cx| {
                let over = this.geometry.borrow().pos_at(e.event.position);
                if over != this.file_over {
                    this.file_over = over;
                    cx.notify();
                }
            }))
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.file_over = None;
                this.drop_files(&paths.0, window.mouse_position(), cx);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dragging = None;
                    this.link_press = None;
                    if this.drag_move.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .capture_key_down(cx.listener(Self::on_vim_key_down))
            .on_action(cx.listener(|this, _: &bindings::Enter, _, cx| {
                if !this.handle_inline_menu_accept(cx) {
                    this.run_editor_action(EditorAction::Enter, false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &bindings::ModEnter, _, cx| {
                this.run_editor_action(EditorAction::ModEnter, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::HardBreak, _, cx| {
                this.run_editor_action(EditorAction::HardBreak, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::Backspace, _, cx| {
                let cmd = commands::key(&this.state, Key::Backspace, this.now_ms());
                this.run_cmd(cmd, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::Delete, _, cx| {
                let cmd = commands::key(&this.state, Key::Delete, this.now_ms());
                this.run_cmd(cmd, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::DeleteWordLeft, _, cx| {
                let cmd = commands::delete_word(&this.state, -1, this.now_ms());
                this.run_cmd(cmd, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::DeleteWordRight, _, cx| {
                let cmd = commands::delete_word(&this.state, 1, this.now_ms());
                this.run_cmd(cmd, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::Tab, window, cx| {
                if this.handle_inline_menu_accept(cx) || !this.run_editor_action(EditorAction::Tab, false, cx) {
                    return;
                }
                if let Some(first) = cx.try_global::<super::toolbar::ActiveToolbar>().and_then(|t| t.0.upgrade()).and_then(|t| t.read(cx).first_stop()) {
                    window.focus(&first, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &bindings::ShiftTab, _, cx| {
                this.run_editor_action(EditorAction::ShiftTab, true, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::MoveLeft, _, cx| {
                let sel = commands::move_char(&this.state, -1, false);
                this.set_selection(sel, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::MoveRight, _, cx| {
                let sel = commands::move_char(&this.state, 1, false);
                this.set_selection(sel, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::SelectLeft, _, cx| {
                let sel = commands::move_char(&this.state, -1, true);
                this.set_selection(sel, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::SelectRight, _, cx| {
                let sel = commands::move_char(&this.state, 1, true);
                this.set_selection(sel, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::MoveUp, _, cx| {
                if !this.handle_inline_menu_nav(-1, cx) {
                    this.move_vertical(-1, false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &bindings::MoveDown, _, cx| {
                if this.handle_inline_menu_nav(1, cx) {
                    return;
                }
                if let Outcome::Apply(tr) = keymap::run(&EditorAction::ArrowDownCodeExit, &this.state, this.now_ms()) {
                    this.dispatch(*tr, cx);
                } else {
                    this.move_vertical(1, false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &bindings::SelectUp, _, cx| this.move_vertical(-1, true, cx)))
            .on_action(cx.listener(|this, _: &bindings::SelectDown, _, cx| this.move_vertical(1, true, cx)))
            .on_action(cx.listener(|this, _: &bindings::MoveWordLeft, _, cx| {
                let sel = commands::move_word(&this.state, -1, false);
                this.set_selection(sel, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::MoveWordRight, _, cx| {
                let sel = commands::move_word(&this.state, 1, false);
                this.set_selection(sel, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::SelectWordLeft, _, cx| {
                let sel = commands::move_word(&this.state, -1, true);
                this.set_selection(sel, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::SelectWordRight, _, cx| {
                let sel = commands::move_word(&this.state, 1, true);
                this.set_selection(sel, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::MoveLineStart, _, cx| this.move_line_edge(false, false, cx)))
            .on_action(cx.listener(|this, _: &bindings::MoveLineEnd, _, cx| this.move_line_edge(true, false, cx)))
            .on_action(cx.listener(|this, _: &bindings::SelectLineStart, _, cx| this.move_line_edge(false, true, cx)))
            .on_action(cx.listener(|this, _: &bindings::SelectLineEnd, _, cx| this.move_line_edge(true, true, cx)))
            .on_action(cx.listener(|this, _: &bindings::MoveDocStart, _, cx| {
                let sel = commands::move_doc_edge(&this.state, false, false);
                this.set_selection(sel, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::MoveDocEnd, _, cx| {
                let sel = commands::move_doc_edge(&this.state, true, false);
                this.set_selection(sel, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::SelectDocStart, _, cx| {
                let sel = commands::move_doc_edge(&this.state, false, true);
                this.set_selection(sel, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::SelectDocEnd, _, cx| {
                let sel = commands::move_doc_edge(&this.state, true, true);
                this.set_selection(sel, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::SelectAll, _, cx| {
                let cmd = commands::select_all(&this.state, this.now_ms());
                this.run_cmd(cmd, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::Undo, _, cx| {
                let cmd = commands::undo(&this.state, this.now_ms());
                this.run_cmd(cmd, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::Redo, _, cx| {
                let cmd = commands::redo(&this.state, this.now_ms());
                this.run_cmd(cmd, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::ToggleBold, _, cx| {
                let cmd = commands::toggle_mark(&this.state, Mark::Bold, this.now_ms());
                this.run_cmd(cmd, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::ToggleItalic, _, cx| {
                let cmd = commands::toggle_mark(&this.state, Mark::Italic, this.now_ms());
                this.run_cmd(cmd, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::ToggleUnderline, _, cx| {
                let cmd = commands::toggle_mark(&this.state, Mark::Underline, this.now_ms());
                this.run_cmd(cmd, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::ToggleCode, _, cx| {
                let cmd = commands::toggle_mark(&this.state, Mark::Code, this.now_ms());
                this.run_cmd(cmd, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::ToggleStrike, _, cx| {
                this.run_editor_action(EditorAction::ToggleMark(Mark::Strike), false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::SetParagraph, _, cx| {
                this.run_editor_action(EditorAction::SetParagraph, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::SetHeading1, _, cx| {
                this.run_editor_action(EditorAction::SetHeading(HeadingLevel::H1), false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::SetHeading2, _, cx| {
                this.run_editor_action(EditorAction::SetHeading(HeadingLevel::H2), false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::SetHeading3, _, cx| {
                this.run_editor_action(EditorAction::SetHeading(HeadingLevel::H3), false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::SetHeading4, _, cx| {
                this.run_editor_action(EditorAction::SetHeading(HeadingLevel::H4), false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::ToggleBlockquote, _, cx| {
                this.run_editor_action(EditorAction::ToggleBlockquote, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::ToggleOrderedList, _, cx| {
                this.run_editor_action(EditorAction::ToggleOrderedList, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::ToggleBulletList, _, cx| {
                this.run_editor_action(EditorAction::ToggleBulletList, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::ToggleCodeBlock, _, cx| {
                this.run_editor_action(EditorAction::ToggleCodeBlock, false, cx);
            }))
            .on_action(cx.listener(|this, _: &bindings::Copy, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(|this, _: &bindings::Cut, _, cx| this.cut_selection(cx)))
            .on_action(cx.listener(|this, _: &bindings::Paste, _, cx| this.paste_clipboard(cx)))
            .on_action(cx.listener(|this, _: &bindings::PastePlain, _, cx| this.paste_plain_clipboard(cx)));
        if focused {
            root = root.key_context(bindings::CONTEXT);
        }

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
