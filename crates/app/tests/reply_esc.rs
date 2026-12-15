//! Esc inside a focused AI reply surface hands focus back to the note.
#![cfg(feature = "test-support")]

use std::time::Duration;

use duragon_app::state::{Layer, Modal, Models};
use duragon_app::verify::harness::{launch_with, Fixture, Harness, Root};
use gpui_kit::{px, size, FocusHandle, Focusable};
use serde_json::json;

const QUOTE: &str = "Water boils at 90 degrees.";

fn harness() -> Harness {
    let doc = json!({ "type": "doc", "content": [
        { "type": "title", "content": [{ "type": "text", "text": "Keys" }] },
        { "type": "paragraph", "content": [{ "type": "text", "text": QUOTE }] },
    ]});
    let mut h = launch_with(
        Fixture {
            notes: vec![("Keys".into(), doc)],
            replace_default_note: true,
            open_threads: vec![("Keys".into(), QUOTE.into())],
            ..Fixture::default()
        },
        Root::App,
        size(px(1280.), px(860.)),
    );
    h.cx.update_window(h.window, |_, w, _| w.activate_window()).expect("activate");
    h.settle();
    h.draw();
    h
}

fn note_focus(h: &mut Harness) -> FocusHandle {
    h.cx.update(|cx| {
        let ed = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
        ed.read(cx).focus_handle(cx)
    })
}

fn thread_id(h: &mut Harness) -> String {
    h.cx.update(|cx| {
        let scope = Models::get(cx).session.read(cx).scope().cloned().expect("scope");
        let id = scope.threads.read(cx).list.first().expect("seeded thread").id.clone();
        id
    })
}

fn is_focused(h: &mut Harness, handle: &FocusHandle) -> bool {
    h.cx.update_window(h.window, |_, window, _| handle.is_focused(window)).expect("window")
}

fn settle_frames(h: &mut Harness) {
    for _ in 0..40 {
        h.advance(Duration::from_millis(16));
        h.draw();
    }
}

#[test]
fn escape_in_a_margin_thread_reply_returns_to_the_note() {
    let mut h = harness();
    let tid = thread_id(&mut h);
    let note = note_focus(&mut h);
    h.cx.update_window(h.window, |_, window, cx| {
        let threads = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        threads.update(cx, |t, cx| t.open_thread_in(Some(tid.clone()), window, cx));
    })
    .expect("open thread");
    h.draw();
    h.advance(Duration::from_millis(1600));
    let ws = h.workspace.clone().expect("workspace");
    let reply = h.cx.update(|cx| ws.read(cx).page.read(cx).margin.read(cx).card_for(&tid).expect("card").read(cx).focus_handle(cx));
    h.cx.update_window(h.window, |_, window, cx| window.focus(&reply, cx)).expect("focus reply");
    h.settle();
    h.draw();
    assert!(is_focused(&mut h, &reply), "the reply field has focus");
    h.keys("escape");
    settle_frames(&mut h);
    assert!(is_focused(&mut h, &note), "Esc in the reply returns focus to the note");
}

#[test]
fn escape_in_the_thread_dialog_reply_returns_to_the_note() {
    let mut h = harness();
    let tid = thread_id(&mut h);
    let note = note_focus(&mut h);
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::ThreadFull(tid.clone())), window, cx));
    })
    .expect("open dialog");
    h.settle();
    h.advance(Duration::from_millis(700));
    h.draw();
    for _ in 0..3 {
        h.keys("tab");
        h.draw();
    }
    assert!(!is_focused(&mut h, &note), "focus sits inside the dialog");
    h.keys("escape");
    settle_frames(&mut h);
    assert!(is_focused(&mut h, &note), "Esc in the dialog reply returns focus to the note");
}

#[test]
fn escape_in_the_chat_composer_returns_to_the_note() {
    let mut h = harness();
    let note = note_focus(&mut h);
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Chat, window, cx));
    })
    .expect("open chat");
    h.settle();
    h.advance(Duration::from_millis(700));
    h.draw();
    assert!(!is_focused(&mut h, &note), "chat took focus");
    h.keys("escape");
    settle_frames(&mut h);
    assert!(is_focused(&mut h, &note), "Esc in the chat returns focus to the note");
}

#[test]
fn escape_in_an_inline_answer_reply_returns_to_the_note() {
    use duragon_core::events::CoreEvent;
    use duragon_core::model::{Author, DrawingState, Message, Thread, ThreadKind, ThreadStatus};

    let quote = "Hey Duragon, explain osmosis.";
    let doc = json!({ "type": "doc", "content": [
        { "type": "title", "content": [{ "type": "text", "text": "Inline" }] },
        { "type": "paragraph", "content": [{ "type": "text", "text": quote }] },
        { "type": "paragraph" },
    ]});
    let mut h = launch_with(
        Fixture { notes: vec![("Inline".into(), doc)], replace_default_note: true, ..Fixture::default() },
        Root::App,
        size(px(1280.), px(860.)),
    );
    h.cx.update_window(h.window, |_, w, _| w.activate_window()).expect("activate");
    h.draw();
    let note_id = h.snapshot().open_note_id.expect("open note");
    let tid = "inline-reply-thread".to_string();
    let thread = Thread {
        id: tid.clone(),
        note_id: note_id.clone(),
        quote: quote.into(),
        status: ThreadStatus::Open,
        kind: ThreadKind::Reply,
        created_at: 1000,
        pinned: false,
        messages: vec![Message {
            id: "m1".into(),
            note_id,
            thread_id: Some(tid.clone()),
            author: Author::Riddled,
            text: "Water moves across a membrane.".into(),
            created_at: 1001,
            drawing: DrawingState::None,
            svg: None,
            sources: Vec::new(),
            trimmed: false,
            symbols: Vec::new(),
        }],
    };
    h.cx.update(|cx| duragon_app::events::route(CoreEvent::Thread(thread), cx));
    h.settle();
    let note = note_focus(&mut h);
    h.cx.update_window(h.window, |_, window, cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        th.update(cx, |t, cx| t.open_thread_in(Some(tid.clone()), window, cx));
    })
    .expect("open inline answer");
    for _ in 0..4 {
        h.draw();
    }
    assert!(!is_focused(&mut h, &note), "the inline reply field took focus");
    h.keys("escape");
    settle_frames(&mut h);
    assert!(is_focused(&mut h, &note), "Esc in the inline answer returns focus to the note");
}
