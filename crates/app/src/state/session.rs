//! The open note session and note lifecycle actions (design 3.3, spec 5.1, `src/lib/state/app.svelte.ts`).
//!
//! Opening, deleting and restoring a note race with its saves. Each open takes a number from `open_seq`, and gives up
//! once a later open, show or delete takes another. Notes in `deleting` cannot be opened. Writes that must not
//! interleave with a delete or a revision restore go through `Saves::hold`.
use std::collections::HashSet;
use std::path::PathBuf;

use duragon_core::model::{DeleteMode, Note, NoteId, NoteMeta, NoteMetaPatch};
use gpui_kit::{AnyWindowHandle, AppContext, AsyncApp, ClipboardItem, Context, Entity, EventEmitter, PathPromptOptions, Task, WeakEntity, Window};

use super::chat::Chat;
use super::export::{self, ExportFormat};
use super::layers::{Layer, Modal, SidebarMode};
use super::threads::Threads;
use super::toasts::ToastAction;
use super::Models;
use crate::editor::open::{view_of, ActiveNote};
use crate::editor::view::NoteEditor;
use crate::services::{Failure, Services};
use crate::theme::theme;

const MISSING_NOTE: &str = "That note no longer exists.";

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

pub enum SessionEvent {
    /// A note came back from the trash.
    NoteRestored,
}

#[derive(Default)]
pub struct Session {
    ready: bool,
    /// Why the notebook could not be read, in the text a toast would show.
    failure: Option<String>,
    scope: Option<NoteScope>,
    /// Taken by each open; an open whose number is no longer current gives up.
    open_seq: u64,
    /// Notes being deleted: never opened, never the note a delete falls back to.
    deleting: HashSet<String>,
    /// Notes in order last opened, current last.
    visited: Vec<String>,
    /// One-shot request for the editor to select the title (new note / sidebar Rename).
    pub focus_title: bool,
    pub backlinks: Vec<NoteMeta>,
}

impl EventEmitter<SessionEvent> for Session {}

/// Whether the open numbered `seq` of note `id` should go on.
fn still_opening(this: &WeakEntity<Session>, seq: u64, id: &str, cx: &AsyncApp) -> bool {
    this.read_with(cx, |s, _| s.open_seq == seq && !s.deleting.contains(id)).unwrap_or(false)
}

