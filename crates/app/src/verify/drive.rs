//! The commands the headless harness and the socket driver both speak.
use gpui_kit::{App, Keystroke, Window};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::snapshot::snapshot;
use super::test_id::TestId;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum DriveCommand {
    Snapshot,
    Action { name: String, data: Option<Value> },
    /// Space-separated keystrokes in gpui's syntax, such as `ctrl-k enter`.
    Keys(String),
    Type(String),
    Click(TestId),
    Hover(TestId),
    /// Polled by the caller until it holds. Predicates: `ready`.
    Wait { predicate: String, timeout_ms: u64 },
    /// Moves the harness's test clock. The live app has no clock to move.
    Advance { ms: u64 },
}

/// Runs a command that acts at once. `Wait` and `Advance` belong to the caller, who owns time.
pub fn execute(cmd: &DriveCommand, window: &mut Window, cx: &mut App) -> Value {
    match cmd {
        DriveCommand::Snapshot => serde_json::to_value(snapshot(cx)).unwrap_or(Value::Null),
        DriveCommand::Keys(keys) => {
            let mut sent = 0;
            for word in keys.split_whitespace() {
                match Keystroke::parse_with_os(word, host_os()) {
                    Ok(k) => {
                        window.dispatch_keystroke(k, cx);
                        sent += 1;
                    }
                    Err(e) => return json!({ "error": format!("bad keystroke {word:?}: {e:?}") }),
                }
            }
            json!({ "sent": sent })
        }
        DriveCommand::Type(text) => {
            for ch in text.chars() {
                let mut k = Keystroke::parse_with_os(&ch.to_string(), host_os())
                    .unwrap_or_else(|_| Keystroke::parse_with_os("space", host_os()).unwrap());
                k.key_char = Some(ch.to_string());
                window.dispatch_keystroke(k, cx);
            }
            json!({ "sent": text.chars().count() })
        }
        DriveCommand::Action { .. } | DriveCommand::Click(_) | DriveCommand::Hover(_) => {
            json!({ "error": "there is nothing to act on yet: the screens arrive with the shell" })
        }
        DriveCommand::Wait { .. } | DriveCommand::Advance { .. } => json!({ "error": "the caller runs this command" }),
    }
}

/// Whether a `Wait` predicate holds. Unknown predicates are an error so a typo cannot wait forever.
pub fn holds(predicate: &str, cx: &App) -> Result<bool, String> {
    match predicate {
        "ready" => Ok(snapshot(cx).ready),
        other => Err(format!("unknown predicate {other:?}")),
    }
}

fn host_os() -> gpui_kit::OperatingSystem {
    if cfg!(target_os = "macos") {
        gpui_kit::OperatingSystem::Mac
    } else if cfg!(windows) {
        gpui_kit::OperatingSystem::Windows
    } else {
        gpui_kit::OperatingSystem::Linux
    }
}
