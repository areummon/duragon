//! Undo history: a port of prosemirror-history as Tiptap's UndoRedo configures it (depth 100,
//! `newGroupDelay` 500, no `historyPreserveItems`). Items hold the inverse of each step and its forward map; an event
//! starts at the item that carries a selection bookmark. Grouping, adjacency, `addToHistory: false` edits and the
//! rebasing of stored steps over them follow the source exactly.
use std::sync::{Arc, OnceLock};

use crate::mapping::{Assoc, Mapping, StepMap};
use crate::pos::Pos;
use crate::state::{near_at, Bookmark, EditorState};
use crate::step::Step;
use crate::tx::{Origin, Transaction};

pub const GROUP_DELAY_MS: u64 = 500;
const DEPTH: usize = 100;
const DEPTH_OVERFLOW: usize = 20;

#[derive(Clone, Debug)]
struct Item {
    map: StepMap,
    step: Option<Step>,
    selection: Option<Bookmark>,
    mirror_offset: Option<usize>,
}

impl Item {
    fn map_only(map: StepMap) -> Self {
        Self { map, step: None, selection: None, mirror_offset: None }
    }

    /// `Item.merge`: this item (older) with `other` (newer, no selection of its own) as one item.
    fn merge(&self, other: &Item) -> Option<Item> {
        let (Some(mine), Some(theirs)) = (&self.step, &other.step) else { return None };
        if other.selection.is_some() {
            return None;
        }
        let step = theirs.merge(mine)?;
        Some(Item { map: step.step_map().invert(), step: Some(step), selection: self.selection, mirror_offset: None })
    }
}

fn empty_items() -> Arc<Vec<Arc<Item>>> {
    static EMPTY: OnceLock<Arc<Vec<Arc<Item>>>> = OnceLock::new();
    Arc::clone(EMPTY.get_or_init(|| Arc::new(Vec::new())))
}

#[derive(Clone, Debug)]
struct Branch {
    items: Arc<Vec<Arc<Item>>>,
    event_count: usize,
}

impl Default for Branch {
    fn default() -> Self {
        Self { items: empty_items(), event_count: 0 }
    }
}

struct Popped {
    remaining: Branch,
    transform: Transaction,
    selection: Bookmark,
}

impl Branch {
    fn remapping(&self, from: usize, to: usize) -> Mapping {
        let mut maps = Mapping::new();
        for (i, item) in self.items.iter().enumerate().take(to).skip(from) {
            let mirror = item.mirror_offset.filter(|&m| i >= from + m).map(|m| maps.maps().len() - m);
            maps.append_map(item.map.clone(), mirror);
        }
        maps
    }

    /// `Branch.popEvent`: the transaction undoing the newest event, rebased over any maps recorded since.
    fn pop_event(&self, state: &EditorState, origin: Origin, time_ms: u64) -> Option<Popped> {
        if self.event_count == 0 {
            return None;
        }
        let mut end = self.items.len();
        loop {
            end -= 1;
            if self.items[end].selection.is_some() {
                break;
            }
        }
        let mut remap: Option<Mapping> = None;
        let mut map_from = 0usize;
        let mut transform = state.tr(origin, time_ms);
        let (mut add_after, mut add_before): (Vec<Arc<Item>>, Vec<Arc<Item>>) = (Vec::new(), Vec::new());
        let mut selection = None;
        let mut remaining = None;
        let mut any_step_failed = false;
        for i in (0..self.items.len()).rev() {
            let item = &self.items[i];
            let Some(step) = &item.step else {
                if remap.is_none() {
                    let r = self.remapping(end, i + 1);
                    map_from = r.maps().len();
                    remap = Some(r);
                }
                map_from -= 1;
                add_before.push(Arc::clone(item));
                continue;
            };
            match remap.as_mut() {
                Some(remap) => {
                    add_before.push(Arc::new(Item::map_only(item.map.clone())));
                    let mut map = None;
                    if let Some(mapped) = step.map(&remap.view_from(map_from)) {
                        if transform.step(mapped).is_ok() {
                            if let Some(m) = transform.last_map().cloned() {
                                add_after.push(Arc::new(Item {
                                    map: m.clone(),
                                    step: None,
                                    selection: None,
                                    mirror_offset: Some(add_after.len() + add_before.len()),
                                }));
                                map = Some(m);
                            }
                        } else {
                            any_step_failed = true;
                        }
                    }
                    map_from -= 1;
                    if let Some(m) = map {
                        remap.append_map(m, Some(map_from));
                    }
                }
                None => {
                    if transform.step(step.clone()).is_err() {
                        any_step_failed = true;
                    }
                }
            }
            if let Some(sel) = item.selection {
                selection = Some(match &remap {
                    Some(r) => sel.map(&r.view_from(map_from)),
                    None => sel,
                });
                let mut items = Vec::with_capacity(end + add_before.len() + add_after.len());
                items.extend(self.items[..end].iter().cloned());
                items.extend(add_before.into_iter().rev());
                items.extend(add_after);
                remaining = Some(Branch { items: Arc::new(items), event_count: self.event_count - 1 });
                break;
            }
        }
        if any_step_failed && !transform.doc_changed() {
            return None;
        }
        Some(Popped { remaining: remaining?, transform, selection: selection? })
    }

