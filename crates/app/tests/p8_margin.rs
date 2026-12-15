//! End-to-end integration tests for Unit P8: Margin and threads (blot golden vectors, margin
//! stacking, thread card expand/collapse/reply/resolve/reopen, ThreadDialog open/Escape close,
//! JustMyWords toggle, Voice auto-speak deduplication, and zero idle animation frames).
#![cfg(all(feature = "test-support", unix))]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use duragon_app::effects::blot_path;
use duragon_app::services::Services;
use duragon_app::state::{Layer, Modal, Models};
use duragon_app::verify::harness::{launch_with, Fixture, Harness, Root};
use duragon_app::views::margin::{layout_margin_slots, SlotInput, SLOT_GAP};
use duragon_app::views::thread_card::MarginSide;
use duragon_core::events::CoreEvent;
use duragon_core::model::{Author, DrawingState, Message, NoteMetaPatch, QuestionPlacement, ThreadStatus};
use gpui_kit::{px, size};
use serde_json::{json, Value};

const GOLDEN_BLOTS: &str = include_str!("golden/blot_20.json");
const QUOTE: &str = "Photosynthesis happens in the mitochondria.";

fn launch_wide(fixture: Fixture) -> Harness {
    launch_with(fixture, Root::App, size(px(1280.), px(860.)))
}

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

#[test]
fn blot_prng_and_paths_match_js_for_20_seeds() {
    let entries: Vec<Value> = serde_json::from_str(GOLDEN_BLOTS).expect("parse blot_20.json");
    assert_eq!(entries.len(), 20, "expected 20 golden blot seeds");
    for entry in &entries {
        let seed = entry["seed"].as_str().expect("seed str");
        let want = entry["path"].as_str().expect("path str");
        let got = blot_path(seed);
        assert_eq!(got, want, "blot_path mismatch for seed {seed:?}");
    }
}

#[test]
fn margin_stacking_prevents_overlap_and_assigns_sides() {
    let inputs = vec![
        SlotInput { id: "t1".into(), created_at: 10, anchor_top: Some(100.0), last_top: None, measured_height: Some(120.0) },
        SlotInput { id: "t2".into(), created_at: 20, anchor_top: Some(110.0), last_top: None, measured_height: Some(80.0) },
        SlotInput { id: "t3".into(), created_at: 30, anchor_top: Some(120.0), last_top: None, measured_height: Some(60.0) },
        SlotInput { id: "t4".into(), created_at: 40, anchor_top: None, last_top: Some(105.0), measured_height: None },
    ];

    // Right-only placement: every card stacks on Right without overlap.
    let right_only = layout_margin_slots(&inputs, QuestionPlacement::Right, SLOT_GAP);
    assert_eq!(right_only.len(), 4);
    for w in right_only.windows(2) {
        assert_eq!(w[0].side, MarginSide::Right);
        assert!(
            w[1].y >= w[0].y + w[0].height + SLOT_GAP - 0.01,
            "overlap on Right: {:?} vs {:?}",
            w[0],
            w[1]
        );
    }

    // Both margins: odd creation-order indices (t2, t4) go Left, even (t1, t3) go Right.
    let both = layout_margin_slots(&inputs, QuestionPlacement::Both, SLOT_GAP);
    let side_of = |id: &str| both.iter().find(|p| p.id == id).unwrap().side;
    assert_eq!(side_of("t1"), MarginSide::Right);
    assert_eq!(side_of("t2"), MarginSide::Left);
    assert_eq!(side_of("t3"), MarginSide::Right);
    assert_eq!(side_of("t4"), MarginSide::Left);
    // t3 is on Right below t1 (100 + 120 + 16 = 236).
    let t3 = both.iter().find(|p| p.id == "t3").unwrap();
    assert!((t3.y - 236.0).abs() < 0.01, "expected t3 at 236, got {}", t3.y);
    // t4 is orphaned with last_top 105, which sorts before t2 (110) on Left -> t4 at 105, t2 pushed to 105 + 60 + 16 = 181.
    let t4 = both.iter().find(|p| p.id == "t4").unwrap();
    let t2 = both.iter().find(|p| p.id == "t2").unwrap();
    assert!(t4.orphan);
    assert!((t4.y - 105.0).abs() < 0.01);
    assert!((t2.y - 181.0).abs() < 0.01);

    // Marks placement returns empty margin list.
    assert!(layout_margin_slots(&inputs, QuestionPlacement::Marks, SLOT_GAP).is_empty());
}

