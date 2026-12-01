//! Every fact the core pushes to the UI, typed at the source so no layer parses `(name, Value)` pairs.
use serde::Serialize;
use serde_json::{json, Value};

use crate::model::{AiTask, Message, Thread};
use crate::voice::VoiceStatus;

#[derive(Debug, Clone)]
pub enum CoreEvent {
    Thinking { note_id: String, target: String, task: AiTask },
    /// A new thread.
    Thread(Thread),
    /// A message in a thread or the chat, including a drawing that finished or failed.
    Message(Message),
    /// A read that had nothing to add.
    Quiet { note_id: String, target: String },
    AiError { note_id: String, task: AiTask, message: String },
    AboutUpdated(String),
    ChatSummary { note_id: String, summary: String },
    Voice(VoiceEvent),
}

#[derive(Debug, Clone)]
pub enum VoiceEvent {
    Status(VoiceStatus),
    /// Microphone level 0..1, about 20 Hz.
    Level(f32),
    Transcript { text: String, is_final: bool },
    Speaking { message_id: Option<String>, playing: bool },
}

/// Where the core's events go.
pub trait Events: Send + Sync {
    fn emit(&self, event: CoreEvent);
}

impl CoreEvent {
    /// The event as the webview hears it. Dies with the Svelte frontend.
    pub fn wire(&self) -> (&'static str, Value) {
        match self {
            Self::Thinking { note_id, target, task } => {
                ("ai:thinking", json!({ "noteId": note_id, "target": target, "task": task.as_str() }))
            }
            Self::Thread(t) => ("ai:thread", to_json(t)),
            Self::Message(m) => ("ai:message", to_json(m)),
            Self::Quiet { note_id, target } => ("ai:quiet", json!({ "noteId": note_id, "target": target })),
            Self::AiError { note_id, task, message } => {
                ("ai:error", json!({ "noteId": note_id, "task": task.as_str(), "message": message }))
            }
            Self::AboutUpdated(about) => ("about:updated", json!(about)),
            Self::ChatSummary { note_id, summary } => ("chat:summary", json!({ "noteId": note_id, "summary": summary })),
            Self::Voice(VoiceEvent::Status(s)) => ("voice:status", to_json(s)),
            Self::Voice(VoiceEvent::Level(level)) => ("voice:level", json!(level)),
            Self::Voice(VoiceEvent::Transcript { text, is_final }) => {
                ("voice:transcript", json!({ "text": text, "final": is_final }))
            }
            Self::Voice(VoiceEvent::Speaking { message_id, playing }) => {
                ("voice:speaking", json!({ "messageId": message_id, "playing": playing }))
            }
        }
    }
}

fn to_json<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}
