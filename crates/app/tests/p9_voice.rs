//! Unit P9: Voice — pure `Ptt` state machine, event routing, auto-read & interrupt, and idle listening pill.
use std::time::{Duration, Instant};

use duragon_app::events::route;
use duragon_app::state::{
    Models, Ptt, PttEffect, PttInput, VoiceMode, DOUBLE_TAP_MS, MIN_HOLD_MS,
};
use duragon_app::verify::harness::{launch, Fixture};
use duragon_core::events::{CoreEvent, VoiceEvent};
use duragon_core::model::{Author, DrawingState, Message, NoteMetaPatch};
use duragon_core::voice::{ModelState, VoiceStatus};
use duragon_editor::{Origin, Transaction};

// ---------------------------------------------------------------------------
// 1. Pure Ptt state machine table tests
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct PttCase {
    name: &'static str,
    listen_model: bool,
    vad: bool,
    steps: &'static [(u64, PttInput, &'static [PttEffect], VoiceMode)],
}

const PTT_CASES: &[PttCase] = &[
    PttCase {
        name: "hold >= 400ms then release stops and inserts",
        listen_model: true,
        vad: true,
        steps: &[
            (0, PttInput::AltDown, &[PttEffect::StartListening { hands_free: false }], VoiceMode::Hold),
            (MIN_HOLD_MS, PttInput::AltUp, &[PttEffect::StopAndInsert], VoiceMode::Off),
        ],
    },
    PttCase {
        name: "short tap < 400ms cancels on release",
        listen_model: true,
        vad: true,
        steps: &[
            (0, PttInput::AltDown, &[PttEffect::StartListening { hands_free: false }], VoiceMode::Hold),
            (MIN_HOLD_MS - 1, PttInput::AltUp, &[PttEffect::Cancel], VoiceMode::Off),
        ],
    },
    PttCase {
        name: "double-tap within 350ms enters hands-free and Alt stops it",
        listen_model: true,
        vad: true,
        steps: &[
            (0, PttInput::AltDown, &[PttEffect::StartListening { hands_free: false }], VoiceMode::Hold),
            (80, PttInput::AltUp, &[PttEffect::Cancel], VoiceMode::Off),
            (200, PttInput::AltDown, &[PttEffect::StartListening { hands_free: true }], VoiceMode::Hands),
            (260, PttInput::AltUp, &[], VoiceMode::Hands),
            (500, PttInput::AltDown, &[PttEffect::StopHands], VoiceMode::Off),
            (560, PttInput::AltUp, &[], VoiceMode::Off),
        ],
    },
    PttCase {
        name: "two taps >= 350ms apart do not trigger hands-free",
        listen_model: true,
        vad: true,
        steps: &[
            (0, PttInput::AltDown, &[PttEffect::StartListening { hands_free: false }], VoiceMode::Hold),
            (100, PttInput::AltUp, &[PttEffect::Cancel], VoiceMode::Off),
            (DOUBLE_TAP_MS, PttInput::AltDown, &[PttEffect::StartListening { hands_free: false }], VoiceMode::Hold),
            (DOUBLE_TAP_MS + 450, PttInput::AltUp, &[PttEffect::StopAndInsert], VoiceMode::Off),
        ],
    },
    PttCase {
        name: "double-tap without VAD requests VAD model",
        listen_model: true,
        vad: false,
        steps: &[
            (0, PttInput::AltDown, &[PttEffect::StartListening { hands_free: false }], VoiceMode::Hold),
            (80, PttInput::AltUp, &[PttEffect::Cancel], VoiceMode::Off),
            (180, PttInput::AltDown, &[PttEffect::NeedVadModel], VoiceMode::Off),
            (240, PttInput::AltUp, &[], VoiceMode::Off),
        ],
    },
    PttCase {
        name: "AltDown without listen model requests listen model",
        listen_model: false,
        vad: true,
        steps: &[
            (0, PttInput::AltDown, &[PttEffect::NeedListenModel], VoiceMode::Off),
            (500, PttInput::AltUp, &[], VoiceMode::Off),
        ],
    },
    PttCase {
        name: "other key while holding Alt cancels hold (shortcut chord)",
        listen_model: true,
        vad: true,
        steps: &[
            (0, PttInput::AltDown, &[PttEffect::StartListening { hands_free: false }], VoiceMode::Hold),
            (150, PttInput::OtherKey, &[PttEffect::Cancel], VoiceMode::Off),
            (600, PttInput::AltUp, &[], VoiceMode::Off),
        ],
    },
    PttCase {
        name: "Escape cancels hands-free listening",
        listen_model: true,
        vad: true,
        steps: &[
            (0, PttInput::AltDown, &[PttEffect::StartListening { hands_free: false }], VoiceMode::Hold),
            (60, PttInput::AltUp, &[PttEffect::Cancel], VoiceMode::Off),
            (150, PttInput::AltDown, &[PttEffect::StartListening { hands_free: true }], VoiceMode::Hands),
            (200, PttInput::AltUp, &[], VoiceMode::Hands),
            (400, PttInput::Escape, &[PttEffect::StopHands], VoiceMode::Off),
        ],
    },
    PttCase {
        name: "Escape cancels active hold",
        listen_model: true,
        vad: true,
        steps: &[
            (0, PttInput::AltDown, &[PttEffect::StartListening { hands_free: false }], VoiceMode::Hold),
            (200, PttInput::Escape, &[PttEffect::Cancel], VoiceMode::Off),
            (500, PttInput::AltUp, &[], VoiceMode::Off),
        ],
    },
    PttCase {
        name: "window blur cancels active hold and clears alt_down",
        listen_model: true,
        vad: true,
        steps: &[
            (0, PttInput::AltDown, &[PttEffect::StartListening { hands_free: false }], VoiceMode::Hold),
            (250, PttInput::Blur, &[PttEffect::Cancel], VoiceMode::Off),
            (700, PttInput::AltUp, &[], VoiceMode::Off),
        ],
    },
    PttCase {
        name: "rapid re-press after completed hold starts a fresh hold",
        listen_model: true,
        vad: true,
        steps: &[
            (0, PttInput::AltDown, &[PttEffect::StartListening { hands_free: false }], VoiceMode::Hold),
            (450, PttInput::AltUp, &[PttEffect::StopAndInsert], VoiceMode::Off),
            (480, PttInput::AltDown, &[PttEffect::StartListening { hands_free: false }], VoiceMode::Hold),
            (920, PttInput::AltUp, &[PttEffect::StopAndInsert], VoiceMode::Off),
        ],
    },
    PttCase {
        name: "rapid re-press right after stopping hands-free starts fresh hold instead of re-entering hands-free",
        listen_model: true,
        vad: true,
        steps: &[
            (0, PttInput::AltDown, &[PttEffect::StartListening { hands_free: false }], VoiceMode::Hold),
            (50, PttInput::AltUp, &[PttEffect::Cancel], VoiceMode::Off),
            (120, PttInput::AltDown, &[PttEffect::StartListening { hands_free: true }], VoiceMode::Hands),
            (160, PttInput::AltUp, &[], VoiceMode::Hands),
            (300, PttInput::AltDown, &[PttEffect::StopHands], VoiceMode::Off),
            (340, PttInput::AltUp, &[], VoiceMode::Off),
            (400, PttInput::AltDown, &[PttEffect::StartListening { hands_free: false }], VoiceMode::Hold),
            (850, PttInput::AltUp, &[PttEffect::StopAndInsert], VoiceMode::Off),
        ],
    },
    PttCase {
        name: "repeated AltDown while already down is ignored",
        listen_model: true,
        vad: true,
        steps: &[
            (0, PttInput::AltDown, &[PttEffect::StartListening { hands_free: false }], VoiceMode::Hold),
            (50, PttInput::AltDown, &[], VoiceMode::Hold),
            (500, PttInput::AltUp, &[PttEffect::StopAndInsert], VoiceMode::Off),
        ],
    },
];

