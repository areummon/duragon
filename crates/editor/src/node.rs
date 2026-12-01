//! Persistent document tree. Cloning is an `Arc` bump and an edit rebuilds only the path to the change.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::pos::{Pos, PosError, ResolvedPos};
use crate::content::ContentMatch;
use crate::schema::{MarkSet, NodeType, SchemaError};
use crate::slice::Slice;

/// Stable identity of a block across edits, never serialized. Copied when a node is rebuilt from itself and fresh for
/// nodes born from a split or paste.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct BlockKey(u64);

impl BlockKey {
    pub fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
    pub fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone)]
pub struct Node(Arc<NodeInner>);

struct NodeInner {
    ty: NodeType,
    text: Option<Arc<str>>,
    content: Fragment,
    marks: MarkSet,
    size: u32,
    key: BlockKey,
}

/// Callback of `nodes_between`: (node, absolute pos, parent, index); returns whether to descend.
pub type Visit<'a> = dyn FnMut(&Node, u32, Option<&Node>, usize) -> bool + 'a;

#[derive(Clone, Default)]
pub struct Fragment(Arc<[Node]>);

impl Fragment {
    pub fn empty() -> Self {
        Self::default()
    }
    /// Drops empty text and merges adjacent text runs with equal marks.
    pub fn from_vec(nodes: Vec<Node>) -> Self {
        let mut out: Vec<Node> = Vec::with_capacity(nodes.len());
        for n in nodes {
            out_push(&mut out, n);
        }
        Self(out.into())
    }
    pub fn as_slice(&self) -> &[Node] {
        &self.0
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn size(&self) -> u32 {
        self.0.iter().map(Node::size).sum()
    }
    pub fn child(&self, i: usize) -> &Node {
        &self.0[i]
    }
    pub fn iter(&self) -> std::slice::Iter<'_, Node> {
        self.0.iter()
    }
    /// Index of the child holding `offset` and the offset where that child starts. An offset at a boundary gives the
    /// child that starts there; the end of content gives `(len, size)`.
    pub fn find_index(&self, offset: u32) -> (usize, u32) {
        let mut cur = 0;
        for (i, c) in self.0.iter().enumerate() {
            let end = cur + c.size();
            if end > offset || (end == offset && c.size() == 0) {
                return (i, cur);
            }
            cur = end;
        }
        (self.0.len(), cur)
    }
    pub fn append(&self, other: &Fragment) -> Fragment {
        let mut v = self.0.to_vec();
        for n in other.iter() {
            out_push(&mut v, n.clone());
        }
        Fragment(v.into())
    }
    pub fn cut(&self, from: u32, to: u32) -> Fragment {
        if from == 0 && to >= self.size() {
            return self.clone();
        }
        let mut out = Vec::new();
        let mut pos = 0;
        for c in self.0.iter() {
            if pos >= to {
                break;
            }
            let end = pos + c.size();
            if end > from {
                if pos < from || end > to {
                    out.push(if c.is_text() {
                        c.cut_text(from.saturating_sub(pos), (to - pos).min(c.size()))
                    } else {
                        c.cut(from.saturating_sub(pos + 1), (to - pos - 1).min(c.content_size()))
                    });
                } else {
                    out.push(c.clone());
                }
            }
            pos = end;
        }
        Fragment(out.into())
    }
    pub fn first_child(&self) -> Option<&Node> {
        self.0.first()
    }
    pub fn last_child(&self) -> Option<&Node> {
        self.0.last()
    }
    pub fn maybe_child(&self, i: usize) -> Option<&Node> {
        self.0.get(i)
    }
    pub fn from_node(n: Node) -> Self {
        Self(Arc::from(vec![n]))
    }
    /// ProseMirror's `cutByIndex`.
    pub fn cut_by_index(&self, from: usize, to: usize) -> Fragment {
        if from == to {
            return Fragment::empty();
        }
        if from == 0 && to == self.0.len() {
            return self.clone();
        }
        Fragment(self.0[from..to].to_vec().into())
    }
    /// ProseMirror's `Fragment.nodesBetween`; `f` gets (node, absolute pos, parent, index) and returns whether to
    /// descend.
    pub fn nodes_between(&self, from: u32, to: u32, f: &mut Visit<'_>, node_start: u32, parent: Option<&Node>) {
        let mut pos = 0;
        for (i, child) in self.0.iter().enumerate() {
            if pos >= to {
                break;
            }
            let end = pos + child.size();
            if end > from && f(child, node_start + pos, parent, i) && child.content_size() > 0 {
                let start = pos + 1;
                child.content().nodes_between(from.saturating_sub(start), to.saturating_sub(start).min(child.content_size()), f, node_start + start, Some(child));
            }
            pos = end;
        }
    }
    pub fn replace_child(&self, i: usize, n: Node) -> Fragment {
        let mut v = self.0.to_vec();
        v[i] = n;
        Fragment(v.into())
    }
}

