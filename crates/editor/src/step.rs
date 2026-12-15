//! Steps: the only way a document changes. A port of prosemirror-transform's `ReplaceStep`, `ReplaceAroundStep`,
//! `AddMarkStep`, `RemoveMarkStep` and the `MarkSetStep` their inverses use, with the same maps, inverses, rebasing
//! (`map`) and merging, so history built on them behaves as ProseMirror's does.
//!
//! Not ported because the editor never makes them: `AttrStep`, `DocAttrStep` and the node-mark steps. A node's attrs
//! change through `ReplaceAroundStep` (`setNodeMarkup`), as Tiptap's `updateAttributes` does.
use crate::mapping::{Assoc, MapResult, StepMap};
use crate::node::{Fragment, Node};
use crate::pos::Pos;
use crate::schema::Mark;
use crate::slice::{err, replace};
pub use crate::slice::{Slice, StepError};

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Replace { from: Pos, to: Pos, slice: Slice, structure: bool },
    ReplaceAround { from: Pos, to: Pos, gap_from: Pos, gap_to: Pos, slice: Slice, insert: u32, structure: bool },
    AddMark { from: Pos, to: Pos, mark: Mark },
    RemoveMark { from: Pos, to: Pos, mark: Mark },
    /// The inverse of a mark step over several inline nodes: add and remove steps applied in order.
    MarkSet(Vec<Step>),
}

fn map_fragment(frag: &Fragment, f: &dyn Fn(&Node, &Node) -> Node, parent: &Node) -> Fragment {
    Fragment::from_vec(
        frag.iter()
            .map(|c| {
                let c = if c.content_size() > 0 { c.copy(map_fragment(c.content(), f, c)) } else { c.clone() };
                if c.is_inline() { f(&c, parent) } else { c }
            })
            .collect(),
    )
}

fn marked(doc: &Node, from: Pos, to: Pos, f: &dyn Fn(&Node, &Node) -> Node) -> Result<Node, StepError> {
    let old = doc.slice(from, to).map_err(|e| StepError(e.to_string()))?;
    let r = doc.resolve(from).map_err(|e| StepError(e.to_string()))?;
    let parent = r.node(r.shared_depth(to)).clone();
    let slice = Slice::new(map_fragment(&old.content, f, &parent), old.open_start, old.open_end);
    replace(doc, from, to, &slice)
}

/// Whether any content, not just structure, lies between `from` and `to` (ProseMirror's `contentBetween`).
fn content_between(doc: &Node, from: Pos, to: Pos) -> bool {
    let Ok(r) = doc.resolve(from) else { return true };
    let mut dist = i64::from(to.get()) - i64::from(from.get());
    let mut depth = r.depth();
    while dist > 0 && depth > 0 && r.index_after(depth) == r.node(depth).child_count() {
        depth -= 1;
        dist -= 1;
    }
    if dist > 0 {
        let mut next = r.node(depth).maybe_child(r.index_after(depth)).cloned();
        while dist > 0 {
            match next {
                Some(n) if !n.is_leaf() => next = n.first_child().cloned(),
                _ => return true,
            }
            dist -= 1;
        }
    }
    false
}

pub(crate) fn push_mark_step(is_add: bool, from: Pos, to: Pos, mark: &Mark, target: &mut Vec<Step>) {
    if let Some(last) = target.last_mut() {
        match last {
            Step::AddMark { to: lt, mark: lm, .. } if is_add && *lt == from && lm == mark => {
                *lt = to;
                return;
            }
            Step::RemoveMark { to: lt, mark: lm, .. } if !is_add && *lt == from && lm == mark => {
                *lt = to;
                return;
            }
            _ => {}
        }
    }
    target.push(if is_add {
        Step::AddMark { from, to, mark: mark.clone() }
    } else {
        Step::RemoveMark { from, to, mark: mark.clone() }
    });
}

fn mark_steps(mut steps: Vec<Step>) -> Step {
    match (steps.len(), steps.pop()) {
        (1, Some(only)) => only,
        (_, Some(last)) => {
            steps.push(last);
            Step::MarkSet(steps)
        }
        (_, None) => Step::MarkSet(steps),
    }
}

impl Step {
    pub(crate) fn replace(from: Pos, to: Pos, slice: Slice) -> Step {
        Step::Replace { from, to, slice, structure: false }
    }

