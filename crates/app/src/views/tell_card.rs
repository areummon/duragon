//! Tell card & saved brief bar (`src/lib/components/TellCard.svelte`, `Page.svelte:170`, spec 4.9).
//!
//! Unfolds under `NoteHeaderRow` when `Layer::TellCard` is open. `Mod+Enter` saves the trimmed
//! brief via `Session::update_meta` and closes; `Escape` cancels via `Layers`.
use crate::ui::KeyStop;
use duragon_core::model::NoteMetaPatch;
use gpui_kit::*;

use crate::motion::tokens;
use crate::state::{Layer, LayersEvent, Models};
use crate::theme::{theme, with_alpha, Theme, ThemeState};
use crate::ui::text_field::{EnterKey, TextField, TextFieldEvent};
use crate::ui::{self, icon_with_stroke, r, Icon, Stroke};
use crate::verify::test_id::{TestId, TestIdExt};

/// `TellCard.svelte:30`: the card unfolds in 260ms and folds away again.
pub const UNFOLD_ID: &str = "tell-card-fold";

pub struct TellCard {
    brief: Entity<TextField>,
    note_id: Option<String>,
}

impl TellCard {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        let brief = cx.new(|cx| {
            TextField::new(cx)
                .multi_line(EnterKey::Newline)
                .placeholder("Prep for a system design interview. Be tough on hand-waving.")
                .placeholder_color(|t| with_alpha(t.c.faint, 0.8).into())
        });
        cx.subscribe(&brief, |_, _, event, cx| {
            if *event == TextFieldEvent::Changed {
                cx.notify();
            }
        })
        .detach();

        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.session, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.library, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();

        cx.subscribe_in(&models.layers, window, |this, _, event, window, cx| {
            if let LayersEvent::Opened(Layer::TellCard) = event {
                this.on_open(window, cx);
            }
        })
        .detach();

        Self { brief, note_id: None }
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.brief.read(cx).focus_handle()
    }

    pub fn draft<'a>(&self, cx: &'a App) -> &'a str {
        self.brief.read(cx).text()
    }

    pub fn set_draft(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        self.brief.update(cx, |f, cx| f.set_text(&text, cx));
        cx.notify();
    }

    fn on_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let models = Models::get(cx);
        let (id, brief) = match models.session.read(cx).scope() {
            Some(scope) => {
                let n = &scope.note.read(cx).note;
                (Some(scope.id.clone()), n.brief.clone())
            }
            None => (None, String::new()),
        };
        self.note_id = id;
        self.brief.update(cx, |f, cx| f.set_text(&brief, cx));
        TextField::focus(&self.brief, window, cx);
        cx.notify();
    }

    fn saved_brief(&self, cx: &App) -> String {
        Models::get(cx)
            .session
            .read(cx)
            .scope()
            .map(|s| s.note.read(cx).note.brief.clone())
            .unwrap_or_default()
    }

    pub fn cancel(&self, window: &mut Window, cx: &mut Context<Self>) {
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.close(|layer| matches!(layer, Layer::TellCard), window, cx);
        });
    }

    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let trimmed = self.draft(cx).trim().to_string();
        let patch = NoteMetaPatch { brief: Some(trimmed), ..Default::default() };
        let models = Models::get(cx).clone();
        models.session.update(cx, |s, cx| s.update_meta(patch, cx));
        models.layers.update(cx, |l, cx| {
            l.close(|layer| matches!(layer, Layer::TellCard), window, cx);
        });
    }

    fn on_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if (k.modifiers.control || k.modifiers.platform) && k.key == "enter" {
            cx.stop_propagation();
            self.save(window, cx);
        }
    }
}