    /// `Branch.addTransform`: the inverses of the transaction's steps as items, merged with the last one where the
    /// steps allow, `selection` marking the start of a new event.
    fn add_transform(&self, tr: &Transaction, selection: Option<Bookmark>) -> Branch {
        let mut selection = selection;
        let mut event_count = self.event_count;
        let mut items = Vec::with_capacity(self.items.len() + tr.steps().len());
        items.extend(self.items.iter().cloned());
        let mut old_len = items.len();
        for (i, (step, doc)) in tr.steps().iter().zip(tr.step_docs()).enumerate() {
            let inverse = step.invert(doc);
            let mut item = Item { map: tr.mapping().maps()[i].clone(), step: Some(inverse), selection, mirror_offset: None };
            if let Some(merged) = items.last().and_then(|l| l.merge(&item)) {
                item = merged;
                items.pop();
                if i == 0 {
                    old_len = old_len.saturating_sub(1);
                }
            }
            items.push(Arc::new(item));
            if selection.is_some() {
                event_count += 1;
                selection = None;
            }
        }
        let overflow = event_count.saturating_sub(DEPTH);
        if overflow > DEPTH_OVERFLOW {
            let cut = cut_off_index(&items[..old_len], overflow);
            items.drain(..cut);
            event_count -= overflow;
        }
        Branch { items: Arc::new(items), event_count }
    }

    fn add_maps(&self, maps: &[StepMap]) -> Branch {
        if self.event_count == 0 || maps.is_empty() {
            return self.clone();
        }
        let mut items = Vec::with_capacity(self.items.len() + maps.len());
        items.extend(self.items.iter().cloned());
        items.extend(maps.iter().map(|m| Arc::new(Item::map_only(m.clone()))));
        Branch { items: Arc::new(items), event_count: self.event_count }
    }
}

fn cut_off_index(items: &[Arc<Item>], mut n: usize) -> usize {
    for (i, item) in items.iter().enumerate() {
        if item.selection.is_some() {
            if n == 0 {
                return i;
            }
            n -= 1;
        }
    }
    0
}

#[derive(Clone, Debug)]
enum SmallRanges {
    Inline { data: [u32; 4], len: u8 },
    Heap(Vec<u32>),
}

impl SmallRanges {
    fn new() -> Self {
        Self::Inline { data: [0; 4], len: 0 }
    }
    fn push_pair(&mut self, a: u32, b: u32) {
        match self {
            Self::Inline { data, len } => {
                let n = usize::from(*len);
                if n + 2 <= 4 {
                    data[n] = a;
                    data[n + 1] = b;
                    *len += 2;
                } else {
                    let mut v = Vec::with_capacity(n + 2);
                    v.extend_from_slice(&data[..n]);
                    v.push(a);
                    v.push(b);
                    *self = Self::Heap(v);
                }
            }
            Self::Heap(v) => {
                v.push(a);
                v.push(b);
            }
        }
    }
    fn is_empty(&self) -> bool {
        self.as_slice().is_empty()
    }
    fn as_slice(&self) -> &[u32] {
        match self {
            Self::Inline { data, len } => &data[..usize::from(*len)],
            Self::Heap(v) => v,
        }
    }
}

/// The history state: both branches plus what grouping needs (`HistoryState` in the source).
#[derive(Clone, Debug)]
pub struct History {
    done: Branch,
    undone: Branch,
    prev_ranges: Option<SmallRanges>,
    prev_time: u64,
    prev_composition: i64,
}

impl Default for History {
    fn default() -> Self {
        Self { done: Branch::default(), undone: Branch::default(), prev_ranges: None, prev_time: 0, prev_composition: -1 }
    }
}

fn ranges_for(maps: &[StepMap]) -> SmallRanges {
    let mut result = SmallRanges::new();
    for m in maps.iter().rev() {
        m.for_each(|_, _, from, to| result.push_pair(from, to));
        if !result.is_empty() {
            break;
        }
    }
    result
}

fn map_ranges(ranges: Option<&SmallRanges>, mapping: &Mapping) -> Option<SmallRanges> {
    let ranges = ranges?;
    let mut result = SmallRanges::new();
    for pair in ranges.as_slice().chunks(2) {
        let (from, to) = (mapping.map(Pos::new(pair[0]), Assoc::After), mapping.map(Pos::new(pair[1]), Assoc::Before));
        if from <= to {
            result.push_pair(from.get(), to.get());
        }
    }
    Some(result)
}

