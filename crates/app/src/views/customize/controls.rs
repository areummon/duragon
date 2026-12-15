//! Shared controls for Customize pages (`Choice.svelte`, `SwitchRow.svelte`, `PlacementPreview.svelte`).
use crate::ui::KeyStop;
use gpui_kit::*;

use crate::motion::tokens;
use crate::theme::{with_alpha, Theme};
use crate::ui::{self, r};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PlacementKind {
    Both,
    Right,
    Marks,
}

/// Renders the 160x96 placement preview diagram in the active theme's `shelf`, `faint`, and `ink`.
pub fn placement_preview(kind: PlacementKind, t: &Theme) -> AnyElement {
    let shelf = t.c.shelf;
    let line_col = with_alpha(t.c.faint, 0.8);
    let faint = t.c.faint;
    let ink = t.c.ink;

    div()
        .w_full()
        .h(r(96.))
        .mb(r(8.))
        .rounded(r(7.))
        .bg(shelf)
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let sx = f32::from(bounds.size.width) / 160.0;
                    let sy = f32::from(bounds.size.height) / 96.0;
                    let ox = f32::from(bounds.origin.x);
                    let oy = f32::from(bounds.origin.y);

                    let hbar = |window: &mut Window, x: f32, y: f32, w: f32, col: Rgba| {
                        let h = (2.4 * sy).max(1.5);
                        let b = Bounds::new(
                            point(px(ox + x * sx), px(oy + y * sy - h * 0.5)),
                            size(px(w * sx), px(h)),
                        );
                        window.paint_quad(fill(b, Hsla::from(col)).corner_radii(px(h * 0.5)));
                    };

                    match kind {
                        PlacementKind::Both => {
                            for (x, y, w) in [(62., 18., 26.), (62., 31., 38.), (62., 40., 34.), (62., 56., 30.), (62., 65., 36.), (62., 74., 22.)] {
                                hbar(window, x, y, w, line_col);
                            }
                            for (x, y, w) in [(22., 54., 26.), (26., 62., 18.), (100., 28., 28.), (100., 36., 20.)] {
                                hbar(window, x, y, w, ink);
                            }
                            // Subtle tether ticks
                            let b1 = Bounds::new(point(px(ox + 50. * sx), px(oy + 54. * sy)), size(px(10. * sx), px(1.0)));
                            let b2 = Bounds::new(point(px(ox + 91. * sx), px(oy + 33. * sy)), size(px(10. * sx), px(1.0)));
                            window.paint_quad(fill(b1, Hsla::from(faint)));
                            window.paint_quad(fill(b2, Hsla::from(faint)));
                        }
                        PlacementKind::Right => {
                            for (x, y, w) in [(26., 18., 26.), (26., 31., 38.), (26., 40., 34.), (26., 56., 30.), (26., 65., 36.), (26., 74., 22.)] {
                                hbar(window, x, y, w, line_col);
                            }
                            for (x, y, w) in [(96., 30., 34.), (96., 38., 26.), (96., 58., 34.), (96., 66., 22.)] {
                                hbar(window, x, y, w, ink);
                            }
                            let b1 = Bounds::new(point(px(ox + 66. * sx), px(oy + 33. * sy)), size(px(22. * sx), px(1.0)));
                            let b2 = Bounds::new(point(px(ox + 60. * sx), px(oy + 60. * sy)), size(px(28. * sx), px(1.0)));
                            window.paint_quad(fill(b1, Hsla::from(faint)));
                            window.paint_quad(fill(b2, Hsla::from(faint)));
                        }
                        PlacementKind::Marks => {
                            for (x, y, w) in [(40., 18., 26.), (40., 34., 70.), (40., 78., 58.)] {
                                hbar(window, x, y, w, line_col);
                            }
                            // Mark ring at (118, 34) r=3.2
                            let d = 6.4 * sx;
                            let ring = Bounds::new(
                                point(px(ox + 118. * sx - d * 0.5), px(oy + 34. * sy - d * 0.5)),
                                size(px(d), px(d)),
                            );
                            window.paint_quad(
                                outline(ring, Hsla::from(ink), BorderStyle::Solid)
                                    .corner_radii(px(d * 0.5)),
                            );
                            // Card outline rect (36, 44, 88x24, rx 6)
                            let card = Bounds::new(
                                point(px(ox + 36. * sx), px(oy + 44. * sy)),
                                size(px(88. * sx), px(24. * sy)),
                            );
                            window.paint_quad(
                                outline(card, Hsla::from(faint), BorderStyle::Solid)
                                    .corner_radii(px(6. * sx)),
                            );
                            hbar(window, 44., 54., 50., ink);
                            hbar(window, 44., 61., 28., ink);
                        }
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

/// Radio choice card (`Choice.svelte`): padding 12, border `rule` → selected `ink`, hover `faint`, radius 12.
#[allow(clippy::too_many_arguments)]
pub fn choice_card(
    id: impl Into<ElementId>,
    selected: bool,
    title: impl Into<SharedString>,
    desc: Option<&'static str>,
    preview: Option<AnyElement>,
    extra: Option<AnyElement>,
    on_pick: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    t: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id: ElementId = id.into();
    let (hovered, on_hover) = ui::hover(&id, window, cx);
    let border_target = if selected {
        t.c.ink
    } else if hovered {
        t.c.faint
    } else {
        t.c.rule
    };
    let border = ui::color((id.clone(), "border"), border_target, tokens::UI, window, cx);

    let mut card = div()
        .id(id)
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .items_start()
        .gap(r(4.))
        .p(r(12.))
        .border_1()
        .border_color(border)
        .rounded(r(12.))
        .text_color(t.c.ink)
        .cursor(crate::cursors::hand())
        .on_hover(on_hover)
        .button_stop(t).on_click(on_pick);

    if let Some(p) = preview {
        card = card.child(p);
    }
    card = card.child(
        div()
            .text_size(r(13.5))
            .line_height(relative(1.3))
            .font_weight(FontWeight::MEDIUM)
            .child(title.into()),
    );
    if let Some(d) = desc {
        card = card.child(div().text_size(r(13.)).line_height(relative(1.4)).text_color(t.c.faint).child(d));
    }
    if let Some(e) = extra {
        card = card.child(e);
    }
    card
}

/// Bordered switch row (`SwitchRow.svelte`): padding 14 16, border `rule`, radius 12.
#[allow(clippy::too_many_arguments)]
pub fn switch_row(
    id: impl Into<ElementId>,
    title: &'static str,
    desc: Option<&'static str>,
    on: bool,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
    t: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let id: ElementId = id.into();
    let mut text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(r(13.5))
                .line_height(relative(1.3))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.c.ink)
                .child(title),
        );
    if let Some(d) = desc {
        text = text.child(div().mt(r(3.)).text_size(r(13.)).line_height(relative(1.4)).text_color(t.c.faint).child(d));
    }
    let sw = ui::switch((id, "switch"), on, window, cx)
        .button_stop(t).on_click(move |_, window, cx| {
            on_toggle(!on, window, cx);
        });

    div()
        .flex()
        .items_center()
        .gap(r(20.))
        .px(r(16.))
        .py(r(14.))
        .border_1()
        .border_color(t.c.rule)
        .rounded(r(12.))
        .child(text)
        .child(sw)
}

