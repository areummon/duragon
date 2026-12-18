//! Notes, folders, and minds loaded from the notebook, with DB-backed mutations.
use duragon_core::model::{Folder, NoteMeta, NoteMetaPatch, Riddler, BUILTIN_RIDDLER_ID};
use gpui_kit::{App, Context, Task};

use super::Models;
use crate::services::Services;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cycle;

#[derive(Default)]
pub struct Library {
    pub notes: Vec<NoteMeta>,
    pub folders: Vec<Folder>,
    pub minds: Vec<Riddler>,
}

impl Library {
    pub(super) fn load(&mut self, mut notes: Vec<NoteMeta>, folders: Vec<Folder>, minds: Vec<Riddler>, cx: &mut Context<Self>) {
        sort_notes(&mut notes);
        (self.notes, self.folders, self.minds) = (notes, folders, minds);
        cx.notify();
    }

    /// Refreshes notes, folders and minds from the database.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.reload(cx).detach();
    }

    /// `refresh`, resolving once the lists are in.
    pub fn reload(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let task = Services::query(cx, |s| Ok((s.db.list_notes()?, s.db.list_folders()?, s.db.list_riddlers()?)));
        cx.spawn(async move |this, cx| {
            if let Ok((notes, folders, minds)) = task.await {
                let _ = this.update(cx, |lib, cx| lib.load(notes, folders, minds, cx));
            }
        })
    }

    /// Inserts or updates a note's metadata and keeps `notes` sorted newest first.
    pub fn upsert(&mut self, meta: NoteMeta, cx: &mut Context<Self>) {
        if let Some(first) = self.notes.first().filter(|n| n.id == meta.id) {
            let stays_first = self.notes.get(1).is_none_or(|second| meta.updated_at >= second.updated_at);
            if stays_first {
                let displayed_same = first.title == meta.title
                    && first.folder_id == meta.folder_id
                    && first.has_open_question == meta.has_open_question;
                self.notes[0] = meta;
                if !displayed_same {
                    cx.notify();
                }
                return;
            }
        }
        self.notes.retain(|n| n.id != meta.id);
        self.notes.push(meta);
        sort_notes(&mut self.notes);
        cx.notify();
    }

    pub fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        let before = self.notes.len();
        self.notes.retain(|n| n.id != id);
        if self.notes.len() != before {
            cx.notify();
        }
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

    /// True when `id` is `ancestor` or sits somewhere inside it.
    pub fn folder_within(&self, id: Option<&str>, ancestor: &str) -> bool {
        let mut at = id;
        let mut guard = self.folders.len() + 1;
        while let Some(cur) = at {
            if cur == ancestor {
                return true;
            }
            if guard == 0 {
                break;
            }
            guard -= 1;
            at = self.folders.iter().find(|f| f.id == cur).and_then(|f| f.parent_id.as_deref());
        }
        false
    }

    pub fn create_folder(&mut self, name: String, cx: &mut Context<Self>) {
        let trimmed = name.trim();
        let name = if trimmed.is_empty() { "New folder".to_string() } else { trimmed.to_string() };
        let task = Services::query(cx, move |s| s.db.create_folder(&name));
        cx.spawn(async move |this, cx| {
            if let Ok(folder) = task.await {
                let _ = this.update(cx, |lib, cx| {
                    lib.folders.push(folder);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn rename_folder(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        if let Some(f) = self.folders.iter_mut().find(|f| f.id == id) {
            f.name = trimmed.clone();
            cx.notify();
        }
        let task = Services::query(cx, move |s| s.db.rename_folder(&id, &trimmed));
        cx.spawn(async move |this, cx| {
            if task.await.is_err() {
                let _ = this.update(cx, |lib, cx| lib.refresh(cx));
            }
        })
        .detach();
    }

    pub fn move_folder(&mut self, id: String, parent_id: Option<String>, cx: &mut Context<Self>) -> Result<(), Cycle> {
        if let Some(ref parent) = parent_id {
            if self.folder_within(Some(parent.as_str()), &id) {
                return Err(Cycle);
            }
        }
        if let Some(f) = self.folders.iter_mut().find(|f| f.id == id) {
            f.parent_id = parent_id.clone();
            cx.notify();
        }
        let task = Services::query(cx, move |s| s.db.move_folder(&id, parent_id.as_deref()));
        cx.spawn(async move |this, cx| {
            if task.await.is_err() {
                let _ = this.update(cx, |lib, cx| lib.refresh(cx));
            }
        })
        .detach();
        Ok(())
    }

    /// Deletes a folder; its subfolders and notes move up to its parent.
    pub fn delete_folder(&mut self, id: String, cx: &mut Context<Self>) {
        let up = self.folders.iter().find(|f| f.id == id).and_then(|f| f.parent_id.clone());
        self.folders.retain(|f| f.id != id);
        for f in &mut self.folders {
            if f.parent_id.as_deref() == Some(id.as_str()) {
                f.parent_id = up.clone();
            }
        }
        for n in &mut self.notes {
            if n.folder_id.as_deref() == Some(id.as_str()) {
                n.folder_id = up.clone();
            }
        }
        cx.notify();
        let task = Services::query(cx, move |s| s.db.delete_folder(&id));
        cx.spawn(async move |this, cx| {
            if task.await.is_err() {
                let _ = this.update(cx, |lib, cx| lib.refresh(cx));
            }
        })
        .detach();
    }

    /// Creates or updates a custom Mind in SQLite, updates `Library::minds`, optionally assigns
    /// it to the currently open note, and shows the `"<name> is ready."` toast.
    pub fn save_mind(
        &mut self,
        riddler: Riddler,
        assign_to_open_note: bool,
        done: impl FnOnce(bool, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let task = Services::query(cx, move |s| s.db.save_riddler(&riddler));
        cx.spawn(async move |this, cx| {
            match task.await {
                Ok(saved) => {
                    let saved_id = saved.id.clone();
                    let saved_name = saved.name.clone();
                    let _ = this.update(cx, |lib, cx| {
                        lib.minds.retain(|m| m.id != saved.id);
                        lib.minds.push(saved);
                        sort_minds(&mut lib.minds);
                        cx.notify();
                    });
                    cx.update(|cx| done(true, cx));
                    cx.update(|cx| {
                        let models = Models::get(cx).clone();
                        if assign_to_open_note {
                            let patch = NoteMetaPatch { riddler_id: Some(saved_id), ..Default::default() };
                            models.session.update(cx, |s, cx| s.update_meta(patch, cx));
                        }
                        models.toasts.update(cx, |t, cx| t.show(format!("{saved_name} is ready."), None, cx));
                    });
                }
                Err(_) => {
                    cx.update(|cx| done(false, cx));
                    cx.update(|cx| {
                        Models::cloned(cx)
                            .toasts
                            .update(cx, |t, cx| t.show("That Mind couldn’t be saved.", None, cx));
                    });
                }
            }
        })
        .detach();
    }

    /// Deletes a custom Mind from SQLite, removes it from `Library::minds`, and falls back the open
    /// note to `BUILTIN_RIDDLER_ID` when it was using the deleted Mind.
    pub fn delete_mind(&mut self, id: String, cx: &mut Context<Self>) {
        let task = Services::query(cx, {
            let id = id.clone();
            move |s| s.db.delete_riddler(&id)
        });
        cx.spawn(async move |this, cx| {
            if task.await.is_ok() {
                let _ = this.update(cx, |lib, cx| {
                    lib.minds.retain(|m| m.id != id);
                    cx.notify();
                });
                cx.update(|cx| {
                    let models = Models::get(cx).clone();
                    let uses_deleted = models
                        .session
                        .read(cx)
                        .scope()
                        .is_some_and(|scope| scope.note.read(cx).note.riddler_id == id);
                    if uses_deleted {
                        let patch = NoteMetaPatch {
                            riddler_id: Some(BUILTIN_RIDDLER_ID.to_string()),
                            ..Default::default()
                        };
                        models.session.update(cx, |s, cx| s.update_meta(patch, cx));
                    }
                });
            }
        })
        .detach();
    }
}

fn sort_notes(notes: &mut [NoteMeta]) {
    notes.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
}

fn sort_minds(minds: &mut [Riddler]) {
    minds.sort_by(|a, b| {
        b.builtin
            .cmp(&a.builtin)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
}
