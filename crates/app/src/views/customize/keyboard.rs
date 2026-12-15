//! Keyboard page (`KeyboardPage.svelte`, spec 4.21 & 8.1).
//!
//! Vim keybindings switch + 2-column reference card, and rebindable app shortcuts from `APP_ACTIONS`
//! with live chord capture, conflict detection, reset per-row, and reset all.
use crate::ui::KeyStop;
use duragon_core::model::Settings;
use gpui_kit::*;

use crate::state::keymap::{AppAction, Scope, APP_ACTIONS};
use crate::state::Models;
use crate::theme::{TextColor, Theme};
use crate::ui::{self, r};
use crate::verify::test_id::{TestId, TestIdExt};

use super::controls::{ghost_pill, group_head, section_head, switch_row};
use super::{CustomizeDialog, FollowTracker};

const VIM_MOTIONS: &[(&str, &str)] = &[
    ("h j k l", "Move"),
    ("w b e", "Word motions"),
    ("0 ^ $", "Line start / end"),
    ("gg / G", "Top / bottom"),
    ("i a I A o O", "Insert mode"),
    ("v", "Visual selection"),
    ("x dd dw D cc yy p", "Edit, yank, paste"),
    ("u / Ctrl R", "Undo / redo"),
];

const VIM_DURAGON: &[(&str, &str)] = &[
    ("/ n N", "Find in note"),
    ("gc", "Chat"),
    ("gs", "Settings"),
    ("gw", "Web"),
    ("gv", "Voice"),
    ("gm", "Reading mode"),
    ("za", "Just my words"),
    ("Esc", "Normal mode"),
];

