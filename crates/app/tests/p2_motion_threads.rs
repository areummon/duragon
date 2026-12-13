//! Parity2 motion-threads: the motion of threads, the margin, the reading pencil and the q-marks, sampled on the
//! headless harness against the curves of `src/styles/motion.css` and `Thread.svelte` on `master`.
#![cfg(feature = "test-support")]

use std::time::Duration;

use duragon_app::motion::Ease;
use duragon_app::state::Models;
use duragon_app::verify::harness::{launch_with, Fixture, Harness, Root};
use duragon_app::views::thread_card::ThreadCard;
use duragon_core::model::{QuestionPlacement, ThreadStatus};
use gpui_kit::{px, size, Entity};
use serde_json::json;

const Q1: &str = "Photosynthesis happens in the mitochondria.";
const Q2: &str = "Respiration needs oxygen.";

fn near(got: f32, want: f32, what: &str) {
    assert!((got - want).abs() < 2e-3, "{what}: got {got}, want {want}");
}

fn fixture() -> Fixture {
    let doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Biology" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": format!("Start. {Q1} Middle. {Q2} End.") }] }
        ]
    });
    Fixture {
        notes: vec![("Biology".into(), doc)],
        open_threads: vec![("Biology".into(), Q1.into()), ("Biology".into(), Q2.into())],
        replace_default_note: true,
        ..Fixture::default()
    }
}

fn launch(reduced: bool) -> Harness {
    let mut h = launch_with(fixture(), Root::App, size(px(1280.), px(860.)));
    h.cx.update(|cx| cx.set_reduce_motion(reduced));
    h.cx.update_window(h.window, |_, _, cx| {
        Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.question_placement = QuestionPlacement::Right, cx));
    })
    .expect("right placement");
    h.cx.update_window(h.window, |_, _, cx| {
        Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.question_placement = QuestionPlacement::Right, cx));
    })
    .expect("right placement");
    h
}

fn thread_ids(h: &mut Harness) -> Vec<String> {
    h.cx.update_window(h.window, |_, _, cx| {
        Models::get(cx).session.read(cx).scope().unwrap().threads.read(cx).list.iter().map(|t| t.id.clone()).collect()
    })
    .expect("ids")
}

fn card(h: &mut Harness, tid: &str) -> Option<Entity<ThreadCard>> {
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| ws.read(cx).page.read(cx).margin.read(cx).card_for(tid)).expect("card")
}

fn motion(h: &mut Harness, tid: &str) -> duragon_app::views::thread_motion::ThreadMotion {
    let c = card(h, tid).expect("margin card");
    h.cx.update_window(h.window, |_, _, cx| c.read(cx).motion()).expect("motion")
}

/// Draws until the margin has made the thread's card, without moving the clock, so the card's first frame is time 0.
fn until_card(h: &mut Harness, tid: &str) {
    for _ in 0..8 {
        h.draw();
        if card(h, tid).is_some() {
            return;
        }
    }
    panic!("the margin never made a card for {tid}");
}

fn open(h: &mut Harness, tid: &str) {
    let tid = tid.to_string();
    h.cx.update_window(h.window, |_, window, cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        th.update(cx, |t, cx| t.open_thread_in(Some(tid), window, cx));
    })
    .expect("open");
}

#[test]
fn a_margin_thread_settles_in_over_200ms_ease_out() {
    let mut h = launch(false);
    let tid = thread_ids(&mut h).remove(0);
    until_card(&mut h, &tid);
    let m = motion(&mut h, &tid);
    near(m.opacity, 0.0, "opacity at 0");
    near(m.y, -2.0, "y at 0");
    for ms in [50u64, 50, 100, 100] {
        h.advance(Duration::from_millis(ms));
        h.draw();
    }
    let m = motion(&mut h, &tid);
    near(m.opacity, 1.0, "opacity at 300ms");
    near(m.y, 0.0, "y at 300ms");
}

