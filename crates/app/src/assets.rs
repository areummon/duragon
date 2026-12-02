//! Embedded Lucide SVG icons and Duragon's `AssetSource`.
//!
//! Every icon the kit or app draws lives under `assets/icons/lucide/` at its primary spec stroke width
//! (1.5–1.8, matching `lucide-svelte` 1.0.1 in `src/`). Call sites needing an alternate stroke width for
//! the same glyph request it via [`Icon::svg_with_stroke`] or `icons/<slug>@<stroke>.svg`.
use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

/// Stroke widths used across Duragon's Lucide icons (spec section 1 & Svelte components).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Stroke {
    W15,
    W16,
    W17,
    W18,
}

impl Stroke {
    pub const ALL: &'static [Stroke] = &[Stroke::W15, Stroke::W16, Stroke::W17, Stroke::W18];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::W15 => "1.5",
            Self::W16 => "1.6",
            Self::W17 => "1.7",
            Self::W18 => "1.8",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "1.5" => Some(Self::W15),
            "1.6" => Some(Self::W16),
            "1.7" => Some(Self::W17),
            "1.8" => Some(Self::W18),
            _ => None,
        }
    }
}

macro_rules! define_icons {
    ($(($variant:ident, $slug:literal, $stroke:ident)),* $(,)?) => {
        /// Every Lucide icon referenced by the kit or the Svelte app.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub enum Icon {
            $($variant,)*
        }

        impl Icon {
            pub const ALL: &'static [Icon] = &[$(Icon::$variant,)*];

            pub const fn slug(self) -> &'static str {
                match self {
                    $(Self::$variant => $slug,)*
                }
            }

            pub const fn default_stroke(self) -> Stroke {
                match self {
                    $(Self::$variant => Stroke::$stroke,)*
                }
            }

            /// Asset path for the icon at its default spec stroke width (`icons/<slug>.svg`).
            pub const fn asset_path(self) -> &'static str {
                match self {
                    $(Self::$variant => concat!("icons/", $slug, ".svg"),)*
                }
            }

            /// Embedded SVG bytes at [`Self::default_stroke`].
            pub const fn svg_bytes(self) -> &'static [u8] {
                match self {
                    $(Self::$variant => include_bytes!(concat!("../assets/icons/lucide/", $slug, ".svg")),)*
                }
            }

            pub fn from_slug(slug: &str) -> Option<Self> {
                match slug {
                    $($slug => Some(Self::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

define_icons![
    (ArrowUp, "arrow-up", W18),
    (Bold, "bold", W15),
    (Check, "check", W16),
    (ChevronDown, "chevron-down", W17),
    (ChevronLeft, "chevron-left", W16),
    (ChevronRight, "chevron-right", W16),
    (ChevronUp, "chevron-up", W16),
    (CircleHelp, "circle-help", W16),
    (Code, "code", W15),
    (Copy, "copy", W15),
    (Download, "download", W15),
    (Ellipsis, "ellipsis", W16),
    (ExternalLink, "external-link", W17),
    (EyeOff, "eye-off", W15),
    (FileText, "file-text", W15),
    (Folder, "folder", W15),
    (FolderOutput, "folder-output", W15),
    (FolderPlus, "folder-plus", W15),
    (Globe, "globe", W15),
    (Heading1, "heading-1", W15),
    (Heading2, "heading-2", W15),
    (Heading3, "heading-3", W15),
    (Heading4, "heading-4", W15),
    (History, "history", W15),
    (Italic, "italic", W15),
    (KeyRound, "key-round", W15),
    (Keyboard, "keyboard", W16),
    (Library, "library", W15),
    (Lightbulb, "lightbulb", W15),
    (List, "list", W15),
    (ListOrdered, "list-ordered", W15),
    (Maximize2, "maximize-2", W16),
    (Menu, "menu", W16),
    (MessageCircle, "message-circle", W15),
    (Minus, "minus", W15),
    (Palette, "palette", W16),
    (Pause, "pause", W18),
    (Pencil, "pencil", W15),
    (Pin, "pin", W15),
    (Play, "play", W18),
    (Plus, "plus", W15),
    (Quote, "quote", W15),
    (RotateCcw, "rotate-ccw", W16),
    (Search, "search", W15),
    (Send, "send", W16),
    (Settings, "settings", W15),
    (Share, "share", W15),
    (Sliders, "sliders", W15),
    (SlidersHorizontal, "sliders-horizontal", W16),
    (SquareCode, "square-code", W15),
    (Strikethrough, "strikethrough", W15),
    (TextQuote, "text-quote", W15),
    (Trash2, "trash-2", W15),
    (Type, "type", W15),
    (Underline, "underline", W15),
    (Upload, "upload", W15),
    (User, "user", W16),
    (Users, "users", W15),
    (Volume2, "volume-2", W15),
    (X, "x", W15),
];

impl Icon {
    /// Asset path for `self` at a specific `stroke`.
    pub fn asset_path_with_stroke(self, stroke: Stroke) -> String {
        if stroke == self.default_stroke() {
            self.asset_path().to_string()
        } else {
            format!("icons/{}@{}.svg", self.slug(), stroke.as_str())
        }
    }

    /// SVG bytes at `stroke`. Zero-copy when `stroke == self.default_stroke()`.
    pub fn svg_with_stroke(self, stroke: Stroke) -> Cow<'static, [u8]> {
        let base = self.svg_bytes();
        if stroke == self.default_stroke() {
            return Cow::Borrowed(base);
        }
        let text = std::str::from_utf8(base).expect("embedded Lucide SVG is UTF-8");
        let needle = format!("stroke-width=\"{}\"", self.default_stroke().as_str());
        let replacement = format!("stroke-width=\"{}\"", stroke.as_str());
        debug_assert!(text.contains(&needle), "missing {needle} in {}", self.asset_path());
        Cow::Owned(text.replacen(&needle, &replacement, 1).into_bytes())
    }
}

/// Duragon's embedded asset source for `gpui_kit::application().with_assets(Assets)`.
///
/// Serves Duragon's spec-stroke Lucide icons first, then chains `gpui_kit::assets::Assets`
/// so live windows and the headless harness share one consistent asset catalog (P3c F2).
#[derive(Clone, Copy, Debug, Default)]
pub struct Assets;

impl Assets {
    fn load_duragon(path: &str) -> Option<Cow<'static, [u8]>> {
        let rest = path.strip_prefix("icons/")?.strip_suffix(".svg")?;
        if rest == "more-horizontal" {
            return Some(Icon::Ellipsis.svg_with_stroke(Stroke::W15));
        }
        if let Some((slug, stroke_str)) = rest.split_once('@') {
            if let (Some(icon), Some(stroke)) = (Icon::from_slug(slug), Stroke::parse(stroke_str)) {
                return Some(icon.svg_with_stroke(stroke));
            }
            return None;
        }
        Icon::from_slug(rest).map(|icon| Cow::Borrowed(icon.svg_bytes()))
    }
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = Self::load_duragon(path) {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut seen = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        for p in Icon::ALL.iter().map(|i| i.asset_path()).filter(|p| p.starts_with(path)) {
            if seen.insert(p.to_string()) {
                out.push(SharedString::from(p));
            }
        }
        for p in gpui_kit::assets::Assets.list(path)? {
            if seen.insert(p.to_string()) {
                out.push(p);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::*;

    #[test]
    fn every_icon_is_embedded_and_parses_at_every_stroke() {
        let opts = resvg::usvg::Options::default();
        for &icon in Icon::ALL {
            let loaded = Assets.load(icon.asset_path()).expect("load").unwrap_or_else(|| panic!("{} missing from Assets", icon.asset_path()));
            assert_eq!(&*loaded, icon.svg_bytes());
            let expected_attr = format!("stroke-width=\"{}\"", icon.default_stroke().as_str());
            let text = std::str::from_utf8(&loaded).expect("utf-8");
            assert!(text.contains(&expected_attr), "{} missing {expected_attr}", icon.asset_path());

            for &stroke in Stroke::ALL {
                let path = icon.asset_path_with_stroke(stroke);
                let bytes = Assets.load(&path).expect("load").unwrap_or_else(|| panic!("{path} missing from Assets"));
                assert_eq!(&*bytes, &*icon.svg_with_stroke(stroke));
                let s = std::str::from_utf8(&bytes).expect("utf-8");
                let attr = format!("stroke-width=\"{}\"", stroke.as_str());
                assert!(s.contains(&attr), "{path} missing {attr}");
                resvg::usvg::Tree::from_data(&bytes, &opts).unwrap_or_else(|e| panic!("{path} failed usvg parse: {e}"));
            }
        }
        assert!(matches!(Assets.load("icons/more-horizontal.svg"), Ok(Some(_))));
        assert!(Assets.list("icons/").expect("list").len() >= Icon::ALL.len());
        // Chained fallback: an icon only in gpui-kit's catalog still resolves through Assets.
        let kit_list = gpui_kit::assets::Assets.list("icons/").expect("kit list");
        if let Some(kit_only) = kit_list.iter().find(|p| Assets::load_duragon(p.as_ref()).is_none()) {
            let kit_bytes = gpui_kit::assets::Assets.load(kit_only.as_ref()).expect("kit load").expect("kit asset");
            let ours = Assets.load(kit_only.as_ref()).expect("chained load").expect("fallback asset");
            assert_eq!(&*ours, &*kit_bytes);
        }
    }

    #[test]
    fn icon_enum_matches_svg_files_on_disk() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/icons/lucide");
        let on_disk: BTreeSet<String> = std::fs::read_dir(&dir)
            .expect("read assets/icons/lucide")
            .filter_map(|e| {
                let name = e.ok()?.file_name().into_string().ok()?;
                name.strip_suffix(".svg").map(str::to_string)
            })
            .collect();
        let in_enum: BTreeSet<String> = Icon::ALL.iter().map(|i| i.slug().to_string()).collect();
        assert_eq!(on_disk, in_enum, "assets/icons/lucide/*.svg and Icon::ALL must match");
        assert!(Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/icons/LICENSE").is_file(), "Lucide LICENSE must be shipped");
    }

    #[test]
    fn kit_icons_have_spec_stroke_widths() {
        assert_eq!(Icon::Check.default_stroke(), Stroke::W16);
        assert_eq!(Icon::X.default_stroke(), Stroke::W15);
        assert_eq!(Icon::ChevronDown.default_stroke(), Stroke::W17);
        assert_eq!(Icon::FileText.default_stroke(), Stroke::W15);
        assert_eq!(Icon::Plus.default_stroke(), Stroke::W15);
    }
}
