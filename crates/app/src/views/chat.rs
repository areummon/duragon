//! Chat drawer panel (`src/lib/components/ChatPanel.svelte`, `EarlierInChat.svelte`,
//! `TrimmedHint.svelte`, spec 4.5 & 4.17).
//!
//! Right-hand slide-in drawer (`min(480, vw)`, 380ms `tokens::DRAWER`) bound to the open note's
//! `NoteScope::chat` entity. Renders header, scrollable message list (`InkText` + `Drawing`),
//! `EarlierInChat` summary editor, empty-state chips, thinking blot, and composer input.
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::ui::KeyStop;
use duragon_core::model::{Author, DrawingState, Symbol, ThreadStatus, SUMMARY_MAX_CHARS};
use futures::future::{FutureExt, Shared};
use gpui_kit::*;

use crate::effects;
use crate::motion::scroll::{SmoothScroll, Target};
use crate::motion::{tokens, transition_visual, Visual};
use crate::state::{Layer, LayersEvent, Modal, Models};
use crate::theme::{theme, ThemeState};
use crate::ui::text_field::{EnterKey, TextField, TextFieldEvent};
use crate::ui::{self, icon_with_stroke, r, Icon, Stroke};
use crate::verify::test_id::{TestId, TestIdExt};

use super::drawing::{render_drawing_card, DrawingSize, OnLarger};
use super::ink_text::{ask_about_symbol, parse_reply, render_ink_blocks, Block, InkTextProps};

/// The own-message bubble rises in over 240ms (`ink-in`).
const USER_IN_MS: f32 = 240.0;

const CHIPS: [&str; 3] = [
    "What am I still misunderstanding?",
    "What have we figured out so far?",
    "What should I work on next?",
];

pub struct ChatPanel {
    composer: Entity<ChatComposer>,
    composer_focus: FocusHandle,
    scroll: ScrollHandle,
    smooth: SmoothScroll,
    copied_until: Option<Instant>,
    summary_open: bool,
    summary: Entity<TextField>,
    /// The stored summary the field is an edit of. A fold that lands meanwhile makes the save fail instead of being lost.
    summary_base: String,
    /// The stored summary the field last showed; the field follows the store only when that changes.
    summary_seen: String,
    summary_timer: Option<Task<()>>,
    /// The last queued save. Saves run one at a time, so each is based on the text the one before it stored.
    summary_saving: Option<Shared<Task<()>>>,
    last_msg_count: usize,
    last_waiting: bool,
    observed_chat: Option<(EntityId, Subscription)>,
    observed_threads: Option<(EntityId, Subscription)>,
    /// Parsed blocks per message id, keyed by the text they were parsed from.
    parsed: HashMap<String, (String, Rc<Vec<Block>>)>,
    /// Optional forced step for drawings inside chat (used by parity states).
    forced_drawing_step: Option<usize>,
}

