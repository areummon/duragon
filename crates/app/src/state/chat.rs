//! Per-note chat state (`src/lib/state/chat.svelte.ts`, spec 5.6, design 3.3).
//!
//! Lives inside `NoteScope`: built when a note opens, dropped when switching notes.
//! Freshness is derived from timestamps (`cx.background_executor().now()`) rather than toggled by timers,
//! so the test clock in `HeadlessAppContext` advances fresh windows deterministically.
use std::collections::HashMap;
use std::time::{Duration, Instant};

use duragon_core::model::{AiTask, Author, DrawingState, Message, ThreadStatus};
use gpui_kit::{App, Context, EventEmitter, Task};

use crate::services::Services;

/// Cross-entity events emitted by `Chat` (e.g. for `Voice` auto-read).
#[derive(Clone, Debug)]
pub enum ChatEvent {
    MessageArrived(Message),
}

impl EventEmitter<ChatEvent> for Chat {}

pub const INK_DRY_MS: u64 = 3400;
pub const INK_WORD_MS: u64 = 19;
pub const INK_WORD_DUR_MS: u64 = 640;
pub const INK_PAD_MS: u64 = 200;
pub const DRAW_FRESH_MS: u64 = 8000;
pub const USER_FRESH_MS: u64 = 1000;

#[derive(Clone, Copy, Debug)]
struct FreshWindow {
    started: Instant,
    duration: Duration,
}

pub struct Chat {
    note_id: String,
    messages: Vec<Message>,
    summary: String,
    waiting: bool,
    pinned: bool,
    fresh: HashMap<String, FreshWindow>,
    local_seq: u64,
    thread_counts: (usize, usize),
}

impl Chat {
    /// Creates the per-note `Chat` entity and starts loading its persisted messages, summary, and thread counts.
    pub fn new(note_id: String, pinned: bool, cx: &mut Context<Self>) -> Self {
        let id_for_db = note_id.clone();
        let load = Services::query(cx, move |s| {
            let messages = s.db.list_chat(&id_for_db)?;
            let summary = s.db.get_chat_summary(&id_for_db)?.text;
            let threads = s.db.list_threads(&id_for_db)?;
            let total = threads.len();
            let open = threads.iter().filter(|t| t.status == ThreadStatus::Open).count();
            Ok((messages, summary, (total, open)))
        });
        cx.spawn(async move |this, cx| {
            if let Ok((messages, summary, counts)) = load.await {
                let _ = this.update(cx, |chat, cx| {
                    // Only apply if no messages were already pushed optimistically/seeded while loading.
                    if chat.messages.is_empty() {
                        chat.messages = messages;
                    }
                    if chat.summary.is_empty() {
                        chat.summary = summary;
                    }
                    chat.thread_counts = counts;
                    cx.notify();
                });
            }
        })
        .detach();

        Self {
            note_id,
            messages: Vec::new(),
            summary: String::new(),
            waiting: false,
            pinned,
            fresh: HashMap::new(),
            local_seq: 0,
            thread_counts: (0, 0),
        }
    }

    pub fn note_id(&self) -> &str {
        &self.note_id
    }

    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    pub fn summary(&self) -> &str {
        &self.summary
    }

    pub fn waiting(&self) -> bool {
        self.waiting
    }

    pub fn pinned(&self) -> bool {
        self.pinned
    }

    pub fn set_pinned(&mut self, pinned: bool, cx: &mut Context<Self>) {
        if self.pinned != pinned {
            self.pinned = pinned;
            cx.notify();
        }
    }

    pub fn toggle_pinned(&mut self, cx: &mut Context<Self>) {
        self.pinned = !self.pinned;
        cx.notify();
    }

    pub fn thread_counts(&self) -> (usize, usize) {
        self.thread_counts
    }

