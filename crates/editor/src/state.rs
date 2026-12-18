//! Editor state: doc, selection, stored marks and history, and the application of transactions. Selections are
//! ProseMirror's three kinds, with `near`, `findFrom` and bookmarks ported from prosemirror-state.
use crate::history::History;
use crate::mapping::{Assoc, Mapping};
use crate::node::Node;
use crate::pos::{Pos, ResolvedPos};
use crate::schema::{MarkSet, NodeType};
use crate::step::{Mappable, Step};
use crate::tx::{Origin, Transaction};

/// `Text`: a cursor when `anchor == head`. `Node`: the node whose opening token is at `pos`. `All`: the whole doc.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Selection {
    Text { anchor: Pos, head: Pos },
    Node { pos: Pos },
    All,
}

impl Selection {
    pub fn cursor(p: Pos) -> Self {
        Self::Text { anchor: p, head: p }
    }
    pub fn new(anchor: Pos, head: Pos) -> Self {
        Self::Text { anchor, head }
    }
    pub fn anchor(&self) -> Pos {
        match *self {
            Self::Text { anchor, .. } => anchor,
            Self::Node { pos } => pos,
            Self::All => Pos::new(0),
        }
    }
    pub fn head(&self, doc: &Node) -> Pos {
        match *self {
            Self::Text { head, .. } => head,
            Self::Node { pos } => Pos::new(pos.get() + doc.node_at(pos).map_or(0, |n| n.size())),
            Self::All => Pos::new(doc.content_size()),
        }
    }
    pub fn from(&self, doc: &Node) -> Pos {
        self.anchor().min(self.head(doc))
    }
    pub fn to(&self, doc: &Node) -> Pos {
        self.anchor().max(self.head(doc))
    }
    pub fn is_empty(&self, doc: &Node) -> bool {
        self.anchor() == self.head(doc)
    }
    /// `[anchor, head]` as ProseMirror reports them.
    pub fn ends(&self, doc: &Node) -> (Pos, Pos) {
        (self.anchor(), self.head(doc))
    }
    /// The caret of an empty text selection (`$cursor`).
    pub fn cursor_pos(&self) -> Option<Pos> {
        match *self {
            Self::Text { anchor, head } if anchor == head => Some(head),
            _ => None,
        }
    }
    pub fn is_node_selection_of_block(&self, doc: &Node) -> bool {
        matches!(self, Self::Node { pos } if doc.node_at(*pos).is_some_and(|n| !n.is_inline()))
    }

    /// ProseMirror's `Selection.map`.
    pub fn map(&self, doc: &Node, mapping: &impl Mappable) -> Selection {
        match *self {
            Self::Text { anchor, head } => {
                let Some(h) = resolve_lenient(doc, mapping.map(head, Assoc::After)) else { return Self::All };
                if !h.parent().ty().inline_content() {
                    return near(&h, 1);
                }
                let anchor = if anchor == head {
                    h.pos
                } else {
                    resolve_lenient(doc, mapping.map(anchor, Assoc::After))
                        .filter(|a| a.parent().ty().inline_content())
                        .map_or(h.pos, |a| a.pos)
                };
                Self::Text { anchor, head: h.pos }
            }
            Self::Node { pos } => {
                let r = mapping.map_result(pos, Assoc::After);
                let Some(p) = resolve_lenient(doc, r.pos) else { return Self::All };
                if r.deleted() {
                    near(&p, 1)
                } else {
                    Self::Node { pos: r.pos }
                }
            }
            Self::All => Self::All,
        }
    }

    pub fn bookmark(&self) -> Bookmark {
        match *self {
            Self::Text { anchor, head } => Bookmark::Text { anchor, head },
            Self::Node { pos } => Bookmark::Node { anchor: pos },
            Self::All => Bookmark::All,
        }
    }
}

/// A selection that can be mapped through changes and resolved later (history stores one per event).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bookmark {
    Text { anchor: Pos, head: Pos },
    Node { anchor: Pos },
    All,
}

impl Bookmark {
    pub fn map(&self, mapping: &impl Mappable) -> Bookmark {
        match *self {
            Self::Text { anchor, head } => Self::Text { anchor: mapping.map(anchor, Assoc::After), head: mapping.map(head, Assoc::After) },
            Self::Node { anchor } => {
                let r = mapping.map_result(anchor, Assoc::After);
                if r.deleted() {
                    Self::Text { anchor: r.pos, head: r.pos }
                } else {
                    Self::Node { anchor: r.pos }
                }
            }
            Self::All => Self::All,
        }
    }
    pub fn resolve(&self, doc: &Node) -> Selection {
        match *self {
            Self::Text { anchor, head } => match (resolve_lenient(doc, anchor), resolve_lenient(doc, head)) {
                (Some(a), Some(h)) => text_between(&a, &h, None),
                _ => Selection::All,
            },
            Self::Node { anchor } => {
                let Some(r) = resolve_lenient(doc, anchor) else { return Selection::All };
                match r.node_after() {
                    Some(n) if n.ty().is_selectable() => Selection::Node { pos: anchor },
                    _ => near(&r, 1),
                }
            }
            Self::All => Selection::All,
        }
    }
}

