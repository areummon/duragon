//! Editor state: doc, selection, stored marks and history, and the application of transactions.
use crate::history::History;
use crate::mapping::{Assoc, Mapping};
use crate::node::Node;
use crate::pos::Pos;
use crate::schema::{MarkSet, NodeType};
use crate::step::{Slice, Step};
use crate::tx::{Origin, Transaction};

/// A text selection. A cursor has `anchor == head`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Selection {
    pub anchor: Pos,
    pub head: Pos,
}

impl Selection {
    pub fn cursor(p: Pos) -> Self {
        Self { anchor: p, head: p }
    }
    pub fn new(anchor: Pos, head: Pos) -> Self {
        Self { anchor, head }
    }
    pub fn from(&self) -> Pos {
        self.anchor.min(self.head)
    }
    pub fn to(&self) -> Pos {
        self.anchor.max(self.head)
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
    pub fn map(&self, m: &Mapping, doc: &Node) -> Selection {
        let head = near(doc, m.map(self.head, Assoc::After), 1);
        let anchor = if self.is_empty() { head } else { near(doc, m.map(self.anchor, Assoc::After), 1) };
        Selection { anchor, head }
    }
}

/// The closest position inside a textblock, looking in `dir` first (ProseMirror's `Selection.near`).
pub fn near(doc: &Node, pos: Pos, dir: i32) -> Pos {
    let pos = Pos::new(pos.get().min(doc.content_size()));
    if let Ok(r) = doc.resolve(pos) {
        if r.parent().ty().is_textblock() {
            return pos;
        }
    }
    let find = |from: Pos, dir: i32| -> Option<Pos> {
        let mut best = None;
        walk_textblocks(doc, 0, &mut |start, size| {
            let (s, e) = (start + 1, start + size - 1);
            if dir > 0 && s >= from.get() && best.is_none() {
                best = Some(Pos::new(s));
            }
            if dir < 0 && e <= from.get() {
                best = Some(Pos::new(e));
            }
        });
        best
    };
    find(pos, dir).or_else(|| find(pos, -dir)).unwrap_or(pos)
}

fn walk_textblocks(n: &Node, base: u32, f: &mut dyn FnMut(u32, u32)) {
    let mut off = base;
    for c in n.children() {
        if c.ty().is_textblock() {
            f(off, c.size());
        } else if !c.is_text() && !c.ty().is_leaf() {
            walk_textblocks(c, off + 1, f);
        }
        off += c.size();
    }
}

#[derive(Clone, Debug)]
pub struct EditorState {
    pub doc: Node,
    pub selection: Selection,
    pub stored_marks: Option<MarkSet>,
    pub history: History,
}

impl EditorState {
    pub fn new(doc: Node) -> Self {
        let sel = Selection::cursor(near(&doc, Pos::new(0), 1));
        Self { doc, selection: sel, stored_marks: None, history: History::default() }
    }
    pub fn tr(&self, origin: Origin, time_ms: u64) -> Transaction {
        Transaction::new(self, origin, time_ms)
    }
    /// Applies a transaction. The doc always ends with an empty paragraph: when a change took it away, a step that
    /// restores it joins the same history event.
    pub fn apply(&self, mut tr: Transaction) -> EditorState {
        if tr.doc_changed() {
            let doc = tr.doc().clone();
            let last_ok = doc.children().last().is_some_and(|n| matches!(n.ty(), NodeType::Paragraph) && n.child_count() == 0);
            if !last_ok {
                let end = Pos::new(doc.content_size());
                let step = Step::Replace { from: end, to: end, slice: Slice::from_nodes(vec![Node::leaf(NodeType::Paragraph)]) };
                tr.step(step).expect("a paragraph fits at the end of the doc");
            }
        }
        let selection = tr.selection();
        let selection = Selection { anchor: near(tr.doc(), selection.anchor, 1), head: near(tr.doc(), selection.head, 1) };
        let history = self.history.apply(&tr, &self.selection);
        EditorState { doc: tr.doc().clone(), selection, stored_marks: tr.stored_marks(), history }
    }
}
