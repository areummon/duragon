//! Tiptap + Duragon editor keymap table and pure action dispatch (design 3.2, spec 7.3).
use crate::commands::{self, Cmd, Key};
use crate::schema::{HeadingLevel, Mark};
use crate::state::EditorState;
use crate::tx::Transaction;

#[derive(Clone, PartialEq, Debug)]
pub enum EditorAction {
    Enter,
    ModEnter,
    HardBreak,
    Backspace,
    Delete,
    DeleteWordLeft,
    DeleteWordRight,
    Tab,
    ShiftTab,
    SelectAll,
    Undo,
    Redo,
    ToggleMark(Mark),
    SetParagraph,
    SetHeading(HeadingLevel),
    ToggleBlockquote,
    ToggleBulletList,
    ToggleOrderedList,
    ToggleCodeBlock,
    InsertHorizontalRule,
    ArrowDownCodeExit,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum When {
    Always,
    NotVimNormal,
    InList,
    InCode,
    InTitle,
}

pub struct KeyRule {
    pub chord: &'static str,
    pub action: EditorAction,
    pub when: When,
    pub help: Option<&'static str>,
}

/// The canonical Tiptap + Duragon editor keymap (spec 7.3).
pub static KEYMAP: &[KeyRule] = &[
    KeyRule { chord: "enter", action: EditorAction::Enter, when: When::NotVimNormal, help: None },
    KeyRule { chord: "shift-enter", action: EditorAction::HardBreak, when: When::NotVimNormal, help: Some("Line break") },
    KeyRule { chord: "secondary-enter", action: EditorAction::ModEnter, when: When::NotVimNormal, help: Some("Exit code / line break") },
    KeyRule { chord: "backspace", action: EditorAction::Backspace, when: When::NotVimNormal, help: None },
    KeyRule { chord: "shift-backspace", action: EditorAction::Backspace, when: When::NotVimNormal, help: None },
    KeyRule { chord: "delete", action: EditorAction::Delete, when: When::NotVimNormal, help: None },
    KeyRule { chord: "tab", action: EditorAction::Tab, when: When::NotVimNormal, help: Some("Indent list / code") },
    KeyRule { chord: "shift-tab", action: EditorAction::ShiftTab, when: When::NotVimNormal, help: Some("Outdent list / code") },
    KeyRule { chord: "secondary-a", action: EditorAction::SelectAll, when: When::Always, help: Some("Select all") },
    KeyRule { chord: "secondary-z", action: EditorAction::Undo, when: When::Always, help: Some("Undo") },
    KeyRule { chord: "secondary-shift-z", action: EditorAction::Redo, when: When::Always, help: Some("Redo") },
    KeyRule { chord: "secondary-y", action: EditorAction::Redo, when: When::Always, help: None },
    KeyRule { chord: "secondary-b", action: EditorAction::ToggleMark(Mark::Bold), when: When::NotVimNormal, help: Some("Bold") },
    KeyRule { chord: "secondary-i", action: EditorAction::ToggleMark(Mark::Italic), when: When::NotVimNormal, help: Some("Italic") },
    KeyRule { chord: "secondary-u", action: EditorAction::ToggleMark(Mark::Underline), when: When::NotVimNormal, help: Some("Underline") },
    KeyRule { chord: "secondary-shift-s", action: EditorAction::ToggleMark(Mark::Strike), when: When::NotVimNormal, help: Some("Strikethrough") },
    KeyRule { chord: "secondary-shift-x", action: EditorAction::ToggleMark(Mark::Strike), when: When::NotVimNormal, help: None },
    KeyRule { chord: "secondary-e", action: EditorAction::ToggleMark(Mark::Code), when: When::NotVimNormal, help: Some("Inline code") },
    KeyRule { chord: "secondary-alt-0", action: EditorAction::SetParagraph, when: When::NotVimNormal, help: Some("Paragraph") },
    KeyRule { chord: "secondary-alt-1", action: EditorAction::SetHeading(HeadingLevel::H1), when: When::NotVimNormal, help: Some("Heading 1") },
    KeyRule { chord: "secondary-alt-2", action: EditorAction::SetHeading(HeadingLevel::H2), when: When::NotVimNormal, help: Some("Heading 2") },
    KeyRule { chord: "secondary-alt-3", action: EditorAction::SetHeading(HeadingLevel::H3), when: When::NotVimNormal, help: Some("Heading 3") },
    KeyRule { chord: "secondary-alt-4", action: EditorAction::SetHeading(HeadingLevel::H4), when: When::NotVimNormal, help: Some("Heading 4") },
    KeyRule { chord: "secondary-shift-b", action: EditorAction::ToggleBlockquote, when: When::NotVimNormal, help: Some("Blockquote") },
    KeyRule { chord: "secondary-shift-7", action: EditorAction::ToggleOrderedList, when: When::NotVimNormal, help: Some("Ordered list") },
    KeyRule { chord: "secondary-shift-8", action: EditorAction::ToggleBulletList, when: When::NotVimNormal, help: Some("Bullet list") },
    KeyRule { chord: "secondary-alt-c", action: EditorAction::ToggleCodeBlock, when: When::NotVimNormal, help: Some("Code block") },
];

/// Result of dispatching an `EditorAction`: apply a transaction, consume with no edit, or pass to GPUI.
#[derive(Debug)]
pub enum Outcome {
    Apply(Box<Transaction>),
    Handled,
    Pass,
}

impl From<Cmd> for Outcome {
    fn from(cmd: Cmd) -> Self {
        match (cmd.handled, cmd.tr) {
            (_, Some(tr)) => Outcome::Apply(Box::new(tr)),
            (true, None) => Outcome::Handled,
            (false, None) => Outcome::Pass,
        }
    }
}

/// Runs a single `EditorAction` against `state` at `time_ms`.
pub fn run(action: &EditorAction, state: &EditorState, time_ms: u64) -> Outcome {
    let cmd = match action {
        EditorAction::Enter => commands::enter(state, time_ms),
        EditorAction::ModEnter => commands::mod_enter(state, time_ms),
        EditorAction::HardBreak => commands::hard_break(state, time_ms),
        EditorAction::Backspace => commands::key(state, Key::Backspace, time_ms),
        EditorAction::Delete => commands::key(state, Key::Delete, time_ms),
        EditorAction::DeleteWordLeft => commands::delete_word(state, -1, time_ms),
        EditorAction::DeleteWordRight => commands::delete_word(state, 1, time_ms),
        EditorAction::Tab => commands::tab(state, time_ms),
        EditorAction::ShiftTab => commands::shift_tab(state, time_ms),
        EditorAction::SelectAll => commands::select_all(state, time_ms),
        EditorAction::Undo => commands::undo(state, time_ms),
        EditorAction::Redo => commands::redo(state, time_ms),
        EditorAction::ToggleMark(m) => commands::toggle_mark(state, m.clone(), time_ms),
        EditorAction::SetParagraph => commands::set_paragraph(state, time_ms),
        EditorAction::SetHeading(l) => commands::toggle_heading(state, l.get(), time_ms),
        EditorAction::ToggleBlockquote => commands::toggle_blockquote(state, time_ms),
        EditorAction::ToggleBulletList => commands::toggle_list(state, false, time_ms),
        EditorAction::ToggleOrderedList => commands::toggle_list(state, true, time_ms),
        EditorAction::ToggleCodeBlock => commands::toggle_code_block(state, time_ms),
        EditorAction::InsertHorizontalRule => commands::insert_horizontal_rule(state, time_ms),
        EditorAction::ArrowDownCodeExit => commands::arrow_down_code_exit(state, time_ms),
    };
    Outcome::from(cmd)
}