    pub fn apply(&self, doc: &Node) -> Result<Node, StepError> {
        match self {
            Step::Replace { from, to, slice, structure } => {
                if *structure && content_between(doc, *from, *to) {
                    return err("Structure replace would overwrite content");
                }
                replace(doc, *from, *to, slice)
            }
            Step::ReplaceAround { from, to, gap_from, gap_to, slice, insert, structure } => {
                if *structure && (content_between(doc, *from, *gap_from) || content_between(doc, *gap_to, *to)) {
                    return err("Structure gap-replace would overwrite content");
                }
                let gap = doc.slice(*gap_from, *gap_to).map_err(|e| StepError(e.to_string()))?;
                if gap.open_start > 0 || gap.open_end > 0 {
                    return err("Gap is not a flat range");
                }
                let Some(inserted) = slice.insert_at(*insert, &gap.content) else { return err("Content does not fit in gap") };
                replace(doc, *from, *to, &inserted)
            }
            Step::AddMark { from, to, mark } => marked(doc, *from, *to, &|n, parent| {
                if !n.ty().is_atom() || !parent.ty().allows_marks() {
                    return n.clone();
                }
                n.with_marks(n.marks().with(mark))
            }),
            Step::RemoveMark { from, to, mark } => marked(doc, *from, *to, &|n, _| n.with_marks(n.marks().without(mark))),
            Step::MarkSet(steps) => steps.iter().try_fold(doc.clone(), |d, s| s.apply(&d)),
        }
    }

    pub fn step_map(&self) -> StepMap {
        match self {
            Step::Replace { from, to, slice, .. } => StepMap::new(vec![(from.get(), to.get() - from.get(), slice.size())]),
            Step::ReplaceAround { from, to, gap_from, gap_to, slice, insert, .. } => StepMap::new(vec![
                (from.get(), gap_from.get() - from.get(), *insert),
                (gap_to.get(), to.get() - gap_to.get(), slice.size() - insert),
            ]),
            _ => StepMap::empty(),
        }
    }

    /// The step that undoes this one, given the doc it was applied to.
    pub(crate) fn invert(&self, doc: &Node) -> Step {
        match self {
            Step::Replace { from, to, slice, .. } => Step::replace(*from, Pos::new(from.get() + slice.size()), doc.slice(*from, *to).expect("an applied Replace resolved both ends")),
            Step::ReplaceAround { from, to, gap_from, gap_to, slice, insert, structure } => {
                let gap = gap_to.get() - gap_from.get();
                let removed = doc
                    .slice(*from, *to)
                    .expect("an applied ReplaceAround resolved both ends")
                    .remove_between(gap_from.get() - from.get(), gap_to.get() - from.get())
                    .expect("a ReplaceAroundStep that applied has a flat gap");
                Step::ReplaceAround {
                    from: *from,
                    to: Pos::new(from.get() + slice.size() + gap),
                    gap_from: Pos::new(from.get() + insert),
                    gap_to: Pos::new(from.get() + insert + gap),
                    slice: removed,
                    insert: gap_from.get() - from.get(),
                    structure: *structure,
                }
            }
            Step::AddMark { from, to, mark } => {
                let mut steps = Vec::new();
                doc.nodes_between(from.get(), to.get(), &mut |node, pos, _, _| {
                    if node.is_inline() && node.ty().is_atom() {
                        let added = node.marks().with(mark);
                        if added != *node.marks() {
                            let (f, t) = (from.get().max(pos), to.get().min(pos + node.size()));
                            push_mark_step(false, Pos::new(f), Pos::new(t), mark, &mut steps);
                            for m in node.marks().iter().filter(|m| !added.contains(m)) {
                                push_mark_step(true, Pos::new(f), Pos::new(t), m, &mut steps);
                            }
                        }
                    }
                    true
                });
                mark_steps(steps)
            }
            Step::RemoveMark { from, to, mark } => {
                let mut steps = Vec::new();
                doc.nodes_between(from.get(), to.get(), &mut |node, pos, _, _| {
                    if node.is_inline() && node.ty().is_atom() && node.marks().contains(mark) {
                        push_mark_step(true, Pos::new(from.get().max(pos)), Pos::new(to.get().min(pos + node.size())), mark, &mut steps);
                    }
                    true
                });
                mark_steps(steps)
            }
            Step::MarkSet(steps) => Step::MarkSet(steps.iter().map(|s| s.invert(doc)).collect()),
        }
    }

