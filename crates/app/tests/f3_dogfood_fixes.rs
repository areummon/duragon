//! Regression tests for Unit F3 dogfooding fixes:
//! 1. Pressable buttons (`TopBar` Chat pill & hamburger/X) toggle on the FIRST click even when
//!    an animation frame runs between `MouseDown` and `MouseUp` (`ScaleBox` identity fast-path).
//! 2. Fresh `InkText` and fresh `Drawing` render actual visible non-background pixels (verified
//!    via headless visual capture), `CoreEvent::AiError` shows a visible toast, and addressed-line
//!    Enter flushes unsaved edits to SQLite before `AiJob::Answer` runs.
//! 3. `ThreadCard` reply composer focuses on click, displays a blinking caret (`CaretBlink`),
//!    accepts typed characters (including space), and submits replies on Enter end-to-end.
#![cfg(feature = "test-support")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use duragon_app::events;
use duragon_app::services::Services;
use duragon_app::state::Models;
use duragon_app::theme;
use duragon_app::verify::harness::{bare, launch, Fixture, Harness};
use duragon_app::views::drawing::{render_drawing_card, DrawingSize};
use duragon_app::views::ink_text::{render_ink_text, InkTextProps};
use duragon_app::views::thread_card::{MarginSide, ThreadCard, ThreadVariant};
use duragon_core::events::CoreEvent;
use duragon_core::model::{AiTask, Author, DrawingState, ThreadKind};
use duragon_editor::{Origin, Pos, Selection};
use gpui_kit::{
    div, point, px, size, AnyWindowHandle, AppContext, Context, Focusable, IntoElement, KeyDownEvent, Keystroke,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, PlatformInput, Point,
    Render, Styled, Window,
};
use serde_json::{json, Value};

const TWO_STEP_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 170" style="fill:none;stroke-linecap:round;stroke-linejoin:round">
<g data-step="1" data-caption="Light comes in">
<path d="M20 30 Q40 52 62 74" stroke="var(--ink)" stroke-width="2.0" marker-end="url(#arrow)"/>
<text x="10" y="20" font-size="14" fill="var(--ink)" style="font-family:var(--font-sans)">sunlight</text>
</g>
<g data-step="2" data-caption="The chloroplast catches it">
<rect x="110" y="68" width="100" height="64" rx="12" stroke="var(--ink)" stroke-width="2.0" fill="var(--riddle-wash)"/>
<text x="124" y="156" font-size="14" fill="var(--ink)" style="font-family:var(--font-voice)">chloroplast</text>
</g>
</svg>"#;

fn blank_note_doc(title: &str) -> Value {
    json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": title }] },
            { "type": "paragraph" }
        ]
    })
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

fn count_non_bg_pixels(img: &image::RgbaImage) -> usize {
    let bg = *img.get_pixel(0, 0);
    img.pixels()
        .filter(|p| {
            (p[0] as i16 - bg[0] as i16).abs() > 8
                || (p[1] as i16 - bg[1] as i16).abs() > 8
                || (p[2] as i16 - bg[2] as i16).abs() > 8
        })
        .count()
}

