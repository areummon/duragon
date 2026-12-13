//! The bundled font families as static TTFs. gpui's Linux text system never sets variable font axes, so each weight is
//! its own file (`assets/fonts/make_fonts.py`).
use std::borrow::Cow;

use gpui_kit::App;

pub const SANS: &str = "Alegreya";
pub const SERIF: &str = "Alegreya";
pub const SMALL_CAPS: &str = "Alegreya SC";
pub const MONO: &str = "Courier Prime";

pub fn mono() -> &'static str {
    MONO
}

macro_rules! fonts {
    ($($file:literal),+ $(,)?) => {
        /// The file stems in `assets/fonts/static`, as `make_fonts.py` names them.
        pub const NAMES: &[&str] = &[$($file),+];
        pub const FILES: &[&[u8]] = &[$(include_bytes!(concat!("../assets/fonts/static/", $file, ".ttf")).as_slice()),+];
    };
}

fonts![
    "alegreya-400-normal", "alegreya-400-italic",
    "alegreya-450-normal", "alegreya-450-italic",
    "alegreya-500-normal", "alegreya-500-italic",
    "alegreya-600-normal", "alegreya-600-italic",
    "alegreya-700-normal", "alegreya-700-italic",
    "alegreya-800-normal", "alegreya-800-italic",
    "alegreya-sc-400-normal", "alegreya-sc-500-normal",
    "courier-prime-400-normal", "courier-prime-400-italic",
    "courier-prime-700-normal", "courier-prime-700-italic",
];

pub fn register(cx: &App) -> anyhow::Result<()> {
    let ts = cx.text_system();
    ts.add_fonts(FILES.iter().map(|f| Cow::Borrowed(*f)).collect())?;
    Ok(())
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
        assert_eq!(
            super::NAMES.len(),
            18,
            "Alegreya (6 weights x 2 styles) + Alegreya SC (2 weights) + Courier Prime (2 weights x 2 styles)"
        );
    }

    #[cfg(feature = "test-support")]
    #[test]
    fn bold_700_resolves_distinctly_from_semibold_600_for_alegreya() {
        use gpui_kit::{px, Font, FontFeatures, FontStyle, FontWeight};

        let mut cx = crate::verify::harness::bare();
        cx.update(|cx| {
            let ts = cx.text_system();
            for style in [FontStyle::Normal, FontStyle::Italic] {
                let f600 = Font {
                    family: super::SERIF.into(),
                    features: FontFeatures::default(),
                    fallbacks: None,
                    weight: FontWeight(600.0),
                    style,
                };
                let f700 = Font {
                    family: super::SERIF.into(),
                    features: FontFeatures::default(),
                    fallbacks: None,
                    weight: FontWeight(700.0),
                    style,
                };
                let id600 = ts.resolve_font(&f600);
                let id700 = ts.resolve_font(&f700);
                assert_ne!(id600, id700, "Alegreya {style:?}: weight 700 must resolve to its own static face, not 600");
                let phrase = "Bold words in a sentence";
                let width = |id| phrase.chars().map(|c| f32::from(ts.advance(id, px(16.0), c).unwrap().width)).sum::<f32>();
                let w600 = width(id600);
                let w700 = width(id700);
                assert!(w700 > w600, "Alegreya {style:?}: 700 should be wider than 600 on prose (w600={w600}, w700={w700})");
            }
            assert_eq!(super::mono(), super::MONO);
        });
    }
}