impl ChatPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        let composer = cx.new(ChatComposer::new);
        let composer_focus = composer.read(cx).input.read(cx).focus_handle();
        let summary = cx.new(|cx| TextField::new(cx).multi_line(EnterKey::Newline).rows(6).max_len(SUMMARY_MAX_CHARS));
        cx.subscribe_in(&summary, window, |this, _, event, _, cx| match event {
            TextFieldEvent::Focus => {
                this.summary_base = Self::stored_summary(cx);
                cx.notify();
            }
            TextFieldEvent::Changed => {
                this.summary_timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(300)).await;
                    let _ = this.update(cx, |p, cx| p.save_summary(cx));
                }));
            }
            TextFieldEvent::Blur => {
                this.summary_timer = None;
                this.save_summary(cx);
                cx.notify();
            }
            TextFieldEvent::Submit { .. } => {}
        })
        .detach();
        cx.subscribe_in(&composer, window, |this, _, event: &ComposerEvent, window, cx| match event {
            ComposerEvent::Submit => this.submit(None, window, cx),
        })
        .detach();

        cx.observe(&models.session, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.library, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();

        cx.subscribe_in(&models.layers, window, |this, _, event, window, cx| {
            if let LayersEvent::Opened(Layer::Chat) = event {
                window.focus(&this.composer_focus, cx);
                cx.notify();
            }
        })
        .detach();

        Self {
            composer,
            composer_focus,
            scroll: ScrollHandle::new(),
            smooth: SmoothScroll::default(),
            copied_until: None,
            summary_open: false,
            summary,
            summary_base: String::new(),
            summary_seen: String::new(),
            summary_timer: None,
            summary_saving: None,
            last_msg_count: 0,
            last_waiting: false,
            observed_chat: None,
            observed_threads: None,
            parsed: HashMap::new(),
            forced_drawing_step: None,
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.composer_focus.clone()
    }

    pub fn draft(&self, cx: &App) -> String {
        self.composer.read(cx).input.read(cx).text().to_string()
    }

    pub fn set_draft(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        self.composer.update(cx, |c, cx| c.input.update(cx, |f, cx| f.set_text(&text, cx)));
    }

    /// The EarlierInChat field, for tests and parity states.
    pub fn summary_field(&self) -> Entity<TextField> {
        self.summary.clone()
    }

    pub fn set_summary_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.summary_open = open;
        cx.notify();
    }

    /// Pins the step shown for drawings rendered inside chat messages (used by parity states).
    pub fn set_forced_drawing_step(&mut self, step: Option<usize>, cx: &mut Context<Self>) {
        self.forced_drawing_step = step;
        cx.notify();
    }

    /// The header's "N threads (M open)", read live from the note's `Threads`.
    pub fn thread_counts(cx: &App) -> (usize, usize) {
        Models::get(cx).session.read(cx).scope().map_or((0, 0), |s| {
            let list = &s.threads.read(cx).list;
            (list.len(), list.iter().filter(|t| t.status == ThreadStatus::Open).count())
        })
    }

    fn blocks_for(&mut self, id: &str, text: &str) -> Rc<Vec<Block>> {
        if let Some((cached_text, blocks)) = self.parsed.get(id) {
            if cached_text == text {
                return blocks.clone();
            }
        }
        let blocks = Rc::new(parse_reply(text));
        self.parsed.insert(id.to_string(), (text.to_string(), blocks.clone()));
        blocks
    }

    fn caret_paragraph(cx: &App) -> String {
        let Some(scope) = Models::get(cx).session.read(cx).scope() else {
            return String::new();
        };
        let Some(editor) = scope.editor.as_ref() else {
            return String::new();
        };
        let state = editor.read(cx).state();
        let head = state.selection.head(&state.doc);
        let (idx, _) = state.doc.top_level_at(head);
        state
            .doc
            .children()
            .get(idx)
            .map(|n| n.text_content())
            .unwrap_or_default()
    }

    /// Sends `text`, or the draft when `None`. Either way the draft is spent, so a suggestion chip clears
    /// whatever was half typed.
    pub fn submit(&mut self, text: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let drafted = self.composer.update(cx, |c, cx| c.input.update(cx, |f, cx| f.take_text(cx)));
        let trimmed = text.unwrap_or(drafted).trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let near = Self::caret_paragraph(cx);
        if let Some(chat) = Models::get(cx).session.read(cx).scope().map(|s| s.chat.clone()) {
            chat.update(cx, |c, cx| c.send(trimmed, near, cx));
        }
        window.focus(&self.composer_focus, cx);
        cx.notify();
    }

    fn clear_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(chat) = Models::get(cx).session.read(cx).scope().map(|s| s.chat.clone()) {
            chat.update(cx, |c, cx| c.clear(cx));
        }
        window.focus(&self.composer_focus, cx);
        cx.notify();
    }

    fn copy_chat(&mut self, mind_name: &str, cx: &mut Context<Self>) {
        let Some(chat) = Models::get(cx).session.read(cx).scope().map(|s| s.chat.clone()) else {
            return;
        };
        let text = chat.read(cx).chat_as_text(mind_name);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let now = cx.background_executor().now();
        self.copied_until = Some(now + Duration::from_millis(1200));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1200)).await;
            let _ = this.update(cx, |panel, cx| {
                panel.copied_until = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn close(window: &mut Window, cx: &mut App) {
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.close(|layer| matches!(layer, Layer::Chat), window, cx);
        });
    }

    fn active_chat(cx: &App) -> Option<Entity<crate::state::chat::Chat>> {
        Models::get(cx).session.read(cx).scope().map(|s| s.chat.clone())
    }

    fn stored_summary(cx: &App) -> String {
        Self::active_chat(cx).map(|c| c.read(cx).summary().to_string()).unwrap_or_default()
    }

    /// Queues a save of the field's text behind the one before it (`EarlierInChat.svelte` `save`).
    /// A save the core refuses because the summary moved on reloads the stored one.
    fn save_summary(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = Self::active_chat(cx) else { return };
        let text = self.summary.read(cx).text().to_string();
        let before = self.summary_saving.take();
        let task = cx.spawn(async move |this, cx| {
            if let Some(before) = before {
                before.await;
            }
            let Ok(Some(save)) = this.update(cx, |p, cx| {
                (text != p.summary_base).then(|| chat.update(cx, |c, cx| c.save_summary(p.summary_base.clone(), text.clone(), cx)))
            }) else {
                return;
            };
            let saved = save.await;
            let _ = this.update(cx, |p, cx| {
                if saved {
                    p.summary_base = text;
                } else {
                    let latest = chat.read(cx).summary().to_string();
                    p.summary.update(cx, |f, cx| f.set_text(&latest, cx));
                    p.summary_base = latest;
                }
                cx.notify();
            });
        });
        self.summary_saving = Some(task.shared());
    }
}