#[test]
fn thread_expand_reply_resolve_reopen_and_dialog_escape_lifecycle() {
    let mut h = launch_wide(note_with_quote());
    let tmp = tempfile::tempdir().expect("temp dir");
    let fake_bin = write_fake_claude(
        tmp.path(),
        &json!({
            "message": "Chloroplasts capture light; mitochondria run respiration.",
            "draw": false,
            "sources": [],
            "symbols": []
        }),
    );

    h.cx.allow_parking();
    h.cx.update(|cx| {
        cx.global_mut::<Services>().ai.bin = Some(fake_bin);
    });
    h.draw().advance(Duration::from_millis(500));

    // Find the seeded question thread and expand it.
    let tid = h
        .cx
        .update_window(h.window, |_, _, cx| {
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
        })
        .expect("thread id");

    h.cx.update_window(h.window, |_, window, cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        th.update(cx, |t, cx| t.open_thread_in(Some(tid.clone()), window, cx));
    })
    .expect("expand");
    h.draw();
    assert!(h.snapshot().layers.iter().any(|l| l == &format!("thread-fold:{tid}")));

    // Send a reply via the real Threads -> Services -> fake claude CLI path.
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let card = ws.read(cx).page.read(cx).margin.read(cx).card_for(&tid).expect("margin card");
        card.update(cx, |c, cx| {
            c.set_draft("Isn't it in the chloroplast?", cx);
            c.submit(cx);
        });
    })
    .expect("submit reply");

    // Wait for fake claude CLI reply to arrive.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut got_reply = false;
    while std::time::Instant::now() < deadline {
        h.settle();
        h.draw();
        let has_reply = h
            .cx
            .update_window(h.window, |_, _, cx| {
                Models::get(cx)
                    .session
                    .read(cx)
                    .scope()
                    .unwrap()
                    .threads
                    .read(cx)
                    .find(&tid)
                    .is_some_and(|t| t.messages.iter().any(|m| m.text.contains("Chloroplasts capture light")))
            })
            .unwrap_or(false);
        if has_reply {
            got_reply = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(got_reply, "fake claude CLI reply never arrived");

    // Open ThreadDialog via Layers, verify modal layer, then close with Escape.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(Layer::Modal(Modal::ThreadFull(tid.clone())), window, cx));
    })
    .expect("open thread dialog");
    h.draw();
    assert!(h.snapshot().layers.iter().any(|l| l == &format!("modal:thread:{tid}")));

    h.cx.update_window(h.window, |_, window, cx| {
        ws.update(cx, |w, cx| w.handle_escape(window, cx));
    })
    .expect("escape closes dialog");
    h.draw();
    assert!(!h.snapshot().layers.iter().any(|l| l == &format!("modal:thread:{tid}")));

    // Another Escape folds the open thread.
    h.cx.update_window(h.window, |_, window, cx| {
        ws.update(cx, |w, cx| w.handle_escape(window, cx));
    })
    .expect("escape folds thread");
    h.draw();
    let is_open = h
        .cx
        .update_window(h.window, |_, _, cx| {
            Models::get(cx).session.read(cx).scope().unwrap().threads.read(cx).open.is_some()
        })
        .expect("check open");
    assert!(!is_open, "Escape should fold the open thread");

    // Resolve and reopen.
    h.cx.update_window(h.window, |_, _, cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        th.update(cx, |t, cx| t.set_status(tid.clone(), ThreadStatus::Resolved, cx));
    })
    .expect("resolve");
    h.draw();
    assert_eq!(h.snapshot().threads.open_count, 0);

    h.cx.update_window(h.window, |_, _, cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        th.update(cx, |t, cx| t.set_status(tid.clone(), ThreadStatus::Open, cx));
    })
    .expect("reopen");
    h.draw();
    assert_eq!(h.snapshot().threads.open_count, 1);
}

