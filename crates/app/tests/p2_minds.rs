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
use gpui_kit::{px, size, Entity, Focusable};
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
        context: String::new(),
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


fn long_thread(note_id: &str) -> Thread {
    let line = "Chloroplasts hold the pigment that catches light and starts the whole chain of sugar making. ";
    Thread {
        id: "long".into(),
        note_id: note_id.into(),
        kind: ThreadKind::Question,
        quote: QUOTE.into(),
        context: String::new(),
        status: ThreadStatus::Open,
        pinned: false,
        created_at: 5,
        messages: (0..14)
            .map(|i| {
                let who = if i % 2 == 0 { Author::Riddled } else { Author::You };
                msg(&format!("m{i}"), note_id, "long", who, &line.repeat(3))
            })
            .collect(),
    }
}

#[test]
fn opening_a_long_thread_lands_on_its_newest_message() {
    let mut h = launch_wide(note_with_quote());
    h.draw().advance(Duration::from_millis(500));
    let note_id = h.snapshot().open_note_id.unwrap();
    let th = threads_of(&mut h);
    h.cx.update(|cx| {
        th.update(cx, |t, cx| {
            t.list.clear();
            t.seed_thread(long_thread(&note_id), false, cx);
        })
    });
    h.cx.update_window(h.window, |_, window, cx| th.update(cx, |t, cx| t.open_thread_in(Some("long".into()), window, cx)))
        .expect("open");
    for _ in 0..4 {
        h.draw();
    }
    let ws = h.workspace.clone().expect("workspace");
    let card = h.cx.update(|cx| ws.read(cx).page.read(cx).margin.read(cx).card_for("long").expect("card"));
    let (offset, max) = h.cx.update(|cx| card.read(cx).scroll_extent());
    assert!(max > 50.0, "thread must overflow to test scrolling, max={max}");
    assert!((max - offset).abs() < 2.0, "opened thread must sit at its end: offset={offset} max={max}");
}

