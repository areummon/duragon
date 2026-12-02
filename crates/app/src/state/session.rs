//! The open note session and note lifecycle actions (design 3.3, spec 5.1, `src/lib/state/app.svelte.ts`).
use duragon_core::model::{DeleteMode, Note, NoteId, NoteMeta, NoteMetaPatch};
use gpui_kit::{AppContext, ClipboardItem, Context, Entity, Task, Window};

use super::layers::{Layer, SidebarMode};
use super::toasts::ToastAction;
use super::Models;
use crate::editor::open::{view_of, ActiveNote};
use crate::editor::view::NoteEditor;
use crate::services::Services;

/// Metadata and document for the open note. `Threads` and `Chat` join `NoteScope` in E7/P7.
pub struct OpenNote {
    pub note: Note,
}

impl OpenNote {
    pub fn new(note: Note) -> Self {
        Self { note }
    }
}

/// Everything belonging to the open note. Built on open, dropped on switch.
#[derive(Clone)]
pub struct NoteScope {
    pub id: String,
    pub note: Entity<OpenNote>,
    pub editor: Option<Entity<NoteEditor>>,
}

#[derive(Default)]
pub struct Session {
    ready: bool,
    /// Why the notebook could not be read, in the text a toast would show.
    failure: Option<String>,
    scope: Option<NoteScope>,
    /// Dropping replaces/cancels a slower earlier open (design 3.3).
    opening: Option<Task<()>>,
    /// Notes in order last opened, current last.
    visited: Vec<String>,
    /// One-shot request for the editor to select the title (new note / sidebar Rename).
    pub focus_title: bool,
    pub backlinks: Vec<NoteMeta>,
}

impl Session {
    pub fn ready(&self) -> bool {
        self.ready
    }

    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    pub fn scope(&self) -> Option<&NoteScope> {
        self.scope.as_ref()
    }

    pub fn open_note_id(&self) -> Option<&str> {
        self.scope.as_ref().map(|s| s.id.as_str())
    }

    pub(super) fn loaded(&mut self, result: Result<Option<Note>, String>, cx: &mut Context<Self>) {
        match result {
            Ok(Some(note)) => {
                self.show(note, cx);
                self.ready = true;
                self.failure = None;
            }
            Ok(None) => {
                self.ready = true;
                self.failure = None;
            }
            Err(e) => {
                self.ready = false;
                self.failure = Some(e);
            }
        }
        cx.notify();
    }

    /// Flushes any pending unsaved edits on the currently open editor into `Saves`.
    pub fn flush_open_editor(&self, cx: &mut Context<Self>) -> Task<()> {
        match self.scope.as_ref().and_then(|s| s.editor.as_ref()) {
            Some(editor) => editor.update(cx, |e, cx| e.flush(cx)),
            None => Task::ready(()),
        }
    }

