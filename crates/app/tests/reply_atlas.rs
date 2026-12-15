//! Math images the cache evicts must leave the GPU sprite atlas too, however often replies churn and the theme flips.
#![cfg(feature = "test-support")]

mod common;

use std::collections::HashSet;
use std::time::Duration;

use common::replies::{alpha_with_replies, churn};
use duragon_app::editor::math;
use duragon_app::theme;
use duragon_app::verify::harness::Harness;
use duragon_core::model::Appearance;

const THREADS: usize = 10;

/// Painted math images the atlas still holds although the cache no longer does.
fn orphans(h: &mut Harness) -> usize {
    let cached: HashSet<_> = math::cached_images().iter().map(|i| i.id).collect();
    let tracked = math::tracked_images();
    h.cx.update_window(h.window, |_, window, _| {
        tracked.iter().filter(|i| window.has_image_atlas_entry(i) && !cached.contains(&i.id)).count()
    })
    .expect("window")
}

fn painted(h: &mut Harness) -> usize {
    let tracked = math::tracked_images();
    h.cx.update_window(h.window, |_, window, _| tracked.iter().filter(|i| window.has_image_atlas_entry(i)).count()).expect("window")
}

fn set_appearance(h: &mut Harness, appearance: Appearance) {
    h.cx.update(|cx| theme::update_inputs(cx, |i| i.appearance = appearance));
    h.draw().advance(Duration::from_millis(900));
    h.draw();
}

#[test]
fn evicted_math_images_do_not_pile_up_in_the_sprite_atlas() {
    math::track_images();
    let (mut h, _alpha, _beta) = alpha_with_replies(THREADS);
    set_appearance(&mut h, Appearance::Light);
    churn(&mut h);
    println!("ATLAS after churn          produced {:>4}  in atlas {:>4}  orphaned {:>4}", math::tracked_images().len(), painted(&mut h), orphans(&mut h));
    for round in 1..=2 {
        set_appearance(&mut h, Appearance::Dark);
        churn(&mut h);
        set_appearance(&mut h, Appearance::Light);
        churn(&mut h);
        println!("ATLAS after toggle round {round} produced {:>4}  in atlas {:>4}  orphaned {:>4}", math::tracked_images().len(), painted(&mut h), orphans(&mut h));
    }
    let orphaned = orphans(&mut h);
    assert_eq!(orphaned, 0, "{orphaned} evicted math images are still in the sprite atlas");
}
