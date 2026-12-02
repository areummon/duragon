//! Image comparison for `bin/parity`: how far a rendered state is from its baseline screenshot.
//!
//! Uses bidirectional 3x3 neighbourhood matching (`SHIFT_RADIUS = 1`) with a per-channel RGB tolerance
//! (`TOLERANCE = 12`). A pixel at `(x, y)` matches iff `actual(x, y)` has a within-tolerance pixel in
//! `baseline`'s 3x3 neighbourhood AND `baseline(x, y)` has a within-tolerance pixel in `actual`'s 3x3
//! neighbourhood. Checking both directions tolerates 1px sub-pixel and anti-aliasing shifts while still
//! catching missing or spurious 1px lines and glyph strokes.
//!
//! Mismatching pixels are grouped into 8-connected 16x16 tile clusters and reported as tight pixel
//! bounding boxes (`Region`) plus an overall percentage.
use std::collections::VecDeque;
use std::path::PathBuf;

use image::{Rgba, RgbaImage};

/// Environment variable overriding the baseline directory.
pub const BASELINE_ENV: &str = "DURAGON_BASELINE_DIR";

/// Default baseline directory when neither `--baseline` nor [`BASELINE_ENV`] is set.
pub const DEFAULT_BASELINE_DIR: &str = "/home/moka/.claude/orchestrate/gpui-migration/baseline";

/// Per-channel difference (of 255) below which two pixels count as equal. Covers gamma and antialiasing noise.
pub const TOLERANCE: u8 = 12;

/// Spatial neighbourhood radius in pixels (`1` = 3x3 neighbourhood) for shift-tolerant matching.
pub const SHIFT_RADIUS: u32 = 1;

/// Tile size (px) used to coalesce nearby differing pixels into readable bounding-box regions.
pub const CLUSTER_TILE: u32 = 16;

/// Default allowed mismatch fraction (`0.5%`). Calibrated so every baseline shifted 1px passes cleanly
/// (~0.00%) while the P2 placeholder page against `app-default-light` fails clearly (~3.5%+).
pub const DEFAULT_ALLOW: f64 = 0.005;

/// Default maximum mismatched pixels allowed in any single contiguous region (`24px`).
/// Calibrated on the five element-level regressions in `verdicts/p3b-c12634e-repro/` (smallest is
/// 115px for a recoloured 14px label) while 1px global shifts produce 0 mismatched pixels.
pub const DEFAULT_MAX_REGION_PX: u64 = 24;

/// Axis-aligned pixel rectangle for regions of interest and per-state masks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self { x, y, width, height }
    }

    pub fn contains(&self, x: u32, y: u32) -> bool {
        x >= self.x && x < self.x.saturating_add(self.width) && y >= self.y && y < self.y.saturating_add(self.height)
    }
}

/// Resolves the baseline directory from [`BASELINE_ENV`] or [`DEFAULT_BASELINE_DIR`].
pub fn baseline_dir() -> PathBuf {
    match std::env::var_os(BASELINE_ENV) {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => PathBuf::from(DEFAULT_BASELINE_DIR),
    }
}

/// Tight bounding box of one contiguous cluster of mismatching pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub pixels: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub width: u32,
    pub height: u32,
    pub mismatched: u64,
    pub total: u64,
    /// Mean per-channel RGB error after neighbourhood matching, 0..=255.
    pub mean_error: f64,
    /// The sizes differ, so the compared area is the intersection and the rest counts as mismatch.
    pub size_differs: bool,
    /// Differing clusters, largest pixel count first.
    pub regions: Vec<Region>,
}

impl Report {
    pub fn fraction(&self) -> f64 {
        self.mismatched as f64 / self.total.max(1) as f64
    }

    /// Mismatched pixels in the largest contiguous region, or `0` when there are no mismatches.
    pub fn largest_region(&self) -> u64 {
        self.regions.first().map_or(0, |r| r.pixels)
    }

    /// Passes iff sizes match, global mismatch fraction is within `allowed`, and no single region
    /// exceeds [`DEFAULT_MAX_REGION_PX`].
    pub fn matches(&self, allowed: f64) -> bool {
        self.matches_with(allowed, DEFAULT_MAX_REGION_PX)
    }

    /// Like [`Report::matches`], with an explicit per-region pixel cap.
    pub fn matches_with(&self, allowed: f64, max_region_px: u64) -> bool {
        !self.size_differs && self.fraction() <= allowed && self.largest_region() <= max_region_px
    }
}