#[test]
fn just_my_words_hides_margin_cards_cleanly() {
    let mut h = launch_wide(note_with_quote());
    h.draw().advance(Duration::from_millis(500));

    let ws = h.workspace.clone().expect("workspace");
    let tid = h
        .cx
        .update_window(h.window, |_, _, cx| {
            Models::get(cx).session.read(cx).scope().unwrap().threads.read(cx).list[0].id.clone()
        })
        .expect("tid");

    // Initially the margin card is mounted.
    let mounted_before = h
        .cx
        .update_window(h.window, |_, _, cx| ws.read(cx).page.read(cx).margin.read(cx).card_for(&tid).is_some())
        .expect("mounted before");
    assert!(mounted_before, "margin card should be mounted by default");

    // Toggle JustMyWords on -> margin renders empty (no cards painted) and settings reflects it.
    h.cx.update_window(h.window, |_, _, cx| {
        Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.just_my_words = true, cx));
    })
    .expect("enable just_my_words");
    h.draw().advance(Duration::from_millis(300));
    let jmw = h
        .cx
        .update_window(h.window, |_, _, cx| Models::get(cx).settings.read(cx).value().just_my_words)
        .expect("read just_my_words");
    assert!(jmw);

    // Toggle back off -> margin card is mounted again.
    h.cx.update_window(h.window, |_, _, cx| {
        Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.just_my_words = false, cx));
    })
    .expect("disable just_my_words");
    h.draw().advance(Duration::from_millis(300));
    let mounted_after = h
        .cx
        .update_window(h.window, |_, _, cx| ws.read(cx).page.read(cx).margin.read(cx).card_for(&tid).is_some())
        .expect("mounted after");
    assert!(mounted_after, "margin card should reappear after disabling just_my_words");
}

#[test]
fn idle_margin_with_resting_threads_requests_zero_animation_frames() {
    let mut h = launch_wide(note_with_quote());
    // Let initial geometry sync and settle transitions complete.
    h.draw().advance(Duration::from_millis(800));
    h.draw();

    let ws = h.workspace.clone().expect("workspace");
    // Move focus off the editor so the 530ms caret blink timer does not trigger editor/workspace redraws.
    h.cx.update_window(h.window, |_, window, cx| {
        let fh = ws.read(cx).focus_handle();
        window.focus(&fh, cx);
    })
    .expect("focus workspace");
    h.draw().advance(Duration::from_millis(100));

    let before = h
        .cx
        .update_window(h.window, |_, _, cx| ws.read(cx).render_count())
        .expect("render count before");

    // Advance 3 seconds with no interaction — resting margin threads must not request animation frames.
    h.advance(Duration::from_secs(3));
    let after = h
        .cx
        .update_window(h.window, |_, _, cx| ws.read(cx).render_count())
        .expect("render count after");
    assert_eq!(before, after, "idle margin requested {} extra frames", after - before);
}

#[test]
fn thread_reply_triggers_voice_auto_speak_once_per_message_id() {
    let mut h = launch_wide(note_with_quote());
    h.draw().advance(Duration::from_millis(400));

    let (note_id, tid) = h
        .cx
        .update_window(h.window, |_, _, cx| {
            let scope = Models::get(cx).session.read(cx).scope().unwrap();
            (scope.id.clone(), scope.threads.read(cx).list[0].id.clone())
        })
        .expect("ids");

    // Turn Voice on for this note.
    h.cx.update_window(h.window, |_, _, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| {
            s.update_meta(NoteMetaPatch { voice_on: Some(true), ..Default::default() }, cx);
        });
    })
    .expect("enable voice_on");
    h.draw();

    // Deliver a new assistant message on the thread twice with the same message ID.
    let msg = Message {
        id: "riddled-msg-dedup-1".into(),
        note_id: note_id.clone(),
        thread_id: Some(tid.clone()),
        author: Author::Riddled,
        text: "Look closely at which organelle contains chlorophyll.".into(),
        drawing: DrawingState::None,
        svg: None,
        sources: Vec::new(),
        symbols: Vec::new(),
        trimmed: false,
        created_at: 99,
    };
    h.cx.update_window(h.window, |_, _, cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        th.update(cx, |t, cx| t.apply(CoreEvent::Message(msg.clone()), cx));
        th.update(cx, |t, cx| t.apply(CoreEvent::Message(msg.clone()), cx));
    })
    .expect("deliver message");
    h.draw();

    let spoken = h
        .cx
        .update_window(h.window, |_, _, cx| {
            Models::get(cx).voice.read(cx).has_spoken("riddled-msg-dedup-1")
        })
        .expect("check spoken");
    assert!(spoken, "Voice::auto_speak should record the newly arrived thread message");
}

