//! Debounced-save backend queue (design 3.3, spec 7.3, `src/lib/state/saves.ts`).
//!
//! Outlives `NoteScope` so switching notes or deleting a note never drops an in-flight write.
//! One save in flight per note; last write wins; failures toast once per streak and retry after 3000ms.
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use futures::channel::oneshot;
use gpui_kit::{Context, Task};

use super::Models;
use crate::services::Services;

pub const SAVE_DEBOUNCE_MS: u64 = 600;
const RETRY_MS: u64 = 3000;
const SAVE_FAIL_TOAST: &str = "Your last words couldn’t be saved. Trying again.";

#[derive(Clone, Debug)]
pub struct SaveDoc {
    pub title: String,
    pub json: String,
    pub plain: String,
}

#[derive(Default)]
pub struct Saves {
    pending: HashMap<String, SaveDoc>,
    in_flight: HashSet<String>,
    waiters: HashMap<String, Vec<oneshot::Sender<()>>>,
    failing: bool,
}

impl Saves {
    /// Queues `doc` for `note_id` (last write wins) and starts a write if none is in flight.
    pub fn put(&mut self, note_id: String, doc: SaveDoc, cx: &mut Context<Self>) {
        self.pending.insert(note_id.clone(), doc);
        if !self.in_flight.contains(&note_id) {
            self.kick(note_id, cx);
        }
    }

    pub fn is_busy(&self, note_id: &str) -> bool {
        self.pending.contains_key(note_id) || self.in_flight.contains(note_id)
    }

    /// Resolves once all currently pending and in-flight writes for `note_id` have landed.
    pub fn flushed(&mut self, note_id: &str, cx: &mut Context<Self>) -> Task<()> {
        if !self.is_busy(note_id) {
            return Task::ready(());
        }
        let (tx, rx) = oneshot::channel();
        self.waiters.entry(note_id.to_string()).or_default().push(tx);
        cx.spawn(async move |_, _| {
            let _ = rx.await;
        })
    }

    fn wake_waiters(&mut self, note_id: &str) {
        if let Some(list) = self.waiters.remove(note_id) {
            for tx in list {
                let _ = tx.send(());
            }
        }
    }

    fn kick(&mut self, note_id: String, cx: &mut Context<Self>) {
        let Some(doc) = self.pending.remove(&note_id) else {
            self.wake_waiters(&note_id);
            return;
        };
        self.in_flight.insert(note_id.clone());
        let id_for_db = note_id.clone();
        let doc_for_db = doc.clone();
        let task = Services::query(cx, move |s| {
            s.db.save_note_raw(&id_for_db, &doc_for_db.title, &doc_for_db.json, &doc_for_db.plain)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let retry_id = this
                .update(cx, |saves, cx| {
                    saves.in_flight.remove(&note_id);
                    match result {
                        Ok(meta) => {
                            saves.failing = false;
                            let models = Models::get(cx).clone();
                            models.library.update(cx, |lib, cx| lib.upsert(meta.clone(), cx));
                            if let Some(scope) = models.session.read(cx).scope().cloned() {
                                if scope.id == note_id {
                                    scope.note.update(cx, |open, cx| {
                                        open.note.meta = meta;
                                        cx.notify();
                                    });
                                }
                            }
                            if saves.pending.contains_key(&note_id) {
                                saves.kick(note_id, cx);
                            } else {
                                saves.wake_waiters(&note_id);
                            }
                            None
                        }
                        Err(_) => {
                            saves.pending.entry(note_id.clone()).or_insert(doc);
                            if !saves.failing {
                                saves.failing = true;
                                Models::cloned(cx).toasts.update(cx, |t, cx| t.show(SAVE_FAIL_TOAST, None, cx));
                            }
                            Some(note_id)
                        }
                    }
                })
                .ok()
                .flatten();

            if let Some(note_id) = retry_id {
                cx.background_executor().timer(Duration::from_millis(RETRY_MS)).await;
                let _ = this.update(cx, |saves, cx| {
                    if !saves.in_flight.contains(&note_id) && saves.pending.contains_key(&note_id) {
                        saves.kick(note_id, cx);
                    }
                });
            }
        })
        .detach();
    }
}
