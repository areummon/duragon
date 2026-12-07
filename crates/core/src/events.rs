//! Every fact the core pushes to the UI, typed at the source.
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
