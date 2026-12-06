//! Core events into gpui: a channel the core writes to from any thread, a pump that reads it on the main thread, and
//! one exhaustive `route` that sends each event to its single owner.
use std::sync::Arc;

use duragon_core::events::{CoreEvent, Events};
use duragon_core::model::ThreadStatus;
use futures::channel::mpsc;
use futures::StreamExt;
use gpui_kit::App;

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

/// Each event has one owner. The open note's threads and chat own the note-scoped events, and they arrive with
/// `NoteScope` (E7, P7). Until a note's scope exists they have no owner to deliver to, so those arms only keep the
/// library's `hasOpenQuestion` current.
pub fn route(event: CoreEvent, cx: &mut App) {
    let models = Models::get(cx).clone();
    let open_scope = models.session.read(cx).scope().cloned();
    match event {
        CoreEvent::Thinking { note_id, task, .. } => {
            if let Some(scope) = open_scope.filter(|s| s.id == note_id) {
                scope.chat.update(cx, |chat, cx| chat.on_thinking(task, cx));
            }
        }
        CoreEvent::Quiet { .. } => {}
        CoreEvent::AiError { note_id, task, .. } => {
            if let Some(scope) = open_scope.filter(|s| s.id == note_id) {
                scope.chat.update(cx, |chat, cx| chat.on_error(task, cx));
            }
        }
        CoreEvent::Thread(thread) => {
            let (note, open) = (thread.note_id.clone(), thread.status == ThreadStatus::Open);
            models.library.update(cx, |library, cx| library.note_activity(&note, open, cx));
            if let Some(scope) = open_scope.filter(|s| s.id == note) {
                scope.chat.update(cx, |chat, cx| chat.refresh_thread_counts(cx));
            }
            models.voice.update(cx, |voice, cx| {
                for m in &thread.messages {
                    voice.auto_speak(&thread.note_id, &m.id, m.author, &m.text, cx);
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
