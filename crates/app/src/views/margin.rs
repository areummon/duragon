//! Margin layer, tether, and reading pencil.
//!
//! Mounted inside `Page`'s `.page` column alongside `NoteEditor`. Reads same-frame anchor/block
//! geometry from `NoteEditor::geometry()`, stacks margin thread cards without overlap, paints the
//! hand-drawn tether and reading pencil, and honors `JustMyWords` and `QuestionPlacement`.
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use duragon_core::model::{AiTask, QuestionPlacement, ThreadKind, ThreadStatus};
use gpui_kit::*;

use crate::editor::geometry::FrameGeometry;
use crate::effects;
use crate::effects::pencil::{
    gutter_segments, measure_pencil_lines, paint_pencil_stroke, stroke_timing, underline_segments, PencilStyle,
    GUTTER_FROM,
};
use crate::effects::tether::{paint_tether, tether_progress, TetherSpec};
use crate::motion::{tokens, transition_visual, Ease, Visual};
use crate::state::layout::MARGIN_GAP;
use crate::state::threads::QUIET_MS;
use crate::state::Models;
use crate::theme::{theme, ThemeState};
use crate::ui::r;

use super::thread_card::{MarginSide, ThreadCard, ThreadVariant};

pub const SLOT_GAP: f32 = 16.0;
pub const DEFAULT_CARD_HEIGHT: f32 = 60.0;
const BLOT_C: f32 = -0.5;
const BLOT_Y: f32 = 12.5;
const QUOTE_GAP: f32 = 9.0;
/// A gutter stroke draws over this long.
const GUTTER_DRAW_S: f32 = 0.9;

/// How long a reading pencil takes to draw over `lines`: the sum of its strokes, or the one gutter stroke. The layer asks
/// for frames only that long.
fn pencil_draw_seconds(lines: &[effects::pencil::PencilLine]) -> f32 {
    if lines.len() >= GUTTER_FROM {
        GUTTER_DRAW_S
    } else {
        stroke_timing(lines).iter().map(|tm| tm.delay + tm.draw).fold(0.0, f32::max)
    }
}

/// A finished reading pencil fades out over 500ms instead of vanishing.
const PENCIL_FADE_MS: u64 = 500;

/// One reading pencil to paint: its range, how long it has been drawing, and its fade-out opacity.
#[derive(Clone)]
struct ReadingRange {
    range: std::ops::Range<duragon_editor::Pos>,
    elapsed_s: f32,
    opacity: f32,
    reading: bool,
}

/// Pure input to [`layout_margin_slots`] for one open question thread.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotInput {
    pub id: String,
    pub created_at: i64,
    /// Anchor top in page-local coordinates, or `None` when orphaned (quoted words edited away).
    pub anchor_top: Option<f32>,
    /// Last known anchor top before becoming orphaned.
    pub last_top: Option<f32>,
    /// Measured card height from previous layout, or `None` to use `DEFAULT_CARD_HEIGHT` (60px).
    pub measured_height: Option<f32>,
}

/// Pure output of [`layout_margin_slots`].
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedSlot {
    pub id: String,
    pub side: MarginSide,
    pub y: f32,
    pub height: f32,
    pub orphan: bool,
}

