//! Transactions: an ordered list of steps over one doc, with the selection and stored marks the change leaves.
use crate::mapping::{Assoc, Mapping};
use crate::node::{BlockKey, Fragment, Node};
use crate::pos::Pos;
use crate::schema::{content_allows, Mark, MarkSet, NodeType};
use crate::state::{EditorState, Selection};
use crate::step::{Slice, Step, StepError};

/// Why a change happened. `is_typing` is derived here once: quiet edits save but do not fold threads or stop speech.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    Input,
    Composition,
    InputRule,
    Paste,
    Command,
    Vim,
    Undo,
    Redo,
    Quiet,
    Normalize,
}

impl Origin {
    pub fn is_typing(self) -> bool {
        !matches!(self, Origin::Quiet | Origin::Normalize)
    }
    pub fn records_history(self) -> bool {
        !matches!(self, Origin::Quiet | Origin::Normalize | Origin::Undo | Origin::Redo)
    }
}

#[derive(Clone, Debug)]
pub struct Transaction {
    before: Node,
    doc: Node,
    steps: Vec<Step>,
    /// `inverse[i]` undoes `steps[i]`.
    inverse: Vec<Step>,
    mapping: Mapping,
    selection: Option<Selection>,
    stored_marks: Option<Option<MarkSet>>,
    origin: Origin,
    time_ms: u64,
    close_history_group: bool,
    /// Where the state's selection stood when the transaction began.
    start_selection: Selection,
    start_marks: Option<MarkSet>,
}