/// ProseMirror's `TextSelection.between`.
pub fn text_between(anchor: &ResolvedPos, head: &ResolvedPos, bias: Option<i32>) -> Selection {
    let d_pos = i64::from(anchor.pos.get()) - i64::from(head.pos.get());
    let bias = match bias {
        Some(b) if d_pos == 0 => b,
        _ => if d_pos >= 0 { 1 } else { -1 },
    };
    let mut head = head.clone();
    if !head.parent().ty().inline_content() {
        match find_from(&head, bias, true).or_else(|| find_from(&head, -bias, true)) {
            Some(Selection::Text { head: h, .. }) => match anchor.doc().resolve(h) {
                Ok(r) => head = r,
                Err(_) => return near(&head, bias),
            },
            _ => return near(&head, bias),
        }
    }
    let mut anchor = anchor.clone();
    if !anchor.parent().ty().inline_content() {
        if d_pos == 0 {
            anchor = head.clone();
        } else {
            let found = find_from(&anchor, -bias, true).or_else(|| find_from(&anchor, bias, true));
            if let Some(Selection::Text { anchor: a, .. }) = found {
                if let Ok(r) = head.doc().resolve(a) {
                    anchor = r;
                }
            }
            if (anchor.pos < head.pos) != (d_pos < 0) {
                anchor = head.clone();
            }
        }
    }
    Selection::Text { anchor: anchor.pos, head: head.pos }
}

fn find_selection_in(node: &Node, pos: i64, index: usize, dir: i32, text: bool) -> Option<Selection> {
    if node.ty().inline_content() {
        return Some(Selection::cursor(Pos::new(pos as u32)));
    }
    let mut pos = pos;
    let mut i = index as i64 - if dir > 0 { 0 } else { 1 };
    while if dir > 0 { i < node.child_count() as i64 } else { i >= 0 } {
        let child = node.child(i as usize);
        if !child.ty().is_atom() {
            let inner_index = if dir < 0 { child.child_count() } else { 0 };
            if let Some(inner) = find_selection_in(child, pos + i64::from(dir), inner_index, dir, text) {
                return Some(inner);
            }
        } else if !text && child.ty().is_selectable() {
            return Some(Selection::Node { pos: Pos::new((pos - if dir < 0 { i64::from(child.size()) } else { 0 }) as u32) });
        }
        pos += i64::from(child.size()) * i64::from(dir);
        i += i64::from(dir);
    }
    None
}

