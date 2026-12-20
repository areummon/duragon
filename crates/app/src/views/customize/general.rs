//! General page.
use duragon_core::model::{DeleteMode, QuestionPlacement, ReadingMode, ReadingPace, Settings};
use gpui_kit::*;

use crate::state::Models;
use crate::theme::Theme;
use crate::ui::r;

use super::controls::{choice_card, group_head, placement_preview, section_head, switch_row, PlacementKind};

pub fn render(s: &Settings, t: &Theme, window: &mut Window, cx: &mut App) -> AnyElement {
    let reading_mode = div()
        .mt(r(22.))
        .flex()
        .flex_col()
        .child(group_head("New notes start in", t))
        .child(
            div()
                .flex()
                .gap(r(10.))
                .child(choice_card(
                    "gen-mode-thinks",
                    s.new_note_mode == ReadingMode::Thinks,
                    "Thinks with you",
                    Some("Reads along and speaks up when something’s worth a second look."),
                    None,
                    None,
                    |_, _, cx| {
                        Models::cloned(cx)
                            .settings
                            .update(cx, |st, cx| st.update(|v| v.new_note_mode = ReadingMode::Thinks, cx));
                    },
                    t,
                    window,
                    cx,
                ))
                .child(choice_card(
                    "gen-mode-asks",
                    s.new_note_mode == ReadingMode::Asks,
                    "When you ask",
                    Some("Quiet until you say its name, select words, or open the chat."),
                    None,
                    None,
                    |_, _, cx| {
                        Models::cloned(cx)
                            .settings
                            .update(cx, |st, cx| st.update(|v| v.new_note_mode = ReadingMode::Asks, cx));
                    },
                    t,
                    window,
                    cx,
                )),
        )
        .child(
            div()
                .mt(r(8.))
                .text_size(r(13.))
                .line_height(relative(1.4))
                .text_color(t.c.faint)
                .child("Change any note on its own, from the row above its title."),
        );

    let reading_pace = div()
        .mt(r(22.))
        .flex()
        .flex_col()
        .child(group_head("Reading pace", t))
        .child(
            div()
                .flex()
                .gap(r(10.))
                .child(choice_card(
                    "gen-pace-regular",
                    s.reading_pace == ReadingPace::Regular,
                    "Regular",
                    Some("Reads a moment after you stop typing."),
                    None,
                    None,
                    |_, _, cx| {
                        Models::cloned(cx)
                            .settings
                            .update(cx, |st, cx| st.update(|v| v.reading_pace = ReadingPace::Regular, cx));
                    },
                    t,
                    window,
                    cx,
                ))
                .child(choice_card(
                    "gen-pace-slow",
                    s.reading_pace == ReadingPace::Slow,
                    "Slow",
                    Some("Waits about twice as long, for when you pause mid-thought."),
                    None,
                    None,
                    |_, _, cx| {
                        Models::cloned(cx)
                            .settings
                            .update(cx, |st, cx| st.update(|v| v.reading_pace = ReadingPace::Slow, cx));
                    },
                    t,
                    window,
                    cx,
                )),
        );

    let placement = div()
        .mt(r(22.))
        .flex()
        .flex_col()
        .child(group_head("Where questions appear", t))
        .child(
            div()
                .flex()
                .gap(r(10.))
                .child(choice_card(
                    "gen-place-both",
                    s.question_placement == QuestionPlacement::Both,
                    "Both margins",
                    Some("Your words in the middle, questions on either side."),
                    Some(placement_preview(PlacementKind::Both, t)),
                    None,
                    |_, _, cx| {
                        Models::cloned(cx)
                            .settings
                            .update(cx, |st, cx| st.update(|v| v.question_placement = QuestionPlacement::Both, cx));
                    },
                    t,
                    window,
                    cx,
                ))
                .child(choice_card(
                    "gen-place-right",
                    s.question_placement == QuestionPlacement::Right,
                    "Right margin",
                    Some("Every question in one column on the right."),
                    Some(placement_preview(PlacementKind::Right, t)),
                    None,
                    |_, _, cx| {
                        Models::cloned(cx)
                            .settings
                            .update(cx, |st, cx| st.update(|v| v.question_placement = QuestionPlacement::Right, cx));
                    },
                    t,
                    window,
                    cx,
                ))
                .child(choice_card(
                    "gen-place-marks",
                    s.question_placement == QuestionPlacement::Marks,
                    "Marks only",
                    Some("A small mark after the passage. Open it to read."),
                    Some(placement_preview(PlacementKind::Marks, t)),
                    None,
                    |_, _, cx| {
                        Models::cloned(cx)
                            .settings
                            .update(cx, |st, cx| st.update(|v| v.question_placement = QuestionPlacement::Marks, cx));
                    },
                    t,
                    window,
                    cx,
                )),
        );

    let switches = div()
        .flex()
        .flex_col()
        .child(div().mt(r(22.)).child(switch_row(
            "gen-web-new",
            "Web search in new notes",
            Some("Lets Duragon look things up, and shows where it looked."),
            s.web_in_new_notes,
            |v, _, cx| {
                Models::cloned(cx)
                    .settings
                    .update(cx, |st, cx| st.update(|s| s.web_in_new_notes = v, cx));
            },
            t,
            window,
            cx,
        )))
        .child(div().mt(r(22.)).child(switch_row(
            "gen-search-notes",
            "Search my other notes in chat",
            Some("In the side chat, Duragon can look through your other notes when it helps, and says which one it used. The notes it opens go to the model you picked for Chat, like the note you’re in."),
            s.search_my_notes,
            |v, _, cx| {
                Models::cloned(cx)
                    .settings
                    .update(cx, |st, cx| st.update(|s| s.search_my_notes = v, cx));
            },
            t,
            window,
            cx,
        )))
        .child(div().mt(r(22.)).child(switch_row(
            "gen-show-images",
            "Show images to AI",
            Some("Models that can see get the images in your notes. Others read only the image\u{2019}s description. Duragon can\u{2019}t hide emails or keys inside an image."),
            s.show_images_to_ai,
            |v, _, cx| {
                Models::cloned(cx)
                    .settings
                    .update(cx, |st, cx| st.update(|s| s.show_images_to_ai = v, cx));
            },
            t,
            window,
            cx,
        )))
        .child(div().mt(r(22.)).child(switch_row(
            "gen-explain-symbols",
            "Explain symbols in formulas",
            Some("Point at a symbol in a formula Duragon writes to see what it stands for. Click it to ask for more."),
            s.explain_symbols,
            |v, _, cx| {
                Models::cloned(cx)
                    .settings
                    .update(cx, |st, cx| st.update(|s| s.explain_symbols = v, cx));
            },
            t,
            window,
            cx,
        )));

    let deleted = div()
        .mt(r(34.))
        .flex()
        .flex_col()
        .child(section_head("Notes", "What happens to the notes you delete.", t))
        .child(
            div()
                .mt(r(22.))
                .flex()
                .flex_col()
                .child(group_head("Deleted notes", t))
                .child(
                    div()
                        .flex()
                        .gap(r(10.))
                        .child(choice_card(
                            "gen-del-duragon",
                            s.deleted_notes == DeleteMode::Duragon,
                            "Duragon’s trash",
                            Some("Kept in .trash until you empty it."),
                            None,
                            None,
                            |_, _, cx| {
                                Models::cloned(cx)
                                    .settings
                                    .update(cx, |st, cx| st.update(|v| v.deleted_notes = DeleteMode::Duragon, cx));
                            },
                            t,
                            window,
                            cx,
                        ))
                        .child(choice_card(
                            "gen-del-system",
                            s.deleted_notes == DeleteMode::System,
                            "System trash",
                            Some("Moved to your computer’s trash. Restore it there, and it shows in Duragon’s Trash."),
                            None,
                            None,
                            |_, _, cx| {
                                Models::cloned(cx)
                                    .settings
                                    .update(cx, |st, cx| st.update(|v| v.deleted_notes = DeleteMode::System, cx));
                            },
                            t,
                            window,
                            cx,
                        ))
                        .child(choice_card(
                            "gen-del-perm",
                            s.deleted_notes == DeleteMode::Permanent,
                            "Delete for good",
                            Some("Asks first. Nothing is kept."),
                            None,
                            None,
                            |_, _, cx| {
                                Models::cloned(cx)
                                    .settings
                                    .update(cx, |st, cx| st.update(|v| v.deleted_notes = DeleteMode::Permanent, cx));
                            },
                            t,
                            window,
                            cx,
                        )),
                ),
        );

    div()
        .flex()
        .flex_col()
        .child(section_head("Reading", "When Duragon reads along, and where its thoughts go.", t))
        .child(reading_mode)
        .child(reading_pace)
        .child(placement)
        .child(switches)
        .child(deleted)
        .into_any_element()
}
