//! Reading pencil (`ReadingPencil.svelte`, `src/lib/editor/pencil.ts`, spec 3.5 & 4.12).
//!
//! Draws a hand-wobbled graphite underline under each visual line of a passage being read along
//! (or a single wobbly vertical bracket in the left gutter when the passage spans 4+ lines), with
//! a secondary grain stroke and a breathing 11px `reading` blot past the last line's end.
use gpui_kit::*;

/// Passages with at least this many visual lines switch to a left-gutter bracket.
pub const GUTTER_FROM: usize = 4;
const MIN_SPEED: f32 = 650.0;
const SAME_LINE: f32 = 6.0;
const MIN_RECT: f32 = 2.0;

/// One visual line of a passage in page-local coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PencilLine {
    pub x1: f32,
    pub x2: f32,
    pub y: f32,
    pub mid: f32,
}

/// Draw duration and start delay in seconds for one line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineTiming {
    pub draw: f32,
    pub delay: f32,
}

/// Merges `FrameGeometry::line_rects` by baseline within 6px into page-local `PencilLine`s (`pencil.ts:30-49`).
pub fn measure_pencil_lines(rects: &[Bounds<Pixels>], page_origin: Point<Pixels>) -> Vec<PencilLine> {
    struct Merged {
        left: f32,
        right: f32,
        top: f32,
        bottom: f32,
    }
    let mut merged: Vec<Merged> = Vec::new();
    for r in rects {
        let w = f32::from(r.size.width);
        if w < MIN_RECT {
            continue;
        }
        let left = f32::from(r.left());
        let right = f32::from(r.right());
        let top = f32::from(r.top());
        let bottom = f32::from(r.bottom());
        if let Some(m) = merged.iter_mut().find(|m| (m.bottom - bottom).abs() <= SAME_LINE) {
            m.left = m.left.min(left);
            m.right = m.right.max(right);
            m.top = m.top.min(top);
            m.bottom = m.bottom.max(bottom);
        } else {
            merged.push(Merged { left, right, top, bottom });
        }
    }
    merged.sort_by(|a, b| a.bottom.total_cmp(&b.bottom));
    let ox = f32::from(page_origin.x);
    let oy = f32::from(page_origin.y);
    merged
        .into_iter()
        .map(|m| PencilLine {
            x1: m.left - ox,
            x2: m.right - ox,
            y: m.bottom - oy + 1.0,
            mid: (m.top + m.bottom) * 0.5 - oy,
        })
        .collect()
}

/// One quadratic curve segment `(ctrl, to)` starting from the previous endpoint.
pub type QuadSeg = ((f32, f32), (f32, f32));

/// Wobbly underline segments for one line (`pencil.ts:54-66`).
pub fn underline_segments(l: PencilLine, seed: usize) -> ((f32, f32), Vec<QuadSeg>) {
    let w = (l.x2 - l.x1).max(1.0);
    let n = ((w / 34.0).round() as usize).max(2);
    let o = |k: f32| 0.75 * (12.9898 * seed as f32 + 78.233 * k).sin();
    let start = (l.x1, l.y + o(0.0));
    let mut segs = Vec::with_capacity(n);
    for k in 1..=n {
        let kf = k as f32;
        let xk = l.x1 + (w * kf) / n as f32;
        let cx = xk - w / n as f32 / 2.0;
        let tail = if k == n { -0.9 } else { 0.0 };
        segs.push(((cx, l.y + 1.3 * o(kf + 0.5)), (xk, l.y + o(kf) + tail)));
    }
    (start, segs)
}

/// Vertical gutter bracket segments for passages of 4+ lines (`pencil.ts:69-85`).
pub fn gutter_segments(lines: &[PencilLine]) -> Option<((f32, f32), Vec<QuadSeg>)> {
    let first = lines.first()?;
    let last = lines.last()?;
    let x = lines.iter().map(|l| l.x1).fold(f32::INFINITY, f32::min) - 14.0;
    let step = (last.y - first.y) / (lines.len().saturating_sub(1).max(1) as f32);
    let top = first.y - 0.85 * step;
    let bottom = last.y - 2.0;
    let n = (((bottom - top) / 40.0).round() as usize).max(2);
    let l = |k: f32| 0.7 * (78.233 * k + 4.1).sin();
    let start = (x + l(0.0), top);
    let mut segs = Vec::with_capacity(n);
    for k in 1..=n {
        let kf = k as f32;
        let t = top + ((bottom - top) * kf) / n as f32;
        let c = t - (bottom - top) / n as f32 / 2.0;
        let tail = if k == n { 0.8 } else { 0.0 };
        segs.push(((x + 1.2 * l(kf + 0.5), c), (x + l(kf) + tail, t)));
    }
    Some((start, segs))
}

/// Sequential draw duration and delay per line in seconds (`pencil.ts:91-100`).
pub fn stroke_timing(lines: &[PencilLine]) -> Vec<LineTiming> {
    let total: f32 = lines.iter().map(|l| (l.x2 - l.x1).max(0.0)).sum();
    let speed = MIN_SPEED.max(total / 1.6);
    let mut at = 0.0f32;
    lines
        .iter()
        .map(|l| {
            let draw = ((l.x2 - l.x1).max(0.0)) / speed;
            let timing = LineTiming { draw, delay: at };
            at += draw;
            timing
        })
        .collect()
}

