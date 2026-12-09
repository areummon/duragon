//! Command palette (`src/lib/components/CommandPalette.svelte`, spec 4.15).
//!
//! Opened by `Mod+K` / `FindNote` or the sidebar search row; closed by Escape or scrim click via `Layers`.
//! Searches notes through `duragon_core::db::Db::search_notes` (newest result wins, capped at 8),
//! appends `New note: <typed>` when no exact case-insensitive title matches, and supports Up/Down/Enter.
use duragon_core::model::NoteMeta;
use gpui_kit::base::FocusTrapElement;
use gpui_kit::*;

use crate::services::Services;
use crate::state::{Layer, LayersEvent, Modal, Models};
use crate::theme::{theme, ThemeState};
use crate::ui::text_field::{TextField, TextFieldEvent};
use crate::ui::{self, icon_with_stroke, r, Icon, Stroke};
use crate::verify::test_id::{TestId, TestIdExt};

const MAX_RESULTS: usize = 8;

pub struct CommandPalette {
    input: Entity<TextField>,
    results: Vec<NoteMeta>,
    index: usize,
    seq: u64,
    scope: FocusHandle,
}

impl CommandPalette {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        let input = cx.new(|cx| TextField::new(cx).placeholder("Find a note, or name a new one"));

        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.library, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();

        cx.subscribe_in(&models.layers, window, |this, _, event, window, cx| {
            if let LayersEvent::Opened(Layer::Modal(Modal::Palette)) = event {
                this.on_open(window, cx);
            }
        })
        .detach();
        cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            TextFieldEvent::Changed => {
                this.index = 0;
                this.run_search(cx);
                cx.notify();
            }
            TextFieldEvent::Submit { .. } => this.pick_selected(window, cx),
            TextFieldEvent::Focus | TextFieldEvent::Blur => {}
        })
        .detach();

        Self { input, results: Vec::new(), index: 0, seq: 0, scope: cx.focus_handle() }
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle()
    }

    pub fn query<'a>(&self, cx: &'a App) -> &'a str {
        self.input.read(cx).text()
    }

    pub fn results(&self) -> &[NoteMeta] {
        &self.results
    }

    pub fn selected_index(&self) -> usize {
        self.index
    }

    fn on_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |f, cx| f.set_text("", cx));
        self.index = 0;
        // Seed immediately from Library so frame 1 has results even before the async DB query finishes.
        self.results = Models::get(cx).library.read(cx).notes.iter().take(MAX_RESULTS).cloned().collect();
        TextField::focus(&self.input, window, cx);
        self.run_search(cx);
        cx.notify();
    }

    /// Programmatically sets the query and triggers a search (used by parity states and tests).
    pub fn set_query(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        let query = query.into();
        self.input.update(cx, |f, cx| f.set_text(&query, cx));
        self.index = 0;
        self.run_search(cx);
        cx.notify();
    }

    fn typed(&self, cx: &App) -> String {
        self.query(cx).trim().to_string()
    }

    fn can_create(&self, cx: &App) -> bool {
        let typed = self.typed(cx).to_lowercase();
        !typed.is_empty() && !self.results.iter().any(|r| r.title.to_lowercase() == typed)
    }

    fn count(&self, cx: &App) -> usize {
        self.results.len() + usize::from(self.can_create(cx))
    }

    fn run_search(&mut self, cx: &mut Context<Self>) {
        self.seq = self.seq.wrapping_add(1);
        let mine = self.seq;
        let q = self.query(cx).to_string();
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
        } else if self.can_create(cx) && idx == self.results.len() {
            Some(Err(self.typed(cx)))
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
        if self.count(cx) > 0 {
            self.pick(self.index, window, cx);
        }
    }

    /// Up and Down step through the list before the field sees them (`onkeydown` with `preventDefault`).
    fn on_capture_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.count(cx);
        let m = e.keystroke.modifiers;
        if count == 0 || m.control || m.platform || m.alt || m.shift {
            return;
        }
        match e.keystroke.key.as_str() {
            "down" => self.index = (self.index + 1) % count,
            "up" => self.index = (self.index + count - 1) % count,
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn on_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "escape" {
            self.close(window, cx);
            cx.stop_propagation();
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

        let typed = self.typed(cx);
        let can_create = self.can_create(cx);
        let count = self.count(cx);
        let active = self.index.min(count.saturating_sub(1));

        let field = self.input.clone();
        let input = div()
            .test_id(TestId::PaletteInput)
            .w_full()
            .h(px(52.))
            .px(px(18.))
            .flex()
            .items_center()
            .text_size(px(16.))
            .line_height(relative(1.3))
            .text_color(t.c.ink)
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| TextField::focus(&field, window, cx))
            .child(self.input.clone());

        let scope = self.scope.clone();
        let mut box_el = div()
            .test_id(TestId::PaletteBox)
            .focus_trap("palette-trap", &scope)
            .capture_key_down(cx.listener(Self::on_capture_key))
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
