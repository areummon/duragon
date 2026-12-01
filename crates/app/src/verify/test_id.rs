//! Typed element ids, so tests and the driver cannot mistype a selector.
use gpui_kit::{ElementId, InteractiveElement, Stateful};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum TestId {
    /// The placeholder window's list of notes, until the sidebar replaces it.
    NoteList,
    NoteRow(String),
}

impl TestId {
    pub fn element_id(&self) -> ElementId {
        ElementId::Name(serde_json::to_string(self).unwrap_or_default().into())
    }
}

pub trait TestIdExt: InteractiveElement + Sized {
    fn test_id(self, id: TestId) -> Stateful<Self> {
        self.id(id.element_id())
    }
}

impl<T: InteractiveElement> TestIdExt for T {}