fn eval_quad(p0: (f32, f32), ctrl: (f32, f32), p2: (f32, f32), t: f32) -> (f32, f32) {
    let u = 1.0 - t;
    (
        u * u * p0.0 + 2.0 * u * t * ctrl.0 + t * t * p2.0,
        u * u * p0.1 + 2.0 * u * t * ctrl.1 + t * t * p2.1,
    )
}

/// Styling and reveal parameters for [`paint_pencil_stroke`].
#[derive(Clone, Copy, Debug)]
pub struct PencilStyle {
    pub progress: f32,
    pub main_width: f32,
    pub grain_offset: (f32, f32),
    pub color: Rgba,
    pub opacity_scale: f32,
}

/// Paints a quadratic polyline truncated to `style.progress` (0..=1) with main + offset grain double-stroke.
pub fn paint_pencil_stroke(
    start: (f32, f32),
    segs: &[QuadSeg],
    style: PencilStyle,
    origin: Point<Pixels>,
    window: &mut Window,
) {
    let progress = style.progress.clamp(0.0, 1.0);
    if progress <= 0.001 || segs.is_empty() || style.opacity_scale <= 0.005 {
        return;
    }
    let mut pts = Vec::with_capacity(segs.len() * 6 + 1);
    pts.push(start);
    let mut cur = start;
    for &(ctrl, to) in segs {
        for s in 1..=6 {
            let t = s as f32 / 6.0;
            pts.push(eval_quad(cur, ctrl, to, t));
        }
        cur = to;
    }

    let mut cum = Vec::with_capacity(pts.len());
    let mut total = 0.0f32;
    cum.push(0.0);
    for w in pts.windows(2) {
        total += (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        cum.push(total);
    }
    if total < 0.5 {
        return;
    }
    let cutoff = total * progress;

    let paint_pass = |width: f32, dx: f32, dy: f32, alpha: f32, window: &mut Window| {
        let mut builder = PathBuilder::stroke(px(width));
        builder.move_to(point(origin.x + px(pts[0].0 + dx), origin.y + px(pts[0].1 + dy)));
        for i in 1..pts.len() {
            if cum[i] <= cutoff {
                builder.line_to(point(origin.x + px(pts[i].0 + dx), origin.y + px(pts[i].1 + dy)));
            } else {
                let seg = (cum[i] - cum[i - 1]).max(1e-4);
                let frac = ((cutoff - cum[i - 1]) / seg).clamp(0.0, 1.0);
                let px_x = pts[i - 1].0 + (pts[i].0 - pts[i - 1].0) * frac;
                let px_y = pts[i - 1].1 + (pts[i].1 - pts[i - 1].1) * frac;
                builder.line_to(point(origin.x + px(px_x + dx), origin.y + px(px_y + dy)));
                break;
            }
        }
        if let Ok(path) = builder.build() {
            window.paint_path(path, Hsla::from(style.color).opacity(alpha * style.opacity_scale));
        }
    };

    paint_pass(style.main_width, 0.0, 0.0, 0.55, window);
    paint_pass(0.7, style.grain_offset.0, style.grain_offset.1, 0.30, window);
}

/// `quiet-mark` over its 2400ms (`progress` 0..1), `ease-out` on each segment: opacity 0, 1 at 15%, held to 70%, then
/// 0 at 100%, and translateX(-4px) to 0 by 15%. Reduced motion is a still mark at 0.8. Returns `(opacity, x)`.
pub fn quiet_mark(progress: f32, reduced: bool) -> (f32, f32) {
    if reduced {
        return (0.8, 0.0);
    }
    let ease = |t: f32| crate::motion::Ease::Settle.sample(t);
    let p = progress.clamp(0.0, 1.0);
    if p < 0.15 {
        let e = ease(p / 0.15);
        (e, -4.0 * (1.0 - e))
    } else if p < 0.7 {
        (1.0, 0.0)
    } else {
        (1.0 - ease((p - 0.7) / 0.3), 0.0)
    }
}

#[cfg(test)]
mod motion_tests {
    use core::prelude::v1::test;

    use super::*;
    use crate::motion::Ease;

    #[test]
    fn the_quiet_mark_follows_its_keyframes_with_ease_out_on_each_segment() {
        let e = |t: f32| Ease::Settle.sample(t);
        let cases = [
            (0.0, 0.0, -4.0),
            (0.075, e(0.5), -4.0 * (1.0 - e(0.5))),
            (0.15, 1.0, 0.0),
            (0.4, 1.0, 0.0),
            (0.7, 1.0, 0.0),
            (0.85, 1.0 - e(0.5), 0.0),
            (1.0, 0.0, 0.0),
        ];
        for (p, opacity, x) in cases {
            let (o, dx) = quiet_mark(p, false);
            assert!((o - opacity).abs() < 1e-4 && (dx - x).abs() < 1e-4, "at {p}: got ({o}, {dx}), want ({opacity}, {x})");
        }
    }

    #[test]
    fn the_quiet_mark_is_still_at_0_8_when_reduced() {
        for p in [0.0, 0.1, 0.5, 0.9, 1.0] {
            assert_eq!(quiet_mark(p, true), (0.8, 0.0));
        }
    }
}
