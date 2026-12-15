//! The command list and the scroll area.
use gpui_kit::base::{Scrollbar, ScrollbarAxis, ScrollbarMode};
use gpui_kit::*;

use super::{hover, icon, kbd, r, theme_of, Icon};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CommandIcon {
    #[default]
    Note,
    Create,
}

pub struct CommandRow {
    pub title: SharedString,
    pub hint: Option<SharedString>,
    pub icon: CommandIcon,
}

/// The command palette list (spec 4.15, `CommandPalette.svelte`, `palette-open`):
/// 52px input with 18px horizontal padding, 16px font, no search icon, placeholder
/// `"Find a note, or name a new one"` in `faint`; list padding 4 under a 1px `rule` top border;
/// 36px rows with 12px horizontal padding, gap 10, FileText/Plus 15px `faint`, active row `riddle-wash`.
pub fn command_list(id: impl Into<ElementId>, query: impl Into<SharedString>, rows: Vec<CommandRow>, selected: usize, window: &mut Window, cx: &mut App) -> Div {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let query: SharedString = query.into();
    let field = div()
        .flex()
        .items_center()
        .h(r(52.))
        .px(r(18.))
        .text_size(r(16.))
        .child(if query.is_empty() {
            div().text_color(t.c.faint).child("Find a note, or name a new one")
        } else {
            div().text_color(t.c.ink).child(query)
        });
    let mut root = div().flex().flex_col().child(field);
    if !rows.is_empty() {
        let list = rows.into_iter().enumerate().map(|(i, row)| {
            let rid: ElementId = (id.clone(), SharedString::from(format!("row-{i}"))).into();
            let (hovered, on_hover) = hover(&rid, window, cx);
            let row_icon = match row.icon {
                CommandIcon::Note => Icon::FileText,
                CommandIcon::Create => Icon::Plus,
            };
            let mut line = div()
                .id(rid)
                .flex()
                .items_center()
                .gap(r(10.))
                .h(r(36.))
                .px(r(12.))
                .rounded(r(8.))
                .text_size(r(14.))
                .text_color(t.c.ink)
                .on_hover(on_hover)
                .child(icon(row_icon, r(15.)).text_color(t.c.faint))
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(row.title));
            if hovered || i == selected {
                line = line.bg(t.c.riddle_wash);
            }
            match row.hint {
                Some(h) => line.child(div().ml_auto().flex_none().child(kbd(h, cx))),
                None => line,
            }
        });
        root = root.child(div().flex().flex_col().border_t_1().border_color(t.c.rule).p(r(4.)).children(list));
    }
    root
}

/// A scrolling region with a thin themed thumb: `faint`, `graphite` on hover. The thumb stays drawn while the content overflows.
pub fn scroll_area(id: impl Into<ElementId>, handle: &ScrollHandle, content: impl IntoElement, cx: &App) -> Div {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let (thumb, hover_thumb) = (Hsla::from(t.c.faint), Hsla::from(t.c.graphite));
    div()
        .relative()
        .size_full()
        .child(div().id(id.clone()).size_full().overflow_y_scroll().track_scroll(handle).child(content))
        .child(
            div().absolute().top_0().right_0().bottom_0().w(px(10.)).child(
                Scrollbar::new(handle)
                    .id((id, "bar"))
                    .axis(ScrollbarAxis::Vertical)
                    .mode(ScrollbarMode::Always)
                    .styles(|s| s.thumb(|th| th.bg(thumb).width(px(4.)).radius(px(2.))).thumb_hover(|th| th.bg(hover_thumb))),
            ),
        )
}
