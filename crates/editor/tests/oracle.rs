//! Replays the Tiptap oracle fixtures (`oracle/fixtures`, written by `oracle/oracle.mjs` from the repo's real editor)
//! through the Rust transaction and command API and compares the resulting JSON and selection.
use duragon_editor::commands::{self, Cmd};
use duragon_editor::schema::Mark;
use duragon_editor::{parse_doc, to_json, EditorState, Pos, Selection, TextColor};
use serde_json::Value;

fn run_step(state: &EditorState, step: &Value) -> Cmd {
    let time = step["time"].as_u64().unwrap();
    let op = step["op"].as_str().unwrap();
    let mark = |name: &str| match name {
        "bold" => Mark::Bold,
        "italic" => Mark::Italic,
        "underline" => Mark::Underline,
        "strike" => Mark::Strike,
        "code" => Mark::Code,
        other => panic!("mark {other}"),
    };
    match op {
        "insertText" => commands::insert_text(state, step["text"].as_str().unwrap(), time),
        "splitBlock" => commands::split_block(state, time),
        "splitListItem" => commands::split_list_item(state, time),
        "backspace" => commands::delete_backward(state, time),
        "deleteForward" => commands::delete_forward(state, time),
        "toggleMark" => commands::toggle_mark(state, mark(step["mark"].as_str().unwrap()), time),
        "setTextColor" => commands::set_mark(state, Mark::TextColor(TextColor::from_name(step["color"].as_str().unwrap()).unwrap()), time),
        "toggleHeading" => commands::toggle_heading(state, step["level"].as_u64().unwrap() as u8, time),
        "setParagraph" => commands::set_paragraph(state, time),
        "toggleBulletList" => commands::toggle_list(state, false, time),
        "toggleOrderedList" => commands::toggle_list(state, true, time),
        "liftListItem" => commands::lift_list_item(state, time),
        "undo" => commands::undo(state, time),
        "redo" => commands::redo(state, time),
        other => panic!("unknown op {other}"),
    }
}

#[test]
fn oracle_fixtures_replay_to_the_same_json() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/oracle/fixtures");
    let mut files: Vec<_> = std::fs::read_dir(dir).expect("fixtures dir").map(|e| e.unwrap().path()).collect();
    files.sort();
    assert!(!files.is_empty(), "no fixtures; run `node crates/editor/oracle/oracle.mjs`");
    let (mut failures, mut selection_misses) = (Vec::new(), Vec::new());
    for path in &files {
        let fx: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let name = fx["name"].as_str().unwrap();
        let mut state = EditorState::new(parse_doc(&fx["doc"], "").unwrap());
        assert_eq!(to_json(&state.doc), fx["doc"], "{name}: start doc");
        for (i, (step, expect)) in fx["steps"].as_array().unwrap().iter().zip(fx["expect"].as_array().unwrap()).enumerate() {
            if step["op"] == "select" {
                let (a, h) = (step["anchor"].as_u64().unwrap() as u32, step["head"].as_u64().unwrap() as u32);
                state.selection = Selection::new(Pos::new(a), Pos::new(h));
                state.stored_marks = None;
            } else if let Some(tr) = run_step(&state, step) {
                state = state.apply(tr);
                if let Err(e) = state.doc.check() {
                    failures.push(format!("{name} step {i} ({}): check() failed: {e}", step["op"]));
                }
            }
            if to_json(&state.doc) != expect["doc"] {
                failures.push(format!("{name} step {i} ({}):\n   rust   {}\n   tiptap {}", step["op"], to_json(&state.doc), expect["doc"]));
                break;
            }
            let want = (expect["selection"][0].as_u64().unwrap() as u32, expect["selection"][1].as_u64().unwrap() as u32);
            let got = (state.selection.anchor.get(), state.selection.head.get());
            if want != got {
                selection_misses.push(format!("{name} step {i} ({}): rust {got:?}, tiptap {want:?}", step["op"]));
            }
        }
    }
    println!("oracle fixtures: {}", files.len());
    assert!(failures.is_empty(), "{} of {} fixtures differ:\n{}", failures.len(), files.len(), failures.join("\n"));
    assert!(selection_misses.is_empty(), "selection differs:\n{}", selection_misses.join("\n"));
}
