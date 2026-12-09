//! Motion parity with master, sampled over simulated time through the harness's frame delivery.
use duragon_app::motion::{Ease, Visual};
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
