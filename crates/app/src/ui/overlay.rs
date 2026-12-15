//! Popover, menu, tooltip, dialog, sheet and toast: the surfaces that mount and unmount.
use gpui_kit::*;

use super::{card, close_button, color, hover, icon, menu_keys, pressable, r, shadows, theme_of, ClickHandler, CloseFn, Icon, KeyStop};
use crate::motion::{presence, tokens, transition_visual, Enter, Visual, VisualExt};

/// Where a rising surface grows from: the corner it scales around, and which way it travels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    TopLeft,
    TopRight,
    BottomLeft,
}

impl Origin {
    pub fn point(self) -> Point<f32> {
        match self {
            Origin::TopLeft => point(0.0, 0.0),
            Origin::TopRight => point(1.0, 0.0),
            Origin::BottomLeft => point(0.0, 1.0),
        }
    }
}

/// The `rise` transition (`transitions.ts`): `quintOut` over `ms`, opacity, translateY and scale 0.97.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rising {
    pub origin: Origin,
    pub y: f32,
    pub ms: u32,
}

impl Rising {
    pub const fn popover(origin: Origin) -> Self {
        Self { origin, y: if matches!(origin, Origin::BottomLeft) { 4.0 } else { -4.0 }, ms: 180 }
    }

    pub const fn enter(self) -> Enter {
        Enter::Rise { y: self.y, scale: 0.97, ms: self.ms }
    }

    pub const fn ms(mut self, ms: u32) -> Self {
        self.ms = ms;
        self
    }

    pub const fn y(mut self, y: f32) -> Self {
        self.y = y;
        self
    }
}

/// Mounts `el` with `rise` while `open` and keeps it through the exit. `None` once it has left.
pub fn rising(id: impl Into<ElementId>, open: bool, spec: Rising, el: impl IntoElement, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let id: ElementId = id.into();
    let v = presence((id.clone(), "presence"), open, spec.enter(), window, cx)?;
    Some(el.visual_with_origin((id, "visual"), v, spec.origin.point()))
}

/// Whether a surface under [`rising`] with this `id` still needs building.
pub fn rising_live(id: impl Into<ElementId>, open: bool, window: &mut Window, cx: &mut App) -> bool {
    let id: ElementId = id.into();
    open || crate::motion::presence_live((id, "presence"), window, cx)
}

/// `unfold(ms)` (`transitions.ts`): `quintOut` height and opacity on mount and unmount, instant under reduced motion.
/// Build `el` only while [`unfolding_live`], and pass `open` as it is now.
pub fn unfolding(id: impl Into<ElementId>, open: bool, ms: u32, el: impl IntoElement, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let id: ElementId = id.into();
    let v = presence((id.clone(), "unfold"), open, Enter::Unfold { ms }, window, cx)?;
    Some(el.visual((id, "unfold-visual"), v))
}

/// [`unfolding`] whose first render adopts `open` as it is, so existing rows do not animate in on page mount.
pub fn unfolding_local(id: impl Into<ElementId>, open: bool, ms: u32, el: impl IntoElement, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let id: ElementId = id.into();
    let v = crate::motion::presence_local((id.clone(), "unfold"), open, Enter::Unfold { ms }, window, cx)?;
    Some(el.visual((id, "unfold-visual"), v))
}

/// Whether a block under [`unfolding`] with this `id` still needs building.
pub fn unfolding_live(id: impl Into<ElementId>, open: bool, window: &mut Window, cx: &mut App) -> bool {
    let id: ElementId = id.into();
    open || crate::motion::presence_live((id, "unfold"), window, cx)
}

/// A popover card (spec 4.7, `Popover.svelte`, `ui.css:1-14`): paper, 1px rule, radius 10, `lift`, padding 4,
/// min-width 200, 14px/1.3. It rises from 4px above (below, when it opens upward) with scale 0.97 over 180ms
/// `quintOut`, scaling around its `origin` corner. Returns nothing once it is gone.
/// It answers the menu keys (`focus.ts` `menuKeys`); `on_close` is what Tab does to it.
pub fn popover(id: impl Into<ElementId>, open: bool, origin: Origin, content: impl IntoElement, on_close: CloseFn, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let id: ElementId = id.into();
    let t = theme_of(cx);
    let keys = menu_keys(&id, open, on_close, window, cx);
    let max_h = (f32::from(window.viewport_size().height) - 24.0).max(120.0);
    let body = keys
        .wrap(card(&t).id((id.clone(), "menu")))
        .border(t.size.border_thickness)
        .min_w(r(200.))
        .max_h(px(max_h))
        .overflow_hidden()
        .p(r(4.))
        .rounded(r(10.))
        .text_size(r(14.))
        .line_height(relative(1.3))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(content);
    rising(id, open, Rising::popover(origin), body, window, cx)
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
    popover(id, open, Origin::TopLeft, div().flex().flex_col().children(rows), on_close, window, cx)
}

