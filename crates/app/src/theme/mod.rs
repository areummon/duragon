//! The theme as typed data every view reads: the palette (spec 1.2), the roles (1.3) and the colours derived from
//! them (1.4), light and dark. `Theme::resolve` is pure. `theme(cx)` is the one accessor.
//!
//! A light/dark switch is master's `showTheme` (settings.svelte.ts): the first frame that paints the new theme snaps
//! transitions (`data-switching`), and the window cross-fades from a picture of the old frame (`views::workspace`).
mod color;
pub mod kit;
mod palette;

use std::sync::Arc;

use duragon_core::model::{Appearance, InkColour, Lettering, Settings, TextSize};
pub use duragon_editor::schema::TextColor;
use gpui_kit::{App, Global, Pixels, Rgba, Window, px};

pub use color::{channels, mix, over, to_hex, with_alpha};
use color::{fade, TRANSPARENT};
use palette::*;

use crate::fonts;

/// Syntax highlight roles (spec 1.3). Comments, quotes and deletions use `faint`, italic.
#[derive(Clone, PartialEq, Debug)]
pub struct Syntax {
    pub keyword: Rgba,
    pub string: Rgba,
    pub number: Rgba,
    pub title: Rgba,
    pub ty: Rgba,
    pub attr: Rgba,
}

