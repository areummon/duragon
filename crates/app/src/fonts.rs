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
        /// The file stems in `assets/fonts/static`, as `make_fonts.py` names them.
        pub const NAMES: &[&str] = &[$($file),+];
        pub const FILES: &[&[u8]] = &[$(include_bytes!(concat!("../assets/fonts/static/", $file, ".ttf")).as_slice()),+];
    };
}

fonts![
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    /// `make_fonts.py` writes the directory and `NAMES` embeds it: a font added to one and not the other fails here.
    #[test]
    fn the_embedded_files_are_the_files_the_script_wrote() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/fonts/static");
        let on_disk: BTreeSet<String> = std::fs::read_dir(dir)
            .expect("static fonts")
            .map(|e| e.expect("entry").path().file_stem().expect("stem").to_string_lossy().into_owned())
            .collect();
        let embedded: BTreeSet<String> = super::NAMES.iter().map(|n| n.to_string()).collect();
        assert_eq!(on_disk, embedded);
        assert_eq!(super::FILES.len(), super::NAMES.len());
    }
}
