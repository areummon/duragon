//! The note that is open, as the shell and the verification seams see it.
use duragon_core::model::Note;
use duragon_editor::parse_doc;
use gpui_kit::{App, AppContext, Entity, Global};

use super::view::NoteEditor;

/// The open note. The placeholder window holds the view. The page replaces it with the shell (P4).
#[derive(Default)]
pub struct ActiveNote(pub Option<(String, Entity<NoteEditor>)>);

impl Global for ActiveNote {}

/// Builds the interactive view of a stored note for the Page stage, or says why it cannot be read.
pub fn view_of(note: &Note, select_title: bool, cx: &mut App) -> Result<Entity<NoteEditor>, String> {
    let doc = parse_doc(&note.doc, &note.meta.title).map_err(|e| format!("this note's document could not be read: {e:?}"))?;
    let id = note.meta.id.clone();
    Ok(cx.new(|cx| NoteEditor::for_note(id, doc, select_title, cx)))
}
