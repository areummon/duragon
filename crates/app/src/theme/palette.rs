//! The raw palette (greene.sh light & dark tokens). Nothing outside `theme` imports it: views read roles.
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

pub const LIGHT_PAPER: Rgba = hex(0xffffff);
pub const LIGHT_SHELF: Rgba = hex(0xf7f7f5);
pub const LIGHT_CODE: Rgba = hex(0xf7f7f5);
pub const LIGHT_RULE: Rgba = hex(0xd8d5cd);
pub const LIGHT_FAINT: Rgba = hex(0x6b6a66);
pub const LIGHT_GRAPHITE: Rgba = hex(0x3a3a38);
pub const LIGHT_INK: Rgba = hex(0x000000);
pub const SAND_650: Rgba = hex(0x858179);

pub const DARK_PAPER: Rgba = hex(0x171717);
pub const DARK_SHELF: Rgba = hex(0x222222);
pub const DARK_CODE: Rgba = hex(0x292929);
pub const DARK_RULE: Rgba = hex(0x4b4b4b);
pub const DARK_FAINT: Rgba = hex(0x86847d);
pub const DARK_GRAPHITE: Rgba = hex(0xb5b3ac);
pub const DARK_INK: Rgba = hex(0xe8e6df);
pub const INK_700: Rgba = hex(0x9a968e);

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

pub const BLACK_A14: Rgba = hexa(0x0000000e);
pub const BLACK_A31: Rgba = hexa(0x0000001f);
pub const BLACK_A77: Rgba = hexa(0x0000004d);
pub const BLACK_A82: Rgba = hexa(0x00000052);
pub const BLACK_A115: Rgba = hexa(0x00000073);
pub const BLACK_A153: Rgba = hexa(0x00000099);
pub const WHITE_A38: Rgba = hexa(0xffffff26);
pub const DARK_INK_A20: Rgba = hexa(0xe8e6df14);
pub const DARK_INK_A87: Rgba = hexa(0xe8e6df57);
pub const SAND_1000_A10: Rgba = hexa(0x1d1c1a0a);
pub const SAND_1000_A18: Rgba = hexa(0x1d1c1a12);
pub const SAND_1000_A31: Rgba = hexa(0x1d1c1a1f);
pub const SAND_1000_A41: Rgba = hexa(0x1d1c1a29);
pub const SAND_1000_A51: Rgba = hexa(0x1d1c1a33);

/// `--ink-sepia`, the same in both themes.
pub const INK_SEPIA: Rgba = hex(0xb08a5a);