/// Stacks margin thread cards without overlap.
///
/// - In `QuestionPlacement::Both`, every second thread in ascending `created_at` order goes `Left`,
///   others go `Right`. In `QuestionPlacement::Right`, all go `Right`.
/// - Threads are sorted by `(effective_top, created_at)` and placed at `max(top, prev_bottom + gap)`.
/// - Orphaned threads with a `last_top` stay there; never-anchored orphans go at `prev_bottom + gap + 24`.
pub fn layout_margin_slots(
    inputs: &[SlotInput],
    placement: QuestionPlacement,
    gap: f32,
) -> Vec<PlacedSlot> {
    if inputs.is_empty() || placement == QuestionPlacement::Marks {
        return Vec::new();
    }

    // Creation-order index determines left/right side in `Both` mode.
    let mut by_created: Vec<&SlotInput> = inputs.iter().collect();
    by_created.sort_by_key(|a| a.created_at);
    let side_map: HashMap<&str, MarginSide> = by_created
        .iter()
        .enumerate()
        .map(|(idx, s)| {
            let side = if placement == QuestionPlacement::Both && idx % 2 == 1 {
                MarginSide::Left
            } else {
                MarginSide::Right
            };
            (s.id.as_str(), side)
        })
        .collect();

    struct Pending<'a> {
        input: &'a SlotInput,
        top: f32,
        orphan: bool,
    }
    let mut pending: Vec<Pending<'_>> = inputs
        .iter()
        .map(|s| {
            let orphan = s.anchor_top.is_none();
            let top = s.anchor_top.or(s.last_top).unwrap_or(f32::INFINITY);
            Pending { input: s, top, orphan }
        })
        .collect();

    pending.sort_by(|a, b| {
        a.top
            .total_cmp(&b.top)
            .then_with(|| a.input.created_at.cmp(&b.input.created_at))
    });

    let mut bottom_left = -gap;
    let mut bottom_right = -gap;
    let mut out = Vec::with_capacity(pending.len());

    for p in pending {
        let side = *side_map.get(p.input.id.as_str()).unwrap_or(&MarginSide::Right);
        let prev_bottom = match side {
            MarginSide::Left => &mut bottom_left,
            MarginSide::Right => &mut bottom_right,
        };
        let y = if p.top.is_finite() {
            p.top.max(*prev_bottom + gap)
        } else {
            *prev_bottom + gap + 24.0
        };
        let h = p.input.measured_height.unwrap_or(DEFAULT_CARD_HEIGHT).max(1.0);
        *prev_bottom = y + h;
        out.push(PlacedSlot {
            id: p.input.id.clone(),
            side,
            y,
            height: h,
            orphan: p.orphan,
        });
    }

    out
}

/// Element wrapper that records a slot's measured height into `heights` during `prepaint`.
struct MeasureHeight {
    id: String,
    heights: Rc<RefCell<HashMap<String, f32>>>,
    changed: Rc<Cell<bool>>,
    margin: WeakEntity<MarginLayer>,
    child: AnyElement,
}

impl Element for MeasureHeight {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.prepaint(window, cx);
        let h = f32::from(bounds.size.height);
        if h > 1.0 {
            let mut map = self.heights.borrow_mut();
            let prev = map.get(&self.id).copied().unwrap_or(0.0);
            if (prev - h).abs() > 1.0 {
                map.insert(self.id.clone(), h);
                self.changed.set(true);
                window.request_animation_frame();
                let margin = self.margin.clone();
                cx.defer(move |cx| {
                    let _ = margin.update(cx, |_, cx| cx.notify());
                });
            }
        }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.paint(window, cx);
    }
}

/// The flowing blots past the last line of each passage being read, in margin-layer coordinates. A view of its own and
/// not a child of the margin, so a blot's frames redraw the blots and leave the cached margin alone.
pub struct ReadingBlots {
    spots: Rc<RefCell<Vec<Point<Pixels>>>>,
    color: Rgba,
}

impl Render for ReadingBlots {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut layer = div().id("reading-blots").absolute().inset_0();
        for (idx, at) in self.spots.borrow().iter().enumerate() {
            layer = layer.child(
                div()
                    .absolute()
                    .left(at.x)
                    .top(at.y)
                    .child(effects::blot_waiting(SharedString::from(format!("reading-blot-{idx}")), "reading", r(11.), self.color, window, cx)),
            );
        }
        layer
    }
}