/// A chat panel control's ink: `rest` to ink on hover, 150ms (`ChatPanel.svelte .t`, `.i`).
fn hot_ink(id: ElementId, rest: Rgba, t: &crate::theme::Theme, window: &mut Window, cx: &mut App) -> (Rgba, impl Fn(&bool, &mut Window, &mut App) + 'static) {
    let (hot, on_hover) = crate::ui::hot(&id, window, cx);
    (hot.color("fg", rest, t.c.ink, tokens::UI, window, cx), on_hover)
}

impl Render for ChatPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let models = Models::get(cx).clone();
        let open = models.layers.read(cx).chat_open();
        let vw = f32::from(window.viewport_size().width);
        let panel_w = 480.0f32.min(vw.max(320.0));

        let scope = models.session.read(cx).scope().cloned();
        let active_chat = scope.as_ref().map(|s| s.chat.clone());
        let active_chat_id = active_chat.as_ref().map(Entity::entity_id);
        if self.observed_chat.as_ref().map(|(id, _)| *id) != active_chat_id {
            self.observed_chat = active_chat.as_ref().map(|chat| {
                let sub = cx.observe(chat, |_, _, cx| cx.notify());
                (chat.entity_id(), sub)
            });
            self.summary_open = false;
        }
        let active_threads = scope.as_ref().map(|s| s.threads.clone());
        let active_threads_id = active_threads.as_ref().map(Entity::entity_id);
        if self.observed_threads.as_ref().map(|(id, _)| *id) != active_threads_id {
            self.observed_threads = active_threads.as_ref().map(|th| {
                let sub = cx.observe(th, |_, _, cx| cx.notify());
                (th.entity_id(), sub)
            });
        }

        let target = if open {
            Visual::SHOWN
        } else {
            Visual::HIDDEN.with_offset(panel_w, 0.0)
        };
        let drawer_v = transition_visual("chat-panel-drawer", target, tokens::DRAWER, window, cx);
        if !open && drawer_v.opacity <= 0.001 {
            return div().into_any_element();
        }

        let (note_title, mind_name) = match scope.as_ref() {
            Some(s) => {
                let n = &s.note.read(cx).note;
                let title = if n.meta.title.trim().is_empty() {
                    "Untitled".to_string()
                } else {
                    n.meta.title.clone()
                };
                let mind = models
                    .library
                    .read(cx)
                    .minds
                    .iter()
                    .find(|m| m.id == n.riddler_id)
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| "Duragon".to_string());
                (title, mind)
            }
            None => ("Untitled".to_string(), "Duragon".to_string()),
        };

        let (n_threads, n_open) = Self::thread_counts(cx);
        let (messages, summary, waiting, pinned) = match active_chat.as_ref() {
            Some(c) => {
                let r = c.read(cx);
                (r.messages_arc(), r.summary().to_string(), r.waiting(), r.pinned())
            }
            None => (Arc::new(Vec::new()), String::new(), false, false),
        };

        let summary_focused = self.summary.read(cx).is_focused(window);
        if self.summary_seen != summary {
            self.summary_seen = summary.clone();
            if !summary_focused {
                self.summary.update(cx, |f, cx| f.set_text(&summary, cx));
            }
        }

        // Scroll to bottom when a new message lands or waiting toggles.
        if messages.len() != self.last_msg_count || waiting != self.last_waiting {
            self.last_msg_count = messages.len();
            self.last_waiting = waiting;
            self.smooth.scroll(&self.scroll, Target::Bottom, window, cx);
        }
        self.smooth.drive(&self.scroll, window, cx);

        let now = cx.background_executor().now();
        let copied = self.copied_until.is_some_and(|until| now < until);
        let thread_word = if n_threads == 1 { "thread" } else { "threads" };
        let sub_text = format!("On “{note_title}”. Reading this note: {n_threads} {thread_word} ({n_open} open)");

        // Header tools
        let mut tools = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .text_color(t.c.faint);

        if !messages.is_empty() {
            let mind_for_copy = mind_name.clone();
            let (copy_ink, on_copy_hover) = hot_ink(TestId::ChatCopy.element_id(), if copied { t.c.ink } else { t.c.faint }, &t, window, cx);
            let (clear_ink, on_clear_hover) = hot_ink(TestId::ChatClear.element_id(), t.c.faint, &t, window, cx);
            tools = tools
                .child(
                    div()
                        .test_id(TestId::ChatCopy)
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(px(13.))
                        .line_height(relative(1.2))
                        .text_color(copy_ink)
                        .on_hover(on_copy_hover)
                        .cursor(crate::cursors::hand())
                        .button_stop(&t)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_chat(&mind_for_copy, cx);
                        }))
                        .child(if copied { "Copied" } else { "Copy" }),
                )
                .child(
                    div()
                        .test_id(TestId::ChatClear)
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(px(13.))
                        .line_height(relative(1.2))
                        .text_color(clear_ink)
                        .on_hover(on_clear_hover)
                        .cursor(crate::cursors::hand())
                        .button_stop(&t)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear_chat(window, cx);
                        }))
                        .child("Clear"),
                );
        }

        let pin_chat = active_chat.clone();
        let (pin_color, on_pin_hover) = hot_ink(TestId::ChatPin.element_id(), if pinned { t.c.ink } else { t.c.faint }, &t, window, cx);
        let (close_ink, on_close_hover) = hot_ink(TestId::ChatClose.element_id(), t.c.faint, &t, window, cx);
        tools = tools
            .child(ui::pressable(
                &TestId::ChatPin.element_id(),
                0.97,
                tokens::PRESS,
                div()
                    .test_id(TestId::ChatPin)
                    .size(r(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(pin_color)
                    .on_hover(on_pin_hover)
                    .cursor(crate::cursors::hand())
                    .button_stop(&t)
                    .on_click(move |_, _, cx| {
                        if let Some(chat) = &pin_chat {
                            chat.update(cx, |c, cx| c.toggle_pinned(cx));
                        }
                    })
                    .child(icon_with_stroke(Icon::Pin, r(15.), Stroke::W15).text_color(pin_color)),
                window,
                cx,
            ))
            .child(ui::pressable(
                &TestId::ChatClose.element_id(),
                0.97,
                tokens::PRESS,
                div()
                    .test_id(TestId::ChatClose)
                    .size(r(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(close_ink)
                    .on_hover(on_close_hover)
                    .cursor(crate::cursors::hand())
                    .button_stop(&t)
                    .on_click(|_, window, cx| Self::close(window, cx))
                    .child(icon_with_stroke(Icon::X, r(17.), Stroke::W15).text_color(close_ink)),
                window,
                cx,
            ));

        let header = div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(12.))
            .pt(px(20.))
            .pr(px(20.))
            .pb(px(10.))
            .pl(px(24.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .font_family(t.font.voice)
                            .text_size(px(17.))
                            .line_height(relative(1.2))
                            .text_color(t.c.riddle)
                            .child(effects::blot("duragon", r(13.), t.c.riddle))
                            .child(mind_name),
                    )
                    .child(
                        div()
                            .pr(px(8.))
                            .text_size(px(12.5))
                            .line_height(relative(1.45))
                            .text_color(t.c.faint)
                            .child(sub_text),
                    ),
            )
            .child(tools);

        // Scrollable message list
        let mut body = div()
            .id("chat-scroll-area")
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .pt(px(22.))
            .px(px(24.))
            .pb(px(24.))
            .flex()
            .flex_col()
            .gap(px(26.));

        // EarlierInChat disclosure when summary exists
        if !summary.is_empty() || summary_focused {
            let mut earlier = div().flex().flex_col().gap(px(8.)).mb(px(-6.));
            let chev_rot = ui::chevron_turn("chat-earlier-chev", self.summary_open, std::f32::consts::FRAC_PI_2, window, cx);
            let (earlier_ink, on_earlier_hover) = hot_ink("chat-earlier-toggle".into(), if self.summary_open { t.c.ink } else { t.c.faint }, &t, window, cx);
            earlier = earlier.child(
                div()
                    .id("chat-earlier-toggle")
                    .self_start()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(13.))
                    .line_height(relative(1.3))
                    .text_color(earlier_ink)
                    .on_hover(on_earlier_hover)
                    .cursor(crate::cursors::hand())
                    .button_stop(&t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.summary_open = !this.summary_open;
                        if !this.summary_open && this.summary_timer.take().is_some() {
                            this.save_summary(cx);
                        }
                        cx.notify();
                    }))
                    .child(
                        icon_with_stroke(Icon::ChevronRight, r(14.), Stroke::W16)
                            .text_color(if self.summary_open { t.c.ink } else { t.c.faint })
                            .with_transformation(Transformation::rotate(radians(chev_rot))),
                    )
                    .child("Earlier in this chat"),
            );
            if self.summary_open {
                earlier = earlier
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(relative(1.45))
                            .text_color(t.c.faint)
                            .child("What I remember of the start of this chat. Edit it to change what I keep."),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_h(px(120.))
                            .px(px(14.))
                            .py(px(12.))
                            .rounded(px(12.))
                            .border_1()
                            .border_color(if summary_focused { t.c.faint } else { t.c.rule })
                            .text_size(px(14.))
                            .line_height(relative(1.55))
                            .text_color(t.c.ink)
                            .cursor_text()
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                                TextField::focus(&this.summary, window, cx);
                                this.summary.update(cx, |f, cx| f.move_to_end(cx));
                            }))
                            .child(self.summary.clone()),
                    );
            }
            body = body.child(earlier);
        }

        if messages.is_empty() {
            body = body.child(
                div()
                    .font_family(t.font.voice)
                    .text_size(px(16.5))
                    .line_height(relative(1.55))
                    .text_color(t.c.riddle)
                    .child("I've read the whole note and its threads. Ask me anything about it."),
            );
            let mut chips_col = div().flex().flex_col().items_start().gap(px(8.)).mt(px(-8.));
            for (ci, chip) in CHIPS.iter().enumerate() {
                let chip_text = (*chip).to_string();
                let (chip_hot, on_chip_hover) = crate::ui::hot(&TestId::ChatChip(ci).element_id(), window, cx);
                let chip_ink = chip_hot.color("fg", t.c.graphite, t.c.ink, tokens::UI, window, cx);
                let chip_bg = chip_hot.color("bg", crate::theme::with_alpha(t.c.riddle_wash, 0.0), t.c.riddle_wash, tokens::UI, window, cx);
                chips_col = chips_col.child(
                    div()
                        .test_id(TestId::ChatChip(ci))
                        .px(px(14.))
                        .py(px(8.))
                        .rounded_full()
                        .border_1()
                        .border_color(t.c.rule)
                        .text_size(px(13.5))
                        .line_height(relative(1.3))
                        .text_color(chip_ink)
                        .bg(chip_bg)
                        .on_hover(on_chip_hover)
                        .cursor(crate::cursors::hand())
                        .button_stop(&t)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.submit(Some(chip_text.clone()), window, cx);
                        }))
                        .child(*chip),
                );
            }
            body = body.child(chips_col);
        } else {
            let chat_for_ask = active_chat.clone();
            if self.parsed.len() > messages.len() {
                let live: std::collections::HashSet<&str> = messages.iter().map(|m| m.id.as_str()).collect();
                self.parsed.retain(|k, _| live.contains(k.as_str()));
            }
            for (mi, m) in messages.iter().enumerate() {
                if m.author == Author::You {
                    let blocks = self.blocks_for(&m.id, &m.text);
                    let in_p = active_chat
                        .as_ref()
                        .and_then(|c| c.read(cx).fresh_elapsed_ms(&m.id, cx))
                        .map_or(1.0, |ms| crate::motion::Ease::Step.sample((ms / USER_IN_MS).clamp(0.0, 1.0)));
                    if in_p < 1.0 {
                        window.request_animation_frame();
                    }
                    let rise = if t.reduced_motion { 0.0 } else { 2.0 * (1.0 - in_p) };
                    let bubble = div()
                        .self_end()
                        .relative()
                        .top(px(rise))
                        .opacity(in_p)
                        .max_w(relative(0.85))
                        .px(px(14.))
                        .py(px(8.))
                        .rounded(px(16.))
                        .bg(t.c.shelf)
                        .child(render_ink_blocks(
                            InkTextProps {
                                id: ("chat-msg-you", mi).into(),
                                text: &m.text,
                                font_family: t.font.sans,
                                font_size: 14.0,
                                line_height: 1.5,
                                para_gap: 10.0,
                                color: t.c.ink,
                                elapsed_ms: None,
                                copyable: false,
                                symbols: &[],
                                on_ask: None,
                            },
                            &blocks,
                            window,
                            cx,
                        ));
                    body = body.child(bubble);
                } else {
                    let elapsed_ms = active_chat
                        .as_ref()
                        .and_then(|c| c.read(cx).fresh_elapsed_ms(&m.id, cx));
                    let on_ask: Option<super::ink_text::OnAskSymbol> = chat_for_ask.clone().map(|chat_ent| {
                        Arc::new(move |sym: Symbol, _window: &mut Window, cx: &mut App| {
                            let prompt = ask_about_symbol(&sym);
                            let near = ChatPanel::caret_paragraph(cx);
                            chat_ent.update(cx, |c, cx| c.send(prompt, near, cx));
                        }) as super::ink_text::OnAskSymbol
                    });

                    let blocks = self.blocks_for(&m.id, &m.text);
                    let mut reply = div().flex().flex_col().w_full().child(render_ink_blocks(
                        InkTextProps {
                            id: ("chat-msg-mind", mi).into(),
                            text: &m.text,
                            font_family: t.font.voice,
                            font_size: 16.5,
                            line_height: 1.55,
                            para_gap: 16.5 * 1.1,
                            color: t.c.riddle,
                            elapsed_ms,
                            copyable: true,
                            symbols: &m.symbols,
                            on_ask,
                        },
                        &blocks,
                        window,
                        cx,
                    ));

                    if m.trimmed {
                        reply = reply.child(
                            div()
                                .mt(px(6.))
                                .font_family(t.font.sans)
                                .text_size(px(12.5))
                                .line_height(relative(1.4))
                                .text_color(t.c.faint)
                                .child("Read around your cursor; the note was too long to read whole."),
                        );
                    }

                    if m.drawing != DrawingState::None {
                        let draw_fresh = active_chat
                            .as_ref()
                            .is_some_and(|c| c.read(cx).is_drawing_fresh(&m.id, cx));
                        let on_larger: Option<OnLarger> =
                            m.svg.clone().map(|svg_str| {
                                Arc::new(move |window: &mut Window, cx: &mut App| {
                                    Models::cloned(cx).layers.update(cx, |l, cx| {
                                        l.open(Layer::Modal(Modal::Drawing(svg_str.clone())), window, cx);
                                    });
                                }) as OnLarger
                            });
                        reply = reply.child(
                            div().mt(px(18.)).w_full().child(render_drawing_card(
                                ("chat-msg-drawing", mi),
                                m.drawing,
                                m.svg.as_deref(),
                                draw_fresh,
                                DrawingSize::Large,
                                self.forced_drawing_step,
                                on_larger,
                                window,
                                cx,
                            )),
                        );
                    }

                    body = body.child(reply);
                }
            }

            if waiting {
                body = body.child(
                    div().flex().child(effects::blot_waiting(
                        "chat-waiting-blot",
                        "thinking",
                        r(15.),
                        t.c.riddle,
                        window,
                        cx,
                    )),
                );
            }
        }

        let panel = div()
            .test_id(TestId::ChatPanel)
            .absolute()
            .top_0()
            .bottom_0()
            .right(-drawer_v.offset.x)
            .w(px(panel_w))
            .bg(t.c.paper)
            .border_l_1()
            .border_color(t.c.rule)
            .opacity(drawer_v.opacity)
            .flex()
            .flex_col()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body)
            .child(self.composer.clone());

        let mut layer = div().absolute().inset_0();
        if open && !pinned {
            layer = layer.child(
                div()
                    .id("chat-scrim")
                    .absolute()
                    .inset_0()
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        cx.stop_propagation();
                        Self::close(window, cx);
                    }),
            );
        }
        layer.child(panel).into_any_element()
    }
}

