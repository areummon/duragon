//! Colour arithmetic as CSS does it: `color-mix(in srgb, ...)` and source-over compositing.
use gpui_kit::Rgba;

pub fn with_alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a, ..c }
}

/// `color-mix(in srgb, a p%, b)`: premultiplied interpolation, so a transparent `b` leaves `a`'s colour at alpha `p`.
pub fn mix(a: Rgba, p: f32, b: Rgba) -> Rgba {
    let (wa, wb) = (p * a.a, (1.0 - p) * b.a);
    let alpha = wa + wb;
    if alpha == 0.0 {
        return Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
    }
    let ch = |x: f32, y: f32| (x * wa + y * wb) / alpha;
    Rgba { r: ch(a.r, b.r), g: ch(a.g, b.g), b: ch(a.b, b.b), a: alpha }
}

pub const TRANSPARENT: Rgba = Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };

/// `color-mix(in srgb, c p%, transparent)`.
pub fn fade(c: Rgba, p: f32) -> Rgba {
    mix(c, p, TRANSPARENT)
}

/// `top` painted over an opaque `bottom`.
pub fn over(top: Rgba, bottom: Rgba) -> Rgba {
    let ch = |t: f32, b: f32| t * top.a + b * (1.0 - top.a);
    Rgba { r: ch(top.r, bottom.r), g: ch(top.g, bottom.g), b: ch(top.b, bottom.b), a: 1.0 }
}

/// `#rrggbb` of the colour as it stands (alpha ignored).
pub fn to_hex(c: Rgba) -> String {
    let b = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
}

/// `r`, `g`, `b` as 0..=255 channels.
pub fn channels(c: Rgba) -> [u8; 3] {
    [c.r, c.g, c.b].map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8)
}