#[test]
fn ptt_state_machine_table() {
    let t0 = Instant::now();
    for case in PTT_CASES {
        let mut ptt = Ptt::new(case.listen_model, case.vad);
        for &(ms, input, want_effects, want_mode) in case.steps {
            let got = ptt.on(input, t0 + Duration::from_millis(ms));
            assert_eq!(got.as_slice(), want_effects, "case {:?} at {ms}ms ({input:?})", case.name);
            assert_eq!(ptt.mode(), want_mode, "case {:?} mode at {ms}ms ({input:?})", case.name);
        }
    }
}

// ---------------------------------------------------------------------------
// 2. Voice event routing & AppSnapshot.voice_mode tests
// ---------------------------------------------------------------------------

#[test]
fn voice_events_update_store_and_snapshot() {
    let mut h = launch(Fixture::default());
    assert_eq!(h.snapshot().voice_mode, "off");
    assert!(!h.snapshot().voice.listening);

    // Status event
    h.cx.update(|cx| {
        route(
            CoreEvent::Voice(VoiceEvent::Status(VoiceStatus {
                stt: ModelState::Ready,
                vad: ModelState::Ready,
                tts: ModelState::Ready,
                progress: 1.0,
                error: None,
                listening: true,
            })),
            cx,
        );
    });
    h.settle();
    let snap = h.snapshot();
    assert!(snap.voice.listening);

    // Level events shift into the 5-bar rolling window
    h.cx.update(|cx| {
        for lvl in [0.1_f32, 0.25, 0.5, 0.75, 0.9] {
            route(CoreEvent::Voice(VoiceEvent::Level(lvl)), cx);
        }
    });
    h.cx.update(|cx| {
        let v = Models::get(cx).mic.read(cx);
        assert_eq!(v.levels, [0.1, 0.25, 0.5, 0.75, 0.9]);
        assert!((v.level - 0.9).abs() < 1e-6);
    });

    // Speaking event
    h.cx.update(|cx| {
        route(
            CoreEvent::Voice(VoiceEvent::Speaking { message_id: Some("msg-42".into()), playing: true }),
            cx,
        );
    });
    let snap = h.snapshot();
    assert!(snap.voice.playing);
    assert_eq!(snap.voice.speaking_message_id.as_deref(), Some("msg-42"));

    // Hands-free mode + final transcript inserts a paragraph into the active editor
    h.cx.update(|cx| {
        Models::cloned(cx).voice.update(cx, |v, cx| v.seed_listening(VoiceMode::Hands, [0.2; 5], cx));
    });
    assert_eq!(h.snapshot().voice_mode, "hands");

    h.cx.update(|cx| {
        route(
            CoreEvent::Voice(VoiceEvent::Transcript {
                text: "Dictated sentence from hands-free.".into(),
                is_final: true,
            }),
            cx,
        );
    });
    h.settle();
    h.cx.update(|cx| {
        let v = Models::get(cx).voice.read(cx);
        assert_eq!(v.transcript, Some(("Dictated sentence from hands-free.".into(), true)));
        let ed = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
        let plain = ed.read(cx).state().doc.text_content();
        assert!(plain.contains("Dictated sentence from hands-free."), "expected dictated text in doc, got: {plain:?}");
    });
}

