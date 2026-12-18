//! `WidgetHost` and editor decoration widget views.
//!
//! Keeps live `AnyView` instances across renders keyed by `WidgetKey` so drafts, ink-in animations,
//! and drawing step states survive re-renders while never entering the document tree.
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use duragon_core::model::{AiTask, Author, DrawingState};
use duragon_editor::decorations::{Widget, WidgetKey, WidgetKind};
use gpui_kit::*;

use crate::effects;
use crate::state::{Layer, Modal, Models, Threads};
use crate::theme::{theme, ThemeState};
use crate::ui::{self, icon_with_stroke, r, Icon, Stroke};
use crate::views::drawing::{render_drawing_card, DrawingSize, OnLarger};
use crate::views::ink_text::{parse_reply, render_ink_blocks, Block, InkTextProps};
use crate::views::thread_card::{
    render_sources, render_thread_menu, OnMenuClose, ThreadCard, ThreadMenuProps, ThreadVariant,
};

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

    /// The thread cards mounted in the note: marks-mode cards and the open card of each inline answer.
    pub fn cards(&self, cx: &App) -> Vec<Entity<ThreadCard>> {
        self.views
            .values()
            .filter_map(|v| v.clone().downcast::<InlineThreadCardView>().ok().map(|c| c.read(cx).card.clone()))
            .collect()
    }

    /// The inline answers mounted in the note.
    pub fn answers(&self) -> Vec<Entity<InlineAnswerView>> {
        self.views.values().filter_map(|v| v.clone().downcast::<InlineAnswerView>().ok()).collect()
    }

    /// The `?` marks mounted in the note.
    pub fn q_marks(&self) -> Vec<Entity<QMarkView>> {
        self.views.values().filter_map(|v| v.clone().downcast::<QMarkView>().ok()).collect()
    }

    /// Closes the options menu of every live inline answer and marks-mode card; true if one was open.
    pub fn close_menus(&self, cx: &mut App) -> bool {
        let mut closed = false;
        for view in self.views.values() {
            if let Ok(answer) = view.clone().downcast::<InlineAnswerView>() {
                closed |= answer.update(cx, |a, cx| a.close_menu(cx));
            } else if let Ok(card) = view.clone().downcast::<InlineThreadCardView>() {
                let inner = card.read(cx).card.clone();
                closed |= inner.update(cx, |c, cx| c.close_menu(cx));
            }
        }
        closed
    }
}

/// Inline answer block widget.
pub struct InlineAnswerView {
    thread_id: Arc<str>,
    threads: Entity<Threads>,
    open_card: Option<Entity<ThreadCard>>,
    /// The reply typed but not sent when the card folded, handed to the next card.
    draft: String,
    menu_open: bool,
    motion: (f32, f32),
    parsed: Option<(String, Rc<Vec<Block>>)>,
}

impl InlineAnswerView {
    /// The opacity and vertical offset the settle animation drew last.
    pub fn settle(&self) -> (f32, f32) {
        self.motion
    }

