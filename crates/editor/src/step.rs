//! Steps: the only way a document changes. Each applies to a doc, inverts against the doc it was applied to, maps
//! through other steps, and reports a `StepMap`.
use crate::mapping::{Assoc, Mapping, StepMap};
use crate::node::{Fragment, Node};
use crate::pos::{Pos, ResolvedPos};
use crate::schema::{content_allows, Mark, NodeType};

#[derive(Debug, Clone, PartialEq)]
pub struct StepError(pub String);

impl std::fmt::Display for StepError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for StepError {}

fn err<T>(m: impl Into<String>) -> Result<T, StepError> {
    Err(StepError(m.into()))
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
    pub fn size(&self) -> u32 {
        self.content.size().saturating_sub(self.open_start + self.open_end)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Replace { from: Pos, to: Pos, slice: Slice },
    AddMark { from: Pos, to: Pos, mark: Mark },
    RemoveMark { from: Pos, to: Pos, mark: Mark },
    /// Changes a node's type or attrs, keeping its content (paragraph ⇄ heading, heading level, code language, list
    /// kind). Identity position map.
    SetType { pos: Pos, ty: NodeType },
}

// The replace algorithm below is ProseMirror's (prosemirror-model `replace.ts`), over this crate's `Node`.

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
    let node = end.or(start).expect("one end").node(depth).clone();
    let mut start_index = 0;
    let end_index = end.map_or(node.child_count(), |e| e.index(depth));
    if let Some(s) = start {
        start_index = s.index(depth);
        if s.depth() > depth {
            start_index += 1;
        } else if s.text_offset() > 0 {
            add_node(s.node_after().expect("text"), target);
            start_index += 1;
        }
    }
    for i in start_index..end_index {
        add_node(node.child(i).clone(), target);
    }
    if let Some(e) = end {
        if e.depth() == depth && e.text_offset() > 0 {
            add_node(e.node_before().expect("text"), target);
        }
    }
}

fn close(node: &Node, content: Fragment) -> Result<Node, StepError> {
    if !content_allows(node.ty(), content.as_slice()) {
        return err(format!("invalid content for {}", node.ty().name()));
    }
    Ok(node.copy(content))
}

fn replace_three_way(
    from: &ResolvedPos,
    start: &ResolvedPos,
    end: &ResolvedPos,
    to: &ResolvedPos,
    depth: u32,
) -> Result<Fragment, StepError> {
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
    let (f, t) = (
        doc.resolve(from).map_err(|e| StepError(e.to_string()))?,
        doc.resolve(to).map_err(|e| StepError(e.to_string()))?,
    );
    if slice.open_start > f.depth() {
        return err("inserted content deeper than insertion position");
    }
    if i64::from(f.depth()) - i64::from(slice.open_start) != i64::from(t.depth()) - i64::from(slice.open_end) {
        return err("inconsistent open depths");
    }
    replace_outer(&f, &t, slice, 0)
}

fn map_inline(frag: &Fragment, f: &dyn Fn(&Node, &Node) -> Node, parent: &Node) -> Fragment {
    Fragment::from_vec(
        frag.iter()
            .map(|c| {
                let c = if c.content().size() > 0 { c.copy(map_inline(c.content(), f, c)) } else { c.clone() };
                if c.ty().is_inline() { f(&c, parent) } else { c }
            })
            .collect(),
    )
}

fn marked_slice(doc: &Node, from: Pos, to: Pos, f: &dyn Fn(&Node, &Node) -> Node) -> Result<Slice, StepError> {
    let old = doc.slice(from, to);
    let f_r = doc.resolve(from).map_err(|e| StepError(e.to_string()))?;
    let parent = f_r.node(f_r.shared_depth(to)).clone();
    Ok(Slice::new(map_inline(&old.content, f, &parent), old.open_start, old.open_end))
}

