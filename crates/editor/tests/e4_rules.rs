//! Table tests for E4 editing rules, Tiptap keymap, list commands, Duragon rules,
//! input rules + `undoInputRule`, and grapheme-cluster Backspace/Delete (spec 7.3).
use duragon_editor::commands::{self, Key};
use duragon_editor::input_rules;
use duragon_editor::keymap::{self, EditorAction, Outcome, KEYMAP};
use duragon_editor::{parse_doc, to_json, EditorState, HeadingLevel, Mark, Pos, Selection};
use serde_json::{json, Value};

fn state_from(body: Vec<Value>) -> EditorState {
    let mut content = vec![json!({ "type": "title", "content": [{ "type": "text", "text": "Title" }] })];
    content.extend(body);
    let doc = parse_doc(&json!({ "type": "doc", "content": content }), "Title").unwrap();
    // Place caret at start of first body block (title "Title" has size 7, body starts at 8).
    EditorState::load(doc, Selection::cursor(Pos::new(8)))
}

fn type_seq(mut state: EditorState, s: &str) -> EditorState {
    let mut t = 100u64;
    for ch in s.chars() {
        let piece = ch.to_string();
        if let Some(tr) = input_rules::on_text(&state, &piece, None, t) {
            state = state.apply(tr).state;
        }
        t += 10;
    }
    state
}

fn run_action(state: &EditorState, action: EditorAction, t: u64) -> (EditorState, bool) {
    match keymap::run(&action, state, t) {
        Outcome::Apply(tr) => (state.apply(*tr).state, true),
        Outcome::Handled => (state.clone(), true),
        Outcome::Pass => (state.clone(), false),
    }
}

// ---------------------------------------------------------------------------
// 1. Input rules (headings, lists, blockquote, hr, code fence, inline marks, undoInputRule)
// ---------------------------------------------------------------------------

#[test]
fn table_block_input_rules() {
    let cases: &[(&str, &str, Option<Value>)] = &[
        ("# ", "heading", Some(json!({ "level": 1 }))),
        ("## ", "heading", Some(json!({ "level": 2 }))),
        ("### ", "heading", Some(json!({ "level": 3 }))),
        ("#### ", "heading", Some(json!({ "level": 4 }))),
        ("> ", "blockquote", None),
        ("- ", "bulletList", None),
        ("* ", "bulletList", None),
        ("+ ", "bulletList", None),
        ("1. ", "orderedList", Some(json!({ "start": 1, "type": null }))),
        ("5. ", "orderedList", Some(json!({ "start": 5, "type": null }))),
        ("---", "horizontalRule", None),
        ("\u{2014}-", "horizontalRule", None),
        ("___ ", "horizontalRule", None),
        ("*** ", "horizontalRule", None),
        ("``` ", "codeBlock", Some(json!({ "language": null }))),
        ("```rust ", "codeBlock", Some(json!({ "language": "rust" }))),
        ("~~~python ", "codeBlock", Some(json!({ "language": "python" }))),
    ];

    for (typed, want_type, want_attrs) in cases {
        let s0 = state_from(vec![json!({ "type": "paragraph" })]);
        let s1 = type_seq(s0, typed);
        let j = to_json(&s1.doc);
        let block = &j["content"][1];
        assert_eq!(block["type"], *want_type, "typed {typed:?} -> {j}");
        if let Some(attrs) = want_attrs {
            assert_eq!(&block["attrs"], attrs, "typed {typed:?} attrs -> {j}");
        }
        assert!(s1.doc.check().is_ok(), "typed {typed:?} broke schema check");

        // Immediate Backspace undoes the input rule back to raw typed text.
        let (s_undo, handled) = run_action(&s1, EditorAction::Backspace, 500);
        assert!(handled, "undoInputRule should handle Backspace after {typed:?}");
        let j_undo = to_json(&s_undo.doc);
        assert_eq!(j_undo["content"][1]["type"], "paragraph", "undoInputRule after {typed:?} -> {j_undo}");
        assert_eq!(j_undo["content"][1]["content"][0]["text"], *typed, "undoInputRule text after {typed:?}");
    }

    // Five hashes must NOT trigger a heading (only levels 1-4 are configured).
    let s5 = type_seq(state_from(vec![json!({ "type": "paragraph" })]), "##### ");
    assert_eq!(to_json(&s5.doc)["content"][1]["type"], "paragraph");

    // Code fence via Enter (```js + Enter).
    let s_fence = type_seq(state_from(vec![json!({ "type": "paragraph" })]), "```js");
    let (s_fence, handled) = run_action(&s_fence, EditorAction::Enter, 400);
    assert!(handled);
    let jf = to_json(&s_fence.doc);
    assert_eq!(jf["content"][1]["type"], "codeBlock");
    assert_eq!(jf["content"][1]["attrs"]["language"], "js");

    // Ordered list auto-join when next number matches (1. a -> Enter -> lift -> 2. ).
    let s_ol = state_from(vec![
        json!({
            "type": "orderedList",
            "attrs": { "start": 1, "type": null },
            "content": [{ "type": "listItem", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "one" }] }] }]
        }),
        json!({ "type": "paragraph" }),
    ]);
    // Caret in the paragraph after the ordered list.
    let p_start = Pos::new(s_ol.doc.child(0).size() + s_ol.doc.child(1).size() + 1);
    let s_ol = EditorState::load(s_ol.doc.clone(), Selection::cursor(p_start));
    let s_ol = type_seq(s_ol, "2. ");
    let jol = to_json(&s_ol.doc);
    assert_eq!(jol["content"][1]["type"], "orderedList");
    assert_eq!(jol["content"][1]["content"].as_array().unwrap().len(), 2, "2. should join preceding orderedList: {jol}");
}

