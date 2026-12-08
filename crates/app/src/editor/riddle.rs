//! Editor-side Riddle controller (`src/lib/editor/riddle.svelte.ts`, spec 7.11, design 3.5 & 4).
//!
//! Coordinates `Anchors`, `ChangeWatch`, `Decorations`, quiet line-after-answer insertion, and
//! reading-along settle timers for `NoteEditor`.
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use duragon_core::model::{AiTask, ReadingMode, ReadingPace};
use duragon_editor::anchors::{find_quote, Anchors};
use duragon_editor::changes::{ChangeWatch, MindNames, Reaction, PACE_REGULAR_MS, PACE_SLOW_MS};
use duragon_editor::decorations::{DecoInputs, Decorations};
use duragon_editor::find::FindState;
use duragon_editor::{EditorState, Node, NodeType, Origin, Pos, Selection, Transaction};
use gpui_kit::{App, Entity, Subscription, Task};

use crate::services::{AiJob, Services};
use crate::state::{Models, Threads};

/// Where each reading target sits in one document version. Targets are looked up every frame while the mind
/// is thinking, and each lookup indexes the whole note, so the answer is kept until the document changes.
#[derive(Default)]
pub struct QuoteRanges {
    doc: Option<Node>,
    found: HashMap<String, Option<Range<Pos>>>,
}

impl QuoteRanges {
    pub fn find(&mut self, doc: &Node, target: &str) -> Option<Range<Pos>> {
        if !self.doc.as_ref().is_some_and(|d| d.ptr_eq(doc)) {
            self.doc = Some(doc.clone());
            self.found.clear();
        }
        self.found.entry(target.to_string()).or_insert_with(|| find_quote(doc, target)).clone()
    }
}

/// Per-editor Riddle runtime state owned by `NoteEditor`.
pub struct RiddleState {
    pub threads: Option<Entity<Threads>>,
    pub anchors: Anchors,
    pub quotes: RefCell<QuoteRanges>,
    pub changes: ChangeWatch,
    pub settle_debounce: Option<Task<()>>,
    /// Reply thread ids that have already had their quiet trailing line inserted (once per thread).
    pub placed_line_after: HashSet<String>,
    /// Live widget keys from the most recent render, for `EditorSnap`.
    pub last_widgets: Vec<String>,
    pub _subs: Vec<Subscription>,
}

impl RiddleState {
    pub fn new(state: &EditorState) -> Self {
        Self {
            threads: None,
            anchors: Anchors::new(),
            quotes: RefCell::default(),
            changes: ChangeWatch::new(state),
            settle_debounce: None,
            placed_line_after: HashSet::new(),
            last_widgets: Vec::new(),
            _subs: Vec::new(),
        }
    }
}

/// Active reading-pace debounce in milliseconds (`riddle.svelte.ts:19`).
pub fn reading_pace_ms(cx: &App) -> u64 {
    let Some(models) = cx.try_global::<Models>() else {
        return PACE_REGULAR_MS;
    };
    match models.settings.read(cx).value().reading_pace {
        ReadingPace::Regular => PACE_REGULAR_MS,
        ReadingPace::Slow => PACE_SLOW_MS,
    }
}

/// Whether `just_my_words` is active in settings.
pub fn is_just_my_words(cx: &App) -> bool {
    cx.try_global::<Models>()
        .is_some_and(|m| m.settings.read(cx).value().just_my_words)
}

/// Whether the open note is in `ReadingMode::Thinks` (reading along enabled).
pub fn is_reading_along(cx: &App) -> bool {
    cx.try_global::<Models>()
        .and_then(|m| m.session.read(cx).scope().map(|s| s.note.read(cx).note.mode == ReadingMode::Thinks))
        .unwrap_or(false)
}

/// Whether marks mode is active (`question_placement == Marks` or no margin room).
pub fn is_marks_mode(cx: &App) -> bool {
    let Some(models) = cx.try_global::<Models>() else {
        return false;
    };
    let settings = models.settings.read(cx).value();
    models.layout.read(cx).use_marks(settings)
}

/// `MindNames` for the open note's active mind.
pub fn active_mind_names(cx: &App) -> MindNames {
    let name = cx
        .try_global::<Models>()
        .and_then(|models| {
            let scope = models.session.read(cx).scope()?;
            let rid = scope.note.read(cx).note.riddler_id.clone();
            models
                .library
                .read(cx)
                .minds
                .iter()
                .find(|m| m.id == rid)
                .map(|m| m.name.clone())
        })
        .unwrap_or_else(|| "Duragon".to_string());
    MindNames::new(&name)
}

