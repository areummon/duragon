//! Vim mode status pill (`src/App.svelte:78-92,110-147`, spec 4.1).
//!
//! Renders at fixed bottom-left (`left 24, bottom 20`, z 5) when `settings.vim_mode` is enabled,
//! showing `NORMAL`, `INSERT` (colored `graphite`), or `VISUAL`, plus any pending key in monospace
//! `faint`. Fades to opacity 0 (150ms `ease-ui`) while an overlay is open.
use duragon_editor::vim::{Pending, VimMode};
use gpui_kit::*;

use crate::motion::{tokens, transition_visual, Visual};
use crate::theme::Theme;
use crate::verify::test_id::{TestId, TestIdExt};

pub fn render_vim_pill(
    mode: VimMode,
    pending: Pending,
    overlay_open: bool,
    t: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let vim_op = transition_visual(
        "vim-pill-op",
        Visual::SHOWN.with_opacity(if overlay_open { 0.0 } else { 1.0 }),
        tokens::UI,
        window,
        cx,
    )
    .opacity;

    let text_color = if mode == VimMode::Insert { t.c.graphite } else { t.c.ink };

    let mut pill = div()
        .test_id(TestId::VimPill)
        .absolute()
        .left(px(24.))
        .bottom(px(20.))
        .px(px(9.))
        .py(px(4.))
        .rounded_full()
        .border_1()
        .border_color(t.c.rule)
        .bg(t.c.shelf)
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .line_height(relative(1.3))
        .letter_spacing(px(11.5 * 0.04))
        .text_color(text_color)
        .opacity(vim_op)
        .flex()
        .items_center()
        .gap(px(6.))
        .child(mode.label());

    if let Some(p) = pending.label() {
        pill = pill.child(
            div()
                .font_family(t.font.mono)
                .letter_spacing(px(0.))
                .text_color(t.c.faint)
                .child(p),
        );
    }

    pill.into_any_element()
}
