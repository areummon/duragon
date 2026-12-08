//! Inline menus popup (`src/lib/editor/InlineMenuPopup.svelte`, spec 7.4):
//! Slash command menu (`/`) and Note-link menu (`[[`), positioned from `FrameGeometry` caret bounds.
use duragon_editor::menus::{
    filter_note_links, filter_slash_items, InlineMenus, MenuKind, MenuMatch, NoteLinkCandidate, SlashItemId,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::motion::{presence, Enter, VisualExt};
use crate::state::Models;
use crate::theme::Theme;
use crate::ui::{icon_with_stroke, r, shadows, Icon, Stroke};

use super::view::NoteEditor;

pub const SLASH_MENU_WIDTH: f32 = 220.0;
pub const NOTELINK_MENU_WIDTH: f32 = 240.0;
const MENU_MAX_HEIGHT: f32 = 264.0;

#[derive(Clone, Debug)]
pub enum MenuChoice {
    Slash(SlashItemId),
    NoteLink { id: String, title: String },
}

#[derive(Clone, Debug)]
pub struct MenuDisplayItem {
    pub label: String,
    pub icon: Icon,
    pub choice: MenuChoice,
}

/// Controller owned by `NoteEditor` tracking active slash / note-link menu trigger & selection.
#[derive(Default)]
pub struct InlineMenuState {
    pub menus: InlineMenus,
    pub active: Option<MenuMatch>,
    pub index: usize,
    pub scroll: ScrollHandle,
}

impl InlineMenuState {
    pub fn is_open(&self) -> bool {
        self.active.is_some()
    }

    /// Recomputes the active menu match from the current editor state and library notes.
    pub fn sync(
        &mut self,
        state: &duragon_editor::EditorState,
        vim_insert_or_off: bool,
        current_note_id: Option<&str>,
        notes: &[NoteLinkCandidate],
    ) {
        let next = self.menus.current(state, vim_insert_or_off);
        let Some(m) = next else {
            self.active = None;
            self.index = 0;
            return;
        };
        let count = match m.kind {
            MenuKind::Slash => filter_slash_items(&m.query).len(),
            MenuKind::NoteLink => filter_note_links(notes, current_note_id, &m.query).len(),
        };
        if count == 0 {
            self.active = None;
            self.index = 0;
            return;
        }
        let reset = self.active.as_ref().is_none_or(|old| old.kind != m.kind || old.query != m.query);
        if reset || self.index >= count {
            self.index = 0;
        }
        self.active = Some(m);
    }

    pub fn dismiss(&mut self) -> bool {
        if let Some(m) = self.active.take() {
            self.menus.dismiss(&m);
            self.index = 0;
            return true;
        }
        false
    }

    pub fn move_selection(&mut self, delta: i32, count: usize) {
        if count == 0 {
            self.index = 0;
            return;
        }
        let cur = self.index.min(count - 1) as i32;
        self.index = (cur + delta).rem_euclid(count as i32) as usize;
    }
}

pub fn slash_icon(id: SlashItemId) -> Icon {
    match id {
        SlashItemId::Text => Icon::Type,
        SlashItemId::H1 => Icon::Heading1,
        SlashItemId::H2 => Icon::Heading2,
        SlashItemId::H3 => Icon::Heading3,
        SlashItemId::H4 => Icon::Heading4,
        SlashItemId::BulletList => Icon::List,
        SlashItemId::OrderedList => Icon::ListOrdered,
        SlashItemId::Blockquote => Icon::TextQuote,
        SlashItemId::CodeBlock => Icon::SquareCode,
        SlashItemId::Divider => Icon::Minus,
    }
}

pub fn library_candidates(cx: &App) -> Vec<NoteLinkCandidate> {
    let Some(models) = cx.try_global::<Models>() else {
        return Vec::new();
    };
    models
        .library
        .read(cx)
        .notes
        .iter()
        .map(|n| NoteLinkCandidate { id: n.id.clone(), title: n.title.clone() })
        .collect()
}

pub fn display_items(m: &MenuMatch, current_note_id: Option<&str>, notes: &[NoteLinkCandidate]) -> Vec<MenuDisplayItem> {
    match m.kind {
        MenuKind::Slash => filter_slash_items(&m.query)
            .into_iter()
            .map(|item| MenuDisplayItem {
                label: item.label.to_string(),
                icon: slash_icon(item.id),
                choice: MenuChoice::Slash(item.id),
            })
            .collect(),
        MenuKind::NoteLink => filter_note_links(notes, current_note_id, &m.query)
            .into_iter()
            .map(|n| MenuDisplayItem {
                label: if n.title.is_empty() { "Untitled".to_string() } else { n.title.clone() },
                icon: Icon::FileText,
                choice: MenuChoice::NoteLink { id: n.id.clone(), title: n.title.clone() },
            })
            .collect(),
    }
}

/// Renders the active inline menu (slash or note-link) as a floating overlay in window coordinates.
pub fn render_inline_menu(
    editor: &Entity<NoteEditor>,
    viewport_width: f32,
    viewport_height: f32,
    t: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let ed = editor.read(cx);
    let m = ed.inline_menu().active.clone()?;
    let active_idx = ed.inline_menu().index;
    let scroll_handle = ed.inline_menu().scroll.clone();
    let notes = library_candidates(cx);
    let items = display_items(&m, ed.note_id(), &notes);
    if items.is_empty() {
        return None;
    }

    let trigger_rect = ed.geometry().borrow().caret(m.range.start)?;
    let width = match m.kind {
        MenuKind::Slash => SLASH_MENU_WIDTH,
        MenuKind::NoteLink => NOTELINK_MENU_WIDTH,
    };
    let est_h = (items.len() as f32 * 33.0 + 10.0).min(MENU_MAX_HEIGHT);
    let below_space = (viewport_height - f32::from(trigger_rect.bottom()) - 20.0).max(0.0);
    let above_space = (f32::from(trigger_rect.top()) - 20.0).max(0.0);
    let flip_up = below_space < est_h && above_space > below_space;
    let max_h = if flip_up {
        above_space.clamp(96.0, MENU_MAX_HEIGHT)
    } else {
        below_space.clamp(96.0, MENU_MAX_HEIGHT)
    };
    let placed_h = est_h.min(max_h);
    let x = f32::from(trigger_rect.left()).clamp(12.0, (viewport_width - width - 12.0).max(12.0));
    let y = if flip_up {
        (f32::from(trigger_rect.top()) - 8.0 - placed_h).max(12.0)
    } else {
        (f32::from(trigger_rect.bottom()) + 8.0).clamp(12.0, (viewport_height - placed_h - 12.0).max(12.0))
    };

    let mut rows = Vec::with_capacity(items.len());
    for (i, item) in items.into_iter().enumerate() {
        let is_active = i == active_idx;
        let ed_move = editor.clone();
        let ed_click = editor.clone();
        let choice = item.choice.clone();
        let row = div()
            .id(("inline-menu-item", i))
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(33.))
            .px(px(10.))
            .rounded(px(8.))
            .text_size(px(14.))
            .line_height(relative(1.35))
            .text_color(t.c.ink)
            .when(is_active, |d| d.bg(t.c.riddle_wash))
            .on_mouse_move(move |_, _, cx| {
                ed_move.update(cx, |e, cx| e.set_inline_menu_index(i, cx));
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                ed_click.update(cx, |e, cx| e.choose_inline_menu_item(choice.clone(), cx));
            })
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .text_color(if is_active { t.c.ink } else { t.c.faint })
                    .child(
                        icon_with_stroke(item.icon, r(15.), Stroke::W15)
                            .text_color(if is_active { t.c.ink } else { t.c.faint }),
                    ),
            )
            .child(div().flex_1().truncate().child(item.label));
        rows.push(row.into_any_element());
    }

    let list = div()
        .id("inline-menu-list")
        .max_h(px((max_h - 8.0).max(64.0)))
        .overflow_y_scroll()
        .track_scroll(&scroll_handle)
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .flex()
        .flex_col()
        .children(rows);

    let popup = div()
        .id("inline-menu-popup")
        .w(px(width))
        .max_h(px(max_h))
        .overflow_hidden()
        .p(px(4.))
        .bg(t.c.paper)
        .border_1()
        .border_color(t.c.rule)
        .rounded(px(12.))
        .shadow(shadows(&t.shadow.lift))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(list);

    // Only the note-link menu rises in (`animate` in `InlineMenuPopup.svelte`); the slash menu appears at once.
    let enter = if m.kind == MenuKind::NoteLink { Enter::Rise { y: 4.0, scale: 1.0, ms: 140 } } else { Enter::Instant };
    let id = SharedString::from(format!("inline-menu-{:?}-{}", m.kind, m.range.start.get()));
    let visual = presence(id.clone(), true, enter, window, cx)?;
    Some(div().absolute().left(px(x)).top(px(y)).child(popup.visual(id, visual)).into_any_element())
}