// ---------------------------------------------------------------------------
// 3. Auto-read & EditorEvent::Typed speech interrupt tests
// ---------------------------------------------------------------------------

fn sample_assistant_message(note_id: &str, id: &str, text: &str) -> Message {
    Message {
        id: id.into(),
        note_id: note_id.into(),
        thread_id: None,
        author: Author::Riddled,
        text: text.into(),
        drawing: DrawingState::None,
        svg: None,
        sources: Vec::new(),
        symbols: Vec::new(),
        trimmed: false,
        created_at: 1,
    }
}

#[test]
fn auto_read_respects_voice_on_dedupes_and_typing_interrupts() {
    let mut h = launch(Fixture::default());
    let note_id = h.snapshot().open_note_id.expect("open note id");

    // With voice_on == false (default), an arriving assistant message is recorded as seen but does not start speech.
    let m1 = sample_assistant_message(&note_id, "m-off-1", "Quiet reply.");
    h.cx.update(|cx| route(CoreEvent::Message(m1), cx));
    h.cx.update(|cx| {
        let v = Models::get(cx).voice.read(cx);
        assert!(!v.is_starting_speech());
        assert!(!v.playing);
    });

    // Turn voice_on = true on the open note.
    h.cx.update(|cx| {
        Models::cloned(cx)
            .session
            .update(cx, |s, cx| s.update_meta(NoteMetaPatch { voice_on: Some(true), ..Default::default() }, cx));
    });
    h.settle();

    // Arriving assistant chat message starts speech.
    let m2 = sample_assistant_message(&note_id, "m-on-1", "Read this aloud.");
    h.cx.update(|cx| route(CoreEvent::Message(m2.clone()), cx));
    h.cx.update(|cx| {
        let v = Models::get(cx).voice.read(cx);
        assert!(v.has_spoken("m-on-1"));
        assert!(v.is_starting_speech(), "expected auto-read to start speech when voice_on is true");
    });

    // Simulate helper confirming playback started, then verify typing in the editor interrupts it.
    h.cx.update(|cx| {
        route(
            CoreEvent::Voice(VoiceEvent::Speaking { message_id: Some("m-on-1".into()), playing: true }),
            cx,
        );
    });
    assert!(h.snapshot().voice.playing);

    // Dispatch a typing transaction in the active editor -> emits EditorEvent::Typed -> interrupts speech.
    h.cx.update(|cx| {
        let ed = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
        ed.update(cx, |e, cx| {
            let mut tr = Transaction::new(e.state(), Origin::Input, e.now_ms());
            let _ = tr.insert_text("a", None);
            e.dispatch(tr, cx);
        });
    });
    h.cx.update(|cx| {
        let v = Models::get(cx).voice.read(cx);
        assert!(!v.playing, "typing must stop active speech");
        assert!(!v.is_starting_speech(), "typing must cancel pending speech");
        assert_eq!(v.speaking_message_id, None);
    });

    // Routing the same message id again must NOT re-trigger speech (deduped).
    h.cx.update(|cx| route(CoreEvent::Message(m2), cx));
    h.cx.update(|cx| {
        assert!(!Models::get(cx).voice.read(cx).is_starting_speech(), "duplicate message id must not re-speak");
    });
}

