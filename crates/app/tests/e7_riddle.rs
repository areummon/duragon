//! End-to-end integration tests for Unit E7: Riddle editor side (anchors, ChangeWatch, addressing,
//! inline answers, per-note `Threads`, `hasOpenQuestion` recomputation, and `collapse_on_type`).
#![cfg(feature = "test-support")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use duragon_app::services::Services;
use duragon_app::state::Models;
use duragon_app::verify::harness::{launch, Fixture};
use duragon_core::model::{ThreadKind, ThreadStatus};
use duragon_editor::{Origin, Pos, Selection};
use gpui_kit::Focusable;
use serde_json::{json, Value};

fn write_fake_claude(dir: &Path, reply_json: &Value) -> PathBuf {
    let wrapped = json!({
        "type": "result",
        "is_error": false,
        "result": "",
        "structured_output": reply_json,
    })
    .to_string();
    let path = dir.join("fake-claude");
    let script = format!("#!/bin/sh\ncat >/dev/null\ncat <<'DURAGON_EOF'\n{wrapped}\nDURAGON_EOF\n");
    std::fs::write(&path, script).expect("write fake claude");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

fn blank_note_doc(title: &str) -> Value {
    json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": title }] },
            { "type": "paragraph" }
        ]
    })
}

#[test]
fn addressed_line_enter_runs_fake_claude_shows_inline_answer_and_saves_without_widget() {
    let mut h = launch(Fixture {
        notes: vec![("Riddle Note".into(), blank_note_doc("Riddle Note"))],
        replace_default_note: true,
        ..Fixture::default()
    });
    let tmp = tempfile::tempdir().expect("temp dir");
    let fake_bin = write_fake_claude(
        tmp.path(),
        &json!({
            "message": "A monad sequences computations that carry context.",
            "draw": false,
            "sources": [],
            "symbols": []
        }),
    );

    h.cx.allow_parking();
    h.cx.update(|cx| {
        cx.global_mut::<Services>().ai.bin = Some(fake_bin);
    });
    h.draw();

    // Focus editor, place caret in the body paragraph, type an addressed line, and press Enter.
    let note_id = h.snapshot().open_note_id.expect("open note");
    h.cx.update_window(h.window, |_, window, cx| {
        let editor = Models::get(cx)
            .session
            .read(cx)
            .scope()
            .and_then(|s| s.editor.clone())
            .expect("editor");
        let fh = editor.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        editor.update(cx, |ed, cx| {
            let b1_start = Pos::new(ed.state().doc.child(0).size() + 1);
            let mut tr = ed.state().tr(Origin::Input, ed.now_ms());
            tr.insert_text("Hey Duragon, what is a monad?", Some((b1_start, b1_start)))
                .expect("insert addressed line");
            let end = Pos::new(b1_start.get() + "Hey Duragon, what is a monad?".len() as u32);
            tr.set_selection(Selection::cursor(end));
            ed.dispatch(tr, cx);
        });
    })
    .expect("type addressed line");

    // Press Enter -> triggers ChangeWatch immediate Reaction::Answer -> flushes save -> runs fake claude.
    h.keys("enter");

    // Wait for CoreEvent::Thread to land from the fake CLI subprocess.
    let mut reply_id: Option<String> = None;
    for _ in 0..250 {
        h.cx.run_until_parked();
        let found = h.cx.update(|cx| {
            let scope = Models::get(cx).session.read(cx).scope()?;
            let th = scope.threads.read(cx);
            th.list
                .iter()
                .find(|t| t.kind == ThreadKind::Reply)
                .map(|t| (t.id.clone(), t.quote.clone(), t.messages.len()))
        });
        if let Some((id, quote, msg_count)) = found {
            assert_eq!(quote, "Hey Duragon, what is a monad?");
            assert!(msg_count >= 1, "reply thread should have the mind's message");
            reply_id = Some(id);
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let reply_id = reply_id.expect("fake claude reply thread never arrived");

    // Draw a frame so NoteEditor computes Decorations and mounts the InlineAnswer widget.
    h.draw();
    let snap = h.snapshot();
    let ed_snap = snap.editor.as_ref().expect("editor snap");
    let expected_widget = format!("inline-answer:{reply_id}");
    assert!(
        ed_snap.widgets.contains(&expected_widget),
        "AppSnapshot must show InlineAnswer widget `{expected_widget}`, got: {:?}",
        ed_snap.widgets
    );
    assert_eq!(snap.threads.open_count, 1);

    // Flush the editor save and verify the saved doc JSON in SQLite contains NO widget and includes
    // the trailing empty line.
    h.advance(Duration::from_millis(700));
    h.cx.update(|cx| {
        if let Some(ed) = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()) {
            ed.update(cx, |e, cx| e.flush_sync(cx));
        }
    });
    let saved_note = h.db().get_note(&note_id).expect("read saved note");
    let saved_str = serde_json::to_string(&saved_note.doc).expect("serialize doc");
    assert!(
        !saved_str.contains("inline-answer") && !saved_str.contains("InlineAnswer") && !saved_str.contains("widget"),
        "saved doc JSON must never contain widgets: {saved_str}"
    );
    let content = saved_note
        .doc
        .get("content")
        .and_then(Value::as_array)
        .expect("doc content array");
    // Expected: [title, paragraph("Hey Duragon, what is a monad?"), paragraph() (quiet/trailing line)]
    assert!(
        content.len() >= 3,
        "saved doc should include the trailing empty line after the addressed line, got: {saved_str}"
    );
    assert_eq!(content.last().and_then(|n| n.get("type")).and_then(Value::as_str), Some("paragraph"));
    assert!(
        content.last().and_then(|n| n.get("content")).is_none(),
        "last saved block should be an empty paragraph"
    );
}

#[test]
fn has_open_question_recomputes_accurately_across_multiple_threads_p2_f7() {
    let mut h = launch(Fixture {
        notes: vec![("Multi Thread".into(), blank_note_doc("Multi Thread"))],
        open_threads: vec![
            ("Multi Thread".into(), "first quote".into()),
            ("Multi Thread".into(), "second quote".into()),
        ],
        replace_default_note: true,
        ..Fixture::default()
    });

    let note_id = h.snapshot().open_note_id.expect("open note");
    assert!(
        h.snapshot()
            .notes
            .iter()
            .find(|n| n.id == note_id)
            .expect("note row")
            .has_open_question,
        "note with 2 open threads must have has_open_question = true"
    );

    // Grab both thread IDs from the open NoteScope::threads.
    let (t1, t2) = h.cx.update(|cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.read(cx);
        assert_eq!(th.open_count(), 2);
        (th.list[0].id.clone(), th.list[1].id.clone())
    });

    // Resolving the first thread must keep has_open_question = true because the second is still open.
    h.cx.update(|cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        th.update(cx, |t, cx| t.set_status(t1.clone(), ThreadStatus::Resolved, cx));
    });
    h.settle();
    assert!(
        h.snapshot()
            .notes
            .iter()
            .find(|n| n.id == note_id)
            .expect("note row")
            .has_open_question,
        "resolving 1 of 2 open threads must keep has_open_question = true"
    );

    // Resolving the second thread must flip has_open_question = false.
    h.cx.update(|cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        th.update(cx, |t, cx| t.set_status(t2.clone(), ThreadStatus::Resolved, cx));
    });
    h.settle();
    assert!(
        !h.snapshot()
            .notes
            .iter()
            .find(|n| n.id == note_id)
            .expect("note row")
            .has_open_question,
        "resolving the last open thread must set has_open_question = false"
    );
}

