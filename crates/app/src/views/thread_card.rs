//! Thread card, inline thread body, marks-mode card, dialog thread body, and `ThreadMenu`
//! (`Thread.svelte`, `ThreadMenu.svelte`, `Sources.svelte`, spec 4.6 & 4.17).
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::ui::KeyStop;
use duragon_core::model::{Author, DrawingState, Message, Source, Thread, ThreadStatus};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::effects;
use crate::motion::tokens;
use crate::state::chat::ink_window_ms;
use crate::state::threads::Threads;
use crate::state::{Layer, Modal, Models};
use crate::theme::{theme, Theme, ThemeState};
use crate::ui::text_field::{EnterKey, TextField, TextFieldEvent};
use crate::ui::{self, icon_with_stroke, r, Icon, Stroke};
use crate::views::drawing::{render_drawing_card, DrawingSize, OnLarger};
use crate::views::ink_text::{ask_about_symbol, parse_reply, render_ink_blocks, Block, InkTextProps, OnAskSymbol};
use crate::views::thread_motion::{self, clip_wipe, ThreadMotion};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MarginSide {
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThreadVariant {
    Margin(MarginSide),
    Inline,
    Card,
    Dialog,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThreadAction {
    Full,
    Resolve,
    Copy,
    Speak,
    Note,
    Margin,
    Dismiss,
}

impl ThreadVariant {
    pub fn actions(self) -> &'static [ThreadAction] {
        match self {
            Self::Inline => &[
                ThreadAction::Copy,
                ThreadAction::Speak,
                ThreadAction::Note,
                ThreadAction::Margin,
                ThreadAction::Dismiss,
            ],
            Self::Dialog => &[
                ThreadAction::Resolve,
                ThreadAction::Copy,
                ThreadAction::Speak,
                ThreadAction::Note,
                ThreadAction::Dismiss,
            ],
            Self::Margin(_) | Self::Card => &[
                ThreadAction::Full,
                ThreadAction::Resolve,
                ThreadAction::Copy,
                ThreadAction::Speak,
                ThreadAction::Note,
                ThreadAction::Dismiss,
            ],
        }
    }
}

fn active_mind_name(cx: &App) -> String {
    let Some(models) = cx.try_global::<Models>() else {
        return "Duragon".to_string();
    };
    let Some(scope) = models.session.read(cx).scope() else {
        return "Duragon".to_string();
    };
    let rid = &scope.note.read(cx).note.riddler_id;
    models
        .library
        .read(cx)
        .minds
        .iter()
        .find(|m| m.id == *rid)
        .map(|m| m.name.clone())
        .unwrap_or_else(|| "Duragon".to_string())
}

fn host_of(url: &str) -> String {
    let stripped = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let host = stripped.split('/').next().unwrap_or(stripped);
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

/// Renders up to 3 source links (`Sources.svelte`, spec 4.17).
pub fn render_sources(sources: &[Source], t: &Theme, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if sources.is_empty() {
        return None;
    }
    let mut row = div()
        .mt(px(8.))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .font_family(t.font.sans)
        .text_size(px(12.5))
        .line_height(relative(1.4))
        .text_color(t.c.faint)
        .child(icon_with_stroke(Icon::Globe, r(12.), Stroke::W15).text_color(t.c.faint));

    for (i, src) in sources.iter().take(3).enumerate() {
        if i > 0 {
            row = row.child(div().text_color(t.c.faint).child("\u{00B7}"));
        }
        let url = src.url.clone();
        let label = host_of(&src.url);
        let link_id = ElementId::from(SharedString::from(format!("source-{i}-{label}")));
        let (hot, on_hover) = ui::hot(&link_id, window, cx);
        let ink = hot.color("fg", t.c.faint, t.c.ink, tokens::UI, window, cx);
        row = row.child(
            div()
                .id(link_id)
                .text_color(ink)
                .cursor(crate::cursors::hand())
                .on_hover(on_hover)
                .hover(|s| s.underline())
                .press(t, move |_, _, cx| {
                    cx.stop_propagation();
                    if url.starts_with("https://") || url.starts_with("http://") {
                        cx.open_url(&url);
                    }
                })
                .child(label),
        );
    }
    Some(row.into_any_element())
}

pub type OnMenuClose = Arc<dyn Fn(&mut Window, &mut App)>;
pub type OnThreadLeave = Arc<dyn Fn(ThreadStatus, &mut Window, &mut App)>;

/// Props for [`render_thread_menu`].
pub struct ThreadMenuProps<'a> {
    pub menu_id: SharedString,
    pub open: bool,
    pub thread: &'a Thread,
    pub actions: &'a [ThreadAction],
    pub threads: Entity<Threads>,
    pub on_close: OnMenuClose,
    pub on_leave: Option<OnThreadLeave>,
}

/// `rise|global` y -4, scale .97, 160ms, from the top-right corner (`ThreadMenu.svelte:56,74`).
pub const THREAD_MENU: ui::Rising = ui::Rising { origin: ui::Origin::TopRight, y: -4.0, ms: 160 };

/// Renders the `ThreadMenu` popover (`ThreadMenu.svelte`, spec 4.6).
pub fn render_thread_menu(props: ThreadMenuProps<'_>, t: &Theme, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let ThreadMenuProps { menu_id, open, thread, actions, threads, on_close, on_leave } = props;
    if !ui::rising_live(menu_id.clone(), open, window, cx) {
        return None;
    }
    let keys = {
        let close = on_close.clone();
        ui::menu_keys(&menu_id.clone().into(), open, std::rc::Rc::new(move |w, cx| close(w, cx)), window, cx)
    };
    let last_mind = thread.messages.iter().rev().find(|m| m.author == Author::Riddled).cloned();
    let playing = cx.try_global::<Models>().is_some_and(|m| {
        let v = m.voice.read(cx);
        v.playing && last_mind.as_ref().is_some_and(|lm| v.speaking_message_id.as_deref() == Some(lm.id.as_str()))
    });

    let max_h = (f32::from(window.viewport_size().height) - 48.0).clamp(120.0, 360.0);
    let mut list = keys
        .wrap(div().id(menu_id.clone()))
        .min_w(r(148.))
        .max_h(r(max_h))
        .overflow_hidden()
        .p(r(4.))
        .rounded(r(8.))
        .bg(t.c.paper)
        .border(t.size.border_thickness)
        .border_color(t.c.rule)
        .shadow(ui::shadows(&t.shadow.lift))
        .flex()
        .flex_col()
        .font_family(t.font.sans)
        .text_size(r(13.))
        .line_height(relative(1.3))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down_out({
            let close = on_close.clone();
            move |_, window, cx| {
                let close = close.clone();
                window.defer(cx, move |window, cx| close(window, cx));
            }
        })
        .on_scroll(|_, _, cx| cx.stop_propagation());

    #[cfg(any(test, feature = "test-support"))]
    {
        list = list.relative().child(crate::verify::bounds::mark(format!("reply-menu-panel:{menu_id}")));
    }

    for &action in actions {
        let label: &'static str = match action {
            ThreadAction::Full => "Open full screen",
            ThreadAction::Resolve => "Resolve",
            ThreadAction::Copy => "Copy",
            ThreadAction::Speak => {
                if playing {
                    "Stop reading"
                } else {
                    "Read aloud"
                }
            }
            ThreadAction::Note => "Make a note",
            ThreadAction::Margin => "Move to margin",
            ThreadAction::Dismiss => "Dismiss",
        };
        let item_id = SharedString::from(format!("{menu_id}-{label}"));
        let thread_clone = thread.clone();
        let threads_clone = threads.clone();
        let on_close_c = on_close.clone();
        let on_leave_c = on_leave.clone();
        let last_mind_c = last_mind.clone();

        let row_id = ElementId::Name(item_id);
        let (hovered, on_hover) = ui::hover(&row_id, window, cx);
        let row_bg = ui::color((row_id.clone(), "bg"), if hovered { t.c.shelf } else { crate::theme::with_alpha(t.c.shelf, 0.0) }, tokens::UI_FAST, window, cx);
        let row_fg = ui::color((row_id.clone(), "fg"), if hovered { t.c.ink } else { t.c.graphite }, tokens::UI_FAST, window, cx);

        list = list.child(
            div()
                .id(row_id)
                .flex()
                .items_center()
                .min_h(r(32.))
                .px(r(10.))
                .py(r(6.))
                .rounded(r(7.))
                .whitespace_nowrap()
                .bg(row_bg)
                .text_color(row_fg)
                .cursor(crate::cursors::hand())
                .on_hover(on_hover)
                .press_item(t, move |_, window, cx| {
                    cx.stop_propagation();
                    on_close_c(window, cx);
                    match action {
                        ThreadAction::Full => {
                            if let Some(models) = cx.try_global::<Models>() {
                                let layers = models.layers.clone();
                                let tid = thread_clone.id.clone();
                                layers.update(cx, |l, cx| {
                                    l.open(Layer::Modal(Modal::ThreadFull(tid)), window, cx);
                                });
                            }
                        }
                        ThreadAction::Resolve => {
                            if let Some(ref leave) = on_leave_c {
                                leave(ThreadStatus::Resolved, window, cx);
                            } else {
                                let tid = thread_clone.id.clone();
                                threads_clone.update(cx, |th, cx| th.set_status(tid, ThreadStatus::Resolved, cx));
                            }
                        }
                        ThreadAction::Dismiss => {
                            if let Some(ref leave) = on_leave_c {
                                leave(ThreadStatus::Dismissed, window, cx);
                            } else {
                                let tid = thread_clone.id.clone();
                                threads_clone.update(cx, |th, cx| th.set_status(tid, ThreadStatus::Dismissed, cx));
                            }
                        }
                        ThreadAction::Copy => {
                            let mind = active_mind_name(cx);
                            let txt = Threads::thread_text(&thread_clone, &mind);
                            cx.write_to_clipboard(ClipboardItem::new_string(txt));
                        }
                        ThreadAction::Speak => {
                            if let (Some(lm), Some(models)) = (last_mind_c.as_ref(), cx.try_global::<Models>()) {
                                let voice = models.voice.clone();
                                if playing {
                                    voice.update(cx, |v, cx| v.stop_speaking(cx));
                                } else {
                                    voice.update(cx, |v, cx| v.read_aloud(Some(lm.id.clone()), lm.text.clone(), None, cx));
                                }
                            }
                        }
                        ThreadAction::Note => {
                            let tid = thread_clone.id.clone();
                            threads_clone.update(cx, |th, cx| th.make_note(tid, cx));
                        }
                        ThreadAction::Margin => {
                            let tid = thread_clone.id.clone();
                            threads_clone.update(cx, |th, cx| th.move_to_margin_in(tid, window, cx));
                        }
                    }
                })
                .child(label),
        );
    }

    ui::rising(menu_id, open, THREAD_MENU, list, window, cx).map(|menu| deferred(menu).with_priority(30).into_any_element())
}

