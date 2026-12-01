//! Step-inverting undo with 500ms grouping, rebased through quiet edits (ProseMirror's history, model only).
use crate::mapping::Assoc;
use crate::pos::Pos;
use crate::state::{EditorState, Selection};
use crate::step::Step;
use crate::tx::{Origin, Transaction};

pub const GROUP_DELAY_MS: u64 = 500;

#[derive(Clone, Debug)]
struct Event {
    /// Applying these in order undoes the event.
    undo: Vec<Step>,
    selection: Selection,
}

#[derive(Clone, Debug, Default)]
pub struct History {
    done: Vec<Event>,
    undone: Vec<Event>,
    prev_time: Option<u64>,
    /// Span touched by the last recorded change, in current doc coordinates.
    prev_span: Option<(u32, u32)>,
}

fn reversed(tr: &Transaction) -> Vec<Step> {
    tr.inverse_steps().iter().rev().cloned().collect()
}

/// `(from, to, new_len)` of what each step touched, in the coordinates of the doc the step applied to.
fn touched(s: &Step) -> (u32, u32, u32) {
    match s {
        Step::Replace { from, to, slice } => (from.get(), to.get(), slice.size()),
        Step::AddMark { from, to, .. } | Step::RemoveMark { from, to, .. } => (from.get(), to.get(), to.get() - from.get()),
        Step::SetType { pos, .. } => (pos.get(), pos.get() + 1, 1),
    }
}

impl History {
    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }
    pub fn undo_depth(&self) -> usize {
        self.done.len()
    }

    /// The transaction that undoes the last event, or `None` when there is none or it no longer applies.
    pub fn undo_tr(&self, state: &EditorState, time_ms: u64) -> Option<Transaction> {
        Self::replay(self.done.last()?, state, Origin::Undo, time_ms)
    }
    pub fn redo_tr(&self, state: &EditorState, time_ms: u64) -> Option<Transaction> {
        Self::replay(self.undone.last()?, state, Origin::Redo, time_ms)
    }

    fn replay(ev: &Event, state: &EditorState, origin: Origin, time_ms: u64) -> Option<Transaction> {
        let mut tr = state.tr(origin, time_ms);
        for s in &ev.undo {
            tr.step(s.clone()).ok()?;
        }
        // ProseMirror leaves a caret at the end of the range after a redo.
        tr.set_selection(if origin == Origin::Redo { Selection::cursor(ev.selection.head) } else { ev.selection });
        Some(tr)
    }

    /// The history after `tr`; `before` is the selection the state had when `tr` began.
    pub(crate) fn apply(&self, tr: &Transaction, before: &Selection) -> History {
        let mut h = self.clone();
        match tr.origin() {
            Origin::Undo => {
                if let Some(_ev) = h.done.pop() {
                    h.undone.push(Event { undo: reversed(tr), selection: *before });
                }
                h.prev_time = None;
                h.prev_span = None;
            }
            Origin::Redo => {
                if let Some(_ev) = h.undone.pop() {
                    h.done.push(Event { undo: reversed(tr), selection: *before });
                }
                h.prev_time = None;
                h.prev_span = None;
            }
            o if o.records_history() && tr.doc_changed() => {
                let adjacent = h.prev_span.map_or(true, |(lo, hi)| {
                    tr.steps().iter().any(|s| {
                        let (f, t, _) = touched(s);
                        f <= hi && t >= lo
                    })
                });
                let fresh = h.done.is_empty()
                    || tr.closes_history_group()
                    || h.prev_time.map_or(true, |p| p + GROUP_DELAY_MS < tr.time_ms())
                    || !adjacent;
                let mut span = if fresh { None } else { h.prev_span };
                for (s, m) in tr.steps().iter().zip(tr.mapping().maps()) {
                    span = span.map(|(lo, hi)| (m.map(Pos::new(lo), Assoc::Before).get(), m.map(Pos::new(hi), Assoc::After).get()));
                    let (f, _, n) = touched(s);
                    span = Some(span.map_or((f, f + n), |(lo, hi)| (lo.min(f), hi.max(f + n))));
                }
                if fresh {
                    h.done.push(Event { undo: reversed(tr), selection: *before });
                } else if let Some(last) = h.done.last_mut() {
                    let mut steps = reversed(tr);
                    steps.append(&mut last.undo);
                    last.undo = steps;
                }
                h.undone.clear();
                h.prev_time = Some(tr.time_ms());
                h.prev_span = span;
            }
            _ if tr.doc_changed() => {
                // Quiet and normalizing edits are not undone, but the stored steps must follow them.
                for ev in h.done.iter_mut().chain(h.undone.iter_mut()) {
                    ev.undo = ev.undo.iter().filter_map(|s| s.map(tr.mapping())).collect();
                }
                h.prev_span = h.prev_span.map(|(lo, hi)| {
                    (tr.mapping().map(Pos::new(lo), Assoc::Before).get(), tr.mapping().map(Pos::new(hi), Assoc::After).get())
                });
            }
            _ => {}
        }
        h
    }
}