#[test]
fn table_inline_mark_input_rules_and_guards() {
    let cases: &[(&str, &str, &str)] = &[
        ("hi **bold**", "bold", "bold"),
        ("hi __bold__", "bold", "bold"),
        ("hi *ital*", "ital", "italic"),
        ("hi _ital_", "ital", "italic"),
        ("hi ~~gone~~", "gone", "strike"),
        ("hi `code`", "code", "code"),
    ];

    for (typed, inner, mark_name) in cases {
        let s0 = state_from(vec![json!({ "type": "paragraph" })]);
        let s1 = type_seq(s0, typed);
        let j = to_json(&s1.doc);
        let runs = j["content"][1]["content"].as_array().unwrap();
        assert_eq!(runs.len(), 2, "typed {typed:?} -> {j}");
        assert_eq!(runs[0]["text"], "hi ");
        assert_eq!(runs[1]["text"], *inner);
        assert_eq!(runs[1]["marks"][0]["type"], *mark_name, "typed {typed:?} -> {j}");

        // Typing after the mark continues unmarked (stored mark was cleared).
        let s2 = type_seq(s1.clone(), " next");
        let j2 = to_json(&s2.doc);
        let runs2 = j2["content"][1]["content"].as_array().unwrap();
        assert_eq!(runs2.last().unwrap()["text"], " next");
        assert!(runs2.last().unwrap().get("marks").is_none(), "mark should not bleed: {j2}");

        // Immediate Backspace after inline rule restores the raw delimiters.
        let (s_undo, handled) = run_action(&s1, EditorAction::Backspace, 900);
        assert!(handled);
        assert_eq!(to_json(&s_undo.doc)["content"][1]["content"][0]["text"], *typed);
    }

    // Input rules must NOT fire in Title or CodeBlock.
    let in_title = EditorState::load(state_from(vec![json!({ "type": "paragraph" })]).doc, Selection::cursor(Pos::new(1)));
    let in_title = type_seq(in_title, "# ");
    assert_eq!(to_json(&in_title.doc)["content"][0]["type"], "title");

    let in_code = state_from(vec![json!({ "type": "codeBlock", "attrs": { "language": null } })]);
    let in_code = type_seq(in_code, "**nope**");
    let jc = to_json(&in_code.doc);
    assert_eq!(jc["content"][1]["type"], "codeBlock");
    assert_eq!(jc["content"][1]["content"][0]["text"], "**nope**");
    assert!(jc["content"][1]["content"][0].get("marks").is_none());
}

