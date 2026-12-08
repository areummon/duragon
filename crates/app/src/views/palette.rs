//! Command palette (`src/lib/components/CommandPalette.svelte`, spec 4.15).
//!
//! Opened by `Mod+K` / `FindNote` or the sidebar search row; closed by Escape or scrim click via `Layers`.
//! Searches notes through `duragon_core::db::Db::search_notes` (newest result wins, capped at 8),
//! appends `New note: <typed>` when no exact case-insensitive title matches, and supports Up/Down/Enter.
use duragon_core::model::NoteMeta;
use gpui_kit::*;

use crate::services::Services;
use crate::state::{Layer, LayersEvent, Modal, Models};
use crate::theme::{theme, ThemeState};
use crate::ui::{self, icon_with_stroke, r, Icon, Stroke};
use crate::verify::test_id::{TestId, TestIdExt};

const MAX_RESULTS: usize = 8;

pub struct CommandPalette {
    focus: FocusHandle,
    query: String,
    results: Vec<NoteMeta>,
    index: usize,
    seq: u64,
}

impl CommandPalette {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        let focus = cx.focus_handle();

        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.library, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();

        cx.subscribe_in(&models.layers, window, |this, _, event, window, cx| {
            if let LayersEvent::Opened(Layer::Modal(Modal::Palette)) = event {
                this.on_open(window, cx);
            }
        })
        .detach();

        Self { focus, query: String::new(), results: Vec::new(), index: 0, seq: 0 }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn results(&self) -> &[NoteMeta] {
        &self.results
    }

    pub fn selected_index(&self) -> usize {
        self.index
    }

