//! Popover, menu, tooltip, dialog, sheet and toast: the surfaces that mount and unmount.
use gpui_kit::*;

use super::{card, close_button, color, hover, icon, menu_keys, pressable, r, shadows, theme_of, ClickHandler, CloseFn, Icon, KeyStop};
use crate::motion::{presence, tokens, transition_visual, Enter, Visual, VisualExt};

/// A popover card (spec 4.7, `Popover.svelte`, `ui.css:1-14`): paper, 1px rule, radius 10, `lift`, padding 4,
/// min-width 200, 14px/1.3. It rises from 4px below (or above, when it opens upward) with scale 0.97 over 180ms
/// `quintOut`, scaling from top-left (or bottom-left when upward). Returns nothing once it is gone.
/// It answers the menu keys (`focus.ts` `menuKeys`); `on_close` is what Tab does to it.
pub fn popover(id: impl Into<ElementId>, open: bool, upward: bool, content: impl IntoElement, on_close: CloseFn, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let keys = menu_keys(&id, open, on_close, window, cx);
    let enter = Enter::Rise { y: if upward { 4.0 } else { -4.0 }, scale: 0.97, ms: 180 };
    let v = presence((id.clone(), "presence"), open, enter, window, cx)?;
    let origin = if upward { point(0.0, 1.0) } else { point(0.0, 0.0) };
    let max_h = (f32::from(window.viewport_size().height) - 24.0).max(120.0);
    let body = keys
        .wrap(card(&t).id((id.clone(), "menu")))
        .border(t.size.border_thickness)
        .min_w(r(200.))
        .max_h(px(max_h))
        .overflow_hidden()
        .p(r(4.))
        .rounded(r(8.))
        .text_size(r(14.))
        .line_height(relative(1.3))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(content);
    Some(body.visual_with_origin((id, "visual"), v, origin))
}

/// A menu: a popover whose content is rows.
pub fn menu(id: impl Into<ElementId>, open: bool, items: Vec<MenuEntry>, on_close: CloseFn, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let id: ElementId = id.into();
    let rows: Vec<AnyElement> = items
        .into_iter()
        .enumerate()
        .map(|(i, item)| match item {
            MenuEntry::Row { label, kbd, checked, focused } => {
                menu_item((id.clone(), SharedString::from(format!("row-{i}"))), label, kbd, checked, focused, window, cx)
            }
            MenuEntry::Separator => menu_separator(cx).into_any_element(),
            MenuEntry::Group(label) => {
                let t = theme_of(cx);
                div().px(r(10.)).pt(r(8.)).pb(r(4.)).text_size(r(12.)).line_height(relative(1.3)).text_color(t.c.faint).child(label).into_any_element()
            }
        })
        .collect();
    popover(id, open, false, div().flex().flex_col().children(rows), on_close, window, cx)
}

pub enum MenuEntry {
    /// A menu row. `checked` draws a check icon on the right (the selected choice); `focused` fills `shelf`
    /// (the keyboard-focus look, shared with hover).
    Row { label: SharedString, kbd: Option<SharedString>, checked: bool, focused: bool },
    Separator,
    Group(SharedString),
}

/// A menu row (spec 4.7, `ui.css:15-29`): min-height 32, padding 6 10, radius 7, gap 10. Hover or keyboard focus
/// fills `shelf` over 100ms `ease-ui`. A selected choice is marked with a right-aligned check icon (no fill).
/// Svelte's `.menu-item` has no `:active` press scale.
pub fn menu_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kbd: Option<SharedString>,
    checked: bool,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let (hovered, on_hover) = hover(&id, window, cx);
    let bg = color((id.clone(), "bg"), if hovered || focused { t.c.shelf } else { crate::theme::with_alpha(t.c.shelf, 0.0) }, tokens::UI_FAST, window, cx);
    let mut row = div()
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
        .text_size(r(14.))
        .line_height(relative(1.3))
        .text_color(t.c.ink)
        .cursor(crate::cursors::hand())
        .on_hover(on_hover)
        .item_stop(&t)
        .child(div().child(label.into()));
    let mut has_right = false;
    if let Some(k) = kbd {
        row = row.child(div().ml_auto().pl(r(16.)).text_size(r(12.)).text_color(t.c.faint).child(k));
        has_right = true;
    }
    if checked {
        let check = icon(Icon::Check, r(15.)).text_color(t.c.graphite);
        row = row.child(if has_right { check } else { check.ml_auto() });
    }
    row.into_any_element()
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

