//! The easing curves of spec 2.1, evaluated as real CSS timing functions: solve x(s) = t, return y(s).
//!
//! The output is never clamped. `ease-splat` has y2 = 1.12 (its curve peaks near 1.03) and must overshoot 1 before it settles. gpui-kit's own
//! `cubic_bezier` clamps its output to 0..1, which would flatten that.
use std::rc::Rc;

use gpui_kit::base::motion::Easing;

/// `cubic-bezier(x1, y1, x2, y2)` as a CSS timing function.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bezier {
    ax: f64,
    bx: f64,
    cx: f64,
    ay: f64,
    by: f64,
    cy: f64,
}

impl Bezier {
    pub const fn new(x1: f64, y1: f64, x2: f64, y2: f64) -> Self {
        let cx = 3.0 * x1;
        let bx = 3.0 * (x2 - x1) - cx;
        let cy = 3.0 * y1;
        let by = 3.0 * (y2 - y1) - cy;
        Self { ax: 1.0 - cx - bx, bx, cx, ay: 1.0 - cy - by, by, cy }
    }

    fn x(&self, s: f64) -> f64 {
        ((self.ax * s + self.bx) * s + self.cx) * s
    }

    fn y(&self, s: f64) -> f64 {
        ((self.ay * s + self.by) * s + self.cy) * s
    }

    fn dx(&self, s: f64) -> f64 {
        (3.0 * self.ax * s + 2.0 * self.bx) * s + self.cx
    }

    /// The curve's value at time `t` in 0..=1. Newton steps, with bisection when the slope is too flat to trust.
    pub fn at(&self, t: f64) -> f64 {
        if t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        let mut s = t;
        for _ in 0..8 {
            let err = self.x(s) - t;
            if err.abs() < 1e-9 {
                return self.y(s);
            }
            let d = self.dx(s);
            if d.abs() < 1e-6 {
                break;
            }
            s -= err / d;
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        s = t;
        for _ in 0..64 {
            let err = self.x(s) - t;
            if err.abs() < 1e-10 {
                break;
            }
            if err > 0.0 {
                hi = s;
            } else {
                lo = s;
            }
            s = (lo + hi) / 2.0;
        }
        self.y(s)
    }
}

/// The named curves. `QuintOut` is Svelte's `quintOut`, not a bezier.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ease {
    /// `ease-settle`, CSS `ease-out`.
    Settle,
    Tether,
    Reply,
    Ink,
    Splat,
    Step,
    Theme,
    Ui,
    Drawer,
    QuintOut,
    InOut,
    In,
    Linear,
    /// CSS `ease`, what `transition: x 180ms` means with no timing function.
    Css,
}

impl Ease {
    pub const ALL: [Ease; 14] = [
        Ease::Settle,
        Ease::Tether,
        Ease::Reply,
        Ease::Ink,
        Ease::Splat,
        Ease::Step,
        Ease::Theme,
        Ease::Ui,
        Ease::Drawer,
        Ease::QuintOut,
        Ease::InOut,
        Ease::In,
        Ease::Linear,
        Ease::Css,
    ];

    const fn bezier(self) -> Option<Bezier> {
        Some(match self {
            Ease::Settle => Bezier::new(0.0, 0.0, 0.58, 1.0),
            Ease::Tether => Bezier::new(0.3, 0.7, 0.3, 1.0),
            Ease::Reply => Bezier::new(0.2, 0.7, 0.2, 1.0),
            Ease::Ink => Bezier::new(0.25, 0.6, 0.3, 1.0),
            Ease::Splat => Bezier::new(0.2, 0.9, 0.25, 1.12),
            Ease::Step => Bezier::new(0.22, 1.0, 0.36, 1.0),
            Ease::Theme => Bezier::new(0.77, 0.0, 0.175, 1.0),
            Ease::Ui => Bezier::new(0.4, 0.0, 0.2, 1.0),
            Ease::Drawer => Bezier::new(0.16, 1.0, 0.3, 1.0),
            Ease::InOut => Bezier::new(0.42, 0.0, 0.58, 1.0),
            Ease::In => Bezier::new(0.42, 0.0, 1.0, 1.0),
            Ease::Css => Bezier::new(0.25, 0.1, 0.25, 1.0),
            Ease::QuintOut | Ease::Linear => return None,
        })
    }