fn toast(cx: &mut AsyncApp, text: &'static str) {
    cx.update(|cx| Models::cloned(cx).toasts.update(cx, |t, cx| t.show(text, None, cx)));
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
    pub fn flush_open_editor(&self, cx: &mut Context<Self>) -> Task<Result<(), Failure>> {
        match self.scope.as_ref().and_then(|s| s.editor.as_ref()) {
            Some(editor) => editor.update(cx, |e, cx| e.flush(cx)),
            None => Task::ready(Ok(())),
        }
    }

    /// Stores what was typed in the open note, after any delete or restore holding it.
    fn flush_current(&self, cx: &mut Context<Self>) -> Task<Result<(), Failure>> {
        let from = self.open_note_id().map(String::from);
        let saves = Models::get(cx).saves.clone();
        cx.spawn(async move |this, cx| {
            if let Some(from) = from {
                saves.update(cx, |s, cx| s.wait_hold(&from, cx)).await;
            }
            this.update(cx, |s, cx| s.flush_open_editor(cx))?.await
        })
    }

    fn show(&mut self, note: Note, cx: &mut Context<Self>) {
        self.open_seq += 1;
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.drop_where(|layer| super::threads::is_layer_of(layer, None), cx);
        });
        let prev_pinned = self.scope.as_ref().is_some_and(|s| s.chat.read(cx).pinned());
        if let Some(prev) = self.scope.as_ref().and_then(|s| s.editor.as_ref()) {
            prev.update(cx, |e, cx| e.retire(cx));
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
        self.open(id, cx).detach();
    }

    /// Opens the note a link points to, saying so when it is gone.
    pub fn follow_link(&mut self, id: String, cx: &mut Context<Self>) {
        let opened = self.open(id, cx);
        cx.spawn(async move |_, cx| {
            if opened.await.is_err() {
                toast(cx, MISSING_NOTE);
            }
        })
        .detach();
    }

    /// Stores the open note, then the target's queued words, then reads and shows the target. Gives up quietly
    /// when a later open, show or delete overtakes it; fails when a write or the read fails.
    fn open(&mut self, id: String, cx: &mut Context<Self>) -> Task<Result<(), Failure>> {
        if self.open_note_id() == Some(id.as_str()) || self.deleting.contains(&id) {
            return Task::ready(Ok(()));
        }
        self.open_seq += 1;
        let seq = self.open_seq;
        let from = self.open_note_id().map(String::from);
        let saves = Models::get(cx).saves.clone();
        cx.spawn(async move |this, cx| {
            if let Some(from) = from {
                saves.update(cx, |s, cx| s.wait_hold(&from, cx)).await;
                if !still_opening(&this, seq, &id, cx) {
                    return Ok(());
                }
            }
            this.update(cx, |s, cx| s.flush_open_editor(cx))?.await?;
            if !still_opening(&this, seq, &id, cx) {
                return Ok(());
            }
            saves.update(cx, |s, cx| s.wait_hold(&id, cx)).await;
            if !still_opening(&this, seq, &id, cx) {
                return Ok(());
            }
            saves.update(cx, |s, cx| s.flushed(&id, cx)).await?;
            if !still_opening(&this, seq, &id, cx) {
                return Ok(());
            }
            let read_id = id.clone();
            let note = cx.update(|cx| Services::query(cx, move |s| s.db.get_note(&read_id))).await?;
            if still_opening(&this, seq, &id, cx) {
                this.update(cx, |s, cx| s.show(note, cx))?;
            }
            Ok(())
        })
    }

    pub fn new_note(&mut self, title: String, cx: &mut Context<Self>) {
        self.create(title, cx).detach();
    }

    /// Stores the open note, then creates and shows a new one. Creates nothing when the store fails.
    fn create(&mut self, title: String, cx: &mut Context<Self>) -> Task<Result<(), Failure>> {
        let flushed = self.flush_current(cx);
        let focus = title.trim().is_empty();
        cx.spawn(async move |this, cx| {
            flushed.await?;
            let note = cx
                .update(|cx| {
                    Services::query(cx, move |s| {
                        let arg = if title.is_empty() { None } else { Some(title.as_str()) };
                        s.db.create_note(arg)
                    })
                })
                .await?;
            let meta = note.meta.clone();
            cx.update(|cx| Models::cloned(cx).library.update(cx, |lib, cx| lib.upsert(meta, cx)));
            this.update(cx, |s, cx| {
                s.focus_title = focus;
                s.show(note, cx);
            })?;
            Ok(())
        })
    }

    /// Opens the note visited before `id` that is still in `Library` and not being deleted, or any other such note,
    /// or a new note when there is none.
    fn leave(&mut self, id: &str, cx: &mut Context<Self>) -> Task<Result<(), Failure>> {
        let notes = &Models::get(cx).library.read(cx).notes;
        let open_to = |v: &str| v != id && !self.deleting.contains(v);
        let next = self
            .visited
            .iter()
            .rev()
            .find(|v| open_to(v) && notes.iter().any(|n| n.id == **v))
            .cloned()
            .or_else(|| notes.iter().find(|n| open_to(&n.id)).map(|n| n.id.clone()));
        match next {
            Some(next) => self.open(next, cx),
            None => self.create(String::new(), cx),
        }
    }

    /// Deletes a note using `mode` captured when the menu opened, leaving it first if open and showing the
    /// spec 5.1 toast (with Undo for Duragon's Trash).
    pub fn delete_note(&mut self, id: String, mode: DeleteMode, cx: &mut Context<Self>) {
        if !self.deleting.insert(id.clone()) {
            return;
        }
        self.open_seq += 1;
        let was_open = self.open_note_id() == Some(id.as_str());
        let models = Models::get(cx).clone();
        cx.spawn(async move |this, cx| {
            let mut moved_to = None;
            let outcome = Self::leave_and_delete(&this, &id, mode, &mut moved_to, cx).await;
            let _ = this.update(cx, |s, _| s.deleting.remove(&id));
            let went = match outcome {
                Ok(went) => went,
                Err(_) => {
                    models.library.update(cx, |lib, cx| lib.reload(cx)).await;
                    let still_there = this.read_with(cx, |s, _| s.open_note_id() == Some(id.as_str())).unwrap_or(false)
                        || models.library.read_with(cx, |lib, _| lib.notes.iter().any(|n| n.id == id));
                    if still_there {
                        toast(cx, "That note couldn’t be deleted.");
                        if was_open {
                            if let Ok(reopen) = this.update(cx, |s, cx| s.open(id.clone(), cx)) {
                                let _ = reopen.await;
                            }
                        }
                        return;
                    }
                    if mode == DeleteMode::Permanent { mode } else { DeleteMode::Duragon }
                }
            };
            cx.update(|cx| {
                models.saves.update(cx, |s, _| s.forget(&id));
                models.library.update(cx, |lib, cx| lib.remove(&id, cx));
                let msg = match went {
                    DeleteMode::System => {
                        models.toasts.update(cx, |t, cx| t.show("Moved to the system trash", None, cx));
                        return;
                    }
                    DeleteMode::Permanent => return,
                    DeleteMode::Duragon if mode == DeleteMode::System => "The system trash wouldn’t take it. It’s in Duragon’s Trash.",
                    DeleteMode::Duragon => "Moved to Trash",
                };
                let undo = ToastAction::new("Undo", move |window, cx| {
                    let (id, moved_to) = (id.clone(), moved_to.clone());
                    Models::cloned(cx).session.update(cx, |s, cx| s.undo_delete(id, moved_to, window, cx));
                });
                models.toasts.update(cx, |t, cx| t.show(msg, Some(undo), cx));
            });
        })
        .detach();
    }

    /// Leaves the note while it is open, noting where to, then deletes it under a hold so the words typed before
    /// land in the copy that goes to the trash and none are written after.
    async fn leave_and_delete(
        this: &WeakEntity<Self>,
        id: &str,
        mode: DeleteMode,
        moved_to: &mut Option<String>,
        cx: &mut AsyncApp,
    ) -> Result<DeleteMode, Failure> {
        while this.read_with(cx, |s, _| s.open_note_id() == Some(id))? {
            this.update(cx, |s, cx| s.leave(id, cx))?.await?;
            *moved_to = this.read_with(cx, |s, _| s.open_note_id().map(String::from))?;
        }
        let nid: NoteId = id.parse().map_err(|e| anyhow::anyhow!("invalid note id {id}: {e}"))?;
        let saves = cx.update(|cx| Models::get(cx).saves.clone());
        saves
            .update(cx, |s, cx| {
                s.hold(id.to_string(), cx, async move |cx| {
                    cx.update(|cx| Services::query(cx, move |s| s.trash.delete(&nid, mode))).await
                })
            })
            .await
    }

    /// Brings a deleted note back, and reopens it when the writer is still on the note deleting it moved them to.
    fn undo_delete(&mut self, id: String, moved_to: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let win = window.window_handle();
        let parsed: Result<NoteId, _> = id.parse();
        let restore = Services::query(cx, move |s| {
            let nid = parsed.map_err(|e| anyhow::anyhow!("invalid note id: {e}"))?;
            s.trash.restore(&nid)
        });
        cx.spawn(async move |this, cx| {
            let back = match restore.await {
                Ok(meta) => {
                    cx.update(|cx| Models::cloned(cx).library.update(cx, |lib, cx| lib.upsert(meta, cx)));
                    true
                }
                Err(_) => {
                    toast(cx, "That note couldn’t be restored.");
                    false
                }
            };
            let _ = this.update(cx, |_, cx| cx.emit(SessionEvent::NoteRestored));
            let still_on = this.read_with(cx, |s, _| moved_to.is_some() && s.open_note_id() == moved_to.as_deref());
            if !back || !still_on.unwrap_or(false) {
                return;
            }
            close_modal(win, Modal::Trash, cx);
            if let Ok(reopen) = this.update(cx, |s, cx| s.open(id, cx)) {
                let _ = reopen.await;
            }
        })
        .detach();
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

    /// Restores a revision of the open note under a hold, so words still on their way land first and none land on
    /// the restored draft. Resolves when done, whatever the outcome.
    pub fn restore_revision(&mut self, revision_id: String, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        let Some(note_id) = self.open_note_id().map(String::from).filter(|id| !self.deleting.contains(id)) else {
            return Task::ready(());
        };
        self.open_seq += 1;
        let seq = self.open_seq;
        let win = window.window_handle();
        let saves = Models::get(cx).saves.clone();
        cx.spawn(async move |this, cx| {
            let restored: Result<(), Failure> = async {
                saves.update(cx, |s, cx| s.wait_hold(&note_id, cx)).await;
                if !still_opening(&this, seq, &note_id, cx) {
                    return Ok(());
                }
                this.update(cx, |s, cx| s.flush_open_editor(cx))?.await?;
                if !still_opening(&this, seq, &note_id, cx) {
                    return Ok(());
                }
                let held_id = note_id.clone();
                saves
                    .update(cx, |s, cx| {
                        s.hold(held_id, cx, async move |cx| {
                            if !still_opening(&this, seq, &note_id, cx) {
                                return Ok(());
                            }
                            let ids = (note_id.clone(), revision_id);
                            let note = cx.update(|cx| Services::query(cx, move |s| s.db.restore_revision(&ids.0, &ids.1))).await?;
                            let meta = note.meta.clone();
                            cx.update(|cx| Models::cloned(cx).library.update(cx, |lib, cx| lib.upsert(meta, cx)));
                            this.update(cx, |s, cx| {
                                if s.open_note_id() == Some(note_id.as_str()) {
                                    s.show(note, cx);
                                }
                            })?;
                            close_modal(win, Modal::History, cx);
                            toast(cx, "Restored earlier draft");
                            Ok(())
                        })
                    })
                    .await
            }
            .await;
            if restored.is_err() {
                toast(cx, "That draft couldn’t be restored.");
            }
        })
    }

    /// Copies the open note, as stored once what was typed has landed, as Markdown-flavoured plain text.
    pub fn copy_note(&self, cx: &mut Context<Self>) {
        if self.scope.is_none() {
            return;
        }
        let flushed = self.flush_current(cx);
        cx.spawn(async move |this, cx| {
            flushed.await?;
            let Some(id) = this.read_with(cx, |s, _| s.open_note_id().map(String::from))? else {
                return Ok(());
            };
            let note = cx.update(|cx| Services::query(cx, move |s| s.db.get_note(&id))).await?;
            cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(export::markdownish(&note.doc))));
            Ok::<_, Failure>(())
        })
        .detach();
    }

    /// Exports the open note to an explicit path (used by file-dialog callback and harness tests).
    pub fn export_note_to_path(&self, format: ExportFormat, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(scope) = self.scope() {
            Self::export_to_path(scope.id.clone(), format, path, cx);
        }
    }

    fn export_to_path(note_id: String, format: ExportFormat, path: PathBuf, cx: &mut Context<Self>) {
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
                toast(cx, "That note couldn’t be exported.");
            }
        })
        .detach();
    }

    /// Stores the open note, then opens the native save dialog (or browser print dialog for PDF) to export it.
    pub fn export_note(&self, format: ExportFormat, cx: &mut Context<Self>) {
        if format == ExportFormat::Pdf {
            self.export_pdf(cx);
            return;
        }
        let Some(scope) = self.scope() else {
            return;
        };
        let note_id = scope.id.clone();
        let title = scope.note.read(cx).note.meta.title.clone();
        let default_name = format!("{}.{}", export::sanitize_filename(&title), format.extension());
        let dir = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        let flushed = self.flush_current(cx);
        cx.spawn(async move |this, cx| {
            flushed.await?;
            let receiver = this.update(cx, |_, cx| cx.prompt_for_new_path(&dir, Some(&default_name)))?;
            if let Ok(Ok(Some(path))) = receiver.await {
                this.update(cx, |_, cx| Self::export_to_path(note_id, format, path, cx))?;
            }
            Ok::<_, Failure>(())
        })
        .detach();
    }

    /// Writes styled HTML for the open note, as stored once what was typed has landed, to a temp `.html` file and
    /// opens it in the browser print dialog.
    pub fn export_pdf(&self, cx: &mut Context<Self>) {
        let Some(id) = self.open_note_id().map(String::from) else {
            return;
        };
        let t = theme(cx);
        let flushed = self.flush_current(cx);
        cx.spawn(async move |_, cx| {
            let written = async {
                flushed.await?;
                let task = cx.update(|cx| {
                    Services::query(cx, move |s| {
                        let note = s.db.get_note(&id)?;
                        export::write_pdf_html_temp(&note.meta.title, &note.doc, &t)
                    })
                });
                task.await
            }
            .await;
            match written {
                Ok(path) => cx.update(|cx| cx.open_url(&format!("file://{}", path.display()))),
                Err(_) => toast(cx, "That note couldn’t be exported."),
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

    /// Stores the open note, then prompts for a Markdown file and imports it into `folder_id`.
    pub fn import_markdown(&mut self, folder_id: Option<String>, cx: &mut Context<Self>) {
        let flushed = self.flush_current(cx);
        cx.spawn(async move |this, cx| {
            flushed.await?;
            let receiver = this.update(cx, |_, cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Import Markdown".into()),
                })
            })?;
            if let Ok(Ok(Some(mut paths))) = receiver.await {
                if let Some(path) = paths.pop() {
                    this.update(cx, |s, cx| s.import_markdown_from_path(path, folder_id, cx))?;
                }
            }
            Ok::<_, Failure>(())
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

    /// Stores the open note, then prompts for a destination folder and exports all notes (or `folder_id`) as Markdown.
    pub fn export_all_markdown(&self, folder_id: Option<String>, cx: &mut Context<Self>) {
        let flushed = self.flush_current(cx);
        cx.spawn(async move |this, cx| {
            flushed.await?;
            let receiver = this.update(cx, |_, cx| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some("Export notes to folder".into()),
                })
            })?;
            if let Ok(Ok(Some(mut paths))) = receiver.await {
                if let Some(dir) = paths.pop() {
                    this.update(cx, |s, cx| s.export_all_markdown_to_dir(dir, folder_id, cx))?;
                }
            }
            Ok::<_, Failure>(())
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

fn close_modal(win: AnyWindowHandle, modal: Modal, cx: &mut AsyncApp) {
    let _ = win.update(cx, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| {
            l.close(|layer| *layer == Layer::Modal(modal.clone()), window, cx);
        });
    });
}
