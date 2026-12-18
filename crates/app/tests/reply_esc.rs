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
        context: String::new(),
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

mod clicked {
    use super::*;
    use duragon_app::verify::bounds;
    use duragon_core::events::CoreEvent;
    use duragon_core::model::{Author, DrawingState, Message, Symbol, Thread, ThreadKind, ThreadStatus};
    use gpui_kit::{point, Bounds, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, PlatformInput, Point};

    const TID: &str = "clicked-thread";
    const ASK: &str = "Hey Duragon, explain circles.";
    const ANSWER: &str = "A circle's area is $A = \\pi r^2$, so doubling $r$ quadruples it.";

    fn mind_message(note_id: &str) -> Message {
        Message {
            id: "m1".into(),
            note_id: note_id.into(),
            thread_id: Some(TID.into()),
            author: Author::Riddled,
            text: ANSWER.into(),
            created_at: 1001,
            drawing: DrawingState::None,
            svg: None,
            sources: Vec::new(),
            trimmed: false,
            symbols: vec![Symbol { tex: "\\pi".into(), meaning: "circumference over diameter".into() }],
        }
    }

    fn launch_answered(kind: ThreadKind) -> Harness {
        let doc = json!({ "type": "doc", "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Clicked" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": ASK }] },
            { "type": "paragraph" },
        ]});
        let mut h = launch_with(
            Fixture { notes: vec![("Clicked".into(), doc)], replace_default_note: true, ..Fixture::default() },
            Root::App,
            size(px(1280.), px(860.)),
        );
        h.cx.update_window(h.window, |_, w, _| w.activate_window()).expect("activate");
        h.draw();
        let note_id = h.snapshot().open_note_id.expect("open note");
        let thread = Thread {
            id: TID.into(),
            note_id: note_id.clone(),
            quote: ASK.into(),
            context: String::new(),
            status: ThreadStatus::Open,
            kind,
            created_at: 1000,
            pinned: false,
            messages: vec![mind_message(&note_id)],
        };
        h.cx.update(|cx| duragon_app::events::route(CoreEvent::Thread(thread), cx));
        h.settle();
        h
    }

    fn open_in_margin(h: &mut Harness) {
        h.cx.update_window(h.window, |_, window, cx| {
            let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
            th.update(cx, |t, cx| t.open_thread_in(Some(TID.into()), window, cx));
        })
        .expect("open thread");
        h.draw();
        h.advance(Duration::from_millis(1600));
        h.draw();
    }

    fn open_in_dialog(h: &mut Harness) {
        h.cx.update_window(h.window, |_, window, cx| {
            Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::ThreadFull(TID.into())), window, cx));
        })
        .expect("open dialog");
        h.settle();
        h.advance(Duration::from_millis(700));
        h.draw();
    }

    fn open_chat(h: &mut Harness) {
        let note_id = h.snapshot().open_note_id.expect("open note");
        h.cx.update_window(h.window, |_, window, cx| {
            Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Chat, window, cx));
        })
        .expect("open chat");
        h.settle();
        h.advance(Duration::from_millis(700));
        h.cx.update(|cx| {
            let chat = Models::get(cx).session.read(cx).scope().map(|s| s.chat.clone()).expect("chat");
            let mut reply = mind_message(&note_id);
            reply.id = "m-mind".into();
            reply.thread_id = None;
            let mut ask = mind_message(&note_id);
            ask.id = "m-you".into();
            ask.thread_id = None;
            ask.author = Author::You;
            ask.text = "Area of a circle?".into();
            ask.symbols = Vec::new();
            chat.update(cx, |c, cx| c.seed(vec![ask, reply], String::new(), false, cx));
        });
        h.advance(Duration::from_millis(500));
        h.draw();
    }

    fn repaint(h: &mut Harness) {
        bounds::forget();
        h.draw();
    }

    fn click(h: &mut Harness, at: Point<Pixels>) {
        h.cx.update_window(h.window, |_, window, cx| {
            let modifiers = Modifiers::default();
            let down = MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1, first_mouse: false };
            window.dispatch_event(PlatformInput::MouseDown(down), cx);
            let up = MouseUpEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1 };
            window.dispatch_event(PlatformInput::MouseUp(up), cx);
        })
        .expect("click");
        h.advance(Duration::from_millis(700));
        h.draw();
    }

    fn painted_one(prefix: &str) -> Bounds<Pixels> {
        let (prefix, needle) = prefix.split_once("~").unwrap_or((prefix, ""));
        let found: Vec<_> = bounds::matching(prefix).into_iter().filter(|(k, _)| k.contains(needle)).collect();
        assert_eq!(found.len(), 1, "exactly one painted {prefix}: {found:?}");
        found[0].1
    }

    fn click_text(h: &mut Harness, prefix: &str) {
        repaint(h);
        let b = painted_one(prefix);
        eprintln!("{}", focus_report(h, "before click"));
        click(h, point(b.origin.x + px(24.), b.origin.y + px(8.)));
    }

    fn click_symbol(h: &mut Harness, prefix: &str) {
        repaint(h);
        click(h, painted_one(prefix).center());
    }

    fn focus_report(h: &mut Harness, what: &str) -> String {
        let note = note_focus(h);
        h.cx.update_window(h.window, |_, window, cx| {
            let held = window.focused(cx);
            let in_note = held.as_ref().is_some_and(|f| f == &note);
            format!("{what}: focus after click is {:?} (note editor: {in_note})", held)
        })
        .expect("window")
    }

    fn escape_until_note(h: &mut Harness, presses: usize) -> usize {
        let note = note_focus(h);
        for n in 1..=presses {
            h.keys("escape");
            settle_frames(h);
            if is_focused(h, &note) {
                return n;
            }
        }
        0
    }

    fn assert_returns_to_note(h: &mut Harness, what: &str, max_presses: usize) {
        let presses = escape_until_note(h, max_presses);
        eprintln!("{what}: note focused after {presses} Esc");
        assert!(presses > 0, "{what}: Esc returns focus to the note within {max_presses} presses");
    }

    #[test]
    fn click_the_inline_answer_text_then_escape() {
        let mut h = launch_answered(ThreadKind::Reply);
        click_text(&mut h, "ink:inline-answer-ink-m1");
        eprintln!("{}", focus_report(&mut h, "inline answer"));
        assert_returns_to_note(&mut h, "inline answer", 1);
    }

    #[test]
    fn escape_in_a_clicked_inline_answer_folds_the_thread_after_typing() {
        let mut h = launch_answered(ThreadKind::Reply);
        click_text(&mut h, "ink:inline-answer-ink-m1");
        assert_eq!(h.snapshot().threads.open_id.as_deref(), Some(TID), "the click opened the answer");
        h.type_text("half a thought");
        h.keys("escape");
        settle_frames(&mut h);
        let note = note_focus(&mut h);
        assert!(is_focused(&mut h, &note), "focus is back on the note");
        assert_eq!(h.snapshot().threads.open_id, None, "Esc folds the inline answer");
    }

    fn open_inline_again(h: &mut Harness) {
        h.cx.update_window(h.window, |_, window, cx| {
            let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
            th.update(cx, |t, cx| t.open_thread_in(Some(TID.into()), window, cx));
        })
        .expect("reopen thread");
        for _ in 0..4 {
            h.draw();
        }
        h.advance(Duration::from_millis(700));
        h.draw();
    }

    fn message_count(h: &mut Harness) -> usize {
        h.cx.update(|cx| {
            let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
            let n = th.read(cx).list.iter().find(|t| t.id == TID).map_or(0, |t| t.messages.len());
            n
        })
    }

    fn last_you_reply(h: &mut Harness) -> Option<String> {
        h.cx.update(|cx| {
            let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
            let th = th.read(cx);
            let t = th.list.iter().find(|t| t.id == TID)?;
            t.messages.last().filter(|m| m.author == Author::You).map(|m| m.text.clone())
        })
    }

    #[test]
    fn escape_in_a_clicked_inline_answer_keeps_its_draft() {
        let mut h = launch_answered(ThreadKind::Reply);
        click_text(&mut h, "ink:inline-answer-ink-m1");
        h.type_text("half a thought");
        h.keys("escape");
        settle_frames(&mut h);
        assert_eq!(h.snapshot().threads.open_id, None, "Esc folds the inline answer");
        open_inline_again(&mut h);
        h.keys("enter");
        settle_frames(&mut h);
        assert_eq!(last_you_reply(&mut h).as_deref(), Some("half a thought"), "the draft comes back after Esc");
    }

    #[test]
    fn a_sent_inline_reply_leaves_no_draft_behind() {
        let mut h = launch_answered(ThreadKind::Reply);
        click_text(&mut h, "ink:inline-answer-ink-m1");
        h.type_text("sent already");
        h.keys("enter");
        settle_frames(&mut h);
        assert_eq!(last_you_reply(&mut h).as_deref(), Some("sent already"));
        h.keys("escape");
        settle_frames(&mut h);
        let sent = message_count(&mut h);
        open_inline_again(&mut h);
        h.keys("enter");
        settle_frames(&mut h);
        assert_eq!(message_count(&mut h), sent, "reopening does not resend the spent draft");
    }

    #[test]
    fn escape_in_a_margin_card_keeps_its_draft() {
        let mut h = launch_answered(ThreadKind::Question);
        open_in_margin(&mut h);
        let ws = h.workspace.clone().expect("workspace");
        let card = h.cx.update(|cx| ws.read(cx).page.read(cx).margin.read(cx).card_for(TID).expect("card"));
        let reply = h.cx.update(|cx| card.read(cx).focus_handle(cx));
        h.cx.update_window(h.window, |_, window, cx| window.focus(&reply, cx)).expect("focus reply");
        h.type_text("half a thought");
        assert_eq!(h.cx.update(|cx| card.read(cx).draft(cx).to_string()), "half a thought");
        h.keys("escape");
        settle_frames(&mut h);
        let note = note_focus(&mut h);
        assert!(is_focused(&mut h, &note), "focus is back on the note");
        eprintln!("margin card after Esc: open_id {:?}", h.snapshot().threads.open_id);
        let again = h.cx.update(|cx| ws.read(cx).page.read(cx).margin.read(cx).card_for(TID).map(|c| c.read(cx).draft(cx).to_string()));
        assert_eq!(again.as_deref(), Some("half a thought"), "the draft survives Esc");
    }

    #[test]
    fn click_the_margin_card_text_then_escape() {
        let mut h = launch_answered(ThreadKind::Question);
        open_in_margin(&mut h);
        click_text(&mut h, "ink:thread-ink-clicked-thread-m1");
        eprintln!("{}", focus_report(&mut h, "margin card"));
        assert_returns_to_note(&mut h, "margin card", 1);
    }

    #[test]
    fn click_the_dialog_text_then_escape() {
        let mut h = launch_answered(ThreadKind::Question);
        open_in_dialog(&mut h);
        click_text(&mut h, "ink:thread-ink-clicked-thread-m1");
        eprintln!("{}", focus_report(&mut h, "thread dialog"));
        assert_returns_to_note(&mut h, "thread dialog", 1);
    }

    #[test]
    fn click_the_chat_message_text_then_escape() {
        let mut h = launch_answered(ThreadKind::Question);
        open_chat(&mut h);
        click_text(&mut h, "ink:~chat-msg-mind");
        eprintln!("{}", focus_report(&mut h, "chat message"));
        assert_returns_to_note(&mut h, "chat message", 1);
    }

    #[test]
    fn click_a_symbol_in_the_margin_card_then_escape() {
        let mut h = launch_answered(ThreadKind::Question);
        open_in_margin(&mut h);
        click_symbol(&mut h, "ink-symbol:");
        eprintln!("{}", focus_report(&mut h, "margin card symbol"));
        assert_returns_to_note(&mut h, "margin card symbol", 2);
    }

    #[test]
    fn click_a_symbol_in_the_chat_then_escape() {
        let mut h = launch_answered(ThreadKind::Question);
        open_chat(&mut h);
        click_symbol(&mut h, "ink-symbol:");
        eprintln!("{}", focus_report(&mut h, "chat symbol"));
        assert_returns_to_note(&mut h, "chat symbol", 2);
    }
}