impl Step {
    pub fn apply(&self, doc: &Node) -> Result<Node, StepError> {
        match self {
            Step::Replace { from, to, slice } => replace(doc, *from, *to, slice),
            Step::AddMark { from, to, mark } => {
                let m = mark.clone();
                let slice = marked_slice(doc, *from, *to, &move |n, parent| {
                    if parent.ty().allows_marks() { n.with_marks(n.marks().with(&m)) } else { n.clone() }
                })?;
                replace(doc, *from, *to, &slice)
            }
            Step::RemoveMark { from, to, mark } => {
                let m = mark.clone();
                let slice = marked_slice(doc, *from, *to, &move |n, _| n.with_marks(n.marks().without(&m)))?;
                replace(doc, *from, *to, &slice)
            }
            Step::SetType { pos, ty } => {
                let r = doc.resolve(*pos).map_err(|e| StepError(e.to_string()))?;
                let Some(node) = r.node_after().filter(|n| !n.is_text()) else { return err("no node to retype") };
                let parent = r.parent();
                let new = node.with_type(ty.clone());
                if !content_allows(new.ty(), new.children()) {
                    return err("content does not fit the new type");
                }
                let mut kids = parent.children().to_vec();
                kids[r.index(r.depth())] = new;
                if !content_allows(parent.ty(), &kids) {
                    return err("new type not allowed here");
                }
                rebuild(doc, &r, parent.copy(Fragment::from_vec(kids)))
            }
        }
    }

    /// The step that undoes this one, given the doc it was applied to.
    pub fn invert(&self, before: &Node) -> Step {
        match self {
            Step::Replace { from, to, .. } => {
                let removed = before.slice(*from, *to);
                let size = self.step_map().ranges().first().map_or(0, |r| r.2);
                Step::Replace { from: *from, to: Pos::new(from.get() + size), slice: removed }
            }
            // A mark step may have changed only part of its range, so undo restores the old slice exactly.
            Step::AddMark { from, to, .. } | Step::RemoveMark { from, to, .. } => {
                Step::Replace { from: *from, to: *to, slice: before.slice(*from, *to) }
            }
            Step::SetType { pos, .. } => {
                let old = before.node_at(*pos).map_or(NodeType::Paragraph, |n| n.ty().clone());
                Step::SetType { pos: *pos, ty: old }
            }
        }
    }

    /// The step rebased over `m`; `None` when what it touched is gone.
    pub fn map(&self, m: &Mapping) -> Option<Step> {
        match self {
            Step::Replace { from, to, slice } => {
                let (f, fd) = m.map_result(*from, Assoc::After);
                let (t, td) = m.map_result(*to, Assoc::Before);
                if fd && td {
                    return None;
                }
                Some(Step::Replace { from: f, to: t.max(f), slice: slice.clone() })
            }
            Step::AddMark { from, to, mark } | Step::RemoveMark { from, to, mark } => {
                let (f, fd) = m.map_result(*from, Assoc::After);
                let (t, td) = m.map_result(*to, Assoc::Before);
                if (fd && td) || f >= t {
                    return None;
                }
                Some(match self {
                    Step::AddMark { .. } => Step::AddMark { from: f, to: t, mark: mark.clone() },
                    _ => Step::RemoveMark { from: f, to: t, mark: mark.clone() },
                })
            }
            Step::SetType { pos, ty } => {
                let (p, d) = m.map_result(*pos, Assoc::After);
                (!d).then(|| Step::SetType { pos: p, ty: ty.clone() })
            }
        }
    }

    pub fn step_map(&self) -> StepMap {
        match self {
            Step::Replace { from, to, slice } => StepMap::new(vec![(from.get(), to.get() - from.get(), slice.size())]),
            _ => StepMap::empty(),
        }
    }
}

/// Rebuilds the ancestors of `r`'s parent around `new_parent`.
fn rebuild(_doc: &Node, r: &ResolvedPos, new_parent: Node) -> Result<Node, StepError> {
    let mut node = new_parent;
    for d in (0..r.depth()).rev() {
        let anc = r.node(d);
        node = anc.copy(anc.content().replace_child(r.index(d), node));
    }
    Ok(node)
}
