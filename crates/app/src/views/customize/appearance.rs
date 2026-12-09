//! Appearance page (`AppearancePage.svelte`, spec 4.21).
//!
//! Switching Theme (System / Light / Dark) snapshots the live frame via G1 (`start_theme_cross_fade`)
//! before updating `Settings::appearance` so the window cross-fades cleanly over 250ms `ease_theme`.
use crate::ui::KeyStop;
use duragon_core::model::{Appearance, InkColour, Lettering, Settings, TextSize};
use gpui_kit::*;

use crate::state::Models;
use crate::theme::{with_alpha, TextColor, Theme};
use crate::ui::r;
use crate::views::workspace::start_theme_cross_fade;

use super::controls::{choice_card, ghost_pill, group_head};

pub fn render(s: &Settings, t: &Theme, window: &mut Window, cx: &mut App) -> AnyElement {
    // 1. Theme
    let mut theme_row = div().flex().gap(r(10.));
    for (id, label, val) in [
        ("app-theme-system", "System", Appearance::System),
        ("app-theme-light", "Light", Appearance::Light),
        ("app-theme-dark", "Dark", Appearance::Dark),
    ] {
        theme_row = theme_row.child(choice_card(
            id,
            s.appearance == val,
            label,
            None,
            None,
            None,
            move |_, window, cx| {
                start_theme_cross_fade(window, cx);
                Models::cloned(cx)
                    .settings
                    .update(cx, |st, cx| st.update(|v| v.appearance = val, cx));
            },
            t,
            window,
            cx,
        ));
    }

    // 2. Text size
    let mut size_row = div().flex().gap(r(10.));
    for (id, label, val, sample_px) in [
        ("app-size-small", "Small", TextSize::Small, 15.0_f32),
        ("app-size-default", "Default", TextSize::Default, 16.0_f32),
        ("app-size-large", "Large", TextSize::Large, 18.0_f32),
    ] {
        let sample = div()
            .mt(r(4.))
            .text_size(px(sample_px))
            .line_height(relative(1.3))
            .text_color(t.c.ink)
            .child("A thought.")
            .into_any_element();
        size_row = size_row.child(choice_card(
            id,
            s.text_size == val,
            label,
            None,
            None,
            Some(sample),
            move |_, _, cx| {
                Models::cloned(cx)
                    .settings
                    .update(cx, |st, cx| st.update(|v| v.text_size = val, cx));
            },
            t,
            window,
            cx,
        ));
    }

    // 3. Page width
    let page_width = div()
        .mt(r(22.))
        .flex()
        .items_center()
        .justify_between()
        .gap(r(20.))
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(r(13.5))
                        .line_height(relative(1.3))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.c.ink)
                        .child("Page width"),
                )
                .child(
                    div()
                        .mt(r(3.))
                        .text_size(r(13.))
                        .line_height(relative(1.4))
                        .text_color(t.c.faint)
                        .child("Drag the two ticks above the page to change it."),
                ),
        )
        .child(ghost_pill(
            "app-width-reset",
            "Reset",
            s.page_width.is_none(),
            |_, _, cx| {
                Models::cloned(cx)
                    .settings
                    .update(cx, |st, cx| st.update(|v| v.page_width = None, cx));
            },
            t,
            window,
            cx,
        ));

    // 4. Duragon's lettering
    let serif_sample = div()
        .mt(r(4.))
        .font_family(t.font.serif)
        .text_size(r(16.))
        .line_height(relative(1.3))
        .text_color(t.c.ink)
        .child("Does this still hold?")
        .into_any_element();
    let sans_sample = div()
        .mt(r(4.))
        .font_family(t.font.sans)
        .text_size(r(15.))
        .line_height(relative(1.3))
        .text_color(t.c.ink)
        .child("Does this still hold?")
        .into_any_element();

    let lettering = div()
        .mt(r(22.))
        .flex()
        .flex_col()
        .child(group_head("Duragon’s lettering", t))
        .child(
            div()
                .flex()
                .gap(r(10.))
                .child(choice_card(
                    "app-let-own",
                    s.lettering == Lettering::Own,
                    "Duragon’s own",
                    None,
                    None,
                    Some(serif_sample),
                    |_, _, cx| {
                        Models::cloned(cx)
                            .settings
                            .update(cx, |st, cx| st.update(|v| v.lettering = Lettering::Own, cx));
                    },
                    t,
                    window,
                    cx,
                ))
                .child(choice_card(
                    "app-let-notes",
                    s.lettering == Lettering::Notes,
                    "Like your notes",
                    None,
                    None,
                    Some(sans_sample),
                    |_, _, cx| {
                        Models::cloned(cx)
                            .settings
                            .update(cx, |st, cx| st.update(|v| v.lettering = Lettering::Notes, cx));
                    },
                    t,
                    window,
                    cx,
                )),
        );

    // 5. Duragon's colour swatches
    let inks = [
        (InkColour::Ink, t.c.ink),
        (InkColour::Blue, t.c.text(TextColor::Blue)),
        (InkColour::Green, t.c.text(TextColor::Green)),
        (InkColour::Red, t.c.text(TextColor::Red)),
        (InkColour::Purple, t.c.text(TextColor::Purple)),
        (InkColour::Brown, t.c.text(TextColor::Brown)),
        (InkColour::Orange, t.c.text(TextColor::Orange)),
    ];
    let mut swatches = div().flex().items_center().gap(r(12.));
    for (ink, color) in inks {
        let selected = s.ink_colour == ink;
        let ring = if selected { t.c.ink } else { with_alpha(t.c.ink, 0.0) };
        swatches = swatches.child(
            div()
                .id(SharedString::from(format!("app-ink-{}", ink.as_str())))
                .flex()
                .items_center()
                .justify_center()
                .size(r(34.))
                .rounded_full()
                .border(px(1.5))
                .border_color(ring)
                .cursor(crate::cursors::hand())
                .button_stop(t)
                .on_click(move |_, _, cx| {
                    Models::cloned(cx)
                        .settings
                        .update(cx, |st, cx| st.update(|v| v.ink_colour = ink, cx));
                })
                .child(div().size(r(20.)).rounded_full().bg(color)),
        );
    }

    div()
        .flex()
        .flex_col()
        .child(div().flex().flex_col().child(group_head("Theme", t)).child(theme_row))
        .child(div().mt(r(22.)).flex().flex_col().child(group_head("Text size", t)).child(size_row))
        .child(page_width)
        .child(lettering)
        .child(div().mt(r(22.)).flex().flex_col().child(group_head("Duragon’s colour", t)).child(swatches))
        .into_any_element()
}
