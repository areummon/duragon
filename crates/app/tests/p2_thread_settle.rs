#![cfg(feature = "test-support")]
//! After a thread card arrives and its tether window ends, the incremental frame equals a refreshed one.

use std::time::Duration;

use duragon_app::state::Models;
use duragon_app::verify::harness::{launch_with, Fixture, Harness, Root};
use gpui_kit::{px, size};
use serde_json::{json, Value};

const QUOTE: &str = "Photosynthesis happens in the mitochondria.";

fn doc(n: usize) -> Value {
    let mut content = vec![json!({ "type": "title", "content": [{ "type": "text", "text": "Biology" }] })];
    content.push(json!({ "type": "paragraph", "content": [{ "type": "text", "text": format!("Start. {QUOTE} End.") }] }));
    for i in 0..n {
        content.push(json!({ "type": "paragraph", "content": [{ "type": "text", "text": format!("Line {i} of the long body text, findme here.") }] }));
    }
    json!({ "type": "doc", "content": content })
}

fn fixture() -> Fixture {
    Fixture {
        notes: vec![("Other".into(), doc(3)), ("Biology".into(), doc(60))],
        open_threads: vec![("Biology".into(), QUOTE.into())],
        replace_default_note: true,
        ..Fixture::default()
    }
}

fn wait(h: &mut Harness, ms: u64) {
    let mut left = ms;
    while left > 0 {
        let step = left.min(16);
        left -= step;
        h.advance(Duration::from_millis(step));
        h.cx.update_window(h.window, |_, w, cx| { w.simulate_next_frame(cx); }).expect("frame");
        h.settle();
    }
}

#[test]
fn a_thread_that_has_settled_leaves_no_stale_tether() {
    let mut h = launch_with(fixture(), Root::App, size(px(1280.), px(860.)));
    h.draw();
    wait(&mut h, 1200);
    let thread = h.cx.update(|cx| {
        let threads = Models::get(cx).session.read(cx).scope().unwrap().threads.clone();
        let mut t = threads.read(cx).list[0].clone();
        t.id = "probe-thread".into();
        t.quote = "Line 2 of the long body text".into();
        (threads, t)
    });
    h.cx.update(|cx| thread.0.update(cx, |t, cx| t.seed_thread(thread.1.clone(), true, cx)));
    wait(&mut h, 80);
    wait(&mut h, 2500);
    h.settle();
    let inc = h.cx.capture_screenshot(h.window).expect("inc");
    h.cx.update_window(h.window, |_, w, _| w.refresh()).expect("refresh");
    h.settle();
    let full = h.cx.capture_screenshot(h.window).expect("full");
    let (mut x0, mut y0, mut x1, mut y1, mut n) = (u32::MAX, u32::MAX, 0, 0, 0);
    for (x, y, p) in inc.enumerate_pixels() {
        let q = full.get_pixel(x, y);
        if p.0.iter().zip(q.0.iter()).any(|(a, b)| a.abs_diff(*b) > 8) {
            n += 1;
            x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y);
        }
    }
    assert_eq!(n, 0, "a settled thread card must draw the same incrementally as after a full refresh (differs in ({x0},{y0})-({x1},{y1}))");
}