/// Margin layer mounted in `Page` alongside `NoteEditor`.
pub struct MarginLayer {
    last_note_id: Option<String>,
    observed_threads: Option<(EntityId, Subscription)>,
    observed_editor: Option<(EntityId, Subscription)>,
    cards: HashMap<String, Entity<ThreadCard>>,
    heights: Rc<RefCell<HashMap<String, f32>>>,
    height_changed: Rc<Cell<bool>>,
    margin_bottom: f32,
    last_top: HashMap<String, f32>,
    /// Last measured `(BlockKey, anchor_y - block_top)` per thread so virtualized offscreen anchors
    /// keep their exact sub-pixel offset and move with their block if heights above them change.
    anchor_intra_y: HashMap<String, (duragon_editor::BlockKey, f32)>,
    last_measure_key: (i32, i32),
    page_origin: Rc<Cell<Option<Point<Pixels>>>>,
    /// Same-frame `page_col` and `editor` window origins recorded by `Page` (scroll-invariant difference).
    page_col_origin: Rc<Cell<Option<Point<Pixels>>>>,
    editor_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Tracks when each reading target started drawing so `ReadingPencil` animates linearly.
    pencil_started: HashMap<String, Instant>,
    /// Targets whose read ended, with when they started and when they began fading.
    pencil_fading: HashMap<String, (Instant, Instant)>,
    blot_spots: Rc<RefCell<Vec<Point<Pixels>>>>,
    blots: Entity<ReadingBlots>,
    /// Whether the previous frame had empty editor geometry while threads existed (triggers one follow-up frame).
    pending_geo_sync: bool,
    /// Tracks `(page_width, viewport_width, question_count)` so pane/window resizes and
    /// inline->margin transitions trigger one follow-up frame to pick up fresh `FrameGeometry`.
    last_layout_key: (i32, i32, usize),
    #[cfg(feature = "test-support")]
    last_slots: Vec<(String, MarginSide, f32, f32, f32)>,
    #[cfg(feature = "test-support")]
    renders: u64,
}

impl MarginLayer {
    pub fn new(
        page_col_origin: Rc<Cell<Option<Point<Pixels>>>>,
        editor_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let models = Models::get(cx).clone();
        cx.observe(&models.session, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.settings, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.layout, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.voice, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        let blot_spots: Rc<RefCell<Vec<Point<Pixels>>>> = Rc::default();
        Self {
            last_note_id: None,
            observed_threads: None,
            observed_editor: None,
            cards: HashMap::new(),
            heights: Rc::default(),
            height_changed: Rc::new(Cell::new(false)),
            margin_bottom: 0.0,
            last_top: HashMap::new(),
            anchor_intra_y: HashMap::new(),
            last_measure_key: (0, 0),
            page_origin: Rc::new(Cell::new(None)),
            page_col_origin,
            editor_bounds,
            pencil_started: HashMap::new(),
            pencil_fading: HashMap::new(),
            blots: cx.new(|_| ReadingBlots { spots: blot_spots.clone(), color: Rgba::default() }),
            blot_spots,
            pending_geo_sync: false,
            last_layout_key: (0, 0, 0),
            #[cfg(feature = "test-support")]
            last_slots: Vec::new(),
            #[cfg(feature = "test-support")]
            renders: 0,
        }
    }

    /// How many times the layer has rendered.
    #[cfg(feature = "test-support")]
    pub fn render_count(&self) -> u64 {
        self.renders
    }

    /// The reading blots, to mount beside the layer.
    pub fn blots(&self) -> Entity<ReadingBlots> {
        self.blots.clone()
    }

    /// Bottom-most extent (in `page_col`-local pixels) of all placed margin cards, or `0.0` when none.
    pub fn margin_bottom(&self) -> f32 {
        self.margin_bottom
    }

    fn update_margin_bottom(&mut self, next: f32, cx: &mut Context<Self>) {
        if (self.margin_bottom - next).abs() > 1.0 {
            self.margin_bottom = next;
            let weak = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = weak.update(cx, |_, cx| cx.notify());
            });
        }
    }

    #[cfg(feature = "test-support")]
    pub fn last_slots(&self) -> &[(String, MarginSide, f32, f32, f32)] {
        &self.last_slots
    }

    pub fn close_menus(&mut self, cx: &mut Context<Self>) -> bool {
        let mut closed = false;
        for card in self.cards.values() {
            if card.update(cx, |c, cx| c.close_menu(cx)) {
                closed = true;
            }
        }
        closed
    }

    /// Opens or closes the `...` thread menu for `thread_id` (used by `thread-menu` parity state).
    pub fn set_thread_menu(&mut self, thread_id: &str, open: bool, cx: &mut Context<Self>) {
        if let Some(card) = self.cards.get(thread_id) {
            card.update(cx, |c, cx| c.set_menu_open(open, cx));
        }
    }

    pub fn card_for(&self, thread_id: &str) -> Option<Entity<ThreadCard>> {
        self.cards.get(thread_id).cloned()
    }
}