#[test]
fn typing_emits_typed_and_collapses_unpinned_open_thread_but_keeps_pinned() {
    let mut h = launch(Fixture {
        notes: vec![("Collapse Note".into(), blank_note_doc("Collapse Note"))],
        open_threads: vec![("Collapse Note".into(), "some quote".into())],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();

    let thread_id = h.cx.update(|cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        let id = th.read(cx).list[0].id.clone();
        th.update(cx, |t, cx| t.open_thread(Some(id.clone()), cx));
        id
    });
    assert_eq!(h.snapshot().threads.open_id.as_deref(), Some(thread_id.as_str()));

    // Typing in the editor emits EditorEvent::Typed and collapses the unpinned open thread.
    h.cx.update(|cx| {
        let ed = Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap();
        ed.update(cx, |e, cx| {
            let pos = e.state().selection.head(&e.state().doc);
            let mut tr = e.state().tr(Origin::Input, e.now_ms());
            tr.insert_text("a", Some((pos, pos))).expect("type a");
            e.dispatch(tr, cx);
        });
    });
    h.settle();
    assert_eq!(
        h.snapshot().threads.open_id,
        None,
        "typing must collapse an unpinned open thread"
    );

    // Pin the thread, reopen it, and type again: pinned thread must stay open.
    h.cx.update(|cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        th.update(cx, |t, cx| {
            t.toggle_pin(thread_id.clone(), cx);
            t.open_thread(Some(thread_id.clone()), cx);
        });
    });
    h.cx.update(|cx| {
        let ed = Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap();
        ed.update(cx, |e, cx| {
            let pos = e.state().selection.head(&e.state().doc);
            let mut tr = e.state().tr(Origin::Input, e.now_ms());
            tr.insert_text("b", Some((pos, pos))).expect("type b");
            e.dispatch(tr, cx);
        });
    });
    h.settle();
    assert_eq!(
        h.snapshot().threads.open_id.as_deref(),
        Some(thread_id.as_str()),
        "typing must NOT collapse a pinned open thread"
    );
}

