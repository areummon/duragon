//! Structural edits of prosemirror-transform (`structure.ts`): lift, wrap, `setBlockType`, and the predicates that
//! guard them (`canSplit`, `canJoin`, `joinPoint`, `insertPoint`, `liftTarget`, `findWrapping`).
use crate::content::ContentMatch;
use crate::node::{BlockKey, Fragment, Node};
use crate::pos::{NodeRange, Pos};
use crate::schema::{Kind, MarkSet, NodeType};
use crate::slice::{err, Slice, StepError};
use crate::step::Step;
use crate::transform::newline_conversion;
use crate::tx::Transaction;

fn can_cut(node: &Node, start: usize, end: usize) -> bool {
    (start == 0 || node.can_delete(start, node.child_count())) && (end == node.child_count() || node.can_delete(0, end))
}

/// The depth a range can be lifted to, or `None`.
pub fn lift_target(range: &NodeRange) -> Option<u32> {
    let parent = range.parent();
    let content = parent.content().cut_by_index(range.start_index(), range.end_index());
    let (mut depth, mut before, mut after) = (range.depth as i64, 0usize, 0usize);
    loop {
        let du = depth as u32;
        let node = range.from.node(du);
        let index = range.from.index(du) + before;
        let end_index = range.to.index_after(du) - after;
        if du < range.depth && node.can_replace_all(index, end_index, &content) {
            return Some(du);
        }
        if depth == 0 || node.ty().is_isolating() || !can_cut(node, index, end_index) {
            return None;
        }
        if index > 0 {
            before = 1;
        }
        if end_index < node.child_count() {
            after = 1;
        }
        depth -= 1;
    }
}

fn find_wrapping_outside(range: &NodeRange, ty: &NodeType) -> Option<Vec<Kind>> {
    let (parent, start, end) = (range.parent(), range.start_index(), range.end_index());
    let around = parent.content_match_at(start).find_wrapping(ty.kind())?;
    let outer = around.first().copied().unwrap_or_else(|| ty.kind());
    let outer_ty = outer.default_type()?;
    parent.can_replace_with(start, end, &outer_ty, None).then_some(around)
}

fn find_wrapping_inside(range: &NodeRange, ty: &NodeType) -> Option<Vec<Kind>> {
    let (parent, start, end) = (range.parent(), range.start_index(), range.end_index());
    let inner = parent.child(start);
    let inside = ty.content_match().find_wrapping(inner.ty().kind())?;
    let last = inside.last().copied().unwrap_or_else(|| ty.kind());
    let mut m: Option<ContentMatch> = Some(ContentMatch::start(last));
    for i in start..end {
        m = m.and_then(|m| m.match_type(parent.child(i).ty()));
    }
    m.is_some_and(|m| m.valid_end()).then_some(inside)
}

/// ProseMirror's `findWrapping`: the nodes (outermost first) that wrap `range` in `ty` so the doc stays valid.
pub fn find_wrapping(range: &NodeRange, ty: &NodeType, inner_range: Option<&NodeRange>) -> Option<Vec<NodeType>> {
    let around = find_wrapping_outside(range, ty)?;
    let inside = find_wrapping_inside(inner_range.unwrap_or(range), ty)?;
    let mut out: Vec<NodeType> = around.iter().filter_map(|k| k.default_type()).collect();
    out.push(ty.clone());
    out.extend(inside.iter().filter_map(|k| k.default_type()));
    Some(out)
}

fn type_at(types: Option<&[Option<NodeType>]>, i: i64) -> Option<&NodeType> {
    usize::try_from(i).ok().and_then(|i| types?.get(i)?.as_ref())
}

/// ProseMirror's `canSplit`.
pub fn can_split(doc: &Node, pos: Pos, depth: u32, types_after: Option<&[Option<NodeType>]>) -> bool {
    let Ok(r) = doc.resolve(pos) else { return false };
    let base = i64::from(r.depth()) - i64::from(depth);
    let inner_type = types_after.and_then(|t| t.last()).and_then(Option::as_ref).unwrap_or_else(|| r.parent().ty());
    if base < 0
        || r.parent().ty().is_isolating()
        || !r.parent().can_delete(r.index(r.depth()), r.parent().child_count())
        || !inner_type.valid_content(&r.parent().content().cut_by_index(r.index(r.depth()), r.parent().child_count()))
    {
        return false;
    }
    let mut d = i64::from(r.depth()) - 1;
    let mut i = i64::from(depth) - 2;
    while d > base {
        let node = r.node(d as u32);
        let index = r.index(d as u32);
        if node.ty().is_isolating() {
            return false;
        }
        let mut rest = node.content().cut_by_index(index, node.child_count());
        if let Some(o) = type_at(types_after, i + 1) {
            rest = rest.replace_child(0, Node::with_fragment(o.clone(), Fragment::empty(), MarkSet::new(), BlockKey::fresh()));
        }
        let after = type_at(types_after, i).unwrap_or_else(|| node.ty());
        if !node.can_delete(index + 1, node.child_count()) || !after.valid_content(&rest) {
            return false;
        }
        d -= 1;
        i -= 1;
    }
    let index = r.index_after(base as u32);
    let base_type = types_after.and_then(|t| t.first()).and_then(Option::as_ref).unwrap_or_else(|| r.node(base as u32 + 1).ty());
    r.node(base as u32).can_replace_with(index, index, base_type, None)
}

