//! Transactions: prosemirror-transform's `Transform` and prosemirror-state's `Transaction` in one. An ordered list of
//! steps over one doc, the selection and stored marks the change leaves, and the history meta (`addToHistory`,
//! `closeHistory`, composition) the history plugin reads. The editing operations themselves live in `transform.rs`
//! and `structure.rs`.
use crate::fit::replace_step;
use crate::history::History;
use crate::mapping::{Assoc, Mapping, StepMap};
use crate::node::Node;
use crate::pos::Pos;
use crate::schema::{Mark, MarkSet};
use crate::slice::Slice;
use crate::state::{EditorState, Selection, UndoableRule};
use crate::step::{Step, StepError};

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
    /// An edit made with `addToHistory: false`: saved, never undone, and history is rebased over it.
    Quiet,
    /// The transaction the last-line rule appends.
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
    /// `docs[i]` is the doc step `i` was applied to.
    docs: Vec<Node>,
    doc: Node,
    steps: Vec<Step>,
    mapping: Mapping,
    cur_selection: Selection,
    cur_selection_for: usize,
    selection_set: bool,
    stored_marks: Option<MarkSet>,
    stored_marks_set: bool,
    origin: Origin,
    time_ms: u64,
    close_history_group: bool,
    add_to_history: bool,
    composition: Option<i64>,
    /// Set on a transaction appended to another: whether the root recorded history.
    appended: Option<Appended>,
    history_state: Option<(History, bool)>,
    /// Set when an input rule fires, so an immediate Backspace can undo the rule.
    undoable_rule: Option<UndoableRule>,
}

impl Transaction {
    pub fn new(state: &EditorState, origin: Origin, time_ms: u64) -> Self {
        Self {
            docs: Vec::new(),
            doc: state.doc.clone(),
            steps: Vec::new(),
            mapping: Mapping::new(),
            cur_selection: state.selection,
            cur_selection_for: 0,
            selection_set: false,
            stored_marks: state.stored_marks.clone(),
            stored_marks_set: false,
            origin,
            time_ms,
            close_history_group: false,
            add_to_history: !matches!(origin, Origin::Quiet),
            composition: None,
            appended: None,
            history_state: None,
            undoable_rule: None,
        }
    }

