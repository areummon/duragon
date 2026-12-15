//! Integration tests for unit E4 in `duragon-app`:
//! - Editor placeholders (Untitled, Just start writing., Write, talk to <mind>, or type / for commands…)
//! - Input rules wired through `EntityInputHandler` + `undoInputRule` on Backspace
//! - Tiptap keymap shortcuts, list/code Tab/Shift+Tab, and code-fence exit in `NoteEditor`.
use duragon_app::editor::view::NoteEditor;
use duragon_app::state::Models;
use duragon_app::verify::harness::{launch, Fixture, Harness};
use duragon_editor::to_json;
use gpui_kit::Entity;
use serde_json::{json, Value};

fn active_editor(h: &mut Harness) -> Entity<NoteEditor> {
    h.cx.update(|cx| {
        Models::get(cx)
            .session
            .read(cx)
            .scope()
            .and_then(|s| s.editor.clone())
            .expect("active NoteEditor")
    })
}

fn doc_json(h: &mut Harness) -> Value {
    let ed = active_editor(h);
    h.cx.update(|cx| to_json(&ed.read(cx).state().doc))
}

#[test]
fn editor_placeholders_match_spec_for_empty_title_new_note_and_trailing_line() {
    // 1. Brand-new empty note: empty title -> "Untitled" (0.7), single empty body paragraph -> "Just start writing." (1.0).
    let mut h = launch(Fixture {
        notes: vec![("".into(), json!({ "type": "doc", "content": [{ "type": "title" }, { "type": "paragraph" }] }))],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();
    let ed = active_editor(&mut h);
    h.cx.update(|cx| {
        let e = ed.read(cx);
        assert_eq!(e.placeholder_for_top_block(0, "Duragon"), Some(("Untitled".into(), 0.7)));
        assert_eq!(e.placeholder_for_top_block(1, "Duragon"), Some(("Just start writing.".into(), 1.0)));
    });

    // 2. Multi-block note with title: title has no placeholder; trailing empty paragraph with caret shows mind hint.
    let mut h2 = launch(Fixture {
        notes: vec![(
            "Notes".into(),
            json!({
                "type": "doc",
                "content": [
                    { "type": "title", "content": [{ "type": "text", "text": "Notes" }] },
                    { "type": "paragraph", "content": [{ "type": "text", "text": "First paragraph" }] },
                    { "type": "paragraph" }
                ]
            }),
        )],
        replace_default_note: true,
        ..Fixture::default()
    });
    h2.draw();
    let ed2 = active_editor(&mut h2);
    h2.cx.update(|cx| {
        let e = ed2.read(cx);
        assert_eq!(e.placeholder_for_top_block(0, "Duragon"), None);
        assert_eq!(e.placeholder_for_top_block(1, "Duragon"), None);
        assert_eq!(
            e.placeholder_for_top_block(2, "Duragon"),
            Some(("Write, talk to Duragon, or type / for commands\u{2026}".into(), 1.0))
        );
    });

    // Moving caret up hides the trailing placeholder; typing text hides it too.
    h2.keys("up");
    h2.draw();
    h2.cx.update(|cx| {
        let e = ed2.read(cx);
        assert_eq!(e.placeholder_for_top_block(2, "Duragon"), None);
    });
}

#[test]
fn input_rules_and_undo_input_rule_work_through_note_editor() {
    let mut h = launch(Fixture {
        notes: vec![(
            "Rules".into(),
            json!({
                "type": "doc",
                "content": [
                    { "type": "title", "content": [{ "type": "text", "text": "Rules" }] },
                    { "type": "paragraph" }
                ]
            }),
        )],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();

    // Heading input rule `# ` + immediate Backspace undoes it.
    h.type_text("# ");
    assert_eq!(doc_json(&mut h)["content"][1]["type"], "heading");
    assert_eq!(doc_json(&mut h)["content"][1]["attrs"]["level"], 1);
    h.keys("backspace");
    assert_eq!(doc_json(&mut h)["content"][1]["type"], "paragraph");
    assert_eq!(doc_json(&mut h)["content"][1]["content"][0]["text"], "# ");

    // Clear and test inline bold rule `**hi**`.
    h.keys("backspace backspace");
    h.type_text("**hi**");
    let j = doc_json(&mut h);
    assert_eq!(j["content"][1]["content"][0]["text"], "hi");
    assert_eq!(j["content"][1]["content"][0]["marks"][0]["type"], "bold");
}

#[test]
fn keymap_shortcuts_list_tab_and_code_block_tab_work_in_note_editor() {
    let mut h = launch(Fixture {
        notes: vec![(
            "Keys".into(),
            json!({
                "type": "doc",
                "content": [
                    { "type": "title", "content": [{ "type": "text", "text": "Keys" }] },
                    { "type": "paragraph" }
                ]
            }),
        )],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();

    // Bullet list via `- `, add two items, sink second with Tab, lift with Shift+Tab.
    h.type_text("- one");
    h.keys("enter");
    h.type_text("two");
    h.keys("tab");
    let sunk = doc_json(&mut h);
    assert_eq!(sunk["content"][1]["type"], "bulletList");
    assert_eq!(sunk["content"][1]["content"][0]["content"][1]["type"], "bulletList");
    h.keys("shift-tab");
    let lifted = doc_json(&mut h);
    assert_eq!(lifted["content"][1]["content"].as_array().unwrap().len(), 2);

    // Toggle blockquote via ctrl-shift-b, then toggle code block via ctrl-alt-c, indent with Tab, exit with ctrl-enter.
    h.keys("shift-tab"); // lift "two" to paragraph
    h.keys("ctrl-shift-b");
    assert_eq!(doc_json(&mut h)["content"][2]["type"], "blockquote");
    h.keys("ctrl-shift-b");
    assert_eq!(doc_json(&mut h)["content"][2]["type"], "paragraph");

    h.keys("ctrl-alt-c");
    assert_eq!(doc_json(&mut h)["content"][2]["type"], "codeBlock");
    h.keys("home");
    h.keys("tab");
    assert_eq!(doc_json(&mut h)["content"][2]["content"][0]["text"], "    two");
    h.keys("shift-tab");
    assert_eq!(doc_json(&mut h)["content"][2]["content"][0]["text"], "two");
    h.keys("ctrl-enter");
    let ed = active_editor(&mut h);
    h.cx.update(|cx| {
        let s = ed.read(cx).state();
        let kind = s.doc.resolve(s.selection.head(&s.doc)).unwrap().parent().ty().kind();
        assert_eq!(kind, duragon_editor::Kind::Paragraph);
    });
}