impl Render for TellCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let models = Models::get(cx).clone();
        let open = models.layers.read(cx).is_open(&Layer::TellCard);
        if !ui::unfolding_live(UNFOLD_ID, open, window, cx) {
            return div().into_any_element();
        }
        let Some(scope) = models.session.read(cx).scope().cloned() else {
            return div().into_any_element();
        };
        let note = scope.note.read(cx).note.clone();
        if self.note_id.as_deref() != Some(scope.id.as_str()) {
            self.note_id = Some(scope.id.clone());
            self.brief.update(cx, |f, cx| f.set_text(&note.brief, cx));
        }
        let mind_name = models
            .library
            .read(cx)
            .minds
            .iter()
            .find(|r| r.id == note.riddler_id)
            .map(|r| r.name.clone())
            .unwrap_or_else(|| "Duragon".to_string());

        let t = theme(cx);
        let changed = self.draft(cx).trim() != self.saved_brief(cx);

        let cancel_id = TestId::TellCancel.element_id();
        let (cancel_hov, on_cancel_hov) = ui::hover(&cancel_id, window, cx);
        let cancel_fg = ui::color(
            "tell-cancel-fg",
            if cancel_hov { t.c.ink } else { t.c.faint },
            tokens::UI,
            window,
            cx,
        );

        let cancel_btn = div()
            .test_id(TestId::TellCancel)
            .px(px(10.))
            .py(px(6.))
            .text_size(px(13.))
            .line_height(relative(1.3))
            .text_color(cancel_fg)
            .cursor(crate::cursors::hand())
            .on_hover(on_cancel_hov)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .button_stop(&t)
            .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx)))
            .child("Cancel");

        let mut save_btn = div()
            .test_id(TestId::TellSave)
            .flex()
            .items_center()
            .justify_center()
            .h(r(30.))
            .px(r(14.))
            .rounded_full()
            .bg(t.c.ink)
            .text_color(t.c.paper)
            .text_size(r(13.))
            .line_height(relative(1.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child("Save");

        if changed {
            save_btn = save_btn
                .cursor(crate::cursors::hand())
                .button_stop(&t)
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        } else {
            save_btn = save_btn.opacity(0.3);
        }
        let save_btn = if changed { ui::pressable(&TestId::TellSave.element_id(), 0.97, tokens::PRESS, save_btn, window, cx) } else { save_btn.into_any_element() };

        let card = div()
            .test_id(TestId::TellCard)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    TextField::focus(&this.brief, window, cx);
                    cx.stop_propagation();
                }),
            )
            .pt(px(14.))
            .px(px(16.))
            .pb(px(12.))
            .border_1()
            .border_color(t.c.rule)
            .rounded(px(14.))
            .bg(t.c.paper)
            .flex()
            .flex_col()
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(relative(1.4))
                    .text_color(t.c.faint)
                    .child(format!(
                        "What's this note for, or how should {mind_name} be here? It keeps this in mind."
                    )),
            )
            .child(
                div()
                    .test_id(TestId::TellInput)
                    .mt(px(6.))
                    .w_full()
                    .min_h(px(51.))
                    .font_family(t.font.voice)
                    .text_size(px(17.))
                    .line_height(relative(1.5))
                    .text_color(t.c.ink)
                    .cursor_text()
                    .child(self.brief.clone()),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .items_center()
                    .gap(px(8.))
                    .child(cancel_btn)
                    .child(save_btn),
            );

        ui::unfolding(UNFOLD_ID, open, 260, div().py(px(12.)).w_full().child(card), window, cx).unwrap_or_else(|| div().into_any_element())
    }
}

/// Compact saved brief bar rendered under `NoteHeaderRow` when `brief` is non-empty and `TellCard` is closed.
pub fn render_brief_bar(
    mind_name: &str,
    brief: &str,
    t: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = TestId::BriefBar.element_id();
    let (hovered, on_hover) = ui::hover(&id, window, cx);
    let label_fg = ui::color("brief-label-fg", if hovered { t.c.ink } else { t.c.faint }, tokens::UI, window, cx);
    let text_fg = ui::color("brief-text-fg", if hovered { t.c.ink } else { t.c.graphite }, tokens::UI, window, cx);

    div()
        .test_id(TestId::BriefBar)
        .mt(px(10.))
        .w_full()
        .flex()
        .items_baseline()
        .gap(px(12.))
        .cursor(crate::cursors::hand())
        .on_hover(on_hover)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .button_stop(t)
        .on_click(|_, window, cx| {
            Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::TellCard, window, cx));
        })
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(13.))
                .line_height(relative(1.4))
                .text_color(label_fg)
                .child(icon_with_stroke(Icon::Pencil, r(13.), Stroke::W15).text_color(label_fg))
                .child(format!("Tell {mind_name}")),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(t.font.voice)
                .text_size(px(17.))
                .line_height(relative(1.45))
                .text_color(text_fg)
                .child(brief.to_string()),
        )
        .into_any_element()
}
