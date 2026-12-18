//! Positions. As in ProseMirror, a position counts one token per node boundary; text counts UTF-8 bytes, so a position
//! inside text is always a char boundary. Positions are internal and never serialized.
use crate::node::Node;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Pos(u32);

impl Pos {
    pub const fn new(n: u32) -> Self {
        Self(n)
    }
    pub const fn get(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PosError(pub String);

impl std::fmt::Display for PosError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for PosError {}

#[derive(Clone, Debug)]
struct Level {
    node: Node,
    index: usize,
    /// Absolute position where the child at `index` starts.
    offset: u32,
}

#[derive(Clone, Debug)]
pub struct ResolvedPos {
    pub pos: Pos,
    path: Vec<Level>,
    pub parent_offset: u32,
}

impl ResolvedPos {
    pub(crate) fn resolve(doc: &Node, pos: Pos) -> Result<Self, PosError> {
        if pos.get() > doc.content_size() {
            return Err(PosError(format!("position {} out of range", pos.get())));
        }
        let mut path = Vec::with_capacity(4);
        let mut start = 0;
        let mut parent_offset = pos.get();
        let mut node = doc;
        loop {
            let (index, offset) = node.content().find_index(parent_offset);
            let rem = parent_offset - offset;
            path.push(Level { node: node.clone(), index, offset: start + offset });
            if rem == 0 {
                break;
            }
            let child = node.child(index);
            if child.is_text() {
                if !child.text().unwrap_or("").is_char_boundary(rem as usize) {
                    return Err(PosError(format!("position {} splits a character", pos.get())));
                }
                break;
            }
            node = child;
            parent_offset = rem - 1;
            start += offset + 1;
        }
        Ok(Self { pos, path, parent_offset })
    }

    pub fn depth(&self) -> u32 {
        self.path.len() as u32 - 1
    }
    pub fn node(&self, depth: u32) -> &Node {
        &self.path[depth as usize].node
    }
    pub fn parent(&self) -> &Node {
        self.node(self.depth())
    }
    pub fn doc(&self) -> &Node {
        self.node(0)
    }
    /// Index into the node at `depth` of the child this position is in (or before).
    pub fn index(&self, depth: u32) -> usize {
        self.path[depth as usize].index
    }
    pub fn index_after(&self, depth: u32) -> usize {
        self.index(depth) + usize::from(!(depth == self.depth() && self.text_offset() == 0))
    }
    pub fn start(&self, depth: u32) -> u32 {
        if depth == 0 {
            0
        } else {
            self.path[depth as usize - 1].offset + 1
        }
    }
    pub fn end(&self, depth: u32) -> u32 {
        self.start(depth) + self.node(depth).content_size()
    }
    /// The position before the node at `depth` (`depth + 1` is the child the position is in or before).
    pub fn before(&self, depth: u32) -> u32 {
        assert!(depth > 0, "no position before the top level");
        if depth == self.depth() + 1 {
            return self.pos.get();
        }
        self.path[depth as usize - 1].offset
    }
    pub fn after(&self, depth: u32) -> u32 {
        assert!(depth > 0, "no position after the top level");
        if depth == self.depth() + 1 {
            return self.pos.get();
        }
        self.before(depth) + self.node(depth).size()
    }
    /// A depth given relative to this position's own (`-1` is the parent's parent), ProseMirror's `resolveDepth`.
    pub fn d(&self, rel: i32) -> u32 {
        (self.depth() as i32 + rel) as u32
    }
    pub fn text_offset(&self) -> u32 {
        self.pos.get() - self.path.last().expect("path").offset
    }
    pub fn node_after(&self) -> Option<Node> {
        let parent = self.parent();
        let (i, off) = (self.index(self.depth()), self.text_offset());
        if i >= parent.child_count() {
            return None;
        }
        let child = parent.child(i);
        if off > 0 {
            Some(child.cut(off, child.size()))
        } else {
            Some(child.clone())
        }
    }
    pub fn node_before(&self) -> Option<Node> {
        let (i, off) = (self.index(self.depth()), self.text_offset());
        if off > 0 {
            return Some(self.parent().child(i).cut(0, off));
        }
        (i > 0).then(|| self.parent().child(i - 1).clone())
    }
    /// Zero-allocation slice of the text child immediately before this position, if any.
    pub fn text_before(&self) -> Option<&str> {
        let (i, off) = (self.index(self.depth()), self.text_offset());
        if off > 0 {
            let t = self.parent().child(i).text()?;
            return Some(&t[..off as usize]);
        }
        if i > 0 {
            return self.parent().child(i - 1).text();
        }
        None
    }
    /// Zero-allocation slice of the text child immediately after this position, if any.
    pub fn text_after(&self) -> Option<&str> {
        let parent = self.parent();
        let (i, off) = (self.index(self.depth()), self.text_offset());
        if i >= parent.child_count() {
            return None;
        }
        let t = parent.child(i).text()?;
        if off > 0 {
            Some(&t[off as usize..])
        } else {
            Some(t)
        }
    }
    /// Deepest depth at which this position and `other` share an ancestor.
    pub fn shared_depth(&self, other: Pos) -> u32 {
        let mut d = self.depth();
        while d > 0 && (self.start(d) > other.get() || self.end(d) < other.get()) {
            d -= 1;
        }
        d
    }
    pub fn same_parent(&self, other: &ResolvedPos) -> bool {
        self.pos.get() - self.parent_offset == other.pos.get() - other.parent_offset
    }
    /// The marks of the text around the position, as typing would inherit them (no mark here is non-inclusive).
    pub fn marks(&self) -> crate::schema::MarkSet {
        let parent = self.parent();
        if parent.content().is_empty() {
            return Default::default();
        }
        let (i, off) = (self.index(self.depth()), self.text_offset());
        if off > 0 {
            return parent.child(i).marks().clone();
        }
        let mut main = (i > 0).then(|| parent.child(i - 1));
        let mut other = parent.children().get(i);
        if main.is_none() {
            std::mem::swap(&mut main, &mut other);
        }
        main.map(|m| m.marks().clone()).unwrap_or_default()
    }
    /// ProseMirror's `marksAcross`: the marks a replacement starting here inherits, or `None` when the position is
    /// not before an inline node. ProseMirror drops each non-inclusive mark that the node after the range end lacks;
    /// every mark in this schema is inclusive, so the range end plays no part.
    pub fn marks_across(&self) -> Option<crate::schema::MarkSet> {
        let after = self.parent().maybe_child(self.index(self.depth()))?;
        after.is_inline().then(|| after.marks().clone())
    }
    /// ProseMirror's `blockRange`: the range of siblings around both positions at the deepest depth that holds
    /// both and satisfies `pred`.
    pub fn block_range(&self, other: &ResolvedPos, pred: Option<&dyn Fn(&Node) -> bool>) -> Option<NodeRange> {
        if other.pos < self.pos {
            return other.block_range(self, pred);
        }
        let mut d = self.depth() as i64 - i64::from(self.parent().ty().inline_content() || self.pos == other.pos);
        while d >= 0 {
            let du = d as u32;
            if other.pos.get() <= self.end(du) && pred.is_none_or(|p| p(self.node(du))) {
                return Some(NodeRange { from: self.clone(), to: other.clone(), depth: du });
            }
            d -= 1;
        }
        None
    }
}

/// ProseMirror's `NodeRange`: a run of sibling nodes at one depth.
#[derive(Clone, Debug)]
pub struct NodeRange {
    pub from: ResolvedPos,
    pub to: ResolvedPos,
    pub depth: u32,
}

impl NodeRange {
    pub fn start(&self) -> u32 {
        self.from.before(self.depth + 1)
    }
    pub fn end(&self) -> u32 {
        self.to.after(self.depth + 1)
    }
    pub fn parent(&self) -> &Node {
        self.from.node(self.depth)
    }
    pub fn start_index(&self) -> usize {
        self.from.index(self.depth)
    }
    pub fn end_index(&self) -> usize {
        self.to.index_after(self.depth)
    }
}
