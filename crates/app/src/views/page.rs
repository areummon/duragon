//! Page stage.
//!
//! Owns the scrollable stage (drawer shift/dim transitions), symmetric page-width handles with live
//! readout pill, and the note content slot hosting `NoteEditor`.
use std::cell::Cell;
use std::rc::Rc;

use crate::motion::scroll::{SmoothScroll, Target};
use crate::ui::KeyStop;
use gpui_kit::*;

const MARGIN_BOTTOM_PAD: f32 = 64.0;
/// Height of the paper-to-clear fade below the opaque top-bar strip that hides margin cards.
const MARGIN_FADE: f32 = 28.0;
/// A find match inside `[80, viewport - 40]` is left where it is.
const FIND_TOP_MARGIN: f32 = 80.0;
const FIND_BOTTOM_MARGIN: f32 = 40.0;

use crate::motion::{tokens, transition_visual, Visual};
use crate::state::layout::{PAGE_WIDTH_DEFAULT, PAGE_WIDTH_MAX, PAGE_WIDTH_MIN};
use crate::state::session::NoteScope;
use crate::state::{DragSide, Layer, Models};
use crate::theme::{theme, Theme, ThemeState};
use crate::ui;
use crate::verify::test_id::{TestId, TestIdExt};

use super::margin::MarginLayer;
use super::note_header::NoteHeaderRow;
use super::tell_card::{self, render_brief_bar, TellCard};

#[derive(Clone, Copy)]
struct ActiveWidthDrag {
    side: DragSide,
    start_x: f32,
    start_width: f32,
    moved: bool,
}

pub struct Page {
    scroll: ScrollHandle,
    smooth: SmoothScroll,
    drag: Option<ActiveWidthDrag>,
    pub header: Entity<NoteHeaderRow>,
    pub tell_card: Entity<TellCard>,
    pub margin: Entity<MarginLayer>,
    editor_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    page_col_origin: Rc<Cell<Option<Point<Pixels>>>>,
    last_note_id: Option<String>,
    observed_chat: Option<(EntityId, Subscription)>,
    last_margin_bottom: f32,
}

impl Page {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        cx.observe(&models.session, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.settings, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.layout, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.library, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        let header = cx.new(NoteHeaderRow::new);
        let tell_card = cx.new(|cx| TellCard::new(window, cx));
        let editor_bounds = Rc::new(Cell::new(None));
        let page_col_origin = Rc::new(Cell::new(None));
        let margin = cx.new(|cx| MarginLayer::new(page_col_origin.clone(), editor_bounds.clone(), cx));
        cx.observe(&margin, |this, margin, cx| {
            let next = margin.read(cx).margin_bottom();
            if (next - this.last_margin_bottom).abs() > 0.5 {
                this.last_margin_bottom = next;
                cx.notify();
            }
        })
        .detach();
        Self {
            scroll: ScrollHandle::new(),
            smooth: SmoothScroll::default(),
            drag: None,
            header,
            tell_card,
            margin,
            editor_bounds,
            page_col_origin,
            last_note_id: None,
            observed_chat: None,
            last_margin_bottom: 0.0,
        }
    }

    pub fn max_scroll_y(&self) -> f32 {
        f32::from(self.scroll.max_offset().y).max(0.0)
    }

    pub fn scroll_y(&self) -> f32 {
        (-f32::from(self.scroll.offset().y)).max(0.0)
    }

    pub fn editor_bounds(&self) -> Option<Bounds<Pixels>> {
        self.editor_bounds.get()
    }

    pub fn close_header_menu(&mut self, cx: &mut Context<Self>) -> bool {
        self.header.update(cx, |h, cx| h.close_menu(cx))
    }