#[test]
fn clicking_anchored_text_opens_the_thread_and_places_the_caret_there() {
    let mut h = launch_wide(note_with_quote());
    h.draw().advance(Duration::from_millis(500));
    h.draw();
    let tid = first_thread_id(&mut h);
    let ed = h.cx.update(|cx| Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap());
    let (range, pt, before) = h.cx.update(|cx| {
        let e = ed.read(cx);
        let range = e.anchor_range(&tid).expect("anchor");
        let pt = e.geometry().borrow().caret(duragon_editor::Pos::new(range.start.get() + 4)).expect("caret").center();
        (range, pt, e.state().selection.head(&e.state().doc))
    });
    h.cx.update_window(h.window, |_, window, cx| {
        window.dispatch_event(
            gpui_kit::PlatformInput::MouseDown(gpui_kit::MouseDownEvent {
                button: gpui_kit::MouseButton::Left,
                position: pt,
                modifiers: gpui_kit::Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
    })
    .expect("click");
    h.settle();
    assert_eq!(h.snapshot().threads.open_id.as_deref(), Some(tid.as_str()));
    let head = h.cx.update(|cx| ed.read(cx).state().selection.head(&ed.read(cx).state().doc));
    assert_ne!(head, before, "the caret must move");
    assert!(head >= range.start && head <= range.end, "caret {head:?} outside anchor {range:?}");
}

#[test]
fn a_thinking_event_keeps_the_read_target_and_deleting_the_line_cancels_the_read() {
    use duragon_core::model::ReadingMode;
    let doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Notes" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "The mitochondria is the powerhouse of the cell, famously." }] }
        ]
    });
    let mut h = launch_wide(Fixture { notes: vec![("Notes".into(), doc)], replace_default_note: true, ..Fixture::default() });
    h.draw();
    let note_id = h.snapshot().open_note_id.unwrap();
    let ed = h.cx.update(|cx| Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap());
    let th = threads_of(&mut h);
    h.cx.update(|cx| {
        let scope = Models::get(cx).session.read(cx).scope().unwrap().note.clone();
        scope.update(cx, |n, _| n.note.mode = ReadingMode::Thinks);
    });
    h.cx.update_window(h.window, |_, window, cx| {
        let fh = ed.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        ed.update(cx, |e, cx| {
            let at = duragon_editor::Pos::new(e.state().doc.child(0).size() + 1);
            let mut tr = e.state().tr(duragon_editor::Origin::Input, e.now_ms());
            tr.insert_text("A fresh sentence long enough to be read along.", Some((at, at))).expect("insert");
            e.dispatch(tr, cx);
        });
    })
    .expect("type");
    h.advance(Duration::from_millis(2500));
    let target = h.cx.update(|cx| ed.read(cx).read_target().map(str::to_string));
    let Some(target) = target else {
        panic!("typing a long line in a Thinks note must start a read");
    };

    h.cx.update(|cx| {
        th.update(cx, |t, cx| {
            t.apply(CoreEvent::Thinking { note_id: note_id.clone(), target: target.clone(), task: duragon_core::model::AiTask::Read }, cx)
        })
    });
    assert_eq!(h.cx.update(|cx| ed.read(cx).read_target().map(str::to_string)), Some(target.clone()), "a Thinking event must not forget the read");

    h.cx.update(|cx| {
        ed.update(cx, |e, cx| {
            let doc = &e.state().doc;
            let start = duragon_editor::Pos::new(doc.child(0).size());
            let end = duragon_editor::Pos::new(start.get() + doc.child(1).size());
            let mut tr = e.state().tr(duragon_editor::Origin::Input, e.now_ms());
            tr.delete(start, end).expect("delete");
            e.dispatch(tr, cx);
        })
    });
    h.settle();
    assert_eq!(h.cx.update(|cx| ed.read(cx).read_target().map(str::to_string)), None);
    assert!(
        h.cx.update(|cx| th.read(cx).thinking.iter().all(|e| e.task != duragon_core::model::AiTask::Read)),
        "cancelling drops the in-flight read"
    );
}

