//! Debounced-save backend queue (design 3.3, spec 7.3, `src/lib/state/saves.ts`).
//!
//! Outlives `NoteScope` so switching notes or deleting a note never drops an in-flight write.
//! One save in flight per note; last write wins; failures toast once per streak and retry after 3000ms.
//! `hold` gives one operation (delete, revision restore) a note to itself: what waits is stored first, and writes
//! that arrive while it runs are refused.
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::channel::oneshot;
use gpui_kit::{AsyncApp, Context, Task, WeakEntity};

use super::Models;
use crate::services::{Failure, Services};

pub const SAVE_DEBOUNCE_MS: u64 = 600;
const RETRY_MS: u64 = 3000;
const SAVE_FAIL_TOAST: &str = "Your last words couldn’t be saved. Trying again.";

#[derive(Clone, Debug)]
pub struct SaveDoc {
    pub title: String,
    pub json: String,
    pub plain: String,
}

/// One note's writes and holds. Dropped once nothing waits on it.
#[derive(Default)]
struct Slot {
    /// The newest words not yet written.
    pending: Option<SaveDoc>,
    in_flight: bool,
    /// Dropping it cancels the retry.
    retry: Option<Task<()>>,
    /// `flushed` callers, told whether the write they waited on landed.
    flushed: Vec<oneshot::Sender<bool>>,
    /// Holds queued or running. The first runs; each later one waits for its turn.
    holds: usize,
    turns: VecDeque<oneshot::Sender<()>>,
    /// `wait_hold` callers, woken once no hold is left.
    released: Vec<oneshot::Sender<()>>,
    /// The running hold has stored everything and refuses new writes.
    refusing: bool,
}

impl Slot {
    fn busy(&self) -> bool {
        self.pending.is_some() || self.in_flight
    }

    fn unused(&self) -> bool {
        !self.busy() && self.retry.is_none() && self.flushed.is_empty() && self.holds == 0 && self.released.is_empty()
    }

    fn tell_flushed(&mut self, landed: bool) {
        for tx in self.flushed.drain(..) {
            let _ = tx.send(landed);
        }
    }
}

#[derive(Default)]
pub struct Saves {
    notes: HashMap<String, Slot>,
    failing: bool,
    /// Per-note write generation shared with background writes so a synchronous close flush cannot be overwritten
    /// by an older in-flight write that reaches SQLite later.
    write_gate: Arc<Mutex<HashMap<String, u64>>>,
}

fn save_failed() -> Failure {
    anyhow::anyhow!("the note's last words couldn't be saved").into()
}

impl Saves {
    /// Queues `doc` for `note_id` (last write wins) and starts a write if none is in flight.
    /// Returns false, keeping nothing, while a hold refuses writes to the note.
    pub fn put(&mut self, note_id: String, doc: SaveDoc, cx: &mut Context<Self>) -> bool {
        let slot = self.notes.entry(note_id.clone()).or_default();
        if slot.refusing {
            return false;
        }
        slot.pending = Some(doc);
        if !slot.in_flight {
            self.kick(note_id, cx);
        }
        true
    }

    pub fn is_busy(&self, note_id: &str) -> bool {
        self.notes.get(note_id).is_some_and(Slot::busy)
    }

    /// Stores what waits for `note_id` now, skipping any retry delay, and resolves once it has landed.
    /// Fails when that write fails. Resolves at once while a hold refuses writes.
    pub fn flushed(&mut self, note_id: &str, cx: &mut Context<Self>) -> Task<Result<(), Failure>> {
        let Some(slot) = self.notes.get_mut(note_id) else {
            return Task::ready(Ok(()));
        };
        if slot.refusing || !slot.busy() {
            return Task::ready(Ok(()));
        }
        let (tx, rx) = oneshot::channel();
        slot.flushed.push(tx);
        if !slot.in_flight {
            self.kick(note_id.to_string(), cx);
        }
        cx.spawn(async move |_, _| match rx.await {
            Ok(true) => Ok(()),
            _ => Err(save_failed()),
        })
    }

    /// Resolves once no hold on `note_id` is queued or running.
    pub fn wait_hold(&mut self, note_id: &str, cx: &mut Context<Self>) -> Task<()> {
        let Some(slot) = self.notes.get_mut(note_id).filter(|s| s.holds > 0) else {
            return Task::ready(());
        };
        let (tx, rx) = oneshot::channel();
        slot.released.push(tx);
        cx.spawn(async move |_, _| {
            let _ = rx.await;
        })
    }