/// Builds the `Origin::Quiet` transaction that opens an empty paragraph after a freshly arrived
/// inline answer's block (`riddle.svelte.ts:167-179`). Returns `None` if no change is needed.
pub fn line_after_answer_tx(state: &EditorState, quote_end: Pos, quote: &str, time_ms: u64) -> Option<Transaction> {
    let probe = Pos::new(quote_end.get().saturating_sub(1));
    let resolved = state.doc.resolve(probe).ok()?;
    if resolved.depth() == 0 {
        return None;
    }
    let start = resolved.before(1);
    let end = resolved.after(1);
    let top_idx = resolved.index(0);
    let block_node = resolved.node(1);
    let next_block = state.doc.children().get(top_idx + 1);

    let sel = state.selection;
    let block_text = duragon_editor::text::block_texts(&state.doc)
        .get(top_idx)
        .cloned()
        .unwrap_or_default();
    let resting = sel.is_empty(&state.doc)
        && sel.from(&state.doc).get() > start
        && sel.from(&state.doc).get() == end.saturating_sub(1)
        && block_text.trim() == quote.trim();

    let next_is_empty_para = next_block.is_some_and(|n| matches!(n.ty(), NodeType::Paragraph) && n.child_count() == 0);
    // Notice the editor doc always keeps a trailing empty paragraph, so if `next_block` is the final
    // empty paragraph and `block_node` is the last content block, `next_block` is already an empty
    // paragraph; if `next_block` is non-empty (or missing), insert a fresh empty paragraph after `end`.
    let _ = block_node;
    let needs_insert = next_block.is_none() || (resting && !next_is_empty_para);

    let mut tr = state.tr(Origin::Quiet, time_ms);
    if needs_insert {
        tr.insert(Pos::new(end), vec![Node::leaf(NodeType::Paragraph)]).ok()?;
    }
    if resting {
        tr.set_selection(Selection::cursor(Pos::new(end + 1)));
    }
    (tr.doc_changed() || tr.selection_set()).then_some(tr)
}

/// Computes document ranges of active reading-along thinking targets so they can be underlined.
pub fn reading_target_ranges(
    doc: &Node,
    threads: Option<&Entity<Threads>>,
    quotes: &RefCell<QuoteRanges>,
    cx: &App,
) -> Vec<Range<Pos>> {
    let Some(threads) = threads else {
        return Vec::new();
    };
    threads
        .read(cx)
        .thinking
        .iter()
        .filter(|e| matches!(e.task, AiTask::Read | AiTask::Answer | AiTask::Ask | AiTask::Visualize))
        .filter_map(|e| quotes.borrow_mut().find(doc, &e.target))
        .collect()
}

/// Computes `Decorations` for the current frame.
pub fn compute_decorations(
    state: &EditorState,
    find: &FindState,
    riddle: &RiddleState,
    sel_pin: Option<Range<Pos>>,
    cx: &App,
) -> Decorations {
    let (requests, open_thread, hover_thread, fresh_threads) = match &riddle.threads {
        Some(t) => {
            let r = t.read(cx);
            (
                r.anchor_requests(),
                r.open.clone(),
                r.hover.clone(),
                r.fresh_anchor_ids(cx),
            )
        }
        None => (Vec::new(), None, None, Vec::new()),
    };
    let reading_targets = reading_target_ranges(&state.doc, riddle.threads.as_ref(), &riddle.quotes, cx);
    Decorations::compute(&DecoInputs {
        state,
        find,
        anchors: &riddle.anchors,
        threads: &requests,
        open_thread: open_thread.as_deref(),
        hover_thread: hover_thread.as_deref(),
        fresh_threads: &fresh_threads,
        reading_targets: &reading_targets,
        marks_mode: is_marks_mode(cx),
        just_my_words: is_just_my_words(cx),
        sel_pin,
    })
}

/// Dispatches a `Reaction` to `Services::start_ai` / `Threads`.
pub fn run_reaction(note_id: &str, reaction: Reaction, threads: Option<&Entity<Threads>>, cx: &mut App) {
    match reaction {
        Reaction::CancelRead => {
            if let Some(t) = threads {
                t.update(cx, |th, cx| th.cancel_read(cx));
            } else {
                Services::start_ai(cx, AiJob::CancelRead { note_id: note_id.to_string() });
            }
        }
        Reaction::Answer { line, nth } => {
            Services::start_ai(
                cx,
                AiJob::Answer {
                    note_id: note_id.to_string(),
                    target: line,
                    nth,
                },
            );
        }
        Reaction::Read { target, nth } => {
            Services::start_ai(
                cx,
                AiJob::Read {
                    note_id: note_id.to_string(),
                    target,
                    nth,
                },
            );
        }
    }
}
