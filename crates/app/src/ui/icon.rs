//! Typed Lucide icons rendered through gpui's `svg()` element.
use gpui_kit::*;

pub use crate::assets::{Icon, Stroke};

/// Renders `icon` at `size` with its primary spec stroke width via gpui's `svg()` path.
///
/// Feeds embedded SVG bytes directly (`svg().data`) so both live windows and the headless harness
/// render Duragon's spec-stroke SVGs without relying on gpui-kit-assets' stroke-2 bundle.
pub fn icon(icon: Icon, size: Rems) -> Svg {
    icon_with_stroke(icon, size, icon.default_stroke())
}

/// Renders `icon` at `size` with an explicit spec stroke width.
pub fn icon_with_stroke(icon: Icon, size: Rems, stroke: Stroke) -> Svg {
    let bytes = icon.svg_with_stroke(stroke);
    svg().data(&bytes).size(size).flex_none()
}
