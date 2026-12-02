//! The two families, as static instances. gpui's Linux text system never sets variable font axes, so each weight is
//! its own file (`assets/fonts/make_fonts.py`).
use std::borrow::Cow;
use std::sync::OnceLock;

use gpui_kit::{App, TextSystem};

pub const SANS: &str = "Instrument Sans";
pub const SERIF: &str = "Newsreader";
/// Fallback when `register` has not run (pure unit tests).
#[cfg(target_os = "macos")]
pub const MONO: &str = "Menlo";
#[cfg(target_os = "windows")]
pub const MONO: &str = "Consolas";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const MONO: &str = "DejaVu Sans Mono";

static RESOLVED_MONO: OnceLock<&'static str> = OnceLock::new();

pub fn mono() -> &'static str {
    RESOLVED_MONO.get().copied().unwrap_or(MONO)
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn is_direct_font(ts: &TextSystem, family: &str) -> bool {
    let font = gpui_kit::font(family.to_string());
    let id = ts.resolve_font(&font);
    ts.get_font_for_id(id).is_some_and(|f| f.family == family)
}

/// Queries fontconfig for `monospace`, matching WebKitGTK's resolution on Linux.
#[cfg(target_os = "linux")]
pub(crate) fn fontconfig_monospace() -> Option<String> {
    let out = std::process::Command::new("fc-match")
        .args(["--format=%{family[0]}", "monospace"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let name = String::from_utf8(out.stdout).ok()?;
    let trimmed = name.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Resolves monospace per platform as WebKit does, without bundling a font:
/// - Linux: fontconfig `monospace`, falling back to installed monospace families.
/// - macOS: system monospaced UI font (SF Mono via `.AppleSystemUIFontMonospaced`), then Menlo.
/// - Windows: system monospace (`Consolas`), then `JetBrains Mono` / `Courier New`.
fn resolve_mono(ts: &TextSystem) -> &'static str {
    #[cfg(target_os = "linux")]
    {
        if let Some(fc) = fontconfig_monospace() {
            if is_direct_font(ts, &fc) {
                return Box::leak(fc.into_boxed_str());
            }
        }
        let available = ts.all_font_names();
        for &candidate in &[
            "DejaVu Sans Mono",
            "Liberation Mono",
            "Noto Sans Mono",
            "Ubuntu Mono",
            "JetBrains Mono",
            "Fira Code",
            "Courier New",
        ] {
            if available.iter().any(|a| a == candidate) {
                return candidate;
            }
        }
        MONO
    }

    #[cfg(target_os = "macos")]
    {
        for &candidate in &[
            ".AppleSystemUIFontMonospaced",
            ".SF NS Mono",
            "SF Mono",
            "JetBrains Mono",
            "Menlo",
            "Consolas",
        ] {
            if is_direct_font(ts, candidate) {
                return candidate;
            }
        }
        MONO
    }

    #[cfg(target_os = "windows")]
    {
        let available = ts.all_font_names();
        for &candidate in &["Consolas", "JetBrains Mono", "Cascadia Mono", "Courier New"] {
            if available.iter().any(|a| a == candidate) || is_direct_font(ts, candidate) {
                return candidate;
            }
        }
        MONO
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let available = ts.all_font_names();
        for &candidate in &["DejaVu Sans Mono", "Liberation Mono", "Courier New"] {
            if available.iter().any(|a| a == candidate) {
                return candidate;
            }
        }
        MONO
    }
}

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
    "instrument-sans-700-normal", "instrument-sans-700-italic",
    "newsreader-400-normal", "newsreader-400-italic",
    "newsreader-420-normal", "newsreader-420-italic",
    "newsreader-500-normal", "newsreader-500-italic",
    "newsreader-600-normal", "newsreader-600-italic",
    "newsreader-700-normal", "newsreader-700-italic",
];

pub fn register(cx: &App) -> anyhow::Result<()> {
    let ts = cx.text_system();
    ts.add_fonts(FILES.iter().map(|f| Cow::Borrowed(*f)).collect())?;
    let _ = RESOLVED_MONO.get_or_init(|| resolve_mono(ts));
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
        assert_eq!(super::NAMES.len(), 20, "five weights (400, 420, 500, 600, 700) x 2 styles x 2 families");
    }

    #[cfg(feature = "test-support")]
    #[test]
    fn bold_700_resolves_distinctly_from_semibold_600_for_both_families_and_styles() {
        use gpui_kit::{px, Font, FontFeatures, FontStyle, FontWeight};

        let mut cx = crate::verify::harness::bare();
        cx.update(|cx| {
            let ts = cx.text_system();
            for family in [super::SANS, super::SERIF] {
                for style in [FontStyle::Normal, FontStyle::Italic] {
                    let f600 = Font {
                        family: family.into(),
                        features: FontFeatures::default(),
                        fallbacks: None,
                        weight: FontWeight(600.0),
                        style,
                    };
                    let f700 = Font {
                        family: family.into(),
                        features: FontFeatures::default(),
                        fallbacks: None,
                        weight: FontWeight(700.0),
                        style,
                    };
                    let id600 = ts.resolve_font(&f600);
                    let id700 = ts.resolve_font(&f700);
                    assert_ne!(id600, id700, "{family} {style:?}: weight 700 must resolve to its own static face, not 600");
                    let phrase = "Bold words in a sentence";
                    let width = |id| phrase.chars().map(|c| f32::from(ts.advance(id, px(16.0), c).unwrap().width)).sum::<f32>();
                    let w600 = width(id600);
                    let w700 = width(id700);
                    assert!(w700 > w600, "{family} {style:?}: 700 should be wider than 600 on prose (w600={w600}, w700={w700})");
                }
            }
            #[cfg(target_os = "linux")]
            if let Some(fc) = super::fontconfig_monospace() {
                assert_eq!(super::mono(), fc, "Linux monospace must match fontconfig `monospace`");
            }
        });
    }
}
