//! Persistent document tree. Cloning is an `Arc` bump and an edit rebuilds only the path to the change.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};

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

/// ABA-free identity token for a `Node` allocation. Keeps the allocation address pinned via `Weak`
/// without retaining the document contents after the doc is dropped.
#[derive(Clone, Debug)]
pub(crate) struct DocToken(Weak<NodeInner>);

impl DocToken {
    pub(crate) fn matches(&self, doc: &Node) -> bool {
        std::ptr::eq(self.0.as_ptr(), Arc::as_ptr(&doc.0))
    }
}

/// Callback of `nodes_between`: (node, absolute pos, parent, index); returns whether to descend.
pub type Visit<'a> = dyn FnMut(&Node, u32, Option<&Node>, usize) -> bool + 'a;

const ENDS_THRESHOLD: usize = 16;

fn empty_nodes() -> Arc<[Node]> {
    static EMPTY_NODES: OnceLock<Arc<[Node]>> = OnceLock::new();
    Arc::clone(EMPTY_NODES.get_or_init(|| Arc::from([] as [Node; 0])))
}

#[derive(Clone)]
pub struct Fragment {
    nodes: Arc<[Node]>,
    ends: Option<Arc<[u32]>>,
    size: u32,
}

impl Default for Fragment {
    fn default() -> Self {
        Self::empty()
    }
}