pub fn render(
    s: &Settings,
    rebinding: Option<AppAction>,
    rebind_error: Option<&(AppAction, String)>,
    follow: &FollowTracker,
    t: &Theme,
    window: &mut Window,
    cx: &mut Context<CustomizeDialog>,
) -> AnyElement {
    let (action_info, has_any_override) = {
        let km = Models::get(cx).keymap.read(cx);
        let info: Vec<(AppAction, String, bool)> = APP_ACTIONS
            .iter()
            .map(|spec| (spec.action, km.label_for(spec.action), km.is_overridden(spec.action)))
            .collect();
        (info, km.has_any_override())
    };
    let me = cx.entity().downgrade();
    let mut editing_group = div().mt(r(18.)).flex().flex_col().child(switch_row(
        "kbd-vim-switch",
        "Vim keybindings",
        Some("Modal editing in the note (Normal, Insert, Visual) with quick shortcuts for chat, web, voice, and reading mode."),
        s.vim_mode,
        move |v, _, cx| {
            Models::cloned(cx)
                .settings
                .update(cx, |st, cx| st.update(|s| s.vim_mode = v, cx));
            if v {
                let _ = me.update(cx, |d, cx| d.follow_fold("kbd-vim-ref", cx));
            }
        },
        t,
        window,
        cx,
    ));

    if ui::unfolding_live("kbd-vim-ref", s.vim_mode, window, cx) {
        let render_col = |heading: &'static str, rows: &[(&'static str, &'static str)]| {
            let mut list = div().flex().flex_col().gap(r(7.));
            for &(keys, label) in rows {
                list = list.child(
                    div()
                        .flex()
                        .items_baseline()
                        .justify_between()
                        .gap(r(12.))
                        .text_size(r(12.5))
                        .line_height(relative(1.35))
                        .child(
                            div()
                                .flex_none()
                                .font_family(t.font.mono)
                                .text_size(r(12.))
                                .text_color(t.c.ink)
                                .child(keys),
                        )
                        .child(div().text_color(t.c.graphite).child(label)),
                );
            }
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .mb(r(10.))
                        .text_size(r(12.5))
                        .line_height(relative(1.3))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.c.faint)
                        .child(heading),
                )
                .child(list)
        };

        let reference = follow.track(
            "kbd-vim-ref",
            div()
                .mt(r(10.))
                .px(r(16.))
                .py(r(14.))
                .border_1()
                .border_color(t.c.rule)
                .rounded(r(12.))
                .bg(t.c.shelf)
                .flex()
                .gap(r(20.))
                .child(render_col("Motions & edits", VIM_MOTIONS))
                .child(render_col("Duragon in Normal mode", VIM_DURAGON)),
        );
        editing_group = editing_group.children(ui::unfolding("kbd-vim-ref", s.vim_mode, 200, reference, window, cx));
    }

    let editing_section = div()
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(r(16.))
                .line_height(relative(1.3))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.c.ink)
                .child("Editing"),
        )
        .child(editing_group);

    let mut shortcuts = div()
        .mt(r(34.))
        .flex()
        .flex_col()
        .child(section_head("Shortcuts", "Click Rebind, then press a new shortcut. Escape cancels.", t));

    for (scope, heading) in [(Scope::Navigation, "Navigation"), (Scope::Note, "Note")] {
        let mut list = div()
            .border_1()
            .border_color(t.c.rule)
            .rounded(r(12.))
            .flex()
            .flex_col();

        for (i, spec) in APP_ACTIONS.iter().filter(|a| a.scope == scope).enumerate() {
            let action = spec.action;
            let capturing = rebinding == Some(action);
            let (_, label_str, overridden) = action_info
                .iter()
                .find(|(a, _, _)| *a == action)
                .cloned()
                .unwrap_or_else(|| (action, String::new(), false));
            let pill_text = if capturing {
                "Press keys…".to_string()
            } else {
                label_str
            };

            let mut controls = div().flex().items_center().gap(r(10.)).flex_none().child(
                div()
                    .px(r(8.))
                    .py(r(3.))
                    .border_1()
                    .border_color(if capturing { t.c.ink } else { t.c.rule })
                    .rounded(r(6.))
                    .bg(t.c.shelf)
                    .text_size(r(12.5))
                    .line_height(relative(1.3))
                    .text_color(t.c.ink)
                    .child(pill_text),
            );

            if capturing {
                controls = controls.child(
                    div()
                        .id(SharedString::from(format!("kbd-cancel-{}", action.id())))
                        .px(r(2.))
                        .py(r(4.))
                        .text_size(r(12.5))
                        .text_color(t.c.graphite)
                        .cursor(crate::cursors::hand())
                        .button_stop(t).on_click(cx.listener(|this, _, _, cx| this.cancel_rebind(cx)))
                        .child("Cancel"),
                );
            } else {
                controls = controls.child(
                    div()
                        .test_id(TestId::KeyboardRebind(action.id().into()))
                        .px(r(2.))
                        .py(r(4.))
                        .text_size(r(12.5))
                        .text_color(t.c.graphite)
                        .cursor(crate::cursors::hand())
                        .button_stop(t).on_click(cx.listener(move |this, _, window, cx| this.begin_rebind(action, window, cx)))
                        .child("Rebind"),
                );
                if overridden {
                    controls = controls.child(
                        div()
                            .test_id(TestId::KeyboardReset(action.id().into()))
                            .px(r(2.))
                            .py(r(4.))
                            .text_size(r(12.5))
                            .text_color(t.c.faint)
                            .cursor(crate::cursors::hand())
                            .button_stop(t).on_click(cx.listener(move |this, _, _, cx| this.reset_binding(action, cx)))
                            .child("Reset"),
                    );
                }
            }

            let mut row_wrap = div().flex().flex_col();
            if i > 0 {
                row_wrap = row_wrap.border_t_1().border_color(t.c.rule);
            }
            if capturing {
                row_wrap = row_wrap.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            }
            row_wrap = row_wrap.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(r(16.))
                    .min_h(r(44.))
                    .px(r(16.))
                    .py(r(8.))
                    .child(
                        div()
                            .text_size(r(13.5))
                            .line_height(relative(1.3))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.c.ink)
                            .child(spec.label),
                    )
                    .child(controls),
            );
            let err_id = SharedString::from(format!("kbd-row-error-{action:?}"));
            let shown = rebind_error.filter(|(a, _)| *a == action).map(|(_, m)| m.clone());
            let last = window.use_keyed_state(err_id.clone(), cx, |_, _| String::new());
            if let Some(m) = &shown {
                if last.read(cx) != m {
                    last.update(cx, |l, _| l.clone_from(m));
                }
            }
            if ui::unfolding_live(err_id.clone(), shown.is_some(), window, cx) {
                let msg = last.read(cx).clone();
                let line = div().px(r(16.)).pb(r(10.)).text_size(r(12.5)).line_height(relative(1.35)).text_color(t.c.text(TextColor::Red)).child(msg);
                row_wrap = row_wrap.children(ui::unfolding(err_id, shown.is_some(), 160, line, window, cx));
            }
            list = list.child(row_wrap);
        }

        shortcuts = shortcuts.child(div().mt(r(18.)).flex().flex_col().child(group_head(heading, t)).child(list));
    }

    let footer = div()
        .mt(r(14.))
        .flex()
        .items_center()
        .justify_between()
        .gap(r(16.))
        .child(
            div()
                .text_size(r(12.5))
                .line_height(relative(1.35))
                .text_color(t.c.faint)
                .child("Stored on this device. Overrides only."),
        )
        .child(ghost_pill(
            TestId::KeyboardResetAll.element_id(),
            "Reset all",
            !has_any_override,
            cx.listener(|this, _, _, cx| this.reset_all_bindings(cx)),
            t,
            window,
            cx,
        ));

    shortcuts = shortcuts.child(footer);

    div().flex().flex_col().child(editing_section).child(shortcuts).into_any_element()
}