/// Formats differing regions concisely for CLI output, largest first.
pub fn format_regions(regions: &[Region], max_show: usize) -> String {
    if regions.is_empty() {
        return "regions=0".to_string();
    }
    let shown: Vec<String> = regions
        .iter()
        .take(max_show)
        .map(|r| format!("[{},{} {}x{} {}px]", r.x, r.y, r.width, r.height, r.pixels))
        .collect();
    let extra = regions.len().saturating_sub(max_show);
    if extra > 0 {
        format!("regions={} {} (+{extra} more)", regions.len(), shown.join(" "))
    } else {
        format!("regions={} {}", regions.len(), shown.join(" "))
    }
}

#[inline]
fn rgb_close(a: Rgba<u8>, b: Rgba<u8>, tol: u8) -> bool {
    a[0].abs_diff(b[0]) <= tol && a[1].abs_diff(b[1]) <= tol && a[2].abs_diff(b[2]) <= tol
}

#[inline]
fn rgb_err_sum(a: Rgba<u8>, b: Rgba<u8>) -> u64 {
    a[0].abs_diff(b[0]) as u64 + a[1].abs_diff(b[1]) as u64 + a[2].abs_diff(b[2]) as u64
}

fn best_neighbor(pixel: Rgba<u8>, img: &RgbaImage, x: u32, y: u32, radius: u32, tol: u8) -> (bool, u64) {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return (false, 3 * 255);
    }
    let x0 = x.saturating_sub(radius).min(w - 1);
    let x1 = x.saturating_add(radius).min(w - 1);
    let y0 = y.saturating_sub(radius).min(h - 1);
    let y1 = y.saturating_add(radius).min(h - 1);
    let mut matched = false;
    let mut min_err = u64::MAX;
    for ny in y0..=y1 {
        for nx in x0..=x1 {
            let n = *img.get_pixel(nx, ny);
            let err = rgb_err_sum(pixel, n);
            if err < min_err {
                min_err = err;
            }
            if rgb_close(pixel, n, tol) {
                matched = true;
                if min_err == 0 {
                    return (true, 0);
                }
            }
        }
    }
    (matched, min_err)
}

#[derive(Clone, Copy)]
struct Tile {
    min_x: u32,
    min_y: u32,
    max_x: u32,
    max_y: u32,
    pixels: u64,
}

impl Tile {
    fn add(&mut self, x: u32, y: u32) {
        if self.pixels == 0 {
            self.min_x = x;
            self.max_x = x;
            self.min_y = y;
            self.max_y = y;
        } else {
            self.min_x = self.min_x.min(x);
            self.max_x = self.max_x.max(x);
            self.min_y = self.min_y.min(y);
            self.max_y = self.max_y.max(y);
        }
        self.pixels += 1;
    }
}

fn cluster_tiles(tiles: &[Tile], cols: usize, rows: usize) -> Vec<Region> {
    let mut visited = vec![false; tiles.len()];
    let mut regions = Vec::new();
    let mut queue = VecDeque::new();
    for ry in 0..rows {
        for rx in 0..cols {
            let start = ry * cols + rx;
            if tiles[start].pixels == 0 || visited[start] {
                continue;
            }
            visited[start] = true;
            queue.push_back((rx, ry));
            let mut min_x = u32::MAX;
            let mut min_y = u32::MAX;
            let mut max_x = 0u32;
            let mut max_y = 0u32;
            let mut pixels = 0u64;
            while let Some((cx, cy)) = queue.pop_front() {
                let t = tiles[cy * cols + cx];
                min_x = min_x.min(t.min_x);
                min_y = min_y.min(t.min_y);
                max_x = max_x.max(t.max_x);
                max_y = max_y.max(t.max_y);
                pixels += t.pixels;
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nx = cx as isize + dx;
                        let ny = cy as isize + dy;
                        if nx < 0 || ny < 0 || nx >= cols as isize || ny >= rows as isize {
                            continue;
                        }
                        let idx = ny as usize * cols + nx as usize;
                        if tiles[idx].pixels > 0 && !visited[idx] {
                            visited[idx] = true;
                            queue.push_back((nx as usize, ny as usize));
                        }
                    }
                }
            }
            regions.push(Region {
                x: min_x,
                y: min_y,
                width: max_x - min_x + 1,
                height: max_y - min_y + 1,
                pixels,
            });
        }
    }
    regions.sort_by(|a, b| b.pixels.cmp(&a.pixels).then(a.y.cmp(&b.y)).then(a.x.cmp(&b.x)));
    regions
}

