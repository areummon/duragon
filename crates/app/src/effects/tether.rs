//! Hand-drawn tether (`Tether.svelte`, spec 3.3 & 4.6).
//!
//! Cubic Bézier `M sx,sy C sx+0.6*dx,sy ex-0.6*dx,ey ex,ey` drawn from the end of a quoted passage
//! out to the thread's blot in the margin, with deterministic 2D roughness displacement and subtle
//! ink-grain gaps, revealed along arc length with `Ease::Tether`.
use gpui_kit::*;

use crate::motion::{frames, keyframes, Ease, Motion, Reduced};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TetherSpec {
    pub sx: f32,
    pub sy: f32,
    pub ex: f32,
    pub ey: f32,
    /// Hover-only tether is lighter (0.26 vs 0.42), thinner (1.5px vs 1.8px), and quicker (320ms/60ms vs 560ms/140ms).
    pub faint: bool,
}

fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let hash = |ix: i32, iy: i32| -> f32 {
        let mut h = (ix as u32).wrapping_mul(374_761_393)
            ^ (iy as u32).wrapping_mul(668_265_263)
            ^ seed.wrapping_mul(2_246_822_519);
        h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
        ((h ^ (h >> 16)) as f32) / (u32::MAX as f32)
    };
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let a = hash(ix, iy);
    let b = hash(ix + 1, iy);
    let c = hash(ix, iy + 1);
    let d = hash(ix + 1, iy + 1);
    a + (b - a) * ux + (c - a) * uy + (a - b - c + d) * ux * uy
}

fn eval_cubic(p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), p3: (f32, f32), t: f32) -> (f32, f32) {
    let u = 1.0 - t;
    let tt = t * t;
    let uu = u * u;
    let uuu = uu * u;
    let ttt = tt * t;
    let x = uuu * p0.0 + 3.0 * uu * t * p1.0 + 3.0 * u * tt * p2.0 + ttt * p3.0;
    let y = uuu * p0.1 + 3.0 * uu * t * p1.1 + 3.0 * u * tt * p2.1 + ttt * p3.1;
    (x, y)
}

/// Samples the roughened polyline points of a tether in local coordinates up to reveal `progress` (0..=1).
pub fn sample_tether_points(spec: TetherSpec, progress: f32) -> Vec<((f32, f32), f32)> {
    let progress = progress.clamp(0.0, 1.0);
    if progress <= 0.001 {
        return Vec::new();
    }
    let dx = spec.ex - spec.sx;
    let p0 = (spec.sx, spec.sy);
    let p1 = (spec.sx + 0.6 * dx, spec.sy);
    let p2 = (spec.ex - 0.6 * dx, spec.ey);
    let p3 = (spec.ex, spec.ey);

    const SAMPLES: usize = 48;
    let mut raw: Vec<(f32, f32)> = Vec::with_capacity(SAMPLES + 1);
    let mut cum_len: Vec<f32> = Vec::with_capacity(SAMPLES + 1);
    let mut total = 0.0f32;
    for i in 0..=SAMPLES {
        let t = i as f32 / SAMPLES as f32;
        let pt = eval_cubic(p0, p1, p2, p3, t);
        if i > 0 {
            let prev = raw[i - 1];
            total += ((pt.0 - prev.0).hypot(pt.1 - prev.1)).max(0.0);
        }
        raw.push(pt);
        cum_len.push(total);
    }
    if total < 0.5 {
        return Vec::new();
    }

    let cutoff = total * progress;
    let mut out = Vec::with_capacity(SAMPLES + 1);
    for i in 0..=SAMPLES {
        let (x, y) = if cum_len[i] <= cutoff {
            raw[i]
        } else if i > 0 {
            let seg = (cum_len[i] - cum_len[i - 1]).max(1e-4);
            let frac = ((cutoff - cum_len[i - 1]) / seg).clamp(0.0, 1.0);
            let a = raw[i - 1];
            let b = raw[i];
            (a.0 + (b.0 - a.0) * frac, a.1 + (b.1 - a.1) * frac)
        } else {
            raw[0]
        };

        // Taper roughness to 0 at endpoints so the line meets the quote and blot cleanly.
        let frac = (i as f32 / SAMPLES as f32).clamp(0.0, 1.0);
        let taper = (frac * 5.0).min(1.0).min(((1.0 - frac) * 5.0).min(1.0));
        let wx = (value_noise(x * 0.14, y * 0.14, 3) - 0.5) * 2.2 * taper;
        let wy = (value_noise(x * 0.14 + 31.7, y * 0.14 + 17.3, 3) - 0.5) * 2.2 * taper;
        // Grain alpha modulation mimicking feTurbulence seed 9 (-2.4 * R + 1.75).
        let grain = (-2.4 * value_noise(x * 0.25, y * 0.25, 9) + 1.75).clamp(0.0, 1.0);
        out.push(((x + wx, y + wy), grain));
        if cum_len[i] >= cutoff {
            break;
        }
    }
    out
}

/// Paints a tether overlay into `bounds` (where `spec` is in `bounds`-local coordinates).
pub fn paint_tether(spec: TetherSpec, progress: f32, color: Rgba, origin: Point<Pixels>, window: &mut Window) {
    let pts = sample_tether_points(spec, progress);
    if pts.len() < 2 {
        return;
    }
    let width = if spec.faint { 1.5 } else { 1.8 };
    let base_alpha = if spec.faint { 0.26 } else { 0.42 };
    let base_color = Hsla::from(color);

    // Draw small runs so grain subtly modulates alpha like ink on paper without dashed gaps.
    for pair in pts.windows(2) {
        let ((x0, y0), g0) = pair[0];
        let ((x1, y1), g1) = pair[1];
        let g = (g0 + g1) * 0.5;
        let mut builder = PathBuilder::stroke(px(width));
        builder.move_to(point(origin.x + px(x0), origin.y + px(y0)));
        builder.line_to(point(origin.x + px(x1), origin.y + px(y1)));
        if let Ok(path) = builder.build() {
            window.paint_path(path, base_color.opacity(base_alpha * (0.55 + 0.45 * g)));
        }
    }
}

/// Computes the tether draw-on progress (`0..=1`) via `motion::keyframes` (`Ease::Tether`).
pub fn tether_progress(id: impl Into<ElementId>, faint: bool, window: &mut Window, cx: &mut App) -> f32 {
    let (dur, delay) = if faint { (320, 60) } else { (560, 140) };
    let kf = frames(Ease::Tether, [(0.0, 0.0f32), (1.0, 1.0f32)]);
    keyframes(id.into(), &kf, Motion::new(dur, Ease::Tether).delay(delay), false, Reduced::Value(1.0), window, cx)
}
