//! Buttons, switch, toggle, kbd, slider and the select trigger.
use std::f32::consts::PI;

use gpui_kit::*;

use super::{color, hover, icon, pressable, r, theme_of, ClickHandler, Icon, KeyStop};
use crate::cursors;
use crate::motion::{tokens, transition_visual, Visual};

/// A solid pill button (spec 4.7, `ui.css:33-36`): height 34, padding 0 16, `ink` fill, `paper` text, 13px.
/// Scales to 0.97 on press (160ms `ease-step`); press scale is disabled when disabled or under reduced motion.
pub fn solid_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    on_click: Option<ClickHandler>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let mut btn = div()
        .id(id.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(r(34.))
        .px(r(16.))
        .rounded_full()
        .bg(t.c.ink)
        .text_color(t.c.paper)
        .text_size(r(13.))
        .child(label.into());
    if disabled {
        return btn.opacity(0.4).cursor(cursors::not_allowed()).into_any_element();
    }
    btn = btn.cursor(cursors::hand()).button_stop(&t);
    if let Some(cb) = on_click {
        btn = btn.on_click(move |e, window, cx| cb(e, window, cx));
    }
    pressable(&id, 0.97, tokens::PRESS, btn, window, cx)
}

/// Modal close button (spec 4.7, `CloseButton.svelte`): 30x30, 1px `rule`, radius 8, `shelf` fill, `graphite` X 17px.
/// Hover: `ink`, `riddle-wash`, `close_hover_border` (150ms). Press: scale 0.95 (140ms `ease-step`), none under reduced motion.
pub fn close_button(
    id: impl Into<ElementId>,
    on_click: Option<ClickHandler>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let (hovered, on_hover) = hover(&id, window, cx);
    let bg = color((id.clone(), "bg"), if hovered { t.c.riddle_wash } else { t.c.shelf }, tokens::UI, window, cx);
    let border = color((id.clone(), "border"), if hovered { t.mix.close_hover_border } else { t.c.rule }, tokens::UI, window, cx);
    let fg = color((id.clone(), "fg"), if hovered { t.c.ink } else { t.c.graphite }, tokens::UI, window, cx);
    let mut btn = div()
        .id(id.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(r(30.))
        .rounded(r(8.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .cursor(cursors::hand())
        .on_hover(on_hover)
        .button_stop(&t)
        .child(icon(Icon::X, r(17.)).text_color(fg));
    if let Some(cb) = on_click {
        btn = btn.on_click(move |e, window, cx| cb(e, window, cx));
    }
    pressable(&id, 0.95, tokens::PRESS_CLOSE, btn, window, cx)
}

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
        .cursor(cursors::hand())
        .child(div().absolute().top(px(inset)).left(px(inset) + x).size(px(knob)).rounded_full().bg(knob_bg))
}

/// The speaking-speed slider: a 4px track, an `ink` fill and a 16px knob. `value` is 0..=1 along the track.
/// `on_change` receives the new fraction for a press or a drag, which keeps following the pointer outside the track.
/// A double press calls `on_reset`.
#[allow(clippy::too_many_arguments)]
pub fn slider(
    id: impl Into<ElementId>,
    value: f32,
    width: f32,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
    on_reset: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let value = value.clamp(0.0, 1.0);
    let on_change = std::rc::Rc::new(on_change);
    let (down, mv) = (on_change.clone(), on_change);
    let origin = std::rc::Rc::new(std::cell::Cell::new(px(0.)));
    let (o1, o2) = (origin.clone(), origin);
    let dragging = window.use_keyed_state((id.clone(), "drag"), cx, |_, _| false);
    let (d_down, d_move) = (dragging.clone(), dragging);
    let o_canvas = o1.clone();
    div()
        .id(id)
        .relative()
        .w(px(width))
        .h(px(20.))
        .cursor(cursors::hand())
        .child(
            canvas(
                move |bounds, _, _| o1.set(bounds.origin.x),
                move |_, _, window, _| {
                    let (origin, dragging, mv) = (o_canvas.clone(), d_move.clone(), mv.clone());
                    let released = dragging.clone();
                    window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                        if phase.bubble() && e.button == MouseButton::Left {
                            released.update(cx, |d, _| *d = false);
                        }
                    });
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                        if !phase.bubble() || !*dragging.read(cx) {
                            return;
                        }
                        if e.dragging() {
                            mv(((e.position.x - origin.get()) / px(width)).clamp(0.0, 1.0), window, cx);
                        } else {
                            dragging.update(cx, |d, _| *d = false);
                        }
                    });
                },
            )
            .absolute()
            .size_full(),
        )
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
        .on_mouse_down(MouseButton::Left, move |e, window, cx| {
            if e.click_count >= 2 {
                on_reset(window, cx);
                return;
            }
            d_down.update(cx, |d, _| *d = true);
            down(((e.position.x - o2.get()) / px(width)).clamp(0.0, 1.0), window, cx)
        })
}