#[test]
fn a_margin_thread_settle_samples_the_curve_and_only_fades_when_reduced() {
    for reduced in [false, true] {
        let mut h = launch(reduced);
        let tid = thread_ids(&mut h).remove(0);
        until_card(&mut h, &tid);
        let mut at = 0.0f32;
        for ms in [25.0f32, 25.0, 50.0, 100.0] {
            h.advance(Duration::from_millis(ms as u64));
            h.draw();
            at += ms;
            let m = motion(&mut h, &tid);
            let want = Ease::Settle.sample(at / 200.0);
            near(m.opacity, want, &format!("opacity at {at}ms reduced={reduced}"));
            near(m.y, if reduced { 0.0 } else { -2.0 * (1.0 - want) }, &format!("y at {at}ms reduced={reduced}"));
        }
    }
}

#[test]
fn an_opened_margin_thread_fades_its_composer_in_and_draws_its_edge_after_640ms() {
    let mut h = launch(false);
    let tid = thread_ids(&mut h).remove(0);
    until_card(&mut h, &tid);
    h.advance(Duration::from_millis(400));
    h.draw();
    open(&mut h, &tid);
    h.draw();
    let m = motion(&mut h, &tid);
    near(m.composer, 0.0, "composer at 0");
    near(m.edge_height, 0.0, "edge at 0");
    near(m.edge_alpha, 1.0, "edge alpha at 0");
    h.advance(Duration::from_millis(90));
    h.draw();
    let m = motion(&mut h, &tid);
    near(m.composer, Ease::Settle.sample(0.5), "composer at 90ms");
    near(m.edge_height, 0.0, "the edge waits out its delay");
    h.advance(Duration::from_millis(550 + 350));
    h.draw();
    let m = motion(&mut h, &tid);
    near(m.composer, 1.0, "composer at the end");
    near(m.edge_height, Ease::Tether.sample(0.5), "edge at 350ms into its draw");
    h.advance(Duration::from_millis(350));
    h.draw();
    near(motion(&mut h, &tid).edge_height, 1.0, "edge at the end");
}

#[test]
fn an_opened_margin_thread_edge_fades_in_full_height_when_reduced() {
    let mut h = launch(true);
    let tid = thread_ids(&mut h).remove(0);
    until_card(&mut h, &tid);
    h.advance(Duration::from_millis(400));
    h.draw();
    open(&mut h, &tid);
    h.draw();
    let m = motion(&mut h, &tid);
    near(m.edge_height, 1.0, "edge height at 0");
    near(m.edge_alpha, 0.0, "edge alpha at 0");
    h.advance(Duration::from_millis(640 + 350));
    h.draw();
    let m = motion(&mut h, &tid);
    near(m.edge_height, 1.0, "edge height at 350ms into its fade");
    near(m.edge_alpha, Ease::Tether.sample(0.5), "edge alpha at 350ms into its fade");
}

#[test]
fn the_pin_turns_over_150ms_when_the_thread_is_pinned() {
    let mut h = launch(false);
    let tid = thread_ids(&mut h).remove(0);
    until_card(&mut h, &tid);
    h.advance(Duration::from_millis(400));
    open(&mut h, &tid);
    h.draw();
    near(motion(&mut h, &tid).pin_turn, std::f32::consts::FRAC_PI_4, "unpinned");
    let id = tid.clone();
    h.cx.update_window(h.window, |_, _, cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        th.update(cx, |t, cx| t.toggle_pin(id, cx));
    })
    .expect("pin");
    h.draw();
    h.advance(Duration::from_millis(75));
    h.draw();
    near(motion(&mut h, &tid).pin_turn, std::f32::consts::FRAC_PI_4 * (1.0 - Ease::Ui.sample(0.5)), "pin at 75ms");
    h.advance(Duration::from_millis(75));
    h.draw();
    near(motion(&mut h, &tid).pin_turn, 0.0, "pin at 150ms");
}

