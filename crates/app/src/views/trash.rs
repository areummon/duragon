//! Trash dialog (`src/lib/components/TrashDialog.svelte`, spec 4.19).
//!
//! Lists trashed notes from `duragon-core`, supports Restore (returns note to library),
//! Delete for good (with inline confirmation), and Empty trash (with footer confirmation).
use crate::ui::KeyStop;
use duragon_core::model::{NoteId, TrashedNote};
use gpui_kit::base::FocusTrapElement;
use gpui_kit::*;

use crate::motion::{presence, tokens, Enter, VisualExt};
use crate::services::Services;
use crate::state::{Layer, LayersEvent, Modal, Models, SessionEvent};
use crate::theme::{theme, TextColor, Theme, ThemeState};
use crate::ui::{self, icon_with_stroke, r, Icon, Stroke};
use crate::verify::test_id::{TestId, TestIdExt};

use super::time_fmt::{format_trash_when, local_utc_offset_secs, now_ms};

use std::time::Duration;

const ROW_FOLD_MS: u64 = 200;

/// Drops leaving rows once their 200ms fold has finished, or immediately under reduced motion.
pub fn prune_leaving<T>(
    leaving: &mut Vec<(usize, T, std::time::Instant)>,
    now: std::time::Instant,
    reduced_motion: bool,
) {
    if reduced_motion {
        leaving.clear();
    } else {
        let fold = Duration::from_millis(ROW_FOLD_MS);
        leaving.retain(|(_, _, at)| now.saturating_duration_since(*at) < fold);
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TrashAsk {
    Row(NoteId),
    All(Vec<NoteId>),
}

pub struct TrashDialog {
    notes: Vec<TrashedNote>,
    /// Rows that left the list, with where they stood and when, so they can fold away (`out:unfold` 200ms).
    leaving: Vec<(usize, TrashedNote, std::time::Instant)>,
    unreadable: usize,
    loaded: bool,
    asking: Option<TrashAsk>,
    busy: bool,
    load_seq: u64,
    scroll: ScrollHandle,
    scope: FocusHandle,
    was_open: bool,
}

impl TrashDialog {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();

        cx.subscribe_in(&models.layers, window, |this, _, event, _, cx| match event {
            LayersEvent::Opened(Layer::Modal(Modal::Trash)) => {
                this.asking = None;
                this.loaded = false;
                this.notes.clear();
                this.leaving.clear();
                this.unreadable = 0;
                this.load_trash(cx);
            }
            LayersEvent::Closed(Layer::Modal(Modal::Trash)) => {
                this.asking = None;
            }
            _ => {}
        })
        .detach();
        cx.subscribe(&models.session, |this, _, event: &SessionEvent, cx| match event {
            SessionEvent::NoteRestored => {
                if Models::get(cx).layers.read(cx).is_open(&Layer::Modal(Modal::Trash)) {
                    this.load_trash(cx);
                }
            }
        })
        .detach();

        Self {
            notes: Vec::new(),
            leaving: Vec::new(),
            unreadable: 0,
            loaded: false,
            asking: None,
            busy: false,
            load_seq: 0,
            scroll: ScrollHandle::new(),
            scope: cx.focus_handle(),
            was_open: false,
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.scope.clone()
    }

    pub fn notes(&self) -> &[TrashedNote] {
        &self.notes
    }

    pub fn loaded(&self) -> bool {
        self.loaded
    }

    pub fn asking(&self) -> Option<&TrashAsk> {
        self.asking.as_ref()
    }

    /// Escape cancels an active confirmation prompt before closing the dialog (spec 4.19).
    pub fn handle_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.asking.is_some() {
            self.asking = None;
            cx.notify();
            return true;
        }
        false
    }

    pub fn ask_row(&mut self, id: NoteId, cx: &mut Context<Self>) {
        self.asking = Some(TrashAsk::Row(id));
        cx.notify();
    }

    pub fn ask_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<NoteId> = self.notes.iter().map(|n| n.id).collect();
        if !ids.is_empty() {
            self.asking = Some(TrashAsk::All(ids));
            cx.notify();
        }
    }

    pub fn cancel_ask(&mut self, cx: &mut Context<Self>) {
        self.asking = None;
        cx.notify();
    }

    pub fn load_trash(&mut self, cx: &mut Context<Self>) {
        self.load_seq = self.load_seq.wrapping_add(1);
        let seq = self.load_seq;
        let task = Services::query(cx, |s| s.trash.list());
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |d, cx| {
                if d.load_seq != seq {
                    return;
                }
                match res {
                    Ok(list) => {
                        if theme(cx).reduced_motion {
                            d.leaving.clear();
                        } else {
                            let now = cx.background_executor().now();
                            for (i, old) in d.notes.iter().enumerate() {
                                if !list.notes.iter().any(|n| n.id == old.id) {
                                    d.leaving.push((i, old.clone(), now));
                                }
                            }
                        }
                        d.notes = list.notes;
                        d.unreadable = list.unreadable;
                        d.loaded = true;
                    }
                    Err(_) => {
                        d.loaded = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn restore(&mut self, id: NoteId, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        cx.notify();
        let task = Services::query(cx, move |s| s.trash.restore(&id));
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            cx.update(|cx| {
                let models = Models::get(cx).clone();
                match outcome {
                    Ok(meta) => {
                        models.library.update(cx, |lib, cx| lib.upsert(meta, cx));
                    }
                    Err(_) => {
                        models.toasts.update(cx, |t, cx| t.show("That note couldn’t be restored.", None, cx));
                    }
                }
            });
            let _ = this.update(cx, |d, cx| {
                d.busy = false;
                d.asking = None;
                d.load_trash(cx);
            });
        })
        .detach();
    }

    pub fn delete_forever(&mut self, ids: Vec<NoteId>, cx: &mut Context<Self>) {
        if self.busy || ids.is_empty() {
            return;
        }
        self.busy = true;
        cx.notify();
        let task = Services::query(cx, move |s| s.trash.delete_forever(&ids));
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            if outcome.is_err() {
                cx.update(|cx| {
                    Models::cloned(cx).toasts.update(cx, |t, cx| t.show("That note couldn’t be deleted.", None, cx));
                });
            }
            let _ = this.update(cx, |d, cx| {
                d.busy = false;
                d.asking = None;
                d.load_trash(cx);
            });
        })
        .detach();
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.close(|layer| matches!(layer, Layer::Modal(Modal::Trash)), window, cx);
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_quiet_btn(
        &self,
        test_id: TestId,
        label: impl Into<SharedString>,
        danger: bool,
        emphasized: bool,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        t: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = test_id.element_id();
        let btn_id = id.clone();
        let (hovered, on_hover) = ui::hover(&id, window, cx);
        let fg_target = if danger {
            t.c.text(TextColor::Red)
        } else if hovered || emphasized {
            t.c.ink
        } else {
            t.c.graphite
        };
        let bg_target = if hovered || emphasized {
            t.c.riddle_wash
        } else {
            crate::theme::with_alpha(t.c.riddle_wash, 0.0)
        };
        let fg = ui::color((id.clone(), "fg"), fg_target, tokens::UI, window, cx);
        let bg = ui::color((id, "bg"), bg_target, tokens::UI, window, cx);
        let disabled = self.busy;
        let btn = div()
            .test_id(test_id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(r(30.))
            .px(r(10.))
            .rounded(r(8.))
            .bg(bg)
            .text_size(r(13.5))
            .line_height(relative(1.0))
            .text_color(fg)
            .on_hover(on_hover)
            .child(label.into());
        if disabled {
            btn.opacity(0.45).into_any_element()
        } else {
            let btn = btn.cursor(crate::cursors::hand()).button_stop(t).on_click(cx.listener(move |this, _, window, cx| {
                on_click(this, window, cx);
            }));
            ui::pressable(&btn_id, 0.97, tokens::PRESS, btn, window, cx)
        }
    }
}

impl Render for TrashDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = Models::get(cx).layers.read(cx).has(|l| matches!(l, Layer::Modal(Modal::Trash)));
        ui::take_focus_on_open(&mut self.was_open, open, &self.scope, window, cx);
        let scope = self.scope.clone();
        let Some(scrim_v) = presence("trash-scrim", open, Enter::Veil { ms: 200 }, window, cx) else {
            return div().into_any_element();
        };
        let card_v = presence("trash-card", open, Enter::Pop { from: 0.98, ms: 200 }, window, cx);

        let t = theme(cx);
        let viewport = window.viewport_size();
        let vw = f32::from(viewport.width);
        let vh = f32::from(viewport.height);
        let card_w = 560.0f32.min(vw - 48.0).max(280.0);
        let max_h = (vh - 48.0).max(200.0);
        let now = now_ms();
        let offset = local_utc_offset_secs();

        let mut layer = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.))
            .child(
                div()
                    .id("trash-scrim-bg")
                    .absolute()
                    .inset_0()
                    .bg(t.mix.frosted)
                    .opacity(scrim_v.opacity)
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.close(window, cx);
                        }),
                    ),
            );

        if let Some(cv) = card_v {
            // 28x28 close button at top 16 / right 16 (TrashDialog.svelte:135-141).
            let close_id = ElementId::Name("trash-close".into());
            let (close_hov, on_close_hov) = ui::hover(&close_id, window, cx);
            let close_bg = ui::color("trash-close-bg", if close_hov { t.c.riddle_wash } else { t.c.shelf }, tokens::UI, window, cx);
            let close_border = ui::color(
                "trash-close-border",
                if close_hov { t.mix.close_hover_border } else { t.c.rule },
                tokens::UI,
                window,
                cx,
            );
            let close_fg = ui::color("trash-close-fg", if close_hov { t.c.ink } else { t.c.graphite }, tokens::UI, window, cx);
            let close_btn = div()
                .id(close_id)
                .absolute()
                .top(r(16.))
                .right(r(16.))
                .size(r(28.))
                .rounded(r(8.))
                .border_1()
                .border_color(close_border)
                .bg(close_bg)
                .flex()
                .items_center()
                .justify_center()
                .cursor(crate::cursors::hand())
                .on_hover(on_close_hov)
                .button_stop(&t).on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
                .child(icon_with_stroke(Icon::X, r(16.), Stroke::W15).text_color(close_fg));

            let mut card = div()
                .test_id(TestId::TrashDialog)
                .focus_trap("trash-trap", &scope)
                .relative()
                .w(r(card_w))
                .max_h(r(max_h))
                .pt(r(26.))
                .rounded(r(14.))
                .bg(t.c.paper)
                .shadow(ui::shadows(&t.shadow.lift))
                .text_size(r(14.))
                .line_height(relative(1.4))
                .text_color(t.c.ink)
                .flex()
                .flex_col()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .px(r(32.))
                        .text_size(r(19.))
                        .line_height(relative(1.3))
                        .font_weight(FontWeight::MEDIUM)
                        .child("Trash"),
                )
                .child(
                    div()
                        .mt(r(4.))
                        .px(r(32.))
                        .pb(r(18.))
                        .text_size(r(13.5))
                        .line_height(relative(1.45))
                        .text_color(t.c.faint)
                        .child("Deleted notes stay here until you restore them or delete them for good."),
                );

            if self.loaded && self.notes.is_empty() {
                card = card.child(
                    div()
                        .pt(r(14.))
                        .px(r(32.))
                        .pb(r(30.))
                        .text_color(t.c.graphite)
                        .child("The trash is empty."),
                );
            } else if !self.notes.is_empty() {
                let mut list = div()
                    .id("trash-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .px(r(22.))
                    .flex()
                    .flex_col();

                let now_i = cx.background_executor().now();
                prune_leaving(&mut self.leaving, now_i, t.reduced_motion);
                let mut rows: Vec<(TrashedNote, bool)> = self.notes.iter().cloned().map(|n| (n, true)).collect();
                for (i, n, _) in &self.leaving {
                    rows.insert((*i).min(rows.len()), (n.clone(), false));
                }
                for (note, present) in rows {
                    let asking_this = matches!(self.asking, Some(TrashAsk::Row(ref id)) if *id == note.id);
                    let id_str = note.id.to_string();
                    let title = if note.title.is_empty() { "Untitled".to_string() } else { note.title.clone() };
                    let subtitle = if asking_this {
                        "Delete this note for good?".to_string()
                    } else {
                        format_trash_when(note.deleted_at, now, offset)
                    };

                    let (swap_key, swap_v) = crate::motion::on_switch(&format!("trash-row-{}", note.id), &asking_this.to_string(), Enter::Veil { ms: 150 }, window, cx);
                    let mut row = div()
                        .flex()
                        .items_center()
                        .gap(r(4.))
                        .py(r(10.))
                        .pl(r(10.))
                        .border_t_1()
                        .border_color(t.c.rule)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .mr(r(10.))
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_size(r(14.5))
                                        .line_height(relative(1.35))
                                        .text_color(t.c.ink)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .mt(r(1.))
                                        .text_size(r(13.))
                                        .line_height(relative(1.35))
                                        .text_color(t.c.faint)
                                        .child(subtitle)
                                        .visual(SharedString::from(format!("{swap_key}-sub")), swap_v)
                                ),
                        );

                    let nid = note.id;
                    let mut actions = div().flex().items_center().gap(r(4.));
                    if asking_this {
                        actions = actions
                            .child(self.render_quiet_btn(
                                TestId::TrashConfirmDelete(id_str.clone()),
                                "Delete",
                                true,
                                false,
                                move |this, _, cx| this.delete_forever(vec![nid], cx),
                                &t,
                                window,
                                cx,
                            ))
                            .child(self.render_quiet_btn(
                                TestId::TrashKeep(id_str),
                                "Keep it",
                                false,
                                true,
                                |this, _, cx| this.cancel_ask(cx),
                                &t,
                                window,
                                cx,
                            ));
                    } else {
                        actions = actions
                            .child(self.render_quiet_btn(
                                TestId::TrashRestore(id_str.clone()),
                                "Restore",
                                false,
                                false,
                                move |this, _, cx| this.restore(nid, cx),
                                &t,
                                window,
                                cx,
                            ))
                            .child(self.render_quiet_btn(
                                TestId::TrashDelete(id_str),
                                "Delete for good",
                                false,
                                false,
                                move |this, _, cx| this.ask_row(nid, cx),
                                &t,
                                window,
                                cx,
                            ));
                    }
                    row = row.child(actions.visual(swap_key, swap_v));

                    let fold_v = crate::motion::transition_visual(
                        SharedString::from(format!("trash-row-{}", note.id)),
                        crate::motion::Visual::SHOWN.with_reveal(if present { 1.0 } else { 0.0 }).with_opacity(if present { 1.0 } else { 0.0 }),
                        crate::motion::Motion::new(ROW_FOLD_MS as u32, crate::motion::Ease::QuintOut),
                        window,
                        cx,
                    );
                    list = list.child(row.visual(SharedString::from(format!("trash-row-vis-{}", note.id)), fold_v));
                }

                card = card.child(list);
            }

            if self.unreadable > 0 {
                let msg = if self.unreadable == 1 {
                    "One file here can’t be read by this Duragon, so it was left as it is.".to_string()
                } else {
                    format!("{} files here can’t be read by this Duragon, so they were left as they are.", self.unreadable)
                };
                card = card.child(
                    div()
                        .py(r(12.))
                        .px(r(32.))
                        .border_t_1()
                        .border_color(t.c.rule)
                        .text_size(r(13.))
                        .line_height(relative(1.45))
                        .text_color(t.c.faint)
                        .child(msg),
                );
            }

            if !self.notes.is_empty() {
                let (foot_key, foot_v) = crate::motion::on_switch("trash-foot", &matches!(self.asking, Some(TrashAsk::All(_))).to_string(), Enter::Veil { ms: 150 }, window, cx);
                let mut foot = div()
                    .flex()
                    .items_center()
                    .gap(r(4.))
                    .pt(r(10.))
                    .pr(r(22.))
                    .pb(r(12.))
                    .pl(r(32.))
                    .border_t_1()
                    .border_color(t.c.rule);

                if let Some(TrashAsk::All(ids)) = self.asking.clone() {
                    let prompt = if ids.len() == 1 {
                        "Delete this note for good?".to_string()
                    } else {
                        format!("Delete {} notes for good?", ids.len())
                    };
                    let keep_label = if ids.len() == 1 { "Keep it" } else { "Keep them" };
                    foot = foot
                        .child(div().flex_1().text_size(r(13.5)).text_color(t.c.graphite).child(prompt))
                        .child(self.render_quiet_btn(
                            TestId::TrashConfirmDelete("all".into()),
                            "Delete",
                            true,
                            false,
                            move |this, _, cx| this.delete_forever(ids.clone(), cx),
                            &t,
                            window,
                            cx,
                        ))
                        .child(self.render_quiet_btn(
                            TestId::TrashKeep("all".into()),
                            keep_label,
                            false,
                            true,
                            |this, _, cx| this.cancel_ask(cx),
                            &t,
                            window,
                            cx,
                        ));
                } else {
                    foot = foot
                        .child(div().flex_1())
                        .child(self.render_quiet_btn(
                            TestId::TrashEmpty,
                            "Empty trash",
                            false,
                            false,
                            |this, _, cx| this.ask_all(cx),
                            &t,
                            window,
                            cx,
                        ));
                }

                card = card.child(foot.visual(foot_key, foot_v));
            }

            card = card.child(close_btn);
            layer = layer.child(card.visual("trash-card-visual", cv));
        }

        layer.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;
    use std::time::{Duration, Instant};

    use super::{prune_leaving, ROW_FOLD_MS};

    #[test]
    fn prune_leaving_drops_immediately_under_reduced_motion() {
        let t0 = Instant::now();
        let mut leaving = vec![(0, "note-1", t0)];

        // Normal motion keeps the leaving row for 200ms, then drops it.
        prune_leaving(&mut leaving, t0 + Duration::from_millis(100), false);
        assert_eq!(leaving.len(), 1);
        prune_leaving(&mut leaving, t0 + Duration::from_millis(ROW_FOLD_MS), false);
        assert!(leaving.is_empty());

        // Reduced motion drops leaving rows immediately at elapsed = 0ms.
        let mut leaving_rm = vec![(0, "note-2", t0)];
        prune_leaving(&mut leaving_rm, t0, true);
        assert!(leaving_rm.is_empty(), "reduced motion must not hold leaving rows for 200ms");
    }
}