/// Interactive thread view for all four variants (`margin`, `inline`, `card`, `dialog`).
pub struct ThreadCard {
    pub thread_id: String,
    pub variant: ThreadVariant,
    threads: Entity<Threads>,
    reply: Entity<TextField>,
    scroll: ScrollHandle,
    menu_open: bool,
    leaving: bool,
    autofocused_inline: bool,
    mounted_at: Instant,
    /// Message, drawing and waiting count the scroll last followed; `None` while folded.
    seen: Option<usize>,
    overflows: bool,
    motion: ThreadMotion,
    /// Parsed blocks per message id, keyed by the text they were parsed from.
    parsed: HashMap<String, (String, Rc<Vec<Block>>)>,
}

impl ThreadCard {
    pub fn new(thread_id: String, variant: ThreadVariant, threads: Entity<Threads>, cx: &mut Context<Self>) -> Self {
        cx.observe(&threads, |_, _, cx| cx.notify()).detach();
        if let Some(models) = cx.try_global::<Models>() {
            let voice = models.voice.clone();
            cx.observe(&voice, |_, _, cx| cx.notify()).detach();
        }
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        let reply = cx.new(|cx| {
            TextField::new(cx)
                .multi_line(EnterKey::SubmitShiftNewline)
                .max_len(4000)
                .placeholder("Write back…")
                .placeholder_color(|t| Hsla::from(t.c.faint).opacity(0.7))
        });
        cx.subscribe(&reply, |this, _, event, cx| match event {
            TextFieldEvent::Changed => cx.notify(),
            TextFieldEvent::Submit { .. } => this.submit(cx),
            TextFieldEvent::Focus | TextFieldEvent::Blur => cx.notify(),
        })
        .detach();
        Self {
            thread_id,
            variant,
            threads,
            reply,
            scroll: ScrollHandle::new(),
            menu_open: false,
            leaving: false,
            autofocused_inline: false,
            mounted_at: cx.background_executor().now(),
            seen: None,
            overflows: false,
            motion: ThreadMotion::default(),
            parsed: HashMap::new(),
        }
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

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.reply.read(cx).focus_handle()
    }

