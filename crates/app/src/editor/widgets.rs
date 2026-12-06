//! `WidgetHost` and editor decoration widget views (`design.md` §3.5, `InlineAnswer.svelte`, spec 7.11).
//!
//! Keeps live `AnyView` instances across renders keyed by `WidgetKey` so drafts, ink-in animations,
//! and drawing step states survive re-renders while never entering the document tree.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use duragon_core::model::{AiTask, Author, DrawingState};
use duragon_editor::decorations::{Widget, WidgetKey, WidgetKind};
use gpui_kit::*;

use crate::effects;
use crate::motion::{tokens, transition_visual, Visual, VisualExt};
use crate::state::{Layer, Modal, Models, Threads};
use crate::theme::{theme, ThemeState};
use crate::ui::r;
use crate::views::drawing::{render_drawing_card, DrawingSize, OnLarger};
use crate::views::ink_text::{render_ink_text, InkTextProps};

#[derive(Default)]
pub struct WidgetHost {
    views: HashMap<WidgetKey, AnyView>,
}

impl WidgetHost {
    /// Synchronizes live views with the currently computed decoration widgets.
    pub fn sync(&mut self, widgets: &[Widget], threads: &Entity<Threads>, cx: &mut App) {
        let live: HashSet<&WidgetKey> = widgets.iter().map(|w| &w.key).collect();
        self.views.retain(|k, _| live.contains(k));

        for w in widgets {
            if self.views.contains_key(&w.key) {
                continue;
            }
            let view: AnyView = match &w.kind {
                WidgetKind::InlineAnswer(id) => {
                    let id = id.clone();
                    let threads = threads.clone();
                    cx.new(|cx| InlineAnswerView::new(id, threads, cx)).into()
                }
                WidgetKind::QMark(id) => {
                    let id = id.clone();
                    let threads = threads.clone();
                    cx.new(|cx| QMarkView::new(id, threads, cx)).into()
                }
                WidgetKind::ThreadCard(id) => {
                    let id = id.clone();
                    let threads = threads.clone();
                    cx.new(|cx| InlineThreadCardView::new(id, threads, cx)).into()
                }
            };
            self.views.insert(w.key.clone(), view);
        }
    }

    pub fn view(&self, key: &WidgetKey) -> Option<AnyView> {
        self.views.get(key).cloned()
    }

    pub fn clear(&mut self) {
        self.views.clear();
    }
}

/// Inline answer block widget (`src/lib/components/InlineAnswer.svelte`, spec 7.11).
pub struct InlineAnswerView {
    thread_id: Arc<str>,
    threads: Entity<Threads>,
}

impl InlineAnswerView {
    pub fn new(thread_id: Arc<str>, threads: Entity<Threads>, cx: &mut Context<Self>) -> Self {
        cx.observe(&threads, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        Self { thread_id, threads }
    }
}

impl Render for InlineAnswerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let threads_ref = self.threads.read(cx);
        let Some(thread) = threads_ref.find(&self.thread_id).cloned() else {
            return div().into_any_element();
        };

        let first_mind = thread.messages.iter().find(|m| m.author == Author::Riddled).cloned();
        let replies = thread.messages.len().saturating_sub(1);
        let is_open = threads_ref.open.as_deref() == Some(self.thread_id.as_ref());
        let thinking = threads_ref
            .thinking
            .iter()
            .any(|e| e.task == AiTask::Answer && e.target == thread.quote);
        let elapsed_ms = first_mind
            .as_ref()
            .and_then(|m| threads_ref.text_fresh_elapsed_ms(&m.id, cx));
        let draw_fresh = first_mind
            .as_ref()
            .is_some_and(|m| threads_ref.is_drawing_fresh(&m.id, cx));

        let vis = transition_visual(
            SharedString::from(format!("inline-answer-settle-{}", self.thread_id)),
            Visual::SHOWN,
            tokens::SETTLE,
            window,
            cx,
        );

        let note_size = f32::from(t.size.note);
        let answer_size = note_size * 1.06;
        let tid_click = self.thread_id.to_string();
        let threads_click = self.threads.clone();

        let mut content = div().flex().flex_col().w_full().pr(px(32.));

