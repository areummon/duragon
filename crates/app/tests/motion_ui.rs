//! Parity2 `motion-ui`: motion sampled on the running app. Each test steps the test clock and reads what is drawn.
#![cfg(feature = "test-support")]

use std::time::Duration;

use duragon_app::state::Models;
use duragon_app::verify::harness::{launch, Fixture, Harness};
use gpui::Window;
use image::RgbaImage;

fn app() -> Harness {
    let mut h = launch(Fixture::default());
    h.draw();
    h
}

fn frame_after(h: &mut Harness, ms: u64) -> RgbaImage {
    h.cx.advance_clock(Duration::from_millis(ms));
    h.cx.update_window(h.window, |_, w: &mut Window, _| w.refresh()).expect("window");
    h.cx.capture_screenshot(h.window).expect("frame")
}

/// `Toast.svelte:8-9` `{#key seq}`: a replaced toast leaves (200ms) while the new one rises in.
#[test]
fn a_replaced_toast_stays_until_its_exit_ends() {
    let mut h = app();
    let show = |h: &mut Harness, text: &'static str| {
        h.cx.update(|cx| Models::cloned(cx).toasts.update(cx, |t, cx| t.show(text, None, cx)));
        h.settle();
    };
    let on_screen = |h: &mut Harness| {
        let ws = h.workspace.clone().expect("workspace");
        h.cx.update(|cx| ws.read(cx).toasts_on_screen())
    };
    show(&mut h, "first");
    for _ in 0..4 {
        frame_after(&mut h, 100);
    }
    assert_eq!(on_screen(&mut h), 1);
    show(&mut h, "second");
    frame_after(&mut h, 0);
    assert_eq!(on_screen(&mut h), 2, "the old toast is still leaving");
    frame_after(&mut h, 100);
    assert_eq!(on_screen(&mut h), 2, "half way through its exit");
    frame_after(&mut h, 110);
    frame_after(&mut h, 16);
    assert_eq!(on_screen(&mut h), 1, "gone once the 200ms exit has run");
}