    /// What the last frame of this thread drew.
    pub fn motion(&self) -> ThreadMotion {
        self.motion
    }

    pub fn caret_visible(&self, cx: &App) -> bool {
        self.reply.read(cx).caret_visible()
    }

    pub fn set_variant(&mut self, variant: ThreadVariant, cx: &mut Context<Self>) {
        if self.variant != variant {
            self.variant = variant;
            cx.notify();
        }
    }

    /// How far the message list is scrolled down and how far it can scroll, in pixels.
    pub fn scroll_extent(&self) -> (f32, f32) {
        (-f32::from(self.scroll.offset().y), f32::from(self.scroll.max_offset().y))
    }

    pub fn menu_open(&self) -> bool {
        self.menu_open
    }

    pub fn set_menu_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.menu_open != open {
            self.menu_open = open;
            cx.notify();
        }
    }

    pub fn close_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.menu_open {
            self.menu_open = false;
            cx.notify();
            true
        } else {
            false
        }
    }

    pub fn draft<'a>(&self, cx: &'a App) -> &'a str {
        self.reply.read(cx).text()
    }

    pub fn set_draft(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        self.reply.update(cx, |f, cx| f.set_text(&text, cx));
        cx.notify();
    }

    pub fn submit(&mut self, cx: &mut Context<Self>) {
        let trimmed = self.draft(cx).trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.reply.update(cx, |f, cx| f.set_text("", cx));
        let tid = self.thread_id.clone();
        self.threads.update(cx, |th, cx| th.reply(tid, trimmed, cx));
        cx.notify();
    }

    pub fn leave(&mut self, status: ThreadStatus, cx: &mut Context<Self>) {
        self.menu_open = false;
        self.leaving = true;
        cx.notify();
        let tid = self.thread_id.clone();
        let threads = self.threads.clone();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            cx.update(|cx| {
                threads.update(cx, |th, cx| th.set_status(tid, status, cx));
            });
        })
        .detach();
    }


    fn render_message(
        &mut self,
        m: &Message,
        idx: usize,
        metrics: (f32, f32),
        t: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (font_size, line_height) = metrics;
        let mt = if idx == 0 {
            0.0
        } else if matches!(self.variant, ThreadVariant::Inline) {
            12.0
        } else {
            16.0
        };
        let blocks = self.blocks_for(&m.id, &m.text);

        if m.author == Author::You {
            let is_margin = matches!(self.variant, ThreadVariant::Margin(_));
            let ink = render_ink_blocks(
                InkTextProps {
                    id: SharedString::from(format!("thread-ink-{}-{}", self.thread_id, m.id)).into(),
                    text: &m.text,
                    font_family: if is_margin { t.font.serif } else { t.font.sans },
                    font_size,
                    line_height,
                    para_gap: 10.0,
                    color: t.c.graphite,
                    elapsed_ms: None,
                    copyable: false,
                    symbols: &[],
                    on_ask: None,
                },
                &blocks,
                window,
                cx,
            );
            return div().mt(px(mt)).w_full().child(ink).into_any_element();
        }

        let threads_ref = self.threads.read(cx);
        let card_ink = (self.variant == ThreadVariant::Card)
            .then(|| cx.background_executor().now().saturating_duration_since(self.mounted_at))
            .map(|d| d.as_secs_f32() * 1000.0)
            .filter(|ms| *ms < ink_window_ms(&m.text));
        let elapsed_ms = threads_ref.text_fresh_elapsed_ms(&m.id, cx).or(card_ink);
        let draw_fresh = threads_ref.is_drawing_fresh(&m.id, cx);
        let playing = cx.try_global::<Models>().is_some_and(|models| {
            let v = models.voice.read(cx);
            v.playing && v.speaking_message_id.as_deref() == Some(m.id.as_str())
        });

        let threads_for_ask = self.threads.clone();
        let tid_for_ask = self.thread_id.clone();
        let on_ask: Option<OnAskSymbol> = Some(Arc::new(move |sym, _, cx| {
            let prompt = ask_about_symbol(&sym);
            threads_for_ask.update(cx, |th, cx| th.reply(tid_for_ask.clone(), prompt, cx));
        }));

        let msg_font = if matches!(self.variant, ThreadVariant::Margin(_)) { t.font.serif } else { t.font.voice };
        let ink_el = render_ink_blocks(
            InkTextProps {
                id: SharedString::from(format!("thread-ink-{}-{}", self.thread_id, m.id)).into(),
                text: &m.text,
                font_family: msg_font,
                font_size,
                line_height,
                para_gap: font_size * 0.7,
                color: t.c.riddle,
                elapsed_ms,
                copyable: true,
                symbols: &m.symbols,
                on_ask,
            },
            &blocks,
            window,
            cx,
        );

        let mid_speak = m.id.clone();
        let mtext_speak = m.text.clone();
        let speak_id = ElementId::from(SharedString::from(format!("thread-speak-{}", m.id)));
        let (speak_hot, on_speak_hover) = ui::hot(&speak_id, window, cx);
        let speak_ink = speak_hot.color("fg", t.c.faint, t.c.ink, tokens::UI, window, cx);
        let speak_btn = div()
            .id(speak_id)
            .flex_none()
            .size(px(20.))
            .ml(px(6.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(speak_ink)
            .cursor(crate::cursors::hand())
            .on_hover(on_speak_hover)
            .press(t, move |_, _, cx| {
                cx.stop_propagation();
                if let Some(models) = cx.try_global::<Models>() {
                    let voice = models.voice.clone();
                    if playing {
                        voice.update(cx, |v, cx| v.stop_speaking(cx));
                    } else {
                        voice.update(cx, |v, cx| v.read_aloud(Some(mid_speak.clone()), mtext_speak.clone(), None, cx));
                    }
                }
            })
            .child(if playing {
                div().size(px(8.)).rounded(px(1.5)).bg(t.c.ink).into_any_element()
            } else {
                icon_with_stroke(Icon::Volume2, r(12.), Stroke::W17)
                    .text_color(t.c.faint)
                    .into_any_element()
            });

        let text_el: AnyElement = if matches!(self.variant, ThreadVariant::Inline) && idx == 0 {
            let threads_close = self.threads.clone();
            div()
                .id(SharedString::from(format!("inline-first-close-{}", self.thread_id)))
                .flex_1()
                .min_w_0()
                .cursor(crate::cursors::hand())
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    threads_close.update(cx, |th, cx| th.open_thread_in(None, window, cx));
                })
                .child(ink_el)
                .into_any_element()
        } else {
            div().flex_1().min_w_0().child(ink_el).into_any_element()
        };

        let mut msg_col = div().mt(px(mt)).w_full().flex().flex_col();
        if matches!(self.variant, ThreadVariant::Margin(_)) {
            msg_col = msg_col
                .child(div().w_full().child(text_el))
                .child(div().mt(px(2.)).flex().items_center().justify_end().child(speak_btn));
        } else {
            msg_col = msg_col.child(div().flex().items_end().w_full().child(text_el).child(speak_btn));
        }

        if let Some(src_el) = render_sources(&m.sources, t, window, cx) {
            msg_col = msg_col.child(src_el);
        }

        if m.trimmed {
            msg_col = msg_col.child(
                div()
                    .mt(px(6.))
                    .font_family(t.font.sans)
                    .text_size(px(12.5))
                    .line_height(relative(1.4))
                    .text_color(t.c.faint)
                    .child("Read around this passage; the note was too long to read whole."),
            );
        }

        if m.drawing != DrawingState::None {
            let draw_size = match self.variant {
                ThreadVariant::Dialog => DrawingSize::Dialog,
                ThreadVariant::Margin(_) => DrawingSize::Margin,
                ThreadVariant::Inline | ThreadVariant::Card => DrawingSize::Large,
            };
            let on_larger: Option<OnLarger> = m.svg.clone().map(|svg_str| {
                Arc::new(move |window: &mut Window, cx: &mut App| {
                    if let Some(models) = cx.try_global::<Models>() {
                        let layers = models.layers.clone();
                        layers.update(cx, |l, cx| {
                            l.open(Layer::Modal(Modal::Drawing(svg_str.clone())), window, cx);
                        });
                    }
                }) as OnLarger
            });
            let art_mt = if matches!(self.variant, ThreadVariant::Dialog) { 18.0 } else { 14.0 };
            msg_col = msg_col.child(
                div().mt(px(art_mt)).w_full().child(render_drawing_card(
                    SharedString::from(format!("thread-draw-{}-{}", self.thread_id, m.id)),
                    m.drawing,
                    m.svg.as_deref(),
                    draw_fresh,
                    draw_size,
                    None,
                    on_larger,
                    window,
                    cx,
                )),
            );
        }

        msg_col.into_any_element()
    }
}

