//! In-note find bar (`src/lib/components/FindBar.svelte`, spec 4.16 & 7.8).
//!
//! Fixed at top 64 / right 23 (z 35). Opened via `Mod+F` (`Layer::FindBar`), seeds from
//! single-line selection, highlights matches in the active `NoteEditor`, steps with Enter /
//! Shift+Enter (wrap-around), and closes on Escape restoring editor focus.
use gpui_kit::*;

use crate::motion::{presence, Enter, VisualExt};
use crate::state::{Layer, LayersEvent, Models};
use crate::theme::{theme, ThemeState};
use crate::ui::{icon_with_stroke, r, shadows, Icon, Stroke};

/// Global handle to the active `FindBar` so `Mod+F` while already open refocuses and selects it.
pub struct ActiveFindBar(pub WeakEntity<FindBar>);

impl Global for ActiveFindBar {}

pub struct FindBar {
    focus: FocusHandle,
    query: String,
    selected_all: bool,
    /// Set by Enter in Vim mode: the close that follows keeps the editor's matches highlighted (`confirmFind`).
    confirmed: bool,
}

impl Focusable for FindBar {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FindBar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        let focus = cx.focus_handle();

        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.session, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();

        cx.subscribe_in(&models.layers, window, |this, _, event, window, cx| match event {
            LayersEvent::Opened(Layer::FindBar) => this.on_open(window, cx),
            LayersEvent::Closed(Layer::FindBar) => this.on_close(window, cx),
            _ => {}
        })
        .detach();

        Self { focus, query: String::new(), selected_all: false, confirmed: false }
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// Re-focuses and selects the input (e.g. when `Mod+F` is pressed while already open).
    pub fn refocus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.selected_all = !self.query.is_empty();
        cx.notify();
    }

    /// Programmatically sets the find query (used by parity states and integration tests).
    pub fn set_query(&mut self, q: impl Into<String>, cx: &mut Context<Self>) {
        self.query = q.into();
        self.selected_all = false;
        let q_clone = self.query.clone();
        if let Some(editor) = active_editor(cx) {
            editor.update(cx, |e, cx| e.set_find_query(&q_clone, cx));
        }
        cx.notify();
    }

    pub fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(editor) = active_editor(cx) {
            editor.update(cx, |e, cx| e.step_find(forward, cx));
        }
        cx.notify();
    }

    /// Vim `/` while the bar is already open: start over with an empty query and the input focused.
    pub fn reset_blank(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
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
            self.query = seeded;
        }
        self.selected_all = !self.query.is_empty();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn on_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.selected_all = false;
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
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        let mod_key = mods.control || mods.platform;

        if key.eq_ignore_ascii_case("escape") {
            cx.stop_propagation();
            self.close(window, cx);
            return;
        }
        if key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("return") {
            cx.stop_propagation();
            self.submit(mods.shift, window, cx);
            return;
        }
        if mod_key && key.eq_ignore_ascii_case("a") {
            cx.stop_propagation();
            self.selected_all = !self.query.is_empty();
            cx.notify();
            return;
        }
        if mod_key && key.eq_ignore_ascii_case("v") {
            cx.stop_propagation();
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                let single = text.lines().next().unwrap_or("");
                if self.selected_all {
                    self.query.clear();
                    self.selected_all = false;
                }
                self.query.push_str(single);
                let q = self.query.clone();
                if let Some(ed) = active_editor(cx) {
                    ed.update(cx, |e, cx| e.set_find_query(&q, cx));
                }
                cx.notify();
            }
            return;
        }
        if key.eq_ignore_ascii_case("backspace") {
            cx.stop_propagation();
            if self.selected_all {
                self.query.clear();
                self.selected_all = false;
            } else {
                self.query.pop();
            }
            let q = self.query.clone();
            if let Some(ed) = active_editor(cx) {
                ed.update(cx, |e, cx| e.set_find_query(&q, cx));
            }
            cx.notify();
            return;
        }
        if !mod_key && !mods.alt {
            if let Some(ch) = &e.keystroke.key_char {
                if !ch.is_empty() && !ch.chars().all(char::is_control) {
                    cx.stop_propagation();
                    if self.selected_all {
                        self.query.clear();
                        self.selected_all = false;
                    }
                    self.query.push_str(ch);
                    let q = self.query.clone();
                    if let Some(ed) = active_editor(cx) {
                        ed.update(cx, |e, cx| e.set_find_query(&q, cx));
                    }
                    cx.notify();
                }
            }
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
        let focused = self.focus.is_focused(window);
        let (match_count, match_idx) = active_editor(cx)
            .map(|ed| {
                let f = ed.read(cx).find_state();
                (f.matches.len(), f.index)
            })
            .unwrap_or((0, None));
        let has_query = !self.query.is_empty();
        let count_label = if match_count > 0 {
            format!("{} / {}", match_idx.unwrap_or(0) + 1, match_count)
        } else {
            "0 / 0".to_string()
        };

        let border_color = if focused { t.mix.find_focus_border } else { t.c.rule };
        let nav_disabled = match_count == 0;

        let nav_btn = |id: &'static str, ico: Icon, disabled: bool| {
            let mut b = div()
                .id(id)
                .w(px(26.))
                .h(px(26.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.c.graphite)
                .child(icon_with_stroke(ico, r(14.), Stroke::W16).text_color(t.c.graphite));
            if disabled {
                b = b.opacity(0.35);
            } else {
                b = b.cursor(crate::cursors::hand()).hover(|s| s.bg(t.c.riddle_wash).text_color(t.c.ink));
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
            .child(if self.query.is_empty() {
                div().text_color(t.c.faint).whitespace_nowrap().child("Find in note\u{2026}")
            } else if self.selected_all {
                div()
                    .px(px(1.))
                    .rounded(px(2.))
                    .bg(t.mix.selection)
                    .text_color(t.c.ink)
                    .whitespace_nowrap()
                    .child(self.query.clone())
            } else {
                div().text_color(t.c.ink).whitespace_nowrap().child(self.query.clone())
            });

        let mut bar = div()
            .id("find-bar")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                window.focus(&this.focus, cx);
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

        let prev = nav_btn("find-prev", Icon::ChevronUp, nav_disabled).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if !nav_disabled {
                    this.step(false, cx);
                }
            }),
        );
        let next = nav_btn("find-next", Icon::ChevronDown, nav_disabled).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if !nav_disabled {
                    this.step(true, cx);
                }
            }),
        );
        let close = nav_btn("find-close", Icon::X, false).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close(window, cx);
            }),
        );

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