    /// Closes every open thread options menu: margin cards, inline answers and marks-mode cards.
    pub fn close_margin_menus(&mut self, cx: &mut Context<Self>) -> bool {
        let in_margin = self.margin.update(cx, |m, cx| m.close_menus(cx));
        let editor = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone());
        let in_note = editor.is_some_and(|e| e.update(cx, |e, cx| e.close_widget_menus(cx)));
        in_margin || in_note
    }

    /// Programmatically scrolls the page (used by parity states such as `app-scrolled`).
    pub fn set_scroll_y(&mut self, y: f32, cx: &mut Context<Self>) {
        let y = y.max(0.0);
        self.scroll.set_offset(point(px(0.), px(-y)));
        Models::cloned(cx).layout.update(cx, |l, cx| l.set_scroll_y(y, cx));
        cx.notify();
    }

    pub fn is_dragging_width(&self) -> bool {
        self.drag.is_some()
    }

    /// Begins a page-width drag programmatically (used by `page-width-drag` parity state) or from pointer down.
    pub fn start_width_drag(&mut self, side: DragSide, start_x: f32, start_width: f32, cx: &mut Context<Self>) {
        let width = start_width.round().clamp(PAGE_WIDTH_MIN, PAGE_WIDTH_MAX);
        self.drag = Some(ActiveWidthDrag { side, start_x, start_width: width, moved: false });
        Models::cloned(cx).layout.update(cx, |l, cx| l.set_drag(Some(side), Some(width), cx));
        cx.notify();
    }

    pub fn update_width_drag(&mut self, mouse_x: f32, cx: &mut Context<Self>) {
        let Some(ref mut d) = self.drag else {
            return;
        };
        let dx = mouse_x - d.start_x;
        if dx.abs() > 0.5 {
            d.moved = true;
        }
        let next = (d.start_width + d.side.sign() * 2.0 * dx).clamp(PAGE_WIDTH_MIN, PAGE_WIDTH_MAX).round();
        let side = d.side;
        Models::cloned(cx).layout.update(cx, |l, cx| l.set_drag(Some(side), Some(next), cx));
    }

    pub fn finish_width_drag(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.drag.take() else {
            return;
        };
        let models = Models::get(cx).clone();
        let final_width = models.layout.read(cx).drag_width;
        models.layout.update(cx, |l, cx| l.set_drag(None, None, cx));
        if d.moved {
            if let Some(w) = final_width {
                let stored = if (w - PAGE_WIDTH_DEFAULT).abs() < 0.5 { None } else { Some(f64::from(w)) };
                models.settings.update(cx, |s, cx| s.update(|v| v.page_width = stored, cx));
            }
        }
        cx.notify();
    }

    fn render_handle(&self, side: DragSide, page_width: f32, t: &Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let test_id = match side {
            DragSide::Left => TestId::PageHandleLeft,
            DragSide::Right => TestId::PageHandleRight,
        };
        let id = test_id.element_id();
        let (hovered, on_hover) = ui::hover(&id, window, cx);
        let layout = Models::get(cx).layout.read(cx);
        let active = layout.drag_side == Some(side);
        let readout_w = layout.drag_width;
        let line_target = if active {
            t.c.ink
        } else if hovered {
            t.c.graphite
        } else {
            t.c.rule
        };
        let line_color = ui::color((id.clone(), "line"), line_target, tokens::UI, window, cx);

        let mut handle = div()
            .test_id(test_id)
            .absolute()
            .top(px(61.))
            .w(px(24.))
            .h(px(28.))
            .flex()
            .justify_center()
            .cursor(crate::cursors::col_resize())
            .on_hover(on_hover)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if e.click_count >= 2 {
                        this.drag = None;
                        Models::cloned(cx).layout.update(cx, |l, cx| l.set_drag(None, None, cx));
                        Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.page_width = None, cx));
                    } else {
                        this.start_width_drag(side, f32::from(e.position.x), page_width, cx);
                    }
                }),
            )
            .child(div().mt(px(4.)).w(px(2.)).h(px(14.)).rounded_full().bg(line_color));

        handle = match side {
            DragSide::Left => handle.left(px(-12.)),
            DragSide::Right => handle.right(px(-12.)),
        };

        if active {
            if let Some(w) = readout_w {
                let mut pill = div()
                    .absolute()
                    .top_0()
                    .px(px(8.))
                    .py(px(2.))
                    .rounded_full()
                    .bg(t.c.ink)
                    .text_color(t.c.paper)
                    .text_size(px(11.5))
                    .line_height(relative(1.4))
                    .whitespace_nowrap()
                    .child(format!("{}px", w.round() as i32));
                pill = match side {
                    DragSide::Left => pill.left(px(24.)),
                    DragSide::Right => pill.right(px(24.)),
                };
                handle = handle.child(pill);
            }
        }
        handle.into_any_element()
    }

    /// The editor host slot, mounting `NoteHeaderRow`, `TellCard`/brief, and the open note's `NoteEditor` above the backlinks footer.
    fn render_note_slot(
        &self,
        scope: &NoteScope,
        scrolled: bool,
        t: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let models = Models::get(cx).clone();
        let tell_open = models.layers.read(cx).is_open(&Layer::TellCard);
        let has_brief = !scope.note.read(cx).note.brief.trim().is_empty();
        let has_meta = tell_open || has_brief;
        let title_gap = if has_meta { 4.0 } else { 12.0 };

        let mut slot = div().test_id(TestId::NoteSlot).flex().flex_col();

        if scrolled {
            // Preserve the in-flow height of the header row (32px) while the sticky pill floats.
            slot = slot.child(div().h(px(32.)).flex_none());
        } else {
            slot = slot.child(ui::cached(&self.header));
        }

        if let Some(el) = ui::unfolding_live(tell_card::UNFOLD_ID, tell_open, window, cx)
            .then(|| ui::unfolding(tell_card::UNFOLD_ID, tell_open, 260, ui::cached(&self.tell_card), window, cx))
            .flatten()
        {
            slot = slot.child(el);
        } else if has_brief {
            let (brief, riddler_id) = {
                let n = &scope.note.read(cx).note;
                (n.brief.clone(), n.riddler_id.clone())
            };
            let mind_name = models
                .library
                .read(cx)
                .minds
                .iter()
                .find(|r| r.id == riddler_id)
                .map(|r| r.name.clone())
                .unwrap_or_else(|| "Duragon".to_string());
            slot = slot.child(render_brief_bar(&mind_name, &brief, t, window, cx));
        }

        slot = slot.child(div().h(px(title_gap)).flex_none());

        let mut editor_body = div().pb(px(64.)).w_full();
        if let Some(editor) = &scope.editor {
            let bounds_out = self.editor_bounds.clone();
            editor_body = editor_body.child(
                div()
                    .relative()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        canvas(
                            move |bounds, _, _| bounds_out.set(Some(bounds)),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(ui::cached(editor)),
            );
        } else {
            self.editor_bounds.set(None);
        }
        slot = slot.child(editor_body);

        if !models.session.read(cx).backlinks.is_empty() {
            let backlinks = models.session.read(cx).backlinks.clone();
            let mut footer = div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap_x(px(8.))
                .gap_y(px(4.))
                .mt(px(16.))
                .pt(px(16.))
                .border_t(t.size.border_thickness)
                .border_color(t.c.ink)
                .font_family(t.font.serif)
                .text_size(px(13.))
                .line_height(relative(1.5))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .mr(px(2.))
                        .font_family(t.font.small_caps)
                        .font_weight(FontWeight(500.0))
                        .letter_spacing(relative(0.075))
                        .text_color(t.c.faint)
                        .child("Mentioned in"),
                );
            for (i, link) in backlinks.into_iter().enumerate() {
                if i > 0 {
                    footer = footer.child(div().text_color(t.c.faint).child("·"));
                }
                let link_id = link.id.clone();
                let link_title = if link.title.is_empty() { "Untitled".to_string() } else { link.title };
                footer = footer.child(
                    div()
                        .id(SharedString::from(format!("backlink-{link_id}")))
                        .text_color(t.c.graphite)
                        .cursor(crate::cursors::hand())
                        .hover(|s| s.text_color(t.c.ink).underline())
                        .button_stop(t)
                        .on_click(move |_, _, cx| {
                            Models::cloned(cx).session.update(cx, |s, cx| s.open_note(link_id.clone(), cx));
                        })
                        .child(link_title),
                );
            }
            slot = slot.child(footer);
        }

        slot
    }
}

impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let models = Models::get(cx).clone();
        let viewport = window.viewport_size();
        let vw = f32::from(viewport.width);
        let vh = f32::from(viewport.height);

        self.smooth.drive(&self.scroll, window, cx);

        // Keep Layout's scroll threshold in sync with the scroll handle without triggering idle repaints.
        // If the pane cannot scroll past the threshold, keep the header in-flow and never trigger the scrolled pill.
        let max_scroll = f32::from(self.scroll.max_offset().y).max(0.0);
        let can_scroll = max_scroll > crate::state::layout::SCROLL_PILL_THRESHOLD;
        let scroll_y = if can_scroll {
            (-f32::from(self.scroll.offset().y)).clamp(0.0, max_scroll)
        } else {
            0.0
        };
        let current_scrolled = models.layout.read(cx).scrolled;
        let next_scrolled = can_scroll && scroll_y > crate::state::layout::SCROLL_PILL_THRESHOLD;
        if next_scrolled != current_scrolled {
            models.layout.update(cx, |l, cx| l.set_scroll_y(scroll_y, cx));
        }

        let sidebar_open = models.layers.read(cx).sidebar_open();
        let chat_open = models.layers.read(cx).chat_open();
        let open_scope = models.session.read(cx).scope().cloned();
        let active_chat = open_scope.as_ref().map(|s| s.chat.clone());
        let active_chat_id = active_chat.as_ref().map(Entity::entity_id);
        if self.observed_chat.as_ref().map(|(id, _)| *id) != active_chat_id {
            self.observed_chat = active_chat.as_ref().map(|chat| {
                let sub = cx.observe(chat, |_, _, cx| cx.notify());
                (chat.entity_id(), sub)
            });
        }
        let chat_pinned = active_chat.as_ref().is_some_and(|c| c.read(cx).pinned());
        let settings = models.settings.read(cx).value().clone();
        let rendered_width = models.layout.read(cx).rendered_page_width(&settings);

        let stage_x = if sidebar_open {
            288.0
        } else if chat_open && vw >= 1100.0 {
            -210.0
        } else {
            0.0
        };
        let stage_opacity = if sidebar_open {
            0.6
        } else if chat_open && !chat_pinned {
            0.5
        } else {
            1.0
        };
        let stage_v = transition_visual(
            "page-stage",
            Visual::SHOWN.with_offset(stage_x, 0.0).with_opacity(stage_opacity),
            tokens::DRAWER,
            window,
            cx,
        );

        let current_note_id = open_scope.as_ref().map(|s| s.id.clone());
        let mut effective_scroll_y = scroll_y;
        if current_note_id != self.last_note_id {
            self.last_note_id = current_note_id;
            if effective_scroll_y > 0.0 {
                self.scroll.set_offset(point(px(0.), px(0.)));
                models.layout.update(cx, |l, cx| l.set_scroll_y(0.0, cx));
                effective_scroll_y = 0.0;
            }
        }
        if let Some(editor) = open_scope.as_ref().and_then(|s| s.editor.as_ref()) {
            // V7 scroll-anchoring: apply any above-viewport measured height delta to Page's scroll handle.
            let anchor_delta = editor.read(cx).take_page_scroll_delta();
            if anchor_delta.abs() > 0.01 {
                effective_scroll_y = (effective_scroll_y + anchor_delta).max(0.0);
                self.scroll.set_offset(point(px(0.), px(-effective_scroll_y)));
            }
            // Scroll caret into view when typing or navigating outside the viewport.
            if let Some(request) = editor.read(cx).take_scroll_request() {
                let top_margin = 72.0;
                let bottom_margin = 48.0;
                let ct = f32::from(request.bounds.top());
                let cb = f32::from(request.bounds.bottom());
                let adjust = if request.center {
                    if ct >= FIND_TOP_MARGIN && cb <= vh - FIND_BOTTOM_MARGIN {
                        0.0
                    } else {
                        (ct + cb) * 0.5 - vh * 0.5
                    }
                } else if ct < top_margin {
                    ct - top_margin
                } else if cb > vh - bottom_margin {
                    cb - (vh - bottom_margin)
                } else {
                    0.0
                };
                if adjust.abs() > 0.5 {
                    if request.center {
                        self.smooth.scroll(&self.scroll, Target::Y((effective_scroll_y + adjust).max(0.0)), window, cx);
                    } else {
                        effective_scroll_y = (effective_scroll_y + adjust).max(0.0);
                        self.scroll.set_offset(point(px(0.), px(-effective_scroll_y)));
                        models.layout.update(cx, |l, cx| l.set_scroll_y(effective_scroll_y, cx));
                    }
                }
            }
            // Autofocus the editor on note open / rename when no modal is blocking.
            if models.layers.read(cx).top_modal().is_none() {
                let wants_focus = editor.update(cx, |e, _| e.take_needs_focus());
                if wants_focus {
                    let fh = editor.focus_handle(cx);
                    window.focus(&fh, cx);
                }
            }
            let editor_scroll = (effective_scroll_y - 150.0).max(0.0);
            if (editor.read(cx).scroll_y() - editor_scroll).abs() > 0.5 {
                editor.update(cx, |e, cx| e.set_scroll_y(editor_scroll, cx));
            }
        }

        let margin_bottom = self.margin.read(cx).margin_bottom();
        self.last_margin_bottom = margin_bottom;
        let page_col_origin_out = self.page_col_origin.clone();
        let mut page_col = div()
            .relative()
            .mx_auto()
            .w(px(rendered_width))
            .pt(px(96.))
            .pb(px(vh * 0.34))
            .child(
                canvas(
                    move |bounds, _, _| page_col_origin_out.set(Some(bounds.origin)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(self.render_handle(DragSide::Left, rendered_width, &t, window, cx))
            .child(self.render_handle(DragSide::Right, rendered_width, &t, window, cx));
        if margin_bottom > 0.0 {
            page_col = page_col.min_h(px(margin_bottom + MARGIN_BOTTOM_PAD));
        }

        let scrolled = models.layout.read(cx).scrolled;
        if let Some(scope) = &open_scope {
            page_col = page_col
                .child(self.render_note_slot(scope, scrolled, &t, window, cx))
                .child(AnyView::from(self.margin.clone()).cached(StyleRefinement::default().absolute().inset_0()))
                .child(self.margin.read(cx).blots());
        }

        let stage = div()
            .test_id(TestId::PageStage)
            .relative()
            .left(stage_v.offset.x)
            .opacity(stage_v.opacity)
            .w_full()
            .min_h(px(vh))
            .child(page_col);

        let mut root = div()
            .relative()
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.close_header_menu(cx);
                    this.close_margin_menus(cx);
                    // Clicking outside an open, unpinned thread folds it.
                    if let Some(threads) = Models::get(cx).session.read(cx).scope().map(|s| s.threads.clone()) {
                        let should_fold = {
                            let th = threads.read(cx);
                            th.open
                                .as_deref()
                                .and_then(|id| th.find(id))
                                .is_some_and(|t| !t.pinned)
                        };
                        if should_fold {
                            threads.update(cx, |th, cx| th.open_thread_in(None, window, cx));
                        }
                    }
                    // Clicking blank canvas below the editor's bottom edge focuses the end of the
                    // last writable line without jumping scroll.
                    let models = Models::get(cx);
                    if models.layers.read(cx).top_modal().is_none() {
                        if let (Some(b), Some(editor)) = (
                            this.editor_bounds.get(),
                            models.session.read(cx).scope().and_then(|s| s.editor.clone()),
                        ) {
                            if e.position.y >= b.bottom()
                                && e.position.x >= b.left()
                                && e.position.x <= b.right()
                            {
                                cx.stop_propagation();
                                window.prevent_default();
                                editor.update(cx, |ed, cx| ed.focus_end_without_scroll(window, cx));
                            }
                        }
                    }
                }),
            )
            .child(
                div()
                    .id("page-scroller")
                    .size_full()
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.scroll)
                    .on_scroll(cx.listener(|this, _, _, cx| {
                        let y = (-f32::from(this.scroll.offset().y)).max(0.0);
                        Models::cloned(cx).layout.update(cx, |l, cx| l.set_scroll_y(y, cx));
                    }))
                    .child(stage),
            );

        // Margin cards scroll under the floating top-bar controls. A static paper fade over the side gutters hides them there.
        // It sits below the sticky header pill, which is wider than the page column.
        if scrolled && open_scope.is_some() {
            let gutter = ((vw - rendered_width) / 2.0).max(0.0);
            let paper = Hsla::from(t.c.paper);
            let side = || {
                div()
                    .w(px(gutter))
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(div().h(t.size.top_bar).bg(paper))
                    .child(div().h(px(MARGIN_FADE)).bg(linear_gradient(
                        180.0,
                        linear_color_stop(paper, 0.0),
                        linear_color_stop(paper.opacity(0.0), 1.0),
                    )))
            };
            root = root.child(
                div()
                    .absolute()
                    .top_0()
                    .left(stage_v.offset.x)
                    .w_full()
                    .h(t.size.top_bar + px(MARGIN_FADE))
                    .opacity(stage_v.opacity)
                    .flex()
                    .justify_between()
                    .child(side())
                    .child(side()),
            );
        }

        // Sticky centered header pill at top 20 (z 15) while scrolled.
        if scrolled && open_scope.is_some() {
            root = root.child(
                div()
                    .absolute()
                    .top(px(20.))
                    .left(stage_v.offset.x)
                    .w_full()
                    .opacity(stage_v.opacity)
                    .flex()
                    .justify_center()
                    .child(self.header.clone()),
            );
        }

        root
    }
}