pub fn section_head(title: &'static str, sub: &'static str, t: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(r(16.))
                .line_height(relative(1.3))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.c.ink)
                .child(title),
        )
        .child(
            div()
                .mt(r(3.))
                .text_size(r(13.5))
                .line_height(relative(1.45))
                .text_color(t.c.faint)
                .child(sub),
        )
}

pub fn group_head(title: &'static str, t: &Theme) -> Div {
    div()
        .mb(r(10.))
        .text_size(r(13.5))
        .line_height(relative(1.3))
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.c.ink)
        .child(title)
}

/// Ghost pill button (height 30, border `rule`, rounded-full, 13px).
pub fn ghost_pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    t: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id: ElementId = id.into();
    let (hovered, on_hover) = ui::hover(&id, window, cx);
    let border = if !disabled && hovered { t.c.faint } else { t.c.rule };
    let mut btn = div()
        .id(id.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(r(30.))
        .px(r(14.))
        .rounded_full()
        .border_1()
        .border_color(border)
        .bg(with_alpha(t.c.paper, 0.0))
        .text_size(r(13.))
        .line_height(relative(1.0))
        .text_color(t.c.ink)
        .child(label.into());
    if disabled {
        return btn.opacity(0.4).into_any_element();
    }
    btn = btn.cursor(crate::cursors::hand()).on_hover(on_hover).button_stop(t).on_click(on_click);
    ui::pressable(&id, 0.97, tokens::PRESS, btn, window, cx)
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;
    use crate::motion::testkit::{row_extent, Scene};
    use crate::theme::theme;

    fn pill(reduced: bool) -> Vec<u32> {
        let mut scene = Scene::new(reduced, 240., 80., |window, cx| {
            let t = theme(cx);
            div().p(px(20.)).flex().child(ghost_pill("probe-ghost", "Reset all", false, |_, _, _| {}, &t, window, cx)).into_any_element()
        });
        let widths = |s: &mut Scene, ms| {
            let (lo, hi) = row_extent(&s.shot(ms), 70);
            hi - lo
        };
        let rest = widths(&mut scene, 0);
        scene.mouse(60., 35., true);
        let down = [widths(&mut scene, 80), widths(&mut scene, 80)];
        vec![rest, down[0], down[1]]
    }

    /// `ui.css` `.ghost:active`: 0.97 over 160ms, removed under reduced motion (`KeyboardPage`, `Appearance`, `ProvidersPanel`, `WebSearchPanel`).
    #[test]
    fn the_ghost_pill_presses_to_97_percent_and_not_under_reduced_motion() {
        let w = pill(false);
        let rest = w[0] as f32;
        assert!(w[1] < w[0] && (w[2] as f32 - rest * 0.97).abs() <= 2.0, "pressed widths {w:?}");
        assert!(pill(true).iter().all(|x| *x == w[0]), "reduced motion keeps the width");
    }
}
