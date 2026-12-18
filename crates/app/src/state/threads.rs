//! Per-note threads entity.
//!
//! Lives inside `NoteScope`: built when a note opens, dropped when switching notes.
//! Owns the note's threads, thinking/quiet states, open/hover selection, and timestamp-derived
//! freshness windows (`cx.background_executor().now()`).
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use duragon_core::events::CoreEvent;
use duragon_core::model::{AiTask, Author, DrawingState, Message, Thread, ThreadKind, ThreadStatus};
use duragon_editor::anchors::{AnchorKind, AnchorRequest, AnchorStatus};
use gpui_kit::{App, Context, EventEmitter};

use super::chat::{DRAW_FRESH_MS, INK_DRY_MS, INK_PAD_MS, INK_WORD_DUR_MS, INK_WORD_MS};
use super::Models;
use crate::services::{AiJob, Services};

/// New anchors fade their underline in for 900ms.
pub const ANCHOR_FRESH_MS: u64 = 900;
/// Reply threads that arrived within 4000ms get a quiet empty line opened below them.
pub const JUST_ARRIVED_MS: u64 = 4000;
/// A thread that just arrived gets the full tether for 2400ms.
pub const TETHER_NEW_MS: u64 = 2400;
/// A quiet mark lives for 2400ms; older entries are dropped on the next push.
pub const QUIET_MS: u64 = 2400;

const ASKING_TASKS: &[AiTask] = &[AiTask::Read, AiTask::Answer, AiTask::Ask, AiTask::Visualize];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThinkingEntry {
    pub id: u64,
    pub task: AiTask,
    pub target: String,
}

#[derive(Clone, Debug)]
pub struct QuietEntry {
    pub id: u64,
    pub target: String,
    pub at: Instant,
}

#[derive(Clone, Copy, Debug)]
struct FreshWindow {
    started: Instant,
    duration: Duration,
}

#[derive(Clone, Debug)]
pub enum ThreadsEvent {
    Arrived(String),
    MessageArrived(String),
    /// A read of `target` finished with nothing to say.
    Quiet(String),
    /// Emitted when a new `Author::Riddled` message arrives so `Voice::auto_speak` can read it aloud.
    RiddledMessage {
        note_id: String,
        message_id: String,
        text: String,
    },
    Changed,
}

impl EventEmitter<ThreadsEvent> for Threads {}

pub struct Threads {
    note_id: String,
    pub list: Vec<Thread>,
    pub thinking: Vec<ThinkingEntry>,
    pub replying: HashSet<String>,
    arrived: HashMap<String, Instant>,
    fresh_text: HashMap<String, FreshWindow>,
    fresh_draw: HashMap<String, FreshWindow>,
    pub open: Option<String>,
    pub hover: Option<String>,
    pub quiet: Vec<QuietEntry>,
    seq: u64,
    anchor_requests_cache: Arc<Vec<AnchorRequest>>,
    reply_counts_cache: Arc<HashMap<String, usize>>,
    has_open_question_kind: bool,
}

impl Threads {
    pub fn new(note_id: String, cx: &mut Context<Self>) -> Self {
        if let Some(models) = cx.try_global::<Models>() {
            let layers = models.layers.clone();
            cx.subscribe(&layers, |this, _, event: &super::LayersEvent, cx| {
                if let super::LayersEvent::Closed(super::Layer::ThreadFold(closed_id)) = event {
                    if this.open.as_deref() == Some(closed_id.as_str()) {
                        this.open = None;
                        cx.emit(ThreadsEvent::Changed);
                        cx.notify();
                    }
                }
            })
            .detach();
        }
        let id_for_db = note_id.clone();
        let load = Services::query(cx, move |s| s.db.list_threads(&id_for_db));
        cx.spawn(async move |this, cx| {
            if let Ok(loaded) = load.await {
                let _ = this.update(cx, |threads, cx| {
                    // Preserve any live threads that arrived before the initial DB load completed.
                    for t in loaded {
                        if !threads.list.iter().any(|existing| existing.id == t.id) {
                            threads.list.push(t);
                        }
                    }
                    threads.rebuild_caches();
                    threads.refresh_open_flag(cx);
                    cx.emit(ThreadsEvent::Changed);
                    cx.notify();
                });
            }
        })
        .detach();

        Self {
            note_id,
            list: Vec::new(),
            thinking: Vec::new(),
            replying: HashSet::new(),
            arrived: HashMap::new(),
            fresh_text: HashMap::new(),
            fresh_draw: HashMap::new(),
            open: None,
            hover: None,
            quiet: Vec::new(),
            seq: 0,
            anchor_requests_cache: Arc::new(Vec::new()),
            reply_counts_cache: Arc::new(HashMap::new()),
            has_open_question_kind: false,
        }
    }