pub enum MenuEntry {
    /// A menu row. `checked` draws a check icon on the right (the selected choice); `focused` fills `shelf`
    /// (the keyboard-focus look, shared with hover).
    Row { label: SharedString, kbd: Option<SharedString>, checked: bool, focused: bool },
    Separator,
    Group(SharedString),
}

/// A menu row (spec 4.7, `ui.css:15-29`): min-height 32, padding 6 10, radius 7, gap 10. Hover or keyboard focus
/// fills `shelf`: hover over 100ms `ease-ui`, keyboard focus at once. A selected choice is marked with a right-aligned check icon (no fill).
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
    let wash = color((id.clone(), "bg"), if hovered { t.c.shelf } else { crate::theme::with_alpha(t.c.shelf, 0.0) }, tokens::UI_FAST, window, cx);
    let bg = if focused { t.c.shelf } else { wash };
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
/// with a `CloseButton` at top 18 / right 18. `scrim_radius` rounds the scrim to the box it sits in. Pops in from 0.98 over 200ms and out in 140ms.
pub fn dialog(
    id: impl Into<ElementId>,
    open: bool,
    on_close: Option<ClickHandler>,
    scrim_radius: Pixels,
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
            .rounded(scrim_radius)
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
        .id((id.clone(), "hover"))
        .on_hover(|hovered, _, cx| {
            if let Some(models) = cx.try_global::<crate::state::Models>().cloned() {
                models.toasts.update(cx, |t, cx| t.set_hovered(*hovered, cx));
            }
        })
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

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;
    use crate::motion::testkit::{assert_close, Rig};
    use crate::motion::Ease;

    fn rise_samples(spec: Rising, reduced: bool) -> ([f32; 4], [f32; 4], [f32; 4]) {
        let mut rig = Rig::new(reduced, move |open, window, cx| presence("probe", open, spec.enter(), window, cx));
        let ms = spec.ms as u64;
        let opacity = rig.quartiles(true, ms, |v| v.expect("mounted").opacity);
        rig.open.set(true);
        let mut rig2 = Rig::new(reduced, move |open, window, cx| presence("probe", open, spec.enter(), window, cx));
        let y = rig2.quartiles(true, ms, |v| f32::from(v.expect("mounted").offset.y));
        let mut rig3 = Rig::new(reduced, move |open, window, cx| presence("probe", open, spec.enter(), window, cx));
        let scale = rig3.quartiles(true, ms, |v| v.expect("mounted").scale);
        (opacity, y, scale)
    }

    fn quint(frac: f32) -> f32 {
        Ease::QuintOut.sample(frac)
    }

    /// The numbers every rising surface must carry, from `transitions.ts` `rise` and each Svelte call site.
    pub(crate) fn expect_rise(label: &str, spec: Rising, origin: Origin, y: f32, ms: u32) {
        assert_eq!((spec.origin, spec.y, spec.ms), (origin, y, ms), "{label}: spec");
        let (o, ty, s) = rise_samples(spec, false);
        let q = |f: f32| quint(f);
        assert_close(&format!("{label} opacity"), &o, &[0.0, q(0.25), q(0.5), 1.0]);
        assert_close(&format!("{label} y"), &ty, &[y, y * (1.0 - q(0.25)), y * (1.0 - q(0.5)), 0.0]);
        assert_close(&format!("{label} scale"), &s, &[0.97, 0.97 + 0.03 * q(0.25), 0.97 + 0.03 * q(0.5), 1.0]);
        let (o, ty, s) = rise_samples(spec, true);
        assert_close(&format!("{label} opacity rm"), &o, &[0.0, q(0.25), q(0.5), 1.0]);
        assert_close(&format!("{label} y rm"), &ty, &[0.0; 4]);
        assert_close(&format!("{label} scale rm"), &s, &[1.0; 4]);
    }

    #[test]
    fn popovers_rise_from_the_top_right_corner_like_master() {
        expect_rise("popover align=right", Rising::popover(Origin::TopRight), Origin::TopRight, -4.0, 180);
        expect_rise("popover up", Rising::popover(Origin::BottomLeft), Origin::BottomLeft, 4.0, 180);
        expect_rise("popover left", Rising::popover(Origin::TopLeft), Origin::TopLeft, -4.0, 180);
        assert_eq!(Origin::TopRight.point(), point(1.0, 0.0));
        assert_eq!(Origin::BottomLeft.point(), point(0.0, 1.0));
    }

    /// The surfaces whose Svelte call sites differ from the default popover, by their `rise` arguments.
    #[test]
    fn each_rising_site_carries_its_svelte_numbers() {
        use crate::editor::toolbar::SELECTION_MENU;
        use crate::views::customize::providers::{MODEL_PICKER, THINKING_PICKER};
        use crate::views::customize::voice::VOICE_PICKER;
        use crate::views::thread_card::THREAD_MENU;
        expect_rise("thread menu", THREAD_MENU, Origin::TopRight, -4.0, 160);
        expect_rise("model picker", MODEL_PICKER, Origin::TopRight, -4.0, 160);
        expect_rise("voice picker", VOICE_PICKER, Origin::TopRight, -4.0, 180);
        expect_rise("thinking picker", THINKING_PICKER, Origin::TopRight, -4.0, 180);
        expect_rise("selection toolbar above", SELECTION_MENU, Origin::TopLeft, 0.0, 160);
        expect_rise("selection toolbar below", SELECTION_MENU.y(-4.0), Origin::TopLeft, -4.0, 160);
    }

    #[test]
    fn a_rising_surface_stays_built_through_its_exit() {
        let spec = Rising::popover(Origin::TopRight);
        let mut rig = Rig::new(false, move |open, window, cx| {
            let live = rising_live("probe", open, window, cx);
            let v = if live { presence(("probe", "presence"), open, spec.enter(), window, cx) } else { None };
            (live, v.map(|v| v.opacity))
        });
        assert_eq!(rig.frame(), (false, None), "closed builds nothing");
        rig.open.set(true);
        rig.frame();
        rig.at(180);
        rig.open.set(false);
        let (live, opacity) = rig.frame();
        assert!(live && opacity == Some(1.0), "the exit starts from fully shown: {live} {opacity:?}");
        let (live, opacity) = rig.at(70);
        assert!(live && close_to(opacity.expect("still mounted"), 1.0 - quint(0.5)), "half way out: {opacity:?}");
        assert_eq!(rig.at(70), (false, None), "gone when the 140ms exit ends");
    }

    fn close_to(a: f32, b: f32) -> bool {
        crate::motion::testkit::close(a, b)
    }
}

