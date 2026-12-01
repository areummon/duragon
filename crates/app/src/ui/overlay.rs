//! Popover, menu, tooltip, dialog, sheet and toast: the surfaces that mount and unmount.
use gpui_kit::*;

use super::{card, color, hover, r, shadows, theme_of};
use crate::motion::{self, presence, tokens, transition_visual, Enter, Visual, VisualExt};

/// A popover card (spec 4.7): paper, 1px rule, radius 10, `lift`, padding 4, min-width 200, 14px. It rises from 4px
/// below (or above, when it opens upward) with scale 0.97 over 180ms `quintOut`. Returns nothing once it is gone.
pub fn popover(id: impl Into<ElementId>, open: bool, upward: bool, content: impl IntoElement, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let enter = Enter::Rise { y: if upward { 4.0 } else { -4.0 }, scale: 0.97, ms: 180 };
    let v = presence((id.clone(), "presence"), open, enter, window, cx)?;
    let body = card(&t).min_w(r(200.)).p(r(4.)).rounded(r(10.)).text_size(r(14.)).child(content);
    Some(body.visual((id, "visual"), v))
}

/// A menu: a popover whose content is rows.
pub fn menu(id: impl Into<ElementId>, open: bool, items: Vec<MenuEntry>, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let id: ElementId = id.into();
    let rows: Vec<AnyElement> = items
        .into_iter()
        .enumerate()
        .map(|(i, item)| match item {
            MenuEntry::Row { label, kbd, selected } => menu_item((id.clone(), SharedString::from(format!("row-{i}"))), label, kbd, selected, window, cx).into_any_element(),
            MenuEntry::Separator => menu_separator(cx).into_any_element(),
            MenuEntry::Group(label) => {
                let t = theme_of(cx);
                div().px(r(10.)).pt(r(8.)).pb(r(4.)).text_size(r(12.)).text_color(t.c.faint).child(label).into_any_element()
            }
        })
        .collect();
    popover(id, open, false, div().flex().flex_col().children(rows), window, cx)
}

pub enum MenuEntry {
    Row { label: SharedString, kbd: Option<SharedString>, selected: bool },
    Separator,
    Group(SharedString),
}

/// A menu row: min-height 32, padding 6 10, radius 7, gap 10. Hover or focus fills `shelf` over 100ms `ease-ui`.
pub fn menu_item(id: impl Into<ElementId>, label: impl Into<SharedString>, kbd: Option<SharedString>, selected: bool, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let (hovered, on_hover) = hover(&id, window, cx);
    let bg = color((id.clone(), "bg"), if hovered || selected { t.c.shelf } else { crate::theme::with_alpha(t.c.shelf, 0.0) }, tokens::UI_FAST, window, cx);
    let row = div()
        .id(id)
        .flex()
        .items_center()
        .gap(r(10.))
        .w_full()
        .min_h(r(32.))
        .px(r(10.))
        .py(r(6.))
        .rounded(r(7.))
        .bg(bg)
        .text_color(t.c.ink)
        .cursor_pointer()
        .on_hover(on_hover)
        .child(div().child(label.into()));
    match kbd {
        Some(k) => row.child(div().ml_auto().pl(r(16.)).text_size(r(12.)).text_color(t.c.faint).child(k)),
        None => row,
    }
}

pub fn menu_separator(cx: &App) -> Div {
    let t = theme_of(cx);
    div().h(px(1.)).mx(r(6.)).my(r(4.)).bg(t.c.rule)
}

/// The symbol tip (spec ui.css): paper, `lift`, radius 6, padding 4 8, 12.5px. It fades in 150ms `ease-ui`.
pub fn tooltip(id: impl Into<ElementId>, shown: bool, text: impl Into<SharedString>, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let v = presence((id.clone(), "presence"), shown, Enter::Fade(tokens::UI), window, cx)?;
    let tip = div()
        .max_w(r(240.))
        .px(r(8.))
        .py(r(4.))
        .rounded(r(6.))
        .bg(t.c.paper)
        .shadow(shadows(&t.shadow.lift))
        .text_color(t.c.ink)
        .text_size(r(12.5))
        .line_height(relative(1.4))
        .child(text.into());
    Some(tip.visual((id, "visual"), v))
}

