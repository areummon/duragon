//! History / Revisions dialog (`src/lib/components/HistoryDialog.svelte`, spec 4.20).
//!
//! Lists saved snapshots for the open note from `duragon-core`, previews the selected revision's
//! body (with its title line stripped), supports Up/Down selection, and restores a draft via `Session`.
use crate::ui::KeyStop;
use duragon_core::model::NoteRevision;
use gpui_kit::base::FocusTrapElement;
use gpui_kit::*;

use crate::motion::{presence, tokens, Enter, VisualExt};
use crate::services::Services;
use crate::state::{Layer, LayersEvent, Modal, Models};
use crate::theme::{theme, ThemeState};
use crate::ui::{self, close_button};
use crate::verify::test_id::{TestId, TestIdExt};

use super::time_fmt::{format_history_when, local_utc_offset_secs, now_ms};

pub struct HistoryDialog {
    focus: FocusHandle,
    revisions: Vec<NoteRevision>,
    selected_id: Option<String>,
    loaded: bool,
    restoring: bool,
    load_seq: u64,
    list_scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
}

impl HistoryDialog {
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        let focus = cx.focus_handle();

        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();

        cx.subscribe_in(&models.layers, window, |this, _, event, window, cx| {
            if let LayersEvent::Opened(Layer::Modal(Modal::History)) = event {
                window.focus(&this.focus, cx);
                this.load_for_open_note(cx);
            }
        })
        .detach();

