//! The one symbol tip of the app (`symbolTip.ts`, `.symbol-tip`). A single element follows whichever symbol is pointed
//! at or focused: it fades in over 150ms `ease-ui`, moves between symbols without fading again, and fades out when none
//! is left.
use std::time::{Duration, Instant};

use gpui_kit::*;

use crate::motion::tokens;

/// The tip's opacity as a CSS transition: it runs toward its target over `--dur-ui`, scaled by the distance left when
/// it turns around.
#[derive(Clone, Copy, Debug)]
pub struct TipFade {
    from: f32,
    target: f32,
    since: Instant,
    duration: Duration,
}

impl TipFade {
    pub fn new(now: Instant) -> Self {
        Self { from: 0.0, target: 0.0, since: now, duration: Duration::ZERO }
    }

    fn progress(&self, now: Instant) -> f32 {
        if self.duration.is_zero() {
            return 1.0;
        }
        (now.saturating_duration_since(self.since).as_secs_f32() / self.duration.as_secs_f32()).clamp(0.0, 1.0)
    }

    pub fn opacity(&self, now: Instant) -> f32 {
        self.from + (self.target - self.from) * tokens::UI.ease.sample(self.progress(now))
    }

    pub fn settled(&self, now: Instant) -> bool {
        self.progress(now) >= 1.0
    }

    pub fn aim(&mut self, shown: bool, now: Instant) {
        let target = if shown { 1.0 } else { 0.0 };
        if target == self.target {
            return;
        }
        let from = self.opacity(now);
        let full = Duration::from_millis(u64::from(tokens::UI.ms));
        *self = Self { from, target, since: now, duration: full.mul_f32((target - from).abs().clamp(0.0, 1.0)) };
    }
}


/// Consecutive symbol visits within this window belong to the same render frame; real monotonic clocks advance a few
/// microseconds between symbols during one draw.
const SAME_FRAME_GAP: Duration = Duration::from_millis(2);

/// Who the tip belongs to, and how visible it is.
#[derive(Default)]
pub struct SymbolTip {
    owner: Option<ElementId>,
    fade: Option<TipFade>,
    last_visit: Option<Instant>,
    owner_seen_this_frame: bool,
}

impl Global for SymbolTip {}

impl SymbolTip {
    /// A symbol reports each frame whether it wants the tip. Returns the tip's opacity when this symbol is the one
    /// drawing it, and `None` when another symbol is or the tip is gone.
    pub fn visit(&mut self, id: &ElementId, shown: bool, now: Instant) -> Option<(f32, bool)> {
        let new_frame = self
            .last_visit
            .is_some_and(|prev| now.saturating_duration_since(prev) >= SAME_FRAME_GAP);
        if new_frame {
            if self.owner.is_some() && !self.owner_seen_this_frame {
                self.owner = None;
                self.fade = Some(TipFade::new(now));
            }
            self.owner_seen_this_frame = false;
        }
        self.last_visit = Some(now);
        let fade = self.fade.get_or_insert_with(|| TipFade::new(now));
        if shown {
            self.owner = Some(id.clone());
        }
        if self.owner.as_ref() != Some(id) {
            return None;
        }
        self.owner_seen_this_frame = true;
        fade.aim(shown, now);
        let opacity = fade.opacity(now);
        let running = !fade.settled(now);
        if shown || opacity > 0.0 || running {
            Some((opacity, running))
        } else {
            self.owner = None;
            None
        }
    }
}

