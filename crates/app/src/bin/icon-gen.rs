//! Regenerates the app icons from the Rust mark geometry.
//!
//!   icon-gen [out-dir]     writes icon.svg and every raster into `out-dir` (default `packaging/icons`)
//!
//! The SVG is the idle "duragon" mark on a rounded off-white tile. The PNGs are rasterized from it with resvg, and the
//! `.ico` and `.icns` wrap those PNGs.
use std::path::PathBuf;

use duragon_app::effects::blot_path;
use image::{ImageEncoder, RgbaImage};
use resvg::{tiny_skia, usvg};

const TILE_FILL: &str = "#f8f6f1";
const TILE_EDGE: &str = "#dedad0";
const INK: &str = "#1c1b19";
const MARK_SPAN: f32 = 440.0;

fn icon_svg() -> String {
    let scale = MARK_SPAN / 26.0;
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 512 512">
  <rect x="22" y="22" width="468" height="468" rx="108" fill="{TILE_FILL}" stroke="{TILE_EDGE}" stroke-width="4"/>
  <path transform="translate(256 256) scale({scale:.5})" fill="{INK}" d="{}"/>
</svg>
"#,
        blot_path("duragon")
    )
}

fn raster(tree: &usvg::Tree, px: u32) -> Vec<u8> {
    let mut pixmap = tiny_skia::Pixmap::new(px, px).expect("pixmap");
    let k = px as f32 / 512.0;
    resvg::render(tree, tiny_skia::Transform::from_scale(k, k), &mut pixmap.as_mut());
    let mut rgba = Vec::with_capacity((px * px * 4) as usize);
    for p in pixmap.pixels() {
        let c = p.demultiply();
        rgba.extend([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    let img = RgbaImage::from_raw(px, px, rgba).expect("rgba");
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(img.as_raw(), px, px, image::ExtendedColorType::Rgba8).expect("png");
    png
}

fn ico(entries: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0, 0, 1, 0];
    out.extend((entries.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * entries.len() as u32;
    for (px, png) in entries {
        out.extend([if *px >= 256 { 0 } else { *px as u8 }, if *px >= 256 { 0 } else { *px as u8 }, 0, 0, 1, 0, 32, 0]);
        out.extend((png.len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in entries {
        out.extend(png);
    }
    out
}

fn icns(entries: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let total = 8 + entries.iter().map(|(_, png)| 8 + png.len()).sum::<usize>();
    let mut out = b"icns".to_vec();
    out.extend((total as u32).to_be_bytes());
    for (kind, png) in entries {
        out.extend(*kind);
        out.extend((8 + png.len() as u32).to_be_bytes());
        out.extend(png);
    }
    out
}

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "packaging/icons".into()));
    std::fs::create_dir_all(&dir).expect("out dir");
    let svg = icon_svg();
    std::fs::write(dir.join("icon.svg"), &svg).expect("icon.svg");
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).expect("parse svg");
    let write = |name: &str, bytes: &[u8]| std::fs::write(dir.join(name), bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
    for (name, px) in [("32x32.png", 32), ("128x128.png", 128), ("128x128@2x.png", 256), ("icon.png", 512)] {
        write(name, &raster(&tree, px));
    }
    write("icon.ico", &ico(&[16, 24, 32, 48, 64, 256].map(|px| (px, raster(&tree, px)))));
    write("icon.icns", &icns(&[(b"ic07", raster(&tree, 128)), (b"ic08", raster(&tree, 256)), (b"ic09", raster(&tree, 512)), (b"ic10", raster(&tree, 1024))]));
}
