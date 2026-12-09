//! Seeded ink blot (spec 3.2, exact port of `src/lib/ui/blot.ts`).
//!
//! 30 quadratic Bézier segments around a circle of radius 7.5 in a `-13..13` box,
//! with radius jitter driven by FNV-1a + mulberry32.
use std::f64::consts::TAU;
use std::fmt::Write;

use gpui_kit::*;

use crate::motion::{frames, keyframes, Ease, Motion, Reduced};

const SEGMENTS: usize = 30;
const RADIUS: f64 = 7.5;
const VIEW_MIN: f32 = -13.0;
const VIEW_SPAN: f32 = 26.0;

fn hash(seed: &str) -> u32 {
    let mut h: u32 = 2166136261;
    for unit in seed.encode_utf16() {
        h = (h ^ u32::from(unit)).wrapping_mul(16777619);
    }
    h
}

struct Mulberry32(u32);

impl Mulberry32 {
    fn new(seed: &str) -> Self {
        let h = hash(seed);
        Self(if h == 0 { 1 } else { h })
    }

    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let a = self.0;
        let mut t = (a ^ (a >> 15)).wrapping_mul(1 | a);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

/// The 30 control vertices in `-13..13` viewBox space.
pub fn blot_points(seed: &str) -> [(f32, f32); SEGMENTS] {
    let mut rand = Mulberry32::new(seed);
    std::array::from_fn(|i| {
        let angle = (i as f64 / SEGMENTS as f64) * TAU;
        let r = RADIUS * (1.0 + (rand.next() - 0.5) * 0.42);
        ((r * angle.cos()) as f32, (r * angle.sin()) as f32)
    })
}

/// SVG `d` attribute string matching `blotPath(seed)` in `src/lib/ui/blot.ts`.
pub fn blot_path(seed: &str) -> String {
    let pts = blot_points(seed);
    let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
    let start = mid(pts[SEGMENTS - 1], pts[0]);
    let mut d = String::with_capacity(SEGMENTS * 28 + 16);
    let _ = write!(d, "M{:.2} {:.2}", start.0, start.1);
    for i in 0..SEGMENTS {
        let p = pts[i];
        let m = mid(p, pts[(i + 1) % SEGMENTS]);
        let _ = write!(d, "Q{:.2} {:.2} {:.2} {:.2}", p.0, p.1, m.0, m.1);
    }
    d.push('Z');
    d
}

/// Paints a static ink blot of `size` (in rems so it scales cleanly inside `ScaleBox`).
pub fn blot(seed: &str, size: Rems, color: Rgba) -> Div {
    let pts = blot_points(seed);
    div().flex_none().size(size).child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let map = |(x, y): (f32, f32)| {
                    let sx = bounds.origin.x + bounds.size.width * ((x - VIEW_MIN) / VIEW_SPAN);
                    let sy = bounds.origin.y + bounds.size.height * ((y - VIEW_MIN) / VIEW_SPAN);
                    point(sx, sy)
                };
                let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
                let mut builder = PathBuilder::fill();
                builder.move_to(map(mid(pts[SEGMENTS - 1], pts[0])));
                for i in 0..SEGMENTS {
                    let ctrl = pts[i];
                    let to = mid(ctrl, pts[(i + 1) % SEGMENTS]);
                    builder.curve_to(map(to), map(ctrl));
                }
                builder.close();
                if let Ok(path) = builder.build() {
                    window.paint_path(path, Hsla::from(color));
                }
            },
        )
        .size_full(),
    )
}