    fn on_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.index = 0;
        // Seed immediately from Library so frame 1 has results even before the async DB query finishes.
        self.results = Models::get(cx).library.read(cx).notes.iter().take(MAX_RESULTS).cloned().collect();
        window.focus(&self.focus, cx);
        self.run_search(cx);
        cx.notify();
    }

    /// Programmatically sets the query and triggers a search (used by parity states and tests).
    pub fn set_query(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        self.query = query.into();
        self.index = 0;
        self.run_search(cx);
        cx.notify();
    }

    fn typed(&self) -> &str {
        self.query.trim()
    }

    fn can_create(&self) -> bool {
        let typed = self.typed();
        !typed.is_empty() && !self.results.iter().any(|r| r.title.to_lowercase() == typed.to_lowercase())
    }

    fn count(&self) -> usize {
        self.results.len() + usize::from(self.can_create())
    }

    fn run_search(&mut self, cx: &mut Context<Self>) {
        self.seq = self.seq.wrapping_add(1);
        let mine = self.seq;
        let q = self.query.clone();
        let task = Services::query(cx, move |s| s.db.search_notes(&q));
        cx.spawn(async move |this, cx| {
            if let Ok(mut found) = task.await {
                found.truncate(MAX_RESULTS);
                let _ = this.update(cx, |p, cx| {
                    if p.seq == mine {
                        p.results = found;
                        p.index = 0;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.close(|layer| matches!(layer, Layer::Modal(Modal::Palette)), window, cx);
        });
    }

    pub fn pick(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let action = if let Some(note) = self.results.get(idx) {
            Some(Ok(note.id.clone()))
        } else if self.can_create() && idx == self.results.len() {
            Some(Err(self.typed().to_string()))
        } else {
            None
        };
        self.close(window, cx);
        match action {
            Some(Ok(id)) => Models::cloned(cx).session.update(cx, |s, cx| s.open_note(id, cx)),
            Some(Err(title)) => Models::cloned(cx).session.update(cx, |s, cx| s.new_note(title, cx)),
            None => {}
        }
    }

    pub fn pick_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.count() > 0 {
            self.pick(self.index, window, cx);
        }
    }

    fn on_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let count = self.count();
        match k.key.as_str() {
            "down" | "arrowdown" if count > 0 => {
                self.index = (self.index + 1) % count;
                cx.stop_propagation();
                cx.notify();
            }
            "up" | "arrowup" if count > 0 => {
                self.index = (self.index + count - 1) % count;
                cx.stop_propagation();
                cx.notify();
            }
            "enter" | "return" => {
                cx.stop_propagation();
                if count > 0 {
                    self.pick(self.index, window, cx);
                }
            }
            "backspace" => {
                if self.query.pop().is_some() {
                    self.index = 0;
                    self.run_search(cx);
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            _ if !k.modifiers.control && !k.modifiers.platform && !k.modifiers.alt => {
                if let Some(ref ch) = k.key_char {
                    if !ch.is_empty() && ch.chars().all(|c| !c.is_control()) {
                        self.query.push_str(ch);
                        self.index = 0;
                        self.run_search(cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }
            _ => {}
        }
    }
}

impl Render for CommandPalette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = Models::get(cx).layers.read(cx).has(|l| matches!(l, Layer::Modal(Modal::Palette)));
        if !open {
            return div().into_any_element();
        }
        let t = theme(cx);
        let viewport = window.viewport_size();
        let vw = f32::from(viewport.width);
        let vh = f32::from(viewport.height);
        let box_w = 560.0f32.min(vw - 32.0).max(240.0);

        let typed = self.typed().to_string();
        let can_create = self.can_create();
        let count = self.count();
        let active = self.index.min(count.saturating_sub(1));

        let input = div()
            .test_id(TestId::PaletteInput)
            .w_full()
            .h(px(52.))
            .px(px(18.))
            .flex()
            .items_center()
            .text_size(px(16.))
            .line_height(relative(1.3))
            .child(if self.query.is_empty() {
                div().text_color(t.c.faint).child("Find a note, or name a new one")
            } else {
                div().text_color(t.c.ink).child(self.query.clone())
            });

        let mut box_el = div()
            .test_id(TestId::PaletteBox)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(box_w))
            .bg(t.c.paper)
            .border_1()
            .border_color(t.c.rule)
            .rounded(px(14.))
            .shadow(ui::shadows(&t.shadow.lift))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(input);

        if count > 0 {
            let mut list = div()
                .flex()
                .flex_col()
                .p(px(4.))
                .border_t_1()
                .border_color(t.c.rule);

            for (i, note) in self.results.iter().enumerate() {
                let title = if note.title.is_empty() { "Untitled".to_string() } else { note.title.clone() };
                let is_active = i == active;
                let mut row = div()
                    .test_id(TestId::PaletteItem(i))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(36.))
                    .px(px(12.))
                    .rounded(px(8.))
                    .text_size(px(14.))
                    .line_height(relative(1.3))
                    .text_color(t.c.ink)
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.index != i {
                            this.index = i;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.pick(i, window, cx);
                        }),
                    )
                    .child(icon_with_stroke(Icon::FileText, r(15.), Stroke::W15).text_color(t.c.faint))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(title));
                if is_active {
                    row = row.bg(t.c.riddle_wash);
                }
                list = list.child(row);
            }

            if can_create {
                let i = self.results.len();
                let is_active = i == active;
                let mut row = div()
                    .test_id(TestId::PaletteItem(i))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(36.))
                    .px(px(12.))
                    .rounded(px(8.))
                    .text_size(px(14.))
                    .line_height(relative(1.3))
                    .text_color(t.c.ink)
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.index != i {
                            this.index = i;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.pick(i, window, cx);
                        }),
                    )
                    .child(icon_with_stroke(Icon::Plus, r(15.), Stroke::W15).text_color(t.c.faint))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(format!("New note: {typed}")),
                    );
                if is_active {
                    row = row.bg(t.c.riddle_wash);
                }
                list = list.child(row);
            }

            box_el = box_el.child(list);
        }

        div()
            .test_id(TestId::PaletteScrim)
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(vh * 0.18))
            .bg(t.mix.frosted)
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.close(window, cx);
                }),
            )
            .child(box_el)
            .into_any_element()
    }
}
