//! Image comparison for `bin/parity`: how far a rendered state is from its baseline screenshot.
//!
//! A pixel mismatches when any channel differs by more than `TOLERANCE`. A state's score is the fraction of pixels
//! that mismatch, so a one-pixel antialiasing wobble reads as near zero and a missing panel reads as large.
use image::{Rgba, RgbaImage};

/// Per-channel difference (of 255) below which two pixels count as equal. Covers gamma and antialiasing noise.
pub const TOLERANCE: u8 = 12;

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub width: u32,
    pub height: u32,
    pub mismatched: u64,
    pub total: u64,
    /// Mean absolute channel error, 0..=255.
    pub mean_error: f64,
    /// The sizes differ, so the compared area is the intersection and the rest counts as mismatch.
    pub size_differs: bool,
}

impl Report {
    pub fn fraction(&self) -> f64 {
        self.mismatched as f64 / self.total.max(1) as f64
    }

    pub fn matches(&self, allowed: f64) -> bool {
        !self.size_differs && self.fraction() <= allowed
    }
}

/// Compares `actual` with `baseline`, and returns the report with an image that shows where they differ: the baseline
/// in grey with mismatching pixels in red.
pub fn compare(actual: &RgbaImage, baseline: &RgbaImage) -> (Report, RgbaImage) {
    let (w, h) = (actual.width().max(baseline.width()), actual.height().max(baseline.height()));
    let size_differs = actual.dimensions() != baseline.dimensions();
    let mut diff = RgbaImage::new(w, h);
    let (mut mismatched, mut error) = (0u64, 0u64);
    for y in 0..h {
        for x in 0..w {
            let (a, b) = (actual.get_pixel_checked(x, y), baseline.get_pixel_checked(x, y));
            let px = match (a, b) {
                (Some(a), Some(b)) => {
                    let worst = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0);
                    error += (0..3).map(|c| a[c].abs_diff(b[c]) as u64).sum::<u64>();
                    if worst > TOLERANCE {
                        mismatched += 1;
                        Rgba([230, 30, 40, 255])
                    } else {
                        let g = ((b[0] as u16 + b[1] as u16 + b[2] as u16) / 3) as u8;
                        Rgba([g / 2 + 110, g / 2 + 110, g / 2 + 110, 255])
                    }
                }
                _ => {
                    mismatched += 1;
                    error += 3 * 255;
                    Rgba([230, 30, 40, 255])
                }
            };
            diff.put_pixel(x, y, px);
        }
    }
    let total = w as u64 * h as u64;
    let report = Report { width: w, height: h, mismatched, total, mean_error: error as f64 / (3 * total.max(1)) as f64, size_differs };
    (report, diff)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> RgbaImage {
        RgbaImage::from_fn(64, 48, |x, y| Rgba([(x * 3) as u8, (y * 5) as u8, 120, 255]))
    }

    #[test]
    fn an_image_matches_itself() {
        let (r, _) = compare(&page(), &page());
        assert_eq!((r.mismatched, r.mean_error), (0, 0.0));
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
    fn a_seeded_bad_state_reports_a_mismatch_and_marks_it_red() {
        let (r, diff) = compare(&seed_bad(&page()), &page());
        assert!(r.mismatched > 0 && !r.matches(0.01), "{r:?}");
        // The seeded block is the quarter of the page from (w/4, h/4) to (w/2, h/2).
        assert_eq!(diff.get_pixel(20, 15), &Rgba([230, 30, 40, 255]));
        assert_ne!(diff.get_pixel(2, 2), &Rgba([230, 30, 40, 255]));
    }

    #[test]
    fn a_different_size_never_matches() {
        let small = RgbaImage::new(10, 10);
        let (r, _) = compare(&small, &page());
        assert!(r.size_differs && !r.matches(1.0));
    }
}