/// The colours of a 28px round icon button (`Thread.svelte .icon`): graphite-to-ink and a rule wash on hover, 150ms.
/// `lit` holds the ink (a pinned pin, an open menu), `washed` the wash.
pub(crate) fn icon_button_colors(id: &ElementId, lit: bool, washed: bool, t: &Theme, window: &mut Window, cx: &mut App) -> (Rgba, Rgba, impl Fn(&bool, &mut Window, &mut App) + 'static) {
    let (hot, on_hover) = ui::hot(id, window, cx);
    let fg = hot.color("fg", if lit { t.c.ink } else { t.c.faint }, t.c.ink, tokens::UI, window, cx);
    let clear = crate::theme::with_alpha(t.c.rule, 0.0);
    let bg = hot.color("bg", if washed { crate::theme::with_alpha(t.c.rule, 0.5) } else { clear }, crate::theme::with_alpha(t.c.rule, 0.5), tokens::UI, window, cx);
    (fg, bg, on_hover)
}

impl Render for ThreadCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let (thread, unfolded, waiting, fresh, first_elapsed_ms, drawn_fresh) = {
            let threads_ref = self.threads.read(cx);
            let Some(thread) = threads_ref.find(&self.thread_id).cloned() else {
                return div().into_any_element();
            };
            let unfolded = threads_ref.open.as_deref() == Some(self.thread_id.as_str());
            let waiting = threads_ref.replying.contains(&self.thread_id);
            let fresh = thread.messages.iter().any(|m| threads_ref.is_text_fresh(&m.id, cx));
            let first_elapsed_ms = thread
                .messages
                .first()
                .and_then(|m| threads_ref.text_fresh_elapsed_ms(&m.id, cx));
            let drawn_fresh = thread
                .messages
                .iter()
                .find(|m| m.drawing != DrawingState::None)
                .is_some_and(|d| threads_ref.is_drawing_fresh(&d.id, cx));
            (thread, unfolded, waiting, fresh, first_elapsed_ms, drawn_fresh)
        };
        let is_open = matches!(self.variant, ThreadVariant::Dialog | ThreadVariant::Inline | ThreadVariant::Card) || unfolded;
        if !self.parsed.is_empty() {
            self.parsed.retain(|id, _| thread.messages.iter().any(|m| m.id == *id));
        }
        let first = thread.messages.first().cloned();
        let replies = thread.messages.len().saturating_sub(1);
        let drawn = thread.messages.iter().find(|m| m.drawing != DrawingState::None).cloned();

        // Inline variant autofocuses the reply field once when opened (`Thread.svelte:96-98`).
        if matches!(self.variant, ThreadVariant::Inline) && !self.autofocused_inline {
            self.autofocused_inline = true;
            TextField::focus(&self.reply, window, cx);
        }

        let note_size = f32::from(t.size.note);
        let (font_size, line_height) = match self.variant {
            ThreadVariant::Dialog => (note_size, 1.45),
            ThreadVariant::Card | ThreadVariant::Inline => (note_size * 1.0, 1.45),
            ThreadVariant::Margin(_) => ((note_size * 0.875).round(), 1.35),
        };
        let body_font = if matches!(self.variant, ThreadVariant::Margin(_)) { t.font.serif } else { t.font.voice };

        let mut root = div()
            .id(SharedString::from(format!("thread-card-{}-{:?}", self.thread_id, self.variant)))
            .relative()
            .w_full()
            .font_family(body_font)
            .text_size(px(font_size))
            .line_height(relative(line_height))
            .text_color(t.c.riddle);

        if !is_open {
            let tid_open = self.thread_id.clone();
            let threads_open = self.threads.clone();
            root = root.cursor(crate::cursors::hand()).on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                threads_open.update(cx, |th, cx| th.open_thread_in(Some(tid_open.clone()), window, cx));
            });
        } else {
            root = root.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_menu(cx);
                }),
            );
        }

        // Hovering any variant lights its anchor and tether.
        let tid_hover = self.thread_id.clone();
        let threads_hover = self.threads.clone();
        root = root.on_hover(move |hovered, _, cx| {
            let next = if *hovered { Some(tid_hover.clone()) } else { None };
            threads_hover.update(cx, |th, cx| {
                if *hovered || th.hover.as_deref() == Some(tid_hover.as_str()) {
                    th.set_hover(next, cx);
                }
            });
        });

        self.motion = ThreadMotion::default();
        let tid = self.thread_id.clone();
        match self.variant {
            ThreadVariant::Margin(_) | ThreadVariant::Card => {
                let (opacity, y) = thread_motion::settle(SharedString::from(format!("thread-settle-{tid}")), window, cx);
                self.motion.opacity = opacity;
                self.motion.y = y;
            }
            ThreadVariant::Inline => {
                let (wipe, opacity) = thread_motion::unfold(SharedString::from(format!("thread-unfold-{tid}")), window, cx);
                self.motion.wipe = wipe;
                self.motion.opacity = opacity;
            }
            ThreadVariant::Dialog => {}
        }
        let (leave_opacity, leave_y) =
            thread_motion::leave(SharedString::from(format!("thread-leave-{tid}")), self.variant, self.leaving, window, cx);
        self.motion.opacity *= leave_opacity;
        self.motion.y += leave_y;
        root = root.opacity(self.motion.opacity).top(px(self.motion.y));

        match self.variant {
            ThreadVariant::Margin(MarginSide::Right) => {
                root = root.pl(px(21.));
            }
            ThreadVariant::Margin(MarginSide::Left) => {
                root = root.pr(px(21.));
            }
            ThreadVariant::Card => {
                root = root
                    .my(px(14.))
                    .px(px(20.))
                    .pt(px(18.))
                    .pb(px(14.))
                    .rounded(px(14.))
                    .border(t.size.border_thickness)
                    .border_color(t.c.rule)
                    .bg(t.c.paper);
            }
            ThreadVariant::Inline | ThreadVariant::Dialog => {}
        }

        // Margin blot + vertical edge line (when open).
        if let ThreadVariant::Margin(side) = self.variant {
            let blot_el: AnyElement = if fresh {
                effects::blot_landing(
                    SharedString::from(format!("thread-blot-{}", self.thread_id)),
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
            let mut slot = div().absolute().top(px(4.)).flex().child(blot_el);
            slot = match side {
                MarginSide::Right => slot.left(px(-9.)),
                MarginSide::Left => slot.right(px(-9.)),
            };
            root = root.child(slot);

            if is_open {
                let (edge_frac, edge_alpha) =
                    thread_motion::edge(SharedString::from(format!("thread-edge-{}", self.thread_id)), window, cx);
                self.motion.edge_height = edge_frac;
                self.motion.edge_alpha = edge_alpha;
                let edge_color = Hsla::from(t.c.riddle).opacity(0.32 * edge_alpha);
                let mut edge = div()
                    .absolute()
                    .top(px(26.))
                    .bottom_0()
                    .w(px(1.5))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, (), window, _| {
                                let h = bounds.size.height * edge_frac;
                                if h > px(0.5) {
                                    window.paint_quad(fill(
                                        Bounds::new(bounds.origin, size(px(1.5), h)),
                                        edge_color,
                                    ));
                                }
                            },
                        )
                        .size_full(),
                    );
                edge = match side {
                    MarginSide::Right => edge.left(px(-1.5)),
                    MarginSide::Left => edge.right(px(-1.5)),
                };
                root = root.child(edge);
            }
        }

        if !is_open {
            self.seen = None;
            // Collapsed margin thread card: keep the same left alignment and 6px right padding as
            // the open message list so clicking a thread never shifts or re-wraps its text.
            let tid_open = self.thread_id.clone();
            let threads_open = self.threads.clone();
            let mut btn = div()
                .id(SharedString::from(format!("thread-first-{}", self.thread_id)))
                .w_full()
                .pr(px(6.))
                .flex()
                .flex_col()
                .cursor(crate::cursors::hand())
                .press(&t, move |_, window, cx| {
                    cx.stop_propagation();
                    threads_open.update(cx, |th, cx| th.open_thread_in(Some(tid_open.clone()), window, cx));
                });
            if let Some(m) = first {
                let blocks = self.blocks_for(&m.id, &m.text);
                btn = btn.child(render_ink_blocks(
                    InkTextProps {
                        id: SharedString::from(format!("thread-collapsed-ink-{}", m.id)).into(),
                        text: &m.text,
                        font_family: body_font,
                        font_size,
                        line_height,
                        para_gap: font_size * 0.7,
                        color: t.c.riddle,
                        elapsed_ms: first_elapsed_ms,
                        copyable: false,
                        symbols: &[],
                        on_ask: None,
                    },
                    &blocks,
                    window,
                    cx,
                ));
            }
            if replies > 0 {
                let label = if replies == 1 {
                    "1 reply".to_string()
                } else {
                    format!("{replies} replies")
                };
                btn = btn.child(
                    div()
                        .mt(px(2.))
                        .font_family(t.font.sans)
                        .text_size(px(12.5))
                        .line_height(relative(1.4))
                        .text_color(t.c.faint)
                        .child(label),
                );
            }

            let mut collapsed = div().w_full().flex().flex_col().child(btn);
            if let Some(d) = drawn {
                let on_larger: Option<OnLarger> = d.svg.clone().map(|svg_str| {
                    Arc::new(move |window: &mut Window, cx: &mut App| {
                        if let Some(models) = cx.try_global::<Models>() {
                            let layers = models.layers.clone();
                            layers.update(cx, |l, cx| {
                                l.open(Layer::Modal(Modal::Drawing(svg_str.clone())), window, cx);
                            });
                        }
                    }) as OnLarger
                });
                collapsed = collapsed.child(
                    div().mt(px(14.)).w_full().child(render_drawing_card(
                        SharedString::from(format!("thread-collapsed-draw-{}", d.id)),
                        d.drawing,
                        d.svg.as_deref(),
                        drawn_fresh,
                        DrawingSize::Margin,
                        None,
                        on_larger,
                        window,
                        cx,
                    )),
                );
            }
            return root.child(collapsed).into_any_element();
        }

        // Open body: scrollable messages + reply form + controls row.
        let vh = f32::from(window.viewport_size().height);
        let scrolls = matches!(self.variant, ThreadVariant::Margin(_) | ThreadVariant::Inline);
        let followed = thread.messages.len()
            + thread.messages.iter().filter(|m| m.drawing == DrawingState::Done).count()
            + usize::from(waiting);
        if scrolls && self.seen != Some(followed) {
            self.seen = Some(followed);
            self.scroll.scroll_to_bottom();
        }
        let overflows = scrolls && self.scroll.max_offset().y > px(1.);
        if overflows != self.overflows {
            self.overflows = overflows;
            cx.notify();
        }
        let scroll_y = (-f32::from(self.scroll.offset().y)).max(0.0);
        let above = scroll_y > 8.0;

        let mut msg_list = div()
            .id(SharedString::from(format!("thread-scroll-{}", self.thread_id)))
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .pr(px(if matches!(self.variant, ThreadVariant::Inline) { 14.0 } else { 6.0 }));

        match self.variant {
            ThreadVariant::Margin(_) => {
                msg_list = msg_list
                    .max_h(px(vh * 0.60))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_scroll(|_, _, cx| cx.stop_propagation());
            }
            ThreadVariant::Inline => {
                msg_list = msg_list
                    .max_h(px((vh * 0.52).min(520.0)))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_scroll(|_, _, cx| cx.stop_propagation());
            }
            ThreadVariant::Card | ThreadVariant::Dialog => {}
        }

        for (i, m) in thread.messages.iter().enumerate() {
            msg_list = msg_list.child(self.render_message(m, i, (font_size, line_height), &t, window, cx));
        }

        if waiting {
            msg_list = msg_list.child(
                div().mt(px(12.)).flex().items_center().h(px(font_size * line_height)).child(
                    effects::blot_waiting(
                        SharedString::from(format!("thread-wait-{}", self.thread_id)),
                        "thinking",
                        r(15.),
                        t.c.riddle,
                        window,
                        cx,
                    ),
                ),
            );
        }

        let mut body = div().w_full().flex().flex_col();

        // The "\u{2191} Earlier" row is reserved as soon as the thread overflows, so it never shifts the text; the
        // pill itself only shows once scrolled.
        if self.overflows {
            let scroll_handle = self.scroll.clone();
            let pill_id: ElementId = SharedString::from(format!("thread-earlier-{}", self.thread_id)).into();
            let (pill_hovered, on_pill_hover) = ui::hover(&pill_id, window, cx);
            let pill_opacity = thread_motion::earlier_opacity((pill_id.clone(), "opacity"), above, window, cx);
            let pill_color = thread_motion::earlier_color((pill_id.clone(), "color"), above && pill_hovered, t.c.faint, t.c.ink, window, cx);
            self.motion.earlier_opacity = pill_opacity;
            let mut pill = div()
                .id(pill_id)
                .px(px(10.))
                .py(px(2.))
                .rounded_full()
                .border(t.size.border_thickness)
                .border_color(t.c.rule)
                .font_family(t.font.sans)
                .text_size(px(12.))
                .line_height(relative(1.3))
                .text_color(pill_color)
                .opacity(pill_opacity);
            if above {
                pill = pill.cursor(crate::cursors::hand()).on_hover(on_pill_hover).on_mouse_down(
                    MouseButton::Left,
                    move |_, _, cx| {
                        cx.stop_propagation();
                        scroll_handle.set_offset(point(px(0.), px(0.)));
                    },
                );
            }
            body = body.child(
                div().w_full().h(px(24.)).mb(px(6.)).flex().justify_center().items_center().child(pill.child("\u{2191} Earlier")),
            );
        }

        // Scroller wrapper with top 40px paper fade when scrolled.
        let mut scroller_wrap = div().relative().w_full().child(msg_list);
        if above {
            let paper = Hsla::from(t.c.paper);
            scroller_wrap = scroller_wrap.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(40.))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(paper, 0.0),
                        linear_color_stop(paper.opacity(0.0), 1.0),
                    )),
            );
        }
        body = body.child(scroller_wrap);

        // Reply composer with focused underline gradient (`Thread.svelte:341-383`).
        let input_focused = self.reply.read(cx).is_focused(window);
        let has_draft = !self.draft(cx).trim().is_empty();
        let (underline_scale, underline_opacity) = thread_motion::underline(
            SharedString::from(format!("thread-reply-line-{}", self.thread_id)),
            input_focused,
            window,
            cx,
        );
        self.motion.underline_scale = underline_scale;
        self.motion.underline_opacity = underline_opacity;
        let composer_in = thread_motion::composer_in(SharedString::from(format!("thread-reply-in-{}", self.thread_id)), window, cx);
        self.motion.composer = composer_in;

        let reply_input = div()
            .id(SharedString::from(format!("thread-reply-input-{}", self.thread_id)))
            .flex_1()
            .min_w_0()
            .pb(px(6.))
            .font_family(t.font.sans)
            .text_size(px((f32::from(t.size.note) * 0.9).round()))
            .line_height(relative(1.45))
            .text_color(t.c.ink)
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    TextField::focus(&this.reply, window, cx);
                }),
            )
            .child(self.reply.clone());

        let send_id = ElementId::from(SharedString::from(format!("thread-send-{}", self.thread_id)));
        let (send_hot, on_send_hover) = ui::hot(&send_id, window, cx);
        let send_opacity = ui::fade((send_id.clone(), "opacity"), if !has_draft { 0.25 } else if send_hot.on { 0.7 } else { 1.0 }, tokens::UI, window, cx);
        let send_btn = div()
            .id(send_id)
            .flex_none()
            .mb(px(8.))
            .text_color(t.c.riddle)
            .opacity(send_opacity)
            .when(has_draft, |d| {
                d.cursor(crate::cursors::hand()).on_hover(on_send_hover).press(
                    &t,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.submit(cx);
                    }),
                )
            })
            .child(icon_with_stroke(Icon::Send, r(15.), Stroke::W16).text_color(t.c.riddle));

        let mut write_row = div()
            .relative()
            .opacity(composer_in)
            .mt(px(16.))
            .w_full()
            .flex()
            .items_end()
            .gap(px(8.))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    TextField::focus(&this.reply, window, cx);
                }),
            )
            .child(reply_input)
            .child(send_btn);

        if underline_opacity > 0.01 && underline_scale > 0.01 {
            let riddle = Hsla::from(t.c.riddle);
            let mid = riddle.opacity(0.55);
            let frac = underline_scale.clamp(0.0, 1.0);
            let op = underline_opacity.clamp(0.0, 1.0);
            write_row = write_row.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(1.5))
                    .opacity(op)
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, (), window, _| {
                                let w = bounds.size.width * frac;
                                if w <= px(0.5) {
                                    return;
                                }
                                let split = w * 0.62;
                                window.paint_quad(fill(
                                    Bounds::new(bounds.origin, size(split, px(1.5))),
                                    linear_gradient(90.0, linear_color_stop(riddle, 0.0), linear_color_stop(mid, 1.0)),
                                ));
                                window.paint_quad(fill(
                                    Bounds::new(point(bounds.origin.x + split, bounds.origin.y), size(w - split, px(1.5))),
                                    linear_gradient(90.0, linear_color_stop(mid, 0.0), linear_color_stop(riddle.opacity(0.0), 1.0)),
                                ));
                            },
                        )
                        .size_full(),
                    ),
            );
        }

        body = body.child(write_row);

        // Controls row (`Thread.svelte:231-243`).
        let mut controls = div()
            .mt(px(10.))
            .w_full()
            .flex()
            .items_center()
            .gap(px(16.))
            .font_family(t.font.sans)
            .text_size(px(12.5))
            .line_height(relative(1.0))
            .text_color(t.c.faint);

        if !matches!(self.variant, ThreadVariant::Inline) {
            let resolve_id = ElementId::from(SharedString::from(format!("thread-resolve-{}", self.thread_id)));
            let (resolve_hot, on_resolve_hover) = ui::hot(&resolve_id, window, cx);
            let resolve_ink = resolve_hot.color("fg", t.c.faint, t.c.ink, tokens::UI, window, cx);
            controls = controls.child(
                div()
                    .id(resolve_id)
                    .text_color(resolve_ink)
                    .cursor(crate::cursors::hand())
                    .on_hover(on_resolve_hover)
                    .press_text(
                        &t,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.leave(ThreadStatus::Resolved, cx);
                        }),
                    )
                    .child("Resolve"),
            );
        }

        let dismiss_id = ElementId::from(SharedString::from(format!("thread-dismiss-{}", self.thread_id)));
        let (dismiss_hot, on_dismiss_hover) = ui::hot(&dismiss_id, window, cx);
        let dismiss_ink = dismiss_hot.color("fg", t.c.faint, t.c.ink, tokens::UI, window, cx);
        controls = controls
            .child(
                div()
                    .id(dismiss_id)
                    .text_color(dismiss_ink)
                    .cursor(crate::cursors::hand())
                    .on_hover(on_dismiss_hover)
                    .press_text(
                        &t,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.leave(ThreadStatus::Dismissed, cx);
                        }),
                    )
                    .child("Dismiss"),
            )
            .child(div().flex_1());

        let pin_id = ElementId::from(SharedString::from(format!("thread-pin-{}", self.thread_id)));
        let (pin_color, pin_bg, on_pin_hover) = icon_button_colors(&pin_id, thread.pinned, false, &t, window, cx);
        let pin_turn = thread_motion::pin_turn(SharedString::from(format!("thread-pin-turn-{}", self.thread_id)), thread.pinned, window, cx);
        self.motion.pin_turn = pin_turn;
        let pin_icon = icon_with_stroke(Icon::Pin, r(14.), Stroke::W16)
            .text_color(pin_color)
            .with_transformation(Transformation::rotate(radians(pin_turn)));
        controls = controls.child(
            div()
                .id(pin_id)
                .size(px(28.))
                .mr(px(-12.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(pin_color)
                .cursor(crate::cursors::hand())
                .bg(pin_bg)
                .on_hover(on_pin_hover)
                .press(
                    &t,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        let tid = this.thread_id.clone();
                        this.threads.update(cx, |th, cx| th.toggle_pin(tid, cx));
                    }),
                )
                .child(pin_icon),
        );

        if !matches!(self.variant, ThreadVariant::Dialog) {
            let tid_full = self.thread_id.clone();
            let full_id = ElementId::from(SharedString::from(format!("thread-full-{}", self.thread_id)));
            let (full_fg, full_bg, on_full_hover) = icon_button_colors(&full_id, false, false, &t, window, cx);
            controls = controls.child(
                div()
                    .id(full_id)
                    .size(px(28.))
                    .mr(px(-12.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(full_fg)
                    .bg(full_bg)
                    .cursor(crate::cursors::hand())
                    .on_hover(on_full_hover)
                    .press(&t, move |_, window, cx| {
                        cx.stop_propagation();
                        if let Some(models) = cx.try_global::<Models>() {
                            let layers = models.layers.clone();
                            layers.update(cx, |l, cx| {
                                l.open(Layer::Modal(Modal::ThreadFull(tid_full.clone())), window, cx);
                            });
                        }
                    })
                    .child(icon_with_stroke(Icon::Maximize2, r(14.), Stroke::W16).text_color(full_fg)),
            );
        }

        let more_id = ElementId::from(SharedString::from(format!("thread-more-{}", self.thread_id)));
        let (more_color, more_bg, on_more_hover) = icon_button_colors(&more_id, self.menu_open, self.menu_open, &t, window, cx);
        let mut more_wrap = div().relative().child(
            div()
                .id(more_id)
                .size(px(28.))
                .mr(px(-12.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(more_color)
                .bg(more_bg)
                .cursor(crate::cursors::hand())
                .on_hover(on_more_hover)
                .press(
                    &t,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.menu_open = !this.menu_open;
                        cx.notify();
                    }),
                )
                .child(icon_with_stroke(Icon::Ellipsis, r(16.), Stroke::W16).text_color(more_color)),
        );

        #[cfg(any(test, feature = "test-support"))]
        {
            more_wrap = more_wrap.child(crate::verify::bounds::mark(format!("reply-menu-button:{}", self.thread_id)));
        }
        if ui::rising_live(SharedString::from(format!("thread-menu-{}", self.thread_id)), self.menu_open, window, cx) {
            let card_weak = cx.entity().downgrade();
            let on_close: OnMenuClose = Arc::new(move |_, cx| {
                let _ = card_weak.update(cx, |c, cx| {
                    c.menu_open = false;
                    cx.notify();
                });
            });
            let card_weak2 = cx.entity().downgrade();
            let on_leave: OnThreadLeave = Arc::new(move |status, _, cx| {
                let _ = card_weak2.update(cx, |c, cx| c.leave(status, cx));
            });
            let menu_el = render_thread_menu(
                ThreadMenuProps {
                    menu_id: SharedString::from(format!("thread-menu-{}", self.thread_id)),
                    open: self.menu_open,
                    thread: &thread,
                    actions: self.variant.actions(),
                    threads: self.threads.clone(),
                    on_close,
                    on_leave: Some(on_leave),
                },
                &t,
                window,
                cx,
            );
            if let Some(menu_el) = menu_el {
                more_wrap = more_wrap.child(div().absolute().top_full().right_0().mt(px(4.)).child(menu_el));
            }
        }

        controls = controls.child(more_wrap);
        body = body.child(controls);

        let root = root.child(body);
        if matches!(self.variant, ThreadVariant::Inline) {
            return clip_wipe(self.motion.wipe, root).into_any_element();
        }
        root.into_any_element()
    }
}