    /// The step rebased over `m`; `None` when what it touched is gone.
    pub fn map(&self, m: &impl Mappable) -> Option<Step> {
        match self {
            Step::Replace { from, to, slice, structure } => {
                let t = m.map_result(*to, Assoc::Before);
                let f = m.map_result(*from, Assoc::After);
                if f.deleted_across() && t.deleted_across() {
                    return None;
                }
                Some(Step::Replace { from: f.pos, to: f.pos.max(t.pos), slice: slice.clone(), structure: *structure })
            }
            Step::ReplaceAround { from, to, gap_from, gap_to, slice, insert, structure } => {
                let f = m.map_result(*from, Assoc::After);
                let t = m.map_result(*to, Assoc::Before);
                let gf = if from == gap_from { f.pos } else { m.map(*gap_from, Assoc::Before) };
                let gt = if to == gap_to { t.pos } else { m.map(*gap_to, Assoc::After) };
                if (f.deleted_across() && t.deleted_across()) || gf < f.pos || gt > t.pos || gf > gt {
                    return None;
                }
                Some(Step::ReplaceAround { from: f.pos, to: t.pos, gap_from: gf, gap_to: gt, slice: slice.clone(), insert: *insert, structure: *structure })
            }
            Step::AddMark { from, to, mark } | Step::RemoveMark { from, to, mark } => {
                let (f, t) = (m.map(*from, Assoc::After), m.map(*to, Assoc::Before));
                if f >= t {
                    return None;
                }
                Some(match self {
                    Step::AddMark { .. } => Step::AddMark { from: f, to: t, mark: mark.clone() },
                    _ => Step::RemoveMark { from: f, to: t, mark: mark.clone() },
                })
            }
            Step::MarkSet(steps) => {
                let mapped: Vec<Step> = steps.iter().filter_map(|s| s.map(m)).collect();
                (!mapped.is_empty()).then_some(Step::MarkSet(mapped))
            }
        }
    }

    /// Joins this step with `other` (applied right after it) when they form one step, for history's item merging.
    pub(crate) fn merge(&self, other: &Step) -> Option<Step> {
        match (self, other) {
            (Step::Replace { from, to, slice, structure: false }, Step::Replace { from: of, to: ot, slice: os, structure: false }) => {
                if from.get() + slice.size() == of.get() && slice.open_end == 0 && os.open_start == 0 {
                    let merged = if slice.size() + os.size() == 0 {
                        Slice::empty()
                    } else {
                        Slice::new(slice.content.append(&os.content), slice.open_start, os.open_end)
                    };
                    Some(Step::Replace { from: *from, to: Pos::new(to.get() + (ot.get() - of.get())), slice: merged, structure: false })
                } else if ot == from && slice.open_start == 0 && os.open_end == 0 {
                    let merged = if slice.size() + os.size() == 0 {
                        Slice::empty()
                    } else {
                        Slice::new(os.content.append(&slice.content), os.open_start, slice.open_end)
                    };
                    Some(Step::Replace { from: *of, to: *to, slice: merged, structure: false })
                } else {
                    None
                }
            }
            (Step::AddMark { from, to, mark }, Step::AddMark { from: of, to: ot, mark: om }) if om == mark && from <= ot && to >= of => {
                Some(Step::AddMark { from: (*from).min(*of), to: (*to).max(*ot), mark: mark.clone() })
            }
            (Step::RemoveMark { from, to, mark }, Step::RemoveMark { from: of, to: ot, mark: om }) if om == mark && from <= ot && to >= of => {
                Some(Step::RemoveMark { from: (*from).min(*of), to: (*to).max(*ot), mark: mark.clone() })
            }
            _ => None,
        }
    }
}

/// Anything positions can be mapped through: a `Mapping` or a `StepMap`.
pub trait Mappable {
    fn map_result(&self, pos: Pos, assoc: Assoc) -> MapResult;
    fn map(&self, pos: Pos, assoc: Assoc) -> Pos {
        self.map_result(pos, assoc).pos
    }
}

impl Mappable for crate::mapping::Mapping {
    fn map_result(&self, pos: Pos, assoc: Assoc) -> MapResult {
        crate::mapping::Mapping::map_result(self, pos, assoc)
    }
}

impl Mappable for StepMap {
    fn map_result(&self, pos: Pos, assoc: Assoc) -> MapResult {
        StepMap::map_result(self, pos, assoc)
    }
}
