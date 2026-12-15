//! Minds page (`MindsPage.svelte`, spec 4.21).
use crate::ui::KeyStop;
use duragon_core::model::Riddler;
use gpui_kit::*;

use crate::effects::blot::blot;
use crate::motion::tokens;
use crate::state::{Layer, MindTarget, Modal, Models};
use crate::theme::{with_alpha, Theme};
use crate::ui::{self, r};

pub fn render(minds: &[Riddler], t: &Theme, window: &mut Window, cx: &mut App) -> AnyElement {
    let builtin: Vec<&Riddler> = minds.iter().filter(|m| m.builtin).collect();
    let yours: Vec<&Riddler> = minds.iter().filter(|m| !m.builtin).collect();

    let head = div()
        .flex()
        .items_start()
        .justify_between()
        .gap(r(24.))
        .child(
            div()
                .max_w(r(410.))
                .text_size(r(14.))
                .line_height(relative(1.5))
                .text_color(t.c.graphite)
                .child("Minds that read your notes, each with its own way of asking. Pick one for any note from the line above its title."),
        )
        .child(ui::pressable(
            &"minds-new-btn".into(),
            0.97,
            tokens::PRESS,
            div()
                .id("minds-new-btn")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .h(r(36.))
                .px(r(16.))
                .rounded_full()
                .bg(t.c.ink)
                .text_color(t.c.paper)
                .text_size(r(13.5))
                .cursor(crate::cursors::hand())
                .button_stop(t).on_click(|_, window, cx| {
                    Models::cloned(cx).layers.update(cx, |l, cx| {
                        l.open(Layer::Modal(Modal::Mind(MindTarget::New { assign: false })), window, cx);
                    });
                })
                .child("New Mind"),
            window,
            cx,
        ));

    let mut builtin_list = div().mt(r(24.)).flex().flex_col().gap(r(18.));
    for m in builtin {
        builtin_list = builtin_list.child(
            div()
                .flex()
                .items_start()
                .gap(r(12.))
                .child(div().mt(r(5.)).child(blot("duragon", r(15.), t.c.riddle)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().text_size(r(14.5)).line_height(relative(1.4)).text_color(t.c.ink).child(m.name.clone()))
                        .child(
                            div()
                                .mt(r(2.))
                                .text_size(r(13.5))
                                .line_height(relative(1.45))
                                .text_color(t.c.graphite)
                                .child(m.description.clone()),
                        ),
                ),
        );
    }

    let yours_section = if yours.is_empty() {
        div()
            .mt(r(16.))
            .text_size(r(14.))
            .line_height(relative(1.5))
            .text_color(t.c.graphite)
            .child("None yet. Start from a staff engineer, an editor, a tutor, or write your own.")
    } else {
        let mut list = div().mt(r(24.)).flex().flex_col().gap(r(18.));
        for m in yours {
            let id = m.id.clone();
            let btn_id = ElementId::Name(format!("mind-edit-{id}").into());
            let (hov, on_hov) = ui::hover(&btn_id, window, cx);
            let bg = ui::color(
                (btn_id.clone(), "bg"),
                if hov { t.c.riddle_wash } else { with_alpha(t.c.riddle_wash, 0.0) },
                tokens::UI,
                window,
                cx,
            );
            let fg = ui::color((btn_id.clone(), "fg"), if hov { t.c.ink } else { t.c.graphite }, tokens::UI, window, cx);
            list = list.child(
                div()
                    .flex()
                    .items_start()
                    .gap(r(12.))
                    .child(div().mt(r(5.)).child(blot(&m.id, r(15.), t.c.riddle)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().text_size(r(14.5)).line_height(relative(1.4)).text_color(t.c.ink).child(m.name.clone()))
                            .child(
                                div()
                                    .mt(r(2.))
                                    .text_size(r(13.5))
                                    .line_height(relative(1.45))
                                    .text_color(t.c.graphite)
                                    .child(m.description.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id(btn_id)
                            .flex()
                            .items_center()
                            .h(r(30.))
                            .px(r(12.))
                            .mt(r(3.))
                            .rounded(r(8.))
                            .bg(bg)
                            .text_size(r(13.5))
                            .text_color(fg)
                            .cursor(crate::cursors::hand())
                            .on_hover(on_hov)
                            .button_stop(t)
                            .on_click(move |_, window, cx| {
                                Models::cloned(cx).layers.update(cx, |l, cx| {
                                    l.open(Layer::Modal(Modal::Mind(MindTarget::Edit(id.clone()))), window, cx);
                                });
                            })
                            .child("Edit"),
                    ),
            );
        }
        list
    };

    div()
        .flex()
        .flex_col()
        .child(head)
        .child(builtin_list)
        .child(div().mt(r(34.)).text_size(r(13.)).text_color(t.c.faint).child("Yours"))
        .child(yours_section)
        .into_any_element()
}
