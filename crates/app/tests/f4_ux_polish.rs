//! Behavioral regression tests for Unit F4 post-cutover UX polish fixes:
//! 1. Tall/expanded margin thread card extending past the viewport increases `Page` scrollability
//!    so the bottom of the margin card is reachable by scrolling (while short notes with no
//!    overflowing margin cards remain non-scrollable).
//! 2. Hovering over a sketch inside `InlineAnswerView` reveals the clickable expand icon and
//!    clicking it opens `Modal::Drawing`.
//! 3. Left-clicking empty canvas below the editor's bottom edge focuses `NoteEditor` at the end
//!    of the last writable line without jumping scroll (`writeBelow`).
//! 4. Selection toolbar X coordinate is centered directly over the selected text's
//!    `FrameGeometry::line_rects` bounding box, both with Sidebar closed and open.
//! 5. Pasting text into `NoteEditor` (plain text, HTML, and ProseMirror slice) triggers
//!    `ChangeWatch` and fires `AiJob::Read` against a fake CLI after the settle delay.
#![cfg(all(feature = "test-support", unix))]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use duragon_app::editor::toolbar::MENU_WIDTH;
use duragon_app::services::Services;
use duragon_app::state::{Layer, Modal, Models};
use duragon_app::verify::harness::{launch_with, Fixture, Harness, Root};
use duragon_app::views::drawing::{clear_last_drawing_canvas_state, last_drawing_canvas_state};
use duragon_core::events::CoreEvent;
use duragon_core::model::{Author, DrawingState, Message, ThreadKind, ThreadStatus};
use duragon_editor::{Pos, Selection};
use gpui_kit::{
    point, px, size, ClipboardItem, Focusable, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PlatformInput, Point, Pixels,
};
use serde_json::{json, Value};

const SAMPLE_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 170" style="fill:none;stroke-linecap:round;stroke-linejoin:round">
<g data-step="1" data-caption="Light comes in">
<path d="M20 30 Q40 52 62 74" stroke="var(--ink)" stroke-width="2.0" marker-end="url(#arrow)"/>
<text x="10" y="20" font-size="14" fill="var(--ink)" style="font-family:var(--font-sans)">sunlight</text>
</g>
<g data-step="2" data-caption="Chloroplast catches it">
<rect x="110" y="68" width="100" height="64" rx="12" stroke="var(--ink)" stroke-width="2.0" fill="var(--riddle-wash)"/>
<text x="124" y="156" font-size="14" fill="var(--ink)" style="font-family:var(--font-voice)">chloroplast</text>
</g>
</svg>"#;

fn launch_sized(fixture: Fixture, w: f32, h: f32) -> Harness {
    launch_with(fixture, Root::App, size(px(w), px(h)))
}

fn dispatch_mouse_move(h: &mut Harness, pos: Point<Pixels>) {
    h.cx.update_window(h.window, |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: pos,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
            cx,
        );
    })
    .expect("mouse move");
}

fn dispatch_left_click(h: &mut Harness, pos: Point<Pixels>) {
    h.cx.update_window(h.window, |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: pos,
                pressed_button: None,
                modifiers: Modifiers::default(),
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position: pos,
                modifiers: Modifiers::default(),
                button: MouseButton::Left,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position: pos,
                modifiers: Modifiers::default(),
                button: MouseButton::Left,
                click_count: 1,
            }),
            cx,
        );
    })
    .expect("left click");
}

