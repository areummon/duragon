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
mod icon;
mod list;
mod overlay;

use gpui_kit::*;

pub use controls::{close_button, kbd, select_trigger, slider, solid_button, switch, toggle};
pub use icon::{icon, icon_with_stroke, Icon, Stroke};
pub use list::{command_list, scroll_area, CommandIcon, CommandRow};
pub use overlay::{dialog, menu, menu_item, menu_separator, popover, sheet, title_tip, toast, toast_with_action, tooltip, Drawer, MenuEntry, Side};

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
    // Always wrap in ScaleBox (which fast-paths at scale == 1.0) so `el`'s `GlobalElementId`
    // never changes between `MouseDown` and `MouseUp` when press scale starts animating.
    motion::scale_box((id.clone(), "press-box"), scale, el).into_any_element()
}

pub const CARET_BLINK_MS: u64 = 530;

/// Timer-driven blinking caret for custom text composers (530ms blink, static under reduced motion,
/// zero idle frames when unfocused).
#[derive(Default)]
pub struct CaretBlink {
    was_focused: bool,
    visible: bool,
    task: Option<Task<()>>,
}

impl CaretBlink {
    pub fn visible(&self) -> bool {
        self.visible
    }

    pub fn sync<V: 'static>(
        &mut self,
        focused: bool,
        reduced_motion: bool,
        cx: &mut Context<V>,
        field: fn(&mut V) -> &mut Self,
    ) {
        if !focused {
            self.was_focused = false;
            self.visible = false;
            self.task = None;
            return;
        }
        if !self.was_focused {
            self.was_focused = true;
            self.visible = true;
        }
        if reduced_motion {
            self.visible = true;
            self.task = None;
            return;
        }
        if self.task.is_none() {
            self.start_timer(cx, field);
        }
    }

    pub fn reset<V: 'static>(&mut self, cx: &mut Context<V>, field: fn(&mut V) -> &mut Self) {
        self.visible = true;
        if self.was_focused && !theme::theme(cx).reduced_motion {
            self.start_timer(cx, field);
        } else {
            self.task = None;
        }
    }

    fn start_timer<V: 'static>(&mut self, cx: &mut Context<V>, field: fn(&mut V) -> &mut Self) {
        self.task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(CARET_BLINK_MS)).await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        let reduced = theme::theme(cx).reduced_motion;
                        let blink = field(view);
                        if !blink.was_focused || reduced {
                            blink.visible = blink.was_focused;
                            blink.task = None;
                            return false;
                        }
                        blink.visible = !blink.visible;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }
}

/// Renders a 1.5px text caret bar when focused (hidden via opacity during off-phase so layout never shifts).
pub fn caret_bar(visible: bool, height: f32, color: Rgba) -> Div {
    div()
        .flex_none()
        .w(px(1.5))
        .h(px(height))
        .rounded(px(0.75))
        .bg(color)
        .opacity(if visible { 1.0 } else { 0.0 })
}

/// Renders a plain-text composer body with a visible blinking caret when `focused`:
/// - Empty + focused: caret immediately before the placeholder text.
/// - Non-empty + focused: caret at the end of the last line of `draft`.
/// - Unfocused: plain placeholder or draft text with no caret.
#[allow(clippy::too_many_arguments)]
pub fn composer_content(
    draft: &str,
    placeholder: &str,
    focused: bool,
    caret_visible: bool,
    caret_height: f32,
    caret_color: Rgba,
    text_color: Rgba,
    placeholder_color: Hsla,
) -> AnyElement {
    if draft.is_empty() {
        if focused {
            return div()
                .flex()
                .items_center()
                .child(caret_bar(caret_visible, caret_height, caret_color).mr(px(1.)))
                .child(div().text_color(placeholder_color).child(placeholder.to_string()))
                .into_any_element();
        }
        return div().text_color(placeholder_color).child(placeholder.to_string()).into_any_element();
    }
    if !focused {
        return div().text_color(text_color).child(draft.to_string()).into_any_element();
    }
    let lines: Vec<&str> = draft.split('\n').collect();
    if lines.len() == 1 {
        return div()
            .flex()
            .flex_wrap()
            .items_center()
            .text_color(text_color)
            .child(draft.to_string())
            .child(caret_bar(caret_visible, caret_height, caret_color).ml(px(0.5)))
            .into_any_element();
    }
    let mut col = div().flex().flex_col().w_full().text_color(text_color);
    let last_idx = lines.len() - 1;
    for (i, line) in lines.into_iter().enumerate() {
        if i < last_idx {
            col = col.child(if line.is_empty() {
                div().h(px(caret_height)).into_any_element()
            } else {
                div().child(line.to_string()).into_any_element()
            });
        } else {
            let mut row = div().flex().flex_wrap().items_center();
            if !line.is_empty() {
                row = row.child(line.to_string());
            }
            row = row.child(caret_bar(caret_visible, caret_height, caret_color).ml(px(0.5)));
            col = col.child(row);
        }
    }
    col.into_any_element()
}

pub(crate) fn theme_of(cx: &App) -> std::sync::Arc<Theme> {
    theme::theme(cx)
}
