//! Speaking and listening: the `duragon-voice` helper's client, the listen models, and Speech Dispatcher.
pub mod client;
pub mod listen_models;
#[cfg(target_os = "linux")]
pub mod speechd;

pub use client::*;
