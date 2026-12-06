//! About you page (`AboutPage.svelte`, spec 4.21).
use duragon_core::model::Settings;
use gpui_kit::*;

use crate::state::Models;
use crate::theme::{with_alpha, Theme};
use crate::ui::{self, r};

use super::CustomizeDialog;

pub const ABOUT_LIMIT: usize = 700;

pub fn render(
    s: &Settings,
    draft: Option<&str>,
    focused: bool,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<CustomizeDialog>,
) -> AnyElement {
    let text = draft.unwrap_or(&s.about_you);
    let len = text.chars().count();

    let learn_card = div()
        .mt(r(22.))
        .px(r(16.))
        .py(r(14.))
        .border_1()
        .border_color(t.c.rule)
        .rounded(r(12.))
        .flex()
        .items_center()
        .gap(r(24.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(r(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.c.ink)
                        .child("Duragon learns about you"),
                )
                .child(
                    div()
                        .mt(r(3.))
                        .text_size(r(13.))
                        .line_height(relative(1.4))
                        .text_color(t.c.faint)
                        .child("When you say something lasting about yourself, like what you study or how you like feedback, it works it in here."),
                ),
        )
        .child(ui::switch("about-learn-switch", s.learn_about_you, window, cx).on_click({
            let next = !s.learn_about_you;
            move |_, _, cx| {
                Models::cloned(cx)
                    .settings
                    .update(cx, |st, cx| st.update(|v| v.learn_about_you = next, cx));
            }
        }));

    let body = if text.is_empty() {
        div()
            .text_color(with_alpha(t.c.faint, 0.8))
            .child("Nothing yet. Write what Duragon should know: what you do, what you’re working toward, how you like feedback.")
    } else {
        div().text_color(t.c.ink).child(text.to_string())
    };

    let textarea = div()
        .id("about-textarea")
        .mt(r(12.))
        .w_full()
        .min_h(r(140.))
        .px(r(16.))
        .py(r(14.))
        .border_1()
        .border_color(if focused { t.c.faint } else { t.c.rule })
        .rounded(r(12.))
        .text_size(r(14.5))
        .line_height(relative(1.6))
        .cursor_text()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.focus_about(window, cx);
                cx.stop_propagation();
            }),
        )
        .child(body);

    div()
        .flex()
        .flex_col()
        .child(
            div()
                .max_w(r(460.))
                .text_size(r(14.))
                .line_height(relative(1.5))
                .text_color(t.c.graphite)
                .child("A short paragraph Duragon keeps about you, so every note starts out knowing it. It adds to it when you tell it something about yourself. Only you can see it."),
        )
        .child(learn_card)
        .child(textarea)
        .child(
            div()
                .mt(r(12.))
                .text_size(r(12.5))
                .text_color(t.c.faint)
                .child(format!("{len} of {ABOUT_LIMIT}")),
        )
        .into_any_element()
}