impl Fragment {
    pub fn empty() -> Self {
        Self { nodes: empty_nodes(), ends: None, size: 0 }
    }
    fn from_arc(nodes: Arc<[Node]>) -> Self {
        if nodes.is_empty() {
            return Self::empty();
        }
        if nodes.len() >= ENDS_THRESHOLD {
            let mut cur = 0u32;
            let ends: Arc<[u32]> = nodes
                .iter()
                .map(|n| {
                    cur += n.size();
                    cur
                })
                .collect();
            Self { nodes, ends: Some(ends), size: cur }
        } else {
            let size = nodes.iter().map(Node::size).sum();
            Self { nodes, ends: None, size }
        }
    }
    /// Drops empty text and merges adjacent text runs with equal marks.
    pub fn from_vec(nodes: Vec<Node>) -> Self {
        if nodes.is_empty() {
            return Self::empty();
        }
        let mut out: Vec<Node> = Vec::with_capacity(nodes.len());
        for n in nodes {
            out_push(&mut out, n);
        }
        Self::from_arc(Arc::from(out))
    }
    pub(crate) fn from_normalized_vec(nodes: Vec<Node>) -> Self {
        if nodes.is_empty() {
            return Self::empty();
        }
        Self::from_arc(Arc::from(nodes))
    }
    pub fn as_slice(&self) -> &[Node] {
        &self.nodes
    }
    pub fn len(&self) -> usize {
        self.nodes.len()
    }
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
    pub fn size(&self) -> u32 {
        self.size
    }
    pub fn child(&self, i: usize) -> &Node {
        &self.nodes[i]
    }
    pub fn iter(&self) -> std::slice::Iter<'_, Node> {
        self.nodes.iter()
    }
    /// Offset of child `index` within this fragment.
    pub fn offset_of(&self, index: usize) -> u32 {
        let idx = index.min(self.nodes.len());
        if idx == 0 {
            return 0;
        }
        if let Some(ends) = &self.ends {
            return ends[idx - 1];
        }
        self.nodes[..idx].iter().map(Node::size).sum()
    }
    /// Index of the child holding `offset` and the offset where that child starts. An offset at a boundary gives the
    /// child that starts there; the end of content gives `(len, size)`.
    pub fn find_index(&self, offset: u32) -> (usize, u32) {
        if let Some(ends) = &self.ends {
            let i = ends.partition_point(|&e| e < offset);
            if i >= self.nodes.len() {
                return (self.nodes.len(), self.size);
            }
            if ends[i] == offset && self.nodes[i].size() > 0 {
                return (i + 1, offset);
            }
            let start = if i == 0 { 0 } else { ends[i - 1] };
            return (i, start);
        }
        let mut cur = 0;
        for (i, c) in self.nodes.iter().enumerate() {
            let end = cur + c.size();
            if end > offset || (end == offset && c.size() == 0) {
                return (i, cur);
            }
            cur = end;
        }
        (self.nodes.len(), cur)
    }
    pub fn append(&self, other: &Fragment) -> Fragment {
        if self.is_empty() {
            return other.clone();
        }
        if other.is_empty() {
            return self.clone();
        }
        let mut v = Vec::with_capacity(self.nodes.len() + other.nodes.len());
        v.extend(self.nodes.iter().cloned());
        for n in other.iter() {
            out_push(&mut v, n.clone());
        }
        Fragment::from_arc(Arc::from(v))
    }
    pub fn cut(&self, from: u32, to: u32) -> Fragment {
        if from == 0 && to >= self.size {
            return self.clone();
        }
        if from >= to {
            return Fragment::empty();
        }
        let (start_idx, mut pos) = if let Some(ends) = &self.ends {
            if from > 0 {
                let idx = ends.partition_point(|&e| e <= from);
                if idx >= self.nodes.len() {
                    return Fragment::empty();
                }
                let p = if idx == 0 { 0 } else { ends[idx - 1] };
                (idx, p)
            } else {
                (0, 0)
            }
        } else {
            (0, 0)
        };
        let mut out = Vec::new();
        for c in &self.nodes[start_idx..] {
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
        Fragment::from_arc(Arc::from(out))
    }
    pub fn first_child(&self) -> Option<&Node> {
        self.nodes.first()
    }
    pub fn last_child(&self) -> Option<&Node> {
        self.nodes.last()
    }
    pub fn maybe_child(&self, i: usize) -> Option<&Node> {
        self.nodes.get(i)
    }
    pub fn from_node(n: Node) -> Self {
        let size = n.size();
        Self { nodes: Arc::from([n]), ends: None, size }
    }
    /// ProseMirror's `cutByIndex`.
    pub fn cut_by_index(&self, from: usize, to: usize) -> Fragment {
        if from == to {
            return Fragment::empty();
        }
        if from == 0 && to == self.nodes.len() {
            return self.clone();
        }
        Fragment::from_arc(Arc::from(&self.nodes[from..to]))
    }
    /// ProseMirror's `Fragment.nodesBetween`; `f` gets (node, absolute pos, parent, index) and returns whether to
    /// descend.
    pub fn nodes_between(&self, from: u32, to: u32, f: &mut Visit<'_>, node_start: u32, parent: Option<&Node>) {
        let (start_idx, mut pos) = if let Some(ends) = &self.ends {
            if from > 0 {
                let idx = ends.partition_point(|&e| e <= from);
                if idx >= self.nodes.len() {
                    return;
                }
                let p = if idx == 0 { 0 } else { ends[idx - 1] };
                (idx, p)
            } else {
                (0, 0)
            }
        } else {
            (0, 0)
        };
        for (i, child) in self.nodes.iter().enumerate().skip(start_idx) {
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
        let old_size = self.nodes[i].size();
        let new_size = n.size();
        let total_size = self.size - old_size + new_size;
        let mut replacement = Some(n);
        let nodes: Arc<[Node]> = self
            .nodes
            .iter()
            .enumerate()
            .map(|(idx, existing)| {
                if idx == i {
                    replacement.take().unwrap()
                } else {
                    existing.clone()
                }
            })
            .collect();
        let ends = self.ends.as_ref().map(|old_ends| {
            if old_size == new_size {
                Arc::clone(old_ends)
            } else {
                let delta = new_size as i64 - old_size as i64;
                old_ends
                    .iter()
                    .enumerate()
                    .map(|(idx, &e)| if idx < i { e } else { (e as i64 + delta) as u32 })
                    .collect()
            }
        });
        Fragment { nodes, ends, size: total_size }
    }
}

fn out_push(out: &mut Vec<Node>, n: Node) {
    if n.is_text() && n.text().is_none_or(str::is_empty) {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.is_text() && n.is_text() && last.marks() == n.marks() {
            let a = last.text().unwrap_or("");
            let b = n.text().unwrap_or("");
            let mut joined = String::with_capacity(a.len() + b.len());
            joined.push_str(a);
            joined.push_str(b);
            *last = Node::new_text(&joined, last.marks().clone());
            return;
        }
    }
    out.push(n);
}

impl PartialEq for Fragment {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.nodes, &other.nodes)
            || (self.size == other.size
                && self.nodes.len() == other.nodes.len()
                && self.nodes.iter().eq(other.nodes.iter()))
    }
}

