//! Page stage (`src/lib/components/Page.svelte`, spec 4.4).
//!
//! Owns the scrollable stage (drawer shift/dim transitions), symmetric page-width handles with live
//! readout pill, and the note content slot (hosting a lightweight placeholder now, ready for E2b's
//! `NoteEditor`).
use duragon_core::model::Note;
use gpui_kit::*;
use serde_json::Value;

use crate::motion::{tokens, transition_visual, Visual};
use crate::state::layout::{PAGE_WIDTH_DEFAULT, PAGE_WIDTH_MAX, PAGE_WIDTH_MIN};
use crate::state::{DragSide, Models};
use crate::theme::{theme, Theme, ThemeState};
use crate::ui;
use crate::verify::test_id::{TestId, TestIdExt};

#[derive(Clone, Copy)]
struct ActiveWidthDrag {
    side: DragSide,
    start_x: f32,
    start_width: f32,
    moved: bool,
}

pub struct Page {
    scroll: ScrollHandle,
    drag: Option<ActiveWidthDrag>,
}

impl Page {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        cx.observe(&models.session, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.settings, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.layout, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        Self { scroll: ScrollHandle::new(), drag: None }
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
            .cursor(CursorStyle::ResizeLeftRight)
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

    /// The editor host slot. Renders a lightweight read-only placeholder of the open note now;
    /// once E2b's `NoteEditor` merges into `gpui`, it mounts directly into this slot.
    fn render_note_slot(&self, note: &Note, vh: f32, t: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let blocks = extract_blocks(&note.doc, &note.meta.title);
        let title_text = blocks.first().cloned().unwrap_or_default();
        let body_blocks = if blocks.len() > 1 { &blocks[1..] } else { &[] };
        let backlinks = Models::get(cx).session.read(cx).backlinks.clone();

        let mut slot = div()
            .test_id(TestId::NoteSlot)
            .flex()
            .flex_col()
            // Space reserved for NoteHeaderRow (32px, P5) + title-gap (12px).
            .pt(px(44.))
            .child(
                div()
                    .mt(px(10.))
                    .mb(px(28.))
                    .text_size(px(39.))
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(relative(1.15))
                    .letter_spacing(px(-39. * 0.032))
                    .text_color(t.c.ink)
                    .child(if title_text.is_empty() { "Untitled".to_string() } else { title_text }),
            );

        let mut editor_body = div()
            .min_h(px(vh * 0.5))
            .pb(px(64.))
            .flex()
            .flex_col()
            .gap(px(18.));
        if !body_blocks.is_empty() {
            let paras = body_blocks.iter().filter(|b| !b.is_empty()).map(|text| {
                div()
                    .text_size(t.size.note)
                    .line_height(relative(1.8))
                    .letter_spacing(px(-f32::from(t.size.note) * 0.004))
                    .text_color(t.c.ink)
                    .child(text.clone())
            });
            editor_body = editor_body
                .children(paras)
                // Trailing empty paragraph placeholder height (matches Editor.svelte's empty bottom line).
                .child(div().h(px(f32::from(t.size.note) * 1.8)));
        }
        slot = slot.child(editor_body);

        if !backlinks.is_empty() {
            let mut footer = div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap_x(px(8.))
                .gap_y(px(4.))
                .mt(px(16.))
                .pt(px(16.))
                .border_t_1()
                .border_color(t.c.rule)
                .text_size(px(13.))
                .line_height(relative(1.5))
                .child(div().mr(px(2.)).text_color(t.c.faint).child("Mentioned in"));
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
                        .cursor_pointer()
                        .hover(|s| s.text_color(t.c.ink).underline())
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

        // Keep Layout's scroll threshold in sync with the scroll handle without triggering idle repaints.
        let scroll_y = (-f32::from(self.scroll.offset().y)).max(0.0);
        let current_scrolled = models.layout.read(cx).scrolled;
        let next_scrolled = scroll_y > crate::state::layout::SCROLL_PILL_THRESHOLD;
        if next_scrolled != current_scrolled {
            models.layout.update(cx, |l, cx| l.set_scroll_y(scroll_y, cx));
        }

        let sidebar_open = models.layers.read(cx).sidebar_open();
        let chat_open = models.layers.read(cx).chat_open();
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
        } else if chat_open {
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

        let open_note = models.session.read(cx).scope().map(|s| s.note.read(cx).note.clone());

        let mut page_col = div()
            .relative()
            .mx_auto()
            .w(px(rendered_width))
            .pt(px(106.))
            .pb(px(vh * 0.34))
            .child(self.render_handle(DragSide::Left, rendered_width, &t, window, cx))
            .child(self.render_handle(DragSide::Right, rendered_width, &t, window, cx));

        if let Some(note) = open_note {
            page_col = page_col.child(self.render_note_slot(&note, vh, &t, cx));
        }

        let stage = div()
            .test_id(TestId::PageStage)
            .relative()
            .left(stage_v.offset.x)
            .opacity(stage_v.opacity)
            .w_full()
            .min_h(px(vh))
            .child(page_col);

        div()
            .id("page-scroller")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(cx.listener(|this, _, _, cx| {
                let y = (-f32::from(this.scroll.offset().y)).max(0.0);
                Models::cloned(cx).layout.update(cx, |l, cx| l.set_scroll_y(y, cx));
            }))
            .child(stage)
    }
}

/// Extracts top-level plain text blocks from a ProseMirror JSON doc for the pre-E2b placeholder slot.
fn extract_blocks(doc: &Value, fallback_title: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(content) = doc.get("content").and_then(Value::as_array) {
        for block in content {
            let mut buf = String::new();
            collect_text(block, &mut buf);
            out.push(buf);
        }
    }
    if out.is_empty() {
        out.push(fallback_title.to_string());
    }
    out
}

fn collect_text(node: &Value, out: &mut String) {
    if let Some(text) = node.get("text").and_then(Value::as_str) {
        out.push_str(text);
    } else if node.get("type").and_then(Value::as_str) == Some("noteLink") {
        if let Some(title) = node.get("attrs").and_then(|a| a.get("title")).and_then(Value::as_str) {
            out.push_str(title);
        }
    }
    if let Some(children) = node.get("content").and_then(Value::as_array) {
        for child in children {
            collect_text(child, out);
        }
    }
}