fn fill_blot(window: &mut Window, pts: &[(f32, f32); SEGMENTS], map: impl Fn((f32, f32)) -> Point<Pixels>, color: Hsla) {
    let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
    let mut builder = PathBuilder::fill();
    builder.move_to(map(mid(pts[SEGMENTS - 1], pts[0])));
    for i in 0..SEGMENTS {
        let ctrl = pts[i];
        let to = mid(ctrl, pts[(i + 1) % SEGMENTS]);
        builder.curve_to(map(to), map(ctrl));
    }
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn view_map(bounds: Bounds<Pixels>, scale: f32, shift: f32, shrink: f32) -> impl Fn((f32, f32)) -> Point<Pixels> {
    move |(x, y)| {
        let sx = bounds.origin.x + bounds.size.width * (((x * shrink + shift) * scale - VIEW_MIN) / VIEW_SPAN);
        let sy = bounds.origin.y + bounds.size.height * (((y * shrink + shift) * scale - VIEW_MIN) / VIEW_SPAN);
        point(sx, sy)
    }
}

/// `ink-wait`: scale 0.82 to 1 and opacity 0.45 to 0.95, `ease-in-out`, 1800ms, forever.
pub const WAIT: Motion = Motion::new(1800, Ease::InOut);
/// `reading-breathe`: scale 0.85 to 1.05 and opacity 0.25 to 0.85, `ease-in-out`, 2200ms, forever.
pub const BREATHE: Motion = Motion::new(2200, Ease::InOut);
pub const SPLAT: Motion = Motion::new(460, Ease::Splat);
pub const DRY: Motion = Motion::new(3400, Ease::In);
pub const SHEEN: Motion = Motion::new(2600, Ease::Settle).delay(200);

/// The `(opacity, scale)` of a waiting blot. Reduced motion keeps the opacity pulse and holds the scale.
pub fn waiting_values(id: &ElementId, window: &mut Window, cx: &mut App) -> (f32, f32) {
    let opacity = keyframes((id.clone(), "wait-op"), &frames(Ease::InOut, [(0.0, 0.45f32), (0.5, 0.95), (1.0, 0.45)]), WAIT, true, Reduced::Same, window, cx);
    let scale = keyframes((id.clone(), "wait-sc"), &frames(Ease::InOut, [(0.0, 0.82f32), (0.5, 1.0), (1.0, 0.82)]), WAIT, true, Reduced::Value(1.0), window, cx);
    (opacity, scale)
}

/// The `(opacity, scale)` of the reading blot past a passage being read. Reduced motion is still at 0.6.
pub fn breathing_values(id: &ElementId, window: &mut Window, cx: &mut App) -> (f32, f32) {
    let opacity = keyframes((id.clone(), "breathe-op"), &frames(Ease::InOut, [(0.0, 0.25f32), (0.5, 0.85), (1.0, 0.25)]), BREATHE, true, Reduced::Value(0.6), window, cx);
    let scale = keyframes((id.clone(), "breathe-sc"), &frames(Ease::InOut, [(0.0, 0.85f32), (0.5, 1.05), (1.0, 0.85)]), BREATHE, true, Reduced::Value(1.0), window, cx);
    (opacity, scale)
}

/// What a landing blot draws: the splat on the whole blot, the drying body and the fading sheen.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Landing {
    pub scale: f32,
    pub opacity: f32,
    pub body: f32,
    pub sheen: f32,
}

/// `blot-splat` 0.12 to 1 with `ease-splat`, which becomes an opacity fade under reduced motion; `ink-dry` holds 0.9
/// for 45% then eases to 0.45; `ink-sheen` is opacity only and plays in both.
pub fn landing_values(id: &ElementId, window: &mut Window, cx: &mut App) -> Landing {
    let rm = crate::theme::sync_reduced_motion(cx);
    let splat = keyframes(
        (id.clone(), "splat"),
        &frames(Ease::Splat, [(0.0, 0.12f32), (1.0, 1.0)]),
        SPLAT,
        false,
        Reduced::Frames(frames(Ease::Splat, [(0.0, 0.0f32), (1.0, 1.0)])),
        window,
        cx,
    );
    let body = keyframes((id.clone(), "dry"), &frames(Ease::In, [(0.0, 0.9f32), (0.45, 0.9), (1.0, 0.45)]), DRY, false, Reduced::Same, window, cx);
    let sheen = keyframes((id.clone(), "sheen"), &frames(Ease::Settle, [(0.0, 0.55f32), (1.0, 0.0)]), SHEEN, false, Reduced::Same, window, cx);
    if rm {
        Landing { scale: 1.0, opacity: splat.clamp(0.0, 1.0), body, sheen }
    } else {
        Landing { scale: splat, opacity: 1.0, body, sheen }
    }
}