fn is_adjacent_to(tr: &Transaction, prev_ranges: Option<&SmallRanges>) -> bool {
    let Some(prev) = prev_ranges else { return false };
    if !tr.doc_changed() {
        return true;
    }
    let prev = prev.as_slice();
    let mut adjacent = false;
    tr.mapping().maps()[0].for_each(|start, end, _, _| {
        for pair in prev.chunks(2) {
            if start <= pair[1] && end >= pair[0] {
                adjacent = true;
            }
        }
    });
    adjacent
}

/// `selectionFromChanges`: where the selection goes after undoing, the end of the first changed range.
fn selection_from_changes(state: &EditorState, tr: &Transaction) -> crate::state::Selection {
    for (i, step) in tr.steps().iter().enumerate() {
        let mut pos: i64 = -1;
        tr.mapping().maps()[i].for_each(|_, end, _, _| pos = i64::from(end));
        if pos < 0 {
            if let Step::AddMark { to, .. } | Step::RemoveMark { to, .. } = step {
                pos = i64::from(to.get());
            }
        }
        if pos > -1 {
            return near_at(&state.doc, Pos::new(pos as u32), 1);
        }
    }
    state.selection
}

impl History {
    pub fn undo_depth(&self) -> usize {
        self.done.event_count
    }
    pub fn redo_depth(&self) -> usize {
        self.undone.event_count
    }

    /// `applyTransaction`: the history after `tr`, applied to `state` (the state before `tr`).
    pub(crate) fn apply(&self, state: &EditorState, tr: &Transaction) -> History {
        let closes = tr.closes_history_group();
        if tr.steps().is_empty() {
            return if closes {
                History { done: self.done.clone(), undone: self.undone.clone(), prev_ranges: None, prev_time: 0, prev_composition: -1 }
            } else {
                self.clone()
            };
        }
        let prev_ranges_ref = if closes { None } else { self.prev_ranges.as_ref() };
        let prev_time = if closes { 0 } else { self.prev_time };
        let prev_composition = if closes { -1 } else { self.prev_composition };
        let appended = tr.appended();
        if let Some(root) = appended.filter(|r| r.history_redo.is_some()) {
            // Appended to an undo or redo: the change joins the other branch without a new event.
            return if root.history_redo == Some(true) {
                History {
                    done: self.done.add_transform(tr, None),
                    undone: self.undone.clone(),
                    prev_ranges: Some(ranges_for(tr.mapping().maps())),
                    prev_time,
                    prev_composition,
                }
            } else {
                History {
                    done: self.done.clone(),
                    undone: self.undone.add_transform(tr, None),
                    prev_ranges: None,
                    prev_time,
                    prev_composition,
                }
            };
        }
        if tr.add_to_history() && appended.is_none_or(|r| r.recorded) {
            let composition = tr.composition();
            let new_group = prev_time == 0
                || (appended.is_none()
                    && Some(prev_composition) != composition
                    && (prev_time + GROUP_DELAY_MS < tr.time_ms() || !is_adjacent_to(tr, prev_ranges_ref)));
            let prev_ranges = if appended.is_some() { map_ranges(prev_ranges_ref, tr.mapping()) } else { Some(ranges_for(tr.mapping().maps())) };
            return History {
                done: self.done.add_transform(tr, new_group.then(|| state.selection.bookmark())),
                undone: Branch::default(),
                prev_ranges,
                prev_time: tr.time_ms(),
                prev_composition: composition.unwrap_or(prev_composition),
            };
        }
        History {
            done: self.done.add_maps(tr.mapping().maps()),
            undone: self.undone.add_maps(tr.mapping().maps()),
            prev_ranges: map_ranges(prev_ranges_ref, tr.mapping()),
            prev_time,
            prev_composition,
        }
    }

    /// `histTransaction`: the transaction that undoes (or redoes) the newest event, with the history it leaves.
    /// Returns `None` when none of the event's steps could apply (E1b N2), leaving the history event unconsumed.
    pub(crate) fn hist_transaction(&self, state: &EditorState, redo: bool, time_ms: u64) -> Option<Transaction> {
        let origin = if redo { Origin::Redo } else { Origin::Undo };
        let pop = (if redo { &self.undone } else { &self.done }).pop_event(state, origin, time_ms)?;
        let selection = pop.selection.resolve(pop.transform.doc());
        let bookmark = selection_from_changes(state, &pop.transform).bookmark();
        let added = (if redo { &self.done } else { &self.undone }).add_transform(&pop.transform, Some(bookmark));
        let (done, undone) = if redo { (added, pop.remaining) } else { (pop.remaining, added) };
        let mut tr = pop.transform;
        tr.set_selection(selection);
        tr.set_history_state(History { done, undone, prev_ranges: None, prev_time: 0, prev_composition: -1 }, redo);
        Some(tr)
    }
}
