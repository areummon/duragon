//! The ink mark: one smooth drop, seeded per thread (spec 3.2).
//!
//! The body is a circle of radius 7.6 in a `-13..13` box, bent by three low harmonics. FNV-1a + mulberry32 give each
//! seed its own phases and amplitudes. Geometry (`Mark::shape`) is pure; painting is below it. While the model works
//! the mark is live: one seamless 7200ms loop in which the edge flows and the body swells.
//! The reading mark past a passage uses the same live loop as the waiting mark.
//! The reading mark past a passage uses the same live loop as the waiting mark.
use std::cell::RefCell;
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::fmt::Write;
use std::sync::LazyLock;

use gpui_kit::*;

use crate::motion::{frames, keyframes, Ease, Motion, Reduced};

const POINTS: usize = 96;
const BODY_RADIUS: f64 = 7.6;
const VIEW_MIN: f32 = -13.0;
const VIEW_SPAN: f32 = 26.0;
/// One live loop. Every drift below is a whole number of cycles per loop, so phase 0 and 1 are one shape.
pub const LIVE_MS: u32 = 7200;
const LIVE_AMPLITUDE: f64 = 1.2;
const SWELL: f64 = 0.04;
const SWELL_CYCLES: f64 = 4.0;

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

#[derive(Clone, Copy, Debug, PartialEq)]
struct Harmonic {
    k: f64,
    amp: f64,
    phase: f64,
    /// Whole cycles the phase drifts over one live loop.
    drift: f64,
}

type Pt = (f32, f32);

/// The outline points of a mark at one instant, in `-13..13` space.
pub type Outline = [Pt; POINTS];

/// What a seed fixes about its mark.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    harmonics: [Harmonic; 3],
}

impl Mark {
    pub fn new(seed: &str) -> Self {
        let mut rand = Mulberry32::new(seed);
        let harmonics = [(2.0, 3.0), (3.0, -2.0), (5.0, 4.0)].map(|(k, drift)| {
            let amp = 0.05 + rand.next() * 0.05;
            Harmonic { k, amp, phase: rand.next() * TAU, drift }
        });
        Self { harmonics }
    }

    /// The mark at rest (`None`) or at loop phase `p` in `[0, 1)` while live.
    pub fn shape(&self, live: Option<f32>) -> Outline {
        let p = live.map(f64::from);
        let turn = p.map_or(0.0, |p| TAU * p);
        let swell = p.map_or(1.0, |p| 1.0 + SWELL * (TAU * SWELL_CYCLES * p).sin());
        let boost = if p.is_some() { LIVE_AMPLITUDE } else { 1.0 };
        std::array::from_fn(|i| {
            let th = i as f64 / POINTS as f64 * TAU;
            let m = 1.0 + self.harmonics.iter().map(|h| h.amp * boost * (h.k * th + h.phase + h.drift * turn).cos()).sum::<f64>();
            let r = BODY_RADIUS * swell * m;
            ((r * th.cos()) as f32, (r * th.sin()) as f32)
        })
    }
}

fn mid(a: Pt, b: Pt) -> Pt {
    ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5)
}

/// The closed quadratic path through the midpoints of `pts`, each point a control: `(start, [(control, to)])`.
fn smooth(pts: &Outline) -> (Pt, [(Pt, Pt); POINTS]) {
    (mid(pts[POINTS - 1], pts[0]), std::array::from_fn(|i| (pts[i], mid(pts[i], pts[(i + 1) % POINTS]))))
}

const IDLE_CACHE_CAP: usize = 64;

static DURAGON_IDLE: LazyLock<Outline> = LazyLock::new(|| Mark::new("duragon").shape(None));

thread_local! {
    static IDLE_CACHE: RefCell<HashMap<Box<str>, Outline>> = RefCell::new(HashMap::new());
}

fn idle_outline(seed: &str) -> Outline {
    if seed == "duragon" {
        return *DURAGON_IDLE;
    }
    IDLE_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(&outline) = cache.get(seed) {
            return outline;
        }
        let outline = Mark::new(seed).shape(None);
        if cache.len() >= IDLE_CACHE_CAP {
            cache.clear();
        }
        cache.insert(seed.into(), outline);
        outline
    })
}

/// The idle outline of the mark for `seed`, in `-13..13` viewBox space.
pub fn blot_points(seed: &str) -> Outline {
    idle_outline(seed)
}

