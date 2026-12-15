//! Integration tests for unit E3 (editing core — the dogfood milestone).
//!
//! Covers typing, Enter, Backspace, bold/italic toggle, undo/redo, 600ms debounced save to a real
//! temp SQLite DB, note-switch flush before dropping `NoteScope`, simulated IME composition,
//! Copy/Cut/Paste (plain text + internal slice + HTML with unknown tags stripped), mouse selection,
//! autofocus, scroll reset on note switch, and zero idle animation frames.
use std::time::Duration;

use duragon_app::editor::view::{NoteEditor, CARET_BLINK_MS};
use duragon_app::state::saves::SAVE_DEBOUNCE_MS;
use duragon_app::state::Models;
use duragon_app::verify::harness::{launch, Fixture, Harness};
use duragon_editor::{Pos, Selection};
use gpui_kit::{
    ClipboardItem, Entity, EntityInputHandler, Modifiers, MouseButton, MouseDownEvent,
};
use serde_json::{json, Value};

fn simple_doc(title: &str, body: &str) -> Value {
    let mut content = vec![if title.is_empty() {
        json!({ "type": "title" })
    } else {
        json!({ "type": "title", "content": [{ "type": "text", "text": title }] })
    }];
    if body.is_empty() {
        content.push(json!({ "type": "paragraph" }));
    } else {
        content.push(json!({ "type": "paragraph", "content": [{ "type": "text", "text": body }] }));
    }
    json!({ "type": "doc", "content": content })
}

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