    fn rebuild_caches(&mut self) {
        let mut anchors = Vec::new();
        let mut counts: HashMap<String, usize> = HashMap::new();
        let mut has_open_q = false;
        for t in &self.list {
            if t.kind == ThreadKind::Reply {
                *counts.entry(t.quote.clone()).or_insert(0) += 1;
            }
            if t.status == ThreadStatus::Open {
                if t.kind == ThreadKind::Question {
                    has_open_q = true;
                }
                anchors.push(AnchorRequest {
                    thread: Arc::from(t.id.as_str()),
                    quote: Arc::from(t.quote.as_str()),
                    context: Arc::from(t.context.as_str()),
                    kind: match t.kind {
                        ThreadKind::Question => AnchorKind::Question,
                        ThreadKind::Reply => AnchorKind::Reply,
                    },
                    status: AnchorStatus::Open,
                });
            }
        }
        self.anchor_requests_cache = Arc::new(anchors);
        self.reply_counts_cache = Arc::new(counts);
        self.has_open_question_kind = has_open_q;
    }

    pub fn has_open_question_thread(&self) -> bool {
        self.has_open_question_kind
    }

    pub fn note_id(&self) -> &str {
        &self.note_id
    }

    pub fn find(&self, id: &str) -> Option<&Thread> {
        self.list.iter().find(|t| t.id == id)
    }

    pub fn visible_threads(&self) -> Vec<&Thread> {
        self.list.iter().filter(|t| t.status == ThreadStatus::Open).collect()
    }

    pub fn open_count(&self) -> usize {
        self.list.iter().filter(|t| t.status == ThreadStatus::Open).count()
    }

    pub fn has_open_question(&self) -> bool {
        self.list.iter().any(|t| t.status == ThreadStatus::Open)
    }

    pub fn anchor_requests(&self) -> Arc<Vec<AnchorRequest>> {
        Arc::clone(&self.anchor_requests_cache)
    }

    pub fn fresh_anchor_ids(&self, cx: &App) -> Vec<Arc<str>> {
        let now = cx.background_executor().now();
        let window = Duration::from_millis(ANCHOR_FRESH_MS);
        self.list
            .iter()
            .filter(|t| t.status == ThreadStatus::Open)
            .filter(|t| self.arrived.get(&t.id).is_some_and(|at| now.saturating_duration_since(*at) < window))
            .map(|t| Arc::from(t.id.as_str()))
            .collect()
    }