fn write_fake_claude_capturing_stdin(dir: &Path, stdin_log: &Path, reply_json: &Value) -> PathBuf {
    let wrapped = json!({
        "type": "result",
        "is_error": false,
        "result": "",
        "structured_output": reply_json,
    })
    .to_string();
    let path = dir.join("fake-claude");
    let script = format!(
        "#!/bin/sh\ncat > \"{}\"\ncat <<'DURAGON_EOF'\n{wrapped}\nDURAGON_EOF\n",
        stdin_log.display()
    );
    std::fs::write(&path, script).expect("write fake claude");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

/// 1. Tall/expanded margin conversation extending past the viewport makes `Page` scrollable,
///    while a short note with no overflowing margin cards remains non-scrollable.
#[test]
fn tall_margin_thread_makes_page_scrollable_while_short_note_does_not_scroll() {
    let quote = "Photosynthesis converts light energy into chemical energy.";
    let short_doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Short Note" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": quote }] }
        ]
    });

    // First verify a short note with NO margin threads does NOT scroll.
    let mut h_plain = launch_sized(
        Fixture {
            notes: vec![("Short Note".into(), short_doc.clone())],
            replace_default_note: true,
            ..Fixture::default()
        },
        1280.0,
        640.0,
    );
    for _ in 0..3 {
        h_plain.draw();
    }
    let plain_ws = h_plain.workspace.clone().expect("workspace");
    let plain_max = h_plain.cx.update(|cx| plain_ws.read(cx).page.read(cx).max_scroll_y());
    assert!(
        plain_max < 1.0,
        "short note with no overflowing margin cards must not scroll, got max_scroll_y={plain_max}"
    );
    drop(h_plain);

    // Now launch with a margin question thread and expand it with many long messages so the card
    // extends well below the 640px viewport.
    let mut h = launch_sized(
        Fixture {
            notes: vec![("Short Note".into(), short_doc)],
            open_threads: vec![("Short Note".into(), quote.into())],
            replace_default_note: true,
            ..Fixture::default()
        },
        1280.0,
        640.0,
    );
    for _ in 0..3 {
        h.draw();
    }
    let ws = h.workspace.clone().expect("workspace");

    // Seed a tall multi-turn conversation in that margin thread and open it.
    let note_id = h.snapshot().open_note_id.expect("open note");
    let tid = h.cx.update(|cx| {
        Models::get(cx)
            .session
            .read(cx)
            .scope()
            .unwrap()
            .threads
            .read(cx)
            .list[0]
            .id
            .clone()
    });
    let mut tall_thread = h.cx.update(|cx| {
        Models::get(cx)
            .session
            .read(cx)
            .scope()
            .unwrap()
            .threads
            .read(cx)
            .find(&tid)
            .cloned()
            .unwrap()
    });
    for i in 0..10 {
        tall_thread.messages.push(Message {
            id: format!("tall-msg-{i}"),
            note_id: note_id.clone(),
            thread_id: Some(tid.clone()),
            author: if i % 2 == 0 { Author::You } else { Author::Riddled },
            text: format!(
                "Turn {i}: Chloroplasts contain thylakoid membranes where light-dependent reactions \
                 generate ATP and NADPH before the Calvin cycle fixes carbon dioxide into sugars."
            ),
            created_at: 100 + i as i64,
            drawing: DrawingState::None,
            svg: None,
            sources: Vec::new(),
            trimmed: false,
            symbols: Vec::new(),
        });
    }

    h.cx.update_window(h.window, |_, window, cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        duragon_app::events::route(CoreEvent::Thread(tall_thread), cx);
        th.update(cx, |t, cx| t.open_thread_in(Some(tid.clone()), window, cx));
    })
    .expect("expand tall margin thread");

    // Draw several frames so MeasureHeight measures the expanded card and propagates margin_bottom to Page.
    for _ in 0..6 {
        h.settle();
        h.draw();
    }

    let (margin_bottom, max_scroll) = h.cx.update(|cx| {
        let page = ws.read(cx).page.read(cx);
        (page.margin.read(cx).margin_bottom(), page.max_scroll_y())
    });
    assert!(
        margin_bottom > 640.0,
        "expanded tall margin card must extend below 640px viewport, got margin_bottom={margin_bottom}"
    );
    assert!(
        max_scroll > 100.0,
        "Page must become scrollable when margin card extends past viewport, got max_scroll_y={max_scroll}"
    );

    // Scroll down to the bottom of the margin card and verify scroll offset reaches it.
    h.cx.update(|cx| {
        let page = ws.read(cx).page.clone();
        page.update(cx, |p, cx| p.set_scroll_y(max_scroll, cx));
    });
    h.draw();
    let scrolled_y = h.cx.update(|cx| ws.read(cx).page.read(cx).scroll_y());
    assert!(
        scrolled_y >= max_scroll - 1.0,
        "Page must scroll down to reveal the margin card bottom: scrolled_y={scrolled_y}, max_scroll={max_scroll}"
    );
}