    pub fn origin(&self) -> Origin {
        self.origin
    }
    pub fn time_ms(&self) -> u64 {
        self.time_ms
    }
    /// The doc the transaction started from.
    pub fn before(&self) -> &Node {
        self.docs.first().unwrap_or(&self.doc)
    }
    pub fn doc(&self) -> &Node {
        &self.doc
    }
    pub fn mapping(&self) -> &Mapping {
        &self.mapping
    }
    pub(crate) fn into_mapping(self) -> Mapping {
        self.mapping
    }
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }
    /// The doc each step was applied to.
    pub fn step_docs(&self) -> &[Node] {
        &self.docs
    }
    pub fn doc_changed(&self) -> bool {
        !self.steps.is_empty()
    }
    pub fn add_to_history(&self) -> bool {
        self.add_to_history
    }
    /// `tr.setMeta('addToHistory', false)`.
    pub fn set_add_to_history(&mut self, on: bool) -> &mut Self {
        self.add_to_history = on;
        self
    }
    /// `closeHistory(tr)`: the next recorded change starts a new undo event.
    pub fn close_history_group(&mut self) -> &mut Self {
        self.close_history_group = true;
        self
    }
    pub fn closes_history_group(&self) -> bool {
        self.close_history_group
    }
    /// `tr.setMeta('composition', id)`.
    pub fn set_composition(&mut self, id: i64) -> &mut Self {
        self.composition = Some(id);
        self
    }
    pub fn composition(&self) -> Option<i64> {
        self.composition
    }
    pub(crate) fn mark_appended(&mut self, root: &Transaction) {
        self.appended = Some(Appended { recorded: root.add_to_history, history_redo: root.history_state.as_ref().map(|(_, redo)| *redo) });
    }
    pub(crate) fn appended(&self) -> Option<Appended> {
        self.appended
    }
    pub(crate) fn set_history_state(&mut self, h: History, redo: bool) {
        self.history_state = Some((h, redo));
    }
    pub(crate) fn history_state(&self) -> Option<&History> {
        self.history_state.as_ref().map(|(h, _)| h)
    }
    pub(crate) fn set_undoable_rule(&mut self, rule: UndoableRule) {
        self.undoable_rule = Some(rule);
    }
    pub(crate) fn undoable_rule(&self) -> Option<&UndoableRule> {
        self.undoable_rule.as_ref()
    }

    /// The selection after the transaction: the one set explicitly, else the old one mapped through the steps.
    pub fn selection(&self) -> Selection {
        if self.cur_selection_for < self.steps.len() {
            return self.cur_selection.map(&self.doc, &self.mapping.view_from(self.cur_selection_for));
        }
        self.cur_selection
    }
    pub fn selection_set(&self) -> bool {
        self.selection_set
    }
    pub fn set_selection(&mut self, sel: Selection) -> &mut Self {
        self.cur_selection = sel;
        self.cur_selection_for = self.steps.len();
        self.selection_set = true;
        self.stored_marks_set = false;
        self.stored_marks = None;
        self
    }
    /// Stored marks after the transaction: cleared by any step or selection change unless set explicitly.
    pub fn stored_marks(&self) -> Option<MarkSet> {
        self.stored_marks.clone()
    }
    pub fn stored_marks_set(&self) -> bool {
        self.stored_marks_set
    }
    pub fn set_stored_marks(&mut self, marks: Option<MarkSet>) -> &mut Self {
        self.stored_marks = marks;
        self.stored_marks_set = true;
        self
    }
    pub fn ensure_marks(&mut self, marks: &MarkSet) -> &mut Self {
        let current = self.stored_marks.clone().unwrap_or_else(|| self.selection_from_marks());
        if current != *marks {
            self.set_stored_marks(Some(marks.clone()));
        }
        self
    }
    fn selection_from_marks(&self) -> MarkSet {
        let from = self.selection().from(&self.doc);
        self.doc.resolve(from).map(|r| r.marks()).unwrap_or_default()
    }
    pub fn add_stored_mark(&mut self, mark: &Mark) -> &mut Self {
        let base = self.stored_marks.clone().unwrap_or_else(|| self.head_marks());
        self.ensure_marks(&base.with(mark))
    }
    pub fn remove_stored_mark(&mut self, mark: &Mark) -> &mut Self {
        let base = self.stored_marks.clone().unwrap_or_else(|| self.head_marks());
        self.ensure_marks(&base.without(mark))
    }
    /// Removes every mark of `mark`'s type (ProseMirror's `MarkType.removeFromSet`).
    pub fn remove_stored_mark_type(&mut self, mark: &Mark) -> &mut Self {
        let base = self.stored_marks.clone().unwrap_or_else(|| self.head_marks());
        self.ensure_marks(&base.without_type(mark))
    }
    fn head_marks(&self) -> MarkSet {
        let head = self.selection().head(&self.doc);
        self.doc.resolve(head).map(|r| r.marks()).unwrap_or_default()
    }

    /// `Transform.step`: applies the step or fails without changing anything.
    pub fn step(&mut self, step: Step) -> Result<&mut Self, StepError> {
        let doc = step.apply(&self.doc)?;
        self.add_step(step, doc);
        Ok(self)
    }

    fn add_step(&mut self, step: Step, doc: Node) {
        self.docs.push(std::mem::replace(&mut self.doc, doc));
        self.mapping.append_map(step.step_map(), None);
        self.steps.push(step);
        self.stored_marks_set = false;
        self.stored_marks = None;
    }

    /// The map of the last step.
    pub fn last_map(&self) -> Option<&StepMap> {
        self.mapping.maps().last()
    }

    /// `Transform.replace`: the fitted step, or nothing when there is nothing to do or the slice cannot fit.
    pub fn replace(&mut self, from: Pos, to: Pos, slice: Slice) -> Result<&mut Self, StepError> {
        if let Some(step) = replace_step(&self.doc, from, to, &slice)? {
            self.step(step)?;
        }
        Ok(self)
    }
    pub fn replace_with(&mut self, from: Pos, to: Pos, nodes: Vec<Node>) -> Result<&mut Self, StepError> {
        self.replace(from, to, Slice::from_nodes(nodes))
    }
    pub fn delete(&mut self, from: Pos, to: Pos) -> Result<&mut Self, StepError> {
        self.replace(from, to, Slice::empty())
    }
    pub fn insert(&mut self, at: Pos, nodes: Vec<Node>) -> Result<&mut Self, StepError> {
        self.replace_with(at, at, nodes)
    }


    /// Maps a position made before step `from_step` to the current doc.
    pub fn map_from(&self, from_step: usize, pos: Pos, assoc: Assoc) -> Pos {
        self.mapping.map_from(from_step, pos, assoc)
    }

}

/// Offset of child `index` within `parent`'s content.
pub fn offset_of(parent: &Node, index: usize) -> u32 {
    parent.content().offset_of(index)
}


/// What a transaction appended to another (the last-line rule's) needs to know about its root.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Appended {
    /// The root recorded history (`addToHistory` was not false).
    pub recorded: bool,
    /// The root was an undo (`Some(false)`) or redo (`Some(true)`).
    pub history_redo: Option<bool>,
}