    /// The control points, for the golden-vector test.
    pub fn control_points(self) -> Option<[f64; 4]> {
        self.bezier().map(|b| {
            // Recover them from the coefficients: cx = 3 x1, bx = 3 (x2 - x1) - cx.
            let (x1, y1) = (b.cx / 3.0, b.cy / 3.0);
            [x1, y1, (b.bx + b.cx) / 3.0 + x1, (b.by + b.cy) / 3.0 + y1]
        })
    }

    pub fn sample(self, t: f32) -> f32 {
        match self.bezier() {
            Some(b) => b.at(t as f64) as f32,
            None if self == Ease::Linear => t.clamp(0.0, 1.0),
            None => {
                let u = t.clamp(0.0, 1.0) - 1.0;
                u * u * u * u * u + 1.0
            }
        }
    }

    /// For gpui-base's `Transition`. Its `Easing::cubic_bezier` would work for the in-range curves, but one path
    /// for all thirteen keeps the overshoot in the same solver as the rest.
    pub fn easing(self) -> Easing {
        Easing::Custom(Rc::new(move |t| self.sample(t)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const GOLDEN: &str = include_str!("../../tests/golden/easing.json");

    fn ease_named(name: &str) -> Ease {
        match name {
            "settle" => Ease::Settle,
            "tether" => Ease::Tether,
            "reply" => Ease::Reply,
            "ink" => Ease::Ink,
            "splat" => Ease::Splat,
            "step" => Ease::Step,
            "theme" => Ease::Theme,
            "ui" => Ease::Ui,
            "drawer" => Ease::Drawer,
            "in_out" => Ease::InOut,
            "in" => Ease::In,
            "quint_out" => Ease::QuintOut,
            other => panic!("golden vector for an unknown curve {other}"),
        }
    }

    fn column(v: &Value) -> Vec<f64> {
        v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect()
    }

    /// Every curve of spec 2.1 against two references: the Svelte solver verbatim (transitions.ts) and a CSS
    /// bisection. The vectors come from `tests/golden/make_easing.mjs`.
    #[test]
    fn every_curve_matches_the_golden_vectors() {
        let golden: Value = serde_json::from_str(GOLDEN).unwrap();
        let ts = column(&golden["t"]);
        let curves = golden["curves"].as_object().unwrap();
        for (name, curve) in curves {
            let ease = ease_named(name);
            let (svelte, css) = (column(&curve["svelte"]), column(&curve["css"]));
            for (i, t) in ts.iter().enumerate() {
                let got = ease.sample(*t as f32) as f64;
                assert!((got - css[i]).abs() < 2e-5, "{name} at {t}: got {got}, CSS {}", css[i]);
                assert!((got - svelte[i]).abs() < 2e-3, "{name} at {t}: got {got}, Svelte {}", svelte[i]);
            }
        }
        for ease in Ease::ALL {
            let covered = curves.keys().any(|k| k != "quint_out" && ease_named(k) == ease) || matches!(ease, Ease::Linear | Ease::QuintOut | Ease::Css);
            assert!(covered, "{ease:?} has no golden vector");
        }
    }

    /// `ease-splat` has y2 = 1.12 and peaks near 1.03: it must rise past 1 and settle back. A clamped solver would hold at 1.
    #[test]
    fn splat_overshoots_to_its_golden_peak() {
        let golden: Value = serde_json::from_str(GOLDEN).unwrap();
        let (peak_t, peak) = (golden["splat_peak"]["t"].as_f64().unwrap(), golden["splat_peak"]["value"].as_f64().unwrap());
        assert!(peak > 1.02, "the golden peak is an overshoot, {peak}");
        let got = Ease::Splat.sample(peak_t as f32) as f64;
        assert!((got - peak).abs() < 1e-3, "splat at {peak_t}: got {got}, want {peak}");
        let max = (0..=1000).map(|i| Ease::Splat.sample(i as f32 / 1000.0)).fold(0.0f32, f32::max);
        assert!(max > 1.02, "max {max}");
        assert_eq!(Ease::Splat.sample(1.0), 1.0);
        assert_eq!(Ease::Splat.sample(0.0), 0.0);
    }

    #[test]
    fn css_ease_matches_the_browser_midpoint() {
        assert!((Ease::Css.sample(0.5) - 0.8024).abs() < 1e-3);
    }

    #[test]
    fn control_points_round_trip() {
        let golden: Value = serde_json::from_str(GOLDEN).unwrap();
        for (name, curve) in golden["curves"].as_object().unwrap() {
            if let Some(points) = ease_named(name).control_points() {
                for (got, want) in points.iter().zip(column(&curve["points"])) {
                    assert!((got - want).abs() < 1e-9, "{name}: {points:?}");
                }
            }
        }
    }
}