/// 2. Hovering over a sketch inside `InlineAnswerView` shows the clickable expand icon and
///    clicking it opens `Modal::Drawing`.
#[test]
fn sketch_in_inline_answer_shows_expand_icon_on_hover_and_opens_drawing_dialog_on_click() {
    clear_last_drawing_canvas_state();
    let quote = "Hey Duragon, sketch photosynthesis.";
    let doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Sketch Note" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": quote }] },
            { "type": "paragraph" }
        ]
    });
    let mut h = launch_sized(
        Fixture {
            notes: vec![("Sketch Note".into(), doc)],
            replace_default_note: true,
            ..Fixture::default()
        },
        1200.0,
        840.0,
    );
    h.draw();

    // Seed an open Reply thread with a completed SVG drawing so InlineAnswerView mounts it in the main pane.
    let note_id = h.snapshot().open_note_id.expect("open note");
    let reply_thread = duragon_core::model::Thread {
        id: "inline-sketch-thread".into(),
        note_id: note_id.clone(),
        quote: quote.into(),
        context: String::new(),
        status: ThreadStatus::Open,
        kind: ThreadKind::Reply,
        created_at: 1000,
        pinned: false,
        messages: vec![Message {
            id: "inline-sketch-msg".into(),
            note_id: note_id.clone(),
            thread_id: Some("inline-sketch-thread".into()),
            author: Author::Riddled,
            text: "Here is a sketch of photosynthesis.".into(),
            created_at: 1001,
            drawing: DrawingState::Done,
            svg: Some(SAMPLE_SVG.into()),
            sources: Vec::new(),
            trimmed: false,
            symbols: Vec::new(),
        }],
    };
    h.cx.update(|cx| {
        duragon_app::events::route(CoreEvent::Thread(reply_thread), cx);
    });
    for _ in 0..4 {
        h.settle();
        h.draw();
    }

    let (bounds, hovered_before) = last_drawing_canvas_state()
        .expect("InlineAnswerView must render the interactive drawing canvas");
    assert!(!hovered_before, "expand icon must not be shown before hovering the sketch");

    // Hover over the sketch canvas -> expand icon overlay appears.
    let center = point(bounds.left() + bounds.size.width * 0.5, bounds.top() + bounds.size.height * 0.5);
    dispatch_mouse_move(&mut h, center);
    h.draw();
    let (bounds_after, hovered_after) = last_drawing_canvas_state().expect("drawing canvas state after hover");
    assert!(hovered_after, "hovering over the sketch in the main pane must show the expand icon");

    // Click the expand icon at the top-right corner of the sketch -> Modal::Drawing opens.
    let expand_pos = point(bounds_after.right() - px(20.), bounds_after.top() + px(20.));
    dispatch_left_click(&mut h, expand_pos);
    h.draw();

    let modal_is_drawing = h.cx.update(|cx| {
        matches!(Models::get(cx).layers.read(cx).top_modal(), Some(Modal::Drawing(svg)) if svg.contains("chloroplast"))
    });
    assert!(modal_is_drawing, "clicking the sketch expand icon must open Modal::Drawing");
}