    pub fn refresh_thread_counts(&mut self, cx: &mut Context<Self>) {
        let note_id = self.note_id.clone();
        let task = Services::query(cx, move |s| {
            let threads = s.db.list_threads(&note_id)?;
            let total = threads.len();
            let open = threads.iter().filter(|t| t.status == ThreadStatus::Open).count();
            Ok((total, open))
        });
        cx.spawn(async move |this, cx| {
            if let Ok(counts) = task.await {
                let _ = this.update(cx, |chat, cx| {
                    if chat.thread_counts != counts {
                        chat.thread_counts = counts;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn mark_fresh(&mut self, key: String, duration: Duration, cx: &App) {
        let started = cx.background_executor().now();
        self.fresh.insert(key, FreshWindow { started, duration });
    }

    /// Whether `key` is still inside its timestamp-derived fresh window.
    pub fn is_fresh(&self, key: &str, cx: &App) -> bool {
        let Some(win) = self.fresh.get(key) else {
            return false;
        };
        let now = cx.background_executor().now();
        now.saturating_duration_since(win.started) < win.duration
    }

    /// Elapsed milliseconds since `key` arrived, if still within its fresh window.
    pub fn fresh_elapsed_ms(&self, key: &str, cx: &App) -> Option<f32> {
        let win = self.fresh.get(key)?;
        let elapsed = cx.background_executor().now().saturating_duration_since(win.started);
        (elapsed < win.duration).then_some(elapsed.as_secs_f32() * 1000.0)
    }

    /// Whether a message's drawing is still in its fresh auto-play window.
    pub fn is_drawing_fresh(&self, message_id: &str, cx: &App) -> bool {
        self.is_fresh(&format!("d{message_id}"), cx)
    }

    /// Sends a user chat message optimistically and launches `Ai::chat` on the tokio runtime.
    pub fn send(&mut self, text: String, near: String, cx: &mut Context<Self>) {
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.local_seq += 1;
        let id = format!("local-{}", self.local_seq);
        let now_ms = crate::views::time_fmt::now_ms();
        self.messages.push(Message {
            id: id.clone(),
            note_id: self.note_id.clone(),
            thread_id: None,
            author: Author::You,
            text: trimmed.clone(),
            drawing: DrawingState::None,
            svg: None,
            sources: Vec::new(),
            symbols: Vec::new(),
            trimmed: false,
            created_at: now_ms,
        });
        self.mark_fresh(id, Duration::from_millis(USER_FRESH_MS), cx);
        self.waiting = true;
        cx.notify();

        let note_id = self.note_id.clone();
        let flushed = cx
            .try_global::<super::Models>()
            .cloned()
            .map(|m| m.session.update(cx, |s, cx| s.flush_open_editor(cx)));
        cx.spawn(async move |this, cx| {
            if let Some(f) = flushed {
                let _ = f.await;
            }
            let task = cx.update(|cx| {
                Services::run_async(cx, move |s| {
                    Box::pin(async move { s.ai.chat(&note_id, &trimmed, &near).await })
                })
            });
            if let Err(err) = task.await {
                let msg = format!("{err}");
                eprintln!("duragon: chat task error: {msg}");
                let _ = this.update(cx, |chat, cx| {
                    chat.waiting = false;
                    cx.notify();
                });
                cx.update(|cx| {
                    if let Some(models) = cx.try_global::<super::Models>().cloned() {
                        models.toasts.update(cx, |t, cx| {
                            t.show(format!("Couldn’t reach the model: {msg}"), None, cx);
                        });
                    }
                });
            }
        })
        .detach();
    }

    /// Clears chat messages and summary locally and in SQLite (cancelling any in-flight chat task).
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.messages.clear();
        self.summary.clear();
        self.fresh.clear();
        self.waiting = false;
        cx.notify();

        let note_id = self.note_id.clone();
        Services::query(cx, move |s| s.ai.clear_chat(&note_id)).detach();
    }

    /// Optimistically saves an edited chat summary using compare-and-swap on `base`.
    /// Returns `true` if saved, `false` if the summary moved on in the background.
    pub fn save_summary(&mut self, base: String, text: String, cx: &mut Context<Self>) -> Task<bool> {
        let note_id = self.note_id.clone();
        let text_for_db = text.clone();
        let task = Services::query(cx, move |s| s.db.edit_chat_summary(&note_id, &base, &text_for_db));
        cx.spawn(async move |this, cx| {
            let saved = matches!(task.await, Ok(true));
            if saved {
                let _ = this.update(cx, |chat, cx| {
                    chat.summary = text;
                    cx.notify();
                });
            }
            saved
        })
    }

    /// Handles `CoreEvent::Message` for this note's chat (`thread_id.is_none()`).
    pub fn on_message(&mut self, msg: Message, cx: &mut Context<Self>) {
        if msg.note_id != self.note_id || msg.thread_id.is_some() {
            return;
        }
        let existing = self.messages.iter().position(|x| {
            x.id == msg.id
                || (x.id.starts_with("local-") && x.author == msg.author && x.text == msg.text)
        });
        let is_riddled = msg.author == Author::Riddled;
        let arrived = is_riddled.then(|| msg.clone());
        if let Some(i) = existing {
            if is_riddled && msg.drawing == DrawingState::Done && self.messages[i].drawing != DrawingState::Done {
                self.mark_fresh(format!("d{}", msg.id), Duration::from_millis(DRAW_FRESH_MS), cx);
            }
            self.messages[i] = msg;
        } else {
            let id = msg.id.clone();
            let word_count = msg.text.split_whitespace().count() as u64;
            let drawing_done = msg.drawing == DrawingState::Done;
            self.messages.push(msg);
            if is_riddled {
                let ink_ms = INK_DRY_MS.max(word_count.saturating_mul(INK_WORD_MS) + INK_WORD_DUR_MS) + INK_PAD_MS;
                self.mark_fresh(id.clone(), Duration::from_millis(ink_ms), cx);
            }
            if drawing_done {
                self.mark_fresh(format!("d{id}"), Duration::from_millis(DRAW_FRESH_MS), cx);
            }
        }
        if is_riddled {
            self.waiting = false;
        }
        if let Some(m) = arrived {
            cx.emit(ChatEvent::MessageArrived(m));
        }
        cx.notify();
    }

    pub fn on_summary(&mut self, summary: String, cx: &mut Context<Self>) {
        self.summary = summary;
        cx.notify();
    }

    pub fn on_thinking(&mut self, task: AiTask, cx: &mut Context<Self>) {
        if task == AiTask::Chat {
            self.waiting = true;
            cx.notify();
        }
    }

    pub fn on_error(&mut self, task: AiTask, cx: &mut Context<Self>) {
        if task == AiTask::Chat {
            self.waiting = false;
            cx.notify();
        }
    }

    pub fn chat_as_text(&self, mind_name: &str) -> String {
        self.messages
            .iter()
            .map(|m| {
                let who = if m.author == Author::You { "You" } else { mind_name };
                format!("{who}: {}", m.text)
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// Directly seeds messages, summary, and waiting state (used by parity states and tests).
    pub fn seed(&mut self, messages: Vec<Message>, summary: String, waiting: bool, cx: &mut Context<Self>) {
        self.messages = messages;
        self.summary = summary;
        self.waiting = waiting;
        self.fresh.clear();
        cx.notify();
    }
}