impl std::fmt::Debug for Fragment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.nodes.iter()).finish()
    }
}

impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            || (self.0.size == other.0.size
                && self.0.ty == other.0.ty
                && self.0.marks == other.0.marks
                && self.0.text == other.0.text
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
        Self::from_arc_text(Arc::from(text), marks)
    }
    pub fn from_arc_text(text: Arc<str>, marks: MarkSet) -> Node {
        let size = text.len() as u32;
        Node(Arc::new(NodeInner {
            ty: NodeType::Text,
            size,
            text: Some(text),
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
        if self.0.marks == marks {
            return self.clone();
        }
        match &self.0.text {
            Some(t) => Node::from_arc_text(Arc::clone(t), marks),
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
    pub(crate) fn token(&self) -> DocToken {
        DocToken(Arc::downgrade(&self.0))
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
        let mut node = self;
        let mut offset = pos.get();
        loop {
            let (i, start) = node.0.content.find_index(offset);
            if i >= node.child_count() {
                return None;
            }
            let child = node.child(i);
            if start == offset || child.is_text() {
                return Some(child.clone());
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

#[cfg(test)]
mod tests {
    use super::*;

    fn linear_find_index(frag: &Fragment, offset: u32) -> (usize, u32) {
        let mut cur = 0;
        for (i, c) in frag.iter().enumerate() {
            let end = cur + c.size();
            if end > offset || (end == offset && c.size() == 0) {
                return (i, cur);
            }
            cur = end;
        }
        (frag.len(), cur)
    }

    #[test]
    fn indexed_fragment_matches_linear_across_all_offsets_and_edits() {
        let mut children = Vec::new();
        for i in 0..24 {
            if i % 3 == 0 {
                children.push(Node::leaf(NodeType::Paragraph));
            } else {
                children.push(Node::branch(NodeType::Paragraph, vec![Node::new_text(&format!("p{i}"), MarkSet::new())]));
            }
        }
        let mut frag = Fragment::from_vec(children);
        assert!(frag.ends.is_some());
        let expected_size: u32 = frag.iter().map(Node::size).sum();
        assert_eq!(frag.size(), expected_size);
        for off in 0..=frag.size() + 3 {
            assert_eq!(frag.find_index(off), linear_find_index(&frag, off), "offset {off}");
        }
        for i in 0..=frag.len() {
            let linear_off: u32 = frag.as_slice()[..i].iter().map(Node::size).sum();
            assert_eq!(frag.offset_of(i), linear_off);
        }

        let same_sz = Node::branch(NodeType::Paragraph, vec![Node::new_text("xx", MarkSet::new())]);
        frag = frag.replace_child(1, same_sz);
        let bigger = Node::branch(NodeType::Paragraph, vec![Node::new_text("much longer text", MarkSet::new())]);
        frag = frag.replace_child(10, bigger);
        let expected_size: u32 = frag.iter().map(Node::size).sum();
        assert_eq!(frag.size(), expected_size);
        for off in 0..=frag.size() + 2 {
            assert_eq!(frag.find_index(off), linear_find_index(&frag, off), "after edit offset {off}");
        }

        let doc = Node::with_fragment(NodeType::Doc, frag, MarkSet::new(), BlockKey::fresh());
        let mid = doc.content().offset_of(12);
        let end = doc.content().offset_of(18);
        let mut visited = Vec::new();
        doc.nodes_between(mid, end, &mut |n, pos, _, _| {
            if n.is_textblock() {
                visited.push(pos);
                return false;
            }
            true
        });
        let expected: Vec<u32> = (12..18).map(|i| doc.content().offset_of(i)).collect();
        assert_eq!(visited, expected);
    }

    #[test]
    fn doc_token_matches_only_same_live_allocation() {
        let a = Node::leaf(NodeType::Paragraph);
        let b = Node::leaf(NodeType::Paragraph);
        let tok = a.token();
        assert!(tok.matches(&a));
        assert!(!tok.matches(&b));
        drop(a);
        let c = Node::leaf(NodeType::Paragraph);
        assert!(!tok.matches(&c));
    }
}