/// Compares `actual` with `baseline` using [`TOLERANCE`] and [`SHIFT_RADIUS`], returning the report (with
/// mismatching region clusters) and a diff image showing the baseline in grey with mismatching pixels in red.
pub fn compare(actual: &RgbaImage, baseline: &RgbaImage) -> (Report, RgbaImage) {
    compare_masked(actual, baseline, None, &[])
}

/// Compares `actual` with `baseline` within an optional `roi`, skipping every rectangle in `masks`.
/// Masked pixels are tinted blue in the diff image and excluded from both `total` and `mismatched`.
pub fn compare_masked(actual: &RgbaImage, baseline: &RgbaImage, roi: Option<Rect>, masks: &[Rect]) -> (Report, RgbaImage) {
    compare_with_options(actual, baseline, roi, masks, TOLERANCE, SHIFT_RADIUS)
}

/// Configurable version of [`compare`] for calibration and tests.
pub fn compare_with(actual: &RgbaImage, baseline: &RgbaImage, tolerance: u8, shift_radius: u32) -> (Report, RgbaImage) {
    compare_with_options(actual, baseline, None, &[], tolerance, shift_radius)
}

/// Fully configurable comparison: optional `roi`, excluded `masks`, RGB `tolerance`, and `shift_radius`.
pub fn compare_with_options(
    actual: &RgbaImage,
    baseline: &RgbaImage,
    roi: Option<Rect>,
    masks: &[Rect],
    tolerance: u8,
    shift_radius: u32,
) -> (Report, RgbaImage) {
    let (w, h) = (actual.width().max(baseline.width()), actual.height().max(baseline.height()));
    let size_differs = actual.dimensions() != baseline.dimensions();
    let mut diff = RgbaImage::new(w, h);
    let cols = (w as usize).div_ceil(CLUSTER_TILE as usize).max(1);
    let rows = (h as usize).div_ceil(CLUSTER_TILE as usize).max(1);
    let mut tiles = vec![Tile { min_x: 0, min_y: 0, max_x: 0, max_y: 0, pixels: 0 }; cols * rows];
    let (mut mismatched, mut total, mut error) = (0u64, 0u64, 0u64);
    for y in 0..h {
        for x in 0..w {
            let (a, b) = (actual.get_pixel_checked(x, y), baseline.get_pixel_checked(x, y));
            if roi.is_some_and(|r| !r.contains(x, y)) {
                diff.put_pixel(x, y, b.map_or(Rgba([110, 110, 110, 255]), |&b| grey(b)));
                continue;
            }
            if masks.iter().any(|m| m.contains(x, y)) {
                diff.put_pixel(x, y, Rgba([120, 160, 255, 255]));
                continue;
            }
            total += 1;
            let px = match (a, b) {
                (Some(&a), Some(&b)) => {
                    if rgb_close(a, b, tolerance) {
                        error += rgb_err_sum(a, b);
                        grey(b)
                    } else if shift_radius > 0 {
                        let (a_ok, err_ab) = best_neighbor(a, baseline, x, y, shift_radius, tolerance);
                        let (b_ok, err_ba) = best_neighbor(b, actual, x, y, shift_radius, tolerance);
                        error += err_ab.max(err_ba);
                        if a_ok && b_ok {
                            grey(b)
                        } else {
                            mismatched += 1;
                            tiles[(y / CLUSTER_TILE) as usize * cols + (x / CLUSTER_TILE) as usize].add(x, y);
                            Rgba([230, 30, 40, 255])
                        }
                    } else {
                        error += rgb_err_sum(a, b);
                        mismatched += 1;
                        tiles[(y / CLUSTER_TILE) as usize * cols + (x / CLUSTER_TILE) as usize].add(x, y);
                        Rgba([230, 30, 40, 255])
                    }
                }
                _ => {
                    mismatched += 1;
                    error += 3 * 255;
                    tiles[(y / CLUSTER_TILE) as usize * cols + (x / CLUSTER_TILE) as usize].add(x, y);
                    Rgba([230, 30, 40, 255])
                }
            };
            diff.put_pixel(x, y, px);
        }
    }
    let regions = cluster_tiles(&tiles, cols, rows);
    let report = Report {
        width: w,
        height: h,
        mismatched,
        total,
        mean_error: error as f64 / (3 * total.max(1)) as f64,
        size_differs,
        regions,
    };
    (report, diff)
}