// ---------------------------------------------------------------------------
// 2. List Tab / Shift+Tab
// ---------------------------------------------------------------------------

#[test]
fn table_list_tab_and_shift_tab() {
    let s0 = state_from(vec![json!({
        "type": "bulletList",
        "content": [
            { "type": "listItem", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "one" }] }] },
            { "type": "listItem", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "two" }] }] }
        ]
    })]);
    let blocks = commands::textblocks_between(&s0.doc, Pos::new(0), Pos::new(s0.doc.content_size()));

    // Tab on first item: cannot sink, but MUST be swallowed (handled = true, doc unchanged).
    let first_item = EditorState::load(s0.doc.clone(), Selection::cursor(Pos::new(blocks[1].0.get() + 1)));
    let (after_first, handled) = run_action(&first_item, EditorAction::Tab, 100);
    assert!(handled, "Tab in first list item must be swallowed");
    assert_eq!(to_json(&after_first.doc), to_json(&s0.doc));

    // Tab on second item: sinks into a nested bulletList under "one".
    let second_item = EditorState::load(s0.doc.clone(), Selection::cursor(Pos::new(blocks[2].0.get() + 1)));
    let (sunk, handled) = run_action(&second_item, EditorAction::Tab, 110);
    assert!(handled);
    let js = to_json(&sunk.doc);
    assert_eq!(js["content"][1]["content"][0]["content"][1]["type"], "bulletList", "sunk -> {js}");

    // Shift+Tab on the nested item: lifts it back to top-level list.
    let (lifted, handled) = run_action(&sunk, EditorAction::ShiftTab, 120);
    assert!(handled);
    assert_eq!(to_json(&lifted.doc), to_json(&s0.doc));

    // Shift+Tab again: lifts item out of the list into a paragraph.
    let (out, handled) = run_action(&lifted, EditorAction::ShiftTab, 130);
    assert!(handled);
    let jo = to_json(&out.doc);
    assert_eq!(jo["content"][2]["type"], "paragraph");
    assert_eq!(jo["content"][2]["content"][0]["text"], "two");

    // Tab in a plain paragraph (not after a list) passes to GPUI focus traversal.
    let plain = state_from(vec![json!({ "type": "paragraph", "content": [{ "type": "text", "text": "hello" }] })]);
    let (_, handled) = run_action(&plain, EditorAction::Tab, 140);
    assert!(!handled, "Tab in a regular paragraph should Pass");
}

// ---------------------------------------------------------------------------
// 3. Code-block Tab / Shift+Tab
// ---------------------------------------------------------------------------

#[test]
fn table_code_block_tab_and_shift_tab() {
    // Caret Tab inserts 4 spaces; Shift+Tab removes them.
    let s0 = state_from(vec![json!({
        "type": "codeBlock",
        "attrs": { "language": "rust" },
        "content": [{ "type": "text", "text": "let x = 1;" }]
    })]);
    let (s1, handled) = run_action(&s0, EditorAction::Tab, 100);
    assert!(handled);
    assert_eq!(to_json(&s1.doc)["content"][1]["content"][0]["text"], "    let x = 1;");

    let (s2, handled) = run_action(&s1, EditorAction::ShiftTab, 110);
    assert!(handled);
    assert_eq!(to_json(&s2.doc)["content"][1]["content"][0]["text"], "let x = 1;");

    // Multi-line selection Tab indents every selected line; Shift+Tab dedents every selected line.
    let m0 = state_from(vec![json!({
        "type": "codeBlock",
        "attrs": { "language": null },
        "content": [{ "type": "text", "text": "a\nb\nc" }]
    })]);
    let m0 = EditorState::load(m0.doc, Selection::new(Pos::new(8), Pos::new(13)));
    let (m1, handled) = run_action(&m0, EditorAction::Tab, 120);
    assert!(handled);
    assert_eq!(to_json(&m1.doc)["content"][1]["content"][0]["text"], "    a\n    b\n    c");

    let (m2, handled) = run_action(&m1, EditorAction::ShiftTab, 130);
    assert!(handled);
    assert_eq!(to_json(&m2.doc)["content"][1]["content"][0]["text"], "a\nb\nc");
}