/// A modal (spec 4.7): a `veil` scrim fades in 200ms, the card pops in from 0.98 over 200ms and out in 140ms.
/// Fill the nearest positioned ancestor.
pub fn dialog(id: impl Into<ElementId>, open: bool, content: impl IntoElement, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let scrim = presence((id.clone(), "scrim"), open, Enter::Veil { ms: 200 }, window, cx)?;
    let card_v = presence((id.clone(), "card"), open, Enter::Pop { from: 0.98, ms: 200 }, window, cx);
    let mut layer = div().absolute().inset_0().flex().items_center().justify_center().p(r(24.));
    layer = layer.child(div().absolute().inset_0().bg(t.c.veil).opacity(scrim.opacity));
    if let Some(v) = card_v {
        let body = card(&t).rounded(r(14.)).p(r(20.)).text_size(r(14.)).line_height(relative(1.4)).child(content);
        layer = layer.child(body.visual((id, "card-visual"), v));
    }
    Some(layer.into_any_element())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
}

/// A drawer (spec 2.3): 380ms `ease-drawer`. The sidebar slides 24px and fades. The chat panel slides its whole width.
/// Under reduced motion the drawer keeps the fade and drops the slide. The panel stays mounted while it fades out.
/// Where a drawer sits and how far it travels: the sidebar slides 24px, the chat panel its whole width.
#[derive(Clone, Copy)]
pub struct Drawer {
    pub side: Side,
    pub width: f32,
    pub slide: f32,
}

pub fn sheet(id: impl Into<ElementId>, open: bool, Drawer { side, width, slide }: Drawer, content: impl IntoElement, window: &mut Window, cx: &mut App) -> AnyElement {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let away = match side {
        Side::Left => -slide,
        Side::Right => slide,
    };
    let target = if open { Visual::SHOWN } else { Visual::HIDDEN.with_offset(away, 0.) };
    let v = transition_visual((id.clone(), "drawer"), target, tokens::DRAWER, window, cx);
    let panel = div().absolute().top_0().bottom_0().w(px(width)).bg(t.c.paper).text_color(t.c.ink).opacity(v.opacity).child(content);
    let panel = match side {
        Side::Left => panel.left(v.offset.x).border_r_1(),
        Side::Right => panel.right(-v.offset.x).border_l_1(),
    }
    .border_color(t.c.rule);
    let layer = div().absolute().inset_0();
    if v.opacity > 0.0 { layer.child(panel) } else { layer }.into_any_element()
}

/// A toast (spec 4.7): bottom-left card, padding 9 10 9 16, radius 14, 13.5px `graphite`, optional action pill.
/// Enters and leaves with `rise` y 6, 200ms.
pub fn toast(id: impl Into<ElementId>, shown: bool, text: impl Into<SharedString>, action: Option<SharedString>, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let v = presence((id.clone(), "presence"), shown, Enter::Rise { y: 6.0, scale: 1.0, ms: 200 }, window, cx)?;
    let (hovered, on_hover) = hover(&(id.clone(), "action").into(), window, cx);
    let _ = hovered;
    let mut body = card(&t)
        .flex()
        .items_center()
        .gap(r(14.))
        .max_w(r(440.))
        .py(r(9.))
        .pl(r(16.))
        .pr(r(10.))
        .rounded(r(14.))
        .text_size(r(13.5))
        .text_color(t.c.graphite)
        .child(div().child(text.into()));
    if let Some(label) = action {
        body = body.child(
            div()
                .id((id.clone(), "action"))
                .flex()
                .items_center()
                .h(r(28.))
                .px(r(12.))
                .rounded_full()
                .bg(t.c.ink)
                .text_color(t.c.paper)
                .text_size(r(13.))
                .cursor_pointer()
                .on_hover(on_hover)
                .child(label),
        );
    }
    let _ = motion::tokens::TOAST_LIFETIME_MS;
    Some(body.visual((id, "visual"), v))
}