    fn show(&mut self, note: Note, cx: &mut Context<Self>) {
        if let Some(prev) = self.scope.as_ref().and_then(|s| s.editor.as_ref()) {
            prev.update(cx, |e, cx| {
                e.flush(cx).detach();
            });
        }
        let id = note.meta.id.clone();
        self.visited.retain(|v| v != &id);
        self.visited.push(id.clone());
        let select_title = std::mem::take(&mut self.focus_title);
        let editor = view_of(&note, select_title, cx).ok();
        cx.set_global(ActiveNote(editor.clone().map(|view| (id.clone(), view))));
        let entity = cx.new(|_| OpenNote::new(note));
        self.scope = Some(NoteScope { id: id.clone(), note: entity, editor });
        self.backlinks.clear();
        let bl = Services::query(cx, move |s| s.db.list_backlinks(&id));
        let expected = self.scope.as_ref().map(|s| s.id.clone());
        cx.spawn(async move |this, cx| {
            if let Ok(list) = bl.await {
                let _ = this.update(cx, |s, cx| {
                    if s.open_note_id() == expected.as_deref() {
                        s.backlinks = list;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub fn open_note(&mut self, id: String, cx: &mut Context<Self>) {
        if self.open_note_id() == Some(id.as_str()) {
            return;
        }
        let flushed = self.flush_open_editor(cx);
        let task = Services::query(cx, move |s| s.db.get_note(&id));
        self.opening = Some(cx.spawn(async move |this, cx| {
            flushed.await;
            if let Ok(note) = task.await {
                let _ = this.update(cx, |s, cx| {
                    s.show(note, cx);
                    s.opening = None;
                });
            }
        }));
    }

    pub fn new_note(&mut self, title: String, cx: &mut Context<Self>) {
        let flushed = self.flush_open_editor(cx);
        let focus = title.trim().is_empty();
        let task = Services::query(cx, move |s| {
            let arg = if title.is_empty() { None } else { Some(title.as_str()) };
            s.db.create_note(arg)
        });
        self.opening = Some(cx.spawn(async move |this, cx| {
            flushed.await;
            if let Ok(note) = task.await {
                let meta = note.meta.clone();
                cx.update(|cx| {
                    Models::cloned(cx).library.update(cx, |lib, cx| lib.upsert(meta, cx));
                });
                let _ = this.update(cx, |s, cx| {
                    s.focus_title = focus;
                    s.show(note, cx);
                    s.opening = None;
                });
            }
        }));
    }

    /// Picks the previously visited note that is still in `Library`, excluding `id`.
    fn previously_visited(&self, id: &str, cx: &Context<Self>) -> Option<String> {
        let notes = &Models::get(cx).library.read(cx).notes;
        self.visited
            .iter()
            .rev()
            .find(|v| v.as_str() != id && notes.iter().any(|n| n.id == **v))
            .cloned()
            .or_else(|| notes.iter().find(|n| n.id != id).map(|n| n.id.clone()))
    }

    /// Deletes a note using `mode` captured when the menu opened, leaving it first if open and showing the
    /// spec 5.1 toast (with Undo for Duragon's Trash).
    pub fn delete_note(&mut self, id: String, mode: DeleteMode, cx: &mut Context<Self>) {
        let was_open = self.open_note_id() == Some(id.as_str());
        if was_open {
            self.flush_open_editor(cx).detach();
        }
        let fallback_id = if was_open { self.previously_visited(&id, cx) } else { None };
        let parsed_id: Result<NoteId, _> = id.parse();
        let id_for_db = id.clone();

        let task = Services::query(cx, move |s| {
            let next_note = if was_open {
                match fallback_id {
                    Some(ref next) => Some(s.db.get_note(next)?),
                    None => Some(s.db.create_note(None)?),
                }
            } else {
                None
            };
            let nid = parsed_id.map_err(|e| anyhow::anyhow!("invalid note id {id_for_db}: {e}"))?;
            let went = s.trash.delete(&nid, mode)?;
            Ok((went, next_note))
        });

        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            cx.update(|cx| {
                let models = Models::get(cx).clone();
                match outcome {
                    Ok((went, next_note)) => {
                        let moved_to = next_note.as_ref().map(|n| n.meta.id.clone());
                        if let Some(next) = next_note {
                            let next_meta = next.meta.clone();
                            models.library.update(cx, |lib, cx| lib.upsert(next_meta, cx));
                            let _ = this.update(cx, |s, cx| s.show(next, cx));
                        }
                        models.library.update(cx, |lib, cx| lib.remove(&id, cx));
                        let undo_id = id.clone();
                        let undo_moved = moved_to.clone();
                        let undo = ToastAction::new("Undo", move |_, cx| {
                            Models::cloned(cx).session.update(cx, |s, cx| s.undo_delete(undo_id.clone(), undo_moved.clone(), cx));
                        });
                        match went {
                            DeleteMode::System => {
                                models.toasts.update(cx, |t, cx| t.show("Moved to the system trash", None, cx));
                            }
                            DeleteMode::Duragon => {
                                let msg = if mode == DeleteMode::System {
                                    "The system trash wouldn’t take it. It’s in Duragon’s Trash."
                                } else {
                                    "Moved to Trash"
                                };
                                models.toasts.update(cx, |t, cx| t.show(msg, Some(undo), cx));
                            }
                            DeleteMode::Permanent => {}
                        }
                    }
                    Err(_) => {
                        models.library.update(cx, |lib, cx| lib.refresh(cx));
                        models.toasts.update(cx, |t, cx| t.show("That note couldn’t be deleted.", None, cx));
                    }
                }
            });
        })
        .detach();
    }

    fn undo_delete(&mut self, id: String, moved_to: Option<String>, cx: &mut Context<Self>) {
        let parsed_id: Result<NoteId, _> = id.parse();
        let id_for_err = id.clone();
        let task = Services::query(cx, move |s| {
            let nid = parsed_id.map_err(|e| anyhow::anyhow!("invalid note id {id_for_err}: {e}"))?;
            let meta = s.trash.restore(&nid)?;
            let note = s.db.get_note(&meta.id)?;
            Ok((meta, note))
        });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            cx.update(|cx| {
                let models = Models::get(cx).clone();
                match outcome {
                    Ok((meta, note)) => {
                        models.library.update(cx, |lib, cx| lib.upsert(meta, cx));
                        let _ = this.update(cx, |s, cx| {
                            if moved_to.as_deref().is_some_and(|m| s.open_note_id() == Some(m)) {
                                s.show(note, cx);
                            }
                        });
                    }
                    Err(_) => {
                        models.toasts.update(cx, |t, cx| t.show("That note couldn’t be restored.", None, cx));
                    }
                }
            });
        })
        .detach();
    }

    pub fn restore_note(&mut self, id: String, cx: &mut Context<Self>) {
        self.undo_delete(id, None, cx);
    }

    pub fn move_note(&mut self, id: String, folder_id: Option<String>, cx: &mut Context<Self>) {
        let patch = NoteMetaPatch { folder_id: Some(folder_id), ..Default::default() };
        let task = Services::query(cx, move |s| s.db.update_note_meta(&id, &patch));
        cx.spawn(async move |_, cx| {
            if let Ok(note) = task.await {
                cx.update(|cx| {
                    Models::cloned(cx).library.update(cx, |lib, cx| lib.upsert(note.meta, cx));
                });
            }
        })
        .detach();
    }

    pub fn rename_note(&mut self, id: String, cx: &mut Context<Self>) {
        if self.open_note_id() == Some(id.as_str()) {
            if let Some(editor) = self.scope.as_ref().and_then(|s| s.editor.as_ref()) {
                editor.update(cx, |e, cx| e.select_title(cx));
            }
            self.focus_title = true;
            cx.notify();
        } else {
            self.focus_title = true;
            self.open_note(id, cx);
        }
    }

    pub fn copy_note(&self, cx: &mut Context<Self>) {
        let Some(scope) = self.scope() else {
            return;
        };
        let doc = scope.note.read(cx).note.doc.clone();
        let text = duragon_core::doc::plain_text(&doc);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Sets sidebar pinned state (`app.svelte.ts:176-180`). Persists `sidebar_open` only when pinned changes.
    pub fn set_sidebar(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let models = Models::get(cx).clone();
        let was_pinned = models.layers.read(cx).sidebar() == Some(SidebarMode::Pinned);
        if open {
            models.layers.update(cx, |l, cx| l.open(Layer::Sidebar(SidebarMode::Pinned), window, cx));
        } else {
            models.layers.update(cx, |l, cx| {
                l.close(|layer| matches!(layer, Layer::Sidebar(_)), window, cx);
            });
        }
        if open != was_pinned {
            models.settings.update(cx, |s, cx| s.update(|v| v.sidebar_open = open, cx));
        }
    }

    pub fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = Models::get(cx).layers.read(cx).sidebar_open();
        self.set_sidebar(!open, window, cx);
    }

    pub fn peek_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let models = Models::get(cx).clone();
        if models.layers.read(cx).sidebar().is_none() {
            models.layers.update(cx, |l, cx| l.open(Layer::Sidebar(SidebarMode::Peek), window, cx));
        }
    }

    pub fn unpeek_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let models = Models::get(cx).clone();
        if models.layers.read(cx).sidebar() == Some(SidebarMode::Peek) {
            models.layers.update(cx, |l, cx| {
                l.close(|layer| matches!(layer, Layer::Sidebar(SidebarMode::Peek)), window, cx);
            });
        }
    }

    pub fn toggle_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let models = Models::get(cx).clone();
        let is_open = models.layers.read(cx).chat_open();
        models.layers.update(cx, |l, cx| {
            if is_open {
                l.close(|layer| matches!(layer, Layer::Chat), window, cx);
            } else {
                l.open(Layer::Chat, window, cx);
            }
        });
    }

    pub fn toggle_just_my_words(&mut self, cx: &mut Context<Self>) {
        Models::cloned(cx).settings.update(cx, |s, cx| s.update(|v| v.just_my_words = !v.just_my_words, cx));
    }
}