fn joinable(a: Option<&Node>, b: Option<&Node>) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return false };
    !a.is_leaf() && can_append_with_substituted_linebreaks(a, b)
}

fn can_append_with_substituted_linebreaks(a: &Node, b: &Node) -> bool {
    if b.content_size() == 0 {
        return a.ty().compatible_content(b.ty());
    }
    let mut m = Some(a.content_match_at(a.child_count()));
    for child in b.children() {
        let kind = if child.ty().kind() == Kind::HardBreak { Kind::Text } else { child.ty().kind() };
        m = m.and_then(|m| m.match_kind(kind));
        if m.is_none() || !a.ty().allows_mark_set(child.marks()) {
            return false;
        }
    }
    m.is_some_and(|m| m.valid_end())
}

/// ProseMirror's `canJoin`.
pub fn can_join(doc: &Node, pos: Pos) -> bool {
    let Ok(r) = doc.resolve(pos) else { return false };
    let index = r.index(r.depth());
    joinable(r.node_before().as_ref(), r.node_after().as_ref()) && r.parent().can_delete(index, index + 1)
}

/// ProseMirror's `joinPoint`: the closest position at or around `pos` where joining is possible.
pub fn join_point(doc: &Node, pos: Pos, dir: i32) -> Option<Pos> {
    let r = doc.resolve(pos).ok()?;
    let mut pos = pos;
    let mut d = r.depth() as i64;
    loop {
        let du = d as u32;
        let mut index = r.index(du);
        let (before, after);
        if du == r.depth() {
            before = r.node_before();
            after = r.node_after();
        } else if dir > 0 {
            before = Some(r.node(du + 1).clone());
            index += 1;
            after = r.node(du).maybe_child(index).cloned();
        } else {
            before = index.checked_sub(1).and_then(|i| r.node(du).maybe_child(i)).cloned();
            after = Some(r.node(du + 1).clone());
        }
        if before.as_ref().is_some_and(|b| !b.is_textblock()) && joinable(before.as_ref(), after.as_ref()) && r.node(du).can_delete(index, index + 1) {
            return Some(pos);
        }
        if d == 0 {
            return None;
        }
        pos = Pos::new(if dir < 0 { r.before(du) } else { r.after(du) });
        d -= 1;
    }
}

/// ProseMirror's `insertPoint`: where a node of `ty` can go at or next to `pos`.
pub fn insert_point(doc: &Node, pos: Pos, ty: &NodeType) -> Option<Pos> {
    let r = doc.resolve(pos).ok()?;
    let i = r.index(r.depth());
    if r.parent().can_replace_with(i, i, ty, None) {
        return Some(pos);
    }
    if r.parent_offset == 0 {
        for d in (0..r.depth()).rev() {
            let index = r.index(d);
            if r.node(d).can_replace_with(index, index, ty, None) {
                return Some(Pos::new(r.before(d + 1)));
            }
            if index > 0 {
                return None;
            }
        }
    }
    if r.parent_offset == r.parent().content_size() {
        for d in (0..r.depth()).rev() {
            let index = r.index_after(d);
            if r.node(d).can_replace_with(index, index, ty, None) {
                return Some(Pos::new(r.after(d + 1)));
            }
            if index < r.node(d).child_count() {
                return None;
            }
        }
    }
    None
}