/// 1. Single click with an intervening animation frame toggles TopBar Chat and Sidebar on the FIRST click.
#[test]
fn pressable_topbar_buttons_toggle_on_first_click_across_animation_frame() {
    let mut h = launch(Fixture {
        notes: vec![("Click Test".into(), blank_note_doc("Click Test"))],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();
    let chat_open = |h: &mut Harness| h.cx.update(|cx| Models::get(cx).layers.read(cx).chat_open());
    let sidebar_open = |h: &mut Harness| h.cx.update(|cx| Models::get(cx).layers.read(cx).sidebar_open());
    assert!(!chat_open(&mut h), "chat starts closed");
    assert!(!sidebar_open(&mut h), "sidebar starts closed");

    // Helper: MouseDown -> advance 32ms + render frame (press scale moves off 1.0!) -> MouseUp.
    let single_click_with_mid_frame = |h: &mut Harness, pos: Point<Pixels>| {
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
        })
        .expect("mouse down");
        h.cx.advance_clock(Duration::from_millis(32));
        h.draw();
        h.cx.update_window(h.window, |_, window, cx| {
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
        .expect("mouse up");
        h.draw();
    };

    // First click on TopBar Chat pill (top-right of 1000x720 window) must open Chat immediately.
    single_click_with_mid_frame(&mut h, point(px(940.), px(38.)));
    assert!(chat_open(&mut h), "Chat pill must open chat on the FIRST click");

    // Close chat via Escape, then test TopBar hamburger -> X on FIRST click each time.
    h.keys("escape");
    h.advance(Duration::from_millis(450));
    h.draw();
    assert!(!chat_open(&mut h), "chat closed after escape");

    single_click_with_mid_frame(&mut h, point(px(40.), px(36.)));
    assert!(sidebar_open(&mut h), "TopBar hamburger must open sidebar on the FIRST click");

    single_click_with_mid_frame(&mut h, point(px(40.), px(36.)));
    assert!(!sidebar_open(&mut h), "TopBar X must close sidebar on the FIRST click");
}

struct InkVisualProbe {
    elapsed_ms: Option<f32>,
    text: String,
}

impl Render for InkVisualProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme(cx);
        div()
            .size_full()
            .bg(t.c.paper)
            .p(px(16.))
            .child(render_ink_text(
                InkTextProps {
                    id: "f3-ink-visual".into(),
                    text: &self.text,
                    font_family: t.font.voice,
                    font_size: 18.0,
                    line_height: 1.5,
                    para_gap: 12.0,
                    color: t.c.riddle,
                    elapsed_ms: self.elapsed_ms,
                    copyable: false,
                    symbols: &[],
                    on_ask: None,
                },
                window,
                cx,
            ))
    }
}

struct DrawingVisualProbe {
    fresh: bool,
}

impl Render for DrawingVisualProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::theme(cx);
        div().size_full().bg(t.c.paper).p(px(16.)).child(render_drawing_card(
            "f3-draw-visual",
            DrawingState::Done,
            Some(TWO_STEP_SVG),
            self.fresh,
            DrawingSize::Large,
            None,
            None,
            window,
            cx,
        ))
    }
}

/// 2a. Fresh InkText and fresh Drawing paint actual visible non-background pixels in headless capture.
#[test]
fn fresh_ink_text_and_drawing_render_visible_pixels() {
    // InkText visual pixel check at t=0, t=mid, and t=settled.
    let mut cx = bare();
    let probe = cx.new(|_| InkVisualProbe {
        elapsed_ms: Some(0.0),
        text: "Visible model response text appears smoothly.".into(),
    });
    let view = probe.clone();
    let window: AnyWindowHandle = cx
        .open_window(size(px(420.), px(120.)), move |_, _| view)
        .expect("ink window")
        .into();

    cx.update_window(window, |_, w, _| w.refresh()).unwrap();
    let img_t0 = cx.capture_screenshot(window).expect("t=0 screenshot");
    let px_t0 = count_non_bg_pixels(&img_t0);

    probe.update(&mut cx, |p, cx| {
        p.elapsed_ms = Some(260.0);
        cx.notify();
    });
    cx.update_window(window, |_, w, _| w.refresh()).unwrap();
    let img_mid = cx.capture_screenshot(window).expect("t=mid screenshot");
    let px_mid = count_non_bg_pixels(&img_mid);

    probe.update(&mut cx, |p, cx| {
        p.elapsed_ms = Some(1200.0);
        cx.notify();
    });
    cx.update_window(window, |_, w, _| w.refresh()).unwrap();
    let img_settled = cx.capture_screenshot(window).expect("t=settled screenshot");
    let px_settled = count_non_bg_pixels(&img_settled);

    assert!(px_t0 < 50, "t=0 fresh InkText should start near-invisible, got {px_t0} non-bg pixels");
    assert!(px_mid > 200, "t=260ms fresh InkText must paint visible pixels, got {px_mid}");
    assert!(
        px_settled >= px_mid && px_settled > 400,
        "settled fresh InkText must paint full visible text pixels, got mid={px_mid} settled={px_settled}"
    );

    // Drawing visual pixel check at t=0 (before step 1), after step 1, and settled (both steps).
    let mut dcx = bare();
    let dwindow: AnyWindowHandle = dcx
        .open_window(size(px(460.), px(280.)), |_, cx| cx.new(|_| DrawingVisualProbe { fresh: true }))
        .expect("drawing window")
        .into();

    dcx.update_window(dwindow, |_, w, _| w.refresh()).unwrap();
    let d_t0 = dcx.capture_screenshot(dwindow).expect("draw t=0");
    let dpx_t0 = count_non_bg_pixels(&d_t0);

    dcx.advance_clock(Duration::from_millis(700));
    dcx.update_window(dwindow, |_, w, _| w.refresh()).unwrap();
    let d_step1 = dcx.capture_screenshot(dwindow).expect("draw step1");
    let dpx_step1 = count_non_bg_pixels(&d_step1);

    dcx.advance_clock(Duration::from_millis(2000));
    dcx.update_window(dwindow, |_, w, _| w.refresh()).unwrap();
    let d_settled = dcx.capture_screenshot(dwindow).expect("draw settled");
    let dpx_settled = count_non_bg_pixels(&d_settled);

    assert!(
        dpx_step1 > dpx_t0 + 100,
        "fresh Drawing must reveal step 1 pixels: t0={dpx_t0}, step1={dpx_step1}"
    );
    assert!(
        dpx_settled > dpx_step1 + 200,
        "fresh Drawing must reveal step 2 pixels when settled: step1={dpx_step1}, settled={dpx_settled}"
    );
}

