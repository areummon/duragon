//! Core events into gpui: a channel the core writes to from any thread, a pump that reads it on the main thread, and
//! one exhaustive `route` that sends each event to its single owner.
use std::sync::Arc;

use duragon_core::events::{CoreEvent, Events};
use duragon_core::model::{AiTask, ThreadStatus};
use futures::channel::mpsc;
use futures::StreamExt;
use gpui_kit::App;

use crate::services::Services;
use crate::state::Models;

pub struct GpuiEvents(mpsc::UnboundedSender<CoreEvent>);

impl Events for GpuiEvents {
    fn emit(&self, event: CoreEvent) {
        // The receiver only closes when the app is quitting.
        let _ = self.0.unbounded_send(event);
    }
}

pub fn channel() -> (Arc<dyn Events>, mpsc::UnboundedReceiver<CoreEvent>) {
    let (tx, rx) = mpsc::unbounded();
    (Arc::new(GpuiEvents(tx)), rx)
}

pub fn pump(mut rx: mpsc::UnboundedReceiver<CoreEvent>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Some(event) = rx.next().await {
            cx.update(|cx| route(event, cx));
        }
    })
    .detach();
}

/// Exhaustive router for `CoreEvent`. Note-scoped events go to the open `NoteScope` only when the note matches.
/// `CoreEvent::Thread` recomputes `library.note_activity` (`hasOpenQuestion`) across all threads of the note.
pub fn route(event: CoreEvent, cx: &mut App) {
    let models = Models::get(cx).clone();
    let open_scope = models.session.read(cx).scope().cloned();
    match event {
        CoreEvent::Thinking { note_id, target, task } => {
            if let Some(scope) = open_scope.filter(|s| s.id == note_id) {
                if task == AiTask::Chat {
                    scope.chat.update(cx, |chat, cx| chat.on_thinking(task, cx));
                } else {
                    scope.threads.update(cx, |threads, cx| {
                        threads.apply(CoreEvent::Thinking { note_id, target, task }, cx);
                    });
                }
            }
        }
        CoreEvent::Quiet { note_id, target } => {
            if let Some(scope) = open_scope.filter(|s| s.id == note_id) {
                scope.threads.update(cx, |threads, cx| {
                    threads.apply(CoreEvent::Quiet { note_id, target }, cx);
                });
            }
        }
        CoreEvent::AiError { note_id, task, message } => {
            eprintln!("duragon: ai error ({}): {message}", task.as_str());
            let toast_msg = format_ai_error(&message);
            models.toasts.update(cx, |toasts, cx| {
                toasts.show(toast_msg, None, cx);
            });
            if let Some(scope) = open_scope.filter(|s| s.id == note_id) {
                if task == AiTask::Chat {
                    scope.chat.update(cx, |chat, cx| chat.on_error(task, cx));
                } else {
                    scope.threads.update(cx, |threads, cx| {
                        threads.apply(CoreEvent::AiError { note_id, task, message }, cx);
                    });
                }
            }
        }
        CoreEvent::Thread(thread) => {
            let note_id = thread.note_id.clone();
            let speak_msgs: Vec<_> = thread
                .messages
                .iter()
                .map(|m| (m.id.clone(), m.author, m.text.clone()))
                .collect();
            if let Some(scope) = open_scope.filter(|s| s.id == note_id) {
                // `Threads::apply` merges the thread and recomputes `has_open_question` across all threads of the note.
                scope.threads.update(cx, |threads, cx| threads.apply(CoreEvent::Thread(thread), cx));
                scope.chat.update(cx, |chat, cx| chat.refresh_thread_counts(cx));
            } else {
                // Background note: recompute `has_open_question` from SQLite so resolving one thread never
                // clears the indicator when another thread on that note is still open (P2 F7).
                let id_for_db = note_id.clone();
                let task = Services::query(cx, move |s| {
                    let list = s.db.list_threads(&id_for_db)?;
                    Ok(list.iter().any(|t| t.status == ThreadStatus::Open))
                });
                let library = models.library.clone();
                let note_id_bg = note_id.clone();
                cx.spawn(async move |cx| {
                    if let Ok(has_open) = task.await {
                        cx.update(|cx| {
                            library.update(cx, |lib, cx| lib.note_activity(&note_id_bg, has_open, cx));
                        });
                    }
                })
                .detach();
            }
            models.voice.update(cx, |voice, cx| {
                for (mid, author, text) in &speak_msgs {
                    voice.auto_speak(&note_id, mid, *author, text, cx);
                }
            });
        }
        CoreEvent::Message(msg) => {
            if msg.thread_id.is_none() {
                if let Some(scope) = open_scope.filter(|s| s.id == msg.note_id) {
                    scope.chat.update(cx, |chat, cx| chat.on_message(msg, cx));
                }
            } else {
                models.voice.update(cx, |voice, cx| {
                    voice.auto_speak(&msg.note_id, &msg.id, msg.author, &msg.text, cx);
                });
                if let Some(scope) = open_scope.filter(|s| s.id == msg.note_id) {
                    scope.threads.update(cx, |threads, cx| threads.apply(CoreEvent::Message(msg), cx));
                }
            }
        }
        CoreEvent::ChatSummary { note_id, summary } => {
            if let Some(scope) = open_scope.filter(|s| s.id == note_id) {
                scope.chat.update(cx, |chat, cx| chat.on_summary(summary, cx));
            }
        }
        CoreEvent::AboutUpdated(about) => models.settings.update(cx, |s, cx| s.about_updated(about, cx)),
        CoreEvent::Voice(event) => models.voice.update(cx, |voice, cx| voice.apply(event, cx)),
    }
}

fn format_ai_error(message: &str) -> String {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return "Couldn’t reach the model.".to_string();
    }
    let single_line: String = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single_line.chars();
    let short: String = chars.by_ref().take(180).collect();
    if chars.next().is_some() {
        format!("Couldn’t reach the model: {short}…")
    } else {
        format!("Couldn’t reach the model: {short}")
    }
}
