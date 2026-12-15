//! The UI kit: the spec 9.1 components, drawn in the spec 1 tokens and moved by the spec 2 curves.
//!
//! Every component reads `theme(cx)` and takes no colours, only variants. Motion goes through `crate::motion`, never
//! gpui's own `with_animation`. Anything that animates scale is authored in rems (see `motion::ScaleBox`), so spec px
//! values are written through [`r`].
//!
//! The behaviour primitives of gpui-base (focus trap, dismiss, positioning) sit underneath once a surface needs them
//! (P4). The kit's own stock chrome is not used: its tokens and motion would need overriding piece by piece.
mod controls;
mod focus;
pub mod gallery;
mod icon;
mod list;
mod overlay;
pub mod text_field;

use gpui_kit::*;

pub use controls::{chevron_turn, close_button, kbd, select_trigger, slider, solid_button, switch, toggle};
pub use focus::{
    bind as bind_focus_keys, menu_keys, take_focus_on_open, CloseFn, KeyStop, MenuKeys,
    ToolbarBack, TOOLBAR_KEY_CONTEXT,
};
pub use icon::{icon, icon_with_stroke, Icon, Stroke};
pub use list::{command_list, scroll_area, CommandIcon, CommandRow};
pub use overlay::{dialog, menu, rising, rising_live, unfolding, unfolding_live, unfolding_local, Origin, Rising, menu_item, menu_separator, popover, sheet, title_tip, toast, toast_with_action, tooltip, Drawer, MenuEntry, Side};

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

/// An opacity that moves to `target` by `m`. Opacity keeps its timing under reduced motion.
pub fn fade(id: impl Into<motion::TransitionId>, target: f32, m: Motion, window: &mut Window, cx: &mut App) -> f32 {
    motion::transition_visual(id, motion::Visual::SHOWN.with_opacity(target), m, window, cx).opacity
}

/// A hover flag that drives transitions, for a state change master writes as `transition: color 150ms ...` on `:hover`.
/// `.on_hover` takes the returned handler; the element paints `color`/`alpha`, not `.hover(...)`.
#[derive(Clone)]
pub(crate) struct Hot {
    pub on: bool,
    id: ElementId,
}

pub(crate) fn hot(id: &ElementId, window: &mut Window, cx: &mut App) -> (Hot, impl Fn(&bool, &mut Window, &mut App) + 'static) {
    let (on, handler) = hover(id, window, cx);
    (Hot { on, id: id.clone() }, handler)
}

impl Hot {
    /// The colour of `part` of this element: `rest`, or `hot` while hovered.
    pub fn color(&self, part: &'static str, rest: Rgba, hot: Rgba, m: Motion, window: &mut Window, cx: &mut App) -> Rgba {
        color((self.id.clone(), part), if self.on { hot } else { rest }, m, window, cx)
    }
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
        .capture_any_mouse_down(move |e, _, cx| {
            if e.button != MouseButton::Left {
                return;
            }
            down_state.update(cx, |p, cx| {
                if !*p {
                    *p = true;
                    cx.notify();
                }
            });
        })
        .capture_any_mouse_up(move |e, _, cx| {
            if e.button != MouseButton::Left {
                return;
            }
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

pub(crate) fn theme_of(cx: &App) -> std::sync::Arc<Theme> {
    theme::theme(cx)
}

/// Draws `view` over its parent's whole box, reusing its last frame until the view or a view inside it is notified.
pub fn layer<V: Render>(view: &Entity<V>) -> impl IntoElement {
    view.clone().cached_flow(StyleRefinement::default().absolute().inset_0())
}

/// Draws `view` in flow, reusing its last frame and height until the view or a view inside it is notified.
pub fn cached<V: Render>(view: &Entity<V>) -> impl IntoElement {
    view.clone().cached_flow(StyleRefinement::default())
}
