//! Toast lifetime pauses and the sidebar's note rows fold when trashed.
#![cfg(feature = "test-support")]

use std::time::Duration;

use duragon_app::motion::Visual;
use duragon_app::state::Models;
use duragon_app::verify::harness::{launch, Fixture, Harness};
use duragon_core::model::DeleteMode;
use serde_json::json;

fn ms(h: &mut Harness, n: u64) {
    h.advance(Duration::from_millis(n));
}

fn show(h: &mut Harness) {
    h.cx.update(|cx| Models::cloned(cx).toasts.update(cx, |t, cx| t.show("Saved", None, cx)));
    h.settle();
}

fn toast_up(h: &mut Harness) -> bool {
    h.snapshot().toast.is_some()
}

fn with_toasts(h: &mut Harness, f: impl FnOnce(&mut duragon_app::state::Toasts, &mut gpui::Context<duragon_app::state::Toasts>)) {
    h.cx.update(|cx| Models::cloned(cx).toasts.update(cx, f));
    h.settle();
}

#[test]
fn a_toast_lives_six_seconds_untouched() {
    let mut h = launch(Fixture::default());
    show(&mut h);
    ms(&mut h, 5900);
    assert!(toast_up(&mut h));
    ms(&mut h, 200);
    assert!(!toast_up(&mut h));
}

#[test]
fn hovering_a_toast_holds_its_lifetime_and_leaving_resumes_the_remainder() {
    let mut h = launch(Fixture::default());
    show(&mut h);
    ms(&mut h, 4000);
    with_toasts(&mut h, |t, cx| t.set_hovered(true, cx));
    ms(&mut h, 10_000);
    assert!(toast_up(&mut h), "still up after 10s under the pointer");
    with_toasts(&mut h, |t, cx| t.set_hovered(false, cx));
    ms(&mut h, 1900);
    assert!(toast_up(&mut h), "2000ms were left");
    ms(&mut h, 200);
    assert!(!toast_up(&mut h));
}

#[test]
fn an_inactive_window_holds_the_lifetime_too() {
    let mut h = launch(Fixture::default());
    show(&mut h);
    ms(&mut h, 3000);
    with_toasts(&mut h, |t, cx| t.set_window_active(false, cx));
    ms(&mut h, 20_000);
    assert!(toast_up(&mut h));
    with_toasts(&mut h, |t, cx| t.set_window_active(true, cx));
    ms(&mut h, 2900);
    assert!(toast_up(&mut h));
    ms(&mut h, 200);
    assert!(!toast_up(&mut h));
}

#[test]
fn a_trashed_note_row_folds_away_over_200ms() {
    let doc = |t: &str| json!({"type":"doc","content":[{"type":"title","content":[{"type":"text","text":t}]},{"type":"paragraph"}]});
    let mut h = launch(Fixture { notes: vec![("Alpha".into(), doc("Alpha")), ("Beta".into(), doc("Beta"))], replace_default_note: true, ..Fixture::default() });
    h.cx.update_window(h.window, |_, window, cx| Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(true, window, cx))).expect("sidebar");
    h.draw();
    ms(&mut h, 700);
    let id = h.snapshot().notes.iter().find(|n| n.title == "Beta").expect("Beta").id.clone();
    let key = format!("sidebar-row-fold-{id}");
    assert_eq!(h.motion::<Visual>(&key).expect("row drawn").reveal, 1.0);
    h.cx.update(|cx| {
        let id = id.clone();
        Models::cloned(cx).session.update(cx, |s, cx| s.delete_note(id, DeleteMode::Duragon, cx))
    });
    h.settle();
    ms(&mut h, 16);
    ms(&mut h, 100);
    let mid = h.motion::<Visual>(&key).expect("row still folding");
    assert!(mid.reveal > 0.0 && mid.reveal < 1.0 && mid.opacity < 1.0, "mid fold: {mid:?}");
    ms(&mut h, 400);
    let after = h.motion::<Visual>(&key).map(|v| v.reveal);
    assert!(after.is_none_or(|r| r < 0.01), "folded: {after:?}");
}