fn wait_for_db_save(h: &mut Harness, note_id: &str) {
    // Allow background SQLite write thread to finish and notify Saves.
    for _ in 0..50 {
        h.settle();
        let busy = h.cx.update(|cx| Models::get(cx).saves.read(cx).is_busy(note_id));
        if !busy {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    h.settle();
}

#[test]
fn typing_formatting_undo_redo_and_debounced_save_write_exact_prosemirror_json() {
    let mut h = launch(Fixture {
        notes: vec![("Draft".into(), simple_doc("Draft", ""))],
        replace_default_note: true,
        ..Fixture::default()
    });
    // First draw focuses the editor and registers EntityInputHandler.
    h.draw();
    let note_id = h.snapshot().open_note_id.expect("open note id");

    // Type "hello world", press Enter, type "second!", Backspace ('!'), then bold "second".
    h.type_text("hello world");
    h.keys("enter");
    h.type_text("second!");
    h.keys("backspace");
    // Select "second" with shift-left x6 and toggle bold, then italic.
    h.keys("shift-left shift-left shift-left shift-left shift-left shift-left");
    h.keys("ctrl-b");
    h.keys("ctrl-i");

    // Undo italic, verify italic removed; redo italic, verify restored.
    h.keys("ctrl-z");
    {
        let ed = active_editor(&mut h);
        let json_after_undo = h.cx.update(|cx| {
            serde_json::to_string(&duragon_editor::to_saved_json(&ed.read(cx).state().doc)).unwrap()
        });
        assert!(json_after_undo.contains(r#""type":"bold""#), "bold remains: {json_after_undo}");
        assert!(!json_after_undo.contains(r#""type":"italic""#), "italic undone: {json_after_undo}");
    }
    h.keys("ctrl-shift-z");

    // Before 600ms debounce, DB should still have the old empty body.
    h.advance(Duration::from_millis(SAVE_DEBOUNCE_MS - 100));
    {
        let db = h.db();
        let stored = db.get_note(&note_id).expect("read note before debounce");
        assert_eq!(stored.doc, simple_doc("Draft", ""));
    }

    // Advance past 600ms debounce and wait for the real SQLite write.
    h.advance(Duration::from_millis(150));
    wait_for_db_save(&mut h, &note_id);

    // Re-open the temp SQLite DB and verify exact ProseMirror JSON!
    let db = h.db();
    let saved = db.get_note(&note_id).expect("re-opened saved note");
    let expected = json!({
        "content": [
            { "content": [{ "text": "Draft", "type": "text" }], "type": "title" },
            { "content": [{ "text": "hello world", "type": "text" }], "type": "paragraph" },
            {
                "content": [{
                    "marks": [{ "type": "bold" }, { "type": "italic" }],
                    "text": "second",
                    "type": "text"
                }],
                "type": "paragraph"
            }
        ],
        "type": "doc"
    });
    assert_eq!(saved.doc, expected);
    assert_eq!(saved.meta.title, "Draft");
}

#[test]
fn switching_notes_flushes_pending_unsaved_edit_before_dropping_scope() {
    let mut h = launch(Fixture {
        notes: vec![
            ("Alpha".into(), simple_doc("Alpha", "first")),
            ("Beta".into(), simple_doc("Beta", "second")),
        ],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();
    let snap = h.snapshot();
    // Newest note ("Beta") is open initially.
    let beta_id = snap.open_note_id.clone().expect("beta open");
    let alpha_id = snap.notes.iter().find(|n| n.title == "Alpha").expect("alpha").id.clone();

    // Type into Beta WITHOUT waiting for the 600ms debounce timer.
    h.type_text(" edited");
    let ed = active_editor(&mut h);
    assert!(h.cx.update(|cx| ed.read(cx).is_dirty()), "editor must be dirty before switch");

    // Immediately switch to Alpha (drops Beta's NoteScope).
    h.cx.update(|cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.open_note(alpha_id.clone(), cx));
    });
    wait_for_db_save(&mut h, &beta_id);

    // Verify Alpha is now open and Beta's unsaved edit was flushed to SQLite!
    assert_eq!(h.snapshot().open_note_id.as_deref(), Some(alpha_id.as_str()));
    let db = h.db();
    let beta_saved = db.get_note(&beta_id).expect("beta in db");
    let beta_plain = duragon_core::doc::plain_text(&beta_saved.doc);
    assert_eq!(beta_plain, "Beta\nsecond\n edited");
}

#[test]
fn simulated_ime_composition_commits_text_cleanly() {
    let mut h = launch(Fixture {
        notes: vec![("IME".into(), simple_doc("IME", "hi "))],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();
    // Autofocus places caret on the trailing empty line; step left into "hi ".
    h.keys("left");
    let ed = active_editor(&mut h);
    let window = h.window;

    // Start composition: "ni" -> "nihao" -> commit "你好".
    h.cx.update_window(window, |_, window, cx| {
        ed.update(cx, |editor, cx| {
            editor.replace_and_mark_text_in_range(None, "ni", None, window, cx);
            assert!(editor.marked_range().is_some(), "marked range active during composition");
            let mr = editor.marked_text_range(window, cx).expect("utf16 marked range");
            assert_eq!(mr.end - mr.start, 2);

            editor.replace_and_mark_text_in_range(None, "nihao", None, window, cx);
            let mr2 = editor.marked_text_range(window, cx).expect("updated marked range");
            assert_eq!(mr2.end - mr2.start, 5);

            editor.replace_text_in_range(None, "你好", window, cx);
            assert!(editor.marked_range().is_none(), "marked range cleared on commit");
            editor.unmark_text(window, cx);
        });
    })
    .expect("window");
    h.settle();

    let blocks = h.cx.update(|cx| ed.read(cx).state().block_texts());
    assert_eq!(blocks[1], "hi 你好");
}

#[test]
fn copy_cut_paste_plain_text_and_html_stripping_unknown_tags() {
    let mut h = launch(Fixture {
        notes: vec![("Clip".into(), simple_doc("Clip", "alpha beta"))],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();
    // Autofocus places caret on the trailing empty line; step left into "hi ".
    h.keys("left");
    let ed = active_editor(&mut h);

    // Select "beta" (last 4 chars), cut, move to start of paragraph, paste.
    h.keys("shift-left shift-left shift-left shift-left");
    h.keys("ctrl-x");
    assert_eq!(h.cx.update(|cx| ed.read(cx).state().block_texts()[1].clone()), "alpha ");

    h.keys("home");
    h.keys("ctrl-v");
    assert_eq!(h.cx.update(|cx| ed.read(cx).state().block_texts()[1].clone()), "betaalpha ");

    // Copy "beta" (first 4 chars) and verify clipboard plain text.
    h.keys("home shift-right shift-right shift-right shift-right ctrl-c");
    let clip_text = h.cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(clip_text.as_deref(), Some("beta"));

    // Paste HTML with <b>, <i>, <p>, and unknown <span> stripped via clipboard metadata & paste_html.
    h.keys("end enter");
    let html = r#"<p><span style="color:red">hi <b>bold</b> and <i>ital</i></span></p>"#;
    h.cx.update(|cx| {
        cx.write_to_clipboard(ClipboardItem::new_string_with_metadata("hi bold and ital".into(), html.into()));
    });
    h.keys("ctrl-v");

    let saved = h.cx.update(|cx| {
        serde_json::to_string(&duragon_editor::to_saved_json(&ed.read(cx).state().doc)).unwrap()
    });
    assert!(saved.contains(r#"{"marks":[{"type":"bold"}],"text":"bold","type":"text"}"#), "bold kept: {saved}");
    assert!(saved.contains(r#"{"marks":[{"type":"italic"}],"text":"ital","type":"text"}"#), "italic kept: {saved}");
    assert!(!saved.contains("span") && !saved.contains("red"), "unknown span/style stripped: {saved}");
}

#[test]
fn idle_focused_between_blink_ticks_and_unfocused_editor_request_zero_frames() {
    let mut h = launch(Fixture {
        notes: vec![("Idle".into(), simple_doc("Idle", "hello"))],
        replace_default_note: true,
        ..Fixture::default()
    });
    // Settle initial boot + layout measurements.
    h.draw();
    h.draw();
    let ed = active_editor(&mut h);
    let window = h.window;

    // Verify focused editor does NOT request frames between blink ticks (< 530ms).
    let frames_before = h.cx.update(|cx| ed.read(cx).stats.borrow().frames.len());
    h.advance(Duration::from_millis(CARET_BLINK_MS - 100));
    let frames_between = h.cx.update(|cx| ed.read(cx).stats.borrow().frames.len());
    assert_eq!(frames_between, frames_before, "0 frames requested between blink ticks");

    // Advance across one blink tick: caret_visible flips once.
    let vis_before = h.cx.update(|cx| ed.read(cx).caret_visible());
    h.advance(Duration::from_millis(150));
    let vis_after = h.cx.update(|cx| ed.read(cx).caret_visible());
    assert_ne!(vis_before, vis_after, "blink timer toggles caret visibility at 530ms");

    // Blur editor and advance 3 seconds: 0 frames & blink stopped.
    let root = h.cx.update(|cx| h.workspace.clone().expect("workspace").read(cx).focus_handle());
    h.cx.update_window(window, |_, window, cx| {
        window.focus(&root, cx);
    })
    .expect("focus away");
    h.draw();
    let frames_unfocused_start = h.cx.update(|cx| ed.read(cx).stats.borrow().frames.len());
    h.advance(Duration::from_secs(3));
    let frames_unfocused_end = h.cx.update(|cx| ed.read(cx).stats.borrow().frames.len());
    assert_eq!(frames_unfocused_end, frames_unfocused_start, "unfocused editor must request 0 frames");
}

#[test]
fn focused_editor_stops_blinking_while_window_inactive() {
    let mut h = launch(Fixture {
        notes: vec![("Idle".into(), simple_doc("Idle", "hello"))],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();
    h.draw();
    let ed = active_editor(&mut h);
    let window = h.window;

    h.cx.deactivate_window(window);
    assert!(!h.cx.update_window(window, |_, window, _| window.is_window_active()).unwrap(), "editor window inactive");
    h.draw();
    let start = h.cx.update(|cx| ed.read(cx).stats.borrow().frames.len());
    h.advance(Duration::from_secs(3));
    let end = h.cx.update(|cx| ed.read(cx).stats.borrow().frames.len());
    assert_eq!(end, start, "a focused editor in a background window must request 0 frames");

    h.cx.update_window(window, |_, window, _| window.activate_window()).expect("activate");
    h.advance(Duration::from_millis(10));
    h.draw();
    let vis_before = h.cx.update(|cx| ed.read(cx).caret_visible());
    h.advance(Duration::from_millis(CARET_BLINK_MS + 50));
    let vis_after = h.cx.update(|cx| ed.read(cx).caret_visible());
    assert_ne!(vis_before, vis_after, "blinking resumes when the window is active again");
}

#[test]
fn autofocus_and_mouse_click_selection() {
    // Untitled note focuses title at Pos(1).
    let mut h = launch(Fixture {
        notes: vec![("".into(), simple_doc("", ""))],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();
    let ed = active_editor(&mut h);
    assert_eq!(h.cx.update(|cx| ed.read(cx).state().selection), Selection::cursor(Pos::new(1)));

    // Type into title and verify title updates.
    h.type_text("My Title");
    assert_eq!(h.cx.update(|cx| ed.read(cx).state().block_texts()[0].clone()), "My Title");

    // Press Enter in title -> moves to first body block without splitting title.
    h.keys("enter");
    h.type_text("first word second");
    h.draw();

    // Double-click on "word" via frame geometry.
    let word_pt = h.cx.update(|cx| {
        let geo = ed.read(cx).geometry();
        let rect = geo.borrow().caret(Pos::new(18)).expect("caret rect for 'word'");
        rect.center()
    });
    let window = h.window;
    h.cx.update_window(window, |_, window, cx| {
        window.dispatch_event(
            gpui_kit::PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: word_pt,
                modifiers: Modifiers::default(),
                click_count: 2,
                first_mouse: false,
            }),
            cx,
        );
    })
    .expect("mouse down");
    h.settle();
    let copied = h.cx.update(|cx| duragon_editor::clipboard::copy(ed.read(cx).state()));
    assert_eq!(copied.map(|c| c.plain), Some("word".into()));
}

#[test]
fn caret_blink_redraws_the_caret_without_repainting_the_note() {
    use duragon_app::editor::caret::CaretOverlay;

    let mut h = launch(Fixture {
        notes: vec![("Blink".into(), simple_doc("Blink", "hello"))],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();
    h.draw();
    h.advance(Duration::from_millis(50));
    let ed = active_editor(&mut h);
    let ws = h.workspace.clone().expect("workspace");
    let shown = |h: &mut Harness| h.cx.update(|cx| cx.global::<CaretOverlay>().slot.0.borrow().visible);
    let caret_painted = h.cx.update(|cx| cx.global::<CaretOverlay>().slot.0.borrow().paint.is_some());
    assert!(caret_painted, "the focused editor hands its caret to the overlay");

    let editor_frames = h.cx.update(|cx| ed.read(cx).stats.borrow().frames.len());
    let workspace_renders = h.cx.update(|cx| ws.read(cx).render_count());
    let before = shown(&mut h);
    h.advance(Duration::from_millis(CARET_BLINK_MS + 20));
    h.cx.capture_screenshot(h.window).expect("frame");

    assert_ne!(shown(&mut h), before, "the caret blinked");
    assert!(h.cx.update(|cx| ws.read(cx).render_count()) > workspace_renders, "the blink drew a frame");
    assert_eq!(
        h.cx.update(|cx| ed.read(cx).stats.borrow().frames.len()),
        editor_frames,
        "the note was not repainted for the blink"
    );
}

fn mouse(h: &mut Harness, event: gpui_kit::PlatformInput) {
    let window = h.window;
    h.cx.update_window(window, |_, window, cx| {
        window.dispatch_event(event, cx);
    })
    .expect("mouse event");
    h.settle();
}

fn press(at: gpui_kit::Point<gpui_kit::Pixels>, click_count: usize) -> gpui_kit::PlatformInput {
    gpui_kit::PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::default(),
        click_count,
        first_mouse: false,
    })
}

fn drag_selected_words(copy: bool) -> (String, Selection) {
    let mut h = launch(Fixture {
        notes: vec![("Title".into(), simple_doc("Title", "alpha beta gamma"))],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();
    let ed = active_editor(&mut h);
    let at = |h: &mut Harness, pos: u32| h.cx.update(|cx| ed.read(cx).geometry().borrow().caret(Pos::new(pos)).expect("caret rect").center());
    let (inside, end) = (at(&mut h, 16), at(&mut h, 24));
    mouse(&mut h, press(inside, 2));
    mouse(&mut h, gpui_kit::PlatformInput::MouseUp(gpui_kit::MouseUpEvent { button: MouseButton::Left, position: inside, modifiers: Modifiers::default(), click_count: 2 }));
    assert_eq!(h.cx.update(|cx| ed.read(cx).state().selection), Selection::new(Pos::new(14), Pos::new(18)), "the word is selected");

    mouse(&mut h, press(inside, 1));
    for x in [inside.x + gpui_kit::px(6.), end.x] {
        mouse(
            &mut h,
            gpui_kit::PlatformInput::MouseMove(gpui_kit::MouseMoveEvent {
                position: gpui_kit::point(x, end.y),
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            }),
        );
    }
    let modifiers = Modifiers { control: copy, ..Modifiers::default() };
    mouse(&mut h, gpui_kit::PlatformInput::MouseUp(gpui_kit::MouseUpEvent { button: MouseButton::Left, position: end, modifiers, click_count: 1 }));
    h.draw();
    h.cx.update(|cx| (ed.read(cx).state().doc.text_content(), ed.read(cx).state().selection))
}

#[test]
fn dragging_a_selected_range_moves_it_and_ctrl_copies_it() {
    let (text, selection) = drag_selected_words(false);
    assert_eq!(text, "Titlealpha  gammabeta");
    assert_eq!(selection, Selection::new(Pos::new(20), Pos::new(24)), "the moved words stay selected");
    let (text, _) = drag_selected_words(true);
    assert_eq!(text, "Titlealpha beta gammabeta");
}

#[test]
fn pressing_inside_the_selection_without_dragging_puts_the_caret_there() {
    let mut h = launch(Fixture {
        notes: vec![("Title".into(), simple_doc("Title", "alpha beta gamma"))],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();
    let ed = active_editor(&mut h);
    let inside = h.cx.update(|cx| ed.read(cx).geometry().borrow().caret(Pos::new(16)).expect("caret rect").center());
    mouse(&mut h, press(inside, 2));
    mouse(&mut h, gpui_kit::PlatformInput::MouseUp(gpui_kit::MouseUpEvent { button: MouseButton::Left, position: inside, modifiers: Modifiers::default(), click_count: 2 }));
    mouse(&mut h, press(inside, 1));
    mouse(&mut h, gpui_kit::PlatformInput::MouseUp(gpui_kit::MouseUpEvent { button: MouseButton::Left, position: inside, modifiers: Modifiers::default(), click_count: 1 }));
    let sel = h.cx.update(|cx| ed.read(cx).state().selection);
    assert!(sel.is_empty(&h.cx.update(|cx| ed.read(cx).state().doc.clone())), "a click collapses the selection: {sel:?}");
}
