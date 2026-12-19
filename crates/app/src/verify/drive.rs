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
        DriveCommand::Action { name, data } => action(name, data.as_ref(), cx),
        DriveCommand::Click(_) | DriveCommand::Hover(_) => {
            json!({ "error": "there is nothing to act on yet: the screens arrive with the shell" })
        }
        DriveCommand::Wait { .. } | DriveCommand::Advance { .. } => json!({ "error": "the caller runs this command" }),
    }
}

/// Actions that reach a screen directly: `open_note {id}` switches the open note in `Session`,
/// `scroll_note {y}` and `scroll_code {index, x}` scroll the active `NoteEditor`, and `insert_image_file {path}` stores
/// the file as an attachment and inserts it at the caret.
fn action(name: &str, data: Option<&Value>, cx: &mut App) -> Value {
    match name {
        "open_note" => match data.and_then(|d| d["id"].as_str()) {
            Some(id) => {
                crate::state::Models::cloned(cx).session.update(cx, |s, cx| s.open_note(id.to_string(), cx));
                json!({ "opening": id })
            }
            None => json!({ "error": "open_note needs {\"id\": \"...\"}" }),
        },
        "scroll_note" => {
            let y = data.and_then(|d| d["y"].as_f64()).unwrap_or(0.0) as f32;
            match cx.try_global::<crate::editor::open::ActiveNote>().and_then(|a| a.0.clone()) {
                Some((_, view)) => {
                    view.update(cx, |v, cx| v.set_scroll_y(y, cx));
                    json!({ "scroll_y": y })
                }
                None => json!({ "error": "no note is open" }),
            }
        }
        "scroll_code" => {
            let index = data.and_then(|d| d["index"].as_u64()).unwrap_or(0) as usize;
            let x = data.and_then(|d| d["x"].as_f64()).unwrap_or(0.0) as f32;
            match cx.try_global::<crate::editor::open::ActiveNote>().and_then(|a| a.0.clone()) {
                Some((_, view)) => {
                    let ok = view.update(cx, |v, cx| v.scroll_code(index, x, cx));
                    json!({ "scrolled": ok, "index": index, "x": x })
                }
                None => json!({ "error": "no note is open" }),
            }
        }
        "insert_image_file" => match data.and_then(|d| d["path"].as_str()) {
            Some(path) => match cx.try_global::<crate::editor::open::ActiveNote>().and_then(|a| a.0.clone()) {
                Some((_, view)) => {
                    view.update(cx, |v, cx| v.insert_image_file(path.into(), cx));
                    json!({ "inserting": path })
                }
                None => json!({ "error": "no note is open" }),
            },
            None => json!({ "error": "insert_image_file needs {\"path\": \"...\"}" }),
        },
        other => json!({ "error": format!("unknown action {other:?}") }),
    }
}

/// Whether a `Wait` predicate holds. Unknown predicates are an error so a typo cannot wait forever.
pub fn holds(predicate: &str, cx: &App) -> Result<bool, String> {
    match predicate {
        "ready" => Ok(snapshot(cx).ready),
        "note_drawn" => Ok(snapshot(cx).editor.is_some_and(|e| e.leaves_with_geometry > 0)),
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