/// 3. Left-clicking empty canvas below the editor's bottom edge focuses `NoteEditor` and places
///    the caret at the end of the last writable paragraph without jumping scroll.
#[test]
fn clicking_blank_canvas_below_editor_focuses_last_writable_line() {
    let doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Write Below" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "First paragraph." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Last line of note." }] }
        ]
    });
    let mut h = launch_sized(
        Fixture {
            notes: vec![("Write Below".into(), doc)],
            replace_default_note: true,
            ..Fixture::default()
        },
        1100.0,
        800.0,
    );
    for _ in 0..3 {
        h.draw();
    }

    let ws = h.workspace.clone().expect("workspace");
    // Move selection to the start of the title and blur the editor by focusing Workspace.
    h.cx.update_window(h.window, |_, window, cx| {
        let ed = Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap();
        ed.update(cx, |e, cx| {
            let mut tr = e.state().tr(duragon_editor::Origin::Command, e.now_ms());
            tr.set_selection(Selection::cursor(Pos::new(1)));
            e.dispatch(tr, cx);
        });
        let ws_fh = ws.read(cx).focus_handle();
        window.focus(&ws_fh, cx);
    })
    .expect("blur editor and move caret to start");
    h.draw();

    let (focused_before, editor_bounds, expected_end) = h.cx.update_window(h.window, |_, window, cx| {
        let ed = Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap();
        let focused = ed.focus_handle(cx).is_focused(window);
        let bounds = ws.read(cx).page.read(cx).editor_bounds().expect("editor bounds recorded");
        let end_sel = duragon_editor::commands::move_doc_edge(ed.read(cx).state(), true, false);
        (focused, bounds, end_sel)
    })
    .expect("read pre-click state");
    assert!(!focused_before, "editor must start unfocused before clicking blank canvas");

    // Left-click blank canvas directly below the editor's bottom edge (horizontally inside the editor column).
    let click_pos = point(
        editor_bounds.left() + editor_bounds.size.width * 0.5,
        editor_bounds.bottom() + px(80.),
    );
    dispatch_left_click(&mut h, click_pos);
    h.draw();

    let (focused_after, sel_after, scroll_after) = h.cx.update_window(h.window, |_, window, cx| {
        let ed = Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap();
        let focused = ed.focus_handle(cx).is_focused(window);
        let sel = ed.read(cx).state().selection;
        let scroll = ws.read(cx).page.read(cx).scroll_y();
        (focused, sel, scroll)
    })
    .expect("read post-click state");

    assert!(focused_after, "clicking blank canvas below editor must focus NoteEditor");
    assert_eq!(sel_after, expected_end, "caret must move to the end of the last writable line");
    assert!(scroll_after < 1.0, "writeBelow must not jump scroll offset, got {scroll_after}");
}

/// 4. Selection toolbar X coordinate is centered directly over the selected text's `FrameGeometry`
///    rect (never shifted too far right), both with Sidebar closed and open.
#[test]
fn selection_toolbar_centers_over_selected_text_with_sidebar_closed_and_open() {
    let body = "Gravity curves spacetime around massive bodies.";
    let doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Physics" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": body }] }
        ]
    });
    let mut h = launch_sized(
        Fixture {
            notes: vec![("Physics".into(), doc)],
            replace_default_note: true,
            ..Fixture::default()
        },
        1280.0,
        820.0,
    );
    for _ in 0..3 {
        h.draw();
    }

    let ws = h.workspace.clone().expect("workspace");
    // Select the first word "Gravity" in paragraph 1.
    h.cx.update_window(h.window, |_, window, cx| {
        let ed = Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap();
        let fh = ed.focus_handle(cx);
        window.focus(&fh, cx);
        ed.update(cx, |e, cx| {
            let b1_start = Pos::new(e.state().doc.child(0).size() + 1);
            let mut tr = e.state().tr(duragon_editor::Origin::Command, e.now_ms());
            tr.set_selection(Selection::new(b1_start, Pos::new(b1_start.get() + "Gravity".len() as u32)));
            e.dispatch(tr, cx);
        });
    })
    .expect("select Gravity");
    for _ in 0..3 {
        h.draw();
    }

    let check_centered = |h: &mut Harness, label: &str| -> (f32, f32) {
        h.cx.update(|cx| {
            let ed = Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap();
            let sel = ed.read(cx).state().selection;
            let doc = &ed.read(cx).state().doc;
            let rects = ed.read(cx).geometry().borrow().line_rects(sel.from(doc)..sel.to(doc));
            assert!(!rects.is_empty(), "{label}: selection must have line_rects");
            let sel_left = rects.iter().map(|r| f32::from(r.left())).fold(f32::INFINITY, f32::min);
            let sel_right = rects.iter().map(|r| f32::from(r.right())).fold(f32::NEG_INFINITY, f32::max);
            let sel_center = (sel_left + sel_right) * 0.5;
            let (tb_left, _tb_top) = ws
                .read(cx)
                .selection_toolbar
                .read(cx)
                .last_position()
                .expect("selection toolbar must be positioned");
            let tb_center = tb_left + MENU_WIDTH * 0.5;
            assert!(
                (tb_center - sel_center).abs() < 2.0,
                "{label}: toolbar center ({tb_center}) must align with selected text center ({sel_center}); \
                 tb_left={tb_left}, sel=[{sel_left}..{sel_right}]"
            );
            (sel_center, tb_center)
        })
    };

    // Sidebar closed: centered directly over "Gravity" (not out in the right margin!).
    let (sel_x_closed, _) = check_centered(&mut h, "sidebar closed");

    // Open Sidebar (shifts Page stage right by +288px) and advance past drawer animation.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.open(Layer::Sidebar(duragon_app::state::SidebarMode::Pinned), window, cx);
        });
    })
    .expect("open sidebar");
    h.advance(Duration::from_millis(450));
    for _ in 0..4 {
        h.draw();
    }

    let (sel_x_open, _) = check_centered(&mut h, "sidebar open");
    assert!(
        sel_x_open > sel_x_closed + 200.0,
        "opening sidebar must shift selection right (~288px): closed={sel_x_closed}, open={sel_x_open}"
    );
}

