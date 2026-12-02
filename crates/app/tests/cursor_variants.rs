//! Custom-cursor variant selection that the Wayland backend relies on (F1): the buffer
//! attached for an output must be a variant whose bitmap is a multiple of its own scale,
//! and each (serial, scale) pair is a distinct buffer.
use std::sync::Arc;

use gpui::{custom_cursor, CursorVariant, TestAppContext};

fn variant(scale: u32, side: u32) -> CursorVariant {
    CursorVariant { scale, image: Arc::new(image::RgbaImage::new(side, side)), hotspot: (0, 0) }
}

fn register(id: u16, variants: Vec<CursorVariant>) -> Arc<gpui::CustomCursor> {
    let cx = TestAppContext::single();
    cx.update(|cx| cx.register_cursor(id, variants));
    custom_cursor(id).expect("registered")
}

#[test]
fn picks_the_variant_for_each_output_scale() {
    let cursor = register(9001, vec![variant(1, 24), variant(2, 48)]);
    assert_eq!(cursor.variant_for_buffer_scale(1.0).unwrap().scale, 1);
    assert_eq!(cursor.variant_for_buffer_scale(2.0).unwrap().scale, 2);
    assert_eq!(cursor.variant_for_buffer_scale(3.0).unwrap().scale, 2, "falls back to the largest");
}

#[test]
fn never_offers_a_bitmap_that_is_not_a_multiple_of_its_scale() {
    let cursor = register(9002, vec![variant(1, 24), variant(2, 47)]);
    assert_eq!(cursor.variant_for_buffer_scale(2.0).unwrap().scale, 1, "the 47px 2x bitmap is skipped");
    let none = register(9003, vec![variant(2, 47)]);
    assert!(none.variant_for_buffer_scale(2.0).is_none());
}

#[test]
fn re_registering_gets_a_new_serial_so_per_serial_caches_rebuild() {
    let first = register(9004, vec![variant(1, 24)]);
    let second = register(9004, vec![variant(1, 24)]);
    assert_ne!(first.serial, second.serial);
}
