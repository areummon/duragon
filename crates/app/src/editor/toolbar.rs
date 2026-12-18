//! Floating selection toolbar.
//!
//! Appears for non-empty text selections outside `Title` (hidden while dragging).
//! Positioned in the right margin when margin room exists (`pageWidth + 40`), or below the
//! selection end line (`+10px`) when narrow. Provides block toggles, inline marks, all 7 text
//! colors + default, and `Riddle` / `Ask` / `Visualize` actions.
use std::ops::Range;

use duragon_editor::commands;
use duragon_editor::{Kind, Mark, NodeType, Pos, Selection, TextColor as DocColor};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::state::keymap::AppAction;
use crate::state::Models;
use crate::theme::{theme, with_alpha, Theme, ThemeState};
use crate::state::keymap::Chord;
use crate::ui::text_field::{TextField, TextFieldEvent};
use crate::ui::{self, icon_with_stroke, r, shadows, title_tip, Icon, KeyStop, Stroke};

use super::project::text_color_of;
use super::view::NoteEditor;

pub const MENU_WIDTH: f32 = 252.0;
pub const MENU_EST_HEIGHT: f32 = 224.0;

/// A toolbar button's wash, eased over 150ms by hover or `on`.
fn wash(id: &ElementId, on: bool, t: &Theme, window: &mut Window, cx: &mut App) -> (crate::ui::Hot, Rgba, impl Fn(&bool, &mut Window, &mut App) + 'static) {
    let (hot, on_hover) = crate::ui::hot(id, window, cx);
    let bg = hot.color("bg", if on { t.c.riddle_wash } else { with_alpha(t.c.riddle_wash, 0.0) }, t.c.riddle_wash, crate::motion::tokens::UI, window, cx);
    (hot, bg, on_hover)
}

/// Computes the `(left, top)` window coordinates for the selection toolbar, centered
/// horizontally over the selected text's `line_rects` bounding box and placed cleanly
/// above it (falling back below when near the top of the viewport), clamped to viewport.
///
/// `FrameGeometry::line_rects` is already in window coordinates (including any `Page`
/// stage shift when Sidebar or Chat is open), so no extra `stage_x` offset is added.
pub fn compute_toolbar_position(rects: &[Bounds<Pixels>], vw: f32, vh: f32) -> (f32, f32) {
    let mut sel_left = f32::INFINITY;
    let mut sel_right = f32::NEG_INFINITY;
    let mut sel_top = f32::INFINITY;
    let mut sel_bottom = f32::NEG_INFINITY;
    for r in rects {
        sel_left = sel_left.min(f32::from(r.left()));
        sel_right = sel_right.max(f32::from(r.right()));
        sel_top = sel_top.min(f32::from(r.top()));
        sel_bottom = sel_bottom.max(f32::from(r.bottom()));
    }
    let center_x = (sel_left + sel_right) * 0.5;
    let raw_left = center_x - MENU_WIDTH * 0.5;
    let left = raw_left.clamp(12.0, (vw - MENU_WIDTH - 12.0).max(12.0));

    let above = sel_top - MENU_EST_HEIGHT - 10.0;
    let raw_top = if above >= 12.0 { above } else { sel_bottom + 10.0 };
    let top = raw_top.clamp(12.0, (vh - MENU_EST_HEIGHT - 12.0).max(12.0));
    (left, top)
}

/// A key label: "Ctrl B" off macOS.
fn key_hint(key: &str) -> String {
    Chord::parse(&format!("mod+{key}")).map(|c| c.format_label()).unwrap_or_default()
}

fn color_name(c: DocColor) -> &'static str {
    match c {
        DocColor::Gray => "Gray",
        DocColor::Brown => "Brown",
        DocColor::Red => "Red",
        DocColor::Orange => "Orange",
        DocColor::Green => "Green",
        DocColor::Blue => "Blue",
        DocColor::Purple => "Purple",
    }
}