/// SVG `d` attribute string of the idle mark for `seed`: the closed body.
pub fn blot_path(seed: &str) -> String {
    let (start, segments) = smooth(&idle_outline(seed));
    let mut d = String::with_capacity(POINTS * 28 + 32);
    let _ = write!(d, "M{:.2} {:.2}", start.0, start.1);
    for (c, to) in segments {
        let _ = write!(d, "Q{:.2} {:.2} {:.2} {:.2}", c.0, c.1, to.0, to.1);
    }
    d.push('Z');
    d
}

/// Where the mark sits in its box: a scale about the centre, then a shift and shrink of the points (the sheen).
#[derive(Clone, Copy)]
struct View {
    scale: f32,
    shift: f32,
    shrink: f32,
}

impl View {
    const FULL: View = View { scale: 1.0, shift: 0.0, shrink: 1.0 };

    fn map(self, bounds: Bounds<Pixels>, (x, y): Pt) -> Point<Pixels> {
        let to = |v: f32, origin: Pixels, extent: Pixels| origin + extent * (((v * self.shrink + self.shift) * self.scale - VIEW_MIN) / VIEW_SPAN);
        point(to(x, bounds.origin.x, bounds.size.width), to(y, bounds.origin.y, bounds.size.height))
    }
}

fn paint_mark(window: &mut Window, bounds: Bounds<Pixels>, shape: &Outline, view: View, color: Hsla) {
    let (start, segments) = smooth(shape);
    let mut builder = PathBuilder::fill();
    builder.move_to(view.map(bounds, start));
    for (ctrl, to) in segments {
        builder.curve_to(view.map(bounds, to), view.map(bounds, ctrl));
    }
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn mark_box(shape: Outline, size: Rems, view: View, color: Rgba) -> Div {
    div().flex_none().size(size).child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| paint_mark(window, bounds, &shape, view, Hsla::from(color)),
        )
        .size_full(),
    )
}

/// Paints the idle ink mark of `size` (in rems so it scales cleanly inside `ScaleBox`).
pub fn blot(seed: &str, size: Rems, color: Rgba) -> Div {
    mark_box(idle_outline(seed), size, View::FULL, color)
}

/// `ink-wait` under reduced motion: opacity 0.45 to 0.95, `ease-in-out`, 1800ms, forever.
pub const WAIT: Motion = Motion::new(1800, Ease::InOut);
pub const SPLAT: Motion = Motion::new(460, Ease::Splat);
pub const DRY: Motion = Motion::new(3400, Ease::In);
pub const SHEEN: Motion = Motion::new(2600, Ease::Settle).delay(200);
/// The live loop clock: linear 0 to 1 over [`LIVE_MS`], forever.
pub const LIVE: Motion = Motion::new(LIVE_MS, Ease::Linear);

