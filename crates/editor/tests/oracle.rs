//! Replays the Tiptap oracle fixtures (`oracle/fixtures`, written by `oracle/oracle.mjs` from the repo's real editor)
//! through the Rust command API and compares the resulting JSON, the command's `applied` result and the selection.
//!
//! A fixture marked `divergent` needs a key rule that arrives with E4 (list, quote or code-block keymaps). It runs,
//! its outcome is printed, and it does not fail the test; every other fixture must match exactly.
use duragon_editor::commands::{self, Cmd, Key};
use duragon_editor::schema::Mark;
use duragon_editor::{parse_doc, to_json, EditorState, Node, Origin, Pos, Selection, TextColor};
use serde_json::{json, Value};

fn blocks(doc: &Node) -> Vec<(Pos, Node)> {
    commands::textblocks_between(doc, Pos::new(0), Pos::new(doc.content_size()))
}

/// `[textblock, UTF-16 offset]` to a UTF-8 position.
fn to_pos(doc: &Node, g: &Value) -> Pos {
    let (n, mut u16off) = (g[0].as_u64().unwrap() as usize, g[1].as_u64().unwrap() as u32);
    let (start, b) = &blocks(doc)[n];
    let mut p = start.get() + 1;
    for c in b.children() {
        if u16off == 0 {
            break;
        }
        match c.text() {
            Some(t) => {
                for ch in t.chars() {
                    if u16off == 0 {
                        break;
                    }
                    u16off -= ch.len_utf16() as u32;
                    p += ch.len_utf8() as u32;
                }
            }
            None => {
                u16off -= 1;
                p += 1;
            }
        }
    }
    Pos::new(p)
}

/// A UTF-8 position as `[textblock, UTF-16 offset]`, or `["nontext", pos]` outside textblocks.
fn to_grid(doc: &Node, pos: Pos) -> Value {
    for (i, (start, b)) in blocks(doc).iter().enumerate() {
        let s = start.get() + 1;
        if pos.get() >= s && pos.get() <= s + b.content_size() {
            let mut rem = pos.get() - s;
            let mut u = 0u32;
            for c in b.children() {
                if rem == 0 {
                    break;
                }
                match c.text() {
                    Some(t) => {
                        for ch in t.chars() {
                            if rem == 0 {
                                break;
                            }
                            rem -= ch.len_utf8() as u32;
                            u += ch.len_utf16() as u32;
                        }
                    }
                    None => {
                        rem -= 1;
                        u += 1;
                    }
                }
            }
            return json!([i, u]);
        }
    }
    json!(["nontext", pos.get()])
}

fn mark(name: &str) -> Mark {
    match name {
        "bold" => Mark::Bold,
        "italic" => Mark::Italic,
        "underline" => Mark::Underline,
        "strike" => Mark::Strike,
        "code" => Mark::Code,
        other => panic!("mark {other}"),
    }
}

/// The command a step runs, or `None` for the steps the harness handles itself.
fn run_step(state: &EditorState, step: &Value) -> Option<Cmd> {
    let time = step["time"].as_u64().unwrap();
    Some(match step["op"].as_str().unwrap() {
        "insertText" => commands::insert_text(state, step["text"].as_str().unwrap(), time),
        "splitBlock" => commands::split_block(state, time),
        "splitListItem" => commands::split_list_item(state, time),
        "key" => commands::key(state, if step["key"] == "Delete" { Key::Delete } else { Key::Backspace }, time),
        "joinBackward" => commands::join_backward(state, time),
        "joinForward" => commands::join_forward(state, time),
        "deleteSelection" => commands::delete_selection(state, time),
        "toggleMark" => commands::toggle_mark(state, mark(step["mark"].as_str().unwrap()), time),
        "setTextColor" => commands::set_mark(state, Mark::TextColor(TextColor::from_name(step["color"].as_str().unwrap()).unwrap()), time),
        "toggleHeading" => commands::toggle_heading(state, step["level"].as_u64().unwrap() as u8, time),
        "setParagraph" => commands::set_paragraph(state, time),
        "setCodeBlock" => commands::set_code_block(state, time),
        "toggleBulletList" => commands::toggle_list(state, false, time),
        "toggleOrderedList" => commands::toggle_list(state, true, time),
        "liftListItem" => commands::lift_list_item(state, time),
        "undo" => commands::undo(state, time),
        "redo" => commands::redo(state, time),
        "select" | "insertMany" | "quietInsert" => return None,
        other => panic!("unknown op {other}"),
    })
}

