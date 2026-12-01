use duragon_core::model::{Folder, NoteMeta, Riddler};
use gpui_kit::Context;

#[derive(Default)]
pub struct Library {
    pub notes: Vec<NoteMeta>,
    pub folders: Vec<Folder>,
    pub minds: Vec<Riddler>,
}

impl Library {
    pub(super) fn load(&mut self, notes: Vec<NoteMeta>, folders: Vec<Folder>, minds: Vec<Riddler>, cx: &mut Context<Self>) {
        (self.notes, self.folders, self.minds) = (notes, folders, minds);
        cx.notify();
    }

    /// The threads of a note changed: whether any is open decides its marker in the sidebar.
    pub fn note_activity(&mut self, note_id: &str, has_open_question: bool, cx: &mut Context<Self>) {
        if let Some(note) = self.notes.iter_mut().find(|n| n.id == note_id) {
            if note.has_open_question != has_open_question {
                note.has_open_question = has_open_question;
                cx.notify();
            }
        }
    }
}
