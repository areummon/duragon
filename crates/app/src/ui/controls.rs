//! Switch, toggle, kbd, slider and the select trigger.
use std::f32::consts::PI;

use gpui_kit::*;

use super::{color, hover, r, theme_of};
use crate::motion::{tokens, transition_visual, Visual};

/// Right-aligned shortcut text: 12px `faint`.
pub fn kbd(text: impl Into<SharedString>, cx: &App) -> Div {
    let t = theme_of(cx);
    div().text_size(r(12.)).text_color(t.c.faint).child(text.into())
}

/// The settings switch (spec 2.3): 40x24, knob 18 that travels 16px in 220ms `ease-step`, track 180ms `ease-ui`.
/// Under reduced motion the knob jumps and the colours keep their timing.
pub fn switch(id: impl Into<ElementId>, on: bool, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    track(id.into(), on, [40., 24., 18., 3., 16.], false, window, cx)
}

/// The small toggle: 24x14, knob 10 that travels 10px; the track turns `graphite` instead of `ink`.
pub fn toggle(id: impl Into<ElementId>, on: bool, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    track(id.into(), on, [24., 14., 10., 2., 10.], true, window, cx)
}

fn track(id: ElementId, on: bool, [w, h, knob, inset, travel]: [f32; 5], small: bool, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let t = theme_of(cx);
    let on_track = if small { t.c.graphite } else { t.c.ink };
    let bg = color((id.clone(), "track"), if on { on_track } else { t.c.rule }, tokens::TRACK, window, cx);
    let knob_bg = color((id.clone(), "knob-colour"), if on { t.c.paper } else { t.c.faint }, tokens::TRACK, window, cx);
    let x = transition_visual((id.clone(), "knob"), Visual::SHOWN.with_offset(if on { travel } else { 0. }, 0.), tokens::KNOB, window, cx).offset.x;
    div()
        .id(id)
        .relative()
        .flex_none()
        .w(px(w))
        .h(px(h))
        .rounded_full()
        .bg(bg)
        .cursor_pointer()
        .child(div().absolute().top(px(inset)).left(px(inset) + x).size(px(knob)).rounded_full().bg(knob_bg))
}

/// The speaking-speed slider: a 4px track, an `ink` fill and a 16px knob. `value` is 0..=1 along the track.
/// `on_change` receives the new fraction for a press or drag at x within the track.
pub fn slider(id: impl Into<ElementId>, value: f32, width: f32, on_change: impl Fn(f32, &mut Window, &mut App) + 'static, cx: &App) -> Stateful<Div> {
    let t = theme_of(cx);
    let value = value.clamp(0.0, 1.0);
    let on_change = std::rc::Rc::new(on_change);
    let (down, mv) = (on_change.clone(), on_change);
    let origin = std::rc::Rc::new(std::cell::Cell::new(px(0.)));
    let (o1, o2) = (origin.clone(), origin.clone());
    div()
        .id(id)
        .relative()
        .w(px(width))
        .h(px(20.))
        .cursor_pointer()
        .child(canvas(move |bounds, _, _| o1.set(bounds.origin.x), |_, _, _, _| {}).absolute().size_full())
        .child(div().absolute().left_0().top(px(8.)).w_full().h(px(4.)).rounded_full().bg(t.c.rule))
        .child(div().absolute().left_0().top(px(8.)).w(px(width * value)).h(px(4.)).rounded_full().bg(t.c.ink))
        .child(
            div()
                .absolute()
                .top(px(2.))
                .left(px(width * value - 8.))
                .size(px(16.))
                .rounded_full()
                .bg(t.c.paper)
                .border_1()
                .border_color(t.c.ink),
        )
        .on_mouse_down(MouseButton::Left, move |e, window, cx| down(((e.position.x - o2.get()) / px(width)).clamp(0.0, 1.0), window, cx))
        .on_mouse_move(move |e, window, cx| {
            if e.dragging() {
                mv(((e.position.x - origin.get()) / px(width)).clamp(0.0, 1.0), window, cx)
            }
        })
}

/// A select's closed face: label, and a chevron that turns over in 160ms while the list is open.
pub fn select_trigger(id: impl Into<ElementId>, label: impl Into<SharedString>, open: bool, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let (hovered, on_hover) = hover(&id, window, cx);
    let border = color((id.clone(), "border"), if hovered || open { t.mix.close_hover_border } else { t.c.rule }, tokens::UI, window, cx);
    let turn = transition_visual((id.clone(), "chevron"), Visual { rotate: if open { PI } else { 0.0 }, ..Visual::SHOWN }, tokens::CHEVRON, window, cx).rotate;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .gap(r(8.))
        .h(r(34.))
        .min_w(r(180.))
        .px(r(12.))
        .rounded(r(8.))
        .border_1()
        .border_color(border)
        .bg(t.c.shelf)
        .text_size(r(13.))
        .text_color(t.c.ink)
        .cursor_pointer()
        .on_hover(on_hover)
        .child(label.into())
        .child(svg().path("icons/chevron-down.svg").size(r(16.)).text_color(t.c.graphite).with_transformation(Transformation::rotate(radians(turn))))
}
