//! Full-screen thread modal (`ThreadDialog.svelte`, spec 4.6).
//!
//! Opens via `Layers` (`Layer::Modal(Modal::ThreadFull(thread_id))`). Frosted scrim (`paper` 55%),
//! centered card `min(720, 100%)`, quote blockquote, and `ThreadCard` in `ThreadVariant::Dialog`.
//! Escape or scrim click closes.
use gpui_kit::base::FocusTrapElement;
use gpui_kit::*;

use crate::motion::{presence, Enter, VisualExt};
use crate::state::{Layer, Modal, Models};
use crate::theme::{theme, ThemeState};
use crate::ui::{self, close_button};

use super::thread_card::{ThreadCard, ThreadVariant};

pub struct ThreadDialog {
    last_thread_id: Option<String>,
    card: Option<(String, Entity<ThreadCard>)>,
    scroll: ScrollHandle,
    observed_threads: Option<(EntityId, Subscription)>,
    scope: FocusHandle,
    was_open: bool,
}

impl ThreadDialog {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.session, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        Self {
            last_thread_id: None,
            card: None,
            scroll: ScrollHandle::new(),
            observed_threads: None,
            scope: cx.focus_handle(),
            was_open: false,
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.scope.clone()
    }

    pub fn close(window: &mut Window, cx: &mut App) {
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.close(|layer| matches!(layer, Layer::Modal(Modal::ThreadFull(_))), window, cx);
        });
    }

    pub fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some((_, ref card)) = self.card {
            card.update(cx, |c, cx| c.close_menu(cx))
        } else {
            false
        }
    }
}

impl Render for ThreadDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let models = Models::get(cx).clone();
        let active_id = models
            .layers
            .read(cx)
            .stack()
            .filter_map(|l| match l {
                Layer::Modal(Modal::ThreadFull(id)) => Some(id.clone()),
                _ => None,
            })
            .last();
        let open = active_id.is_some();
        ui::take_focus_on_open(&mut self.was_open, open, &self.scope, window, cx);
        let scope = self.scope.clone();
        if let Some(id) = active_id {
            self.last_thread_id = Some(id);
        }

        let Some(scrim_v) = presence("thread-dialog-scrim", open, Enter::Veil { ms: 200 }, window, cx) else {
            self.last_thread_id = None;
            self.card = None;
            return div().into_any_element();
        };
        let card_v = presence("thread-dialog-card", open, Enter::Pop { from: 0.98, ms: 200 }, window, cx);

        let Some(tid) = self.last_thread_id.clone() else {
            return div().into_any_element();
        };
        let Some(threads) = models.session.read(cx).scope().map(|s| s.threads.clone()) else {
            return div().into_any_element();
        };
        if self.observed_threads.as_ref().map(|(id, _)| *id) != Some(threads.entity_id()) {
            self.observed_threads = Some((threads.entity_id(), cx.observe(&threads, |_, _, cx| cx.notify())));
        }
        let Some(thread) = threads.read(cx).find(&tid).cloned() else {
            return div().into_any_element();
        };

        if self.card.as_ref().is_none_or(|(id, _)| id != &tid) {
            let tid_c = tid.clone();
            let th_c = threads.clone();
            let card = cx.new(|cx| ThreadCard::new(tid_c, ThreadVariant::Dialog, th_c, cx));
            self.card = Some((tid.clone(), card));
        }

        let vw = f32::from(window.viewport_size().width);
        let vh = f32::from(window.viewport_size().height);
        let card_w = 720.0f32.min((vw - 48.0).max(320.0));
        let card_max_h = (vh - 48.0).max(200.0);

        let mut layer = div()
            .id("thread-dialog-root")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.))
            .child(
                div()
                    .id("thread-dialog-scrim-bg")
                    .absolute()
                    .inset_0()
                    .bg(t.mix.frosted)
                    .opacity(scrim_v.opacity)
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        cx.stop_propagation();
                        Self::close(window, cx);
                    }),
            );

        if let (Some(v), Some((_, card_entity))) = (card_v, self.card.as_ref()) {
            let close_btn = close_button(
                "thread-dialog-close",
                Some(Box::new(|_, window, cx| Self::close(window, cx))),
                window,
                cx,
            );

            let card = div()
                .id("thread-dialog-card-el")
                .focus_trap("thread-dialog-trap", &scope)
                .relative()
                .w(px(card_w))
                .max_h(px(card_max_h))
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .pt(px(30.))
                .px(px(34.))
                .pb(px(28.))
                .rounded(px(14.))
                .bg(t.c.paper)
                .shadow(ui::shadows(&t.shadow.lift))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().absolute().top(px(14.)).right(px(14.)).child(close_btn))
                .child(
                    div()
                        .mb(px(20.))
                        .pl(px(14.))
                        .pr(px(36.))
                        .border_l_2()
                        .border_color(t.c.rule)
                        .font_family(t.font.sans)
                        .text_size(px((f32::from(t.size.note) * 0.85).round()))
                        .line_height(relative(1.45))
                        .text_color(t.c.faint)
                        .child(thread.quote.clone()),
                )
                .child(card_entity.clone())
                .visual("thread-dialog-card-vis", v);

            layer = layer.child(card);
        }

        layer.into_any_element()
    }
}
