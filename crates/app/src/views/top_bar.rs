//! Top bar (`src/lib/components/TopBar.svelte`, spec 4.2).
//!
//! Fixed 72px header with the brand pill (hamburger + 14px duragon blot + wordmark) on the left and
//! the Chat pill button on the right. Transforms to a bordered pill once the page scrolls past 40px.
use std::f32::consts::FRAC_PI_4;

use crate::ui::KeyStop;
use gpui_kit::*;

use crate::cursors;
use crate::effects;
use crate::motion::{tokens, transition_visual, Ease, Motion, Visual};
use crate::state::{AppAction, Models};
use crate::theme::{theme, with_alpha, ThemeState};
use crate::ui::{self, icon_with_stroke, r, Icon, Stroke};
use crate::verify::test_id::{TestId, TestIdExt};

const SWAP_OPACITY: Motion = Motion::new(200, Ease::Ui);
const SWAP_TRANSFORM: Motion = Motion::new(280, Ease::Step);
const CHAT_PRESS: Motion = Motion::new(200, Ease::Ui);

/// The brand pill's right padding as it grows to 16px once the page scrolls (200ms `ease-ui`, `TopBar.svelte:44`).
fn brand_padding(scrolled: bool, window: &mut Window, cx: &mut App) -> f32 {
    transition_visual("topbar-brand-pad", Visual::SHOWN.with_offset(if scrolled { 16.0 } else { 0.0 }, 0.0), tokens::PILL, window, cx).offset.x.into()
}

/// The Chat button leaving to 0.9 and returning, `TopBar.svelte:92-96`: 200ms `ease-ui`.
fn chat_away(opacity: f32, away: bool, window: &mut Window, cx: &mut App) -> Visual {
    transition_visual("topbar-chat-state", Visual::SHOWN.with_opacity(opacity).with_scale(if away { 0.9 } else { 1.0 }), CHAT_PRESS, window, cx)
}

/// The hamburger's left margin jumps to 4px with the scrolled pill; `TopBar.svelte:52` gives it no transition.
fn hamburger_margin(scrolled: bool) -> f32 {
    if scrolled { 4.0 } else { 0.0 }
}

pub struct TopBar;

impl TopBar {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.layout, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.keymap, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        Self
    }
}