/// The symbol's turn at the tip: the opacity to draw it at, or `None` when it is not drawing it.
pub fn tip_opacity(id: &ElementId, shown: bool, window: &mut Window, cx: &mut App) -> Option<f32> {
    let now = cx.background_executor().now();
    let (opacity, running) = cx.default_global::<SymbolTip>().visit(id, shown, now)?;
    if running {
        window.request_animation_frame();
    }
    Some(opacity)
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn id(s: &'static str) -> ElementId {
        s.into()
    }

    fn ms(base: Instant, n: u64) -> Instant {
        base + Duration::from_millis(n)
    }

    #[test]
    fn the_tip_fades_in_over_150ms_ease_ui_and_out_the_same_way() {
        let (mut tip, t0, a) = (SymbolTip::default(), Instant::now(), id("a"));
        assert_eq!(tip.visit(&a, true, t0).map(|v| v.0), Some(0.0));
        let half = tip.visit(&a, true, ms(t0, 75)).unwrap().0;
        assert!((half - tokens::UI.ease.sample(0.5)).abs() < 1e-4, "{half}");
        assert_eq!(tip.visit(&a, true, ms(t0, 150)).unwrap().0, 1.0);
        tip.visit(&a, false, ms(t0, 400));
        let out = tip.visit(&a, false, ms(t0, 475)).unwrap().0;
        assert!((out - (1.0 - tokens::UI.ease.sample(0.5))).abs() < 1e-4, "{out}");
        assert!(tip.visit(&a, false, ms(t0, 560)).is_none(), "gone once faded out");
    }

    #[test]
    fn moving_to_the_next_symbol_does_not_fade_again() {
        for a_first in [true, false] {
            let (mut tip, t0, a, b) = (SymbolTip::default(), Instant::now(), id("a"), id("b"));
            tip.visit(&a, true, t0);
            tip.visit(&a, true, ms(t0, 150));
            let t = ms(t0, 300);
            let mut b_opacity = None;
            if a_first {
                tip.visit(&a, false, t);
                b_opacity = tip.visit(&b, true, t);
            } else {
                b_opacity = tip.visit(&b, true, t).or(b_opacity);
                assert!(tip.visit(&a, false, t).is_none(), "a no longer draws the tip");
            }
            assert_eq!(b_opacity.map(|v| v.0), Some(1.0), "b takes it at full opacity, a_first={a_first}");
            assert_eq!(tip.visit(&b, true, ms(t0, 310)).unwrap().0, 1.0);
        }
    }

    #[test]
    fn unmounting_a_hovered_symbol_resets_fade_so_the_next_symbol_fades_in_from_zero() {
        let (mut tip, t0, a, b) = (SymbolTip::default(), Instant::now(), id("a"), id("b"));
        tip.visit(&a, true, t0);
        assert_eq!(tip.visit(&a, true, ms(t0, 150)).unwrap().0, 1.0);

        // `a` unmounts without ever reporting `shown = false`; another formula renders unhovered.
        assert!(tip.visit(&b, false, ms(t0, 200)).is_none());

        // Hovering `b` later must fade in from 0.0 instead of snapping to 1.0.
        assert_eq!(tip.visit(&b, true, ms(t0, 300)), Some((0.0, true)));
        let half = tip.visit(&b, true, ms(t0, 375)).unwrap().0;
        assert!((half - tokens::UI.ease.sample(0.5)).abs() < 1e-4, "{half}");
        assert_eq!(tip.visit(&b, true, ms(t0, 450)), Some((1.0, false)));
    }

    #[test]
    fn visiting_multiple_symbols_with_monotonic_timestamps_in_one_frame_does_not_reset_fade() {
        let (mut tip, t0, a, b, c) = (SymbolTip::default(), Instant::now(), id("a"), id("b"), id("c"));
        let us = |base: Instant, n: u64| base + Duration::from_micros(n);

        // Frame 0: `c` is hovered as the 3rd symbol visited with strictly increasing timestamps.
        assert!(tip.visit(&a, false, t0).is_none());
        assert!(tip.visit(&b, false, us(t0, 5)).is_none());
        assert_eq!(tip.visit(&c, true, us(t0, 10)), Some((0.0, true)));

        // Frame 1 (75ms later): visiting `a` and `b` at distinct microsecond offsets must not reset `c`'s fade.
        let t1 = ms(t0, 75);
        assert!(tip.visit(&a, false, t1).is_none());
        assert!(tip.visit(&b, false, us(t1, 5)).is_none());
        let half = tip.visit(&c, true, us(t1, 10)).unwrap().0;
        assert!((half - tokens::UI.ease.sample(0.5)).abs() < 1e-3, "expected ~halfway fade, got {half}");

        // Frame 2 (150ms later): reaches full opacity and stays settled across subsequent frames.
        let t2 = ms(t0, 150);
        assert!(tip.visit(&a, false, t2).is_none());
        assert!(tip.visit(&b, false, us(t2, 5)).is_none());
        assert_eq!(tip.visit(&c, true, us(t2, 10)), Some((1.0, false)));

        let t3 = ms(t0, 166);
        assert!(tip.visit(&a, false, t3).is_none());
        assert!(tip.visit(&b, false, us(t3, 5)).is_none());
        assert_eq!(tip.visit(&c, true, us(t3, 10)), Some((1.0, false)));
    }
}