// ---------------------------------------------------------------------------
// 4. Title rules
// ---------------------------------------------------------------------------

#[test]
fn table_title_rules() {
    let base = state_from(vec![json!({ "type": "paragraph", "content": [{ "type": "text", "text": "body" }] })]);
    let title_end = Pos::new(6); // "Title" = pos 1..6

    // Enter in title moves caret to start of first body block (pos 8) without editing.
    let in_title = EditorState::load(base.doc.clone(), Selection::cursor(title_end));
    let (after_enter, handled) = run_action(&in_title, EditorAction::Enter, 100);
    assert!(handled);
    assert_eq!(after_enter.doc, base.doc);
    assert_eq!(after_enter.selection, Selection::cursor(Pos::new(8)));

    // Tab in title also moves caret to start of first body block.
    let (after_tab, handled) = run_action(&in_title, EditorAction::Tab, 110);
    assert!(handled);
    assert_eq!(after_tab.doc, base.doc);
    assert_eq!(after_tab.selection, Selection::cursor(Pos::new(8)));

    // Delete at end of title does nothing (swallowed).
    let (after_del, handled) = run_action(&in_title, EditorAction::Delete, 120);
    assert!(handled);
    assert_eq!(after_del.doc, base.doc);

    // Backspace at start of first body block does not delete or join into Title.
    let at_body = EditorState::load(base.doc.clone(), Selection::cursor(Pos::new(8)));
    let (after_bs, handled) = run_action(&at_body, EditorAction::Backspace, 130);
    assert!(handled);
    assert_eq!(after_bs.doc, base.doc);

    // Title accepts no marks.
    let sel_title = EditorState::load(base.doc.clone(), Selection::new(Pos::new(1), Pos::new(6)));
    let (after_bold, _) = run_action(&sel_title, EditorAction::ToggleMark(Mark::Bold), 140);
    assert_eq!(to_json(&after_bold.doc)["content"][0]["content"][0].get("marks"), None);
}

// ---------------------------------------------------------------------------
// 5. Last-line rules
// ---------------------------------------------------------------------------

#[test]
fn table_last_line_rules() {
    let base = state_from(vec![json!({ "type": "paragraph", "content": [{ "type": "text", "text": "one" }] })]);
    // Doc: title(7) + p("one")(5) + trailing p("")(2) -> trailing p caret is at 7 + 5 + 1 = 13.
    let trailing_caret = Pos::new(13);
    let on_last = EditorState::load(base.doc.clone(), Selection::cursor(trailing_caret));

    // Backspace on trailing empty line moves caret to end of "one" (pos 11) without editing.
    let (after_bs, handled) = run_action(&on_last, EditorAction::Backspace, 100);
    assert!(handled);
    assert_eq!(after_bs.doc, base.doc);
    assert_eq!(after_bs.selection, Selection::cursor(Pos::new(11)));

    // Delete at end of "one" (right before trailing empty line) does nothing.
    let before_last = EditorState::load(base.doc.clone(), Selection::cursor(Pos::new(11)));
    let (after_del, handled) = run_action(&before_last, EditorAction::Delete, 110);
    assert!(handled);
    assert_eq!(after_del.doc, base.doc);

    // Backspace on trailing empty line when the block above is ALSO an empty paragraph deletes normally
    // (and appendTransaction keeps one trailing empty paragraph).
    let two_empty = state_from(vec![
        json!({ "type": "paragraph", "content": [{ "type": "text", "text": "one" }] }),
        json!({ "type": "paragraph" }),
        json!({ "type": "paragraph" }),
    ]);
    let blocks = commands::textblocks_between(&two_empty.doc, Pos::new(0), Pos::new(two_empty.doc.content_size()));
    assert_eq!(blocks.len(), 4); // title, "one", empty, trailing empty
    let last_pos = Pos::new(blocks[3].0.get() + 1);
    let on_last_two = EditorState::load(two_empty.doc.clone(), Selection::cursor(last_pos));
    let (after_bs2, handled) = run_action(&on_last_two, EditorAction::Backspace, 120);
    assert!(handled);
    let blocks2 = commands::textblocks_between(&after_bs2.doc, Pos::new(0), Pos::new(after_bs2.doc.content_size()));
    assert_eq!(blocks2.len(), 3, "empty paragraph above trailing line should be removed");
}

