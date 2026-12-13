//! Smooth scrolling: the glide a browser gives `scrollTo({ behavior: 'smooth' })` and `scrollIntoView`.
//! A run eases the scroll position from where it was to a target in [`SMOOTH`]; reduced motion jumps. A scroll the
//! user made meanwhile cancels the run, as a wheel turn does in a browser.
use std::time::{Duration, Instant};

use gpui_kit::*;

use super::{Ease, Motion};

/// A programmatic smooth scroll: CSS `ease-out` over 350ms.
pub const SMOOTH: Motion = Motion::new(350, Ease::Settle);
/// `follow.ts`: a block unfolding is kept in view for 220ms.
pub const FOLLOW_MS: u64 = 220;
/// `scroll-margin-bottom: 12px` on unfolding customize rows.
pub const FOLLOW_MARGIN: f32 = 12.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target {
    /// The end of the content, wherever it grows to while the run is going.
    Bottom,
    /// A scroll position in px from the top.
    Y(f32),
}

#[derive(Clone, Copy)]
struct Run {
    from: f32,
    target: Target,
    start: Instant,
    ms: u32,
    ease: Ease,
    last: f32,
}

#[derive(Default)]
pub struct SmoothScroll {
    run: Option<Run>,
}

impl SmoothScroll {
    /// Starts a run from `from`. Under reduced motion it returns the position to jump to instead.
    pub fn go(&mut self, target: Target, from: f32, max: f32, now: Instant, reduced: bool) -> Option<f32> {
        if reduced {
            self.run = None;
            return Some(resolve(target, max));
        }
        self.run = Some(Run { from, target, start: now, ms: SMOOTH.ms, ease: SMOOTH.ease, last: from });
        None
    }

    pub fn active(&self) -> bool {
        self.run.is_some()
    }

    /// The position at `now` for a handle currently at `current`, or `None` when idle, finished or interrupted.
    pub fn sample(&mut self, current: f32, max: f32, now: Instant) -> Option<f32> {
        let run = self.run?;
        if (current - run.last).abs() > 1.0 {
            self.run = None;
            return None;
        }
        let t = (now.saturating_duration_since(run.start).as_secs_f32() / Duration::from_millis(run.ms as u64).as_secs_f32()).min(1.0);
        let to = resolve(run.target, max);
        let y = run.from + (to - run.from) * run.ease.sample(t);
        if t >= 1.0 {
            self.run = None;
        } else if let Some(r) = self.run.as_mut() {
            r.last = y;
        }
        Some(y)
    }

    /// Moves `handle` along the run for this frame and asks for the next.
    pub fn drive(&mut self, handle: &ScrollHandle, window: &mut Window, cx: &mut App) {
        if self.run.is_none() {
            return;
        }
        let current = -f32::from(handle.offset().y);
        let max = f32::from(handle.max_offset().y).max(0.0);
        let now = cx.background_executor().now();
        if let Some(y) = self.sample(current, max, now) {
            handle.set_offset(point(handle.offset().x, px(-y.clamp(0.0, max))));
        }
        if self.run.is_some() {
            window.request_animation_frame();
        }
    }

    /// Scrolls `handle` to `target` smoothly (instantly under reduced motion).
    pub fn scroll(&mut self, handle: &ScrollHandle, target: Target, window: &mut Window, cx: &mut App) {
        let reduced = crate::theme::sync_reduced_motion(cx);
        let current = -f32::from(handle.offset().y);
        let max = f32::from(handle.max_offset().y).max(0.0);
        let now = cx.background_executor().now();
        if let Some(y) = self.go(target, current, max, now, reduced) {
            handle.set_offset(point(handle.offset().x, px(-y.clamp(0.0, max))));
        }
        window.request_animation_frame();
    }
}

fn resolve(target: Target, max: f32) -> f32 {
    match target {
        Target::Bottom => max,
        Target::Y(y) => y.clamp(0.0, max.max(0.0)),
    }
}