/// ProseMirror's `Selection.findFrom`.
pub fn find_from(r: &ResolvedPos, dir: i32, text_only: bool) -> Option<Selection> {
    let inner = if r.parent().ty().inline_content() {
        Some(Selection::cursor(r.pos))
    } else {
        find_selection_in(r.parent(), i64::from(r.pos.get()), r.index(r.depth()), dir, text_only)
    };
    if inner.is_some() {
        return inner;
    }
    for depth in (0..r.depth()).rev() {
        let found = if dir < 0 {
            find_selection_in(r.node(depth), i64::from(r.before(depth + 1)), r.index(depth), dir, text_only)
        } else {
            find_selection_in(r.node(depth), i64::from(r.after(depth + 1)), r.index(depth) + 1, dir, text_only)
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// Resolves `pos` clamped to the doc. ProseMirror throws on a bad position; a mapped position that still falls outside
/// the doc, or inside a character, gives `None` and the caller falls back to selecting everything.
fn resolve_lenient(doc: &Node, pos: Pos) -> Option<ResolvedPos> {
    doc.resolve(Pos::new(pos.get().min(doc.content_size()))).ok()
}

/// ProseMirror's `Selection.near`.
pub fn near(r: &ResolvedPos, bias: i32) -> Selection {
    find_from(r, bias, false).or_else(|| find_from(r, -bias, false)).unwrap_or(Selection::All)
}

/// `near` at a position, clamped to the doc.
pub fn near_at(doc: &Node, pos: Pos, bias: i32) -> Selection {
    resolve_lenient(doc, pos).map_or(Selection::All, |r| near(&r, bias))
}

pub fn at_start(doc: &Node) -> Selection {
    find_selection_in(doc, 0, 0, 1, false).unwrap_or(Selection::All)
}

pub fn at_end(doc: &Node) -> Selection {
    find_selection_in(doc, i64::from(doc.content_size()), doc.child_count(), -1, false).unwrap_or(Selection::All)
}

/// What a transaction did, for the view and for anchor upkeep.
pub struct Applied {
    pub state: EditorState,
    /// Every step map of the root transaction and the ones appended to it.
    pub mapping: Mapping,
    pub doc_changed: bool,
    /// Typing-like: quiet and normalizing edits are not.
    pub typing: bool,
}

/// Recorded when an input rule fires so an immediate Backspace can invert it (`undoInputRule`).
#[derive(Clone, Debug)]
pub struct UndoableRule {
    /// Inverse steps to apply in order to undo the input rule back to the raw typed text.
    pub(crate) inverted: Vec<Step>,
    /// Selection immediately before the input rule transformed the text.
    pub(crate) selection: Selection,
}

#[derive(Clone, Debug)]
pub struct EditorState {
    pub doc: Node,
    pub selection: Selection,
    pub stored_marks: Option<MarkSet>,
    history: History,
    last_input_rule: Option<UndoableRule>,
}

fn is_empty_line(n: &Node) -> bool {
    matches!(n.ty(), NodeType::Paragraph) && n.child_count() == 0
}

impl EditorState {
    /// A state with the caret at the start of the note.
    pub fn new(doc: Node) -> Self {
        let selection = at_start(&doc);
        Self { doc, selection, stored_marks: None, history: History::default(), last_input_rule: None }
    }

    pub fn load(doc: Node, selection: Selection) -> Self {
        Self { doc, selection, stored_marks: None, history: History::default(), last_input_rule: None }
    }

    pub(crate) fn last_input_rule(&self) -> Option<&UndoableRule> {
        self.last_input_rule.as_ref()
    }

    pub fn tr(&self, origin: Origin, time_ms: u64) -> Transaction {
        Transaction::new(self, origin, time_ms)
    }

    pub fn can_undo(&self) -> bool {
        self.history.undo_depth() > 0
    }
    pub fn can_redo(&self) -> bool {
        self.history.redo_depth() > 0
    }
    pub fn undo_depth(&self) -> usize {
        self.history.undo_depth()
    }
    pub fn redo_depth(&self) -> usize {
        self.history.redo_depth()
    }
    /// The transaction that undoes the last history event, or `None` when there is none.
    pub fn undo_tr(&self, time_ms: u64) -> Option<Transaction> {
        self.history.hist_transaction(self, false, time_ms)
    }
    pub fn redo_tr(&self, time_ms: u64) -> Option<Transaction> {
        self.history.hist_transaction(self, true, time_ms)
    }

    fn apply_inner(&self, tr: &Transaction) -> EditorState {
        let history = match tr.history_state() {
            Some(h) => h.clone(),
            None => self.history.apply(self, tr),
        };
        let last_input_rule = if tr.origin() == Origin::Normalize {
            self.last_input_rule.clone().map(|mut rule| {
                let mut prepend: Vec<Step> = tr
                    .steps()
                    .iter()
                    .zip(tr.step_docs())
                    .rev()
                    .map(|(s, d)| s.invert(d))
                    .collect();
                prepend.extend(rule.inverted);
                rule.inverted = prepend;
                rule
            })
        } else {
            tr.undoable_rule().cloned()
        };
        EditorState { doc: tr.doc().clone(), selection: tr.selection(), stored_marks: tr.stored_marks(), history, last_input_rule }
    }

    /// Applies a transaction. The doc always ends with an empty paragraph: when a change took it away, a transaction
    /// that restores it is appended to the same history event (ProseMirror's `appendTransaction`).
    pub fn apply(&self, tr: Transaction) -> Applied {
        let mut state = self.apply_inner(&tr);
        let mut doc_changed = tr.doc_changed();
        let typing = tr.origin().is_typing();
        let mut append = if !state.doc.last_child().is_some_and(is_empty_line) {
            let mut a = state.tr(Origin::Normalize, tr.time_ms());
            a.mark_appended(&tr);
            Some(a)
        } else {
            None
        };
        let mut mapping = tr.into_mapping();
        if let Some(ref mut append) = append {
            let end = Pos::new(state.doc.content_size());
            if append.insert(end, vec![Node::leaf(NodeType::Paragraph)]).is_ok() {
                for m in append.mapping().maps() {
                    mapping.append_map(m.clone(), None);
                }
                doc_changed |= append.doc_changed();
                state = state.apply_inner(append);
            }
        }
        Applied { state, mapping, doc_changed, typing }
    }

    /// One string per top-level block, as the frontend's `blockTexts`.
    pub fn block_texts(&self) -> Vec<String> {
        crate::text::block_texts(&self.doc)
    }
}


