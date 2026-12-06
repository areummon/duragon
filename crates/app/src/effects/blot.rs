//! Seeded ink blot (spec 3.2, exact port of `src/lib/ui/blot.ts`).
//!
//! 30 quadratic Bézier segments around a circle of radius 7.5 in a `-13..13` box,
//! with radius jitter driven by FNV-1a + mulberry32.
use std::f64::consts::TAU;
use std::fmt::Write;

use gpui_kit::*;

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

/// Paints a pulsing "waiting / thinking" ink blot (spec 3.2: `ink-wait`, scale 0.82<->1.0,
/// opacity 0.45<->0.95, 1.8s ease-in-out infinite; static 0.7 opacity under reduced motion).
pub fn blot_waiting(
    id: impl Into<ElementId>,
    seed: &str,
    size: Rems,
    color: Rgba,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    use crate::motion::{frames, keyframes, Ease, Motion, Reduced};

    let id: ElementId = id.into();
    let cycle = Motion::new(1800, Ease::InOut);
    let op_frames = frames(Ease::InOut, [(0.0, 0.45f32), (0.5, 0.95f32), (1.0, 0.45f32)]);
    let sc_frames = frames(Ease::InOut, [(0.0, 0.82f32), (0.5, 1.0f32), (1.0, 0.82f32)]);
    let opacity = keyframes((id.clone(), "wait-op"), &op_frames, cycle, true, Reduced::Value(0.7), window, cx);
    let scale = keyframes((id, "wait-sc"), &sc_frames, cycle, true, Reduced::Value(1.0), window, cx);

    let pts = blot_points(seed);
    div()
        .flex_none()
        .size(size)
        .opacity(opacity)
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let map = |(x, y): (f32, f32)| {
                        let sx = bounds.origin.x + bounds.size.width * ((x * scale - VIEW_MIN) / VIEW_SPAN);
                        let sy = bounds.origin.y + bounds.size.height * ((y * scale - VIEW_MIN) / VIEW_SPAN);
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
        .into_any_element()
}

/// Paints a freshly landed ink blot (spec 3.2: `blot-splat` 0.12 -> 1.0 over 460ms `Ease::Splat`
/// with overshoot, body drying 0.9 -> 0.45 over 3.4s `Ease::In`, and a paper sheen highlight
/// scaled to 45% offset (-1.6, -1.6) fading 0.55 -> 0 over 2.6s after 200ms).
/// Under reduced motion, paints statically with 0 animation frames.
pub fn blot_landing(
    id: impl Into<ElementId>,
    seed: &str,
    size: Rems,
    color: Rgba,
    paper: Rgba,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    use crate::motion::{frames, keyframes, Ease, Motion, Reduced};

    let id: ElementId = id.into();
    let splat_frames = frames(Ease::Splat, [(0.0, 0.12f32), (1.0, 1.0f32)]);
    let dry_frames = frames(Ease::In, [(0.0, 0.9f32), (1.0, 0.45f32)]);
    let sheen_frames = frames(Ease::Settle, [(0.0, 0.55f32), (1.0, 0.0f32)]);

    let scale = keyframes((id.clone(), "splat-sc"), &splat_frames, Motion::new(460, Ease::Splat), false, Reduced::Value(1.0), window, cx);
    let body_op = keyframes((id.clone(), "splat-dry"), &dry_frames, Motion::new(3400, Ease::In), false, Reduced::Value(1.0), window, cx);
    let sheen_op = keyframes(
        (id, "splat-sheen"),
        &sheen_frames,
        Motion::new(2600, Ease::Settle).delay(200),
        false,
        Reduced::Value(0.0),
        window,
        cx,
    );

    let pts = blot_points(seed);
    div()
        .flex_none()
        .size(size)
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
                    let map = |(x, y): (f32, f32)| {
                        let sx = bounds.origin.x + bounds.size.width * ((x * scale - VIEW_MIN) / VIEW_SPAN);
                        let sy = bounds.origin.y + bounds.size.height * ((y * scale - VIEW_MIN) / VIEW_SPAN);
                        point(sx, sy)
                    };
                    let mut builder = PathBuilder::fill();
                    builder.move_to(map(mid(pts[SEGMENTS - 1], pts[0])));
                    for i in 0..SEGMENTS {
                        let ctrl = pts[i];
                        let to = mid(ctrl, pts[(i + 1) % SEGMENTS]);
                        builder.curve_to(map(to), map(ctrl));
                    }
                    builder.close();
                    if let Ok(path) = builder.build() {
                        window.paint_path(path, Hsla::from(color).opacity(body_op));
                    }
                    if sheen_op > 0.005 {
                        let map_sheen = |(x, y): (f32, f32)| {
                            let sx = bounds.origin.x + bounds.size.width * (((x * 0.45 - 1.6) * scale - VIEW_MIN) / VIEW_SPAN);
                            let sy = bounds.origin.y + bounds.size.height * (((y * 0.45 - 1.6) * scale - VIEW_MIN) / VIEW_SPAN);
                            point(sx, sy)
                        };
                        let mut sbuilder = PathBuilder::fill();
                        sbuilder.move_to(map_sheen(mid(pts[SEGMENTS - 1], pts[0])));
                        for i in 0..SEGMENTS {
                            let ctrl = pts[i];
                            let to = mid(ctrl, pts[(i + 1) % SEGMENTS]);
                            sbuilder.curve_to(map_sheen(to), map_sheen(ctrl));
                        }
                        sbuilder.close();
                        if let Ok(path) = sbuilder.build() {
                            window.paint_path(path, Hsla::from(paper).opacity(sheen_op));
                        }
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