/// Minimum scroll delta to keep `[el_top, el_bottom + margin]` inside `[container_top, container_bottom]`
/// (`scrollIntoView({ block: 'nearest' })` with `scroll-margin-bottom`).
pub fn keep_in_view_delta(el_top: f32, el_bottom: f32, container_top: f32, container_bottom: f32, margin: f32) -> f32 {
    if el_top < container_top {
        el_top - container_top
    } else if el_bottom + margin > container_bottom {
        let overflow = (el_bottom + margin) - container_bottom;
        overflow.min((el_top - container_top).max(0.0))
    } else {
        0.0
    }
}

#[derive(Clone, Copy)]
struct FollowRun {
    start: Instant,
    last_y: f32,
    reduced: bool,
}

/// `follow.ts`: keeps an unfolding block in view for [`FOLLOW_MS`] (instant under reduced motion, cancelled by user scroll).
#[derive(Default)]
pub struct FollowScroll {
    run: Option<FollowRun>,
}

impl FollowScroll {
    pub fn begin(&mut self, current_y: f32, now: Instant, reduced: bool) {
        self.run = Some(FollowRun { start: now, last_y: current_y, reduced });
    }

    pub fn cancel(&mut self) {
        self.run = None;
    }

    pub fn active(&self) -> bool {
        self.run.is_some()
    }

    /// Computes the next scroll offset for `el` inside `container`, or `None` when idle, in view, or interrupted.
    pub fn step(
        &mut self,
        current_y: f32,
        max: f32,
        el: Option<(f32, f32)>,
        container: (f32, f32),
        now: Instant,
    ) -> Option<f32> {
        let run = self.run?;
        if (current_y - run.last_y).abs() > 1.0 {
            self.run = None;
            return None;
        }
        let elapsed = now.saturating_duration_since(run.start);
        let done = run.reduced || elapsed >= Duration::from_millis(FOLLOW_MS);
        let mut next = None;
        if let Some((el_top, el_bottom)) = el {
            let (c_top, c_bottom) = container;
            if c_bottom > c_top {
                let delta = keep_in_view_delta(el_top, el_bottom, c_top, c_bottom, FOLLOW_MARGIN);
                if delta.abs() > 0.5 {
                    let y = (current_y + delta).clamp(0.0, max.max(0.0));
                    if let Some(r) = self.run.as_mut() {
                        r.last_y = y;
                    }
                    next = Some(y);
                }
            }
            if done {
                self.run = None;
            }
        } else if !run.reduced && elapsed >= Duration::from_millis(FOLLOW_MS) {
            self.run = None;
        }
        next
    }

    /// Starts keeping an unfolding block in view inside `handle`.
    /// The caller triggers a render (`cx.notify()`), where [`Self::drive`] requests animation frames.
    pub fn start(&mut self, handle: &ScrollHandle, cx: &mut App) {
        let reduced = crate::theme::sync_reduced_motion(cx);
        let current = -f32::from(handle.offset().y);
        let now = cx.background_executor().now();
        self.begin(current, now, reduced);
    }

