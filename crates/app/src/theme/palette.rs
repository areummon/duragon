//! The raw palette, spec 1.2. Nothing outside `theme` imports it: views read roles.
use gpui_kit::Rgba;

pub const fn hex(rgb: u32) -> Rgba {
    Rgba { r: ((rgb >> 16) & 0xff) as f32 / 255.0, g: ((rgb >> 8) & 0xff) as f32 / 255.0, b: (rgb & 0xff) as f32 / 255.0, a: 1.0 }
}

/// `#rrggbbaa`.
pub const fn hexa(rgba: u32) -> Rgba {
    Rgba {
        r: ((rgba >> 24) & 0xff) as f32 / 255.0,
        g: ((rgba >> 16) & 0xff) as f32 / 255.0,
        b: ((rgba >> 8) & 0xff) as f32 / 255.0,
        a: (rgba & 0xff) as f32 / 255.0,
    }
}

pub const SAND_50: Rgba = hex(0xf8f7f4);
pub const SAND_100: Rgba = hex(0xf1f0ec);
pub const SAND_200: Rgba = hex(0xebe9e3);
pub const SAND_300: Rgba = hex(0xdedbd4);
pub const SAND_600: Rgba = hex(0x8e8a83);
pub const SAND_650: Rgba = hex(0x858179);
pub const SAND_800: Rgba = hex(0x5c5953);
pub const SAND_900: Rgba = hex(0x2a2824);
pub const SAND_1000: Rgba = hex(0x1d1c1a);

pub const INK_50: Rgba = hex(0x151514);
pub const INK_100: Rgba = hex(0x1a1a19);
pub const INK_300: Rgba = hex(0x33322f);
pub const INK_600: Rgba = hex(0x7a776f);
pub const INK_700: Rgba = hex(0x9a968e);
pub const INK_800: Rgba = hex(0xa9a69e);
pub const INK_900: Rgba = hex(0xe9e7e2);
pub const INK_1000: Rgba = hex(0xebe8e2);

pub const GOLD_600: Rgba = hex(0xd99a1e);
pub const GOLD_400: Rgba = hex(0xf2b84b);
pub const BROWN_600: Rgba = hex(0x8a5a3b);
pub const BROWN_400: Rgba = hex(0xc4976f);
pub const RED_600: Rgba = hex(0xb23b33);
pub const RED_400: Rgba = hex(0xe8796e);
pub const ORANGE_600: Rgba = hex(0xb5621f);
pub const ORANGE_400: Rgba = hex(0xe59b5b);
pub const GREEN_600: Rgba = hex(0x47763d);
pub const GREEN_400: Rgba = hex(0x8fc183);
pub const BLUE_600: Rgba = hex(0x33689c);
pub const BLUE_400: Rgba = hex(0x84afe3);
pub const PURPLE_600: Rgba = hex(0x774f9c);
pub const PURPLE_400: Rgba = hex(0xbc98e4);

pub const ROSE_700: Rgba = hex(0x8a3a5e);
pub const ROSE_300: Rgba = hex(0xe0a2c0);
pub const MOSS_700: Rgba = hex(0x3f6b4c);
pub const MOSS_300: Rgba = hex(0xa3cdab);
pub const AMBER_700: Rgba = hex(0x9a5418);
pub const AMBER_300: Rgba = hex(0xe8b27c);
pub const NAVY_700: Rgba = hex(0x2f5687);
pub const NAVY_300: Rgba = hex(0xa6c6ea);
pub const OLIVE_700: Rgba = hex(0x74602a);
pub const OLIVE_300: Rgba = hex(0xd8c68e);
pub const VIOLET_700: Rgba = hex(0x6a4a8e);
pub const VIOLET_300: Rgba = hex(0xc9b0e8);

pub const BLACK_A115: Rgba = hexa(0x00000073);
pub const BLACK_A153: Rgba = hexa(0x00000099);
pub const WHITE_A18: Rgba = hexa(0xffffff12);
pub const BLACK_A31: Rgba = hexa(0x0000001f);
pub const BLACK_A77: Rgba = hexa(0x0000004d);
pub const INK_900_A20: Rgba = hexa(0xe9e7e214);
pub const INK_900_A87: Rgba = hexa(0xe9e7e257);
pub const SAND_1000_A10: Rgba = hexa(0x1d1c1a0a);
pub const SAND_1000_A14: Rgba = hexa(0x1d1c1a0e);
pub const SAND_1000_A18: Rgba = hexa(0x1d1c1a12);
pub const SAND_1000_A31: Rgba = hexa(0x1d1c1a1f);
pub const SAND_1000_A41: Rgba = hexa(0x1d1c1a29);
pub const SAND_1000_A51: Rgba = hexa(0x1d1c1a33);
pub const SAND_1000_A82: Rgba = hexa(0x1d1c1a52);

/// `--ink-sepia`, the same in both themes.
pub const INK_SEPIA: Rgba = hex(0xb08a5a);
