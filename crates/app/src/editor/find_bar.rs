//! In-note find bar (`src/lib/components/FindBar.svelte`, spec 4.16 & 7.8).
//!
//! Fixed at top 64 / right 23 (z 35). Opened via `Mod+F` (`Layer::FindBar`), seeds from
//! single-line selection, highlights matches in the active `NoteEditor`, steps with Enter /
//! Shift+Enter (wrap-around), and closes on Escape restoring editor focus.
use gpui_kit::*;

use crate::motion::{presence, tokens, Enter, VisualExt};
use crate::state::{Layer, LayersEvent, Models};
use crate::theme::{theme, with_alpha, ThemeState};
use crate::ui::text_field::{TextField, TextFieldEvent};
use crate::ui::{icon_with_stroke, r, shadows, Icon, Stroke};

/// Global handle to the active `FindBar` so `Mod+F` while already open refocuses and selects it.
pub struct ActiveFindBar(pub WeakEntity<FindBar>);

impl Global for ActiveFindBar {}

pub struct FindBar {
    input: Entity<TextField>,
    /// Set by Enter in Vim mode: the close that follows keeps the editor's matches highlighted (`confirmFind`).
    confirmed: bool,
}

impl Focusable for FindBar {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle()
    }
}

impl FindBar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        let input = cx.new(|cx| TextField::new(cx).placeholder("Find in note\u{2026}"));

        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.session, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.settings, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();

        cx.subscribe_in(&models.layers, window, |this, _, event, window, cx| match event {
            LayersEvent::Opened(Layer::FindBar) => this.on_open(window, cx),
            LayersEvent::Closed(Layer::FindBar) => this.on_close(window, cx),
            _ => {}
        })
        .detach();
        cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            TextFieldEvent::Changed => this.query_changed(cx),
            TextFieldEvent::Submit { shift } => this.submit(*shift, window, cx),
            TextFieldEvent::Focus | TextFieldEvent::Blur => cx.notify(),
        })
        .detach();

        Self { input, confirmed: false }
    }

    pub fn query<'a>(&self, cx: &'a App) -> &'a str {
        self.input.read(cx).text()
    }

    fn query_changed(&mut self, cx: &mut Context<Self>) {
        let q = self.query(cx).to_string();
        if let Some(editor) = active_editor(cx) {
            editor.update(cx, |e, cx| e.set_find_query(&q, cx));
        }
        cx.notify();
    }

    /// Re-focuses and selects the input (e.g. when `Mod+F` is pressed while already open).
    pub fn refocus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        TextField::focus(&self.input, window, cx);
        self.input.update(cx, |f, cx| f.select_all(cx));
        cx.notify();
    }

    /// Programmatically sets the find query (used by parity states and integration tests).
    pub fn set_query(&mut self, q: impl Into<String>, cx: &mut Context<Self>) {
        let q = q.into();
        self.input.update(cx, |f, cx| f.set_text(&q, cx));
        self.query_changed(cx);
    }

    pub fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(editor) = active_editor(cx) {
            editor.update(cx, |e, cx| e.step_find(forward, cx));
        }
        cx.notify();
    }

    /// Vim `/` while the bar is already open: start over with an empty query and the input focused.
    pub fn reset_blank(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |f, cx| f.set_text("", cx));
        self.refocus(window, cx);
    }

    pub fn submit(&mut self, backwards: bool, window: &mut Window, cx: &mut Context<Self>) {
        if backwards {
            self.step(false, cx);
            return;
        }
        let vim_mode = Models::get(cx).settings.read(cx).value().vim_mode;
        if vim_mode {
            if let Some(editor) = active_editor(cx) {
                editor.update(cx, |e, cx| e.confirm_find(cx));
            }
            self.confirmed = true;
            self.close(window, cx);
        } else {
            self.step(true, cx);
        }
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.close(|layer| matches!(layer, Layer::FindBar), window, cx);
        });
    }

    fn on_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = active_editor(cx) {
            let seeded = editor.update(cx, |e, cx| {
                e.open_find(cx);
                e.find_state().query.clone()
            });
            self.input.update(cx, |f, cx| f.set_text(&seeded, cx));
        }
        self.refocus(window, cx);
    }

    fn on_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |f, cx| f.set_text("", cx));
        let keep_highlights = std::mem::take(&mut self.confirmed);
        if let Some(editor) = active_editor(cx) {
            let fh = editor.focus_handle(cx);
            if !keep_highlights {
                editor.update(cx, |e, cx| e.close_find(cx));
            }
            window.focus(&fh, cx);
        }
        cx.notify();
    }

    fn on_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "escape" {
            cx.stop_propagation();
            self.close(window, cx);
        }
    }
}

fn active_editor(cx: &App) -> Option<Entity<super::view::NoteEditor>> {
    Models::get(cx).session.read(cx).scope()?.editor.clone()
}