/// A modal (spec 4.7, `Modal.svelte`): `veil` scrim (padding 24) fades in 200ms; the card is `paper` + `lift`
/// (no extra 1px border, no default card padding — callers own their interior padding), radius 14, 14px/1.4,
/// with a `CloseButton` at top 18 / right 18. Pops in from 0.98 over 200ms and out in 140ms.
pub fn dialog(
    id: impl Into<ElementId>,
    open: bool,
    on_close: Option<ClickHandler>,
    content: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let scrim = presence((id.clone(), "scrim"), open, Enter::Veil { ms: 200 }, window, cx)?;
    let card_v = presence((id.clone(), "card"), open, Enter::Pop { from: 0.98, ms: 200 }, window, cx);
    let mut layer = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p(r(24.))
        .on_scroll(|_, _, cx| cx.stop_propagation());
    layer = layer.child(
        div()
            .absolute()
            .inset_0()
            .bg(t.c.veil)
            .opacity(scrim.opacity)
            .on_scroll(|_, _, cx| cx.stop_propagation()),
    );
    if let Some(v) = card_v {
        let close_btn = close_button((id.clone(), "close"), on_close, window, cx);
        let body = div()
            .relative()
            .bg(t.c.paper)
            .shadow(shadows(&t.shadow.lift))
            .rounded(r(14.))
            .text_size(r(14.))
            .line_height(relative(1.4))
            .text_color(t.c.ink)
            .child(content)
            .child(div().absolute().top(r(18.)).right(r(18.)).child(close_btn));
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
    let panel = div()
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(width))
        .bg(t.c.paper)
        .text_color(t.c.ink)
        .opacity(v.opacity)
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(content);
    let panel = match side {
        Side::Left => panel.left(v.offset.x).border_r(t.size.border_thickness),
        Side::Right => panel.right(-v.offset.x).border_l(t.size.border_thickness),
    }
    .border_color(t.c.rule);
    let layer = div().absolute().inset_0();
    if v.opacity > 0.0 { layer.child(panel) } else { layer }.into_any_element()
}

/// A toast (spec 4.7, `Toast.svelte`): bottom-left card, padding 9 10 9 16, radius 14, 13.5px/1.4 `graphite`,
/// optional action pill with 0.97 press scale (160ms `ease-step`, none under reduced motion). Enters and leaves
/// with `rise` y 6, 200ms.
pub fn toast(id: impl Into<ElementId>, shown: bool, text: impl Into<SharedString>, action: Option<SharedString>, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    toast_with_action(id, shown, text, action, None, window, cx)
}

/// Interactive toast with an action callback on its pill button.
pub fn toast_with_action(
    id: impl Into<ElementId>,
    shown: bool,
    text: impl Into<SharedString>,
    action: Option<SharedString>,
    on_action: Option<ClickHandler>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let v = presence((id.clone(), "presence"), shown, Enter::Rise { y: 6.0, scale: 1.0, ms: 200 }, window, cx)?;
    let mut body = card(&t)
        .border(t.size.border_thickness)
        .flex()
        .items_center()
        .gap(r(14.))
        .max_w(r(440.))
        .py(r(9.))
        .pl(r(16.))
        .pr(r(10.))
        .rounded(r(14.))
        .text_size(r(13.5))
        .line_height(relative(1.4))
        .text_color(t.c.graphite)
        .child(div().child(text.into()));
    if let Some(label) = action {
        let action_id: ElementId = (id.clone(), "action").into();
        let mut pill = div()
            .id(action_id.clone())
            .flex()
            .flex_none()
            .items_center()
            .h(r(28.))
            .px(r(12.))
            .rounded_full()
            .bg(t.c.ink)
            .text_color(t.c.paper)
            .text_size(r(13.))
            .cursor(crate::cursors::hand())
            .button_stop(&t)
            .child(label);
        if let Some(cb) = on_action {
            pill = pill.on_click(move |e, window, cx| cb(e, window, cx));
        }
        body = body.child(pressable(&action_id, 0.97, tokens::PRESS, pill, window, cx));
    }
    Some(body.visual((id, "visual"), v))
}

/// What a `title` attribute shows on hover: a small paper card in the symbol tip's style.
struct TitleTip(SharedString);

impl Render for TitleTip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme_of(cx);
        div()
            .px(r(8.))
            .py(r(4.))
            .rounded(r(6.))
            .bg(t.c.paper)
            .border(t.size.border_thickness)
            .border_color(t.c.rule)
            .shadow(shadows(&t.shadow.lift))
            .text_color(t.c.ink)
            .text_size(r(12.5))
            .line_height(relative(1.4))
            .child(self.0.clone())
    }
}

/// A builder for `.tooltip(...)` that stands in for the browser's `title` hover text.
pub fn title_tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |_, cx| cx.new(|_| TitleTip(text.clone())).into()
}
