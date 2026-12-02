//! `editor-rich-content` against the Svelte app's baseline, in both themes. The math is not drawn yet (E5), so its
//! rows are masked, as is the placeholder line (E4). Everything else in the column has to match.
mod common;

use common::*;
use duragon_app::editor::stage::launch_stage;
use gpui_kit::{px, size};

const CODE_LIGHT: [u8; 3] = [0xeb, 0xe9, 0xe3];
const CODE_DARK: [u8; 3] = [0x15, 0x15, 0x14];

fn out_dir() -> std::path::PathBuf {
    let d = std::env::var_os("E2_OUT").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rich_content(dark: bool) {
    let theme = if dark { "dark" } else { "light" };
    let want = baseline(&format!("editor-rich-content-{theme}"));
    let code = if dark { CODE_DARK } else { CODE_LIGHT };
    // The code box top in the baseline decides where the note is scrolled to.
    let want_top = first_row_with(&want, 640, 100, code).expect("the baseline shows a code block");

    let mut h = launch_stage(doc("Welcome to Duragon", rich_blocks()), size(px(1280.), px(860.)), dark);
    h.scroll_to(0.0);
    let first = h.screenshot();
    let top0 = first_row_with(&first, 640, 0, code).unwrap_or_else(|| panic!("a code block is drawn; pixel at 640,480 is {:?}", first.get_pixel(640, 480)));
    h.scroll_to(top0 as f32 - want_top as f32);
    let got = h.screenshot();
    let got_top = first_row_with(&got, 640, 100, code).expect("a code block is drawn");
    assert_eq!(got_top, want_top, "the note is scrolled to the baseline's code block");

    // Compare the full editor column below the top bar (y=72..428), masking the math region (E5).
    // The placeholder line below y=428 lands in E4.
    let math_mask = Rect { x: 295, y: 72, w: 690, h: (want_top - 3).saturating_sub(72) };
    let region = Rect { x: 295, y: 72, w: 690, h: 428 - 72 };
    let d = diff(&got, &want, region, &[math_mask], 40);
    let dir = out_dir();
    got.save(dir.join(format!("rich-{theme}-actual.png"))).unwrap();
    d.image.save(dir.join(format!("rich-{theme}-diff.png"))).unwrap();
    eprintln!("editor-rich-content {theme}: mismatched {}/{} ({:.2}%), mean error {:.4}", d.mismatched, d.total, d.fraction() * 100.0, d.mean_error);
    assert!(d.fraction() < 0.03, "editor-rich-content {theme} mismatch {:.2}% exceeded 3%", d.fraction() * 100.0);
}

#[test]
fn editor_rich_content_light() {
    rich_content(false);
}

#[test]
fn editor_rich_content_dark() {
    rich_content(true);
}