    /// Advances the follow run for this frame and requests the next while active.
    pub fn drive(&mut self, handle: &ScrollHandle, el: Option<(f32, f32)>, window: &mut Window, cx: &mut App) {
        if self.run.is_none() {
            return;
        }
        let current = -f32::from(handle.offset().y);
        let max = f32::from(handle.max_offset().y).max(0.0);
        let bounds = handle.bounds();
        let container = (f32::from(bounds.top()), f32::from(bounds.bottom()));
        let now = cx.background_executor().now();
        if let Some(y) = self.step(current, max, el, container, now) {
            handle.set_offset(point(handle.offset().x, px(-y.clamp(0.0, max))));
        }
        if self.run.is_some() {
            window.request_animation_frame();
        }
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;
    use crate::motion::testkit::assert_close;

    fn run_samples(reduced: bool) -> Vec<f32> {
        let t0 = Instant::now();
        let mut s = SmoothScroll::default();
        let mut y = 100.0;
        let mut out = Vec::new();
        if let Some(jump) = s.go(Target::Y(500.0), y, 1000.0, t0, reduced) {
            return vec![jump];
        }
        for ms in [0u64, 87, 175, 350] {
            y = s.sample(y, 1000.0, t0 + Duration::from_millis(ms)).expect("running");
            out.push(y);
        }
        out
    }

    #[test]
    fn a_smooth_scroll_eases_out_over_350ms_like_the_browser() {
        let e = |f: f32| Ease::Settle.sample(f);
        let want = [100.0, 100.0 + 400.0 * e(0.25), 100.0 + 400.0 * e(0.5), 500.0];
        let got = run_samples(false);
        assert_eq!(got.len(), 4);
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 2.0, "{got:?} vs {want:?}");
        }
        assert_close("monotone", &[(got[1] > got[0]) as u8 as f32, (got[2] > got[1]) as u8 as f32, (got[3] > got[2]) as u8 as f32], &[1.0; 3]);
    }

    #[test]
    fn reduced_motion_jumps_to_the_target() {
        assert_eq!(run_samples(true), vec![500.0]);
    }

    #[test]
    fn a_run_to_the_bottom_follows_content_that_grows() {
        let t0 = Instant::now();
        let mut s = SmoothScroll::default();
        s.go(Target::Bottom, 0.0, 400.0, t0, false);
        let end = s.sample(0.0, 800.0, t0 + Duration::from_millis(350)).expect("last frame");
        assert!((end - 800.0).abs() < 1e-3, "ended at {end}");
        assert!(!s.active());
    }

    #[test]
    fn the_user_scrolling_cancels_the_run() {
        let t0 = Instant::now();
        let mut s = SmoothScroll::default();
        s.go(Target::Y(500.0), 100.0, 1000.0, t0, false);
        let y = s.sample(100.0, 1000.0, t0 + Duration::from_millis(100)).expect("running");
        assert!(s.sample(y + 80.0, 1000.0, t0 + Duration::from_millis(120)).is_none());
        assert!(!s.active());
    }

    #[test]
    fn follow_tracks_unfolding_bottom_for_follow_ms_and_stops() {
        let t0 = Instant::now();
        let mut f = FollowScroll::default();
        f.begin(0.0, t0, false);
        // Element unfolds past the 600px container bottom.
        let y1 = f.step(0.0, 400.0, Some((500.0, 620.0)), (100.0, 600.0), t0 + Duration::from_millis(80)).expect("scrolls");
        assert!((y1 - (20.0 + FOLLOW_MARGIN)).abs() < 1e-3, "got {y1}");
        assert!(f.active());
        // Still growing at 220ms: final adjustment, then stops.
        let y2 = f.step(y1, 400.0, Some((500.0 - y1, 680.0 - y1)), (100.0, 600.0), t0 + Duration::from_millis(FOLLOW_MS)).expect("final");
        assert!((y2 - (80.0 + FOLLOW_MARGIN)).abs() < 1e-3, "got {y2}");
        assert!(!f.active());
    }

    #[test]
    fn follow_jumps_once_under_reduced_motion_and_cancels_on_user_scroll() {
        let t0 = Instant::now();
        let mut f = FollowScroll::default();
        f.begin(0.0, t0, true);
        // Before bounds are measured, stays active one frame.
        assert!(f.step(0.0, 400.0, None, (100.0, 600.0), t0).is_none());
        assert!(f.active());
        // Once measured, jumps immediately and stops.
        let y = f.step(0.0, 400.0, Some((500.0, 660.0)), (100.0, 600.0), t0 + Duration::from_millis(16)).expect("jump");
        assert!((y - (60.0 + FOLLOW_MARGIN)).abs() < 1e-3, "got {y}");
        assert!(!f.active());

        // Normal mode: user scroll cancels immediately.
        f.begin(0.0, t0, false);
        let y1 = f.step(0.0, 400.0, Some((500.0, 620.0)), (100.0, 600.0), t0 + Duration::from_millis(50)).expect("scrolls");
        assert!(f.step(y1 + 40.0, 400.0, Some((500.0, 650.0)), (100.0, 600.0), t0 + Duration::from_millis(80)).is_none());
        assert!(!f.active());
    }
}