impl Render for TopBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let models = Models::get(cx).clone();
        let sidebar_open = models.layers.read(cx).sidebar_open();
        let chat_open = models.layers.read(cx).chat_open();
        let scrolled = models.layout.read(cx).scrolled;
        let _chat_hint = models.keymap.read(cx).label_for(AppAction::ToggleChat);

        // Brand pill transition on scroll (200ms ease-ui; padding snaps under reduced motion).
        let pill_border = ui::color(
            "topbar-brand-border",
            if scrolled { t.c.rule } else { with_alpha(t.c.rule, 0.0) },
            tokens::PILL,
            window,
            cx,
        );
        let pill_bg = ui::color(
            "topbar-brand-bg",
            if scrolled { t.c.paper } else { with_alpha(t.c.paper, 0.0) },
            tokens::PILL,
            window,
            cx,
        );
        let pill_pad = brand_padding(scrolled, window, cx);

        // Hamburger hover + icon swap (Menu <-> X).
        let ham_id = TestId::TopBarSidebar.element_id();
        let (ham_hover, on_ham_hover) = ui::hover(&ham_id, window, cx);
        let ham_opacity = transition_visual(
            "topbar-ham-opacity",
            Visual::SHOWN.with_opacity(if ham_hover { 0.7 } else { 1.0 }),
            tokens::UI,
            window,
            cx,
        )
        .opacity;

        let menu_op = transition_visual(
            "topbar-menu-op",
            Visual::SHOWN.with_opacity(if sidebar_open { 0.0 } else { 1.0 }),
            SWAP_OPACITY,
            window,
            cx,
        )
        .opacity;
        let menu_tr = transition_visual(
            "topbar-menu-tr",
            Visual {
                rotate: if sidebar_open { -FRAC_PI_4 } else { 0.0 },
                scale: if sidebar_open { 0.8 } else { 1.0 },
                ..Visual::SHOWN
            },
            SWAP_TRANSFORM,
            window,
            cx,
        );
        let close_op = transition_visual(
            "topbar-close-op",
            Visual::SHOWN.with_opacity(if sidebar_open { 1.0 } else { 0.0 }),
            SWAP_OPACITY,
            window,
            cx,
        )
        .opacity;
        let close_tr = transition_visual(
            "topbar-close-tr",
            Visual {
                rotate: if sidebar_open { 0.0 } else { -FRAC_PI_4 },
                scale: if sidebar_open { 1.0 } else { 0.8 },
                ..Visual::SHOWN
            },
            SWAP_TRANSFORM,
            window,
            cx,
        );

        let hamburger_el = div()
            .test_id(TestId::TopBarSidebar)
            .relative()
            .flex_none()
            .size(r(32.))
            .mr(r(2.))
            .ml(px(hamburger_margin(scrolled)))
            .text_color(t.c.graphite)
            .opacity(ham_opacity)
            .cursor(cursors::hand())
            .on_hover(on_ham_hover)
            .button_stop(&t).on_click(|_, window, cx| {
                Models::cloned(cx).session.update(cx, |s, cx| s.toggle_sidebar(window, cx));
            })
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(menu_op)
                    .child(
                        icon_with_stroke(Icon::Menu, r(18. * menu_tr.scale), Stroke::W16)
                            .text_color(t.c.graphite)
                            .with_transformation(Transformation::rotate(radians(menu_tr.rotate))),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(close_op)
                    .child(
                        icon_with_stroke(Icon::X, r(18. * close_tr.scale), Stroke::W16)
                            .text_color(t.c.graphite)
                            .with_transformation(Transformation::rotate(radians(close_tr.rotate))),
                    ),
            );
        let hamburger = ui::pressable(&ham_id, 0.97, tokens::PRESS, hamburger_el, window, cx);

        let brand = div()
            .flex()
            .items_start()
            .gap(px(7.))
            .h(px(32.))
            .ml(px(-1.))
            .pl(px(1.))
            .pr(px(pill_pad))
            .rounded_full()
            .border(t.size.border_thickness)
            .border_color(pill_border)
            .bg(pill_bg)
            .child(hamburger)
            .child(div().mt(px(8.)).flex().child(effects::blot("duragon", r(14.), t.c.riddle)))
            .child(
                div()
                    .font_family(t.font.small_caps)
                    .text_size(px(18.))
                    .font_weight(FontWeight(500.0))
                    .line_height(px(32.))
                    .letter_spacing(relative(0.075))
                    .ml(px(3.))
                    .text_color(t.c.ink)
                    .child("duragon."),
            );

        // Chat button (right): 36px pill, 0.97 press (200ms ease-ui), hides to opacity 0 / scale 0.9 when chat opens.
        let chat_id = TestId::TopBarChat.element_id();
        let (chat_hover, on_chat_hover) = ui::hover(&chat_id, window, cx);
        let chat_bg = ui::color(
            "topbar-chat-bg",
            if chat_open { t.c.riddle_wash } else { with_alpha(t.c.riddle_wash, 0.0) },
            tokens::UI,
            window,
            cx,
        );
        let chat_border = ui::color(
            "topbar-chat-border",
            if chat_hover { t.c.ink } else { t.c.rule },
            tokens::UI,
            window,
            cx,
        );
        let chat_target_opacity = if chat_open {
            0.0
        } else if chat_hover {
            0.75
        } else {
            1.0
        };
        let chat_v = chat_away(chat_target_opacity, chat_open, window, cx);
        let mut chat_btn = div()
            .test_id(TestId::TopBarChat)
            .flex()
            .flex_none()
            .items_center()
            .gap(r(8.))
            .h(r(36.))
            .px(r(14.))
            .rounded_full()
            .border(t.size.border_thickness)
            .border_color(chat_border)
            .bg(chat_bg)
            .font_family(t.font.small_caps)
            .text_size(r(15.))
            .font_weight(FontWeight(500.0))
            .letter_spacing(relative(0.075))
            .text_color(t.c.ink)
            .opacity(chat_v.opacity)
            .child(effects::blot("duragon", r(13.), t.c.riddle))
            .child("Chat");
        if !chat_open {
            chat_btn = chat_btn.cursor(cursors::hand()).on_hover(on_chat_hover).button_stop(&t).on_click(|_, window, cx| {
                Models::cloned(cx).session.update(cx, |s, cx| s.toggle_chat(window, cx));
            });
        }
        let chat_btn = if chat_open { chat_btn.into_any_element() } else { ui::pressable(&chat_id, 0.97, CHAT_PRESS, chat_btn, window, cx) };
        let chat_el = crate::motion::scale_box("topbar-chat-away-scale", chat_v.scale, chat_btn);

        let mut bar = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(t.size.top_bar)
            .pt(px(20.))
            .pr(px(23.))
            .pl(px(24.))
            .flex()
            .items_start()
            .gap(px(7.))
            .child(brand);
        if chat_v.opacity > 0.001 || !chat_open {
            bar = bar.child(div().ml_auto().child(chat_el));
        }
        bar
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;
    use crate::motion::testkit::{assert_close, Rig};

    /// `TopBar.svelte:44,52`: the brand padding eases in 200ms `ease-ui`; the hamburger's margin has no transition.
    #[test]
    fn scrolling_eases_the_brand_padding_but_jumps_the_hamburger_margin() {
        let mut rig = Rig::new(false, |scrolled, window, cx| (brand_padding(scrolled, window, cx), hamburger_margin(scrolled)));
        let pad = rig.quartiles(true, 200, |v| v.0);
        let margin = [rig.frame().1, rig.at(50).1, rig.at(50).1, rig.at(100).1];
        let q = |f: f32| Ease::Ui.sample(f);
        assert_close("padding", &pad, &[0.0, 16.0 * q(0.25), 16.0 * q(0.5), 16.0]);
        assert_close("margin", &margin, &[4.0; 4]);
    }

    /// The button returning as the chat closes grows from 0.9 and fades in; reduced motion keeps only the fade.
    #[test]
    fn the_chat_button_returns_from_90_percent_scale() {
        let q = |f: f32| Ease::Ui.sample(f);
        let mut rig = Rig::new(false, |open, window, cx| chat_away(1.0, !open, window, cx));
        rig.quartiles(false, 200, |v| v.scale);
        let scale = rig.quartiles(true, 200, |v| v.scale);
        assert_close("scale", &scale, &[0.9, 0.9 + 0.1 * q(0.25), 0.9 + 0.1 * q(0.5), 1.0]);
        let mut rig = Rig::new(true, |open, window, cx| chat_away(1.0, !open, window, cx));
        rig.quartiles(false, 200, |v| v.scale);
        assert_close("scale rm", &rig.quartiles(true, 200, |v| v.scale), &[1.0; 4]);
    }
}