#[derive(Clone, PartialEq, Debug)]
struct TextColors {
    gray: Rgba,
    brown: Rgba,
    red: Rgba,
    orange: Rgba,
    green: Rgba,
    blue: Rgba,
    purple: Rgba,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Colors {
    pub paper: Rgba,
    pub shelf: Rgba,
    pub code: Rgba,
    pub ink: Rgba,
    pub graphite: Rgba,
    pub faint: Rgba,
    pub rule: Rgba,
    pub riddle: Rgba,
    pub riddle_wash: Rgba,
    pub riddle_line: Rgba,
    pub bulb: Rgba,
    pub veil: Rgba,
    pub veil_soft: Rgba,
    text: TextColors,
    pub syntax: Syntax,
}

impl Colors {
    pub fn text(&self, c: TextColor) -> Rgba {
        match c {
            TextColor::Gray => self.text.gray,
            TextColor::Brown => self.text.brown,
            TextColor::Red => self.text.red,
            TextColor::Orange => self.text.orange,
            TextColor::Green => self.text.green,
            TextColor::Blue => self.text.blue,
            TextColor::Purple => self.text.purple,
        }
    }
}

/// Spec 1.4. Each is a formula over the roles. Semi-transparent ones keep their alpha: paint them over `paper`.
#[derive(Clone, PartialEq, Debug)]
pub struct Derived {
    pub selection: Rgba,
    pub quote_highlight_end: Rgba,
    pub resolved_anchor_active: Rgba,
    pub resolved_anchor_underline: Rgba,
    pub close_hover_border: Rgba,
    pub find_focus_border: Rgba,
    pub job_border: Rgba,
    pub job_border_strong: Rgba,
    pub history_bubble: Rgba,
    pub bulb_highlight: Rgba,
    pub icon_hover: Rgba,
    pub frosted: Rgba,
    pub voice_panel: Rgba,
    pub placeholder: Rgba,
    /// Stops of the thread reply rule, left to right: riddle at 0%, 55% of it (oklab) at 62%, transparent at 100%.
    pub reply_rule: [(Rgba, f32); 3],
    pub ink_word_start: Rgba,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ShadowSpec {
    pub color: Rgba,
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Shadows {
    /// `lift`: cards, popovers, toasts.
    pub lift: Vec<ShadowSpec>,
    /// The sidebar drag ghost.
    pub drag_ghost: Vec<ShadowSpec>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Fonts {
    pub sans: &'static str,
    pub serif: &'static str,
    pub small_caps: &'static str,
    /// The assistant's voice: serif, or sans when the lettering is the notes'.
    pub voice: &'static str,
    pub mono: &'static str,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sizes {
    /// 15 / 16 / 18.
    pub note: Pixels,
    pub page_default: Pixels,
    pub page_min: Pixels,
    pub page_max: Pixels,
    pub top_bar: Pixels,
    pub sidebar: Pixels,
    pub border_thickness: Pixels,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Theme {
    pub dark: bool,
    pub c: Colors,
    pub mix: Derived,
    pub font: Fonts,
    pub size: Sizes,
    pub shadow: Shadows,
    pub reduced_motion: bool,
    /// True from a light/dark switch until the frame after the one that first paints it, so transitions snap.
    pub switching: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ThemeInputs {
    pub appearance: Appearance,
    pub system_dark: bool,
    pub ink: InkColour,
    pub lettering: Lettering,
    pub text_size: TextSize,
}

impl Default for ThemeInputs {
    fn default() -> Self {
        Self {
            appearance: Appearance::System,
            system_dark: false,
            ink: InkColour::Ink,
            lettering: Lettering::Own,
            text_size: TextSize::Default,
        }
    }
}

impl ThemeInputs {
    pub fn dark(&self) -> bool {
        match self.appearance {
            Appearance::Dark => true,
            Appearance::Light => false,
            Appearance::System => self.system_dark,
        }
    }
}

impl Theme {
    pub fn resolve(i: &ThemeInputs, reduced_motion: bool) -> Theme {
        let dark = i.dark();
        let pick = |light: Rgba, dk: Rgba| if dark { dk } else { light };
        let text = TextColors {
            gray: pick(SAND_650, INK_700),
            brown: pick(BROWN_600, BROWN_400),
            red: pick(RED_600, RED_400),
            orange: pick(ORANGE_600, ORANGE_400),
            green: pick(GREEN_600, GREEN_400),
            blue: pick(BLUE_600, BLUE_400),
            purple: pick(PURPLE_600, PURPLE_400),
        };
        let base_riddle = pick(LIGHT_INK, DARK_INK);
        // The ink choice replaces `riddle` (and `riddle-ink`) with the matching text role.
        let riddle = match i.ink {
            InkColour::Ink => base_riddle,
            InkColour::Blue => text.blue,
            InkColour::Green => text.green,
            InkColour::Red => text.red,
            InkColour::Purple => text.purple,
            InkColour::Brown => text.brown,
            InkColour::Orange => text.orange,
        };
        let c = Colors {
            paper: pick(LIGHT_PAPER, DARK_PAPER),
            shelf: pick(LIGHT_SHELF, DARK_SHELF),
            code: pick(LIGHT_CODE, DARK_CODE),
            ink: pick(LIGHT_INK, DARK_INK),
            graphite: pick(LIGHT_GRAPHITE, DARK_GRAPHITE),
            faint: pick(LIGHT_FAINT, DARK_FAINT),
            rule: pick(LIGHT_RULE, DARK_RULE),
            riddle,
            riddle_wash: pick(BLACK_A14, DARK_INK_A20),
            riddle_line: pick(BLACK_A82, DARK_INK_A87),
            bulb: pick(GOLD_600, GOLD_400),
            veil: pick(SAND_1000_A51, BLACK_A115),
            veil_soft: pick(SAND_1000_A31, BLACK_A77),
            text,
            syntax: Syntax {
                keyword: pick(ROSE_700, ROSE_300),
                string: pick(MOSS_700, MOSS_300),
                number: pick(AMBER_700, AMBER_300),
                title: pick(NAVY_700, NAVY_300),
                ty: pick(OLIVE_700, OLIVE_300),
                attr: pick(VIOLET_700, VIOLET_300),
            },
        };
        let mix = Derived::of(&c);
        let shadow = if dark {
            Shadows {
                lift: vec![
                    ShadowSpec { color: WHITE_A38, x: 0.0, y: 0.0, blur: 0.0, spread: 1.0 },
                    ShadowSpec { color: BLACK_A153, x: 0.0, y: 8.0, blur: 20.0, spread: -8.0 },
                ],
                drag_ghost: drag_ghost(c.rule),
            }
        } else {
            Shadows {
                lift: vec![
                    ShadowSpec { color: SAND_1000_A18, x: 0.0, y: 0.0, blur: 0.0, spread: 1.0 },
                    ShadowSpec { color: SAND_1000_A10, x: 0.0, y: 1.0, blur: 1.0, spread: 0.0 },
                    ShadowSpec { color: SAND_1000_A41, x: 0.0, y: 6.0, blur: 16.0, spread: -8.0 },
                ],
                drag_ghost: drag_ghost(c.rule),
            }
        };
        Theme {
            dark,
            c,
            mix,
            font: Fonts {
                sans: fonts::SANS,
                serif: fonts::SERIF,
                small_caps: fonts::SMALL_CAPS,
                voice: if i.lettering == Lettering::Notes { fonts::SANS } else { fonts::SERIF },
                mono: fonts::mono(),
            },
            size: Sizes {
                note: px(match i.text_size {
                    TextSize::Small => 17.0,
                    TextSize::Default => 19.0,
                    TextSize::Large => 21.5,
                }),
                page_default: px(680.0),
                page_min: px(520.0),
                page_max: px(1100.0),
                top_bar: px(72.0),
                sidebar: px(288.0),
                border_thickness: px(1.5),
            },
            shadow,
            reduced_motion,
            switching: false,
        }
    }
}

fn drag_ghost(rule: Rgba) -> Vec<ShadowSpec> {
    vec![
        ShadowSpec { color: rule, x: 0.0, y: 0.0, blur: 0.0, spread: 1.0 },
        ShadowSpec { color: BLACK_A31, x: 0.0, y: 6.0, blur: 18.0, spread: 0.0 },
    ]
}

impl Derived {
    fn of(c: &Colors) -> Derived {
        Derived {
            selection: fade(c.ink, 0.14),
            quote_highlight_end: fade(c.ink, 0.08),
            resolved_anchor_active: fade(c.ink, 0.05),
            resolved_anchor_underline: fade(c.riddle_line, 0.5),
            close_hover_border: mix(c.ink, 0.20, c.rule),
            find_focus_border: mix(c.ink, 0.22, c.rule),
            job_border: mix(c.ink, 0.18, c.rule),
            job_border_strong: mix(c.ink, 0.26, c.rule),
            history_bubble: mix(c.ink, 0.86, c.paper),
            bulb_highlight: fade(c.bulb, 0.35),
            icon_hover: fade(c.rule, 0.5),
            frosted: fade(c.paper, 0.55),
            voice_panel: fade(c.shelf, 0.55),
            placeholder: fade(c.faint, 0.7),
            reply_rule: [(c.riddle, 0.0), (fade(c.riddle, 0.55), 0.62), (TRANSPARENT, 1.0)],
            ink_word_start: mix(c.riddle, 0.45, INK_SEPIA),
        }
    }
}

/// The current theme.
pub struct ThemeState {
    current: Arc<Theme>,
    inputs: ThemeInputs,
    reduced_motion: bool,
    /// Bumped by every light/dark switch, so ending one ignores a switch that came after it.
    generation: u64,
    /// The last switch a root view has painted.
    painted: std::cell::Cell<u64>,
}

impl Global for ThemeState {}

impl ThemeState {
    pub fn current(&self) -> &Arc<Theme> {
        &self.current
    }

    pub fn inputs(&self) -> ThemeInputs {
        self.inputs
    }

    /// Counts light/dark switches.
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

/// The one accessor. Reflects live `App::reduce_motion` even before a mutable refresh runs.
pub fn theme(cx: &App) -> Arc<Theme> {
    let current = &cx.global::<ThemeState>().current;
    let live = cx.reduce_motion();
    if current.reduced_motion == live {
        current.clone()
    } else {
        Arc::new(Theme { reduced_motion: live, ..(**current).clone() })
    }
}

/// Refreshes `Theme.reduced_motion` from `App::reduce_motion` when the platform or caller changed it,
/// and returns the resolved `Theme.reduced_motion` value.
pub fn sync_reduced_motion(cx: &mut App) -> bool {
    let live = cx.reduce_motion();
    if let Some(state) = cx.try_global::<ThemeState>() {
        // `global_mut` notifies global observers, so only take it when something changed.
        if state.current.reduced_motion != live || state.reduced_motion != live {
            let state = cx.global_mut::<ThemeState>();
            state.reduced_motion = live;
            state.current = Arc::new(Theme { reduced_motion: live, ..(*state.current).clone() });
        }
        live
    } else {
        live
    }
}

/// Whether a theme switch is repainting. Motion snaps while it is (spec 1.1).
pub fn switching(cx: &App) -> bool {
    cx.try_global::<ThemeState>().is_some_and(|s| s.current.switching)
}

impl ThemeInputs {
    /// The inputs the saved settings give. Boot resolves the first theme from them, so the first frame is the right one.
    pub fn from_settings(s: &Settings, system_dark: bool) -> Self {
        Self { appearance: s.appearance, system_dark, ink: s.ink_colour, lettering: s.lettering, text_size: s.text_size }
    }
}

fn env_reduced_motion(val: Option<&std::ffi::OsStr>) -> bool {
    val.is_some_and(|v| !v.is_empty() && v != "0")
}

/// Installs the theme for `inputs`. It is the first frame's theme, so nothing fades into it.
pub fn install(cx: &mut App, inputs: ThemeInputs) {
    let force_reduced = env_reduced_motion(std::env::var_os("DURAGON_REDUCED_MOTION").as_deref());
    install_with_reduced_override(cx, inputs, force_reduced);
}

pub(crate) fn install_with_reduced_override(cx: &mut App, inputs: ThemeInputs, force_reduced: bool) {
    if force_reduced {
        // Explicit override so Linux's async portal callback cannot clear `DURAGON_REDUCED_MOTION`.
        gpui_kit::base::set_reduce_motion_preference(gpui_kit::base::ReduceMotionPreference::Reduce, cx);
    }
    let reduced_motion = cx.reduce_motion();
    cx.set_global(ThemeState {
        current: Arc::new(Theme::resolve(&inputs, reduced_motion)),
        inputs,
        reduced_motion,
        generation: 0,
        painted: std::cell::Cell::new(0),
    });
    kit::project(cx);
}

pub fn system_dark(cx: &App) -> bool {
    use gpui_kit::WindowAppearance::*;
    matches!(cx.window_appearance(), Dark | VibrantDark)
}

/// Resolves the theme for `change(inputs)` and installs it if it differs. Only a change between light and dark is a
/// switch: ink, lettering and text size restyle in place, as in master.
pub fn update_inputs(cx: &mut App, change: impl FnOnce(&mut ThemeInputs)) {
    let reduced = sync_reduced_motion(cx);
    let state = cx.global::<ThemeState>();
    let mut inputs = state.inputs;
    change(&mut inputs);
    if inputs == state.inputs {
        return;
    }
    let mut next = Theme::resolve(&inputs, reduced);
    let state = cx.global_mut::<ThemeState>();
    state.inputs = inputs;
    if (Theme { switching: false, ..(*state.current).clone() }) == next {
        return;
    }
    if next.dark != state.current.dark {
        state.generation += 1;
        next.switching = true;
    } else {
        next.switching = state.current.switching;
    }
    state.current = Arc::new(next);
    kit::project(cx);
}

/// How long the cross-fade of a light/dark switch runs (`--dur-theme`).
pub const SWITCH_MS: u64 = 250;

/// A window's root view calls this as it renders. It returns true on the first frame that paints a light/dark switch,
/// while the window still holds the old frame, and ends the switch on the frame after it.
pub fn paint_switch(window: &mut Window, cx: &App) -> bool {
    let Some(state) = cx.try_global::<ThemeState>() else {
        return false;
    };
    if !state.current.switching || state.painted.get() == state.generation {
        return false;
    }
    let generation = state.generation;
    state.painted.set(generation);
    window.on_next_frame(move |_, cx| end_switch(generation, cx));
    true
}

fn end_switch(generation: u64, cx: &mut App) {
    let state = cx.global_mut::<ThemeState>();
    if state.generation != generation {
        return;
    }
    state.current = Arc::new(Theme { switching: false, ..(*state.current).clone() });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(dark: bool) -> Theme {
        Theme::resolve(&ThemeInputs { appearance: if dark { Appearance::Dark } else { Appearance::Light }, ..Default::default() }, false)
    }

    /// `over paper`, as the spec table resolves them.
    fn on_paper(t: &Theme, c: Rgba) -> String {
        to_hex(over(c, t.c.paper))
    }

    /// Spec 1.4: `(light, dark)` for every row that gives resolved values. "≈" rows allow one step of rounding.
    #[test]
    fn derived_colours_match_the_spec_table() {
        let (l, d) = (resolve(false), resolve(true));
        let exact = |name: &str, f: &dyn Fn(&Theme) -> Rgba, light: &str, dark: &str| {
            assert_eq!(to_hex(f(&l)), light, "{name} light");
            assert_eq!(to_hex(f(&d)), dark, "{name} dark");
        };
        exact("close hover border", &|t| t.mix.close_hover_border, "#adaaa4", "#6a6a69");
        exact("find focus border", &|t| t.mix.find_focus_border, "#a8a6a0", "#6e6d6c");
        exact("job border strong", &|t| t.mix.job_border_strong, "#a09e98", "#747371");
        exact("history bubble", &|t| t.mix.history_bubble, "#242424", "#cbc9c3");

        let near = |name: &str, f: &dyn Fn(&Theme) -> Rgba, light: &str, dark: &str| {
            for (t, want) in [(&l, light), (&d, dark)] {
                let got = channels(over(f(t), t.c.paper));
                let want = channels(hex(u32::from_str_radix(&want[1..], 16).unwrap()));
                for (g, w) in got.iter().zip(want) {
                    assert!(g.abs_diff(w) <= 1, "{name} {} got {} want #{:02x}{:02x}{:02x}", t.dark, on_paper(t, f(t)), want[0], want[1], want[2]);
                }
            }
        };
        near("selection", &|t| t.mix.selection, "#dbdbdb", "#343433");
        near("quote highlight end", &|t| t.mix.quote_highlight_end, "#ebebeb", "#282827");
        near("resolved anchor active", &|t| t.mix.resolved_anchor_active, "#f2f2f2", "#212121");
        near("bulb highlight", &|t| t.mix.bulb_highlight, "#f2dcb0", "#644f29");
        near("icon hover", &|t| t.mix.icon_hover, "#eceae6", "#313131");
        near("riddle wash", &|t| t.c.riddle_wash, "#f1f1f1", "#272727");
    }

    #[test]
    fn roles_match_the_spec_table() {
        let (l, d) = (resolve(false), resolve(true));
        for (name, role, light, dark) in [
            ("paper", (&l.c.paper, &d.c.paper), "#ffffff", "#171717"),
            ("shelf", (&l.c.shelf, &d.c.shelf), "#f7f7f5", "#222222"),
            ("code", (&l.c.code, &d.c.code), "#f7f7f5", "#292929"),
            ("ink", (&l.c.ink, &d.c.ink), "#000000", "#e8e6df"),
            ("graphite", (&l.c.graphite, &d.c.graphite), "#3a3a38", "#b5b3ac"),
            ("faint", (&l.c.faint, &d.c.faint), "#6b6a66", "#86847d"),
            ("rule", (&l.c.rule, &d.c.rule), "#d8d5cd", "#4b4b4b"),
            ("riddle", (&l.c.riddle, &d.c.riddle), "#000000", "#e8e6df"),
            ("bulb", (&l.c.bulb, &d.c.bulb), "#d99a1e", "#f2b84b"),
            ("code-keyword", (&l.c.syntax.keyword, &d.c.syntax.keyword), "#8a3a5e", "#e0a2c0"),
        ] {
            assert_eq!((to_hex(*role.0), to_hex(*role.1)), (light.to_string(), dark.to_string()), "{name}");
        }
        for (variant, light, dark) in [
            (TextColor::Gray, "#858179", "#9a968e"),
            (TextColor::Brown, "#8a5a3b", "#c4976f"),
            (TextColor::Red, "#b23b33", "#e8796e"),
            (TextColor::Orange, "#b5621f", "#e59b5b"),
            (TextColor::Green, "#47763d", "#8fc183"),
            (TextColor::Blue, "#33689c", "#84afe3"),
            (TextColor::Purple, "#774f9c", "#bc98e4"),
        ] {
            assert_eq!(
                (to_hex(l.c.text(variant)), to_hex(d.c.text(variant))),
                (light.to_string(), dark.to_string()),
                "text-{variant:?}",
            );
        }
        // Alpha roles.
        assert_eq!(l.c.riddle_wash, hexa(0x0000000e));
        assert_eq!(d.c.riddle_wash, hexa(0xe8e6df14));
        assert_eq!(l.c.riddle_line, hexa(0x00000052));
        assert_eq!(d.c.riddle_line, hexa(0xe8e6df57));
        assert_eq!(d.c.veil, hexa(0x00000073));
        assert_eq!(l.font.small_caps, fonts::SMALL_CAPS);
        assert_eq!(l.size.page_default, px(680.0));
        assert_eq!(l.size.border_thickness, px(1.5));
    }

    #[test]
    fn env_reduced_motion_parses_override() {
        use std::ffi::OsStr;
        assert!(!env_reduced_motion(None));
        assert!(!env_reduced_motion(Some(OsStr::new(""))));
        assert!(!env_reduced_motion(Some(OsStr::new("0"))));
        assert!(env_reduced_motion(Some(OsStr::new("1"))));
        assert!(env_reduced_motion(Some(OsStr::new("true"))));
    }

    #[test]
    fn the_ink_choice_replaces_the_riddle_colour() {
        let inputs = ThemeInputs { appearance: Appearance::Dark, ink: InkColour::Blue, ..Default::default() };
        let t = Theme::resolve(&inputs, false);
        assert_eq!(to_hex(t.c.riddle), "#84afe3");
        assert_eq!(to_hex(t.c.ink), "#e8e6df");
    }

    #[test]
    fn appearance_follows_the_system_only_when_asked() {
        let mut i = ThemeInputs { system_dark: true, ..Default::default() };
        assert!(Theme::resolve(&i, false).dark);
        i.appearance = Appearance::Light;
        assert!(!Theme::resolve(&i, false).dark);
    }
}