impl Render for MarginLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "test-support")]
        {
            self.renders += 1;
        }
        let t = theme(cx);
        let models = Models::get(cx).clone();
        let Some(scope) = models.session.read(cx).scope().cloned() else {
            self.update_margin_bottom(0.0, cx);
            return div().into_any_element();
        };

        // Reset per-note layout caches on note switch.
        if self.last_note_id.as_deref() != Some(scope.id.as_str()) {
            self.last_note_id = Some(scope.id.clone());
            self.cards.clear();
            self.heights.borrow_mut().clear();
            self.last_top.clear();
            self.anchor_intra_y.clear();
            self.pencil_started.clear();
            self.pencil_fading.clear();
            self.update_margin_bottom(0.0, cx);
        }

        // Observe the active note's `Threads` and `NoteEditor`.
        let threads = scope.threads.clone();
        if self.observed_threads.as_ref().map(|(id, _)| *id) != Some(threads.entity_id()) {
            let sub = cx.observe(&threads, |_, _, cx| cx.notify());
            self.observed_threads = Some((threads.entity_id(), sub));
        }
        let editor = scope.editor.clone();
        let editor_id = editor.as_ref().map(Entity::entity_id);
        if self.observed_editor.as_ref().map(|(id, _)| *id) != editor_id {
            let threads_obs = threads.clone();
            self.observed_editor = editor.as_ref().map(|ed| {
                let sub = cx.observe(ed, move |this, _, cx| {
                    if Models::get(cx).settings.read(cx).value().just_my_words {
                        return;
                    }
                    let has_active_threads = {
                        let th = threads_obs.read(cx);
                        th.has_open_question_thread() || !th.thinking.is_empty() || !th.quiet.is_empty()
                    };
                    if has_active_threads
                        || !this.cards.is_empty()
                        || !this.pencil_started.is_empty()
                        || !this.pencil_fading.is_empty()
                        || !this.blot_spots.borrow().is_empty()
                    {
                        cx.notify();
                    }
                });
                (ed.entity_id(), sub)
            });
        }

        let settings = models.settings.read(cx).value().clone();
        if settings.just_my_words {
            self.update_margin_bottom(0.0, cx);
            return div().into_any_element();
        }

        let Some(editor) = editor else {
            self.update_margin_bottom(0.0, cx);
            return div().into_any_element();
        };

        let layout = models.layout.read(cx);
        let page_width = layout.rendered_page_width(&settings);
        let margin_w = layout.margin_width(&settings);
        let use_marks = layout.use_marks(&settings);
        let resizing = layout.drag_width.is_some();
        let vw = f32::from(window.viewport_size().width);

        let geo_rc: Rc<RefCell<FrameGeometry>> = editor.read(cx).geometry.clone();
        let origin_rc = self.page_origin.clone();

        // Snapshot reading-along targets and quiet marks for `ReadingPencil`.
        let now = cx.background_executor().now();
        let (thinking_targets, quiet_marks, question_threads, open_id, hover_id, arrived_id) = {
            let th = threads.read(cx);
            let thinking_targets: Vec<String> = th
                .thinking
                .iter()
                .filter(|e| matches!(e.task, AiTask::Read | AiTask::Answer | AiTask::Ask | AiTask::Visualize))
                .map(|e| e.target.clone())
                .collect();
            let quiet_marks: Vec<(u64, String, Instant)> = th
                .quiet
                .iter()
                .filter(|q| now.saturating_duration_since(q.at) < Duration::from_millis(QUIET_MS))
                .map(|q| (q.id, q.target.clone(), q.at))
                .collect();
            let questions: Vec<(String, i64)> = th
                .list
                .iter()
                .filter(|tr| tr.status == ThreadStatus::Open && tr.kind == ThreadKind::Question)
                .map(|tr| (tr.id.clone(), tr.created_at))
                .collect();
            (
                thinking_targets,
                quiet_marks,
                questions,
                th.open.clone(),
                th.hover.clone(),
                th.latest_arrived_id(cx),
            )
        };

        // Sync pencil start timestamps (only active while reading targets exist).
        let active_set: HashSet<&str> = thinking_targets.iter().map(String::as_str).collect();
        let ended: Vec<String> = self.pencil_started.keys().filter(|k| !active_set.contains(k.as_str())).cloned().collect();
        for target in ended {
            if let Some(started) = self.pencil_started.remove(&target) {
                self.pencil_fading.insert(target, (started, now));
            }
        }
        let fade = Duration::from_millis(PENCIL_FADE_MS);
        self.pencil_fading.retain(|k, (_, since)| !active_set.contains(k.as_str()) && now.saturating_duration_since(*since) < fade);
        for target in &thinking_targets {
            self.pencil_started.entry(target.clone()).or_insert(now);
        }

        // Compute reading-target document ranges right now.
        let reading_ranges: Vec<ReadingRange> = thinking_targets
            .iter()
            .filter_map(|target| {
                let range = editor.read(cx).quote_range(target)?;
                let started = self.pencil_started.get(target).copied().unwrap_or(now);
                let elapsed_s = now.saturating_duration_since(started).as_secs_f32();
                Some(ReadingRange { range, elapsed_s, opacity: 1.0, reading: true })
            })
            .chain(self.pencil_fading.iter().filter_map(|(target, (started, since))| {
                let range = editor.read(cx).quote_range(target)?;
                let p = now.saturating_duration_since(*since).as_secs_f32() / (PENCIL_FADE_MS as f32 / 1000.0);
                Some(ReadingRange {
                    range,
                    elapsed_s: now.saturating_duration_since(*started).as_secs_f32(),
                    opacity: 1.0 - Ease::Settle.sample(p.clamp(0.0, 1.0)),
                    reading: false,
                })
            }))
            .collect();

        let note_size = f32::from(t.size.note);
        let measure_key = (page_width.round() as i32, (note_size * 10.0).round() as i32);
        if measure_key != self.last_measure_key {
            self.last_measure_key = measure_key;
            self.anchor_intra_y.clear();
        }
        let layout_key = (page_width.round() as i32, vw.round() as i32, question_threads.len());
        let layout_changed = layout_key != self.last_layout_key;
        if layout_changed {
            self.last_layout_key = layout_key;
            if !use_marks && margin_w > 0.0 && !question_threads.is_empty() {
                window.request_animation_frame();
            }
        }

        // Compute margin slot layout when not in marks mode and margin room exists.
        let mut anchor_ranges: HashMap<&str, std::ops::Range<duragon_editor::Pos>> = HashMap::new();
        let placed: Vec<PlacedSlot> = if !use_marks && margin_w > 0.0 && !question_threads.is_empty() {
            let geo = geo_rc.borrow();
            let ed = editor.read(cx);
            let geo_origin_y = geo.origin.map(|o| f32::from(o.y));
            let editor_offset_y = self
                .editor_bounds
                .get()
                .zip(self.page_col_origin.get())
                .map(|(eb, po)| f32::from(eb.origin.y) - f32::from(po.y));
            let fallback_origin_y = origin_rc.get().map(|o| f32::from(o.y));
            let heights = self.heights.borrow();
            let mut had_any_geo = false;
            let mut inputs = Vec::with_capacity(question_threads.len());
            for (tid, created_at) in &question_threads {
                let anchor_range = ed.anchor_range(tid);
                if let Some(r) = &anchor_range {
                    anchor_ranges.insert(tid.as_str(), r.clone());
                }
                let block_top = anchor_range
                    .as_ref()
                    .and_then(|r| ed.block_top_for_pos(r.start, page_width, note_size));
                let live_top = anchor_range
                    .clone()
                    .and_then(|r| geo.anchor_geometry(r))
                    .and_then(|ag| {
                        had_any_geo = true;
                        // Scroll-invariant: `ag.top - geo_origin_y` is editor-local from the same
                        // prepaint, and `editor_offset_y` is page_col-local from `Page`'s prepaint,
                        // so scrolling while `NoteEditor` is cached never shifts margin cards.
                        if let (Some(goy), Some(eoff)) = (geo_origin_y, editor_offset_y) {
                            let rel = f32::from(ag.top) - goy;
                            if let Some((bkey, btop)) = block_top {
                                self.anchor_intra_y.insert(tid.clone(), (bkey, rel - btop));
                            }
                            Some(eoff + rel)
                        } else {
                            fallback_origin_y.map(|oy| f32::from(ag.top) - oy)
                        }
                    });
                if let Some(top) = live_top {
                    self.last_top.insert(tid.clone(), top);
                }
                // For virtualized offscreen passages that still exist in the note, place the card
                // from its measured intra-block offset (or intra-block line estimate before first
                // paint) so scrolling offscreen neither moves nor orphans the thread.
                let anchor_top = live_top.or_else(|| {
                    let r = anchor_range.as_ref()?;
                    let eoff = editor_offset_y?;
                    if let Some((bkey, btop)) = block_top {
                        if let Some(&(cached_key, intra)) = self.anchor_intra_y.get(tid) {
                            if cached_key == bkey {
                                let top = eoff + btop + intra;
                                self.last_top.insert(tid.clone(), top);
                                return Some(top);
                            }
                        }
                    }
                    let est = ed.estimated_y_for_pos(r.start, page_width, note_size)?;
                    Some(eoff + est)
                });
                inputs.push(SlotInput {
                    id: tid.clone(),
                    created_at: *created_at,
                    anchor_top,
                    last_top: self.last_top.get(tid).copied(),
                    measured_height: heights.get(tid).copied(),
                });
            }
            if !had_any_geo && !self.pending_geo_sync {
                // First frame after note open: EditorElement::prepaint hasn't populated FrameGeometry yet.
                // Schedule one frame so MarginLayer snaps to the real anchor rects immediately.
                self.pending_geo_sync = true;
                window.request_animation_frame();
            } else if had_any_geo {
                self.pending_geo_sync = false;
            }
            layout_margin_slots(&inputs, settings.question_placement, SLOT_GAP)
        } else {
            Vec::new()
        };

        // If any card's measured height changed on the previous prepaint, re-layout once.
        if self.height_changed.replace(false) {
            window.request_animation_frame();
        }

        // Propagate the bottom-most margin card extent to `Page` so tall/expanded margin threads
        // make the stage scrollable when they extend past the viewport.
        let next_bottom = placed.iter().map(|p| p.y + p.height).fold(0.0f32, f32::max);
        self.update_margin_bottom(next_bottom, cx);

        // Sync live `ThreadCard` entities for placed margin threads.
        let live_ids: HashSet<&str> = placed.iter().map(|p| p.id.as_str()).collect();
        self.cards.retain(|k, _| live_ids.contains(k.as_str()));
        for p in &placed {
            let variant = ThreadVariant::Margin(p.side);
            if let Some(card) = self.cards.get(&p.id) {
                card.update(cx, |c, cx| c.set_variant(variant, cx));
            } else {
                let tid = p.id.clone();
                let th = threads.clone();
                let card = cx.new(|cx| ThreadCard::new(tid, variant, th, cx));
                self.cards.insert(p.id.clone(), card);
            }
        }

        // Focus dim id: open thread, or thread whose message is currently being spoken aloud.
        let focus_id: Option<String> = open_id.clone().or_else(|| {
            let v = models.voice.read(cx);
            if !v.playing {
                return None;
            }
            let sid = v.speaking_message_id.as_deref()?;
            threads
                .read(cx)
                .list
                .iter()
                .find(|tr| tr.messages.iter().any(|m| m.id == sid))
                .map(|tr| tr.id.clone())
        });

        // Tether target (open > hover > just-arrived within 2400ms).
        let tether_target = open_id
            .as_deref()
            .or(hover_id.as_deref())
            .or(arrived_id.as_deref())
            .and_then(|id| {
                let slot = placed.iter().find(|p| p.id == id && !p.orphan)?;
                let range = anchor_ranges.get(id).cloned().or_else(|| editor.read(cx).anchor_range(id))?;
                let faint = open_id.as_deref() != Some(id) && arrived_id.as_deref() != Some(id);
                Some((slot.id.clone(), slot.side, slot.y, range, faint))
            });

        let tether_prog = tether_target.as_ref().map(|(id, _, _, _, faint)| {
            tether_progress(SharedString::from(format!("tether-{id}-{faint}")), *faint, window, cx)
        });

        let reduced = t.reduced_motion;
        let mut blot_spots: Vec<Point<Pixels>> = Vec::new();
        if !reading_ranges.is_empty() {
            let mut still_drawing = false;
            if let Some(page_origin) = origin_rc.get() {
                let geo = geo_rc.borrow();
                for r in &reading_ranges {
                    let rects = geo.line_rects(r.range.clone());
                    let lines = measure_pencil_lines(&rects, page_origin);
                    if !r.reading || (!reduced && r.elapsed_s < pencil_draw_seconds(&lines)) {
                        still_drawing = true;
                    }
                    if r.reading {
                        if let Some(last) = lines.last() {
                            blot_spots.push(point(px(last.x2 + 10.0), px(last.mid - 5.5)));
                        }
                    }
                }
            } else {
                still_drawing = reading_ranges.iter().any(|r| !r.reading || !reduced);
            }
            if still_drawing {
                window.request_animation_frame();
            }
        }

        let mut layer = div()
            .id("margin-layer")
            .absolute()
            .inset_0();

        // 1. Same-frame canvas recording `page_origin` + painting `ReadingPencil` and `Tether`.
        let geo_for_paint = geo_rc.clone();
        let origin_for_paint = origin_rc.clone();
        let riddle_color = t.c.riddle;
        let reading_ranges_paint = reading_ranges.clone();
        let tether_for_paint = tether_target.clone();
        let tether_prog_val = tether_prog.unwrap_or(1.0);

        layer = layer.child(
            canvas(
                move |bounds, _, _| {
                    origin_for_paint.set(Some(bounds.origin));
                    bounds.origin
                },
                move |_bounds, page_origin, window, _| {
                    let geo = geo_for_paint.borrow();

                    // Paint ReadingPencil strokes (same-frame geometry).
                    for ReadingRange { range, elapsed_s, opacity, .. } in &reading_ranges_paint {
                        let rects = geo.line_rects(range.clone());
                        let lines = measure_pencil_lines(&rects, page_origin);
                        if lines.is_empty() {
                            continue;
                        }
                        if lines.len() >= GUTTER_FROM {
                            if let Some((start, segs)) = gutter_segments(&lines) {
                                let prog = if reduced { 1.0 } else { (*elapsed_s / GUTTER_DRAW_S).clamp(0.0, 1.0) };
                                let style = PencilStyle {
                                    progress: prog,
                                    main_width: 1.4,
                                    grain_offset: (0.7, 0.4),
                                    color: riddle_color,
                                    opacity_scale: *opacity,
                                };
                                paint_pencil_stroke(start, &segs, style, page_origin, window);
                            }
                        } else {
                            let timing = stroke_timing(&lines);
                            for (i, (line, tm)) in lines.iter().zip(&timing).enumerate() {
                                let (start, segs) = underline_segments(*line, i + 1);
                                let prog = if reduced || tm.draw <= 0.001 {
                                    1.0
                                } else {
                                    ((*elapsed_s - tm.delay) / tm.draw).clamp(0.0, 1.0)
                                };
                                let style = PencilStyle {
                                    progress: prog,
                                    main_width: 1.3,
                                    grain_offset: (0.4, 0.7),
                                    color: riddle_color,
                                    opacity_scale: *opacity,
                                };
                                paint_pencil_stroke(start, &segs, style, page_origin, window);
                            }
                        }
                    }

                    // Paint Tether (same-frame geometry).
                    if let Some((_, side, slot_y, range, faint)) = &tether_for_paint {
                        if let Some(ag) = geo.anchor_geometry(range.clone()) {
                            let ox = f32::from(page_origin.x);
                            let oy = f32::from(page_origin.y);
                            let right = *side == MarginSide::Right;
                            let spec = TetherSpec {
                                sx: if right { f32::from(ag.end_x) - ox + QUOTE_GAP } else { f32::from(ag.start_x) - ox - QUOTE_GAP },
                                sy: if right { f32::from(ag.end_y) - oy } else { f32::from(ag.start_y) - oy },
                                ex: if right { page_width + MARGIN_GAP + BLOT_C - 11.0 } else { -MARGIN_GAP - BLOT_C + 11.0 },
                                ey: *slot_y + BLOT_Y,
                                faint: *faint,
                            };
                            paint_tether(spec, tether_prog_val, riddle_color, page_origin, window);
                        }
                    }
                },
            )
            .absolute()
            .inset_0(),
        );

        if !quiet_marks.is_empty() {
            if let Some(page_origin) = origin_rc.get() {
                let geo = geo_rc.borrow();
                let ed = editor.read(cx);
                for (_qid, target, at) in &quiet_marks {
                    if let Some(range) = ed.quote_range(target) {
                        let rects = geo.line_rects(range);
                        let lines = measure_pencil_lines(&rects, page_origin);
                        if let Some(last) = lines.last() {
                            let elapsed = now.saturating_duration_since(*at).as_secs_f32() / (QUIET_MS as f32 / 1000.0);
                            let (op, dx) = effects::quiet_mark(elapsed, reduced);
                            if !reduced && elapsed < 1.0 {
                                window.request_animation_frame();
                            }
                            layer = layer.child(
                                div()
                                    .absolute()
                                    .left(px(last.x2 + 10.0 + dx))
                                    .top(px(last.y - 19.0))
                                    .opacity(op)
                                    .font_family(t.font.serif)
                                    .text_size(px((f32::from(t.size.note) * 0.875).round()))
                                    .line_height(relative(1.35))
                                    .whitespace_nowrap()
                                    .text_color(t.c.graphite)
                                    .child("Nothing to add."),
                            );
                        }
                    }
                }
            }
        }

        if *self.blot_spots.borrow() != blot_spots {
            *self.blot_spots.borrow_mut() = blot_spots;
            self.blots.update(cx, |_, cx| cx.notify());
        }
        self.blots.update(cx, |b, cx| {
            if b.color != t.c.riddle {
                b.color = t.c.riddle;
                cx.notify();
            }
        });

        // 3. Margin thread slots (render non-menu slots first, menu-open slot last so its popover paints on top).
        let mut ordered_slots = placed;
        ordered_slots.sort_by_key(|p| {
            self.cards
                .get(&p.id)
                .is_some_and(|c| c.read(cx).menu_open())
        });

        #[cfg(feature = "test-support")]
        self.last_slots.clear();

        for slot in ordered_slots {
            let Some(card) = self.cards.get(&slot.id).cloned() else {
                continue;
            };
            let target_op = if slot.orphan {
                0.5
            } else if focus_id.as_deref().is_some_and(|fid| fid != slot.id.as_str()) {
                0.4
            } else {
                1.0
            };

            // Do not prime `transition_visual` from an unmeasured offscreen estimate; once the
            // anchor first enters the viewport and gets measured, `transition_visual` initializes
            // directly at the exact anchor position instead of gliding from the estimate.
            let unmeasured = !slot.orphan && !self.anchor_intra_y.contains_key(&slot.id);
            let (slot_y, slot_op) = if resizing || unmeasured {
                (slot.y, target_op)
            } else {
                let v = transition_visual(
                    SharedString::from(format!("margin-slot-{}", slot.id)),
                    Visual::SHOWN.with_offset(0.0, slot.y).with_opacity(target_op),
                    tokens::SLOT,
                    window,
                    cx,
                );
                (f32::from(v.offset.y), v.opacity)
            };

            let left_x = match slot.side {
                MarginSide::Right => page_width + MARGIN_GAP,
                MarginSide::Left => -MARGIN_GAP - margin_w,
            };

            #[cfg(feature = "test-support")]
            self.last_slots.push((slot.id.clone(), slot.side, left_x, slot_y, margin_w));

            let measured = MeasureHeight {
                id: slot.id.clone(),
                heights: self.heights.clone(),
                changed: self.height_changed.clone(),
                margin: cx.entity().downgrade(),
                child: crate::ui::cached(&card).into_any_element(),
            };

            layer = layer.child(
                div()
                    .id(SharedString::from(format!("margin-slot-el-{}", slot.id)))
                    .absolute()
                    .top(px(slot_y))
                    .left(px(left_x))
                    .w(px(margin_w))
                    .opacity(slot_op)
                    .child(measured),
            );
        }

        layer.into_any_element()
    }
}

#[cfg(test)]
mod pencil_tests {
    use super::{pencil_draw_seconds, GUTTER_DRAW_S, GUTTER_FROM};
    use crate::effects::pencil::PencilLine;

    fn line(w: f32) -> PencilLine {
        PencilLine { x1: 0.0, x2: w, y: 0.0, mid: 0.0 }
    }

    #[test]
    fn the_pencil_asks_for_frames_as_long_as_its_strokes_take() {
        let short = pencil_draw_seconds(&[line(80.0)]);
        let long = pencil_draw_seconds(&[line(600.0), line(600.0)]);
        assert!(short < 0.2, "a short stroke is done in {short}s");
        assert!((long - 1.6).abs() < 0.01, "two long lines take the 1.6s sequence, got {long}");
        assert_eq!(pencil_draw_seconds(&[line(10.0); GUTTER_FROM]), GUTTER_DRAW_S);
    }
}
