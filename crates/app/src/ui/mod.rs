//! The UI kit: the spec 9.1 components, drawn in the spec 1 tokens and moved by the spec 2 curves.
//!
//! Every component reads `theme(cx)` and takes no colours, only variants. Motion goes through `crate::motion`, never
//! gpui's own `with_animation`. Anything that animates scale is authored in rems (see `motion::ScaleBox`), so spec px
//! values are written through [`r`].
//!
//! The behaviour primitives of gpui-base (focus trap, dismiss, positioning) sit underneath once a surface needs them
//! (P4). The kit's own stock chrome is not used: its tokens and motion would need overriding piece by piece.
mod controls;
pub mod gallery;
mod list;
mod overlay;

use gpui_kit::*;

pub use controls::{kbd, select_trigger, slider, switch, toggle};
pub use list::{command_list, scroll_area, CommandRow};
pub use overlay::{dialog, menu, menu_item, menu_separator, popover, sheet, toast, tooltip, Drawer, MenuEntry, Side};

use crate::motion::{self, Motion};
use crate::theme::{self, ShadowSpec, Theme};

/// A spec pixel length at the window's default rem size of 16px.
pub fn r(px_at_16: f32) -> Rems {
    rems(px_at_16 / 16.0)
}

pub(crate) fn shadows(specs: &[ShadowSpec]) -> Vec<BoxShadow> {
    specs
        .iter()
        .map(|s| BoxShadow { color: Hsla::from(s.color), offset: point(px(s.x), px(s.y)), blur_radius: px(s.blur), spread_radius: px(s.spread), inset: false })
        .collect()
}

/// The `lift` card: paper, 1px rule, shadow. Radius and padding are the caller's.
pub(crate) fn card(t: &Theme) -> Div {
    div().bg(t.c.paper).border_1().border_color(t.c.rule).shadow(shadows(&t.shadow.lift)).text_color(t.c.ink)
}

/// A colour that moves to its target over `m` (colour changes keep their timing under reduced motion).
pub fn color(id: impl Into<motion::TransitionId>, target: Rgba, m: Motion, window: &mut Window, cx: &mut App) -> Rgba {
    motion::transition_color(id, target, m, window, cx)
}

/// Hover state kept in keyed element state. The returned handler goes in `.on_hover`.
pub(crate) fn hover(id: &ElementId, window: &mut Window, cx: &mut App) -> (bool, impl Fn(&bool, &mut Window, &mut App) + 'static) {
    let state = window.use_keyed_state(ElementId::NamedChild(id.clone().into(), "hover".into()), cx, |_, _| false);
    let on = *state.read(cx);
    (on, move |hovered: &bool, _: &mut Window, cx: &mut App| {
        let hovered = *hovered;
        state.update(cx, |s, cx| {
            if *s != hovered {
                *s = hovered;
                cx.notify();
            }
        });
    })
}

pub(crate) fn theme_of(cx: &App) -> std::sync::Arc<Theme> {
    theme::theme(cx)
}