#[inline]
fn grey(b: Rgba<u8>) -> Rgba<u8> {
    let g = ((b[0] as u16 + b[1] as u16 + b[2] as u16) / 3) as u8;
    Rgba([g / 2 + 110, g / 2 + 110, g / 2 + 110, 255])
}

/// Shifts `image` by `(dx, dy)` pixels, clamping edge coordinates so the border repeats.
pub fn shift(image: &RgbaImage, dx: i32, dy: i32) -> RgbaImage {
    let (w, h) = image.dimensions();
    RgbaImage::from_fn(w, h, |x, y| {
        let sx = (x as i32 - dx).clamp(0, w.saturating_sub(1) as i32) as u32;
        let sy = (y as i32 - dy).clamp(0, h.saturating_sub(1) as i32) as u32;
        *image.get_pixel(sx, sy)
    })
}

/// A known-bad copy of `image`: a block of the page is repainted, as if a panel were missing.
pub fn seed_bad(image: &RgbaImage) -> RgbaImage {
    let mut bad = image.clone();
    let (w, h) = bad.dimensions();
    for y in h / 4..h / 2 {
        for x in w / 4..w / 2 {
            let p = bad.get_pixel_mut(x, y);
            *p = Rgba([255 - p[0], 255 - p[1], 255 - p[2], 255]);
        }
    }
    bad
}