    pub fn new(thread_id: Arc<str>, threads: Entity<Threads>, cx: &mut Context<Self>) -> Self {
        cx.observe(&threads, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        Self {
            thread_id,
            threads,
            open_card: None,
            draft: String::new(),
            menu_open: false,
            motion: (1.0, 0.0),
            parsed: None,
        }
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = std::mem::take(&mut self.menu_open);
        if was_open {
            cx.notify();
        }
        was_open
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
        let fresh = thread.messages.iter().any(|m| threads_ref.is_text_fresh(&m.id, cx));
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

        let note_size = f32::from(t.size.note);
        let answer_size = note_size * 1.06;
        let blot_top = (answer_size * 1.55 - 17.0) * 0.5;
        let blot_el: AnyElement = if fresh {
            effects::blot_landing(
                SharedString::from(format!("inline-answer-blot-{}", self.thread_id)),
                &self.thread_id,
                r(17.),
                t.c.riddle,
                t.c.paper,
                window,
                cx,
            )
        } else {
            effects::blot(&self.thread_id, r(17.), t.c.riddle).into_any_element()
        };

        let row_id: ElementId = SharedString::from(format!("inline-answer-{}", self.thread_id)).into();
        let (settle_opacity, settle_y) =
            crate::views::thread_motion::settle(SharedString::from(format!("inline-answer-settle-{}", self.thread_id)), window, cx);
        self.motion = (settle_opacity, settle_y);
        let (hovered, on_hover) = ui::hover(&row_id, window, cx);
        let replies_ink = ui::color((row_id.clone(), "replies"), if hovered { t.c.graphite } else { t.c.faint }, crate::motion::tokens::UI, window, cx);
        let opts_alpha = ui::fade((row_id.clone(), "options"), if hovered || self.menu_open { 1.0 } else { 0.0 }, crate::motion::tokens::UI, window, cx);
        let opts_id = ElementId::from(SharedString::from(format!("inline-answer-opts-{}", self.thread_id)));
        let (opts_fg, opts_bg, on_opts_hover) = crate::views::thread_card::icon_button_colors(&opts_id, self.menu_open, self.menu_open, &t, window, cx);

        let mut root = div()
            .id(row_id)
            .relative()
            .opacity(settle_opacity)
            .top(px(settle_y))
            .w_full()
            .my(px(18.))
            .pl(px(22.))
            .on_hover(on_hover)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_menu(cx);
                }),
            )
            // Keys stay inside the answer, except Escape, which the workspace answers, and typed text, which goes on to the reply field's input handler.
            .on_key_down(|e: &KeyDownEvent, _, cx| {
                let m = e.keystroke.modifiers;
                let typed = e.keystroke.key_char.as_deref().is_some_and(|c| !c.chars().all(char::is_control));
                if e.keystroke.key != "escape" && (!typed || m.control || m.platform || m.alt) {
                    cx.stop_propagation();
                }
            })
            .child(div().absolute().left(px(-2.)).top(px(blot_top)).child(blot_el));

        if is_open {
            self.menu_open = false;
            let card = self.open_card.get_or_insert_with(|| {
                let tid = self.thread_id.to_string();
                let th = self.threads.clone();
                let draft = std::mem::take(&mut self.draft);
                cx.new(|cx| {
                    let mut card = ThreadCard::new(tid, ThreadVariant::Inline, th, cx);
                    card.set_draft(draft, cx);
                    card
                })
            });
            return root.child(card.clone()).into_any_element();
        }
        if let Some(card) = self.open_card.take() {
            self.draft = card.read(cx).draft(cx).to_string();
        }

        let mut content = div().flex().flex_col().w_full().pr(px(32.));

        if let Some(m) = first_mind {
            let blocks = match &self.parsed {
                Some((src, blocks)) if src == &m.text => blocks.clone(),
                _ => {
                    let blocks = Rc::new(parse_reply(&m.text));
                    self.parsed = Some((m.text.clone(), blocks.clone()));
                    blocks
                }
            };
            let tid_click = self.thread_id.to_string();
            let threads_click = self.threads.clone();
            content = content.child(
                div()
                    .id(SharedString::from(format!("inline-answer-body-{}", self.thread_id)))
                    .w_full()
                    .cursor(crate::cursors::hand())
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        threads_click.update(cx, |th, cx| th.open_thread_in(Some(tid_click.clone()), window, cx));
                    })
                    .child(render_ink_blocks(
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
                        &blocks,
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
                        .text_color(replies_ink)
                        .child(label),
                );
            }

            if let Some(src_el) = render_sources(&m.sources, &t, window, cx) {
                content = content.child(src_el);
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

            // Hover/open Ellipsis options menu at top-right.
            let show_opts = hovered || self.menu_open || opts_alpha > 0.01;
            if show_opts {
                let mut opts = div().absolute().top(px(-1.)).right_0().opacity(opts_alpha).child(
                    div()
                        .id(opts_id)
                        .size(px(28.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(opts_fg)
                        .bg(opts_bg)
                        .cursor(crate::cursors::hand())
                        .on_hover(on_opts_hover)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.menu_open = !this.menu_open;
                                cx.notify();
                            }),
                        )
                        .child(icon_with_stroke(Icon::Ellipsis, r(16.), Stroke::W16).text_color(opts_fg)),
                );
                #[cfg(any(test, feature = "test-support"))]
                {
                    opts = opts.child(crate::verify::bounds::mark(format!("reply-menu-button:{}", self.thread_id)));
                }
                if ui::rising_live(SharedString::from(format!("inline-answer-menu-{}", self.thread_id)), self.menu_open, window, cx) {
                    let weak = cx.entity().downgrade();
                    let on_close: OnMenuClose = Arc::new(move |_, cx| {
                        let _ = weak.update(cx, |v, cx| {
                            v.menu_open = false;
                            cx.notify();
                        });
                    });
                    let menu_el = render_thread_menu(
                        ThreadMenuProps {
                            menu_id: SharedString::from(format!("inline-answer-menu-{}", self.thread_id)),
                            open: self.menu_open,
                            thread: &thread,
                            actions: ThreadVariant::Inline.actions(),
                            threads: self.threads.clone(),
                            on_close,
                            on_leave: None,
                        },
                        &t,
                        window,
                        cx,
                    );
                    if let Some(menu_el) = menu_el {
                        opts = opts.child(div().absolute().top_full().right_0().mt(px(4.)).child(menu_el));
                    }
                }
                root = root.child(opts);
            }
        } else if thinking {
            content = content.child(effects::blot_waiting(
                SharedString::from(format!("inline-answer-wait-{}", self.thread_id)),
                "thinking",
                r(16.),
                t.c.riddle,
                window,
                cx,
            ));
        }

        root.child(content).into_any_element()
    }
}