/// 5. Pasting text (plain text with trailing short line, HTML, and ProseMirror slice) notifies
///    `ChangeWatch` and triggers `AiJob::Read` against a fake CLI after the settle delay.
#[test]
fn pasting_text_triggers_change_watch_and_read_along_ai_job() {
    let doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Paste Read Note" }] },
            { "type": "paragraph" }
        ]
    });
    let mut h = launch_sized(
        Fixture {
            notes: vec![("Paste Read Note".into(), doc)],
            replace_default_note: true,
            ..Fixture::default()
        },
        1100.0,
        800.0,
    );

    let tmp = tempfile::tempdir().expect("temp dir");
    let stdin_log = tmp.path().join("read-stdin.txt");
    let pasted_para = "Quantum entanglement links particle states across arbitrary distances.";
    let fake_bin = write_fake_claude_capturing_stdin(
        tmp.path(),
        &stdin_log,
        &json!({
            "said": true,
            "kind": "question",
            "quote": pasted_para,
            "message": "Does entanglement allow faster-than-light signaling, or only correlated measurement outcomes?",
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

    // 1. Plain-text paste (multi-line with a short trailing line) via clipboard + paste_clipboard.
    let pasted_multi = format!("{pasted_para}\n-- note");
    h.cx.update_window(h.window, |_, window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(pasted_multi));
        let ed = Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap();
        let fh = ed.focus_handle(cx);
        window.focus(&fh, cx);
        ed.update(cx, |e, cx| {
            let b1_start = Pos::new(e.state().doc.child(0).size() + 1);
            let mut tr = e.state().tr(duragon_editor::Origin::Command, e.now_ms());
            tr.set_selection(Selection::cursor(b1_start));
            e.dispatch(tr, cx);
            e.paste_clipboard(cx);
        });
    })
    .expect("paste plain text");

    // Advance past the 900ms regular reading-pace settle delay so ChangeWatch::settle fires AiJob::Read.
    h.advance(Duration::from_millis(1000));

    let mut read_arrived = false;
    for _ in 0..250 {
        h.cx.run_until_parked();
        let has_q = h.cx.update(|cx| {
            Models::get(cx)
                .session
                .read(cx)
                .scope()
                .unwrap()
                .threads
                .read(cx)
                .list
                .iter()
                .any(|t| t.kind == ThreadKind::Question && t.quote == pasted_para)
        });
        if has_q {
            read_arrived = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(read_arrived, "pasting plain text must trigger AiJob::Read after the settle delay");
    let captured = std::fs::read_to_string(&stdin_log).unwrap_or_default();
    assert!(
        captured.contains(pasted_para),
        "fake claude stdin must receive the pasted paragraph, got: {captured}"
    );

    // 2. HTML paste also triggers ChangeWatch + settle -> AiJob::Read.
    let html_para = "Thermodynamics constrains heat engine efficiency via the Carnot limit.";
    let stdin_log_html = tmp.path().join("read-html-stdin.txt");
    let fake_bin_html = write_fake_claude_capturing_stdin(
        tmp.path(),
        &stdin_log_html,
        &json!({
            "said": true,
            "kind": "question",
            "quote": html_para,
            "message": "What sets the cold reservoir temperature in practice?",
            "draw": false,
            "sources": [],
            "symbols": []
        }),
    );
    h.cx.update(|cx| {
        cx.global_mut::<Services>().ai.bin = Some(fake_bin_html);
    });
    h.cx.update_window(h.window, |_, _, cx| {
        let ed = Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap();
        ed.update(cx, |e, cx| {
            let end = duragon_editor::commands::move_doc_edge(e.state(), true, false);
            let mut tr = e.state().tr(duragon_editor::Origin::Command, e.now_ms());
            tr.set_selection(end);
            e.dispatch(tr, cx);
            e.paste_html(&format!("<p><strong>{html_para}</strong></p>"), html_para, cx);
        });
    })
    .expect("paste html");

    h.advance(Duration::from_millis(1000));
    let mut html_read_arrived = false;
    for _ in 0..250 {
        h.cx.run_until_parked();
        let has_q = h.cx.update(|cx| {
            Models::get(cx)
                .session
                .read(cx)
                .scope()
                .unwrap()
                .threads
                .read(cx)
                .list
                .iter()
                .any(|t| t.kind == ThreadKind::Question && t.quote == html_para)
        });
        if has_q {
            html_read_arrived = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(html_read_arrived, "pasting HTML must trigger AiJob::Read after the settle delay");

    // 3. ProseMirror slice paste (copy_selection + paste_clipboard) also triggers ChangeWatch + settle -> AiJob::Read.
    let stdin_log_slice = tmp.path().join("read-slice-stdin.txt");
    let fake_bin_slice = write_fake_claude_capturing_stdin(
        tmp.path(),
        &stdin_log_slice,
        &json!({
            "said": true,
            "kind": "question",
            "quote": html_para,
            "message": "Second look at the copied Carnot paragraph.",
            "draw": false,
            "sources": [],
            "symbols": []
        }),
    );
    h.cx.update(|cx| {
        cx.global_mut::<Services>().ai.bin = Some(fake_bin_slice);
    });
    let before_count = h.cx.update(|cx| {
        Models::get(cx).session.read(cx).scope().unwrap().threads.read(cx).list.len()
    });
    h.cx.update_window(h.window, |_, _, cx| {
        let ed = Models::get(cx).session.read(cx).scope().unwrap().editor.clone().unwrap();
        ed.update(cx, |e, cx| {
            let range = duragon_editor::anchors::find_quote(&e.state().doc, html_para)
                .expect("find html_para in doc");
            let mut tr = e.state().tr(duragon_editor::Origin::Command, e.now_ms());
            tr.set_selection(Selection::new(range.start, range.end));
            e.dispatch(tr, cx);
            e.copy_selection(cx);
            let end = duragon_editor::commands::move_doc_edge(e.state(), true, false);
            let mut tr2 = e.state().tr(duragon_editor::Origin::Command, e.now_ms());
            tr2.set_selection(end);
            e.dispatch(tr2, cx);
            e.paste_clipboard(cx);
        });
    })
    .expect("copy and paste ProseMirror slice");

    h.advance(Duration::from_millis(1000));
    let mut slice_read_arrived = false;
    for _ in 0..250 {
        h.cx.run_until_parked();
        let count = h.cx.update(|cx| {
            Models::get(cx).session.read(cx).scope().unwrap().threads.read(cx).list.len()
        });
        if count > before_count {
            slice_read_arrived = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(slice_read_arrived, "pasting a ProseMirror slice must trigger AiJob::Read after the settle delay");
}
