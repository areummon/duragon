//! The command list and the scroll area.
use gpui_kit::base::{Scrollbar, ScrollbarAxis};
use gpui_kit::*;

use super::{color, hover, kbd, r, theme_of};
use crate::motion::tokens;

pub struct CommandRow {
    pub title: SharedString,
    pub hint: Option<SharedString>,
}

/// The palette's list (spec 4.15): a search field above rows. The selected row, and the hovered one, fill `shelf`.
pub fn command_list(id: impl Into<ElementId>, query: impl Into<SharedString>, rows: Vec<CommandRow>, selected: usize, window: &mut Window, cx: &mut App) -> Div {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let query: SharedString = query.into();
    let field = div()
        .flex()
        .items_center()
        .gap(r(10.))
        .h(r(44.))
        .px(r(14.))
        .border_b_1()
        .border_color(t.c.rule)
        .child(svg().path("icons/search.svg").size(r(16.)).text_color(t.c.faint))
        .child(if query.is_empty() {
            div().text_size(r(14.)).text_color(t.mix.placeholder).child("Search notes or run a command")
        } else {
            div().text_size(r(14.)).text_color(t.c.ink).child(query)
        });
    let list = rows.into_iter().enumerate().map(|(i, row)| {
        let rid: ElementId = (id.clone(), SharedString::from(format!("row-{i}"))).into();
        let (hovered, on_hover) = hover(&rid, window, cx);
        let bg = color((rid.clone(), "bg"), if hovered || i == selected { t.c.shelf } else { crate::theme::with_alpha(t.c.shelf, 0.0) }, tokens::UI_FAST, window, cx);
        let line = div()
            .id(rid)
            .flex()
            .items_center()
            .min_h(r(36.))
            .px(r(10.))
            .rounded(r(8.))
            .bg(bg)
            .text_size(r(14.))
            .text_color(t.c.ink)
            .cursor_pointer()
            .on_hover(on_hover)
            .child(div().child(row.title));
        match row.hint {
            Some(h) => line.child(div().ml_auto().child(kbd(h, cx))),
            None => line,
        }
    });
    div().flex().flex_col().child(field).child(div().flex().flex_col().p(r(6.)).children(list))
}

/// A scrolling region with a thin themed thumb: `faint`, `graphite` on hover. The thumb fades in and out over 150ms.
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
                    .styles(|s| s.thumb(|th| th.bg(thumb).width(px(4.)).radius(px(2.))).thumb_hover(|th| th.bg(hover_thumb))),
            ),
        )
}
