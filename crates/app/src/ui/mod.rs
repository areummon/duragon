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

pub use controls::{close_button, kbd, select_trigger, slider, solid_button, switch, toggle};
pub use list::{command_list, scroll_area, CommandIcon, CommandRow};
pub use overlay::{dialog, menu, menu_item, menu_separator, popover, sheet, toast, tooltip, Drawer, MenuEntry, Side};

use crate::motion::{self, Motion};
use crate::theme::{self, ShadowSpec, Theme};

/// A click callback accepted by kit buttons and dialog close buttons.
pub type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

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

/// Wires left-button press tracking and animated press scale (`motion::press_scale`) onto `el`.
/// Under reduced motion, `press_scale` stays 1.0 so no `ScaleBox` is applied (spec 2.5).
pub(crate) fn pressable(
    id: &ElementId,
    pressed_scale: f32,
    m: Motion,
    fill_width: bool,
    el: Stateful<Div>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let state = window.use_keyed_state(ElementId::NamedChild(id.clone().into(), "press".into()), cx, |_, _| false);
    let pressed = *state.read(cx);
    let scale = motion::press_scale((id.clone(), "press-scale"), pressed, pressed_scale, m, window, cx);
    let down_state = state.clone();
    let up_state = state.clone();
    let out_state = state;
    let el = el
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            down_state.update(cx, |p, cx| {
                if !*p {
                    *p = true;
                    cx.notify();
                }
            });
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            up_state.update(cx, |p, cx| {
                if *p {
                    *p = false;
                    cx.notify();
                }
            });
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            out_state.update(cx, |p, cx| {
                if *p {
                    *p = false;
                    cx.notify();
                }
            });
        });
    if (scale - 1.0).abs() > f32::EPSILON {
        let mut boxed = motion::scale_box((id.clone(), "press-box"), scale, el);
        if fill_width {
            boxed = boxed.fill_width();
        }
        boxed.into_any_element()
    } else {
        el.into_any_element()
    }
}

pub(crate) fn theme_of(cx: &App) -> std::sync::Arc<Theme> {
    theme::theme(cx)
}

#[cfg(test)]
mod tests {
    use gpui_kit::AssetSource;

    /// The kit's embedded asset source holds only a default icon set, so a typo or a missing icon renders as nothing.
    #[test]
    fn every_icon_the_kit_draws_is_in_the_embedded_assets() {
        for path in ["icons/close.svg", "icons/check.svg", "icons/chevron-down.svg", "icons/file-text.svg", "icons/plus.svg"] {
            assert!(matches!(gpui_kit::assets::Assets.load(path), Ok(Some(_))), "{path} is not embedded");
        }
    }
}
