//! `Slice` and the replace algorithm of prosemirror-model (`replace.ts`): the one way a range of a doc is swapped for
//! other content, shared by every step.
use crate::node::{Fragment, Node};
use crate::pos::{Pos, ResolvedPos};

/// A step or replace that does not fit the doc. ProseMirror's `ReplaceError` and `TransformError`.
#[derive(Debug, Clone, PartialEq)]
pub struct StepError(pub String);

impl std::fmt::Display for StepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for StepError {}

pub(crate) fn err<T>(m: impl Into<String>) -> Result<T, StepError> {
    Err(StepError(m.into()))
}

/// Turns a missing value ProseMirror would have thrown on into a `StepError` the caller can refuse.
pub(crate) trait Need<T> {
    fn need(self, what: &str) -> Result<T, StepError>;
}

impl<T> Need<T> for Option<T> {
    fn need(self, what: &str) -> Result<T, StepError> {
        self.ok_or_else(|| StepError(format!("ProseMirror would throw here: {what}")))
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Slice {
    pub content: Fragment,
    pub open_start: u32,
    pub open_end: u32,
}

impl Slice {
    pub fn new(content: Fragment, open_start: u32, open_end: u32) -> Self {
        Self { content, open_start, open_end }
    }
    pub fn empty() -> Self {
        Self::default()
    }
    pub fn from_nodes(nodes: Vec<Node>) -> Self {
        Self::new(Fragment::from_vec(nodes), 0, 0)
    }
    pub fn from_fragment(content: Fragment) -> Self {
        Self::new(content, 0, 0)
    }
    pub fn size(&self) -> u32 {
        self.content.size().saturating_sub(self.open_start + self.open_end)
    }
    /// ProseMirror's `Slice.maxOpen`.
    pub fn max_open(fragment: Fragment, open_isolating: bool) -> Slice {
        let (mut open_start, mut open_end) = (0, 0);
        let mut n = fragment.first_child().cloned();
        while let Some(c) = n.filter(|c| !c.is_leaf() && (open_isolating || !c.ty().is_isolating())) {
            open_start += 1;
            n = c.first_child().cloned();
        }
        let mut n = fragment.last_child().cloned();
        while let Some(c) = n.filter(|c| !c.is_leaf() && (open_isolating || !c.ty().is_isolating())) {
            open_end += 1;
            n = c.last_child().cloned();
        }
        Slice::new(fragment, open_start, open_end)
    }

    /// ProseMirror's `insertAt`: `fragment` placed at `pos` of the (flattened) slice, `None` when it does not fit.
    pub fn insert_at(&self, pos: u32, fragment: &Fragment) -> Option<Slice> {
        insert_into(&self.content, pos + self.open_start, fragment, self.open_start as i64 + 1, self.open_end as i64 + 1, None)
            .map(|content| Slice::new(content, self.open_start, self.open_end))
    }

    /// ProseMirror's `removeBetween`.
    pub fn remove_between(&self, from: u32, to: u32) -> Result<Slice, StepError> {
        Ok(Slice::new(remove_range(&self.content, from + self.open_start, to + self.open_start)?, self.open_start, self.open_end))
    }
}

fn remove_range(content: &Fragment, from: u32, to: u32) -> Result<Fragment, StepError> {
    let (index, offset) = content.find_index(from);
    let (index_to, offset_to) = content.find_index(to);
    let child = content.maybe_child(index);
    if offset == from || child.is_some_and(Node::is_text) {
        if offset_to != to && !content.maybe_child(index_to).is_some_and(Node::is_text) {
            return err("Removing non-flat range");
        }
        return Ok(content.cut(0, from).append(&content.cut(to, content.size())));
    }
    if index != index_to {
        return err("Removing non-flat range");
    }
    let child = child.ok_or_else(|| StepError("Removing non-flat range".into()))?;
    let inner = remove_range(child.content(), from - offset - 1, to - offset - 1)?;
    Ok(content.replace_child(index, child.copy(inner)))
}

fn insert_into(content: &Fragment, dist: u32, insert: &Fragment, open_start: i64, open_end: i64, parent: Option<&Node>) -> Option<Fragment> {
    let (index, offset) = content.find_index(dist);
    let child = content.maybe_child(index);
    if offset == dist || child.is_some_and(Node::is_text) {
        if let Some(p) = parent {
            if open_start <= 0 && open_end <= 0 && !p.can_replace_all(index, index, insert) {
                return None;
            }
        }
        return Some(content.cut(0, dist).append(insert).append(&content.cut(dist, content.size())));
    }
    let child = child?;
    let inner = insert_into(
        child.content(),
        dist - offset - 1,
        insert,
        if index == 0 { open_start - 1 } else { 0 },
        if index == content.len() - 1 { open_end - 1 } else { 0 },
        Some(child),
    )?;
    Some(content.replace_child(index, child.copy(inner)))
}

fn check_join(main: &Node, sub: &Node) -> Result<(), StepError> {
    if sub.ty().compatible_content(main.ty()) {
        Ok(())
    } else {
        err(format!("cannot join {} onto {}", sub.ty().name(), main.ty().name()))
    }
}

fn joinable(before: &ResolvedPos, after: &ResolvedPos, depth: u32) -> Result<Node, StepError> {
    let node = before.node(depth).clone();
    check_join(&node, after.node(depth))?;
    Ok(node)
}

fn add_node(child: Node, target: &mut Vec<Node>) {
    if let Some(last) = target.last_mut() {
        if child.is_text() && last.is_text() && child.marks() == last.marks() {
            *last = Node::new_text(&format!("{}{}", last.text().unwrap_or(""), child.text().unwrap_or("")), child.marks().clone());
            return;
        }
    }
    target.push(child);
}

fn add_range(start: Option<&ResolvedPos>, end: Option<&ResolvedPos>, depth: u32, target: &mut Vec<Node>) {
    let Some(node) = end.or(start).map(|r| r.node(depth).clone()) else { return };
    let mut start_index = 0;
    let end_index = end.map_or(node.child_count(), |e| e.index(depth));
    if let Some(s) = start {
        start_index = s.index(depth);
        if s.depth() > depth {
            start_index += 1;
        } else if s.text_offset() > 0 {
            if let Some(n) = s.node_after() {
                add_node(n, target);
            }
            start_index += 1;
        }
    }
    for i in start_index..end_index {
        add_node(node.child(i).clone(), target);
    }
    if let Some(e) = end {
        if e.depth() == depth && e.text_offset() > 0 {
            if let Some(n) = e.node_before() {
                add_node(n, target);
            }
        }
    }
}

fn close(node: &Node, content: Fragment) -> Result<Node, StepError> {
    if !node.ty().valid_content(&content) {
        return err(format!("Invalid content for node {}", node.ty().name()));
    }
    Ok(node.copy(content))
}

fn replace_three_way(from: &ResolvedPos, start: &ResolvedPos, end: &ResolvedPos, to: &ResolvedPos, depth: u32) -> Result<Fragment, StepError> {
    let open_start = if from.depth() > depth { Some(joinable(from, start, depth + 1)?) } else { None };
    let open_end = if to.depth() > depth { Some(joinable(end, to, depth + 1)?) } else { None };
    let mut content = Vec::new();
    add_range(None, Some(from), depth, &mut content);
    match (&open_start, &open_end) {
        (Some(os), Some(oe)) if start.index(depth) == end.index(depth) => {
            check_join(os, oe)?;
            add_node(close(os, replace_three_way(from, start, end, to, depth + 1)?)?, &mut content);
        }
        _ => {
            if let Some(os) = &open_start {
                add_node(close(os, replace_two_way(from, start, depth + 1)?)?, &mut content);
            }
            add_range(Some(start), Some(end), depth, &mut content);
            if let Some(oe) = &open_end {
                add_node(close(oe, replace_two_way(end, to, depth + 1)?)?, &mut content);
            }
        }
    }
    add_range(Some(to), None, depth, &mut content);
    Ok(Fragment::from_vec(content))
}

fn replace_two_way(from: &ResolvedPos, to: &ResolvedPos, depth: u32) -> Result<Fragment, StepError> {
    let mut content = Vec::new();
    add_range(None, Some(from), depth, &mut content);
    if from.depth() > depth {
        let ty = joinable(from, to, depth + 1)?;
        add_node(close(&ty, replace_two_way(from, to, depth + 1)?)?, &mut content);
    }
    add_range(Some(to), None, depth, &mut content);
    Ok(Fragment::from_vec(content))
}

fn prepare_slice_for_replace(slice: &Slice, along: &ResolvedPos) -> Result<(ResolvedPos, ResolvedPos), StepError> {
    let extra = along.depth().checked_sub(slice.open_start).ok_or_else(|| StepError("slice opens too deep".into()))?;
    let mut node = along.node(extra).copy(slice.content.clone());
    for i in (0..extra).rev() {
        node = along.node(i).copy(Fragment::from_vec(vec![node]));
    }
    let r = |p: u32| node.resolve(Pos::new(p)).map_err(|e| StepError(e.to_string()));
    let end = node.content_size().checked_sub(slice.open_end + extra).ok_or_else(|| StepError("slice closes too deep".into()))?;
    Ok((r(slice.open_start + extra)?, r(end)?))
}

fn replace_outer(from: &ResolvedPos, to: &ResolvedPos, slice: &Slice, depth: u32) -> Result<Node, StepError> {
    let index = from.index(depth);
    let node = from.node(depth);
    if index == to.index(depth) && depth + slice.open_start < from.depth() {
        let inner = replace_outer(from, to, slice, depth + 1)?;
        Ok(node.copy(node.content().replace_child(index, inner)))
    } else if slice.content.size() == 0 {
        close(node, replace_two_way(from, to, depth)?)
    } else if slice.open_start == 0 && slice.open_end == 0 && from.depth() == depth && to.depth() == depth {
        let parent = from.parent();
        let c = parent.content();
        let joined = c.cut(0, from.parent_offset).append(&slice.content).append(&c.cut(to.parent_offset, c.size()));
        close(parent, joined)
    } else {
        let (start, end) = prepare_slice_for_replace(slice, from)?;
        close(node, replace_three_way(from, &start, &end, to, depth)?)
    }
}

/// `doc` with `[from, to)` replaced by `slice`.
pub fn replace(doc: &Node, from: Pos, to: Pos, slice: &Slice) -> Result<Node, StepError> {
    let (f, t) = (doc.resolve(from).map_err(|e| StepError(e.to_string()))?, doc.resolve(to).map_err(|e| StepError(e.to_string()))?);
    if slice.open_start > f.depth() {
        return err("Inserted content deeper than insertion position");
    }
    if i64::from(f.depth()) - i64::from(slice.open_start) != i64::from(t.depth()) - i64::from(slice.open_end) {
        return err("Inconsistent open depths");
    }
    replace_outer(&f, &t, slice, 0)
}
