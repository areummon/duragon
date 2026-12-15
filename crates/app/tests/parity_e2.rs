//! `editor-rich-content` rendered through `verify::parity` and gated against a golden in `tests/golden/`, in both themes.
//!
//! The golden is this app's own render: the old Svelte baselines predate the greene.sh restyle (Alegreya and Courier
//! Prime, new palette), so they can no longer match pixel for pixel. Math rows are UNMASKED (E5 RaTeX rendering) and the
//! W1 gate (`allow=0.50%`, `max_region=24px`) covers the whole editor column. After an intended look change, review the
//! diff images in `E2_OUT` and regenerate with `DURAGON_UPDATE_GOLDEN=1`.
mod common;

use common::*;
use duragon_app::editor::stage::launch_stage;
use duragon_app::verify::parity::{compare_masked, format_regions, Rect, DEFAULT_ALLOW, DEFAULT_MAX_REGION_PX};
use gpui_kit::{px, size};

const CODE_LIGHT: [u8; 3] = [0xf7, 0xf7, 0xf5];
const CODE_DARK: [u8; 3] = [0x29, 0x29, 0x29];
/// Row where the code block's top edge is scrolled to, so the render does not depend on the note's start offset.
const CODE_TOP: u32 = 100;

fn golden_path(theme: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(format!("editor-rich-content-{theme}.png"))
}

fn out_dir() -> std::path::PathBuf {
    let d = std::env::var_os("E2_OUT").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn render_rich_content(dark: bool) -> image::RgbaImage {
    let code = if dark { CODE_DARK } else { CODE_LIGHT };
    let mut h = launch_stage(doc("Welcome to Duragon", rich_blocks()), size(px(1280.), px(860.)), dark);
    h.scroll_to(0.0);
    let first = h.screenshot();
    let top0 = first_row_with(&first, 640, 0, code).unwrap_or_else(|| panic!("a code block is drawn; pixel at 640,480 is {:?}", first.get_pixel(640, 480)));
    h.scroll_to(top0 as f32 - CODE_TOP as f32);
    let got = h.screenshot();
    let got_top = first_row_with(&got, 640, 0, code).expect("a code block is drawn");
    assert_eq!(got_top, CODE_TOP, "the note is scrolled so the code block starts at the golden's row");
    got
}

fn rich_content(dark: bool) {
    let theme = if dark { "dark" } else { "light" };
    let got = render_rich_content(dark);
    let golden = golden_path(theme);
    if std::env::var_os("DURAGON_UPDATE_GOLDEN").is_some_and(|v| !v.is_empty()) {
        got.save(&golden).unwrap();
    }
    let want = image::open(&golden).unwrap_or_else(|e| panic!("golden {}: {e}; create it with DURAGON_UPDATE_GOLDEN=1", golden.display())).to_rgba8();

    // The full editor column below the top bar (y=72..428), with math UNMASKED (E5).
    let roi = Rect::new(295, 72, 690, 428 - 72);
    let (report, diff) = compare_masked(&got, &want, Some(roi), &[]);
    let dir = out_dir();
    got.save(dir.join(format!("rich-{theme}-actual.png"))).unwrap();
    diff.save(dir.join(format!("rich-{theme}-diff.png"))).unwrap();
    eprintln!(
        "editor-rich-content {theme} (math UNMASKED, W1 allow={:.2}% max_region={}px): {}  mismatched={}/{} ({:.4}%) largest={}px mean-error={:.2}  {}",
        DEFAULT_ALLOW * 100.0,
        DEFAULT_MAX_REGION_PX,
        if report.matches(DEFAULT_ALLOW) { "MATCH" } else { "MISMATCH" },
        report.mismatched,
        report.total,
        report.fraction() * 100.0,
        report.largest_region(),
        report.mean_error,
        format_regions(&report.regions, 20),
    );
    assert!(
        report.matches(DEFAULT_ALLOW),
        "editor-rich-content {theme} fails the W1 gate against its golden: {:.4}%, largest={}px, {}",
        report.fraction() * 100.0,
        report.largest_region(),
        format_regions(&report.regions, 10),
    );
}

#[test]
fn editor_rich_content_light() {
    rich_content(false);
}

#[test]
fn editor_rich_content_dark() {
    rich_content(true);
}