/// A small local regression: a 6x6 (36px) patch inverted, well below `DEFAULT_ALLOW` globally on
/// a full screen yet above `DEFAULT_MAX_REGION_PX` (24px).
pub fn seed_local(image: &RgbaImage) -> RgbaImage {
    let mut bad = image.clone();
    let (w, h) = bad.dimensions();
    let (x0, y0) = (w / 3, h / 3);
    for y in y0..(y0 + 6).min(h) {
        for x in x0..(x0 + 6).min(w) {
            let p = bad.get_pixel_mut(x, y);
            *p = Rgba([255 - p[0], 255 - p[1], 255 - p[2], 255]);
        }
    }
    bad
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> RgbaImage {
        RgbaImage::from_fn(64, 48, |x, y| Rgba([(x * 3) as u8, (y * 5) as u8, 120, 255]))
    }

    fn thin_line_page() -> RgbaImage {
        let mut img = RgbaImage::from_pixel(64, 48, Rgba([248, 247, 244, 255]));
        for y in 8..40 {
            img.put_pixel(32, y, Rgba([29, 28, 26, 255]));
        }
        img
    }

    #[test]
    fn an_image_matches_itself() {
        let (r, _) = compare(&page(), &page());
        assert_eq!((r.mismatched, r.mean_error), (0, 0.0));
        assert!(r.regions.is_empty());
        assert!(r.matches(0.0));
    }

    #[test]
    fn noise_below_the_tolerance_is_not_a_mismatch() {
        let mut noisy = page();
        for p in noisy.pixels_mut() {
            p[0] = p[0].saturating_add(TOLERANCE);
        }
        assert_eq!(compare(&noisy, &page()).0.mismatched, 0);
    }

    #[test]
    fn a_one_pixel_shift_matches_under_3x3_neighbourhood() {
        let base = thin_line_page();
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1)] {
            let shifted = shift(&base, dx, dy);
            let (r, _) = compare(&shifted, &base);
            assert_eq!(r.mismatched, 0, "shift ({dx},{dy}) should match: {r:?}");
            assert!(r.matches(DEFAULT_ALLOW));
        }
    }

    #[test]
    fn a_missing_one_pixel_line_is_caught_by_bidirectional_check() {
        let base = thin_line_page();
        let blank = RgbaImage::from_pixel(64, 48, Rgba([248, 247, 244, 255]));
        let (r, _) = compare(&blank, &base);
        assert_eq!(r.mismatched, 32, "every pixel of the missing 1px line must mismatch: {r:?}");
        assert_eq!(r.regions.len(), 1);
        assert_eq!(r.regions[0], Region { x: 32, y: 8, width: 1, height: 32, pixels: 32 });
        assert!(!r.matches(DEFAULT_ALLOW), "32px region exceeds DEFAULT_MAX_REGION_PX ({DEFAULT_MAX_REGION_PX})");
    }

    #[test]
    fn a_small_local_regression_fails_the_region_gate_even_under_the_global_fraction() {
        let base = RgbaImage::from_pixel(200, 200, Rgba([248, 247, 244, 255]));
        let local = seed_local(&base);
        let (r, _) = compare(&local, &base);
        assert!(r.fraction() < DEFAULT_ALLOW, "fraction {} should be well under DEFAULT_ALLOW", r.fraction());
        assert_eq!(r.largest_region(), 36);
        assert!(!r.matches(DEFAULT_ALLOW), "36px local region must fail the {DEFAULT_MAX_REGION_PX}px region gate");
    }

    #[test]
    fn masks_and_roi_skip_excluded_pixels() {
        let base = thin_line_page();
        let blank = RgbaImage::from_pixel(64, 48, Rgba([248, 247, 244, 255]));
        let mask = Rect::new(31, 8, 3, 32);
        let (r, diff) = compare_masked(&blank, &base, None, &[mask]);
        assert_eq!(r.mismatched, 0);
        assert!(r.matches(DEFAULT_ALLOW));
        assert_eq!(diff.get_pixel(32, 16), &Rgba([120, 160, 255, 255]));
        let roi = Rect::new(0, 0, 20, 48);
        let (r2, _) = compare_masked(&blank, &base, Some(roi), &[]);
        assert_eq!(r2.total, 20 * 48);
        assert_eq!(r2.mismatched, 0);
        assert!(r2.matches(DEFAULT_ALLOW));
    }

    /// W1 calibration against the verifier's five seeded element-level regressions in
    /// `verdicts/p3b-c12634e-repro/` plus global 1px shifts on both baselines.
    #[test]
    fn calibration_seeded_element_regressions_all_fail_and_one_pixel_shifts_pass() {
        let base_dir = baseline_dir();
        let seed_dir = base_dir
            .parent()
            .expect("baseline parent")
            .join("verdicts/p3b-c12634e-repro/seeded");
        let load = |p: std::path::PathBuf| image::open(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())).to_rgba8();
        let lum = |p: Rgba<u8>| (p[0] as f32 + p[1] as f32 + p[2] as f32) / 3.0;
        let paste = |dst: &mut RgbaImage, src: &RgbaImage, x0: u32, y0: u32| {
            for (x, y, p) in src.enumerate_pixels() {
                dst.put_pixel(x0 + x, y0 + y, Rgba([p[0], p[1], p[2], 255]));
            }
        };

        let app = load(base_dir.join("app-default-light.png"));
        let menu = load(base_dir.join("header-mind-menu-light.png"));
        let bg = *app.get_pixel(640, 600);

        let check = |name: &str, actual: &RgbaImage, expected: &RgbaImage, expect_pass: bool| {
            let (r, _) = compare(actual, expected);
            let pass = r.matches(DEFAULT_ALLOW);
            eprintln!(
                "{name:<36} {}  mismatched={:>5}/{} ({:.4}%) largest={:>4}px  {}",
                if pass { "PASS" } else { "FAIL" },
                r.mismatched,
                r.total,
                r.fraction() * 100.0,
                r.largest_region(),
                format_regions(&r.regions, 4),
            );
            assert_eq!(
                pass, expect_pass,
                "case {name:?}: expected {}, got {} (mismatched={}, largest={}px)",
                if expect_pass { "PASS" } else { "FAIL" },
                if pass { "PASS" } else { "FAIL" },
                r.mismatched,
                r.largest_region(),
            );
        };

        // 1. Heading "Welcome to Duragon" moved down 3px.
        let mut a = app.clone();
        for y in 150..222u32 {
            for x in 285..680u32 {
                let p = if y >= 153 { *app.get_pixel(x, y - 3) } else { bg };
                a.put_pixel(x, y, p);
            }
        }
        check("heading-down-3px", &a, &app, false);

        // 2. 14px "Chat" label recoloured ink #1d1c1a -> graphite #5c5953.
        let (ink, graphite) = ([0x1d as f32, 0x1c as f32, 0x1a as f32], [0x5c as f32, 0x59 as f32, 0x53 as f32]);
        let mut a = app.clone();
        for y in 26..50u32 {
            for x in 1207..1252u32 {
                let p = *app.get_pixel(x, y);
                let cov = ((lum(bg) - lum(p)) / (lum(bg) - (ink[0] + ink[1] + ink[2]) / 3.0)).clamp(0.0, 1.0);
                if cov < 0.05 {
                    continue;
                }
                let c = |i: usize| (bg[i] as f32 + cov * (graphite[i] - bg[i] as f32)).round() as u8;
                a.put_pixel(x, y, Rgba([c(0), c(1), c(2), 255]));
            }
        }
        check("label-ink-to-graphite(Chat 14px)", &a, &app, false);

        // 3. Mind-menu popover 1px border removed along straight edges.
        let mut a = menu.clone();
        let darkest_x = |y: u32, xs: std::ops::Range<u32>| {
            xs.min_by(|&p, &q| lum(*menu.get_pixel(p, y)).total_cmp(&lum(*menu.get_pixel(q, y)))).unwrap()
        };
        let darkest_y = |x: u32, ys: std::ops::Range<u32>| {
            ys.min_by(|&p, &q| lum(*menu.get_pixel(x, p)).total_cmp(&lum(*menu.get_pixel(x, q)))).unwrap()
        };
        let (left, right) = (darkest_x(230, 284..296), darkest_x(230, 574..586));
        let (top, bottom) = (darkest_y(450, 138..150), darkest_y(450, 279..292));
        for y in top + 12..bottom - 11 {
            a.put_pixel(left, y, *menu.get_pixel(left + 1, y));
            a.put_pixel(right, y, *menu.get_pixel(right - 1, y));
        }
        for x in left + 12..right - 11 {
            a.put_pixel(x, top, *menu.get_pixel(x, top + 1));
            a.put_pixel(x, bottom, *menu.get_pixel(x, bottom - 1));
        }
        check("popover-border-missing", &a, &menu, false);

        // 4. One 16px body line at weight 500 instead of 400.
        let (w400, w500) = (load(seed_dir.join("text-w400.png")), load(seed_dir.join("text-w500.png")));
        let (mut b, mut a) = (app.clone(), app.clone());
        paste(&mut b, &w400, 295, 540);
        paste(&mut a, &w500, 295, 540);
        check("text-weight-500-not-400", &a, &b, false);

        // 5. A paragraph wrapped at 650px instead of 690px.
        let (w690, w650) = (load(seed_dir.join("wrap-690.png")), load(seed_dir.join("wrap-650.png")));
        let (mut b, mut a) = (app.clone(), app.clone());
        paste(&mut b, &w690, 295, 520);
        paste(&mut a, &w650, 295, 520);
        check("paragraph-wrapped-differently", &a, &b, false);

        // 6. Global 1px shifts on both baselines must PASS.
        for (name, img) in [("app-default-light", &app), ("header-mind-menu-light", &menu)] {
            for (dx, dy) in [(1, 0), (0, 1), (1, 1), (-1, -1)] {
                check(&format!("{name} shift({dx},{dy})"), &shift(img, dx, dy), img, true);
            }
        }
    }

    #[test]
    fn a_two_pixel_shift_of_a_thin_line_fails() {
        let base = thin_line_page();
        let shifted = shift(&base, 2, 0);
        let (r, _) = compare(&shifted, &base);
        assert!(r.mismatched >= 64, "2px shift of 32px line should fail both old and new positions: {r:?}");
    }

    #[test]
    fn a_seeded_bad_state_reports_a_mismatch_with_region_and_marks_it_red() {
        let (r, diff) = compare(&seed_bad(&page()), &page());
        assert!(r.mismatched > 0 && !r.matches(DEFAULT_ALLOW), "{r:?}");
        assert_eq!(r.regions.len(), 1, "seeded block should cluster into one region: {:?}", r.regions);
        assert_eq!(r.regions[0].x, 16);
        assert_eq!(r.regions[0].y, 12);
        assert_eq!(r.regions[0].width, 16);
        assert_eq!(r.regions[0].height, 12);
        // The seeded block is the quarter of the page from (w/4, h/4) to (w/2, h/2).
        assert_eq!(diff.get_pixel(20, 15), &Rgba([230, 30, 40, 255]));
        assert_ne!(diff.get_pixel(2, 2), &Rgba([230, 30, 40, 255]));
    }

    #[test]
    fn a_different_size_never_matches() {
        let small = RgbaImage::new(10, 10);
        let (r, _) = compare(&small, &page());
        assert!(r.size_differs && !r.matches(1.0));
        assert!(!r.regions.is_empty());
    }
}
