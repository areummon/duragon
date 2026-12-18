//! `Slice` and the replace algorithm of prosemirror-model: the one way a range of a doc is swapped for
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
            let a = last.text().unwrap_or("");
            let b = child.text().unwrap_or("");
            let mut joined = String::with_capacity(a.len() + b.len());
            joined.push_str(a);
            joined.push_str(b);
            *last = Node::new_text(&joined, child.marks().clone());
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

fn same_text_marks(a: &Node, b: &Node) -> bool {
    a.is_text() && a.marks() == b.marks()
}

fn replace_flat_inline(parent: &Node, from: &ResolvedPos, to: &ResolvedPos, insert: &Fragment) -> Result<Node, StepError> {
    let c = parent.content();
    let depth = from.depth();
    let (fi, fo) = (from.index(depth), from.text_offset());
    let (ti, to_off) = (to.index(depth), to.text_offset());

    if insert.len() <= 1 && insert.first_child().is_none_or(Node::is_text) {
        let ins_node = insert.first_child();
        let target = if from.pos == to.pos {
            if fo > 0 {
                Some((fi, fo, fo))
            } else if fi > 0 && c.child(fi - 1).is_text() && ins_node.is_none_or(|ins| c.child(fi - 1).marks() == ins.marks()) {
                let sz = c.child(fi - 1).size();
                Some((fi - 1, sz, sz))
            } else if fi < c.len() && c.child(fi).is_text() && ins_node.is_none_or(|ins| c.child(fi).marks() == ins.marks()) {
                Some((fi, 0, 0))
            } else {
                None
            }
        } else if fi == ti {
            Some((fi, fo, to_off))
        } else if ti == fi + 1 && to_off == 0 {
            Some((fi, fo, c.child(fi).size()))
        } else {
            None
        };
        if let Some((idx, lo, hi)) = target {
            let child = c.child(idx);
            if child.is_text() && ins_node.is_none_or(|ins| ins.marks() == child.marks()) {
                let existing = child.text().unwrap_or("");
                let ins_text = ins_node.and_then(Node::text).unwrap_or("");
                let new_len = existing.len() - (hi - lo) as usize + ins_text.len();
                let safe_left = lo > 0 || idx == 0 || !same_text_marks(c.child(idx - 1), child);
                let safe_right = hi < child.size() || idx + 1 == c.len() || !same_text_marks(c.child(idx + 1), child);
                if new_len > 0 && safe_left && safe_right {
                    let mut s = String::with_capacity(new_len);
                    s.push_str(&existing[..lo as usize]);
                    s.push_str(ins_text);
                    s.push_str(&existing[hi as usize..]);
                    let merged = Node::new_text(&s, child.marks().clone());
                    return close(parent, c.replace_child(idx, merged));
                }
            }
        }
    }

    enum PendingText<'a> {
        Whole(&'a Node),
        Slice(&'a str, &'a crate::schema::MarkSet),
        Owned(String, crate::schema::MarkSet),
    }

    fn flush(out: &mut Vec<Node>, pending: &mut Option<PendingText<'_>>) {
        match pending.take() {
            Some(PendingText::Whole(n)) => out.push(n.clone()),
            Some(PendingText::Slice(s, m)) if !s.is_empty() => out.push(Node::new_text(s, m.clone())),
            Some(PendingText::Owned(s, m)) if !s.is_empty() => out.push(Node::new_text(&s, m)),
            _ => {}
        }
    }

    fn push_slice<'a>(out: &mut Vec<Node>, pending: &mut Option<PendingText<'a>>, s: &'a str, marks: &'a crate::schema::MarkSet) {
        if s.is_empty() {
            return;
        }
        match pending {
            Some(PendingText::Whole(n)) if n.marks() == marks => {
                let prev = n.text().unwrap_or("");
                let mut buf = String::with_capacity(prev.len() + s.len());
                buf.push_str(prev);
                buf.push_str(s);
                *pending = Some(PendingText::Owned(buf, marks.clone()));
            }
            Some(PendingText::Slice(prev, pm)) if *pm == marks => {
                let mut buf = String::with_capacity(prev.len() + s.len());
                buf.push_str(prev);
                buf.push_str(s);
                *pending = Some(PendingText::Owned(buf, marks.clone()));
            }
            Some(PendingText::Owned(buf, pm)) if pm == marks => {
                buf.push_str(s);
            }
            _ => {
                flush(out, pending);
                *pending = Some(PendingText::Slice(s, marks));
            }
        }
    }

    fn push_node<'a>(out: &mut Vec<Node>, pending: &mut Option<PendingText<'a>>, n: &'a Node) {
        if n.is_text() {
            let s = n.text().unwrap_or("");
            if s.is_empty() {
                return;
            }
            let same = match pending {
                Some(PendingText::Whole(prev)) => prev.marks() == n.marks(),
                Some(PendingText::Slice(_, pm)) => *pm == n.marks(),
                Some(PendingText::Owned(_, pm)) => pm == n.marks(),
                None => false,
            };
            if same {
                push_slice(out, pending, s, n.marks());
            } else {
                flush(out, pending);
                *pending = Some(PendingText::Whole(n));
            }
        } else {
            flush(out, pending);
            out.push(n.clone());
        }
    }

    let suffix_start = if to_off > 0 { ti + 1 } else { ti };
    let cap = fi + insert.len() + (c.len() - suffix_start) + usize::from(fo > 0) + usize::from(to_off > 0);
    let mut out = Vec::with_capacity(cap);
    let mut pending: Option<PendingText<'_>> = None;

    for child in &c.as_slice()[..fi] {
        push_node(&mut out, &mut pending, child);
    }
    if fo > 0 {
        let ch = c.child(fi);
        push_slice(&mut out, &mut pending, &ch.text().unwrap_or("")[..fo as usize], ch.marks());
    }
    for child in insert.iter() {
        push_node(&mut out, &mut pending, child);
    }
    if to_off > 0 {
        let ch = c.child(ti);
        push_slice(&mut out, &mut pending, &ch.text().unwrap_or("")[to_off as usize..], ch.marks());
    }
    for child in &c.as_slice()[suffix_start..] {
        push_node(&mut out, &mut pending, child);
    }
    flush(&mut out, &mut pending);
    close(parent, Fragment::from_normalized_vec(out))
}

