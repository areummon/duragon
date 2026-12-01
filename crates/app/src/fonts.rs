//! The two families, as static instances. gpui's Linux text system never sets variable font axes, so each weight is
//! its own file (`assets/fonts/make_fonts.py`).
use std::borrow::Cow;

use gpui_kit::App;

pub const SANS: &str = "Instrument Sans";
pub const SERIF: &str = "Newsreader";
/// The note's monospace. The spec names a platform stack, so this is the generic family.
pub const MONO: &str = "monospace";

macro_rules! fonts {
    ($($file:literal),+ $(,)?) => {
        &[$(include_bytes!(concat!("../assets/fonts/static/", $file, ".ttf")).as_slice()),+]
    };
}

pub const FILES: &[&[u8]] = fonts![
    "instrument-sans-400-normal", "instrument-sans-400-italic",
    "instrument-sans-420-normal", "instrument-sans-420-italic",
    "instrument-sans-500-normal", "instrument-sans-500-italic",
    "instrument-sans-600-normal", "instrument-sans-600-italic",
    "newsreader-400-normal", "newsreader-400-italic",
    "newsreader-420-normal", "newsreader-420-italic",
    "newsreader-500-normal", "newsreader-500-italic",
    "newsreader-600-normal", "newsreader-600-italic",
];

pub fn register(cx: &App) -> anyhow::Result<()> {
    cx.text_system().add_fonts(FILES.iter().map(|f| Cow::Borrowed(*f)).collect())
}
