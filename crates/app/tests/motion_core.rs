//! Motion parity with master, sampled over simulated time through the harness's frame delivery.
use std::time::Duration;

use duragon_app::motion::{Ease, Visual};
use duragon_app::views::note_header::HeaderMenu;
use duragon_core::model::{Appearance, InkColour};
use duragon_app::state::Models;
use duragon_app::verify::harness::{launch, Fixture, Harness};

fn close(got: f32, want: f32, label: &str) {
    assert!((got - want).abs() < 2e-3, "{label}: got {got}, want {want}");
}

fn drawer(h: &mut Harness) -> Visual {
    h.motion::<Visual>("sidebar-drawer").expect("the sidebar drew its drawer")
}

/// Master `.sidebar { transition: opacity 380ms ease-drawer, transform 380ms ease-drawer }` from translateX(-24px).
#[test]
fn advancing_the_clock_delivers_frames_so_a_drawer_keeps_moving() {
    let mut h = launch(Fixture::default());
    h.draw();
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("open sidebar");
    let times = [0, 96, 192, 288, 384];
    let seen = h.sample(&times, drawer);
    for (ms, v) in times.iter().zip(seen) {
        let e = Ease::Drawer.sample((*ms as f32 / 380.0).min(1.0));
        close(v.opacity, e, &format!("opacity at {ms}ms"));
        close(f32::from(v.offset.x), -24.0 * (1.0 - e), &format!("x at {ms}ms"));
    }
}

fn set_appearance(h: &mut Harness, appearance: Appearance) {
    h.cx.update(|cx| Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.appearance = appearance, cx)));
    h.settle();
}

fn cross_fade(h: &mut Harness, generation: u64) -> Option<f32> {
    h.motion::<f32>(&format!("theme-cross-fade-{generation}"))
}

/// Master `::view-transition-new(root) { animation: ui-fade 250ms ease-theme }` over the old picture: the old frame's
/// weight is `1 - ease-theme(t / 250)`. Not in master's reduced-motion rules, so it plays there too.
fn assert_cross_fade_curve(h: &mut Harness) {
    let times = [0, 64, 128, 192, 240];
    let seen = h.sample(&times, |h| cross_fade(h, 1));
    for (ms, v) in times.iter().zip(seen) {
        let want = 1.0 - Ease::Theme.sample(*ms as f32 / 250.0);
        close(v.expect("the old frame is drawn"), want, &format!("old frame at {ms}ms"));
    }
}

#[test]
fn a_light_dark_switch_cross_fades_the_old_frame_with_ease_theme() {
    let mut h = launch(Fixture::default());
    set_appearance(&mut h, Appearance::Dark);
    assert_cross_fade_curve(&mut h);
}

#[test]
fn the_cross_fade_plays_under_reduced_motion() {
    let mut h = launch(Fixture::default());
    h.cx.update(|cx| cx.set_reduce_motion(true));
    set_appearance(&mut h, Appearance::Dark);
    assert_cross_fade_curve(&mut h);
}

#[test]
fn the_system_turning_dark_cross_fades_in_system_mode() {
    let mut h = launch(Fixture::default());
    h.cx.update_window(h.window, |_, _, cx| duragon_app::theme::update_inputs(cx, |i| i.system_dark = true)).expect("window");
    h.settle();
    assert_cross_fade_curve(&mut h);
}

#[test]
fn no_cross_fade_when_the_shown_theme_stays_the_same() {
    let mut h = launch(Fixture::default());
    set_appearance(&mut h, Appearance::Light);
    h.cx.update(|cx| Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.ink_colour = InkColour::Blue, cx)));
    h.settle();
    h.advance(Duration::from_millis(32));
    assert_eq!(cross_fade(&mut h, 1), None, "neither System to Light nor an ink change fades the window");
    assert!(!h.snapshot().theme.switching);
}

/// Master's `data-switching` lasts one style recalc: a transition started after the switch frame runs in full.
#[test]
fn transitions_run_again_on_the_frame_after_a_switch() {
    let mut h = launch(Fixture::default());
    set_appearance(&mut h, Appearance::Dark);
    assert!(h.snapshot().theme.switching, "the switch frame has transitions off");
    h.frame();
    assert!(!h.snapshot().theme.switching);
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("open sidebar");
    let v = h.sample(&[96], drawer)[0];
    close(v.opacity, Ease::Drawer.sample(96.0 / 380.0), "drawer opacity 96ms after a switch");
}

/// The old picture covers popovers painted in the deferred pass too, so the first frame of a switch looks exactly like
/// the frame before it.
#[test]
fn the_switch_frame_shows_the_old_picture_over_open_popovers() {
    let mut h = launch(Fixture::default());
    let header = h.cx.update(|cx| h.workspace.clone().expect("workspace").read(cx).page.read(cx).header.clone());
    h.cx.update(|cx| header.update(cx, |hd, cx| hd.toggle_menu(HeaderMenu::Export, cx)));
    h.advance(Duration::from_millis(400));
    let before = h.cx.capture_screenshot(h.window).expect("frame");
    set_appearance(&mut h, Appearance::Dark);
    let during = h.cx.capture_screenshot(h.window).expect("frame");
    let worst = before
        .pixels()
        .zip(during.pixels())
        .map(|(a, b)| a.0.iter().zip(b.0).map(|(x, y)| x.abs_diff(y)).max().unwrap_or(0))
        .max()
        .unwrap_or(0);
    assert!(worst <= 3, "the switch frame differs from the old one by {worst} in some channel");
}