const ALL_COLORS: &[DocColor] = &[
    DocColor::Gray,
    DocColor::Brown,
    DocColor::Red,
    DocColor::Orange,
    DocColor::Green,
    DocColor::Blue,
    DocColor::Purple,
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectionAction {
    Riddle { text: String },
    Ask { text: String, question: String },
    Visualize { text: String },
}

/// Global handle to the active `SelectionToolbar` so `keymap.rs` only consumes `Mod+Enter`
/// (`RiddleSelection`) when the toolbar is active and not in Ask input mode.
pub struct ActiveToolbar(pub WeakEntity<SelectionToolbar>);

impl Global for ActiveToolbar {}

type EditorAction = Box<dyn Fn(&mut NoteEditor, &mut Context<NoteEditor>) + 'static>;
type ToolbarAction = Box<dyn Fn(&mut SelectionToolbar, &mut Window, &mut Context<SelectionToolbar>) + 'static>;

/// Where the toolbar last stood, kept so it can leave from there.
#[derive(Clone, Copy)]
struct Placed {
    left: f32,
    top: f32,
    below: bool,
}

const TOOLBAR_ID: &str = "selection-toolbar-rise";

/// `rise` 160ms, scale .97, from the top-left corner. The y is -4 when it sits below the line.
pub const SELECTION_MENU: ui::Rising = ui::Rising { origin: ui::Origin::TopLeft, y: 0.0, ms: 160 };

pub struct SelectionToolbar {
    ask: Entity<TextField>,
    asking: bool,
    dismissed_sel: Option<(Pos, Pos)>,
    pinned_range: Option<Range<Pos>>,
    last_layout_key: (i32, i32, bool, bool),
    last_position: Option<(f32, f32)>,
    placed: Option<Placed>,
    first_stop: FocusHandle,
    pub last_action: Option<SelectionAction>,
}

impl SelectionToolbar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let models = Models::get(cx).clone();
        let ask = cx.new(TextField::new);
        cx.subscribe_in(&ask, window, |this, _, event, window, cx| {
            if let TextFieldEvent::Submit { .. } = event {
                this.fire("ask", window, cx);
            }
        })
        .detach();
        cx.observe(&models.session, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.layout, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.settings, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.layers, |_, _, cx| cx.notify()).detach();
        cx.observe(&models.keymap, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<ThemeState>(|_, cx| cx.notify()).detach();
        Self {
            ask,
            asking: false,
            dismissed_sel: None,
            pinned_range: None,
            last_layout_key: (0, 0, false, false),
            last_position: None,
            placed: None,
            first_stop: cx.focus_handle().tab_stop(true),
            last_action: None,
        }
    }

    /// The first toolbar button, while the toolbar is on screen: where Tab goes from the note.
    pub fn first_stop(&self) -> Option<FocusHandle> {
        self.last_position.map(|_| self.first_stop.clone())
    }

    pub fn last_position(&self) -> Option<(f32, f32)> {
        self.last_position
    }

    pub fn is_asking(&self) -> bool {
        self.asking
    }

    pub fn pinned_range(&self) -> Option<Range<Pos>> {
        self.pinned_range.clone()
    }

    /// Whether the toolbar has active, asking, pinned, or dismissed state that needs editor
    /// notifications even when the editor's current selection is empty.
    pub fn needs_editor_notify(&self) -> bool {
        self.asking || self.last_position.is_some() || self.dismissed_sel.is_some() || self.pinned_range.is_some()
    }

    /// Whether the toolbar is currently visible for the active editor selection.
    pub fn is_active(&self, cx: &App) -> bool {
        self.visible_selection(cx).is_some()
    }

    /// Starts "Ask <Mind>" mode, pinning the selection highlight and focusing the question input.
    pub fn start_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((from, to, _)) = self.visible_selection(cx) else { return };
        self.asking = true;
        self.ask.update(cx, |f, cx| f.set_text("", cx));
        self.pinned_range = Some(from..to);
        if let Some(ed) = active_editor(cx) {
            ed.update(cx, |e, cx| e.set_selection_pin(Some(from..to), cx));
        }
        TextField::focus(&self.ask, window, cx);
        cx.notify();
    }

    pub fn set_question(&mut self, q: impl Into<String>, cx: &mut Context<Self>) {
        let q = q.into();
        self.ask.update(cx, |f, cx| f.set_text(&q, cx));
    }

    /// Hides the toolbar and clears any Ask pin. Returns `true` if it was open.
    pub fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_open = self.asking || self.visible_selection(cx).is_some();
        if let Some(ed) = active_editor(cx) {
            let sel = ed.read(cx).state().selection;
            let doc = &ed.read(cx).state().doc;
            if !sel.is_empty(doc) {
                self.dismissed_sel = Some((sel.from(doc), sel.to(doc)));
            }
            ed.update(cx, |e, cx| e.set_selection_pin(None, cx));
            if self.asking {
                let fh = ed.focus_handle(cx);
                window.focus(&fh, cx);
            }
        }
        self.asking = false;
        self.ask.update(cx, |f, cx| f.set_text("", cx));
        self.pinned_range = None;
        cx.notify();
        was_open
    }

    /// A press outside the editor and the toolbar hides it.
    pub fn on_outside_press(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking || self.visible_selection(cx).is_some() {
            self.hide(window, cx);
        }
    }

    /// Fires Riddle, Ask, or Visualize on the current selection. Returns `true` if fired.
    pub fn fire(&mut self, kind: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((from, to, text)) = self.visible_selection(cx) else { return false };
        let q = self.ask.read(cx).text().trim().to_string();
        let action = match kind {
            "visualize" => SelectionAction::Visualize { text: text.clone() },
            "ask" => SelectionAction::Ask { text: text.clone(), question: q.clone() },
            _ => SelectionAction::Riddle { text: text.clone() },
        };
        self.last_action = Some(action.clone());
        self.asking = false;
        self.ask.update(cx, |f, cx| f.set_text("", cx));
        self.pinned_range = None;
        self.dismissed_sel = None;
        let scope = Models::get(cx).session.read(cx).scope().cloned();
        let (nth, flushed) = if let Some(ed) = active_editor(cx) {
            let nth = duragon_editor::changes::selection_occurrence(&ed.read(cx).state().doc, from, &text);
            let fh = ed.focus_handle(cx);
            let flushed = ed.update(cx, |e, cx| {
                e.set_selection_pin(None, cx);
                let mut tr = e.state().tr(duragon_editor::Origin::Command, e.now_ms());
                tr.set_selection(Selection::cursor(to));
                e.dispatch(tr, cx);
                e.flush(cx)
            });
            window.focus(&fh, cx);
            (nth, Some(flushed))
        } else {
            (0, None)
        };
        if let Some(scope) = scope {
            let threads = scope.threads.clone();
            cx.spawn(async move |_, cx| {
                if let Some(f) = flushed {
                    let _ = f.await;
                }
                cx.update(|cx| {
                    threads.update(cx, |th, cx| match action {
                        SelectionAction::Visualize { text } => th.visualize(text, cx),
                        SelectionAction::Ask { text, question } => {
                            let q = (!question.is_empty()).then_some(question);
                            th.ask_selection(text, q, nth, cx);
                        }
                        SelectionAction::Riddle { text } => th.ask_selection(text, None, nth, cx),
                    });
                });
            })
            .detach();
        }
        cx.notify();
        true
    }

    /// Computes `(from, to, text)` if the toolbar should be displayed right now.
    fn visible_selection(&self, cx: &App) -> Option<(Pos, Pos, String)> {
        let ed = active_editor(cx)?;
        let ed_ref = ed.read(cx);
        if ed_ref.is_dragging() {
            return None;
        }
        let state = ed_ref.state();
        let doc = &state.doc;

        if self.asking {
            let pin = self.pinned_range.as_ref()?;
            let text = selected_plain_text(doc, pin.start, pin.end);
            return Some((pin.start, pin.end, text));
        }

        let sel = state.selection;
        if sel.is_empty(doc) {
            return None;
        }
        let from = sel.from(doc);
        let to = sel.to(doc);
        if self.dismissed_sel == Some((from, to)) {
            return None;
        }
        let resolved = doc.resolve(from).ok()?;
        let parent = resolved.parent();
        if !parent.is_textblock() || matches!(parent.ty(), NodeType::Title) {
            return None;
        }
        let text = selected_plain_text(doc, from, to);
        if text.trim().is_empty() {
            return None;
        }
        Some((from, to, text))
    }

    /// Shift+Tab from the first button goes back to the note; from any other it steps back as usual.
    fn on_toolbar_back(
        &mut self,
        _: &crate::ui::ToolbarBack,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match active_editor(cx).filter(|_| self.first_stop.is_focused(window)) {
            Some(ed) => {
                let fh = ed.focus_handle(cx);
                window.focus(&fh, cx);
            }
            None => cx.propagate(),
        }
    }

    fn on_ask_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.key == "escape" {
            cx.stop_propagation();
            self.hide(window, cx);
        }
    }
}