impl Transaction {
    pub fn new(state: &EditorState, origin: Origin, time_ms: u64) -> Self {
        Self {
            before: state.doc.clone(),
            doc: state.doc.clone(),
            steps: Vec::new(),
            inverse: Vec::new(),
            mapping: Mapping::new(),
            selection: None,
            stored_marks: None,
            origin,
            time_ms,
            close_history_group: false,
            start_selection: state.selection,
            start_marks: state.stored_marks.clone(),
        }
    }
    pub fn origin(&self) -> Origin {
        self.origin
    }
    pub fn time_ms(&self) -> u64 {
        self.time_ms
    }
    pub fn before(&self) -> &Node {
        &self.before
    }
    pub fn doc(&self) -> &Node {
        &self.doc
    }
    pub fn mapping(&self) -> &Mapping {
        &self.mapping
    }
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }
    pub fn inverse_steps(&self) -> &[Step] {
        &self.inverse
    }
    pub fn doc_changed(&self) -> bool {
        !self.steps.is_empty()
    }
    pub fn close_history_group(&mut self) -> &mut Self {
        self.close_history_group = true;
        self
    }
    pub fn closes_history_group(&self) -> bool {
        self.close_history_group
    }
    pub fn selection_set(&self) -> Option<Selection> {
        self.selection
    }
    pub fn start_selection(&self) -> Selection {
        self.start_selection
    }
    pub fn stored_marks_set(&self) -> Option<&Option<MarkSet>> {
        self.stored_marks.as_ref()
    }
    /// The selection after the transaction: the one set explicitly, else the old one mapped through the steps.
    pub fn selection(&self) -> Selection {
        match self.selection {
            Some(s) => s,
            None => self.start_selection.map(&self.mapping, &self.doc),
        }
    }
    /// Stored marks after the transaction: cleared by any doc change unless set explicitly.
    pub fn stored_marks(&self) -> Option<MarkSet> {
        match &self.stored_marks {
            Some(m) => m.clone(),
            None if self.doc_changed() => None,
            None => self.start_marks.clone(),
        }
    }

    pub fn step(&mut self, step: Step) -> Result<&mut Self, StepError> {
        let doc = step.apply(&self.doc)?;
        self.inverse.push(step.invert(&self.doc));
        self.mapping.push(step.step_map());
        self.steps.push(step);
        self.doc = doc;
        Ok(self)
    }

    pub fn replace(&mut self, from: Pos, to: Pos, slice: Slice) -> Result<&mut Self, StepError> {
        if from == to && slice.size() == 0 {
            return Ok(self);
        }
        self.step(Step::Replace { from, to, slice })
    }
    pub fn insert_text(&mut self, at: Pos, text: &str, marks: &MarkSet) -> Result<&mut Self, StepError> {
        if text.is_empty() {
            return Ok(self);
        }
        self.replace(at, at, Slice::from_nodes(vec![Node::new_text(text, marks.clone())]))
    }
    /// Deletes `[from, to)`. Across blocks, the blocks at the two ends join when they are at one depth.
    pub fn delete(&mut self, from: Pos, to: Pos) -> Result<&mut Self, StepError> {
        self.replace(from, to, Slice::empty())
    }
    /// ProseMirror's `split`: cuts `depth` levels at `at`; `new_type` retypes the new block (outermost-last).
    pub fn split(&mut self, at: Pos, depth: u32, new_type: Option<NodeType>) -> Result<&mut Self, StepError> {
        let r = self.doc.resolve(at).map_err(|e| StepError(e.to_string()))?;
        let (mut before, mut after) = (Fragment::empty(), Fragment::empty());
        let mut d = r.depth();
        let stop = r.depth().saturating_sub(depth);
        let mut i = depth;
        while d > stop {
            i -= 1;
            let node = r.node(d);
            before = Fragment::from_vec(vec![node.copy(before)]);
            let ty = if d == r.depth() { new_type.clone() } else { None };
            let right = match ty {
                Some(t) => Node::with_fragment(t, after, MarkSet::new(), BlockKey::fresh()),
                None => Node::with_fragment(node.ty().clone(), after, node.marks().clone(), BlockKey::fresh()),
            };
            after = Fragment::from_vec(vec![right]);
            d -= 1;
        }
        self.step(Step::Replace { from: at, to: at, slice: Slice::new(before.append(&after), depth, depth) })
    }
    /// Joins the two blocks around `at` (a position between them), removing their boundary tokens.
    pub fn join(&mut self, at: Pos) -> Result<&mut Self, StepError> {
        let (a, b) = (Pos::new(at.get().saturating_sub(1)), Pos::new(at.get() + 1));
        self.step(Step::Replace { from: a, to: b, slice: Slice::empty() })
    }
    pub fn add_mark(&mut self, from: Pos, to: Pos, mark: Mark) -> Result<&mut Self, StepError> {
        if from >= to {
            return Ok(self);
        }
        self.step(Step::AddMark { from, to, mark })
    }
    pub fn remove_mark(&mut self, from: Pos, to: Pos, mark: &Mark) -> Result<&mut Self, StepError> {
        if from >= to {
            return Ok(self);
        }
        self.step(Step::RemoveMark { from, to, mark: mark.clone() })
    }
    pub fn set_type(&mut self, pos: Pos, ty: NodeType) -> Result<&mut Self, StepError> {
        self.step(Step::SetType { pos, ty })
    }
    /// Wraps the sibling blocks spanning `[from, to)` in `wrappers` (outermost first). A replace over the range, so
    /// positions inside lose their exact mapping; commands set the selection explicitly.
    pub fn wrap(&mut self, from: Pos, to: Pos, wrappers: &[NodeType]) -> Result<&mut Self, StepError> {
        let (rf, rt) = (self.doc.resolve(from), self.doc.resolve(to));
        let (rf, rt) = (rf.map_err(|e| StepError(e.to_string()))?, rt.map_err(|e| StepError(e.to_string()))?);
        let (depth, si, ei) = rf.block_range(&rt).ok_or_else(|| StepError("no block range".into()))?;
        let parent = rf.node(depth);
        let (start, end) = (
            if si < parent.child_count() { offset_of(parent, si) } else { parent.content_size() },
            offset_of(parent, ei),
        );
        let base = rf.start(depth);
        let mut inner = Fragment::from_vec(parent.children()[si..ei].to_vec());
        for w in wrappers.iter().rev() {
            inner = Fragment::from_vec(vec![Node::with_fragment(w.clone(), inner, MarkSet::new(), BlockKey::fresh())]);
        }
        self.step(Step::Replace { from: Pos::new(base + start), to: Pos::new(base + end), slice: Slice::new(inner, 0, 0) })
    }
    /// Replaces the child range `[start_index, end_index)` of the node at `depth` around `at` by `with`.
    pub fn replace_children(&mut self, at: Pos, depth: u32, range: std::ops::Range<usize>, with: Vec<Node>) -> Result<&mut Self, StepError> {
        let r = self.doc.resolve(at).map_err(|e| StepError(e.to_string()))?;
        let parent = r.node(depth);
        let base = r.start(depth);
        let (a, b) = (offset_of(parent, range.start), offset_of(parent, range.end));
        self.step(Step::Replace { from: Pos::new(base + a), to: Pos::new(base + b), slice: Slice::from_nodes(with) })
    }
    pub fn set_selection(&mut self, sel: Selection) -> &mut Self {
        self.selection = Some(sel);
        self
    }
    pub fn set_stored_marks(&mut self, marks: Option<MarkSet>) -> &mut Self {
        self.stored_marks = Some(marks);
        self
    }
    /// Appends a transaction's steps (used by normalization).
    pub(crate) fn extend_with(&mut self, other: &Transaction) {
        for (s, i) in other.steps.iter().zip(&other.inverse) {
            self.steps.push(s.clone());
            self.inverse.push(i.clone());
        }
        for m in other.mapping.maps() {
            self.mapping.push(m.clone());
        }
        self.doc = other.doc.clone();
    }
    pub fn can_replace(parent: &Node, from: usize, to: usize, with: &[Node]) -> bool {
        let mut kids = parent.children()[..from].to_vec();
        kids.extend_from_slice(with);
        kids.extend_from_slice(&parent.children()[to..]);
        content_allows(parent.ty(), &kids)
    }
}

/// Offset of child `index` within `parent`'s content.
pub fn offset_of(parent: &Node, index: usize) -> u32 {
    parent.children()[..index.min(parent.child_count())].iter().map(Node::size).sum()
}

#[allow(dead_code)]
fn _assoc_used(_: Assoc) {}
