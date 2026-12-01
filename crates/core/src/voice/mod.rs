//! Speaking and listening: the `duragon-voice` helper's client, the listen models, and Speech Dispatcher.
mod client;
pub mod listen_models;
#[cfg(target_os = "linux")]
mod speechd;

pub use client::{ModelKind, ModelState, VoiceClient, VoiceOption, VoiceStatus};
