//! Help page (`HelpPage.svelte`, spec 4.21).
//!
//! Shortcut labels are derived directly from `Keymap` + `APP_ACTIONS` + `KEYMAP` (no hand-synced list).
use gpui_kit::*;

use crate::state::{AppAction, Keymap};
use crate::theme::Theme;
use crate::ui::r;

pub fn render(keymap: &Keymap, t: &Theme) -> AnyElement {
    let rows: Vec<(String, &'static str)> = vec![
        (keymap.label_for(AppAction::FindNote), "Find a note, or name a new one"),
        (keymap.label_for(AppAction::FindInNote), "Find in this note"),
        (keymap.label_for(AppAction::NewNote), "New note"),
        ("/".into(), "Commands: headings, lists, quote, code block, divider"),
        ("---".into(), "A divider"),
        ("```".into(), "A code block. ``` and Enter on its last line closes it"),
        ("Esc".into(), "Close the menu, panel or dialog on top"),
        ("Tab".into(), "Move to the next control, or indent in a list or code"),
        ("Shift Tab".into(), "Move back, or outdent"),
        (keymap.label_for(AppAction::ToggleChat), "Open the chat"),
        (keymap.label_for(AppAction::OpenCustomize), "Customize"),
        (keymap.label_for(AppAction::CopyNote), "Copy this note"),
        (keymap.label_for(AppAction::ExportNote), "Export this note"),
        (keymap.label_for(AppAction::JustMyWords), "Just my words"),
        ("Alt".into(), "Hold to talk. Tap twice for hands-free"),
        (keymap.label_for(AppAction::RiddleSelection), "With words selected: ask Duragon about them"),
    ];

    let mut dl = div().flex().flex_col();
    for (i, (key, what)) in rows.into_iter().enumerate() {
        let mut row = div()
            .flex()
            .items_baseline()
            .gap(r(16.))
            .py(r(9.))
            .text_size(r(13.5))
            .line_height(relative(1.4));
        if i > 0 {
            row = row.border_t_1().border_color(t.c.rule);
        }
        row = row
            .child(div().w(r(110.)).flex_none().text_color(t.c.ink).child(key))
            .child(div().flex_1().min_w_0().text_color(t.c.graphite).child(what));
        dl = dl.child(row);
    }

    div()
        .flex()
        .flex_col()
        .child(
            div()
                .max_w(r(480.))
                .text_size(r(14.))
                .line_height(relative(1.55))
                .text_color(t.c.graphite)
                .child("Write in the note. Duragon reads along and asks in the margin. Start a line with its name and it answers right under it. Select words to ask about them, or open the chat to talk about the whole note."),
        )
        .child(div().mt(r(28.)).mb(r(10.)).text_size(r(13.)).text_color(t.c.faint).child("Shortcuts"))
        .child(dl)
        .child(div().mt(r(28.)).mb(r(10.)).text_size(r(13.)).text_color(t.c.faint).child("Your notes"))
        .child(
            div()
                .max_w(r(480.))
                .text_size(r(14.))
                .line_height(relative(1.55))
                .text_color(t.c.graphite)
                .child("Your notes are kept on this computer, in ~/.local/share/dev.duragon.app/duragon.db. Duragon’s trash is the folder .trash beside it. What Duragon reads goes to the model you picked for the job. That is Claude, through your installed claude command, unless you chose another in Customize."),
        )
        .child(
            div()
                .mt(r(10.))
                .max_w(r(480.))
                .text_size(r(14.))
                .line_height(relative(1.55))
                .text_color(t.c.graphite)
                .child("Duragon has no telemetry, and asks the tools it runs to turn theirs off. Email addresses and common kinds of API key in what it sends are masked. A key goes only to its own provider, to sign you in. A tool that uses your own account, such as claude, still tells its maker whose account it is, and Claude Code also tells the model that account’s email. A model on your own computer tells no one. Voice runs fully offline once its models are installed."),
        )
        .into_any_element()
}