/// Applies the harness-handled ops: selection changes and the transactions the commands do not make.
fn run_raw(state: &mut EditorState, step: &Value) {
    let time = step["time"].as_u64().unwrap();
    match step["op"].as_str().unwrap() {
        "select" => {
            let a = to_pos(&state.doc, &step["at"]);
            let h = if step.get("to").is_some() { to_pos(&state.doc, &step["to"]) } else { a };
            state.selection = Selection::new(a, h);
            state.stored_marks = None;
        }
        "insertMany" => {
            let mut tr = state.tr(Origin::Input, time);
            for e in step["edits"].as_array().unwrap() {
                let at = to_pos(tr.doc(), &e["at"]);
                tr.insert_text(e["text"].as_str().unwrap(), Some((at, at))).unwrap();
            }
            *state = state.apply(tr).state;
        }
        "quietInsert" => {
            let mut tr = state.tr(Origin::Quiet, time);
            let at = to_pos(&state.doc, &step["at"]);
            tr.insert_text(step["text"].as_str().unwrap(), Some((at, at))).unwrap();
            *state = state.apply(tr).state;
        }
        other => panic!("{other} is not a raw op"),
    }
}

struct Run {
    /// The first thing that differed, or `None` for a fixture that matched throughout.
    failure: Option<String>,
    /// Selection differences, which are reported separately from document ones.
    selection: Vec<String>,
}

fn replay(fx: &Value) -> Run {
    let name = fx["name"].as_str().unwrap();
    let ascii = fx.to_string().is_ascii();
    let mut state = EditorState::new(parse_doc(&fx["doc"], "").unwrap());
    let mut run = Run { failure: None, selection: Vec::new() };
    if to_json(&state.doc) != fx["doc"] {
        run.failure = Some(format!("{name}: start doc differs"));
        return run;
    }
    for (i, (step, expect)) in fx["steps"].as_array().unwrap().iter().zip(fx["expect"].as_array().unwrap()).enumerate() {
        let op = step["op"].as_str().unwrap();
        let mut applied = true;
        match run_step(&state, step) {
            None => run_raw(&mut state, step),
            Some(outcome) => {
                applied = outcome.handled;
                if let Some(tr) = outcome.tr {
                    state = state.apply(tr).state;
                }
            }
        }
        if let (false, Err(e)) = (fx["invalidDoc"] == true, state.doc.check()) {
            run.failure = Some(format!("{name} step {i} ({op}): check() failed: {e}"));
            return run;
        }
        if to_json(&state.doc) != expect["doc"] {
            run.failure = Some(format!("{name} step {i} ({op}):\n   rust   {}\n   tiptap {}", to_json(&state.doc), expect["doc"]));
            return run;
        }
        if applied != expect["applied"].as_bool().unwrap() {
            run.failure = Some(format!("{name} step {i} ({op}): applied is {applied}, tiptap {}", expect["applied"]));
            return run;
        }
        let got = json!([to_grid(&state.doc, state.selection.anchor()), to_grid(&state.doc, state.selection.head(&state.doc))]);
        let nontext = got[0][0] == "nontext" || got[1][0] == "nontext";
        if got != expect["selection"] && (ascii || !nontext) {
            run.selection.push(format!("{name} step {i} ({op}): rust {got}, tiptap {}", expect["selection"]));
        }
    }
    run
}

#[test]
fn oracle_fixtures_replay_to_the_same_result() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/oracle/fixtures");
    let mut files: Vec<_> = std::fs::read_dir(dir).expect("fixtures dir").map(|e| e.unwrap().path()).collect();
    files.sort();
    assert!(!files.is_empty(), "no fixtures; run `node crates/editor/oracle/oracle.mjs`");
    let (mut failures, mut selection_misses, mut divergent) = (Vec::new(), Vec::new(), Vec::new());
    for path in &files {
        let fx: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let run = replay(&fx);
        match fx["divergent"].as_str() {
            Some(reason) => divergent.push(format!("{} ({}): {reason}", fx["name"].as_str().unwrap(), if run.failure.is_none() && run.selection.is_empty() { "now matches" } else { "differs" })),
            None => {
                failures.extend(run.failure);
                selection_misses.extend(run.selection);
            }
        }
    }
    println!("oracle fixtures: {}, of which expected-divergent: {}", files.len(), divergent.len());
    divergent.iter().for_each(|d| println!("  expected-divergent: {d}"));
    assert!(failures.is_empty(), "{} of {} fixtures differ:\n{}", failures.len(), files.len(), failures.join("\n"));
    assert!(selection_misses.is_empty(), "selection differs:\n{}", selection_misses.join("\n"));
}