#[cfg(test)]
mod unfold_tests {
    use core::prelude::v1::test;

    use super::*;
    use crate::motion::testkit::{assert_close, Rig};
    use crate::motion::Ease;

    fn sample(ms: u32, reduced: bool, opening: bool) -> ([f32; 4], [f32; 4]) {
        let mut rig = Rig::new(reduced, move |open, window, cx| presence("probe", open, Enter::Unfold { ms }, window, cx));
        if !opening {
            rig.open.set(true);
            rig.frame();
            rig.at(ms as u64 + 10);
        }
        let height = rig.quartiles(opening, ms as u64, |v| v.map_or(0.0, |v| v.reveal));
        (height, [0.0; 4])
    }

    /// `unfold` in `transitions.ts`: height and opacity follow `quintOut`; the 200/260/160ms call sites of the unfolds.
    #[test]
    fn unfold_sites_open_and_fold_by_quint_out_and_are_instant_under_reduced_motion() {
        let q = |f: f32| Ease::QuintOut.sample(f);
        for ms in [160u32, 200, 260] {
            let (open, _) = sample(ms, false, true);
            assert_close(&format!("unfold {ms} open"), &open, &[0.0, q(0.25), q(0.5), 1.0]);
            let (shut, _) = sample(ms, false, false);
            assert_close(&format!("unfold {ms} fold"), &shut, &[1.0, 1.0 - q(0.25), 1.0 - q(0.5), 0.0]);
            let (rm, _) = sample(ms, true, true);
            assert_close(&format!("unfold {ms} rm"), &rm, &[1.0; 4]);
        }
    }

    #[test]
    fn an_unfolding_block_is_built_until_its_fold_ends() {
        let mut rig = Rig::new(false, move |open, window, cx| {
            let live = unfolding_live("probe", open, window, cx);
            let height = unfolding("probe", open, 200, div(), window, cx).is_some();
            (live, height)
        });
        assert_eq!(rig.frame(), (false, false));
        rig.open.set(true);
        assert_eq!(rig.frame(), (true, true));
        rig.at(210);
        rig.open.set(false);
        assert_eq!(rig.frame(), (true, true), "folding starts shown");
        assert_eq!(rig.at(100), (true, true), "half way");
        assert_eq!(rig.at(110), (false, false), "gone after 200ms");
    }
}
