//! Duragon's custom SVG cursors (`src/styles/ui.css:55,58`), rasterised at 1× and 2× via `resvg`
//! and registered with GPUI once at boot.
use std::sync::Arc;

use gpui_kit::{App, CursorStyle, CursorVariant};

/// Custom cursor ID for Duragon's hand/pointer cursor (`ui.css:58`, hotspot 9, 3).
pub const HAND_ID: u16 = 1;

/// Custom cursor ID for Duragon's column-resize cursor (`ui.css:55`, hotspot 12, 12).
pub const COL_RESIZE_ID: u16 = 2;

const COL_RESIZE_SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24'><path d='M11 4h2v16h-2zM2 12l5-5v3.5h3v3H7V17zM22 12l-5-5v3.5h-3v3h3V17z' fill='#111' stroke='#fff' stroke-width='1.2' stroke-linejoin='round' paint-order='stroke'/></svg>";
const HAND_SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24'><path d='M9.5 2.5c.8 0 1.5.7 1.5 1.5v6.2l.6-.1c.9-.1 1.6.5 1.7 1.3l.1.3.4-.1c.9-.1 1.6.4 1.8 1.2l.1.4.4-.1c.9-.1 1.6.5 1.7 1.4V17c0 2.8-2.2 5-5 5h-1.6c-1.6 0-3-.7-4-1.9L4.3 16c-.6-.7-.5-1.7.2-2.2.7-.5 1.6-.4 2.1.2L8 15.6V4c0-.8.7-1.5 1.5-1.5z' fill='#111' stroke='#fff' stroke-width='1.2' stroke-linejoin='round' paint-order='stroke'/></svg>";

fn rasterise(svg: &str, scale: u32) -> image::RgbaImage {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default()).expect("valid cursor svg");
    let side = 24 * scale;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(side, side).expect("cursor pixmap");
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale as f32, scale as f32),
        &mut pixmap.as_mut(),
    );
    let mut out = image::RgbaImage::new(side, side);
    for (dst, px) in out.pixels_mut().zip(pixmap.pixels()) {
        // tiny-skia stores premultiplied RGBA; GPUI's cursor API expects straight alpha.
        let c = px.demultiply();
        dst.0 = [c.red(), c.green(), c.blue(), c.alpha()];
    }
    out
}

fn register_one(cx: &App, id: u16, svg: &str, hotspot: (u32, u32)) {
    let variants = [1u32, 2]
        .into_iter()
        .map(|scale| CursorVariant {
            scale,
            image: Arc::new(rasterise(svg, scale)),
            hotspot: (hotspot.0 * scale, hotspot.1 * scale),
        })
        .collect();
    cx.register_cursor(id, variants);
}

/// Registers Duragon's custom hand and column-resize cursors at 1× and 2× scales.
pub fn register(cx: &App) {
    register_one(cx, HAND_ID, HAND_SVG, (9, 3));
    register_one(cx, COL_RESIZE_ID, COL_RESIZE_SVG, (12, 12));
}

/// Custom hand/pointer cursor (`ui.css:58`).
pub const fn hand() -> CursorStyle {
    CursorStyle::Custom(HAND_ID)
}

/// Custom column-resize cursor (`ui.css:55`).
pub const fn col_resize() -> CursorStyle {
    CursorStyle::Custom(COL_RESIZE_ID)
}

/// Text I-beam cursor.
pub const fn text() -> CursorStyle {
    CursorStyle::IBeam
}

/// Default arrow cursor.
pub const fn default() -> CursorStyle {
    CursorStyle::Arrow
}

/// Not-allowed cursor for disabled controls.
pub const fn not_allowed() -> CursorStyle {
    CursorStyle::OperationNotAllowed
}