#[test]
fn resolving_a_margin_thread_keeps_it_drawn_for_200ms_then_resolves_it() {
    let mut h = launch(false);
    let tid = thread_ids(&mut h).remove(0);
    until_card(&mut h, &tid);
    h.advance(Duration::from_millis(400));
    h.draw();
    let c = card(&mut h, &tid).expect("card");
    h.cx.update_window(h.window, |_, _, cx| c.update(cx, |c, cx| c.leave(ThreadStatus::Resolved, cx))).expect("leave");
    h.draw();
    h.advance(Duration::from_millis(100));
    h.draw();
    let m = motion(&mut h, &tid);
    near(m.opacity, 1.0, "the settle fill keeps a margin thread drawn while it leaves");
    near(m.y, 0.0, "and where it is");
    let status = |h: &mut Harness| {
        let id = tid.clone();
        h.cx.update_window(h.window, |_, _, cx| {
            Models::get(cx).session.read(cx).scope().unwrap().threads.read(cx).find(&id).map(|t| t.status)
        })
        .expect("status")
    };
    assert_eq!(status(&mut h), Some(ThreadStatus::Open), "still open at 100ms");
    h.advance(Duration::from_millis(150));
    assert_eq!(status(&mut h), Some(ThreadStatus::Resolved), "resolved after 200ms");
}

#[test]
fn a_thread_leaving_lets_the_one_below_glide_up_over_340ms() {
    let mut h = launch(false);
    h.draw().advance(Duration::from_millis(600));
    h.draw();
    let ws = h.workspace.clone().expect("workspace");
    let slots = |h: &mut Harness| {
        let ws = ws.clone();
        h.cx.update_window(h.window, |_, _, cx| ws.read(cx).page.read(cx).margin.read(cx).last_slots().to_vec()).expect("slots")
    };
    let before = slots(&mut h);
    assert_eq!(before.len(), 2, "both threads have a slot: {before:?}");
    let (first, second) = if before[0].3 <= before[1].3 { (&before[0], &before[1]) } else { (&before[1], &before[0]) };
    let (first_id, second_id, from) = (first.0.clone(), second.0.clone(), second.3);

    h.cx.update_window(h.window, |_, _, cx| {
        let th = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        th.update(cx, |t, cx| t.set_status(first_id, ThreadStatus::Resolved, cx));
    })
    .expect("resolve");
    h.draw();
    let y_at = |h: &mut Harness| slots(h).iter().find(|s| s.0 == second_id).map(|s| s.3).expect("slot");
    near(y_at(&mut h), from, "the slot starts where it was");
    for _ in 0..2 {
        h.advance(Duration::from_millis(85));
        h.draw();
    }
    let mid = y_at(&mut h);
    h.advance(Duration::from_millis(1000));
    h.draw();
    let to = y_at(&mut h);
    assert!(to < from - 10.0, "the slot ends above where it was: {from} -> {to}");
    near(mid, from + (to - from) * Ease::Step.sample(0.5), "the slot at 170ms");
}

#[test]
fn a_q_mark_fades_in_over_240ms_and_rests_at_full_opacity() {
    let mut h = launch(false);
    h.cx.update_window(h.window, |_, _, cx| {
        Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.question_placement = QuestionPlacement::Marks, cx));
    })
    .expect("marks");
    let marks = |h: &mut Harness| {
        h.cx.update_window(h.window, |_, _, cx| {
            let editor = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
            editor.read(cx).widget_q_marks().iter().map(|m| m.read(cx).opacity()).collect::<Vec<f32>>()
        })
        .expect("marks")
    };
    let mut seen = Vec::new();
    for _ in 0..8 {
        h.draw();
        seen = marks(&mut h);
        if !seen.is_empty() {
            break;
        }
    }
    assert!(!seen.is_empty(), "marks mode mounts a q-mark per thread");
    assert!(seen.iter().all(|o| o.abs() < 2e-3), "invisible at 0: {seen:?}");
    h.advance(Duration::from_millis(120));
    h.draw();
    for o in marks(&mut h) {
        near(o, Ease::Settle.sample(0.5), "q-mark at 120ms");
    }
    h.advance(Duration::from_millis(300));
    h.draw();
    for o in marks(&mut h) {
        near(o, 1.0, "q-mark resting");
    }
}