/// 2b. CoreEvent::AiError displays a visible toast and clears waiting/thinking state.
#[test]
fn ai_error_event_displays_toast_and_clears_waiting_state() {
    let mut h = launch(Fixture {
        notes: vec![("Error Test".into(), blank_note_doc("Error Test"))],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.draw();
    let note_id = h.snapshot().open_note_id.expect("open note");

    // Simulate chat thinking followed by AiError.
    h.cx.update(|cx| {
        events::route(
            CoreEvent::Thinking { note_id: note_id.clone(), target: String::new(), task: AiTask::Chat },
            cx,
        );
    });
    h.draw();
    let waiting_before = h.cx.update(|cx| Models::get(cx).session.read(cx).scope().unwrap().chat.read(cx).waiting());
    assert!(waiting_before, "chat must be waiting after Thinking");

    h.cx.update(|cx| {
        events::route(
            CoreEvent::AiError {
                note_id: note_id.clone(),
                task: AiTask::Chat,
                message: "claude exited with status 1: authentication required".into(),
            },
            cx,
        );
    });
    h.draw();

    let (waiting_after, toast_text) = h.cx.update(|cx| {
        let models = Models::get(cx);
        let w = models.session.read(cx).scope().unwrap().chat.read(cx).waiting();
        let toast = models.toasts.read(cx).text().map(str::to_string);
        (w, toast)
    });
    assert!(!waiting_after, "AiError must clear chat waiting state");
    let toast_text = toast_text.expect("AiError must display a visible toast");
    assert!(
        toast_text.contains("authentication required"),
        "toast must include the error message, got: {toast_text}"
    );
}

/// 2c + 3. Addressed line + Enter flushes unsaved text to SQLite before AiJob::Answer runs,
/// and ThreadCard reply composer focuses, shows blinking caret, accepts typing, and submits on Enter.
#[test]
fn addressed_line_flushes_before_ai_and_thread_reply_composer_caret_and_submit() {
    let mut h = launch(Fixture {
        notes: vec![("Flush & Reply".into(), blank_note_doc("Flush & Reply"))],
        replace_default_note: true,
        ..Fixture::default()
    });
    let tmp = tempfile::tempdir().expect("temp dir");
    let stdin_log = tmp.path().join("payload.txt");
    let fake_bin = write_fake_claude_capturing_stdin(
        tmp.path(),
        &stdin_log,
        &json!({
            "message": "Flush verified and reply received.",
            "drawing": false,
            "sources": [],
            "symbols": []
        }),
    );

    h.cx.allow_parking();
    h.cx.update(|cx| {
        cx.global_mut::<Services>().ai.bin = Some(fake_bin);
    });
    h.draw();

    // Type an addressed line WITHOUT waiting for the 600ms save debounce, then press Enter immediately.
    let prompt_line = "Hey Duragon, verify immediate flush before answer!";
    h.cx.update_window(h.window, |_, window, cx| {
        let editor = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
        let fh = editor.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        editor.update(cx, |ed, cx| {
            let b1_start = Pos::new(ed.state().doc.child(0).size() + 1);
            let mut tr = ed.state().tr(Origin::Input, ed.now_ms());
            tr.insert_text(prompt_line, Some((b1_start, b1_start))).expect("insert");
            tr.set_selection(Selection::cursor(Pos::new(b1_start.get() + prompt_line.len() as u32)));
            ed.dispatch(tr, cx);
        });
    })
    .expect("type addressed line");

    h.keys("enter");

    let mut arrived = false;
    for _ in 0..250 {
        h.cx.run_until_parked();
        let has_reply = h.cx.update(|cx| {
            Models::get(cx)
                .session
                .read(cx)
                .scope()
                .is_some_and(|s| s.threads.read(cx).list.iter().any(|t| t.kind == ThreadKind::Reply))
        });
        if has_reply {
            arrived = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(arrived, "AiJob::Answer reply thread must arrive");

    let payload = std::fs::read_to_string(&stdin_log).expect("read fake claude stdin payload");
    assert!(
        payload.contains(prompt_line),
        "NoteEditor must flush unsaved edits to SQLite before AiJob::Answer runs; payload was: {payload}"
    );

    // Now test ThreadCard reply composer: focus, caret visibility, typing (including space), and submit on Enter.
    let note_id = h.snapshot().open_note_id.expect("open note");
    let thread_id = h.cx.update(|cx| {
        let db = &cx.global::<Services>().db;
        let t = db.create_thread(&note_id, ThreadKind::Question, prompt_line).expect("create thread");
        let _ = db
            .add_message(&note_id, Some(&t.id), Author::Riddled, "Initial question from mind.", DrawingState::None)
            .expect("add message");
        let full = db.get_thread(&t.id).expect("get thread");
        let threads = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        threads.update(cx, |th, cx| {
            th.seed_thread(full, false, cx);
            th.open_thread(Some(t.id.clone()), cx);
        });
        t.id
    });

    let threads_ent = h.cx.update(|cx| Models::get(cx).session.read(cx).scope().unwrap().threads.clone());
    let card_window = h
        .cx
        .open_window(size(px(360.), px(420.)), |_, cx| {
            cx.new(|cx| ThreadCard::new(thread_id.clone(), ThreadVariant::Margin(MarginSide::Right), threads_ent, cx))
        })
        .expect("thread card window");
    let card_handle: AnyWindowHandle = card_window.into();
    let card_view = card_window.root(&mut h.cx).expect("card root");

    // Unfocused: caret must not be visible.
    h.cx.update_window(card_handle, |_, w, _| w.refresh()).unwrap();
    let _ = h.cx.capture_screenshot(card_handle).expect("unfocused card");
    assert!(!card_view.read_with(&h.cx, |c, _| c.caret_visible()), "unfocused reply box must not show caret");

    // Focus the reply composer: caret must become visible.
    h.cx.update_window(card_handle, |_, window, cx| {
        let fh = card_view.read(cx).focus_handle();
        window.focus(&fh, cx);
        window.refresh();
    })
    .unwrap();
    let _ = h.cx.capture_screenshot(card_handle).expect("focused card");
    assert!(card_view.read_with(&h.cx, |c, _| c.caret_visible()), "focused reply box must show caret");

    // Type a reply with spaces and verify draft updates.
    h.cx.update_window(card_handle, |_, window, cx| {
        for key in ["t", "h", "a", "n", "k", "s", "space", "b", "u", "d"] {
            let mut ks = Keystroke::parse(key).expect("parse keystroke");
            if key != "space" {
                ks.key_char = Some(key.to_string());
            }
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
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
    let draft = card_view.read_with(&h.cx, |c, _| c.draft().to_string());
    assert_eq!(draft, "thanks bud", "reply composer must accept typed characters including space");

    // Press Enter -> clears draft and dispatches AiJob::Reply -> fake claude delivers Author::Riddled reply.
    h.cx.update_window(card_handle, |_, window, cx| {
        let enter_ks = Keystroke::parse("enter").expect("parse enter");
        window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: enter_ks,
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
        window.refresh();
    })
    .unwrap();
    h.cx.update_window(card_handle, |_, w, _| w.refresh()).unwrap();
    assert_eq!(card_view.read_with(&h.cx, |c, _| c.draft().to_string()), "", "Enter must clear reply draft");

    let mut reply_landed = false;
    for _ in 0..250 {
        h.cx.run_until_parked();
        let count = h.cx.update(|cx| {
            Models::get(cx)
                .session
                .read(cx)
                .scope()
                .and_then(|s| s.threads.read(cx).find(&thread_id).map(|t| t.messages.len()))
                .unwrap_or(0)
        });
        // Initial mind msg (1) + user reply (2) + fake claude mind reply (3).
        if count >= 3 {
            reply_landed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(reply_landed, "ThreadCard reply Enter must deliver the mind's reply end-to-end");
}