    /// Runs `work` with `note_id` to itself, after earlier holds on it. Everything waiting for the note is stored
    /// first (a failed write fails the hold without running `work`); writes are refused until `work` is done.
    /// The hold runs to the end even when the returned task is dropped, so it always lets the note go.
    pub fn hold<T: 'static>(
        &mut self,
        note_id: String,
        cx: &mut Context<Self>,
        work: impl AsyncFnOnce(&mut AsyncApp) -> Result<T, Failure> + 'static,
    ) -> Task<Result<T, Failure>> {
        let slot = self.notes.entry(note_id.clone()).or_default();
        slot.holds += 1;
        let turn = (slot.holds > 1).then(|| {
            let (tx, rx) = oneshot::channel();
            slot.turns.push_back(tx);
            rx
        });
        let (done_tx, done_rx) = oneshot::channel();
        cx.spawn(async move |this, cx| {
            if let Some(turn) = turn {
                let _ = turn.await;
            }
            let outcome = match Self::drain(&this, &note_id, cx).await {
                Ok(()) => work(cx).await,
                Err(e) => Err(e),
            };
            let _ = this.update(cx, |saves, _| saves.release(&note_id));
            let _ = done_tx.send(outcome);
        })
        .detach();
        cx.spawn(async move |_, _| done_rx.await.unwrap_or_else(|_| Err(anyhow::anyhow!("the app closed").into())))
    }

    /// Window close: writes the words of every note that is not held, `last` (the open editor's unsaved words) included,
    /// straight to the database. A write queued on the background executor might not finish before the process exits.
    /// A write already out is not waited for.
    pub fn store_all_now(&mut self, last: Option<(String, SaveDoc)>, cx: &mut Context<Self>) {
        if let Some((note_id, doc)) = last {
            let slot = self.notes.entry(note_id).or_default();
            if !slot.refusing {
                slot.pending = Some(doc);
            }
        }
        let Some(services) = cx.try_global::<Services>() else { return };
        let mut gate = self.write_gate.lock().unwrap_or_else(|e| e.into_inner());
        for (note_id, slot) in &mut self.notes {
            if slot.refusing {
                continue;
            }
            slot.retry = None;
            if let Some(doc) = slot.pending.take() {
                *gate.entry(note_id.clone()).or_insert(0) += 1;
                let _ = services.db.save_note_raw(note_id, &doc.title, &doc.json, &doc.plain);
            }
        }
    }

    /// Drops what waits for a note that is gone, so nothing retries a write to it and a write still out lands nowhere.
    pub fn forget(&mut self, note_id: &str) {
        if let Some(slot) = self.notes.get_mut(note_id) {
            slot.pending = None;
            slot.retry = None;
            slot.in_flight = false;
            slot.tell_flushed(false);
        }
        self.tidy(note_id);
    }

    /// Stores until nothing waits, then starts refusing writes in the same turn so none slips in between.
    async fn drain(this: &WeakEntity<Self>, note_id: &str, cx: &mut AsyncApp) -> Result<(), Failure> {
        loop {
            let flushed = this.update(cx, |saves, cx| {
                if saves.is_busy(note_id) {
                    return Some(saves.flushed(note_id, cx));
                }
                saves.notes.entry(note_id.to_string()).or_default().refusing = true;
                None
            })?;
            match flushed {
                Some(f) => f.await?,
                None => return Ok(()),
            }
        }
    }

    fn release(&mut self, note_id: &str) {
        let Some(slot) = self.notes.get_mut(note_id) else { return };
        slot.refusing = false;
        slot.holds -= 1;
        if let Some(next) = slot.turns.pop_front() {
            let _ = next.send(());
        } else if slot.holds == 0 {
            for tx in slot.released.drain(..) {
                let _ = tx.send(());
            }
        }
        self.tidy(note_id);
    }

    fn tidy(&mut self, note_id: &str) {
        if self.notes.get(note_id).is_some_and(Slot::unused) {
            self.notes.remove(note_id);
        }
    }

    fn kick(&mut self, note_id: String, cx: &mut Context<Self>) {
        let Some(slot) = self.notes.get_mut(&note_id) else { return };
        slot.retry = None;
        let Some(doc) = slot.pending.take() else {
            slot.tell_flushed(true);
            self.tidy(&note_id);
            return;
        };
        slot.in_flight = true;
        let id_for_db = note_id.clone();
        let doc_for_db = doc.clone();
        let write_gate = self.write_gate.clone();
        let generation = write_gate.lock().unwrap_or_else(|e| e.into_inner()).get(&note_id).copied().unwrap_or(0);
        let task = Services::query(cx, move |s| {
            let gate = write_gate.lock().unwrap_or_else(|e| e.into_inner());
            if gate.get(&id_for_db).copied().unwrap_or(0) != generation {
                return Ok(None);
            }
            s.db.save_note_raw(&id_for_db, &doc_for_db.title, &doc_for_db.json, &doc_for_db.plain).map(Some)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |saves, cx| saves.landed(note_id, doc, result, cx));
        })
        .detach();
    }

    fn landed(
        &mut self,
        note_id: String,
        doc: SaveDoc,
        result: Result<Option<duragon_core::model::NoteMeta>, Failure>,
        cx: &mut Context<Self>,
    ) {
        // A slot forgotten while this write was out is not this write's to finish.
        let Some(slot) = self.notes.get_mut(&note_id).filter(|s| s.in_flight) else {
            return;
        };
        slot.in_flight = false;
        match result {
            Ok(Some(meta)) => {
                self.failing = false;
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
                self.kick(note_id, cx);
            }
            Ok(None) => self.kick(note_id, cx),
            // Newer words came in meanwhile: they are the ones to try.
            Err(_) if slot.pending.is_some() => self.kick(note_id, cx),
            Err(_) => {
                slot.pending = Some(doc);
                slot.tell_flushed(false);
                let retry_id = note_id.clone();
                slot.retry = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(RETRY_MS)).await;
                    let _ = this.update(cx, |saves, cx| {
                        let Some(slot) = saves.notes.get_mut(&retry_id) else { return };
                        // This task is the one running: detached, not dropped, so it is not cancelled under itself.
                        if let Some(me) = slot.retry.take() {
                            me.detach();
                        }
                        if !slot.in_flight && slot.pending.is_some() {
                            saves.kick(retry_id, cx);
                        }
                    });
                }));
                if !self.failing {
                    self.failing = true;
                    Models::cloned(cx).toasts.update(cx, |t, cx| t.show(SAVE_FAIL_TOAST, None, cx));
                }
            }
        }
    }
}
