//! Code block tools strip (`src/lib/editor/codeblock.ts`, `editor.css:79-103`, spec 7.6):
//! Language selector popover (Auto + all 37 `COMMON_LANGUAGES` + custom alias) and Copy code
//! button with brief `"Copied"` checkmark feedback (1200ms).
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use duragon_editor::Pos;
use gpui_kit::*;

use crate::motion::{tokens, transition_visual, Motion, Ease, Visual, VisualExt};
use crate::theme::{with_alpha, Theme};
use crate::ui::{icon_with_stroke, r, shadows, Icon, Stroke};

use super::code::LANGUAGES;
use super::view::NoteEditor;

pub const COPIED_FEEDBACK_MS: u64 = 1200;

/// Transient UI state for code block tools owned by `NoteEditor`.
#[derive(Default)]
pub struct CodeToolsState {
    /// Leaf key of the code block whose language picker popover is currently open.
    pub open_picker: Option<u64>,
    /// Leaf key of the code block currently hovered.
    pub hovered_block: Option<u64>,
    /// Leaf keys currently showing the brief `"Copied"` checkmark.
    pub copied: HashSet<u64>,
    pub picker_scroll: ScrollHandle,
}

impl CodeToolsState {
    pub fn close_picker(&mut self) -> bool {
        self.open_picker.take().is_some()
    }
}

/// All 37 language options (matching `COMMON_LANGUAGES`) plus `"Auto"` (`None`) and any custom alias.
pub fn language_options(current: Option<&str>) -> Vec<(String, Option<Arc<str>>)> {
    let mut out = Vec::with_capacity(LANGUAGES.len() + 2);
    out.push(("Auto".to_string(), None));
    if let Some(lang) = current {
        if !lang.is_empty() && !LANGUAGES.iter().any(|(name, _, _)| *name == lang) {
            out.push((lang.to_string(), Some(Arc::from(lang))));
        }
    }
    for (name, _, _) in LANGUAGES {
        out.push(((*name).to_string(), Some(Arc::from(*name))));
    }
    out
}

