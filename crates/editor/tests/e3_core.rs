//! Unit tests for E3 pure editor additions: HTML paste parsing, deterministic key-ordered JSON
//! serialization (P2 F6), E1b N2 empty-undo `applied: false`, clipboard, and core editing commands.
use duragon_editor::clipboard::{copy, parse_html_to_slice, paste};
use duragon_editor::commands::{
    autofocus_selection, block_range_at, delete_word, enter, hard_break, insert_text, move_char,
    move_word, redo, select_all, toggle_mark, undo, word_range_at,
};
use duragon_editor::{parse_doc, to_saved_json, EditorState, Mark, Pos, Selection};
use serde_json::json;

fn doc_with(body: serde_json::Value) -> EditorState {
    let raw = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Title" }] },
            body
        ]
    });
    let node = parse_doc(&raw, "Title").unwrap();
    EditorState::load(node, Selection::cursor(Pos::new(8)))
}

#[test]
fn deterministic_sorted_key_json_serialization_p2_f6() {
    let raw = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Keys" }] },
            {
                "type": "paragraph",
                "content": [
                    {
                        "type": "text",
                        "text": "red bold",
                        "marks": [
                            { "type": "textColor", "attrs": { "color": "red" } },
                            { "type": "bold" }
                        ]
                    },
                    { "type": "noteLink", "attrs": { "title": "Other", "id": "n1" } }
                ]
            },
            { "type": "heading", "attrs": { "level": 2 }, "content": [{ "type": "text", "text": "Sub" }] },
            { "type": "orderedList", "attrs": { "type": null, "start": 3 }, "content": [
                { "type": "listItem", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "a" }] }] }
            ] },
            { "type": "codeBlock", "attrs": { "language": "rust" }, "content": [{ "type": "text", "text": "let x = 1;" }] }
        ]
    });
    let doc = parse_doc(&raw, "Keys").unwrap();
    let saved = to_saved_json(&doc);
    let serialized = serde_json::to_string(&saved).unwrap();

    // Every object's keys must appear in strict alphabetical order even under serde_json/preserve_order.
    assert!(serialized.starts_with(r#"{"content":["#), "doc keys must be sorted: {serialized}");
    assert!(serialized.ends_with(r#"],"type":"doc"}"#), "doc type must be last: {serialized}");
    assert!(
        serialized.contains(r#"{"marks":[{"type":"bold"},{"attrs":{"color":"red"},"type":"textColor"}],"text":"red bold","type":"text"}"#),
        "text and mark keys must be sorted: {serialized}"
    );
    assert!(
        serialized.contains(r#"{"attrs":{"id":"n1","title":"Other"},"type":"noteLink"}"#),
        "noteLink keys must be sorted: {serialized}"
    );
    assert!(
        serialized.contains(r#"{"attrs":{"level":2},"content":[{"text":"Sub","type":"text"}],"type":"heading"}"#),
        "heading keys must be sorted: {serialized}"
    );
    assert!(
        serialized.contains(r#"{"attrs":{"start":3,"type":null},"content":["#),
        "orderedList keys must be sorted: {serialized}"
    );
    assert!(
        serialized.contains(r#"{"attrs":{"language":"rust"},"content":[{"text":"let x = 1;","type":"text"}],"type":"codeBlock"}"#),
        "codeBlock keys must be sorted: {serialized}"
    );
}

#[test]
fn empty_undo_on_invalid_doc_returns_applied_false_and_keeps_history_e1b_n2() {
    // Create a state with a recorded edit at a high position in a long paragraph.
    let mut state = doc_with(json!({
        "type": "paragraph",
        "content": [{ "type": "text", "text": "abcdefghij" }]
    }));
    // Insert "X" at end of "abcdefghij" (pos 18).
    state.selection = Selection::cursor(Pos::new(18));
    let cmd = insert_text(&state, "X", 100);
    let applied = state.apply(cmd.tr.unwrap());
    let mut after_edit = applied.state;
    assert_eq!(after_edit.undo_depth(), 1);

    // Corrupt/replace the doc directly with a much shorter doc so the recorded inverse step cannot apply.
    let short_raw = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "T" }] },
            { "type": "paragraph" }
        ]
    });
    after_edit.doc = parse_doc(&short_raw, "T").unwrap();
    after_edit.selection = Selection::cursor(Pos::new(1));

    let u = undo(&after_edit, 200);
    assert!(!u.handled, "undo that changes nothing must return handled=false (applied: false)");
    assert!(u.tr.is_none(), "undo that changes nothing must return no transaction");
    assert_eq!(after_edit.undo_depth(), 1, "history event must not be consumed");
}

#[test]
fn html_paste_keeps_known_marks_and_blocks_and_strips_unknown_tags() {
    let html = r#"<p>Hello <span class="fancy" style="color: hotpink">plain <b>bold</b> and <i>italic</i></span> <a href="https://example.com">link <u>under</u> <s>strike</s> <code>code</code></a></p><script>alert(1)</script><p>Second &amp; line<br>after break</p>"#;
    let slice = parse_html_to_slice(html);
    assert!(!slice.content.is_empty());

    let state = doc_with(json!({ "type": "paragraph" }));
    let tr = paste(&state, "fallback", None, Some(html), 100).expect("paste tx");
    let next = state.apply(tr).state;
    let saved = to_saved_json(&next.doc);
    let s = serde_json::to_string(&saved).unwrap();

    assert!(s.contains(r#""text":"Hello plain ""#), "span stripped, text kept: {s}");
    assert!(s.contains(r#"{"marks":[{"type":"bold"}],"text":"bold","type":"text"}"#), "bold kept: {s}");
    assert!(s.contains(r#"{"marks":[{"type":"italic"}],"text":"italic","type":"text"}"#), "italic kept: {s}");
    assert!(s.contains(r#"{"marks":[{"type":"underline"}],"text":"under","type":"text"}"#), "underline kept: {s}");
    assert!(s.contains(r#"{"marks":[{"type":"strike"}],"text":"strike","type":"text"}"#), "strike kept: {s}");
    assert!(s.contains(r#"{"marks":[{"type":"code"}],"text":"code","type":"text"}"#), "code kept: {s}");
    assert!(!s.contains("alert(1)"), "script stripped: {s}");
    assert!(!s.contains("hotpink"), "unknown style stripped: {s}");
    assert!(s.contains(r#""text":"Second & line""#), "entity decoded: {s}");
    assert!(s.contains(r#"{"type":"hardBreak"}"#), "br became hardBreak: {s}");
}

#[test]
fn html_paste_supports_headings_lists_blockquote_and_code_block() {
    let html = r#"<h2>Heading</h2><ul><li>One</li><li>Two</li></ul><blockquote><p>Quoted</p></blockquote><pre><code class="language-rust">fn main() {}</code></pre>"#;
    let state = doc_with(json!({ "type": "paragraph" }));
    let tr = paste(&state, "", None, Some(html), 100).expect("paste tx");
    let next = state.apply(tr).state;
    let saved = to_saved_json(&next.doc);
    let s = serde_json::to_string(&saved).unwrap();

    assert!(s.contains(r#""type":"heading""#), "heading: {s}");
    assert!(s.contains(r#""type":"bulletList""#), "bulletList: {s}");
    assert!(s.contains(r#""type":"blockquote""#), "blockquote: {s}");
    assert!(s.contains(r#""language":"rust""#), "codeBlock lang: {s}");
    assert!(s.contains(r#""text":"fn main() {}""#), "codeBlock text: {s}");
}

#[test]
fn copy_and_paste_preserves_prosemirror_marks_via_slice_json() {
    let mut state = doc_with(json!({
        "type": "paragraph",
        "content": [{ "type": "text", "text": "hello world" }]
    }));
    // Bold "world" (pos 14..19)
    state.selection = Selection::new(Pos::new(14), Pos::new(19));
    let state = state.apply(toggle_mark(&state, Mark::Bold, 100).tr.unwrap()).state;
    let copied = copy(&state).expect("copied");
    assert_eq!(copied.plain, "world");

    // Paste at start of paragraph (pos 8)
    let mut s2 = state;
    s2.selection = Selection::cursor(Pos::new(8));
    let tr = paste(&s2, &copied.plain, Some(&copied.slice_json), None, 200).expect("paste");
    let s3 = s2.apply(tr).state;
    let json_str = serde_json::to_string(&to_saved_json(&s3.doc)).unwrap();
    assert!(
        json_str.contains(r#"{"marks":[{"type":"bold"}],"text":"world","type":"text"}"#),
        "pasted slice keeps bold mark: {json_str}"
    );
}

#[test]
fn enter_hard_break_navigation_word_delete_and_ranges() {
    // Enter in title jumps to first body block without modifying doc
    let mut state = doc_with(json!({
        "type": "paragraph",
        "content": [{ "type": "text", "text": "hello world" }]
    }));
    state.selection = Selection::cursor(Pos::new(3));
    let e = enter(&state, 100);
    let s1 = state.apply(e.tr.unwrap()).state;
    assert_eq!(s1.doc, state.doc);
    assert_eq!(s1.selection, Selection::cursor(Pos::new(8)));

    // word_range_at and block_range_at
    assert_eq!(word_range_at(&s1.doc, Pos::new(10)), (Pos::new(8), Pos::new(13)));
    assert_eq!(block_range_at(&s1.doc, Pos::new(10)), (Pos::new(8), Pos::new(19)));

    // move_word forward and backward
    let sel_w = move_word(&s1, 1, false);
    assert_eq!(sel_w, Selection::cursor(Pos::new(13)));
    let mut s2 = s1;
    s2.selection = Selection::cursor(Pos::new(19));
    assert_eq!(move_word(&s2, -1, false), Selection::cursor(Pos::new(14)));

    // delete_word backward removes "world"
    let dw = delete_word(&s2, -1, 200);
    let s3 = s2.apply(dw.tr.unwrap()).state;
    assert_eq!(s3.block_texts()[1], "hello ");

    // hard_break inserts HardBreak
    let hb = hard_break(&s3, 300);
    let s4 = s3.apply(hb.tr.unwrap()).state;
    assert!(serde_json::to_string(&to_saved_json(&s4.doc)).unwrap().contains("hardBreak"));

    // select_all selects whole doc
    let sa = select_all(&s4, 400);
    let s5 = s4.apply(sa.tr.unwrap()).state;
    assert_eq!(s5.selection, Selection::All);

    // undo & redo round-trip
    let u = undo(&s5, 500);
    let s6 = s5.apply(u.tr.unwrap()).state;
    let r = redo(&s6, 600);
    let s7 = s6.apply(r.tr.unwrap()).state;
    assert_eq!(s7.doc, s5.doc);

    // autofocus_selection
    assert_eq!(autofocus_selection(&state.doc, true), Selection::new(Pos::new(1), Pos::new(6)));
    let _ = move_char(&state, 1, false);
}

#[test]
fn dropping_the_selection_moves_it_in_one_undo_step_and_copies_when_asked() {
    use duragon_editor::clipboard::drop_selection;
    let doc = parse_doc(
        &json!({ "type": "doc", "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Title" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "alpha beta gamma" }] }
        ] }),
        "Title",
    )
    .unwrap();
    let text = |s: &EditorState| s.doc.text_content();
    let state = EditorState::load(doc, Selection::new(Pos::new(14), Pos::new(18)));
    assert_eq!(text(&state), "Titlealpha beta gamma");

    let moved = state.apply(drop_selection(&state, Pos::new(24), false, 10).expect("move")).state;
    assert_eq!(text(&moved), "Titlealpha  gammabeta");
    assert_eq!(moved.selection, Selection::new(Pos::new(20), Pos::new(24)), "the moved words stay selected");
    let undone = moved.apply(undo(&moved, 20).tr.expect("undo")).state;
    assert_eq!(text(&undone), "Titlealpha beta gamma", "one undo puts it back");

    let copied = state.apply(drop_selection(&state, Pos::new(24), true, 10).expect("copy")).state;
    assert_eq!(text(&copied), "Titlealpha beta gammabeta");
    assert!(drop_selection(&state, Pos::new(16), false, 10).is_none(), "a drop inside the selection does nothing");
}