fn click_at(h: &mut Harness, pt: gpui_kit::Point<gpui_kit::Pixels>) {
    h.cx.update_window(h.window, |_, window, cx| {
        window.dispatch_event(
            gpui_kit::PlatformInput::MouseDown(gpui_kit::MouseDownEvent {
                button: gpui_kit::MouseButton::Left,
                position: pt,
                modifiers: gpui_kit::Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
    })
    .expect("click");
    h.settle();
}

fn marks_mode(h: &mut Harness) {
    use duragon_core::model::QuestionPlacement;
    h.cx.update(|cx| {
        Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.question_placement = QuestionPlacement::Marks, cx))
    });
    h.draw();
}

#[test]
fn marks_mode_anchor_click_toggles_the_open_card_closed() {
    let mut h = launch_wide(note_with_quote());
    h.draw().advance(Duration::from_millis(500));
    marks_mode(&mut h);
    let tid = first_thread_id(&mut h);
    let ed = h.cx.update(|cx| Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap());
    let anchor_pt = |h: &mut Harness| {
        h.cx.update(|cx| {
            let e = ed.read(cx);
            let r = e.anchor_range(&tid).expect("anchor");
            e.geometry().borrow().caret(duragon_editor::Pos::new(r.start.get() + 4)).expect("caret").center()
        })
    };
    let pt = anchor_pt(&mut h);
    click_at(&mut h, pt);
    assert_eq!(h.snapshot().threads.open_id.as_deref(), Some(tid.as_str()));
    h.draw();
    let pt = anchor_pt(&mut h);
    click_at(&mut h, pt);
    assert_eq!(h.snapshot().threads.open_id, None, "second click closes the card");
}

#[test]
fn escape_and_outside_press_close_a_marks_card_menu() {
    let mut h = launch_wide(note_with_quote());
    h.draw().advance(Duration::from_millis(500));
    marks_mode(&mut h);
    let tid = first_thread_id(&mut h);
    let th = threads_of(&mut h);
    h.cx.update_window(h.window, |_, window, cx| th.update(cx, |t, cx| t.open_thread_in(Some(tid.clone()), window, cx)))
        .expect("open");
    for _ in 0..3 {
        h.draw();
    }
    let ed = h.cx.update(|cx| Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap());
    let ws = h.workspace.clone().expect("workspace");
    let open_menu = |h: &mut Harness| {
        let cards = h.cx.update(|cx| ed.read(cx).widget_cards(cx));
        assert!(!cards.is_empty(), "marks mode mounts a card");
        h.cx.update(|cx| cards[0].update(cx, |c, cx| c.set_menu_open(true, cx)));
        cards
    };
    let cards = open_menu(&mut h);
    h.cx.update_window(h.window, |_, window, cx| ws.update(cx, |w, cx| w.handle_escape(window, cx))).expect("esc");
    assert!(!h.cx.update(|cx| cards[0].read(cx).menu_open()), "Escape closes the menu");

    let cards = open_menu(&mut h);
    click_at(&mut h, gpui_kit::point(px(1250.), px(500.)));
    assert!(!h.cx.update(|cx| cards[0].read(cx).menu_open()), "an outside press closes the menu");
}

#[test]
fn resolving_a_full_screen_thread_gives_focus_back_to_the_note() {
    let mut h = launch_wide(note_with_quote());
    h.draw().advance(Duration::from_millis(500));
    let tid = first_thread_id(&mut h);
    let th = threads_of(&mut h);
    let ed = h.cx.update(|cx| Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor"));
    h.cx.update_window(h.window, |_, window, cx| {
        let fh = ed.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
    })
    .expect("focus editor");
    h.draw();
    open_full(&mut h, &tid);
    let inside = h.cx.update(|cx| cx.focus_handle());
    h.cx.update_window(h.window, |_, window, cx| window.focus(&inside, cx)).expect("focus inside");
    h.draw();

    h.cx.update(|cx| th.update(cx, |t, cx| t.set_status(tid.clone(), ThreadStatus::Resolved, cx)));
    h.draw();
    h.settle();
    let focused = h.cx.update_window(h.window, |_, window, cx| ed.read(cx).focus_handle(cx).is_focused(window)).expect("window");
    assert!(focused, "typing after Resolve reaches the note");
}


#[test]
fn anchor_underline_paints_below_its_last_line() {
    let doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Biology" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": QUOTE }] }
        ]
    });
    let mut h = launch_wide(Fixture {
        notes: vec![("Biology".into(), doc)],
        open_threads: vec![("Biology".into(), QUOTE.into())],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw().advance(Duration::from_millis(500));
    h.draw();
    let tid = first_thread_id(&mut h);
    let ed = h.cx.update(|cx| Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap());
    let line = h.cx.update(|cx| {
        let e = ed.read(cx);
        let range = e.anchor_range(&tid).expect("anchor");
        let geo = e.geometry();
        let geo = geo.borrow();
        geo.line_rects(range).into_iter().next().expect("anchor line")
    });
    let path = std::env::temp_dir().join("duragon-anchor-underline.png");
    h.screenshot(&path).unwrap();
    let img = image::open(&path).expect("screenshot").to_rgba8();
    let y0 = f32::from(line.bottom()) as u32;
    let (x0, x1) = (f32::from(line.left()) as u32, f32::from(line.right()) as u32);
    let bg = *img.get_pixel(x0 + 2, y0 + 8);
    let painted = (y0 + 1..=y0 + 4).any(|y| (x0..x1).any(|x| *img.get_pixel(x, y) != bg));
    assert!(painted, "an underline must paint just under the last line, bg {bg:?}");
}