// ---------------------------------------------------------------------------
// 6. Code-fence exit rules
// ---------------------------------------------------------------------------

#[test]
fn table_code_fence_exit_rules() {
    // Enter on a code block ending with \n``` removes the fence and exits below.
    let s0 = state_from(vec![json!({
        "type": "codeBlock",
        "attrs": { "language": "rust" },
        "content": [{ "type": "text", "text": "fn main() {}\n```" }]
    })]);
    let end = Pos::new(8 + "fn main() {}\n```".len() as u32);
    let s0 = EditorState::load(s0.doc, Selection::cursor(end));
    let (s1, handled) = run_action(&s0, EditorAction::Enter, 100);
    assert!(handled);
    let j1 = to_json(&s1.doc);
    assert_eq!(j1["content"][1]["type"], "codeBlock");
    assert_eq!(j1["content"][1]["content"][0]["text"], "fn main() {}");
    assert_eq!(j1["content"][2]["type"], "paragraph");
    assert_eq!(s1.doc.resolve(s1.selection.head(&s1.doc)).unwrap().parent().ty().kind(), duragon_editor::Kind::Paragraph);

    // Triple Enter (\n\n at end) exits code block.
    let t0 = state_from(vec![json!({
        "type": "codeBlock",
        "attrs": { "language": null },
        "content": [{ "type": "text", "text": "x\n\n" }]
    })]);
    let t0 = EditorState::load(t0.doc, Selection::cursor(Pos::new(11)));
    let (t1, handled) = run_action(&t0, EditorAction::Enter, 110);
    assert!(handled);
    let jt = to_json(&t1.doc);
    assert_eq!(jt["content"][1]["content"][0]["text"], "x");
    assert_eq!(t1.doc.resolve(t1.selection.head(&t1.doc)).unwrap().parent().ty().kind(), duragon_editor::Kind::Paragraph);

    // Mod+Enter exits code block.
    let m0 = state_from(vec![json!({
        "type": "codeBlock",
        "attrs": { "language": null },
        "content": [{ "type": "text", "text": "abc" }]
    })]);
    let m0 = EditorState::load(m0.doc, Selection::cursor(Pos::new(10)));
    let (m1, handled) = run_action(&m0, EditorAction::ModEnter, 120);
    assert!(handled);
    assert_eq!(m1.doc.resolve(m1.selection.head(&m1.doc)).unwrap().parent().ty().kind(), duragon_editor::Kind::Paragraph);

    // ArrowDown at end of code block moves into next block.
    let a0 = state_from(vec![json!({
        "type": "codeBlock",
        "attrs": { "language": null },
        "content": [{ "type": "text", "text": "abc" }]
    })]);
    let a0 = EditorState::load(a0.doc, Selection::cursor(Pos::new(11)));
    let (a1, handled) = run_action(&a0, EditorAction::ArrowDownCodeExit, 130);
    assert!(handled);
    assert_eq!(a1.doc.resolve(a1.selection.head(&a1.doc)).unwrap().parent().ty().kind(), duragon_editor::Kind::Paragraph);

    // Backspace in empty code block turns it into a paragraph.
    let e0 = state_from(vec![json!({
        "type": "codeBlock",
        "attrs": { "language": null }
    })]);
    let (e1, handled) = run_action(&e0, EditorAction::Backspace, 140);
    assert!(handled);
    assert_eq!(to_json(&e1.doc)["content"][1]["type"], "paragraph");
}

// ---------------------------------------------------------------------------
// 7. Grapheme-cluster Backspace / Delete (E1 F4)
// ---------------------------------------------------------------------------