    /// What an arrival shows is read from the clock at each draw, so a draw is owed as each window of it ends
    /// (a timer clears `arrivedId`).
    fn redraw_as_arrival_windows_end(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut waited = 0;
            for end in [ANCHOR_FRESH_MS, TETHER_NEW_MS, JUST_ARRIVED_MS] {
                cx.background_executor().timer(Duration::from_millis(end - waited)).await;
                waited = end;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn is_just_arrived(&self, thread_id: &str, cx: &App) -> bool {
        let Some(at) = self.arrived.get(thread_id) else {
            return false;
        };
        cx.background_executor().now().saturating_duration_since(*at) < Duration::from_millis(JUST_ARRIVED_MS)
    }

    /// The newest thread that arrived within `TETHER_NEW_MS` (2400ms), for the unasked arrival tether.
    pub fn latest_arrived_id(&self, cx: &App) -> Option<String> {
        let now = cx.background_executor().now();
        let win = Duration::from_millis(TETHER_NEW_MS);
        self.arrived
            .iter()
            .filter(|(_, at)| now.saturating_duration_since(**at) < win)
            .max_by_key(|(_, at)| **at)
            .map(|(id, _)| id.clone())
    }

    /// Formats a thread's conversation as plain text for Copy.
    pub fn thread_text(thread: &Thread, mind_name: &str) -> String {
        thread
            .messages
            .iter()
            .map(|m| {
                let who = match m.author {
                    Author::You => "You",
                    Author::Riddled => mind_name,
                };
                format!("{who}: {}", m.text)
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// Turns a thread into a new note in SQLite, upserts it into `Library`, and opens it.
    pub fn make_note(&mut self, id: String, cx: &mut Context<Self>) {
        let task = Services::query(cx, move |s| s.db.thread_to_note(&id));
        cx.spawn(async move |_, cx| {
            if let Ok(note) = task.await {
                let meta = note.meta.clone();
                let open_id = note.meta.id.clone();
                cx.update(|cx| {
                    let models = Models::cloned(cx);
                    models.library.update(cx, |lib, cx| lib.upsert(meta, cx));
                    models.session.update(cx, |s, cx| s.open_note(open_id, cx));
                });
            }
        })
        .detach();
    }

    /// Opens or folds a thread and keeps `Layers` (`Layer::ThreadFold`) in sync for Escape handling.
    pub fn open_thread_in(&mut self, id: Option<String>, window: &mut gpui_kit::Window, cx: &mut Context<Self>) {
        self.open_thread(id.clone(), cx);
        if cx.try_global::<Models>().is_none() {
            return;
        }
        let layers = Models::cloned(cx).layers;
        layers.update(cx, |l, cx| {
            // Only close ThreadFold entries for *other* threads so a stale entry for `id`
            // (e.g. left behind after `move_to_margin` or `collapse_on_type`) cannot emit
            // `LayersEvent::Closed(ThreadFold(id))` and immediately wipe `self.open` back to `None`.
            l.close(
                |layer| matches!(layer, super::Layer::ThreadFold(existing) if Some(existing.as_str()) != id.as_deref()),
                window,
                cx,
            );
            if let Some(tid) = id {
                if !l.is_open(&super::Layer::ThreadFold(tid.clone())) {
                    l.open(super::Layer::ThreadFold(tid), window, cx);
                }
            }
        });
    }

    /// Seeds a thread directly in memory (used by parity states and headless tests).
    pub fn seed_thread(&mut self, thread: Thread, mark_arrived: bool, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if let Some(i) = self.list.iter().position(|t| t.id == thread.id) {
            self.list[i] = thread;
        } else {
            if mark_arrived {
                self.arrived.insert(thread.id.clone(), now);
                self.redraw_as_arrival_windows_end(cx);
            }
            self.list.push(thread);
        }
        self.rebuild_caches();
        self.refresh_open_flag(cx);
        cx.emit(ThreadsEvent::Changed);
        cx.notify();
    }

    /// Seeds an active thinking entry directly (used by `reading-pencil` & `inline-answer-thinking` parity states).
    pub fn seed_thinking(&mut self, task: AiTask, target: String, cx: &mut Context<Self>) {
        self.seq += 1;
        self.thinking.push(ThinkingEntry { id: self.seq, task, target });
        cx.emit(ThreadsEvent::Changed);
        cx.notify();
    }

    pub fn is_text_fresh(&self, message_id: &str, cx: &App) -> bool {
        let Some(win) = self.fresh_text.get(message_id) else {
            return false;
        };
        cx.background_executor().now().saturating_duration_since(win.started) < win.duration
    }

    pub fn text_fresh_elapsed_ms(&self, message_id: &str, cx: &App) -> Option<f32> {
        let win = self.fresh_text.get(message_id)?;
        let elapsed = cx.background_executor().now().saturating_duration_since(win.started);
        (elapsed < win.duration).then_some(elapsed.as_secs_f32() * 1000.0)
    }

    pub fn is_drawing_fresh(&self, message_id: &str, cx: &App) -> bool {
        let Some(win) = self.fresh_draw.get(message_id) else {
            return false;
        };
        cx.background_executor().now().saturating_duration_since(win.started) < win.duration
    }

    pub fn reply_counts_by_quote(&self) -> Arc<HashMap<String, usize>> {
        Arc::clone(&self.reply_counts_cache)
    }

    pub fn open_thread(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.open != id {
            self.open = id;
            cx.emit(ThreadsEvent::Changed);
            cx.notify();
        }
    }

    pub fn set_hover(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.hover != id {
            self.hover = id;
            cx.notify();
        }
    }

    /// Typing in the editor folds an open thread unless it is pinned.
    pub fn collapse_on_type(&mut self, cx: &mut Context<Self>) {
        let should_close = self
            .open
            .as_deref()
            .and_then(|id| self.find(id))
            .is_some_and(|t| !t.pinned);
        if should_close {
            if let Some(id) = self.open.take() {
                Self::drop_layers(cx, |l| matches!(l, super::Layer::ThreadFold(f) if *f == id));
            }
            cx.emit(ThreadsEvent::Changed);
            cx.notify();
        }
    }

    pub fn set_status(&mut self, id: String, status: ThreadStatus, cx: &mut Context<Self>) {
        let Some(t) = self.list.iter_mut().find(|t| t.id == id) else {
            return;
        };
        t.status = status;
        if self.open.as_deref() == Some(id.as_str()) {
            self.open = None;
        }
        Self::drop_layers(cx, |l| is_layer_of(l, Some(&id)));
        self.rebuild_caches();
        self.refresh_open_flag(cx);
        cx.emit(ThreadsEvent::Changed);
        cx.notify();

        Services::query(cx, move |s| s.db.set_thread_status(&id, status)).detach();
    }

    pub fn toggle_pin(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(t) = self.list.iter_mut().find(|t| t.id == id) else {
            return;
        };
        t.pinned = !t.pinned;
        let pinned = t.pinned;
        cx.notify();

        Services::query(cx, move |s| s.db.set_thread_pinned(&id, pinned)).detach();
    }

    pub fn move_to_margin(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(t) = self.list.iter_mut().find(|t| t.id == id) else {
            return;
        };
        t.kind = ThreadKind::Question;
        if self.open.as_deref() == Some(id.as_str()) {
            self.open = None;
        }
        Self::drop_layers(cx, |l| is_layer_of(l, Some(&id)));
        self.rebuild_caches();
        cx.emit(ThreadsEvent::Changed);
        cx.notify();

        Services::query(cx, move |s| s.db.set_thread_kind(&id, ThreadKind::Question)).detach();
    }

    /// Moves a thread to the margin and removes any open `Layer::ThreadFold` entry for it.
    pub fn move_to_margin_in(&mut self, id: String, window: &mut gpui_kit::Window, cx: &mut Context<Self>) {
        self.move_to_margin(id.clone(), cx);
        if cx.try_global::<Models>().is_some() {
            Models::cloned(cx).layers.update(cx, |l, cx| {
                l.close(|layer| matches!(layer, super::Layer::ThreadFold(tid) if tid == &id), window, cx);
            });
        }
    }

    pub fn reply(&mut self, id: String, text: String, cx: &mut Context<Self>) {
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let Some(t) = self.list.iter_mut().find(|t| t.id == id) else {
            return;
        };
        self.seq += 1;
        let local_id = format!("local-{}", self.seq);
        let now_ms = crate::views::time_fmt::now_ms();
        t.messages.push(Message {
            id: local_id,
            note_id: t.note_id.clone(),
            thread_id: Some(id.clone()),
            author: Author::You,
            text: trimmed.clone(),
            drawing: DrawingState::None,
            svg: None,
            sources: Vec::new(),
            symbols: Vec::new(),
            trimmed: false,
            created_at: now_ms,
        });
        self.replying.insert(id.clone());
        cx.notify();

        let flushed = cx
            .try_global::<Models>()
            .cloned()
            .map(|m| m.session.update(cx, |s, cx| s.flush_open_editor(cx)));
        if let Some(f) = flushed {
            cx.spawn(async move |_, cx| {
                let _ = f.await;
                cx.update(|cx| Services::start_ai(cx, AiJob::Reply { thread_id: id, text: trimmed }));
            })
            .detach();
        } else {
            Services::start_ai(cx, AiJob::Reply { thread_id: id, text: trimmed });
        }
    }

    pub fn ask_selection(&mut self, target: String, question: Option<String>, nth: usize, cx: &mut Context<Self>) {
        let q = question.and_then(|s| {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        });
        Services::start_ai(cx, AiJob::Ask { note_id: self.note_id.clone(), target, question: q, nth });
    }

    pub fn visualize(&mut self, target: String, cx: &mut Context<Self>) {
        Services::start_ai(cx, AiJob::Visualize { note_id: self.note_id.clone(), target });
    }

    pub fn cancel_read(&mut self, cx: &mut Context<Self>) {
        let before = self.thinking.len();
        self.thinking.retain(|t| t.task != AiTask::Read);
        if self.thinking.len() != before {
            cx.notify();
        }
        Services::start_ai(cx, AiJob::CancelRead { note_id: self.note_id.clone() });
    }

    /// Closes thread layers without a window; focus is left to the surface that replaces them.
    pub fn drop_layers(cx: &mut Context<Self>, pred: impl Fn(&super::Layer) -> bool) {
        if cx.try_global::<Models>().is_some() {
            Models::cloned(cx).layers.update(cx, |l, cx| {
                l.drop_where(pred, cx);
            });
        }
    }

    /// Applies a `CoreEvent` routed to this note's `Threads` entity.
    pub fn apply(&mut self, event: CoreEvent, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        match event {
            CoreEvent::Thinking { note_id, target, task } => {
                if note_id != self.note_id || task == AiTask::Chat {
                    return;
                }
                self.seq += 1;
                self.thinking.push(ThinkingEntry { id: self.seq, task, target });
                cx.emit(ThreadsEvent::Changed);
                cx.notify();
            }
            CoreEvent::Thread(thread) => {
                if thread.note_id != self.note_id {
                    return;
                }
                let thread_id = thread.id.clone();
                let mut new_riddled: Vec<(String, String)> = Vec::new();
                if let Some(i) = self.list.iter().position(|x| x.id == thread.id) {
                    let prev_msgs = self.list[i].messages.clone();
                    for m in &thread.messages {
                        let before = prev_msgs.iter().find(|x| x.id == m.id);
                        if before.is_none() && m.author == Author::Riddled {
                            new_riddled.push((m.id.clone(), m.text.clone()));
                        }
                        self.note_message(m, before, now);
                    }
                    self.list[i] = thread;
                } else {
                    for m in &thread.messages {
                        if m.author == Author::Riddled {
                            new_riddled.push((m.id.clone(), m.text.clone()));
                        }
                        self.note_message(m, None, now);
                    }
                    self.arrived.insert(thread.id.clone(), now);
                    self.redraw_as_arrival_windows_end(cx);
                    self.list.push(thread);
                }
                self.drop_thinking(|t| ASKING_TASKS.contains(&t.task));
                self.rebuild_caches();
                self.refresh_open_flag(cx);
                cx.emit(ThreadsEvent::Arrived(thread_id));
                for (message_id, text) in new_riddled {
                    cx.emit(ThreadsEvent::RiddledMessage {
                        note_id: self.note_id.clone(),
                        message_id,
                        text,
                    });
                }
                cx.notify();
            }
            CoreEvent::Message(msg) => {
                if msg.note_id != self.note_id {
                    return;
                }
                let Some(tid) = msg.thread_id.clone() else {
                    return;
                };
                let Some(idx) = self.list.iter().position(|t| t.id == tid) else {
                    return;
                };
                let before = self.list[idx].messages.iter().find(|x| x.id == msg.id).cloned();
                let is_riddled = msg.author == Author::Riddled;
                let msg_id = msg.id.clone();
                let msg_text = msg.text.clone();
                let is_new_riddled = is_riddled && before.is_none();
                self.note_message(&msg, before.as_ref(), now);
                merge_message(&mut self.list[idx], msg);
                if is_riddled {
                    self.replying.remove(&tid);
                    self.drop_thinking(|t| t.task == AiTask::Reply);
                }
                cx.emit(ThreadsEvent::MessageArrived(msg_id.clone()));
                if is_new_riddled {
                    cx.emit(ThreadsEvent::RiddledMessage {
                        note_id: self.note_id.clone(),
                        message_id: msg_id,
                        text: msg_text,
                    });
                }
                cx.notify();
            }
            CoreEvent::Quiet { note_id, target } => {
                if note_id != self.note_id {
                    return;
                }
                self.drop_thinking(|t| t.target == target);
                self.seq += 1;
                cx.emit(ThreadsEvent::Quiet(target.clone()));
                self.quiet.retain(|q| now.saturating_duration_since(q.at) < Duration::from_millis(QUIET_MS));
                self.quiet.push(QuietEntry { id: self.seq, target, at: now });
                cx.emit(ThreadsEvent::Changed);
                cx.notify();
            }
            CoreEvent::AiError { note_id, task, .. } => {
                if note_id != self.note_id || task == AiTask::Chat {
                    return;
                }
                self.drop_thinking(|t| t.task == task);
                if task == AiTask::Reply {
                    self.replying.clear();
                }
                cx.emit(ThreadsEvent::Changed);
                cx.notify();
            }
            CoreEvent::ChatSummary { .. } | CoreEvent::AboutUpdated(_) | CoreEvent::Voice(_) => {}
        }
    }

    fn note_message(&mut self, m: &Message, before: Option<&Message>, now: Instant) {
        if m.author != Author::Riddled {
            return;
        }
        if before.is_none() {
            let words = m.text.split_whitespace().count() as u64;
            let ink_ms = INK_DRY_MS.max(words.saturating_mul(INK_WORD_MS) + INK_WORD_DUR_MS) + INK_PAD_MS;
            self.fresh_text.insert(m.id.clone(), FreshWindow { started: now, duration: Duration::from_millis(ink_ms) });
        }
        if m.drawing == DrawingState::Done && before.is_none_or(|b| b.drawing != DrawingState::Done) {
            self.fresh_draw.insert(m.id.clone(), FreshWindow { started: now, duration: Duration::from_millis(DRAW_FRESH_MS) });
        }
    }

    fn drop_thinking(&mut self, pred: impl Fn(&ThinkingEntry) -> bool) {
        if let Some(i) = self.thinking.iter().position(pred) {
            self.thinking.remove(i);
        }
    }

    fn refresh_open_flag(&self, cx: &mut Context<Self>) {
        if cx.try_global::<Models>().is_none() {
            return;
        }
        let has_open = self.has_open_question();
        let note_id = self.note_id.clone();
        Models::cloned(cx).library.update(cx, |lib, cx| {
            lib.note_activity(&note_id, has_open, cx);
        });
    }
}

/// A fold or full-screen layer of `id`, or of any thread when `id` is `None`.
pub fn is_layer_of(layer: &super::Layer, id: Option<&str>) -> bool {
    use super::{Layer, Modal};
    match layer {
        Layer::ThreadFold(t) | Layer::Modal(Modal::ThreadFull(t)) => id.is_none_or(|id| id == t),
        _ => false,
    }
}

fn merge_message(thread: &mut Thread, msg: Message) {
    let pos = thread.messages.iter().position(|x| {
        x.id == msg.id || (x.id.starts_with("local-") && x.author == msg.author && x.text == msg.text)
    });
    if let Some(i) = pos {
        thread.messages[i] = msg;
    } else {
        thread.messages.push(msg);
    }
}