        if let Some(m) = first_mind {
            content = content.child(
                div()
                    .id(SharedString::from(format!("inline-answer-body-{}", self.thread_id)))
                    .w_full()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        let next = if is_open { None } else { Some(tid_click.clone()) };
                        threads_click.update(cx, |th, cx| th.open_thread(next, cx));
                    })
                    .child(render_ink_text(
                        InkTextProps {
                            id: SharedString::from(format!("inline-answer-ink-{}", m.id)).into(),
                            text: &m.text,
                            font_family: t.font.voice,
                            font_size: answer_size,
                            line_height: 1.55,
                            para_gap: answer_size * 0.9,
                            color: t.c.riddle,
                            elapsed_ms,
                            copyable: true,
                            symbols: &m.symbols,
                            on_ask: None,
                        },
                        window,
                        cx,
                    )),
            );

            if replies > 0 {
                let label = if replies == 1 {
                    "1 reply".to_string()
                } else {
                    format!("{replies} replies")
                };
                content = content.child(
                    div()
                        .mt(px(6.))
                        .font_family(t.font.sans)
                        .text_size(px(12.5))
                        .line_height(relative(1.4))
                        .text_color(t.c.faint)
                        .child(label),
                );
            }

            if m.drawing != DrawingState::None {
                let on_larger: Option<OnLarger> = m.svg.clone().map(|svg_str| {
                    Arc::new(move |window: &mut Window, cx: &mut App| {
                        Models::cloned(cx).layers.update(cx, |l, cx| {
                            l.open(Layer::Modal(Modal::Drawing(svg_str.clone())), window, cx);
                        });
                    }) as OnLarger
                });
                content = content.child(
                    div().mt(px(12.)).w_full().child(render_drawing_card(
                        SharedString::from(format!("inline-answer-drawing-{}", m.id)),
                        m.drawing,
                        m.svg.as_deref(),
                        draw_fresh,
                        DrawingSize::Large,
                        None,
                        on_larger,
                        window,
                        cx,
                    )),
                );
            }
        } else if thinking {
            content = content.child(effects::blot::blot_waiting(
                SharedString::from(format!("inline-answer-wait-{}", self.thread_id)),
                "thinking",
                r(15.),
                t.c.riddle,
                window,
                cx,
            ));
        }

        let blot_top = (answer_size * 1.55 - 17.0) * 0.5;
        div()
            .id(SharedString::from(format!("inline-answer-{}", self.thread_id)))
            .relative()
            .w_full()
            .my(px(18.))
            .pl(px(22.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .absolute()
                    .left(px(-2.))
                    .top(px(blot_top))
                    .child(effects::blot::blot(&self.thread_id, r(17.), t.c.riddle)),
            )
            .child(content)
            .visual(SharedString::from(format!("inline-answer-vis-{}", self.thread_id)), vis)
    }
}

/// Inline `?` / blot mark widget for marks mode (P8 refines styling; E7 mounts and toggles open).
pub struct QMarkView {
    thread_id: Arc<str>,
    threads: Entity<Threads>,
}

impl QMarkView {
    pub fn new(thread_id: Arc<str>, threads: Entity<Threads>, cx: &mut Context<Self>) -> Self {
        cx.observe(&threads, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        Self { thread_id, threads }
    }
}

impl Render for QMarkView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let tid = self.thread_id.to_string();
        let threads = self.threads.clone();
        let is_open = threads.read(cx).open.as_deref() == Some(self.thread_id.as_ref());
        div()
            .id(SharedString::from(format!("q-mark-{}", self.thread_id)))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                let next = if is_open { None } else { Some(tid.clone()) };
                threads.update(cx, |th, cx| th.open_thread(next, cx));
            })
            .on_key_down(|_, _, cx| cx.stop_propagation())
            .child(effects::blot::blot(&self.thread_id, r(13.), t.c.riddle))
    }
}

/// Inline thread card placeholder mounted in marks mode when a question thread is opened (P8 expands).
pub struct InlineThreadCardView {
    thread_id: Arc<str>,
    threads: Entity<Threads>,
}

impl InlineThreadCardView {
    pub fn new(thread_id: Arc<str>, threads: Entity<Threads>, cx: &mut Context<Self>) -> Self {
        cx.observe(&threads, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        Self { thread_id, threads }
    }
}

impl Render for InlineThreadCardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let Some(thread) = self.threads.read(cx).find(&self.thread_id).cloned() else {
            return div().into_any_element();
        };
        let first_text = thread
            .messages
            .iter()
            .find(|m| m.author == Author::Riddled)
            .map(|m| m.text.clone())
            .unwrap_or_default();
        div()
            .id(SharedString::from(format!("inline-thread-card-{}", self.thread_id)))
            .w_full()
            .my(px(12.))
            .p(px(14.))
            .rounded(px(10.))
            .border_1()
            .border_color(t.c.rule)
            .bg(t.c.paper)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(|_, _, cx| cx.stop_propagation())
            .child(render_ink_text(
                InkTextProps {
                    id: SharedString::from(format!("inline-thread-ink-{}", self.thread_id)).into(),
                    text: &first_text,
                    font_family: t.font.voice,
                    font_size: 15.0,
                    line_height: 1.55,
                    para_gap: 12.0,
                    color: t.c.riddle,
                    elapsed_ms: None,
                    copyable: true,
                    symbols: &[],
                    on_ask: None,
                },
                window,
                cx,
            ))
            .into_any_element()
    }
}