#[test]
fn inline_answer_reply_enter_and_backspace_submit_without_editing_note() {
    use duragon_core::events::CoreEvent;
    use duragon_core::model::{Author, DrawingState, Message, Thread};

    let quote = "Hey Duragon, explain osmosis.";
    let doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Inline Reply Note" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": quote }] },
            { "type": "paragraph" }
        ]
    });
    let mut h = launch(Fixture {
        notes: vec![("Inline Reply Note".into(), doc)],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();

    let note_id = h.snapshot().open_note_id.expect("open note");
    let tid = "inline-reply-thread".to_string();
    let reply_thread = Thread {
        id: tid.clone(),
        note_id: note_id.clone(),
        quote: quote.into(),
        status: ThreadStatus::Open,
        kind: ThreadKind::Reply,
        created_at: 1000,
        pinned: false,
        messages: vec![Message {
            id: "inline-reply-msg-1".into(),
            note_id: note_id.clone(),
            thread_id: Some(tid.clone()),
            author: Author::Riddled,
            text: "Water moves across a semipermeable membrane.".into(),
            created_at: 1001,
            drawing: DrawingState::None,
            svg: None,
            sources: Vec::new(),
            trimmed: false,
            symbols: Vec::new(),
        }],
    };
    h.cx.update(|cx| {
        duragon_app::events::route(CoreEvent::Thread(reply_thread), cx);
    });
    h.settle();

    // Open the inline answer in the main pane so InlineAnswerView mounts ThreadCard and autofocuses it.
    let tid_open = tid.clone();
    h.cx.update(|cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        th.update(cx, |t, cx| t.open_thread(Some(tid_open), cx));
    });
    for _ in 0..4 {
        h.draw();
    }

    let doc_before = h.cx.update(|cx| {
        let ed = Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap();
        ed.read(cx).state().doc.clone()
    });

    // Type a reply with a typo, fix it with Backspace, and submit with Enter.
    h.cx.update_window(h.window.into(), |_, window, cx| {
        for key in ["o", "k", "x", "backspace", "enter"] {
            let mut ks = gpui_kit::Keystroke::parse(key).expect("parse keystroke");
            if key.len() == 1 {
                ks.key_char = Some(key.to_string());
            }
            window.dispatch_event(
                gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
                    keystroke: ks,
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
        }
        window.refresh();
    })
    .unwrap();
    h.settle();

    let (messages, replying, doc_after) = h.cx.update(|cx| {
        let scope = Models::get(cx).session.read(cx).scope().unwrap();
        let th = scope.threads.read(cx);
        let t = th.find(&tid).expect("thread").clone();
        let rep = th.replying.contains(&tid);
        let ed = scope.editor.clone().unwrap();
        let d = ed.read(cx).state().doc.clone();
        (t.messages, rep, d)
    });

    assert_eq!(doc_after, doc_before, "replying in an inline answer must not edit the note");
    assert_eq!(messages.len(), 2, "Enter in inline answer must append the user's reply");
    assert_eq!(messages[1].author, Author::You);
    assert_eq!(messages[1].text, "ok");
    assert!(replying, "Enter in inline answer must start the reply AI task");
}