impl Transaction {
    /// `Transform.lift`: moves the range out of its parent up to depth `target`, splitting the parents it leaves.
    pub fn lift(&mut self, range: &NodeRange, target: u32) -> Result<&mut Self, StepError> {
        let (from, to, depth) = (&range.from, &range.to, range.depth);
        let (gap_start, gap_end) = (from.before(depth + 1), to.after(depth + 1));
        let (mut start, mut end) = (gap_start, gap_end);
        let (mut before, mut open_start) = (Fragment::empty(), 0u32);
        let mut splitting = false;
        let mut d = depth;
        while d > target {
            if splitting || from.index(d) > 0 {
                splitting = true;
                before = Fragment::from_node(from.node(d).copy(before));
                open_start += 1;
            } else {
                start -= 1;
            }
            d -= 1;
        }
        let (mut after, mut open_end) = (Fragment::empty(), 0u32);
        let mut splitting = false;
        let mut d = depth;
        while d > target {
            if splitting || to.after(d + 1) < to.end(d) {
                splitting = true;
                after = Fragment::from_node(to.node(d).copy(after));
                open_end += 1;
            } else {
                end += 1;
            }
            d -= 1;
        }
        let insert = before.size() - open_start;
        self.step(Step::ReplaceAround {
            from: Pos::new(start),
            to: Pos::new(end),
            gap_from: Pos::new(gap_start),
            gap_to: Pos::new(gap_end),
            slice: Slice::new(before.append(&after), open_start, open_end),
            insert,
            structure: true,
        })
    }

    /// `Transform.wrap`: wraps the range in `wrappers` (outermost first).
    pub fn wrap(&mut self, range: &NodeRange, wrappers: &[NodeType]) -> Result<&mut Self, StepError> {
        let mut content = Fragment::empty();
        for w in wrappers.iter().rev() {
            if content.size() > 0 {
                let ok = w.content_match().match_fragment(&content, 0, content.len()).is_some_and(|m| m.valid_end());
                if !ok {
                    return err("Wrapper type given to Transform.wrap does not form valid content of its parent wrapper");
                }
            }
            content = Fragment::from_node(Node::with_fragment(w.clone(), content, MarkSet::new(), BlockKey::fresh()));
        }
        let (start, end) = (Pos::new(range.start()), Pos::new(range.end()));
        self.step(Step::ReplaceAround { from: start, to: end, gap_from: start, gap_to: end, slice: Slice::new(content, 0, 0), insert: wrappers.len() as u32, structure: true })
    }

    /// `Transform.setBlockType`: retypes every textblock in `[from, to]` that can take `ty`.
    pub fn set_block_type(&mut self, from: Pos, to: Pos, ty: &NodeType) -> Result<&mut Self, StepError> {
        if !ty.is_textblock() {
            return err("Type given to setBlockType should be a textblock");
        }
        let map_from = self.steps().len();
        let doc = self.doc().clone();
        let mut failed: Option<StepError> = None;
        doc.nodes_between(from.get(), to.get(), &mut |node, pos, _, _| {
            if failed.is_some() {
                return false;
            }
            if !(node.is_textblock() && !node.has_markup(ty, None)) {
                return true;
            }
            let pos_now = self.mapping().slice_from(map_from).map(Pos::new(pos), crate::Assoc::After);
            let can_change = self.doc().resolve(pos_now).is_ok_and(|r| {
                let index = r.index(r.depth());
                r.parent().can_replace_with(index, index + 1, ty, None)
            });
            if !can_change {
                return true;
            }
            if let Err(e) = self.retype_textblock(node, pos, ty, map_from) {
                failed = Some(e);
            }
            false
        });
        match failed {
            Some(e) => Err(e),
            None => Ok(self),
        }
    }

    fn retype_textblock(&mut self, node: &Node, pos: u32, ty: &NodeType, map_from: usize) -> Result<(), StepError> {
        let convert = newline_conversion(ty);
        if convert == Some(false) {
            self.replace_linebreaks(node, Pos::new(pos), map_from)?;
        }
        let at = self.mapping().slice_from(map_from).map(Pos::new(pos), crate::Assoc::After);
        self.clear_incompatible(at, ty, None, convert.is_none())?;
        let mapping = self.mapping().slice_from(map_from);
        let start = mapping.map(Pos::new(pos), crate::Assoc::After);
        let end = mapping.map(Pos::new(pos + node.size()), crate::Assoc::After);
        let new = Node::with_fragment(ty.clone(), Fragment::empty(), node.marks().clone(), node.key());
        self.step(Step::ReplaceAround {
            from: start,
            to: end,
            gap_from: Pos::new(start.get() + 1),
            gap_to: Pos::new(end.get() - 1),
            slice: Slice::from_nodes(vec![new]),
            insert: 1,
            structure: true,
        })?;
        if convert == Some(true) {
            self.replace_newlines(node, Pos::new(pos), map_from)?;
        }
        Ok(())
    }
}