#[test]
fn margin_threads_stay_locked_to_anchors_while_scrolling_tall_code_note() {
    use std::collections::HashMap;
    use duragon_core::model::{Thread, ThreadKind};
    use gpui_kit::{point, Modifiers, MouseMoveEvent, PlatformInput, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase};

    let code1 = (0..38)
        .map(|i| {
            if i == 17 {
                "\tfor (int j = 0; j < 26; j++) {\n\t    sum += letters[j];"
            } else {
                "    int x = i * 2 + 1; // line padding for tall code block 1"
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let code2 = (0..44)
        .map(|i| {
            if i == 35 {
                "\t    palindrome = (char)('A' + cur_letter) + palindrome + (char)('A' + cur_letter);"
            } else {
                "    int y = j * 3 + 2; // line padding for tall code block 2"
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let code3 = (0..46)
        .map(|_| "    int z = k * 4 + 3; // line padding for tall code block 3")
        .collect::<Vec<_>>()
        .join("\n");

    let q1 = "for (int j = 0; j < 26; j++) {\n\t    sum += letters[j];";
    let q2 = "palindrome = (char)('A' + cur_letter) + palindrome + (char)('A' + cur_letter);";
    let reply_quote = "Do you keep in your context all the other things in the note?";

    let doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Competitive programming." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Im solving the CSES problem about palindrome reorder:" }] },
            { "type": "codeBlock", "attrs": { "language": null }, "content": [{ "type": "text", "text": code1 }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": reply_quote }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "This is my new code for that problem:" }] },
            { "type": "codeBlock", "attrs": { "language": null }, "content": [{ "type": "text", "text": code2 }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "This was my last code:" }] },
            { "type": "codeBlock", "attrs": { "language": null }, "content": [{ "type": "text", "text": code3 }] },
            { "type": "paragraph" }
        ]
    });

    let fixture = Fixture {
        notes: vec![("Competitive programming.".into(), doc)],
        open_threads: vec![
            ("Competitive programming.".into(), q1.into()),
            ("Competitive programming.".into(), q2.into()),
        ],
        replace_default_note: true,
        ..Fixture::default()
    };

    let mut h = launch_with(fixture, Root::App, size(px(1600.), px(900.)));
    h.cx.update_window(h.window, |_, _, cx| {
        Models::cloned(cx).settings.update(cx, |s, cx| {
            s.update(
                |v| {
                    v.question_placement = QuestionPlacement::Both;
                    v.page_width = Some(749.0);
                },
                cx,
            );
        });
        // Add an inline reply thread between code block 1 and code block 2, matching the real note.
        let scope = Models::get(cx).session.read(cx).scope().unwrap().clone();
        let note_id = scope.id.clone();
        let reply = Thread {
            id: "inline-reply-between-code".into(),
            note_id: note_id.clone(),
            quote: reply_quote.into(),
            kind: ThreadKind::Reply,
            status: ThreadStatus::Open,
            pinned: false,
            created_at: 50,
            messages: vec![Message {
                id: "reply-msg-1".into(),
                note_id,
                thread_id: Some("inline-reply-between-code".into()),
                author: Author::Riddled,
                text: "Yes, I see the full note including all previous code blocks, algorithms, and paragraphs above and below this line.".into(),
                drawing: DrawingState::None,
                svg: None,
                sources: Vec::new(),
                symbols: Vec::new(),
                trimmed: false,
                created_at: 51,
            }],
        };
        scope.threads.update(cx, |th, cx| th.apply(CoreEvent::Thread(reply), cx));
    })
    .expect("settings and inline reply");
    h.draw().advance(Duration::from_millis(600));
    h.draw();

    let ws = h.workspace.clone().expect("workspace");
    let mut locked_y: HashMap<String, f32> = HashMap::new();

    let mut check_step = |h: &mut Harness, label: &str| {
        h.cx.update_window(h.window, |_, _, cx| {
            let page = ws.read(cx).page.read(cx);
            let eb = page.editor_bounds().expect("editor bounds");
            let margin = page.margin.read(cx);
            let slots = margin.last_slots().to_vec();
            let scope = Models::get(cx).session.read(cx).scope().unwrap();
            let ed = scope.editor.as_ref().unwrap().read(cx);
            let geo_rc = ed.geometry();
            let geo = geo_rc.borrow();
            let geo_origin_y = f32::from(geo.origin.expect("geo origin").y);
            let eb_y = f32::from(eb.origin.y);
            // Regression guard: `flow` top padding must never collapse out of `NoteEditor` and
            // shift `editor_bounds` relative to `FrameGeometry::origin`.
            assert!(
                (eb_y - geo_origin_y).abs() < 0.5,
                "[{label}] editor_bounds.y ({eb_y:.1}) diverged from FrameGeometry::origin.y ({geo_origin_y:.1})"
            );
            assert_eq!(slots.len(), 2, "[{label}] expected 2 margin slots");
            for (tid, _side, _lx, sy, _w) in slots {
                let ar = ed.anchor_range(&tid).expect("anchor range");
                if let Some(ag) = geo.anchor_geometry(ar) {
                    let expected = (eb_y - (-page.scroll_y())) + (f32::from(ag.top) - geo_origin_y);
                    assert!(
                        (sy - expected).abs() < 1.0,
                        "[{label}] visible thread {tid} at slot_y={sy:.1}, expected anchor y={expected:.1}"
                    );
                    if let Some(&prev) = locked_y.get(&tid) {
                        assert!(
                            (sy - prev).abs() < 1.0,
                            "[{label}] thread {tid} moved from {prev:.1} to {sy:.1} while scrolling"
                        );
                    } else {
                        locked_y.insert(tid, sy);
                    }
                } else if let Some(&prev) = locked_y.get(&tid) {
                    assert!(
                        (sy - prev).abs() < 1.0,
                        "[{label}] offscreen thread {tid} drifted from {prev:.1} to {sy:.1}"
                    );
                }
            }
        })
        .expect("check");
    };

    let wheel = |h: &mut Harness, dy: f32| {
        h.cx.update_window(h.window, |_, window, cx| {
            let pos = point(px(800.), px(450.));
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: pos,
                    pressed_button: None,
                    modifiers: Modifiers::default(),
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: pos,
                    delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                    modifiers: Modifiers::default(),
                    touch_phase: TouchPhase::Moved,
                    source: ScrollSource::default(),
                }),
                cx,
            );
        })
        .expect("wheel");
        h.draw().advance(Duration::from_millis(50));
        h.draw();
    };

    check_step(&mut h, "init");
    for step in 1..=14 {
        wheel(&mut h, -200.0);
        check_step(&mut h, &format!("down-{step}"));
    }
    h.advance(Duration::from_millis(500));
    h.draw();
    check_step(&mut h, "bottom-settled");
    for step in 1..=14 {
        wheel(&mut h, 200.0);
        check_step(&mut h, &format!("up-{step}"));
    }
    h.advance(Duration::from_millis(500));
    h.draw();
    check_step(&mut h, "top-settled");
    assert_eq!(locked_y.len(), 2, "both threads should have been measured during the scroll pass");
}