#[test]
fn table_grapheme_backspace_and_delete() {
    let clusters = [
        ("ZWJ family emoji", "a\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}b"),
        ("regional indicator flag", "a\u{1F1FA}\u{1F1F8}b"),
        ("combining acute", "ae\u{0301}b"),
    ];
    for (label, text) in clusters {
        let s0 = state_from(vec![json!({ "type": "paragraph", "content": [{ "type": "text", "text": text }] })]);
        // Backspace right before 'b' deletes the entire grapheme cluster, leaving "ab".
        let before_b = Pos::new(8 + text.len() as u32 - 1);
        let bs_state = EditorState::load(s0.doc.clone(), Selection::cursor(before_b));
        let (after_bs, handled) = run_action(&bs_state, EditorAction::Backspace, 100);
        assert!(handled, "{label} Backspace");
        assert_eq!(to_json(&after_bs.doc)["content"][1]["content"][0]["text"], "ab", "{label} Backspace");

        // Delete right after 'a' deletes the entire grapheme cluster, leaving "ab".
        let after_a = Pos::new(9);
        let del_state = EditorState::load(s0.doc.clone(), Selection::cursor(after_a));
        let (after_del, handled) = run_action(&del_state, EditorAction::Delete, 110);
        assert!(handled, "{label} Delete");
        assert_eq!(to_json(&after_del.doc)["content"][1]["content"][0]["text"], "ab", "{label} Delete");
    }
}

// ---------------------------------------------------------------------------
// 8. Tiptap keymap table & block/mark toggles
// ---------------------------------------------------------------------------

#[test]
fn table_tiptap_keymap_shortcuts() {
    assert!(KEYMAP.iter().any(|r| r.chord == "secondary-b"));
    assert!(KEYMAP.iter().any(|r| r.chord == "secondary-shift-b"));
    assert!(KEYMAP.iter().any(|r| r.chord == "secondary-shift-7"));
    assert!(KEYMAP.iter().any(|r| r.chord == "secondary-shift-8"));
    assert!(KEYMAP.iter().any(|r| r.chord == "secondary-alt-c"));
    assert!(KEYMAP.iter().any(|r| r.chord == "secondary-alt-0"));
    assert!(KEYMAP.iter().any(|r| r.chord == "secondary-alt-4"));

    let s = state_from(vec![json!({ "type": "paragraph", "content": [{ "type": "text", "text": "hello" }] })]);
    let (s, _) = run_action(&s, EditorAction::SetHeading(HeadingLevel::H2), 100);
    assert_eq!(to_json(&s.doc)["content"][1]["type"], "heading");
    assert_eq!(to_json(&s.doc)["content"][1]["attrs"]["level"], 2);

    let (s, _) = run_action(&s, EditorAction::SetParagraph, 110);
    assert_eq!(to_json(&s.doc)["content"][1]["type"], "paragraph");

    let (s, _) = run_action(&s, EditorAction::ToggleBlockquote, 120);
    assert_eq!(to_json(&s.doc)["content"][1]["type"], "blockquote");

    let (s, _) = run_action(&s, EditorAction::ToggleBlockquote, 130);
    assert_eq!(to_json(&s.doc)["content"][1]["type"], "paragraph");

    let (s, _) = run_action(&s, EditorAction::ToggleCodeBlock, 140);
    assert_eq!(to_json(&s.doc)["content"][1]["type"], "codeBlock");

    let (s, _) = run_action(&s, EditorAction::ToggleCodeBlock, 150);
    assert_eq!(to_json(&s.doc)["content"][1]["type"], "paragraph");

    let (s, _) = run_action(&s, EditorAction::ToggleOrderedList, 160);
    assert_eq!(to_json(&s.doc)["content"][1]["type"], "orderedList");

    let (s, _) = run_action(&s, EditorAction::ToggleBulletList, 170);
    assert_eq!(to_json(&s.doc)["content"][1]["type"], "bulletList");

    // Verify `commands::key` still matches Backspace/Delete directly.
    let c = commands::key(&s, Key::Backspace, 180);
    assert!(c.handled);
}