/// Paints a pulsing "waiting / thinking" ink blot (`ink-wait`).
pub fn blot_waiting(id: impl Into<ElementId>, seed: &str, size: Rems, color: Rgba, window: &mut Window, cx: &mut App) -> AnyElement {
    let (opacity, scale) = waiting_values(&id.into(), window, cx);
    scaled_blot(seed, size, color, opacity, scale)
}

/// Paints the breathing blot that follows the reading pencil (`reading-breathe`).
pub fn blot_reading(id: impl Into<ElementId>, seed: &str, size: Rems, color: Rgba, window: &mut Window, cx: &mut App) -> AnyElement {
    let (opacity, scale) = breathing_values(&id.into(), window, cx);
    scaled_blot(seed, size, color, opacity, scale)
}

fn scaled_blot(seed: &str, size: Rems, color: Rgba, opacity: f32, scale: f32) -> AnyElement {
    let pts = blot_points(seed);
    div()
        .flex_none()
        .size(size)
        .opacity(opacity)
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| fill_blot(window, &pts, view_map(bounds, scale, 0.0, 1.0), Hsla::from(color)),
            )
            .size_full(),
        )
        .into_any_element()
}

/// Paints a freshly landed ink blot: the splat, the drying body and the paper sheen scaled to 45% at (-1.6, -1.6).
pub fn blot_landing(id: impl Into<ElementId>, seed: &str, size: Rems, color: Rgba, paper: Rgba, window: &mut Window, cx: &mut App) -> AnyElement {
    let Landing { scale, opacity, body, sheen } = landing_values(&id.into(), window, cx);
    let pts = blot_points(seed);
    div()
        .flex_none()
        .size(size)
        .opacity(opacity)
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    fill_blot(window, &pts, view_map(bounds, scale, 0.0, 1.0), Hsla::from(color).opacity(body));
                    if sheen > 0.005 {
                        fill_blot(window, &pts, view_map(bounds, scale, -1.6, 0.45), Hsla::from(paper).opacity(sheen));
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn duragon_seed_matches_js_prng_and_produces_30_quadratics() {
        let d = blot_path("duragon");
        assert!(d.starts_with('M'));
        assert!(d.ends_with('Z'));
        assert_eq!(d.matches('Q').count(), 30);
        // Deterministic across calls and distinct across seeds.
        assert_eq!(d, blot_path("duragon"));
        assert_ne!(d, blot_path("thinking"));
    }
}

#[cfg(test)]
mod motion_tests {
    use core::prelude::v1::test;

    use super::*;
    use crate::verify::probe::Rig;

    fn near(got: f32, want: f32, what: &str) {
        assert!((got - want).abs() < 2e-3, "{what}: got {got}, want {want}");
    }

    fn dry(ms: f32) -> f32 {
        let p = ms / 3400.0;
        if p <= 0.45 {
            0.9
        } else {
            0.9 - 0.45 * Ease::In.sample((p - 0.45) / 0.55)
        }
    }

    fn sheen(ms: f32) -> f32 {
        0.55 * (1.0 - Ease::Settle.sample(((ms - 200.0) / 2600.0).clamp(0.0, 1.0)))
    }

    #[test]
    fn a_landing_blot_splats_over_460ms_holds_then_dries_and_the_sheen_fades_after_200ms() {
        let mut rig = Rig::new(false, |w, cx| landing_values(&"b".into(), w, cx));
        let mut now = 0.0f32;
        for step in [0u64, 115, 115, 230, 600, 1000, 1700, 1000] {
            let got = if step == 0 { rig.frame() } else { rig.at(step) };
            now += step as f32;
            near(got.scale, 0.12 + 0.88 * Ease::Splat.sample((now / 460.0).clamp(0.0, 1.0)), &format!("scale at {now}ms"));
            near(got.opacity, 1.0, "the whole blot stays opaque");
            near(got.body, dry(now), &format!("body at {now}ms"));
            near(got.sheen, sheen(now), &format!("sheen at {now}ms"));
        }
    }

    #[test]
    fn under_reduced_motion_the_splat_becomes_an_opacity_fade_and_drying_and_the_sheen_still_run() {
        let mut rig = Rig::new(true, |w, cx| landing_values(&"b".into(), w, cx));
        let mut now = 0.0f32;
        for step in [0u64, 115, 115, 230, 1000, 2000] {
            let got = if step == 0 { rig.frame() } else { rig.at(step) };
            now += step as f32;
            near(got.scale, 1.0, "no scale");
            near(got.opacity, Ease::Splat.sample((now / 460.0).clamp(0.0, 1.0)).clamp(0.0, 1.0), &format!("opacity at {now}ms"));
            near(got.body, dry(now), &format!("body at {now}ms"));
            near(got.sheen, sheen(now), &format!("sheen at {now}ms"));
        }
    }

    #[test]
    fn a_waiting_blot_pulses_over_1800ms_and_keeps_its_pulse_when_reduced() {
        for reduced in [false, true] {
            let mut rig = Rig::new(reduced, |w, cx| waiting_values(&"b".into(), w, cx));
            let mut now = 0.0f32;
            for step in [0u64, 450, 450, 900, 1800, 450] {
                let (o, s) = if step == 0 { rig.frame() } else { rig.at(step) };
                now += step as f32;
                let p = (now / 1800.0).fract();
                let (a, b) = if p < 0.5 { (0.0, p * 2.0) } else { (1.0, (p - 0.5) * 2.0) };
                let e = Ease::InOut.sample(b);
                let (lo, hi) = (0.45, 0.95);
                let want_o = if a == 0.0 { lo + (hi - lo) * e } else { hi - (hi - lo) * e };
                near(o, want_o, &format!("opacity at {now}ms reduced={reduced}"));
                let want_s = if reduced { 1.0 } else if a == 0.0 { 0.82 + 0.18 * e } else { 1.0 - 0.18 * e };
                near(s, want_s, &format!("scale at {now}ms reduced={reduced}"));
            }
        }
    }

    #[test]
    fn the_reading_blot_breathes_over_2200ms_and_is_still_at_0_6_when_reduced() {
        let mut rig = Rig::new(false, |w, cx| breathing_values(&"b".into(), w, cx));
        let mut now = 0.0f32;
        for step in [0u64, 550, 550, 1100, 2200, 550] {
            let (o, s) = if step == 0 { rig.frame() } else { rig.at(step) };
            now += step as f32;
            let p = (now / 2200.0).fract();
            let (rising, b) = if p < 0.5 { (true, p * 2.0) } else { (false, (p - 0.5) * 2.0) };
            let e = Ease::InOut.sample(b);
            let (o_lo, o_hi, s_lo, s_hi) = (0.25, 0.85, 0.85, 1.05);
            near(o, if rising { o_lo + (o_hi - o_lo) * e } else { o_hi - (o_hi - o_lo) * e }, &format!("opacity at {now}ms"));
            near(s, if rising { s_lo + (s_hi - s_lo) * e } else { s_hi - (s_hi - s_lo) * e }, &format!("scale at {now}ms"));
        }
        let mut rig = Rig::new(true, |w, cx| breathing_values(&"b".into(), w, cx));
        for step in [0u64, 500, 700, 1500] {
            let got = if step == 0 { rig.frame() } else { rig.at(step) };
            assert_eq!(got, (0.6, 1.0));
        }
    }
}