/// Inline `?` / blot mark widget for marks mode.
/// 18px blot box (body about 10.5px) + 2.5px dot in `riddle`. Negative margins keep the old 13px mark's row width and height.
pub struct QMarkView {
    thread_id: Arc<str>,
    threads: Entity<Threads>,
    opacity: f32,
}

impl QMarkView {
    pub fn new(thread_id: Arc<str>, threads: Entity<Threads>, cx: &mut Context<Self>) -> Self {
        cx.observe(&threads, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        Self { thread_id, threads, opacity: 1.0 }
    }

    /// The opacity the mark drew last.
    pub fn opacity(&self) -> f32 {
        self.opacity
    }
}

impl Render for QMarkView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let tid = self.thread_id.to_string();
        let threads = self.threads.clone();
        let is_open = threads.read(cx).open.as_deref() == Some(self.thread_id.as_ref());
        let id: ElementId = SharedString::from(format!("q-mark-{}", self.thread_id)).into();
        let opacity = crate::views::thread_motion::q_mark_in((id.clone(), "in"), window, cx);
        self.opacity = opacity;

        div()
            .id(id)
            .ml(px(3.5))
            .mr(px(-0.5))
            .my(px(-2.5))
            .flex()
            .items_center()
            .gap(px(2.))
            .opacity(opacity)
            .cursor(crate::cursors::hand())
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                let next = if is_open { None } else { Some(tid.clone()) };
                threads.update(cx, |th, cx| th.open_thread_in(next, window, cx));
            })
            .on_key_down(|_, _, cx| cx.stop_propagation())
            .child(effects::blot(&self.thread_id, r(18.), t.c.riddle))
            .child(div().size(px(2.5)).rounded_full().bg(t.c.riddle))
    }
}

/// Inline thread card mounted in marks mode when a question thread is opened.
pub struct InlineThreadCardView {
    card: Entity<ThreadCard>,
}

impl InlineThreadCardView {
    pub fn new(thread_id: Arc<str>, threads: Entity<Threads>, cx: &mut Context<Self>) -> Self {
        let tid = thread_id.to_string();
        let card = cx.new(|cx| ThreadCard::new(tid, ThreadVariant::Card, threads, cx));
        Self { card }
    }
}

impl Render for InlineThreadCardView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.card.clone()
    }
}
