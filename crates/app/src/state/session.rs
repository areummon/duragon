//! The open note session and note lifecycle actions (design 3.3, spec 5.1, `src/lib/state/app.svelte.ts`).
use std::path::PathBuf;

use duragon_core::model::{DeleteMode, Note, NoteId, NoteMeta, NoteMetaPatch};
use gpui_kit::{AppContext, ClipboardItem, Context, Entity, PathPromptOptions, Task, Window};

use super::chat::Chat;
use super::export::{self, ExportFormat};
use super::layers::{Layer, Modal, SidebarMode};
use super::threads::Threads;
use super::toasts::ToastAction;
use super::Models;
use crate::editor::open::{view_of, ActiveNote};
use crate::editor::view::NoteEditor;
use crate::services::Services;
use crate::theme::theme;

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
    pub threads: Entity<Threads>,
    pub chat: Entity<Chat>,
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
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.drop_where(|layer| super::threads::is_layer_of(layer, None), cx);
        });
        let prev_pinned = self.scope.as_ref().is_some_and(|s| s.chat.read(cx).pinned());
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
        let threads_id = id.clone();
        let threads = cx.new(|cx| Threads::new(threads_id, cx));
        if let Some(ref ed) = editor {
            let th = threads.clone();
            ed.update(cx, |e, cx| e.attach_threads(th, cx));
        }
        cx.set_global(ActiveNote(editor.clone().map(|view| (id.clone(), view))));
        let entity = cx.new(|_| OpenNote::new(note));
        let chat_id = id.clone();
        let chat = cx.new(|cx| Chat::new(chat_id, prev_pinned, cx));
        Models::cloned(cx).voice.update(cx, |v, cx| v.attach_scope(editor.as_ref(), &threads, &chat, cx));
        self.scope = Some(NoteScope { id: id.clone(), note: entity, editor, threads, chat });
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
        let flush = if was_open { Some(self.flush_open_editor(cx)) } else { None };
        let fallback_id = if was_open { self.previously_visited(&id, cx) } else { None };
        let parsed_id: Result<NoteId, _> = id.parse();
        let id_for_db = id.clone();

        cx.spawn(async move |this, cx| {
            if let Some(f) = flush {
                f.await;
            }
            let task = cx.update(|cx| {
                Services::query(cx, move |s| {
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
                })
            });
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

    pub fn update_meta(&mut self, patch: NoteMetaPatch, cx: &mut Context<Self>) {
        let Some(scope) = self.scope() else {
            return;
        };
        let note_id = scope.id.clone();
        // Optimistic update so header switches and pickers reflect immediately.
        scope.note.update(cx, |open, cx| {
            if let Some(ref r) = patch.riddler_id {
                open.note.riddler_id = r.clone();
            }
            if let Some(m) = patch.mode {
                open.note.mode = m;
            }
            if let Some(v) = patch.voice_on {
                open.note.voice_on = v;
            }
            if let Some(w) = patch.web_on {
                open.note.web_on = w;
            }
            if let Some(ref b) = patch.brief {
                open.note.brief = b.clone();
            }
            if let Some(ref f) = patch.folder_id {
                open.note.meta.folder_id = f.clone();
            }
            cx.notify();
        });
        cx.notify();

        let id_for_db = note_id.clone();
        let task = Services::query(cx, move |s| s.db.update_note_meta(&id_for_db, &patch));
        cx.spawn(async move |this, cx| {
            if let Ok(updated) = task.await {
                let meta = updated.meta.clone();
                cx.update(|cx| {
                    Models::cloned(cx).library.update(cx, |lib, cx| lib.upsert(meta, cx));
                });
                let _ = this.update(cx, |s, cx| {
                    if let Some(scope) = s.scope() {
                        if scope.id == updated.meta.id {
                            scope.note.update(cx, |open, cx| {
                                open.note.meta = updated.meta;
                                open.note.riddler_id = updated.riddler_id;
                                open.note.mode = updated.mode;
                                open.note.voice_on = updated.voice_on;
                                open.note.web_on = updated.web_on;
                                open.note.brief = updated.brief;
                                cx.notify();
                            });
                            cx.notify();
                        }
                    }
                });
            }
        })
        .detach();
    }

    pub fn restore_revision(&mut self, note_id: String, revision_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let flush = if self.open_note_id() == Some(note_id.as_str()) {
            Some(self.flush_open_editor(cx))
        } else {
            None
        };
        let win = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Some(f) = flush {
                f.await;
            }
            let task = cx.update(|cx| Services::query(cx, move |s| s.db.restore_revision(&note_id, &revision_id)));
            let outcome = task.await;
            cx.update(|cx| {
                let models = Models::get(cx).clone();
                match outcome {
                    Ok(note) => {
                        let meta = note.meta.clone();
                        models.library.update(cx, |lib, cx| lib.upsert(meta, cx));
                        let _ = this.update(cx, |s, cx| s.show(note, cx));
                        let _ = win.update(cx, |_, window, cx| {
                            models.layers.update(cx, |l, cx| {
                                l.close(|layer| matches!(layer, Layer::Modal(Modal::History)), window, cx);
                            });
                        });
                        models.toasts.update(cx, |t, cx| t.show("Restored earlier draft", None, cx));
                    }
                    Err(_) => {
                        models.toasts.update(cx, |t, cx| t.show("That draft couldn’t be restored.", None, cx));
                    }
                }
            });
        })
        .detach();
    }

    pub fn copy_note(&self, cx: &mut Context<Self>) {
        let Some(scope) = self.scope() else {
            return;
        };
        let doc = scope.note.read(cx).note.doc.clone();
        let md = duragon_core::export::to_markdown(&doc);
        cx.write_to_clipboard(ClipboardItem::new_string(md));
        Models::cloned(cx).toasts.update(cx, |t, cx| t.show("Copied note", None, cx));
    }

    /// Exports the open note to an explicit path (used by file-dialog callback and harness tests).
    pub fn export_note_to_path(&self, format: ExportFormat, path: PathBuf, cx: &mut Context<Self>) {
        let Some(scope) = self.scope() else {
            return;
        };
        let note_id = scope.id.clone();
        let task = Services::query(cx, move |s| {
            let note = s.db.get_note(&note_id)?;
            match format {
                ExportFormat::Markdown => export::export_note_markdown(&note.doc, &path),
                ExportFormat::Docx => export::export_note_docx(&note.doc, &path),
                ExportFormat::Pdf => Ok(()),
            }
        });
        cx.spawn(async move |_, cx| {
            if task.await.is_err() {
                cx.update(|cx| {
                    Models::cloned(cx).toasts.update(cx, |t, cx| t.show("That note couldn’t be exported.", None, cx));
                });
            }
        })
        .detach();
    }

    /// Opens the native save dialog (or browser print dialog for PDF) to export the open note.
    pub fn export_note(&self, format: ExportFormat, cx: &mut Context<Self>) {
        if format == ExportFormat::Pdf {
            self.export_pdf(cx);
            return;
        }
        let Some(scope) = self.scope() else {
            return;
        };
        let title = scope.note.read(cx).note.meta.title.clone();
        let default_name = format!("{}.{}", export::sanitize_filename(&title), format.extension());
        let dir = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        let receiver = cx.prompt_for_new_path(&dir, Some(&default_name));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = receiver.await {
                let _ = this.update(cx, |s, cx| s.export_note_to_path(format, path, cx));
            }
        })
        .detach();
    }

    /// Writes styled HTML for the open note to a temp `.html` file and opens it in the browser print dialog.
    pub fn export_pdf(&self, cx: &mut Context<Self>) {
        let Some(scope) = self.scope() else {
            return;
        };
        let note = scope.note.read(cx).note.clone();
        let t = theme(cx);
        let title = note.meta.title.clone();
        let doc = note.doc.clone();
        let task = Services::query(cx, move |_| export::write_pdf_html_temp(&title, &doc, &t));
        cx.spawn(async move |_, cx| match task.await {
            Ok(path) => {
                cx.update(|cx| {
                    let url = format!("file://{}", path.display());
                    cx.open_url(&url);
                });
            }
            Err(_) => {
                cx.update(|cx| {
                    Models::cloned(cx).toasts.update(cx, |t, cx| t.show("That note couldn’t be exported.", None, cx));
                });
            }
        })
        .detach();
    }

    /// Imports a Markdown/text file from `path` into SQLite, opens it, and shows a toast.
    pub fn import_markdown_from_path(&mut self, path: PathBuf, folder_id: Option<String>, cx: &mut Context<Self>) {
        let task = Services::query(cx, move |s| {
            duragon_core::export::import_markdown_file(&s.db, &path, folder_id.as_deref())
        });
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            cx.update(|cx| {
                let models = Models::get(cx).clone();
                match outcome {
                    Ok(note) => {
                        let title = if note.meta.title.is_empty() {
                            "Untitled".to_string()
                        } else {
                            note.meta.title.clone()
                        };
                        let meta = note.meta.clone();
                        models.library.update(cx, |lib, cx| lib.upsert(meta, cx));
                        let _ = this.update(cx, |s, cx| s.show(note, cx));
                        models.toasts.update(cx, |t, cx| t.show(format!("Imported “{title}”"), None, cx));
                    }
                    Err(_) => {
                        models.toasts.update(cx, |t, cx| t.show("That file couldn’t be imported.", None, cx));
                    }
                }
            });
        })
        .detach();
    }

    /// Prompts for a Markdown file and imports it into `folder_id`.
    pub fn import_markdown(&mut self, folder_id: Option<String>, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import Markdown".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = receiver.await {
                if let Some(path) = paths.pop() {
                    let _ = this.update(cx, |s, cx| s.import_markdown_from_path(path, folder_id, cx));
                }
            }
        })
        .detach();
    }

    /// Exports all notes (or a folder subtree) as Markdown into `dir` and shows a toast.
    pub fn export_all_markdown_to_dir(&self, dir: PathBuf, folder_id: Option<String>, cx: &mut Context<Self>) {
        let task = Services::query(cx, move |s| {
            duragon_core::export::export_notebook_markdown(&s.db, &dir, folder_id.as_deref())
        });
        cx.spawn(async move |_, cx| {
            let outcome = task.await;
            cx.update(|cx| {
                let models = Models::get(cx).clone();
                match outcome {
                    Ok(count) => {
                        let msg = if count == 1 {
                            "Exported 1 note".to_string()
                        } else {
                            format!("Exported {count} notes")
                        };
                        models.toasts.update(cx, |t, cx| t.show(msg, None, cx));
                    }
                    Err(_) => {
                        models.toasts.update(cx, |t, cx| t.show("Notes couldn’t be exported.", None, cx));
                    }
                }
            });
        })
        .detach();
    }

    /// Prompts for a destination folder and exports all notes (or `folder_id`) as Markdown.
    pub fn export_all_markdown(&self, folder_id: Option<String>, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Export notes to folder".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = receiver.await {
                if let Some(dir) = paths.pop() {
                    let _ = this.update(cx, |s, cx| s.export_all_markdown_to_dir(dir, folder_id, cx));
                }
            }
        })
        .detach();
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