fn out_push(out: &mut Vec<Node>, n: Node) {
    if n.is_text() && n.text().is_none_or(str::is_empty) {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.is_text() && n.is_text() && last.marks() == n.marks() {
            let joined = format!("{}{}", last.text().unwrap_or(""), n.text().unwrap_or(""));
            *last = Node::new_text(&joined, last.marks().clone());
            return;
        }
    }
    out.push(n);
}

impl PartialEq for Fragment {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.iter().eq(other.0.iter())
    }
}

impl std::fmt::Debug for Fragment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.0.iter()).finish()
    }
}

impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            || (self.0.ty == other.0.ty
                && self.0.text == other.0.text
                && self.0.marks == other.0.marks
                && self.0.content == other.0.content)
    }
}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0.text {
            Some(t) => write!(f, "{:?}{:?}", t, self.0.marks.as_slice()),
            None => write!(f, "{}({:?})", self.0.ty.name(), self.0.content),
        }
    }
}

impl Node {
    pub fn new_text(text: &str, marks: MarkSet) -> Node {
        Node(Arc::new(NodeInner {
            ty: NodeType::Text,
            size: text.len() as u32,
            text: Some(text.into()),
            content: Fragment::empty(),
            marks,
            key: BlockKey::fresh(),
        }))
    }
    pub fn leaf(ty: NodeType) -> Node {
        Self::branch(ty, Vec::new())
    }
    /// A node with `children` as content, normalized the way a parser would (merged text, no empty text).
    pub fn branch(ty: NodeType, children: Vec<Node>) -> Node {
        Self::with_fragment(ty, Fragment::from_vec(children), MarkSet::new(), BlockKey::fresh())
    }
    pub fn with_fragment(ty: NodeType, content: Fragment, marks: MarkSet, key: BlockKey) -> Node {
        let size = if ty.is_leaf() { 1 } else { content.size() + 2 };
        Node(Arc::new(NodeInner { ty, text: None, content, marks, size, key }))
    }
    /// Same node with other content. Keeps the type, attrs, marks and key.
    pub fn copy(&self, content: Fragment) -> Node {
        if self.is_text() {
            return self.clone();
        }
        Self::with_fragment(self.0.ty.clone(), content, self.0.marks.clone(), self.0.key)
    }
    /// Same node with other content and a fresh identity: the right-hand half of a split.
    pub fn copy_fresh(&self, content: Fragment) -> Node {
        Self::with_fragment(self.0.ty.clone(), content, self.0.marks.clone(), BlockKey::fresh())
    }
    pub fn with_type(&self, ty: NodeType) -> Node {
        Self::with_fragment(ty, self.0.content.clone(), self.0.marks.clone(), self.0.key)
    }
    pub fn with_marks(&self, marks: MarkSet) -> Node {
        match &self.0.text {
            Some(t) => Node::new_text(t, marks),
            None => Self::with_fragment(self.0.ty.clone(), self.0.content.clone(), marks, self.0.key),
        }
    }
    pub fn ty(&self) -> &NodeType {
        &self.0.ty
    }
    pub fn is_text(&self) -> bool {
        self.0.ty.is_text()
    }
    pub fn text(&self) -> Option<&str> {
        self.0.text.as_deref()
    }
    pub fn is_textblock(&self) -> bool {
        self.0.ty.is_textblock()
    }
    pub fn is_inline(&self) -> bool {
        self.0.ty.is_inline()
    }
    pub fn is_leaf(&self) -> bool {
        self.0.ty.is_leaf()
    }
    pub fn first_child(&self) -> Option<&Node> {
        self.0.content.first_child()
    }
    pub fn last_child(&self) -> Option<&Node> {
        self.0.content.last_child()
    }
    pub fn maybe_child(&self, i: usize) -> Option<&Node> {
        self.0.content.maybe_child(i)
    }
    /// ProseMirror's `contentMatchAt`; `None` where it throws, when the content does not match the node's type.
    pub fn content_match_at(&self, index: usize) -> Option<ContentMatch> {
        self.0.ty.content_match().match_fragment(&self.0.content, 0, index)
    }
    /// ProseMirror's `canReplace(from, to, replacement, start, end)`.
    pub fn can_replace(&self, from: usize, to: usize, replacement: &Fragment, start: usize, end: usize) -> bool {
        let Some(one) = self.content_match_at(from).and_then(|m| m.match_fragment(replacement, start, end)) else { return false };
        let Some(two) = one.match_fragment(&self.0.content, to, self.0.content.len()) else { return false };
        two.valid_end() && (start..end).all(|i| self.0.ty.allows_mark_set(replacement.child(i).marks()))
    }
    /// `canReplace` with the whole replacement fragment, and none when `replacement` is `None`.
    pub fn can_replace_all(&self, from: usize, to: usize, replacement: &Fragment) -> bool {
        self.can_replace(from, to, replacement, 0, replacement.len())
    }
    /// `canReplace(from, to)` with an empty replacement.
    pub fn can_delete(&self, from: usize, to: usize) -> bool {
        self.can_replace_all(from, to, &Fragment::empty())
    }
    /// ProseMirror's `canReplaceWith`.
    pub fn can_replace_with(&self, from: usize, to: usize, ty: &NodeType, marks: Option<&MarkSet>) -> bool {
        if marks.is_some_and(|m| !self.0.ty.allows_mark_set(m)) {
            return false;
        }
        let Some(start) = self.content_match_at(from).and_then(|m| m.match_type(ty)) else { return false };
        start.match_fragment(&self.0.content, to, self.0.content.len()).is_some_and(|e| e.valid_end())
    }
    /// ProseMirror's `canAppend`.
    pub fn can_append(&self, other: &Node) -> bool {
        if other.content_size() > 0 {
            self.can_replace_all(self.child_count(), self.child_count(), other.content())
        } else {
            self.0.ty.compatible_content(other.ty())
        }
    }
    /// ProseMirror's `hasMarkup`.
    pub fn has_markup(&self, ty: &NodeType, marks: Option<&MarkSet>) -> bool {
        self.0.ty == *ty && marks.map_or(self.0.marks.is_empty(), |m| self.0.marks == *m)
    }
    /// ProseMirror's `Node.nodesBetween`.
    pub fn nodes_between(&self, from: u32, to: u32, f: &mut Visit<'_>) {
        self.0.content.nodes_between(from, to, f, 0, Some(self));
    }
    pub fn marks(&self) -> &MarkSet {
        &self.0.marks
    }
    pub fn content(&self) -> &Fragment {
        &self.0.content
    }
    pub fn key(&self) -> BlockKey {
        self.0.key
    }
    pub fn size(&self) -> u32 {
        self.0.size
    }
    pub fn content_size(&self) -> u32 {
        self.0.content.size()
    }
    pub fn child_count(&self) -> usize {
        self.0.content.len()
    }
    pub fn child(&self, i: usize) -> &Node {
        self.0.content.child(i)
    }
    pub fn children(&self) -> &[Node] {
        self.0.content.as_slice()
    }
    /// Identity of the underlying allocation, for cache keys.
    pub fn ptr_eq(&self, other: &Node) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    /// Same type, attrs and marks, ignoring content.
    pub fn same_markup(&self, other: &Node) -> bool {
        self.0.ty == other.0.ty && self.0.marks == other.0.marks
    }
    fn cut_text(&self, from: u32, to: u32) -> Node {
        let t = self.0.text.as_deref().unwrap_or("");
        Node::new_text(&t[from as usize..to as usize], self.0.marks.clone())
    }
    /// The node with its content cut to `[from, to)`, in content offsets.
    pub fn cut(&self, from: u32, to: u32) -> Node {
        if self.is_text() {
            return self.cut_text(from, to);
        }
        self.copy(self.0.content.cut(from, to))
    }
    pub fn resolve(&self, pos: Pos) -> Result<ResolvedPos, PosError> {
        ResolvedPos::resolve(self, pos)
    }
    pub fn slice(&self, from: Pos, to: Pos) -> Result<Slice, PosError> {
        if from == to {
            return Ok(Slice::empty());
        }
        let (f, t) = (self.resolve(from)?, self.resolve(to)?);
        let depth = f.shared_depth(to);
        let start = f.start(depth);
        let node = f.node(depth);
        let content = node.content().cut(from.get() - start, to.get() - start);
        Ok(Slice::new(content, f.depth() - depth, t.depth() - depth))
    }
    pub fn top_level(&self) -> &[Node] {
        self.children()
    }
    /// Index of the top-level block holding `pos`, and the position where that block starts.
    pub fn top_level_at(&self, pos: Pos) -> (usize, Pos) {
        let (i, start) = self.0.content.find_index(pos.get());
        (i.min(self.child_count().saturating_sub(1)), Pos::new(start))
    }
    /// The node whose opening token sits at `pos`, or the text node holding `pos`.
    pub fn node_at(&self, pos: Pos) -> Option<Node> {
        let mut node = self.clone();
        let mut offset = pos.get();
        loop {
            let (i, start) = node.0.content.find_index(offset);
            if i >= node.child_count() {
                return None;
            }
            let child = node.child(i).clone();
            if start == offset || child.is_text() {
                return Some(child);
            }
            offset -= start + 1;
            node = child;
        }
    }
    pub fn text_content(&self) -> String {
        let mut s = String::new();
        fn walk(n: &Node, s: &mut String) {
            if let Some(t) = n.text() {
                s.push_str(t);
            }
            for c in n.children() {
                walk(c, s);
            }
        }
        walk(self, &mut s);
        s
    }
    /// Debug and test invariant: schema content rules, no empty text nodes, merged adjacent text runs.
    pub fn check(&self) -> Result<(), SchemaError> {
        if self.is_text() {
            return match self.text() {
                Some(t) if !t.is_empty() => Ok(()),
                _ => Err(SchemaError("empty text node".into())),
            };
        }
        if !self.ty().valid_content(self.content()) {
            return Err(SchemaError(format!("invalid content for {}: {:?}", self.ty().name(), self.0.content)));
        }
        for w in self.children().windows(2) {
            if w[0].is_text() && w[1].is_text() && w[0].marks() == w[1].marks() {
                return Err(SchemaError("adjacent text runs with equal marks".into()));
            }
        }
        self.children().iter().try_for_each(Node::check)
    }
}