fn replace_outer(from: &ResolvedPos, to: &ResolvedPos, slice: &Slice, depth: u32) -> Result<Node, StepError> {
    let index = from.index(depth);
    let node = from.node(depth);
    if index == to.index(depth) && depth + slice.open_start < from.depth() {
        let inner = replace_outer(from, to, slice, depth + 1)?;
        Ok(node.copy(node.content().replace_child(index, inner)))
    } else if slice.open_start == 0 && slice.open_end == 0 && from.depth() == depth && to.depth() == depth {
        replace_flat_inline(from.parent(), from, to, &slice.content)
    } else if slice.content.size() == 0 {
        close(node, replace_two_way(from, to, depth)?)
    } else {
        let (start, end) = prepare_slice_for_replace(slice, from)?;
        close(node, replace_three_way(from, &start, &end, to, depth)?)
    }
}

/// `doc` with `[from, to)` replaced by `slice`.
pub fn replace(doc: &Node, from: Pos, to: Pos, slice: &Slice) -> Result<Node, StepError> {
    let f = doc.resolve(from).map_err(|e| StepError(e.to_string()))?;
    let t = if from == to { f.clone() } else { doc.resolve(to).map_err(|e| StepError(e.to_string()))? };
    if slice.open_start > f.depth() {
        return err("Inserted content deeper than insertion position");
    }
    if i64::from(f.depth()) - i64::from(slice.open_start) != i64::from(t.depth()) - i64::from(slice.open_end) {
        return err("Inconsistent open depths");
    }
    replace_outer(&f, &t, slice, 0)
}