/// A chevron's turn in radians (`transform: rotate()` over 160ms `ease-ui`): `to` when `open`, else 0. Instant under reduced motion.
pub fn chevron_turn(id: impl Into<ElementId>, open: bool, to: f32, window: &mut Window, cx: &mut App) -> f32 {
    transition_visual((id.into(), "chevron"), Visual { rotate: if open { to } else { 0.0 }, ..Visual::SHOWN }, tokens::CHEVRON, window, cx).rotate
}

/// A select trigger matching `JobRow.svelte`'s `.select` (`JobRow.svelte:58-71, 175-219`, baselines
/// `customize-providers` / `customize-providers-model-picker`): 32px height, padding 0 9 0 11, radius 8,
/// `paper` fill (`shelf` on hover/open), `rule` border (`job_border` hover, `job_border_strong` open),
/// 13px/1.3 `ink`, and a 13px `faint` (`ink` when open) chevron that rotates 180° in 160ms `ease-ui`.
pub fn select_trigger(id: impl Into<ElementId>, label: impl Into<SharedString>, open: bool, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let (hovered, on_hover) = hover(&id, window, cx);
    let bg = color((id.clone(), "bg"), if hovered || open { t.c.shelf } else { t.c.paper }, tokens::UI, window, cx);
    let border_target = if open {
        t.mix.job_border_strong
    } else if hovered {
        t.mix.job_border
    } else {
        t.c.rule
    };
    let border = color((id.clone(), "border"), border_target, tokens::UI, window, cx);
    let chev_color = color((id.clone(), "chev-color"), if open { t.c.ink } else { t.c.faint }, tokens::UI, window, cx);
    let turn = chevron_turn(id.clone(), open, PI, window, cx);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .gap(r(8.))
        .h(r(32.))
        .min_w(r(172.))
        .pl(r(11.))
        .pr(r(9.))
        .rounded(r(8.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_size(r(13.))
        .line_height(relative(1.3))
        .text_color(t.c.ink)
        .cursor(cursors::hand())
        .on_hover(on_hover)
        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(label.into()))
        .child(icon(Icon::ChevronDown, r(13.)).text_color(chev_color).with_transformation(Transformation::rotate(radians(turn))))
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;
    use crate::motion::testkit::{assert_close, Rig};
    use crate::motion::Ease;

    fn turn_samples(reduced: bool, to: f32) -> [f32; 4] {
        let mut rig = Rig::new(reduced, move |open, window, cx| chevron_turn("probe", open, to, window, cx));
        rig.quartiles(true, 160, |v| *v)
    }

    /// `EarlierInChat.svelte:70`, `ProviderRow.svelte:163`, `WebSearchPanel.svelte:170,215`: a chevron turns in 160ms `ease-ui`.
    #[test]
    fn a_chevron_turns_over_160ms_ease_ui_and_snaps_under_reduced_motion() {
        let q = |f: f32| Ease::Ui.sample(f);
        for to in [std::f32::consts::FRAC_PI_2, std::f32::consts::PI] {
            assert_close("turn", &turn_samples(false, to), &[0.0, to * q(0.25), to * q(0.5), to]);
            assert_close("turn rm", &turn_samples(true, to), &[to; 4]);
        }
    }
}