/// Renders the top-right tools strip (language selector + copy button) for one code block.
#[allow(clippy::too_many_arguments)]
pub fn render_code_tools(
    leaf_key: u64,
    block_pos: Pos,
    language: Option<Arc<str>>,
    raw_code: Arc<str>,
    tools: &CodeToolsState,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<NoteEditor>,
) -> AnyElement {
    let picker_open = tools.open_picker == Some(leaf_key);
    let visible = picker_open || tools.hovered_block == Some(leaf_key);
    let is_copied = tools.copied.contains(&leaf_key);

    let lang_label = language.as_deref().filter(|s| !s.is_empty()).unwrap_or("Auto").to_string();
    let ui_m = crate::motion::tokens::UI;
    let lang_id = ElementId::from(("code-lang", leaf_key));
    let copy_id = ElementId::from(("code-copy", leaf_key));
    let (lang_hot, lang_hover) = crate::ui::hot(&lang_id, window, cx);
    let (copy_hot, copy_hover) = crate::ui::hot(&copy_id, window, cx);
    let lang_ink = lang_hot.color("fg", if picker_open { t.c.ink } else { t.c.faint }, t.c.ink, ui_m, window, cx);
    let copy_ink = copy_hot.color("fg", if is_copied { t.c.ink } else { t.c.faint }, t.c.ink, ui_m, window, cx);
    let strip_opacity = crate::ui::fade(ElementId::from(("code-tools-opacity", leaf_key)), if visible { 1.0 } else { 0.0 }, ui_m, window, cx);

    let lang_btn = div()
        .id(lang_id)
        .px(px(4.))
        .py(px(2.))
        .rounded(px(6.))
        .text_size(px(12.))
        .line_height(relative(1.3))
        .text_color(lang_ink)
        .cursor(crate::cursors::hand())
        .on_hover(lang_hover)
        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.toggle_code_lang_picker(leaf_key, cx);
        }))
        .child(lang_label);

    let copy_id_ref = copy_id.clone();
    let copy_btn = div()
        .id(copy_id)
        .w(px(22.))
        .h(px(22.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .cursor(crate::cursors::hand())
        .text_color(copy_ink)
        .on_hover(copy_hover)
        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.copy_code_block(leaf_key, raw_code.clone(), cx);
        }))
        .child(copy_icon_layer(copy_id_ref.clone(), "copy", Icon::Copy, !is_copied, copy_ink, window, cx))
        .child(copy_icon_layer(copy_id_ref, "check", Icon::Check, is_copied, copy_ink, window, cx));

    let mut strip = div()
        .id(("code-tools", leaf_key))
        .absolute()
        .top(px(6.))
        .right(px(8.))
        .flex()
        .items_center()
        .gap(px(2.))
        .opacity(strip_opacity)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(lang_btn)
        .child(copy_btn);

    if picker_open {
        let options = language_options(language.as_deref());
        let mut rows = Vec::with_capacity(options.len());
        for (idx, (label, val)) in options.into_iter().enumerate() {
            let selected = val.as_deref() == language.as_deref().filter(|s| !s.is_empty());
            let next_val = val.clone();
            let opt_id = ElementId::from(("code-lang-opt", leaf_key.wrapping_mul(64).wrapping_add(idx as u64)));
            let (opt_hot, opt_hover) = crate::ui::hot(&opt_id, window, cx);
            let opt_bg = opt_hot.color("bg", with_alpha(t.c.shelf, 0.0), t.c.shelf, tokens::UI_FAST, window, cx);
            rows.push(
                div()
                    .id(opt_id)
                    .w_full()
                    .min_h(r(32.))
                    .px(r(10.))
                    .py(r(6.))
                    .rounded(r(7.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(r(14.))
                    .line_height(relative(1.3))
                    .text_color(t.c.ink)
                    .cursor(crate::cursors::hand())
                    .bg(opt_bg)
                    .on_hover(opt_hover)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.set_code_block_language(block_pos, next_val.clone(), cx);
                    }))
                    .child(label)
                    .children(selected.then(|| icon_with_stroke(Icon::Check, r(15.), Stroke::W15).text_color(t.c.graphite)))
                    .into_any_element(),
            );
        }
        let list = div()
            .id(("code-lang-list", leaf_key))
            .max_h(px(212.))
            .overflow_y_scroll()
            .track_scroll(&tools.picker_scroll)
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .children(rows);
        strip = strip.child(
            deferred(
                div()
                    .id(("code-lang-popover", leaf_key))
                    .absolute()
                    .top(px(26.))
                    .right_0()
                    .w(r(170.))
                    .max_h(px(220.))
                    .overflow_hidden()
                    .p(r(4.))
                    .rounded(r(10.))
                    .bg(t.c.paper)
                    .border(t.size.border_thickness)
                    .border_color(t.c.rule)
                    .shadow(shadows(&t.shadow.lift))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(list),
            )
            .with_priority(35),
        );
    }

    strip.into_any_element()
}

/// Spawns the 1200ms reset timer for the `"Copied"` checkmark feedback.
pub fn schedule_copied_clear(leaf_key: u64, cx: &mut Context<NoteEditor>) {
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(Duration::from_millis(COPIED_FEEDBACK_MS)).await;
        let _ = this.update(cx, |ed, cx| {
            ed.clear_code_copied(leaf_key, cx);
        });
    })
    .detach();
}

const COPY_SWAP: Motion = Motion::new(150, Ease::Step);

fn copy_icon_layer(
    id: ElementId,
    part: &'static str,
    ico: Icon,
    shown: bool,
    ink: Rgba,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let target = if shown { Visual::SHOWN } else { Visual::SHOWN.with_opacity(0.0).with_scale(0.9) };
    let v = transition_visual((id.clone(), part), target, COPY_SWAP, window, cx);
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(icon_with_stroke(ico, r(13.), Stroke::W18).text_color(ink).visual((id, part), v))
        .into_any_element()
}