impl Render for FindBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = Models::get(cx).layers.read(cx).is_open(&Layer::FindBar);
        let Some(v) = presence("find-bar-presence", open, Enter::Rise { y: -4.0, scale: 1.0, ms: 150 }, window, cx) else {
            return div().into_any_element();
        };

        let t = theme(cx);
        let focused = self.input.read(cx).is_focused(window);
        let (match_count, match_idx) = active_editor(cx)
            .map(|ed| {
                let f = ed.read(cx).find_state();
                (f.matches.len(), f.index)
            })
            .unwrap_or((0, None));
        let has_query = !self.query(cx).is_empty();
        let count_label = if match_count > 0 {
            format!("{} / {}", match_idx.unwrap_or(0) + 1, match_count)
        } else {
            "0 / 0".to_string()
        };

        let border_color = crate::ui::color("find-bar-border", if focused { t.mix.find_focus_border } else { t.c.rule }, crate::motion::tokens::UI, window, cx);
        let nav_disabled = match_count == 0;

        let nav_btn = |id: &'static str, ico: Icon, disabled: bool, window: &mut Window, cx: &mut Context<Self>| {
            let eid = ElementId::from(id);
            let (hot, on_hover) = crate::ui::hot(&eid, window, cx);
            let wash = hot.color("bg", with_alpha(t.c.riddle_wash, 0.0), t.c.riddle_wash, crate::motion::tokens::UI, window, cx);
            let fg = hot.color("fg", t.c.graphite, t.c.ink, crate::motion::tokens::UI, window, cx);
            let mut b = div()
                .id(eid)
                .w(r(26.))
                .h(r(26.))
                .rounded(r(6.))
                .flex()
                .items_center()
                .justify_center()
                .bg(if disabled { with_alpha(t.c.riddle_wash, 0.0) } else { wash })
                .text_color(if disabled { t.c.graphite } else { fg })
                .child(icon_with_stroke(ico, r(14.), Stroke::W16).text_color(if disabled { t.c.graphite } else { fg }));
            if disabled {
                b = b.opacity(0.35);
            } else {
                b = b.cursor(crate::cursors::hand()).on_hover(on_hover);
            }
            b
        };

        let input_el = div()
            .id("find-bar-input")
            .w(px(184.))
            .min_w(px(120.))
            .h_full()
            .flex()
            .items_center()
            .overflow_hidden()
            .text_size(px(13.5))
            .line_height(relative(1.3))
            .text_color(t.c.ink)
            .child(self.input.clone());

        let mut bar = div()
            .id("find-bar")
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                TextField::focus(&this.input, window, cx);
            }))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(38.))
            .pl(px(12.))
            .pr(px(6.))
            .border_1()
            .border_color(border_color)
            .rounded(r(12.))
            .bg(t.c.paper)
            .shadow(shadows(&t.shadow.lift))
            .child(div().flex().items_center().justify_center().text_color(t.c.faint).child(icon_with_stroke(Icon::Search, r(14.), Stroke::W16).text_color(t.c.faint)))
            .child(input_el);

        if has_query {
            bar = bar.child(
                div()
                    .px(px(4.))
                    .text_size(px(12.))
                    .line_height(relative(1.3))
                    .text_color(if match_count == 0 { t.c.faint } else { t.c.graphite })
                    .whitespace_nowrap()
                    .child(count_label),
            );
        }

        let prev = nav_btn("find-prev", Icon::ChevronUp, nav_disabled, window, cx).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if !nav_disabled {
                    this.step(false, cx);
                }
            }),
        );
        let next = nav_btn("find-next", Icon::ChevronDown, nav_disabled, window, cx).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if !nav_disabled {
                    this.step(true, cx);
                }
            }),
        );
        let close = nav_btn("find-close", Icon::X, false, window, cx).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close(window, cx);
            }),
        );
        let press = |id: &'static str, disabled: bool, el: Stateful<Div>, window: &mut Window, cx: &mut App| {
            if disabled { el.into_any_element() } else { crate::ui::pressable(&id.into(), 0.94, tokens::PRESS_CLOSE, el, window, cx) }
        };
        let (prev, next, close) = (press("find-prev", nav_disabled, prev, window, cx), press("find-next", nav_disabled, next, window, cx), press("find-close", false, close, window, cx));

        bar = bar.child(
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .ml(px(2.))
                .pl(px(4.))
                .border_l_1()
                .border_color(t.c.rule)
                .child(prev)
                .child(next)
                .child(close),
        );

        let vw = f32::from(window.viewport_size().width);
        let chat_open = Models::get(cx).layers.read(cx).chat_open();
        let right_offset = if chat_open && vw > 720.0 {
            480.0f32.min(vw.max(320.0)) + 23.0
        } else {
            23.0
        };
        let max_w = (vw - 32.0).max(200.0);

        div()
            .absolute()
            .top(px(64.))
            .right(px(right_offset))
            .max_w(px(max_w))
            .child(bar.visual("find-bar-visual", v))
            .into_any_element()
    }
}