fn active_editor(cx: &App) -> Option<Entity<NoteEditor>> {
    Models::get(cx).session.read(cx).scope()?.editor.clone()
}

fn active_mind_name(cx: &App) -> String {
    let models = Models::get(cx);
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

fn selected_plain_text(doc: &duragon_editor::Node, from: Pos, to: Pos) -> String {
    let mut out = String::new();
    let mut first = true;
    for (start, block) in commands::textblocks_between(doc, from, to) {
        if !first {
            out.push('\n');
        }
        first = false;
        let mut cur = start.get() + 1;
        for child in block.children() {
            let next = cur + child.size();
            if next > from.get() && cur < to.get() {
                if let Some(t) = child.text() {
                    let s = from.get().saturating_sub(cur) as usize;
                    let e = (to.get().min(next) - cur) as usize;
                    if s < e && e <= t.len() && t.is_char_boundary(s) && t.is_char_boundary(e) {
                        out.push_str(&t[s..e]);
                    }
                } else if let NodeType::NoteLink { title, .. } = child.ty() {
                    out.push_str(if title.is_empty() { "Untitled" } else { title.as_ref() });
                } else if matches!(child.ty(), NodeType::HardBreak) {
                    out.push('\n');
                }
            }
            cur = next;
        }
    }
    out
}

impl Render for SelectionToolbar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selection = self.visible_selection(cx);
        let open = selection.is_some();
        if !open {
            self.last_position = None;
            // Reset dismissed marker once selection becomes empty or changes.
            if self.dismissed_sel.is_some() {
                if let Some(ed) = active_editor(cx) {
                    let st = ed.read(cx).state();
                    if st.selection.is_empty(&st.doc) {
                        self.dismissed_sel = None;
                    }
                }
            }
        }
        let Some(editor) = active_editor(cx) else {
            self.last_position = None;
            return div().into_any_element();
        };
        let rects = selection.and_then(|(from, to, _)| {
            let rects = editor.read(cx).geometry().borrow().line_rects(from..to);
            (!rects.is_empty()).then_some(rects)
        });
        if open && rects.is_none() {
            self.last_position = None;
            return div().into_any_element();
        }
        if !ui::rising_live(TOOLBAR_ID, open, window, cx) {
            return div().into_any_element();
        }

        let t = theme(cx);
        let models = Models::cloned(cx);
        let settings = models.settings.read(cx).value().clone();
        let layout = models.layout.read(cx);
        let layers = models.layers.read(cx);
        let sidebar_open = layers.sidebar_open();
        let chat_open = layers.chat_open();
        let viewport = window.viewport_size();
        let vw = f32::from(viewport.width);
        let vh = f32::from(viewport.height);
        let page_w = layout.rendered_page_width(&settings);
        let layout_key = (page_w.round() as i32, vw.round() as i32, sidebar_open, chat_open);
        if layout_key != self.last_layout_key {
            self.last_layout_key = layout_key;
            window.request_animation_frame();
        }
        if let Some(rects) = &rects {
            let (left, top) = compute_toolbar_position(rects, vw, vh);
            let sel_bottom = rects.iter().map(|b| f32::from(b.bottom())).fold(f32::NEG_INFINITY, f32::max);
            self.last_position = Some((left, top));
            self.placed = Some(Placed { left, top, below: top > sel_bottom });
        }
        let Some(Placed { left, top, below }) = self.placed else {
            return div().into_any_element();
        };

        let st = editor.read(cx).state().clone();
        let is_para = commands::is_node_active_state(&st, Kind::Paragraph, |_| true)
            && !commands::is_node_active_state(&st, Kind::Blockquote, |_| true)
            && !commands::is_node_active_state(&st, Kind::BulletList, |_| true)
            && !commands::is_node_active_state(&st, Kind::OrderedList, |_| true);
        let is_h = |lvl: u8| commands::is_node_active_state(&st, Kind::Heading, |ty| matches!(ty, NodeType::Heading(l) if l.get() == lvl));
        let is_quote = commands::is_node_active_state(&st, Kind::Blockquote, |_| true);
        let is_ul = commands::is_node_active_state(&st, Kind::BulletList, |_| true);
        let is_ol = commands::is_node_active_state(&st, Kind::OrderedList, |_| true);
        let is_code_block = commands::is_node_active_state(&st, Kind::CodeBlock, |_| true);

        let is_bold = commands::is_mark_active_state(&st, &Mark::Bold);
        let is_italic = commands::is_mark_active_state(&st, &Mark::Italic);
        let is_underline = commands::is_mark_active_state(&st, &Mark::Underline);
        let is_strike = commands::is_mark_active_state(&st, &Mark::Strike);
        let is_code = commands::is_mark_active_state(&st, &Mark::Code);
        let active_color = commands::active_text_color(&st);

        let first_stop = self.first_stop.clone();
        let ic_btn = |window: &mut Window, cx: &mut App, id: &'static str, tip: &str, ico: Icon, on: bool, run: EditorAction| {
            let ed = editor.clone();
            let eid = ElementId::from(id);
            let (hot, bg, on_hover) = wash(&eid, on, &t, window, cx);
            let fg = hot.color("fg", if on { t.c.ink } else { t.c.graphite }, t.c.ink, crate::motion::tokens::UI, window, cx);
            div()
                .id(eid)
                .tooltip(title_tip(tip.to_string()))
                .w(r(28.))
                .h(r(28.))
                .rounded(r(7.))
                .flex()
                .items_center()
                .justify_center()
                .cursor(crate::cursors::hand())
                .text_color(fg)
                .bg(bg)
                .on_hover(on_hover)
                .when(id == "sel-blk-text", |d| d.track_focus(&first_stop))
                .press_keep(&t, move |_, window, cx| {
                    cx.stop_propagation();
                    ed.update(cx, |e, cx| run(e, cx));
                    let fh = ed.read(cx).focus_handle(cx);
                    window.focus(&fh, cx);
                })
                .child(icon_with_stroke(ico, r(16.), Stroke::W15).text_color(fg))
        };

        let blocks_row = div()
            .flex()
            .justify_between()
            .gap(r(1.))
            .py(r(1.))
            .child(ic_btn(window, cx, "sel-blk-text", "Text", Icon::Type, is_para, Box::new(|e, cx| e.apply_cmd(commands::set_paragraph(e.state(), e.now_ms()), cx))))
            .child(ic_btn(window, cx, "sel-blk-h1", "Heading 1", Icon::Heading1, is_h(1), Box::new(|e, cx| e.apply_cmd(commands::toggle_heading(e.state(), 1, e.now_ms()), cx))))
            .child(ic_btn(window, cx, "sel-blk-h2", "Heading 2", Icon::Heading2, is_h(2), Box::new(|e, cx| e.apply_cmd(commands::toggle_heading(e.state(), 2, e.now_ms()), cx))))
            .child(ic_btn(window, cx, "sel-blk-h3", "Heading 3", Icon::Heading3, is_h(3), Box::new(|e, cx| e.apply_cmd(commands::toggle_heading(e.state(), 3, e.now_ms()), cx))))
            .child(ic_btn(window, cx, "sel-blk-h4", "Heading 4", Icon::Heading4, is_h(4), Box::new(|e, cx| e.apply_cmd(commands::toggle_heading(e.state(), 4, e.now_ms()), cx))))
            .child(ic_btn(window, cx, "sel-blk-quote", "Quote", Icon::Quote, is_quote, Box::new(|e, cx| e.apply_cmd(commands::toggle_blockquote(e.state(), e.now_ms()), cx))))
            .child(ic_btn(window, cx, "sel-blk-ul", "Bulleted list", Icon::List, is_ul, Box::new(|e, cx| e.apply_cmd(commands::toggle_list(e.state(), false, e.now_ms()), cx))))
            .child(ic_btn(window, cx, "sel-blk-ol", "Numbered list", Icon::ListOrdered, is_ol, Box::new(|e, cx| e.apply_cmd(commands::toggle_list(e.state(), true, e.now_ms()), cx))));

        let marks_row = div()
            .flex()
            .justify_between()
            .gap(r(1.))
            .py(r(1.))
            .child(ic_btn(window, cx, "sel-mk-bold", &format!("Bold {}", key_hint("b")), Icon::Bold, is_bold, Box::new(|e, cx| e.apply_cmd(commands::toggle_mark(e.state(), Mark::Bold, e.now_ms()), cx))))
            .child(ic_btn(window, cx, "sel-mk-italic", &format!("Italic {}", key_hint("i")), Icon::Italic, is_italic, Box::new(|e, cx| e.apply_cmd(commands::toggle_mark(e.state(), Mark::Italic, e.now_ms()), cx))))
            .child(ic_btn(window, cx, "sel-mk-underline", &format!("Underline {}", key_hint("u")), Icon::Underline, is_underline, Box::new(|e, cx| e.apply_cmd(commands::toggle_mark(e.state(), Mark::Underline, e.now_ms()), cx))))
            .child(ic_btn(window, cx, "sel-mk-strike", "Strikethrough", Icon::Strikethrough, is_strike, Box::new(|e, cx| e.apply_cmd(commands::toggle_mark(e.state(), Mark::Strike, e.now_ms()), cx))))
            .child(ic_btn(window, cx, "sel-mk-code", "Code", Icon::Code, is_code, Box::new(|e, cx| e.apply_cmd(commands::toggle_mark(e.state(), Mark::Code, e.now_ms()), cx))))
            .child(ic_btn(window, cx, "sel-mk-codeblock", "Code block", Icon::SquareCode, is_code_block, Box::new(|e, cx| e.apply_cmd(commands::toggle_code_block(e.state(), e.now_ms()), cx))));

        let mut colors_row = div().flex().justify_between().gap(r(1.)).py(r(1.));
        {
            let ed = editor.clone();
            let on = active_color.is_none();
            let swatch_id = ElementId::from("sel-col-default");
            let (_, swatch_bg, on_swatch_hover) = wash(&swatch_id, on, &t, window, cx);
            colors_row = colors_row.child(
                div()
                    .id(swatch_id)
                    .tooltip(title_tip("Default"))
                    .w(r(28.))
                    .h(r(28.))
                    .rounded(r(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(crate::cursors::hand())
                    .font_family(t.font.sans)
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(r(15.))
                    .text_color(t.c.ink)
                    .bg(swatch_bg)
                    .when(on, |d| d.border_1().border_color(t.c.riddle_line))
                    .on_hover(on_swatch_hover)
                    .press_keep(&t, move |_, window, cx| {
                        cx.stop_propagation();
                        ed.update(cx, |e, cx| {
                            e.apply_cmd(commands::unset_mark(e.state(), Mark::TextColor(DocColor::Gray), e.now_ms()), cx);
                        });
                        let fh = ed.read(cx).focus_handle(cx);
                        window.focus(&fh, cx);
                    })
                    .child("A"),
            );
        }
        for (idx, &c) in ALL_COLORS.iter().enumerate() {
            let ed = editor.clone();
            let on = active_color == Some(c);
            let col = t.c.text(text_color_of(c));
            let swatch_id = ElementId::from(("sel-col", idx));
            let (_, swatch_bg, on_swatch_hover) = wash(&swatch_id, on, &t, window, cx);
            colors_row = colors_row.child(
                div()
                    .id(swatch_id)
                    .tooltip(title_tip(color_name(c)))
                    .w(r(28.))
                    .h(r(28.))
                    .rounded(r(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(crate::cursors::hand())
                    .font_family(t.font.sans)
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(r(15.))
                    .text_color(col)
                    .bg(swatch_bg)
                    .when(on, |d| d.border_1().border_color(t.c.riddle_line))
                    .on_hover(on_swatch_hover)
                    .press_keep(&t, move |_, window, cx| {
                        cx.stop_propagation();
                        ed.update(cx, |e, cx| {
                            e.apply_cmd(commands::set_mark(e.state(), Mark::TextColor(c), e.now_ms()), cx);
                        });
                        let fh = ed.read(cx).focus_handle(cx);
                        window.focus(&fh, cx);
                    })
                    .child("A"),
            );
        }

        let mind = active_mind_name(cx);
        let riddle_kbd = models.keymap.read(cx).label_for(AppAction::RiddleSelection);

        let bottom: AnyElement = if self.asking {
            let placeholder = format!("Ask {mind} about this\u{2026}");
            self.ask.update(cx, |f, cx| f.set_placeholder(placeholder, cx));
            div()
                .id("sel-ask-input")
                .on_key_down(cx.listener(Self::on_ask_key_down))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    TextField::focus(&this.ask, window, cx);
                }))
                .w_full()
                .p(r(8.))
                .font_family(t.font.voice)
                .text_size(r(16.))
                .line_height(relative(1.3))
                .text_color(t.c.riddle)
                .child(self.ask.clone())
                .into_any_element()
        } else {
            let action_row = |window: &mut Window, cx: &mut Context<Self>, id: &'static str, label: String, sub: String, handler: ToolbarAction| {
                let eid = ElementId::from(id);
                let (_, row_bg, on_row_hover) = wash(&eid, false, &t, window, cx);
                div()
                    .id(eid)
                    .bg(row_bg)
                    .w_full()
                    .px(r(8.))
                    .py(r(7.))
                    .rounded(r(7.))
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .line_height(relative(1.3))
                    .cursor(crate::cursors::hand())
                    .on_hover(on_row_hover)
                    .press_keep(&t, cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        handler(this, window, cx);
                    }))
                    .child(div().font_family(t.font.voice).text_size(r(16.)).text_color(t.c.riddle).child(label))
                    .child(div().font_family(t.font.sans).text_size(r(12.)).text_color(t.c.faint).child(sub))
            };
            div()
                .flex()
                .flex_col()
                .child(action_row(window, cx,
                    "sel-act-riddle",
                    format!("{mind} this"),
                    riddle_kbd,
                    Box::new(|this, window, cx| {
                        this.fire("riddle", window, cx);
                    }),
                ))
                .child(action_row(window, cx,
                    "sel-act-ask",
                    format!("Ask {mind}"),
                    "Your own question".to_string(),
                    Box::new(|this, window, cx| {
                        this.start_ask(window, cx);
                    }),
                ))
                .child(action_row(window, cx,
                    "sel-act-visualize",
                    "Visualize".to_string(),
                    "See it drawn out".to_string(),
                    Box::new(|this, window, cx| {
                        this.fire("visualize", window, cx);
                    }),
                ))
                .into_any_element()
        };

        let card = div()
            .id("selection-toolbar")
            .key_context(crate::ui::TOOLBAR_KEY_CONTEXT)
            .on_action(cx.listener(Self::on_toolbar_back))
            .w(r(MENU_WIDTH))
            .p(r(6.))
            .border_1()
            .border_color(t.c.rule)
            .rounded(r(12.))
            .bg(t.c.paper)
            .shadow(shadows(&t.shadow.lift))
            .font_family(t.font.sans)
            .text_size(r(14.))
            .line_height(relative(1.3))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(blocks_row)
            .child(marks_row)
            .child(colors_row)
            .child(div().h(r(1.)).mx(r(4.)).my(r(5.)).bg(t.c.rule))
            .child(bottom);
        let rise = SELECTION_MENU.y(if below { -4.0 } else { 0.0 });
        let Some(card) = ui::rising(TOOLBAR_ID, open, rise, card, window, cx) else {
            return div().into_any_element();
        };
        div().absolute().left(px(left)).top(px(top)).child(card).into_any_element()
    }
}
