//! Scroll anchoring probe (V7), adapted from `verdicts/e2-48f792a-repro/probes/scroll_probe.rs`.
//! Scrolls up a 400-block note 40 px at a time from the bottom and verifies that no visible block
//! ever jumps when unmeasured blocks above the viewport enter the overscan and get measured.
mod common;

use common::*;
use duragon_app::editor::stage::launch_stage;
use gpui_kit::{px, size};

struct ProbeResult {
    end_y: f32,
    steps: usize,
    anchor_adjustments: usize,
    step_jumps: Vec<(usize, i32, i32)>,
    settle_jumps: Vec<(usize, i32, i32)>,
}

fn run_scroll_probe(block_count: usize, max_steps: usize) -> ProbeResult {
    let long = "WWMMWWMM ".repeat(70);
    let blocks = (0..block_count).map(|i| if i % 3 == 0 { p(&long) } else { p(&format!("short {i}")) }).collect();
    let mut h = launch_stage(doc("Probe", blocks), size(px(1280.), px(860.)), false);
    h.scroll_to(1e9);
    h.draw();
    h.scroll_to(1e9);
    h.draw();
    h.draw();
    let view = h.view.clone();
    let mut step_jumps = Vec::new();
    let mut settle_jumps = Vec::new();
    let mut anchor_adjustments = 0usize;
    let mut steps = 0;
    for _ in 0..max_steps {
        let (y0, mid) = h.cx.update(|cx| {
            let v = view.read(cx);
            let g = v.geometry();
            let m = g.borrow().blocks.iter().find(|(_, b)| b.origin.y >= px(100.) && b.origin.y < px(760.)).copied();
            (v.scroll_y(), m)
        });
        if y0 <= 0.0 {
            break;
        }
        let Some((key, before)) = mid else {
            h.scroll_to(y0 - 40.0);
            h.draw();
            continue;
        };
        steps += 1;
        let requested = y0.min(40.0);
        h.scroll_to(y0 - 40.0);
        h.draw();
        let (y1, after) = h.cx.update(|cx| {
            let v = view.read(cx);
            let a = v.geometry().borrow().blocks.iter().find(|(k, _)| *k == key).map(|(_, b)| b.origin.y);
            (v.scroll_y(), a)
        });
        if y1 > 0.0 && ((y0 - y1) - requested).abs() > 0.5 {
            anchor_adjustments += 1;
        }
        if let Some(after) = after {
            let moved = f32::from(after - before.origin.y);
            // When scroll_y didn't clamp against the top edge, the visible block must move down
            // by the exact requested scroll step (40 px), even when blocks above were measured.
            if y1 > 0.0 && (moved - requested).abs() > 0.5 {
                step_jumps.push((steps, y1 as i32, (moved - requested) as i32));
            }
            // A follow-up redraw with no scroll must not shift the visible block either.
            h.draw();
            let (y2, settled) = h.cx.update(|cx| {
                let v = view.read(cx);
                let s = v.geometry().borrow().blocks.iter().find(|(k, _)| *k == key).map(|(_, b)| b.origin.y);
                (v.scroll_y(), s)
            });
            if y2 > 0.0 && (y2 - y1).abs() > 0.5 {
                anchor_adjustments += 1;
            }
            if let Some(settled) = settled {
                let drift = f32::from(settled - after);
                if drift.abs() > 0.5 {
                    settle_jumps.push((steps, y2 as i32, drift as i32));
                }
            }
        } else {
            h.draw();
        }
    }
    let end_y = h.cx.update(|cx| view.read(cx).scroll_y());
    ProbeResult { end_y, steps, anchor_adjustments, step_jumps, settle_jumps }
}

#[test]
fn scrolling_up_never_jumps_visible_blocks() {
    let r = run_scroll_probe(400, 300);
    eprintln!(
        "scroll probe (400 blocks, 300 steps): end_y={:.2} steps={} anchor_adjustments={}; step_jumps={} settle_jumps={}",
        r.end_y,
        r.steps,
        r.anchor_adjustments,
        r.step_jumps.len(),
        r.settle_jumps.len(),
    );
    assert!(r.steps >= 250, "probe should run through ~276 steps, got {}", r.steps);
    assert!(r.anchor_adjustments > 20, "anchoring must actively absorb unmeasured blocks above the viewport, got {}", r.anchor_adjustments);
    assert!(r.step_jumps.is_empty(), "visible blocks jumped during scroll steps: {:?}", r.step_jumps);
    assert!(r.settle_jumps.is_empty(), "visible blocks jumped on post-measurement redraw: {:?}", r.settle_jumps);
}

#[test]
fn scrolling_up_to_the_top_reaches_zero_without_jumping() {
    let r = run_scroll_probe(45, 250);
    eprintln!(
        "scroll probe (45 blocks to top): end_y={:.2} steps={} anchor_adjustments={}; step_jumps={} settle_jumps={}",
        r.end_y,
        r.steps,
        r.anchor_adjustments,
        r.step_jumps.len(),
        r.settle_jumps.len(),
    );
    assert_eq!(r.end_y, 0.0, "scrolling up must reach the top of the note");
    assert!(r.anchor_adjustments > 0, "anchoring must have fired while scrolling up");
    assert!(r.step_jumps.is_empty(), "visible blocks jumped during scroll steps: {:?}", r.step_jumps);
    assert!(r.settle_jumps.is_empty(), "visible blocks jumped on post-measurement redraw: {:?}", r.settle_jumps);
}