        Self {
            focus,
            revisions: Vec::new(),
            selected_id: None,
            loaded: false,
            restoring: false,
            load_seq: 0,
            list_scroll: ScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
        }
    }

    pub fn revisions(&self) -> &[NoteRevision] {
        &self.revisions
    }

    pub fn selected(&self) -> Option<&NoteRevision> {
        self.selected_id
            .as_deref()
            .and_then(|id| self.revisions.iter().find(|r| r.id == id))
            .or_else(|| self.revisions.first())
    }

    pub fn select(&mut self, id: String, cx: &mut Context<Self>) {
        self.selected_id = Some(id);
        cx.notify();
    }

    pub fn load_for_open_note(&mut self, cx: &mut Context<Self>) {
        let Some(note_id) = Models::get(cx).session.read(cx).open_note_id().map(String::from) else {
            self.revisions.clear();
            self.selected_id = None;
            self.loaded = true;
            cx.notify();
            return;
        };
        self.load_seq = self.load_seq.wrapping_add(1);
        let seq = self.load_seq;
        self.loaded = false;
        self.restoring = false;
        self.revisions.clear();
        self.selected_id = None;
        let id_for_db = note_id.clone();
        let task = Services::query(cx, move |s| s.db.list_revisions(&id_for_db));
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |h, cx| {
                if h.load_seq != seq || Models::get(cx).session.read(cx).open_note_id() != Some(note_id.as_str()) {
                    return;
                }
                if let Ok(list) = res {
                    h.selected_id = list.first().map(|r| r.id.clone());
                    h.revisions = list;
                }
                h.loaded = true;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn restore_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restoring {
            return;
        }
        let Some(rev) = self.selected().cloned() else {
            return;
        };
        self.restoring = true;
        cx.notify();
        let restored = Models::cloned(cx).session.update(cx, |s, cx| s.restore_revision(rev.id, window, cx));
        cx.spawn(async move |this, cx| {
            restored.await;
            let _ = this.update(cx, |h, cx| {
                h.restoring = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn restoring(&self) -> bool {
        self.restoring
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.close(|layer| matches!(layer, Layer::Modal(Modal::History)), window, cx);
        });
    }

    fn on_key_down(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.revisions.len() < 2 {
            return;
        }
        let cur = self
            .selected()
            .and_then(|s| self.revisions.iter().position(|r| r.id == s.id))
            .unwrap_or(0);
        match e.keystroke.key.as_str() {
            "down" | "arrowdown" => {
                let next = (cur + 1).min(self.revisions.len() - 1);
                self.selected_id = Some(self.revisions[next].id.clone());
                cx.stop_propagation();
                cx.notify();
            }
            "up" | "arrowup" => {
                let prev = cur.saturating_sub(1);
                self.selected_id = Some(self.revisions[prev].id.clone());
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }
}

fn preview_body(rev: &NoteRevision) -> String {
    let title = rev.title.trim();
    let plain = rev.plain.as_str();
    if !title.is_empty() && (plain == title || plain.starts_with(&format!("{title}\n"))) {
        plain[title.len()..].trim_start_matches('\n').to_string()
    } else {
        plain.to_string()
    }
}

impl Render for HistoryDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = Models::get(cx).layers.read(cx).has(|l| matches!(l, Layer::Modal(Modal::History)));
        let Some(scrim_v) = presence("history-scrim", open, Enter::Veil { ms: 200 }, window, cx) else {
            return div().into_any_element();
        };
        let card_v = presence("history-card", open, Enter::Pop { from: 0.98, ms: 200 }, window, cx);

        let t = theme(cx);
        let viewport = window.viewport_size();
        let vw = f32::from(viewport.width);
        let vh = f32::from(viewport.height);
        let is_empty = self.loaded && self.revisions.is_empty();
        let narrow = vw < 620.0;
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
                    .id("history-scrim-bg")
                    .absolute()
                    .inset_0()
                    .bg(t.c.veil)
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
            let on_close: ui::ClickHandler = Box::new(|_, window, cx| {
                Models::cloned(cx).layers.update(cx, |l, cx| {
                    l.close(|layer| matches!(layer, Layer::Modal(Modal::History)), window, cx);
                });
            });
            let close_btn = close_button("history-close", Some(on_close), window, cx);

            let card = if is_empty {
                let card_w = 460.0f32.min(vw - 48.0).max(260.0);
                div()
                    .test_id(TestId::HistoryDialog)
                    .focus_trap("history-trap", &self.focus)
                    .relative()
                    .w(px(card_w))
                    .rounded(px(14.))
                    .bg(t.c.paper)
                    .shadow(ui::shadows(&t.shadow.lift))
                    .text_color(t.c.ink)
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .pt(px(26.))
                            .px(px(32.))
                            .pb(px(30.))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(19.))
                                    .line_height(relative(1.3))
                                    .font_weight(FontWeight::MEDIUM)
                                    .letter_spacing(px(-0.19))
                                    .child("History"),
                            )
                            .child(
                                div()
                                    .mt(px(8.))
                                    .text_size(px(14.))
                                    .line_height(relative(1.5))
                                    .text_color(t.c.graphite)
                                    .child("Snapshots are saved automatically as you write."),
                            ),
                    )
                    .child(div().absolute().top(px(18.)).right(px(18.)).child(close_btn))
            } else {
                let card_w = 760.0f32.min(vw - 48.0).max(320.0);
                let card_h = 560.0f32.min(vh - 48.0).max(260.0);
                let aside_w = if narrow { 168.0 } else { 224.0 };
                let selected = self.selected().cloned();

                let mut rev_list = div()
                    .id("history-rev-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.list_scroll)
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .px(px(10.))
                    .pb(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(2.));

                for rev in self.revisions.clone() {
                    let active = selected.as_ref().is_some_and(|s| s.id == rev.id);
                    let rev_id = rev.id.clone();
                    let rid = TestId::HistoryRevision(rev_id.clone());
                    let eid = rid.element_id();
                    let (hovered, on_hover) = ui::hover(&eid, window, cx);
                    let title = if rev.title.is_empty() { "Untitled".to_string() } else { rev.title.clone() };
                    let when = format_history_when(rev.created_at, now, offset);

                    let mut item = div()
                        .test_id(rid)
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .cursor(crate::cursors::hand())
                        .on_hover(on_hover)
                        .button_stop(&t).on_click(cx.listener(move |this, _, _, cx| {
                            this.select(rev_id.clone(), cx);
                        }))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .line_height(relative(1.3))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if active || hovered { t.c.ink } else { t.c.graphite })
                                .child(when),
                        )
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(12.5))
                                .line_height(relative(1.3))
                                .text_color(t.c.faint)
                                .child(title),
                        );

                    if active {
                        item = item.bg(t.c.paper).border_1().border_color(t.c.rule);
                    } else if hovered {
                        item = item.bg(t.c.riddle_wash);
                    }

                    rev_list = rev_list.child(item);
                }

                let aside = div()
                    .flex_none()
                    .w(px(aside_w))
                    .h_full()
                    .rounded_l(px(14.))
                    .bg(t.c.shelf)
                    .border_r_1()
                    .border_color(t.c.rule)
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .pt(px(22.))
                            .px(px(20.))
                            .pb(px(12.))
                            .text_size(px(15.))
                            .line_height(relative(1.3))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.c.ink)
                            .child("History"),
                    )
                    .child(rev_list);

                let mut main = div().relative().flex_1().min_w_0().h_full().flex().flex_col();
                if let Some(ref sel) = selected {
                    let sel_title = if sel.title.is_empty() { "Untitled".to_string() } else { sel.title.clone() };
                    let sel_when = format_history_when(sel.created_at, now, offset);
                    let body = preview_body(sel);

                    let restore_id = TestId::HistoryRestore.element_id();
                    let (r_hov, on_r_hov) = ui::hover(&restore_id, window, cx);
                    let r_bg = ui::color(
                        "history-restore-bg",
                        if r_hov && !self.restoring { t.mix.history_bubble } else { t.c.ink },
                        tokens::UI,
                        window,
                        cx,
                    );
                    let mut restore_btn = div()
                        .test_id(TestId::HistoryRestore)
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .h(ui::r(32.))
                        .px(ui::r(14.))
                        .rounded(ui::r(8.))
                        .bg(r_bg)
                        .text_color(t.c.paper)
                        .text_size(ui::r(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .line_height(relative(1.0))
                        .on_hover(on_r_hov)
                        .child(if self.restoring { "Restoring…" } else { "Restore this draft" });

                    if self.restoring {
                        restore_btn = restore_btn.opacity(0.5);
                    } else {
                        restore_btn = restore_btn.cursor(crate::cursors::hand()).button_stop(&t).on_click(cx.listener(|this, _, window, cx| {
                            this.restore_selected(window, cx);
                        }));
                    }

                    let head = div()
                        .pt(px(if narrow { 18. } else { 22. }))
                        .pr(px(if narrow { 52. } else { 56. }))
                        .pb(px(if narrow { 12. } else { 14. }))
                        .pl(px(if narrow { 20. } else { 28. }))
                        .border_b_1()
                        .border_color(t.c.rule)
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(16.))
                                .line_height(relative(1.3))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.c.ink)
                                .child(sel_title),
                        )
                        .child(
                            div()
                                .mt(px(2.))
                                .text_size(px(12.5))
                                .line_height(relative(1.3))
                                .text_color(t.c.faint)
                                .child(sel_when),
                        );

                    let preview = div()
                        .id("history-preview")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.preview_scroll)
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .px(px(if narrow { 20. } else { 28. }))
                        .py(px(if narrow { 16. } else { 20. }))
                        .child(if body.is_empty() {
                            div()
                                .text_size(px(14.))
                                .line_height(relative(1.5))
                                .text_color(t.c.faint)
                                .child("Empty note.")
                        } else {
                            div()
                                .text_size(px(14.5))
                                .line_height(relative(1.65))
                                .text_color(t.c.ink)
                                .child(body)
                        });

                    let foot = div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .pt(px(12.))
                        .pr(px(if narrow { 16. } else { 24. }))
                        .pb(px(14.))
                        .pl(px(if narrow { 20. } else { 28. }))
                        .border_t_1()
                        .border_color(t.c.rule)
                        .child(
                            div()
                                .text_size(px(12.5))
                                .line_height(relative(1.3))
                                .text_color(t.c.faint)
                                .child("Your current draft is saved first."),
                        )
                        .child(if self.restoring { restore_btn.into_any_element() } else { ui::pressable(&restore_id, 0.98, tokens::PRESS_CLOSE, restore_btn, window, cx) });

                    main = main.child(head).child(preview).child(foot);
                }

                div()
                    .test_id(TestId::HistoryDialog)
                    .focus_trap("history-trap", &self.focus)
                    .on_key_down(cx.listener(Self::on_key_down))
                    .relative()
                    .w(px(card_w))
                    .h(px(card_h))
                    .rounded(px(14.))
                    .bg(t.c.paper)
                    .shadow(ui::shadows(&t.shadow.lift))
                    .overflow_hidden()
                    .flex()
                    .flex_row()
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(aside)
                    .child(main)
                    .child(div().absolute().top(px(18.)).right(px(18.)).child(close_btn))
            };

            layer = layer.child(card.visual("history-card-visual", cv));
        }

        layer.into_any_element()
    }
}
