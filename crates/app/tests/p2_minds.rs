//! Parity2 `minds` unit: thread layers, chat counts and draft, copy format, quiet pruning,
//! and the thread, margin and editor interactions that audit entries M2 to M21 describe.
#![cfg(feature = "test-support")]

use std::time::Duration;

use duragon_app::state::threads::QUIET_MS;
use duragon_app::state::{Layer, Modal, Models, Threads};
use duragon_app::verify::harness::{launch_with, Fixture, Harness, Root};
use duragon_app::views::chat::ChatPanel;
use duragon_core::events::CoreEvent;
use duragon_core::model::{Author, DrawingState, Message, Thread, ThreadKind, ThreadStatus};
use gpui_kit::{px, size, Entity};
use serde_json::json;

const QUOTE: &str = "Photosynthesis happens in the mitochondria.";

fn launch_wide(fixture: Fixture) -> Harness {
    launch_with(fixture, Root::App, size(px(1280.), px(860.)))
}

fn note_with_quote() -> Fixture {
    let doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Biology" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": format!("Start. {QUOTE} End.") }] }
        ]
    });
    Fixture {
        notes: vec![("Biology".into(), doc)],
        open_threads: vec![("Biology".into(), QUOTE.into())],
        replace_default_note: true,
        ..Fixture::default()
    }
}

fn msg(id: &str, note: &str, thread: &str, author: Author, text: &str) -> Message {
    Message {
        id: id.into(),
        note_id: note.into(),
        thread_id: Some(thread.into()),
        author,
        text: text.into(),
        drawing: DrawingState::None,
        svg: None,
        sources: Vec::new(),
        symbols: Vec::new(),
        trimmed: false,
        created_at: 1,
    }
}

fn threads_of(h: &mut Harness) -> Entity<Threads> {
    h.cx.update_window(h.window, |_, _, cx| Models::get(cx).session.read(cx).scope().unwrap().threads.clone())
        .expect("threads")
}

fn first_thread_id(h: &mut Harness) -> String {
    let th = threads_of(h);
    h.cx.update(|cx| th.read(cx).list[0].id.clone())
}

fn layers(h: &mut Harness) -> Vec<String> {
    h.snapshot().layers
}

fn open_full(h: &mut Harness, tid: &str) {
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::ThreadFull(tid.into())), window, cx));
    })
    .expect("open full");
    h.draw();
}

#[test]
fn resolving_a_thread_closes_its_full_screen_dialog_and_fold() {
    let mut h = launch_wide(note_with_quote());
    h.draw().advance(Duration::from_millis(500));
    let tid = first_thread_id(&mut h);
    let th = threads_of(&mut h);
    h.cx.update_window(h.window, |_, window, cx| th.update(cx, |t, cx| t.open_thread_in(Some(tid.clone()), window, cx)))
        .expect("fold");
    open_full(&mut h, &tid);
    assert!(layers(&mut h).iter().any(|l| l == &format!("modal:thread:{tid}")));

    h.cx.update(|cx| th.update(cx, |t, cx| t.set_status(tid.clone(), ThreadStatus::Resolved, cx)));
    h.draw();
    let after = layers(&mut h);
    assert!(!after.iter().any(|l| l.contains(&tid)), "dialog and fold must close on resolve: {after:?}");
}

#[test]
fn make_a_note_style_close_and_typing_drop_stale_thread_layers() {
    let mut h = launch_wide(note_with_quote());
    h.draw().advance(Duration::from_millis(500));
    let tid = first_thread_id(&mut h);
    let th = threads_of(&mut h);
    h.cx.update_window(h.window, |_, window, cx| th.update(cx, |t, cx| t.open_thread_in(Some(tid.clone()), window, cx)))
        .expect("fold");
    h.draw();
    assert!(layers(&mut h).iter().any(|l| l == &format!("thread-fold:{tid}")));
    h.cx.update(|cx| th.update(cx, |t, cx| t.collapse_on_type(cx)));
    h.draw();
    assert!(!layers(&mut h).iter().any(|l| l.contains(&tid)), "typing folds the layer too");
}

#[test]
fn switching_notes_drops_thread_layers() {
    let mut h = launch_wide(note_with_quote());
    h.draw().advance(Duration::from_millis(500));
    let tid = first_thread_id(&mut h);
    open_full(&mut h, &tid);
    h.cx.update(|cx| {
        let models = Models::cloned(cx);
        models.session.update(cx, |s, cx| s.new_note("Other".into(), cx));
    });
    h.cx.allow_parking();
    for _ in 0..50 {
        h.settle();
        std::thread::sleep(Duration::from_millis(20));
        if !layers(&mut h).iter().any(|l| l.contains("thread")) {
            break;
        }
    }
    assert!(!layers(&mut h).iter().any(|l| l.contains("thread")), "{:?}", layers(&mut h));
}

#[test]
fn chat_header_counts_follow_resolve_and_dismiss_live() {
    let mut h = launch_wide(note_with_quote());
    h.draw().advance(Duration::from_millis(500));
    let tid = first_thread_id(&mut h);
    let th = threads_of(&mut h);
    assert_eq!(h.cx.update(|cx| ChatPanel::thread_counts(cx)), (1, 1));
    h.cx.update(|cx| th.update(cx, |t, cx| t.set_status(tid.clone(), ThreadStatus::Dismissed, cx)));
    assert_eq!(h.cx.update(|cx| ChatPanel::thread_counts(cx)), (1, 0));
}

#[test]
fn copied_thread_text_has_no_quote_header_and_keeps_message_text_verbatim() {
    let thread = Thread {
        id: "t".into(),
        note_id: "n".into(),
        kind: ThreadKind::Question,
        quote: "a quote".into(),
        status: ThreadStatus::Open,
        pinned: false,
        created_at: 1,
        messages: vec![
            msg("m1", "n", "t", Author::Riddled, "  first  "),
            msg("m2", "n", "t", Author::You, "second\n"),
        ],
    };
    assert_eq!(Threads::thread_text(&thread, "Muse"), "Muse:   first  \n\nYou: second\n");
}

#[test]
fn suggestion_chip_clears_a_half_typed_draft() {
    let mut h = launch_wide(Fixture::default());
    h.draw();
    let ws = h.workspace.clone().expect("workspace");
    h.cx.allow_parking();
    h.cx.update_window(h.window, |_, window, cx| {
        ws.update(cx, |w, cx| {
            w.chat.update(cx, |c, cx| {
                c.set_draft("half typed", cx);
                c.submit(Some("What should I work on next?".into()), window, cx);
            })
        });
    })
    .expect("chip");
    assert_eq!(h.cx.update(|cx| ws.read(cx).chat.read(cx).draft(cx)), "");
}

#[test]
fn quiet_marks_older_than_the_window_are_pruned_on_the_next_push() {
    let mut h = launch_wide(note_with_quote());
    h.draw();
    let th = threads_of(&mut h);
    let note_id = h.snapshot().open_note_id.unwrap();
    let quiet = |target: &str| CoreEvent::Quiet { note_id: note_id.clone(), target: target.into() };
    h.cx.update(|cx| th.update(cx, |t, cx| t.apply(quiet("a"), cx)));
    h.advance(Duration::from_millis(QUIET_MS + 100));
    h.cx.update(|cx| th.update(cx, |t, cx| t.apply(quiet("b"), cx)));
    let targets: Vec<String> = h.cx.update(|cx| th.read(cx).quiet.iter().map(|q| q.target.clone()).collect());
    assert_eq!(targets, vec!["b".to_string()]);
}