// ---------------------------------------------------------------------------
// 4. Idle listening pill requests 0 animation frames
// ---------------------------------------------------------------------------

#[test]
fn idle_listening_pill_requests_zero_animation_frames() {
    let mut h = launch(Fixture::default());
    h.draw().advance(Duration::from_millis(500));
    assert_eq!(h.snapshot().voice_mode, "off");

    let ws = h.workspace.clone().expect("workspace");
    // Move focus off the editor so the 530ms caret blink timer does not trigger editor/workspace redraws.
    h.cx.update_window(h.window, |_, window, cx| {
        let fh = ws.read(cx).focus_handle();
        window.focus(&fh, cx);
    })
    .expect("focus workspace");
    h.draw().advance(Duration::from_millis(100));

    h.cx.update(|cx| {
        assert!(!ws.read(cx).listening_pill_mounted(cx), "idle listening pill must not mount");
    });

    // Advance the clock by 1s while idle: Workspace must not schedule any animation frames.
    let renders_before = h.cx.update(|cx| ws.read(cx).render_count());
    h.advance(Duration::from_millis(1000));
    let renders_after = h.cx.update(|cx| ws.read(cx).render_count());
    assert_eq!(renders_after, renders_before, "idle listening pill must request 0 animation frames");

    // Transition Off -> Hold (with active levels) -> Off and advance past the 160ms exit transition; pill unmounts cleanly.
    h.cx.update(|cx| {
        Models::cloned(cx).voice.update(cx, |v, cx| v.seed_listening(VoiceMode::Hold, [0.2, 0.4, 0.6, 0.4, 0.2], cx));
    });
    h.draw().advance(Duration::from_millis(200));
    assert_eq!(h.snapshot().voice_mode, "hold");
    h.cx.update(|cx| {
        assert!(ws.read(cx).listening_pill_mounted(cx), "listening pill must mount while active");
    });

    h.cx.update(|cx| {
        Models::cloned(cx).voice.update(cx, |v, cx| v.seed_listening(VoiceMode::Off, [0.2, 0.4, 0.6, 0.4, 0.2], cx));
    });
    h.draw().advance(Duration::from_millis(300)).draw();
    assert_eq!(h.snapshot().voice_mode, "off");
    h.cx.update(|cx| {
        assert!(!ws.read(cx).listening_pill_mounted(cx), "listening pill must unmount after exit");
    });

    // Advance another 1s after exit: 0 animation frames requested.
    let renders_before_exit = h.cx.update(|cx| ws.read(cx).render_count());
    h.advance(Duration::from_millis(1000));
    let renders_after_exit = h.cx.update(|cx| ws.read(cx).render_count());
    assert_eq!(renders_after_exit, renders_before_exit, "exited listening pill must request 0 animation frames");
}
