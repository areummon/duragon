//! Audit unit A: dialog cards are authored in rems so their pop scale applies, and the trash confirm swap and
//! buttons move.
#![cfg(feature = "test-support")]

use std::time::Duration;

use duragon_app::state::{Layer, Modal, Models};
use duragon_app::verify::harness::{launch, Fixture, Harness};
use gpui::Window;
use image::RgbaImage;

fn frame_after(h: &mut Harness, ms: u64) -> RgbaImage {
    h.cx.advance_clock(Duration::from_millis(ms));
    h.cx.update_window(h.window, |_, w: &mut Window, _| w.refresh()).expect("window");
    h.cx.capture_screenshot(h.window).expect("frame")
}

fn open(h: &mut Harness, modal: Modal) {
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(modal), window, cx));
    })
    .expect("open");
}

/// Width of the run of pixels around the image centre that match the paper-ish pixel left of centre text.
fn run_width(img: &RgbaImage, y: u32) -> u32 {
    let cx = img.width() / 2;
    let base = *img.get_pixel(cx, y);
    let near = |p: &image::Rgba<u8>| (0..3).all(|i| (p[i] as i32 - base[i] as i32).abs() <= 6);
    let mut l = cx;
    while l > 0 && near(img.get_pixel(l - 1, y)) {
        l -= 1;
    }
    let mut r = cx;
    while r + 1 < img.width() && near(img.get_pixel(r + 1, y)) {
        r += 1;
    }
    r - l + 1
}

fn pop_widths(modal: Modal, y_frac: f32) -> (u32, u32) {
    let mut h = launch(Fixture::default());
    h.draw();
    open(&mut h, modal);
    h.settle();
    let early = frame_after(&mut h, 30);
    let y = (early.height() as f32 * y_frac) as u32;
    let early_w = run_width(&early, y);
    for _ in 0..8 {
        frame_after(&mut h, 50);
    }
    let rest = frame_after(&mut h, 50);
    (early_w, run_width(&rest, y))
}

#[test]
fn trash_card_is_scaled_mid_pop_and_rests_at_full_size() {
    let (early, rest) = pop_widths(Modal::Trash, 0.5);
    assert_eq!(rest, 560, "resting width is unchanged");
    assert!(early + 3 <= rest, "mid-pop card is narrower than at rest: {early} vs {rest}");
}

#[test]
fn history_card_is_scaled_mid_pop_and_rests_at_full_size() {
    let (early, rest) = pop_widths(Modal::History, 0.5);
    assert_eq!(rest, 460, "resting width is unchanged");
    assert!(early + 3 <= rest, "mid-pop card is narrower than at rest: {early} vs {rest}");
}