pub enum ComposerEvent {
    Submit,
}

impl EventEmitter<ComposerEvent> for ChatComposer {}

/// The chat input row: the field and its Send button, which follows whether there is anything to send.
pub struct ChatComposer {
    input: Entity<TextField>,
}

impl ChatComposer {
    fn new(cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextField::new(cx).placeholder("Ask about this note…"));
        cx.subscribe(&input, |_, _, event, cx| match event {
            TextFieldEvent::Changed => cx.notify(),
            TextFieldEvent::Submit { .. } => cx.emit(ComposerEvent::Submit),
            TextFieldEvent::Focus | TextFieldEvent::Blur => {}
        })
        .detach();
        Self { input }
    }
}

impl Render for ChatComposer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let can_send = !self.input.read(cx).text().trim().is_empty();
        let mut send_btn = div()
            .test_id(TestId::ChatSend)
            .flex_none()
            .size(r(30.))
            .rounded_full()
            .bg(t.c.ink)
            .text_color(t.c.paper)
            .flex()
            .items_center()
            .justify_center()
            .child(icon_with_stroke(Icon::ArrowUp, r(16.), Stroke::W18).text_color(t.c.paper));
        if can_send {
            send_btn = send_btn
                .cursor(crate::cursors::hand())
                .button_stop(&t)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ComposerEvent::Submit)));
        } else {
            send_btn = send_btn.opacity(0.3);
        }
        let send_btn = if can_send { ui::pressable(&TestId::ChatSend.element_id(), 0.97, tokens::PRESS, send_btn, window, cx) } else { send_btn.into_any_element() };

        let field = self.input.clone();
        let input = div()
            .test_id(TestId::ChatInput)
            .flex_1()
            .min_w_0()
            .py(px(6.))
            .font_family(t.font.sans)
            .text_size(px(15.))
            .line_height(relative(1.3))
            .text_color(t.c.ink)
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                TextField::focus(&field, window, cx);
            })
            .child(self.input.clone());

        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .border_t_1()
            .border_color(t.c.rule)
            .pt(px(14.))
            .pr(px(20.))
            .pb(px(18.))
            .pl(px(24.))
            .child(input)
            .child(send_btn)
    }
}