/// The `(opacity, phase)` of a waiting blot. Live, the shape flows at full opacity and `phase` is the loop position.
/// Reduced motion holds the shape still (`None`) and keeps only the opacity pulse.
pub fn waiting_values(id: &ElementId, window: &mut Window, cx: &mut App) -> (f32, Option<f32>) {
    if crate::theme::sync_reduced_motion(cx) {
        let opacity = keyframes((id.clone(), "wait-op"), &frames(Ease::InOut, [(0.0, 0.45f32), (0.5, 0.95), (1.0, 0.45)]), WAIT, true, Reduced::Same, window, cx);
        (opacity, None)
    } else {
        let phase = keyframes((id.clone(), "wait-live"), &frames(Ease::Linear, [(0.0, 0.0f32), (1.0, 1.0)]), LIVE, true, Reduced::Same, window, cx);
        (1.0, Some(phase))
    }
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

/// Paints the live "waiting / thinking" mark: the drop flows while the model works.
pub fn blot_waiting(id: impl Into<ElementId>, seed: &str, size: Rems, color: Rgba, window: &mut Window, cx: &mut App) -> AnyElement {
    let (opacity, phase) = waiting_values(&id.into(), window, cx);
    let shape = match phase {
        None => idle_outline(seed),
        Some(p) => Mark::new(seed).shape(Some(p)),
    };
    mark_box(shape, size, View::FULL, color).opacity(opacity).into_any_element()
}

/// Paints a freshly landed ink mark: the splat and the drying on the body, and the paper sheen on the body only,
/// scaled to 45% at (-1.6, -1.6).
pub fn blot_landing(id: impl Into<ElementId>, seed: &str, size: Rems, color: Rgba, paper: Rgba, window: &mut Window, cx: &mut App) -> AnyElement {
    let Landing { scale, opacity, body, sheen } = landing_values(&id.into(), window, cx);
    let shape = idle_outline(seed);
    div()
        .flex_none()
        .size(size)
        .opacity(opacity)
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    paint_mark(window, bounds, &shape, View { scale, ..View::FULL }, Hsla::from(color).opacity(body));
                    if sheen > 0.005 {
                        paint_mark(window, bounds, &shape, View { scale, shift: -1.6, shrink: 0.45 }, Hsla::from(paper).opacity(sheen));
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn same(a: &Outline, b: &Outline) -> bool {
        a.iter().zip(b).all(|(p, q)| (p.0 - q.0).abs() < 1e-3 && (p.1 - q.1).abs() < 1e-3)
    }

    fn phases() -> impl Iterator<Item = Option<f32>> {
        std::iter::once(None).chain((0..360).map(|i| Some(i as f32 / 360.0)))
    }

    #[test]
    fn a_mark_is_deterministic_per_seed_and_differs_across_seeds() {
        assert_eq!(Mark::new("duragon"), Mark::new("duragon"));
        assert_eq!(blot_path("duragon"), blot_path("duragon"));
        for other in ["thinking", "t-91a", "t-3c", "reading"] {
            assert_ne!(Mark::new("duragon"), Mark::new(other), "{other}");
            assert_ne!(blot_path("duragon"), blot_path(other), "{other}");
        }
    }

    #[test]
    fn the_live_loop_is_seamless() {
        for seed in ["duragon", "thinking", "t-91a"] {
            let mark = Mark::new(seed);
            let (start, end) = (mark.shape(Some(0.0)), mark.shape(Some(1.0)));
            assert!(same(&start, &end), "{seed}: shape at phase 0 differs from phase 1");
            assert!(!same(&start, &mark.shape(Some(0.3))), "{seed}: the loop does not move");
        }
    }

    #[test]
    fn the_mark_stays_inside_the_box_at_every_phase() {
        for seed in ["duragon", "thinking", "t-91a", "t-3c", "sketch", "reading"] {
            let mark = Mark::new(seed);
            for phase in phases() {
                for (x, y) in mark.shape(phase) {
                    assert!(x.abs() <= 13.0 && y.abs() <= 13.0, "{seed} {phase:?}: outline point ({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn the_idle_mark_is_one_still_shape() {
        let mark = Mark::new("duragon");
        assert!(same(&mark.shape(None), &mark.shape(None)));
        assert_eq!(blot_points("duragon"), mark.shape(None));
    }

    #[test]
    fn the_svg_path_is_one_closed_body() {
        let d = blot_path("duragon");
        assert!(d.starts_with('M') && d.ends_with('Z'));
        assert_eq!(d.matches('Q').count(), POINTS);
        assert_eq!(d.matches('M').count(), 1);
        assert_eq!(d.matches('A').count(), 0);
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


    fn circular_gap(a: f32, b: f32) -> f32 {
        let d = (a - b).abs() % 1.0;
        d.min(1.0 - d)
    }

    #[test]
    fn a_waiting_blot_flows_over_7200ms_at_full_opacity() {
        let mut rig = Rig::new(false, |w, cx| waiting_values(&"b".into(), w, cx));
        let mut now = 0.0f32;
        let mut seen = Vec::new();
        for step in [0u64, 900, 1800, 2700, 1800, 1800] {
            let (o, phase) = if step == 0 { rig.frame() } else { rig.at(step) };
            now += step as f32;
            let phase = phase.expect("live under normal motion");
            near(o, 1.0, "full opacity");
            assert!(circular_gap(phase, (now / 7200.0).fract()) < 2e-3, "phase at {now}ms was {phase}");
            seen.push(phase);
        }
        assert!(seen.windows(2).any(|w| w[0] != w[1]), "the loop never moved");
    }

    #[test]
    fn under_reduced_motion_the_shape_holds_still_and_only_the_opacity_pulses() {
        let mut rig = Rig::new(true, |w, cx| waiting_values(&"b".into(), w, cx));
        let mut now = 0.0f32;
        let mut opacities = Vec::new();
        for step in [0u64, 450, 450, 900, 1800, 450] {
            let (o, phase) = if step == 0 { rig.frame() } else { rig.at(step) };
            now += step as f32;
            assert_eq!(phase, None, "shape moved at {now}ms");
            let p = (now / 1800.0).fract();
            let (rising, b) = if p < 0.5 { (true, p * 2.0) } else { (false, (p - 0.5) * 2.0) };
            let e = Ease::InOut.sample(b);
            near(o, if rising { 0.45 + 0.5 * e } else { 0.95 - 0.5 * e }, &format!("opacity at {now}ms"));
            opacities.push(o);
        }
        assert!(opacities.windows(2).any(|w| (w[0] - w[1]).abs() > 0.05), "the pulse never moved");
    }
}
