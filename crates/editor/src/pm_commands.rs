//! Ports of the prosemirror-commands and prosemirror-schema-list commands the editor's keymap and Tiptap's commands
//! run: joins, `deleteBarrier`, node selection, `wrapInList` and `liftListItem`. Each works on a `Transaction` the way
//! Tiptap's chainable state does: it reads the transaction's current doc and selection and adds steps to it, and
//! returns whether the command applies.
use crate::mapping::Assoc;
use crate::node::{Fragment, Node};
use crate::pos::{NodeRange, Pos, ResolvedPos};
use crate::schema::{Kind, NodeType};
use crate::slice::Slice;
use crate::state::{find_from, near_at, Selection};
use crate::step::Step;
use crate::structure::{can_join, can_split, find_wrapping, lift_target};
use crate::tx::Transaction;

pub(crate) fn resolve(tr: &Transaction, pos: u32) -> Option<ResolvedPos> {
    tr.doc().resolve(Pos::new(pos)).ok()
}

/// `$from` and `$to` of the transaction's selection.
pub(crate) fn from_to(tr: &Transaction) -> Option<(ResolvedPos, ResolvedPos)> {
    let (doc, sel) = (tr.doc(), tr.selection());
    Some((doc.resolve(sel.from(doc)).ok()?, doc.resolve(sel.to(doc)).ok()?))
}

/// `state.selection.$cursor`.
fn cursor(tr: &Transaction) -> Option<ResolvedPos> {
    let p = tr.selection().cursor_pos()?;
    tr.doc().resolve(p).ok()
}

fn textblock_at(node: &Node, start_side: bool, only: bool) -> bool {
    let mut scan = Some(node.clone());
    while let Some(n) = scan {
        if n.is_textblock() {
            return true;
        }
        if only && n.child_count() != 1 {
            return false;
        }
        scan = if start_side { n.first_child().cloned() } else { n.last_child().cloned() };
    }
    false
}

pub(crate) fn find_cut_before(r: &ResolvedPos) -> Option<ResolvedPos> {
    if r.parent().ty().is_isolating() {
        return None;
    }
    for i in (0..r.depth()).rev() {
        if r.index(i) > 0 {
            return r.doc().resolve(Pos::new(r.before(i + 1))).ok();
        }
        if r.node(i).ty().is_isolating() {
            break;
        }
    }
    None
}

pub(crate) fn find_cut_after(r: &ResolvedPos) -> Option<ResolvedPos> {
    if r.parent().ty().is_isolating() {
        return None;
    }
    for i in (0..r.depth()).rev() {
        let parent = r.node(i);
        if r.index(i) + 1 < parent.child_count() {
            return r.doc().resolve(Pos::new(r.after(i + 1))).ok();
        }
        if parent.ty().is_isolating() {
            break;
        }
    }
    None
}

fn join_maybe_clear(tr: &mut Transaction, pos: &ResolvedPos) -> bool {
    let (Some(before), Some(after)) = (pos.node_before(), pos.node_after()) else { return false };
    let index = pos.index(pos.depth());
    if !before.ty().compatible_content(after.ty()) {
        return false;
    }
    if before.content_size() == 0 && pos.parent().can_delete(index - 1, index) {
        return tr.delete(Pos::new(pos.pos.get() - before.size()), pos.pos).is_ok();
    }
    if !pos.parent().can_delete(index, index + 1) || !(after.is_textblock() || can_join(tr.doc(), pos.pos)) {
        return false;
    }
    tr.join(pos.pos, 1).is_ok()
}

/// `deleteBarrier`: removes the boundary at `cut` by joining, wrapping, lifting or merging text across it.
fn delete_barrier(tr: &mut Transaction, cut: &ResolvedPos, dir: i32) -> bool {
    let (Some(before), Some(after)) = (cut.node_before(), cut.node_after()) else { return false };
    let isolated = before.ty().is_isolating() || after.ty().is_isolating();
    if !isolated && join_maybe_clear(tr, cut) {
        return true;
    }
    let index = cut.index(cut.depth());
    let can_del_after = !isolated && cut.parent().can_delete(index, index + 1);
    if can_del_after {
        let Some(m) = before.content_match_at(before.child_count()) else { return false };
        if let Some(conn) = m.find_wrapping(after.ty().kind()) {
            let first = conn.first().copied().unwrap_or_else(|| after.ty().kind());
            if m.match_kind(first).is_some_and(|n| n.valid_end()) {
                let end = cut.pos.get() + after.size();
                let mut wrap = Fragment::empty();
                for k in conn.iter().rev() {
                    let Some(ty) = k.default_type() else { return false };
                    wrap = Fragment::from_node(Node::with_fragment(ty, wrap, Default::default(), crate::node::BlockKey::fresh()));
                }
                wrap = Fragment::from_node(before.copy(wrap));
                let step = Step::ReplaceAround {
                    from: Pos::new(cut.pos.get() - 1),
                    to: Pos::new(end),
                    gap_from: cut.pos,
                    gap_to: Pos::new(end),
                    slice: Slice::new(wrap, 1, 0),
                    insert: conn.len() as u32,
                    structure: true,
                };
                if tr.step(step).is_err() {
                    return false;
                }
                if let Some(join_at) = resolve(tr, end + 2 * conn.len() as u32) {
                    if join_at.node_after().is_some_and(|n| n.ty().kind() == before.ty().kind()) && can_join(tr.doc(), join_at.pos) {
                        let _ = tr.join(join_at.pos, 1);
                    }
                }
                return true;
            }
        }
    }
    let sel_after = if after.ty().is_isolating() || (dir > 0 && isolated) { None } else { find_from(cut, 1, false) };
    let range = sel_after.and_then(|s| {
        let doc = tr.doc();
        let (f, t) = (doc.resolve(s.from(doc)).ok()?, doc.resolve(s.to(doc)).ok()?);
        f.block_range(&t, None)
    });
    if let Some(range) = &range {
        if let Some(target) = lift_target(range) {
            if target >= cut.depth() {
                return tr.lift(range, target).is_ok();
            }
        }
    }
    if can_del_after && textblock_at(&after, true, true) && textblock_at(&before, false, false) {
        let mut at = before.clone();
        let mut wrap = Vec::new();
        loop {
            wrap.push(at.clone());
            if at.is_textblock() {
                break;
            }
            let Some(last) = at.last_child() else { return false };
            at = last.clone();
        }
        let mut after_text = after.clone();
        let mut after_depth = 1u32;
        while !after_text.is_textblock() {
            let Some(first) = after_text.first_child() else { return false };
            after_text = first.clone();
            after_depth += 1;
        }
        if at.can_replace_all(at.child_count(), at.child_count(), after_text.content()) {
            let mut end = Fragment::empty();
            for w in wrap.iter().rev() {
                end = Fragment::from_node(w.copy(end));
            }
            let step = Step::ReplaceAround {
                from: Pos::new(cut.pos.get() - wrap.len() as u32),
                to: Pos::new(cut.pos.get() + after.size()),
                gap_from: Pos::new(cut.pos.get() + after_depth),
                gap_to: Pos::new(cut.pos.get() + after.size() - after_depth),
                slice: Slice::new(end, wrap.len() as u32, 0),
                insert: 0,
                structure: true,
            };
            return tr.step(step).is_ok();
        }
    }
    false
}

/// A step that deletes `[from, to)` only if it leaves less than it took (`replaceStep` guard used by the joins).
fn deleting_step(tr: &Transaction, from: u32, to: u32) -> Option<Step> {
    let step = crate::fit::replace_step(tr.doc(), Pos::new(from), Pos::new(to), &Slice::empty()).ok()??;
    match &step {
        Step::Replace { from, to, slice, .. } if slice.size() < to.get() - from.get() => Some(step),
        _ => None,
    }
}

/// `joinBackward`.
pub(crate) fn join_backward(tr: &mut Transaction) -> bool {
    let Some(c) = cursor(tr).filter(|c| c.parent_offset == 0) else { return false };
    let Some(cut) = find_cut_before(&c) else {
        let Some(range) = c.block_range(&c, None) else { return false };
        let Some(target) = lift_target(&range) else { return false };
        return tr.lift(&range, target).is_ok();
    };
    let Some(before) = cut.node_before() else { return false };
    if delete_barrier(tr, &cut, -1) {
        return true;
    }
    if c.parent().content_size() == 0 && (textblock_at(&before, false, false) || before.ty().is_selectable()) {
        let mut depth = c.depth();
        loop {
            if let Some(step) = deleting_step(tr, c.before(depth), c.after(depth)) {
                if tr.step(step).is_err() {
                    return false;
                }
                let sel = if textblock_at(&before, false, false) {
                    let mapped = tr.mapping().map(cut.pos, Assoc::Before);
                    match resolve(tr, mapped.get()).and_then(|r| find_from(&r, -1, false)) {
                        Some(s) => s,
                        None => return false,
                    }
                } else {
                    Selection::Node { pos: Pos::new(cut.pos.get() - before.size()) }
                };
                tr.set_selection(sel);
                return true;
            }
            if depth == 1 || c.node(depth - 1).child_count() > 1 {
                break;
            }
            depth -= 1;
        }
    }
    if before.ty().is_atom() && cut.depth() + 1 == c.depth() {
        return tr.delete(Pos::new(cut.pos.get() - before.size()), cut.pos).is_ok();
    }
    false
}

/// `joinForward`.
pub(crate) fn join_forward(tr: &mut Transaction) -> bool {
    let Some(c) = cursor(tr).filter(|c| c.parent_offset >= c.parent().content_size()) else { return false };
    let Some(cut) = find_cut_after(&c) else { return false };
    let Some(after) = cut.node_after() else { return false };
    if delete_barrier(tr, &cut, 1) {
        return true;
    }
    if c.parent().content_size() == 0 && (textblock_at(&after, true, false) || after.ty().is_selectable()) {
        if let Some(step) = deleting_step(tr, c.before(c.depth()), c.after(c.depth())) {
            if tr.step(step).is_err() {
                return false;
            }
            let mapped = tr.mapping().map(cut.pos, Assoc::After);
            let sel = if textblock_at(&after, true, false) {
                match resolve(tr, mapped.get()).and_then(|r| find_from(&r, 1, false)) {
                    Some(s) => s,
                    None => return false,
                }
            } else {
                Selection::Node { pos: mapped }
            };
            tr.set_selection(sel);
            return true;
        }
    }
    if after.ty().is_atom() && cut.depth() + 1 == c.depth() {
        return tr.delete(cut.pos, Pos::new(cut.pos.get() + after.size())).is_ok();
    }
    false
}

/// `selectNodeBackward`.
pub(crate) fn select_node_backward(tr: &mut Transaction) -> bool {
    select_adjacent(tr, -1, false)
}

/// `selectNodeForward`.
pub(crate) fn select_node_forward(tr: &mut Transaction) -> bool {
    select_adjacent(tr, 1, false)
}

/// `selectNodeBackward` for an image only, run before `joinBackward` so the first Backspace selects a picture and the
/// second removes it (`joinBackward` would delete any atom outright).
pub(crate) fn select_image_backward(tr: &mut Transaction) -> bool {
    select_adjacent(tr, -1, true)
}

pub(crate) fn select_image_forward(tr: &mut Transaction) -> bool {
    select_adjacent(tr, 1, true)
}

fn select_adjacent(tr: &mut Transaction, dir: i32, images_only: bool) -> bool {
    let sel = tr.selection();
    if !sel.is_empty(tr.doc()) {
        return false;
    }
    let Some(head) = resolve(tr, sel.head(tr.doc()).get()) else { return false };
    let mut cut = Some(head.clone());
    if head.parent().is_textblock() {
        let at_edge = if dir < 0 { head.parent_offset == 0 } else { head.parent_offset >= head.parent().content_size() };
        if !at_edge {
            return false;
        }
        cut = if dir < 0 { find_cut_before(&head) } else { find_cut_after(&head) };
    }
    let Some(cut) = cut else { return false };
    let Some(node) = (if dir < 0 { cut.node_before() } else { cut.node_after() }) else { return false };
    if !node.ty().is_selectable() || (images_only && !matches!(node.ty(), crate::schema::NodeType::Image { .. })) {
        return false;
    }
    let pos = if dir < 0 { cut.pos.get() - node.size() } else { cut.pos.get() };
    tr.set_selection(Selection::Node { pos: Pos::new(pos) });
    true
}

/// Tiptap's `deleteCurrentNode`.
pub(crate) fn delete_current_node(tr: &mut Transaction) -> bool {
    let sel = tr.selection();
    let Some(anchor) = resolve(tr, sel.anchor().get()) else { return false };
    let current = anchor.parent().clone();
    if current.content_size() > 0 {
        return false;
    }
    for depth in (1..=anchor.depth()).rev() {
        if anchor.node(depth).ty().kind() == current.ty().kind() {
            return tr.delete(Pos::new(anchor.before(depth)), Pos::new(anchor.after(depth))).is_ok();
        }
    }
    false
}

// ----- lists (prosemirror-schema-list) -----

fn is_item(ty: &NodeType) -> bool {
    ty.kind() == Kind::ListItem
}

/// `wrapInList` applied to the selection's block range; `apply` false only checks that it would work.
pub(crate) fn wrap_in_list(tr: &mut Transaction, list_type: &NodeType, apply: bool) -> bool {
    let Some((f, t)) = from_to(tr) else { return false };
    let Some(range) = f.block_range(&t, None) else { return false };
    wrap_range_in_list(tr, range, list_type, apply)
}

fn wrap_range_in_list(tr: &mut Transaction, range: NodeRange, list_type: &NodeType, apply: bool) -> bool {
    let doc = tr.doc().clone();
    let (mut do_join, mut outer, mut range) = (false, range.clone(), range);
    if range.depth >= 2 && range.from.node(range.depth - 1).ty().compatible_content(list_type) && range.start_index() == 0 {
        if range.from.index(range.depth - 1) == 0 {
            return false;
        }
        let Ok(insert) = doc.resolve(Pos::new(range.start() - 2)) else { return false };
        outer = NodeRange { from: insert.clone(), to: insert, depth: range.depth };
        if range.end_index() < range.parent().child_count() {
            let Ok(to) = doc.resolve(Pos::new(range.to.end(range.depth))) else { return false };
            range = NodeRange { from: range.from.clone(), to, depth: range.depth };
        }
        do_join = true;
    }
    let Some(wrap) = find_wrapping(&outer, list_type, Some(&range)) else { return false };
    if apply {
        return do_wrap_in_list(tr, &range, &wrap, do_join, list_type).is_ok();
    }
    true
}

fn do_wrap_in_list(tr: &mut Transaction, range: &NodeRange, wrappers: &[NodeType], join_before: bool, list_type: &NodeType) -> Result<(), crate::slice::StepError> {
    let mut content = Fragment::empty();
    for w in wrappers.iter().rev() {
        content = Fragment::from_node(Node::with_fragment(w.clone(), content, Default::default(), crate::node::BlockKey::fresh()));
    }
    let back = if join_before { 2 } else { 0 };
    tr.step(Step::ReplaceAround {
        from: Pos::new(range.start() - back),
        to: Pos::new(range.end()),
        gap_from: Pos::new(range.start()),
        gap_to: Pos::new(range.end()),
        slice: Slice::new(content, 0, 0),
        insert: wrappers.len() as u32,
        structure: true,
    })?;
    let mut found = 0;
    for (i, w) in wrappers.iter().enumerate() {
        if w.kind() == list_type.kind() {
            found = i + 1;
        }
    }
    let split_depth = (wrappers.len() - found) as u32;
    let mut split_pos = range.start() + wrappers.len() as u32 - back;
    let parent = range.parent().clone();
    for (n, i) in (range.start_index()..range.end_index()).enumerate() {
        if n > 0 && split_depth > 0 && can_split(tr.doc(), Pos::new(split_pos), split_depth, None) {
            tr.split(Pos::new(split_pos), split_depth, None)?;
            split_pos += 2 * split_depth;
        }
        split_pos += parent.child(i).size();
    }
    Ok(())
}

/// `liftListItem(listItem)`.
pub(crate) fn lift_list_item(tr: &mut Transaction) -> bool {
    let Some((f, t)) = from_to(tr) else { return false };
    let pred = |n: &Node| n.child_count() > 0 && n.first_child().is_some_and(|c| is_item(c.ty()));
    let Some(range) = f.block_range(&t, Some(&pred)) else { return false };
    if is_item(f.node(range.depth - 1).ty()) {
        lift_to_outer_list(tr, range)
    } else {
        lift_out_of_list(tr, range)
    }
}

fn lift_to_outer_list(tr: &mut Transaction, range: NodeRange) -> bool {
    let (end, end_of_list) = (range.end(), range.to.end(range.depth));
    let mut range = range;
    let item_type = range.parent().child(range.end_index() - 1).ty().clone();
    if end < end_of_list {
        let item = Node::with_fragment(item_type, Fragment::from_node(range.parent().copy(Fragment::empty())), Default::default(), crate::node::BlockKey::fresh());
        let step = Step::ReplaceAround {
            from: Pos::new(end - 1),
            to: Pos::new(end_of_list),
            gap_from: Pos::new(end),
            gap_to: Pos::new(end_of_list),
            slice: Slice::new(Fragment::from_node(item), 1, 0),
            insert: 1,
            structure: true,
        };
        if tr.step(step).is_err() {
            return false;
        }
        let (Some(f), Some(t)) = (resolve(tr, range.from.pos.get()), resolve(tr, end_of_list)) else { return false };
        range = NodeRange { from: f, to: t, depth: range.depth };
    }
    let Some(target) = lift_target(&range) else { return false };
    if tr.lift(&range, target).is_err() {
        return false;
    }
    let mapped = tr.mapping().map(Pos::new(end), Assoc::Before).get();
    if let Some(after) = resolve(tr, mapped - 1) {
        let same = matches!((after.node_before(), after.node_after()), (Some(a), Some(b)) if a.ty().kind() == b.ty().kind());
        if can_join(tr.doc(), after.pos) && same {
            let _ = tr.join(after.pos, 1);
        }
    }
    true
}

fn lift_out_of_list(tr: &mut Transaction, range: NodeRange) -> bool {
    let list = range.parent().clone();
    let mut pos = range.end();
    for i in (range.start_index() + 1..range.end_index()).rev() {
        pos -= list.child(i).size();
        if tr.delete(Pos::new(pos - 1), Pos::new(pos + 1)).is_err() {
            return false;
        }
    }
    let Some(start_r) = resolve(tr, range.start()) else { return false };
    let Some(item) = start_r.node_after() else { return false };
    if tr.mapping().map(Pos::new(range.end()), Assoc::After).get() != range.start() + item.size() {
        return false;
    }
    let (at_start, at_end) = (range.start_index() == 0, range.end_index() == list.child_count());
    let parent = start_r.node(start_r.depth() - 1).clone();
    let index_before = start_r.index(start_r.depth() - 1);
    let tail = if at_end { Fragment::empty() } else { Fragment::from_node(list.clone()) };
    if !parent.can_replace_all(index_before + usize::from(!at_start), index_before + 1, &item.content().append(&tail)) {
        return false;
    }
    let (start, end) = (start_r.pos.get(), start_r.pos.get() + item.size());
    let empty_list = || Fragment::from_node(list.copy(Fragment::empty()));
    let left = if at_start { Fragment::empty() } else { empty_list() };
    let right = if at_end { Fragment::empty() } else { empty_list() };
    tr.step(Step::ReplaceAround {
        from: Pos::new(start - u32::from(at_start)),
        to: Pos::new(end + u32::from(at_end)),
        gap_from: Pos::new(start + 1),
        gap_to: Pos::new(end - 1),
        slice: Slice::new(left.append(&right), u32::from(!at_start), u32::from(!at_end)),
        insert: u32::from(!at_start),
        structure: true,
    })
    .is_ok()
}

/// `Selection.near` of the transaction's doc at `pos` with a bias, for the commands that need it.
pub(crate) fn near_sel(tr: &Transaction, pos: u32, bias: i32) -> Selection {
    near_at(tr.doc(), Pos::new(pos), bias)
}

/// ProseMirror's `joinTextblocksAround`.
fn join_textblocks_around(tr: &mut Transaction, cut: &ResolvedPos) -> bool {
    let (Some(before), Some(after)) = (cut.node_before(), cut.node_after()) else { return false };
    let (mut before_text, mut before_pos) = (before.clone(), cut.pos.get().saturating_sub(1));
    while !before_text.is_textblock() {
        if before_text.ty().is_isolating() {
            return false;
        }
        let Some(child) = before_text.last_child() else { return false };
        before_text = child.clone();
        before_pos = before_pos.saturating_sub(1);
    }
    let (mut after_text, mut after_pos) = (after.clone(), cut.pos.get() + 1);
    while !after_text.is_textblock() {
        if after_text.ty().is_isolating() {
            return false;
        }
        let Some(child) = after_text.first_child() else { return false };
        after_text = child.clone();
        after_pos += 1;
    }
    let Ok(Some(step)) = crate::fit::replace_step(tr.doc(), Pos::new(before_pos), Pos::new(after_pos), &Slice::empty()) else {
        return false;
    };
    match &step {
        Step::Replace { from, slice, .. } if from.get() == before_pos && slice.size() < after_pos - before_pos => {}
        Step::ReplaceAround { from, .. } if from.get() == before_pos => {}
        _ => return false,
    }
    if tr.step(step).is_err() {
        return false;
    }
    tr.set_selection(Selection::cursor(Pos::new(before_pos)));
    true
}

/// ProseMirror's `joinTextblockBackward`.
pub(crate) fn join_textblock_backward(tr: &mut Transaction) -> bool {
    let Some(c) = cursor(tr).filter(|c| c.parent_offset == 0) else { return false };
    let Some(cut) = find_cut_before(&c) else { return false };
    join_textblocks_around(tr, &cut)
}

/// ProseMirror's `joinTextblockForward`.
pub(crate) fn join_textblock_forward(tr: &mut Transaction) -> bool {
    let Some(c) = cursor(tr).filter(|c| c.parent_offset >= c.parent().content_size()) else { return false };
    let Some(cut) = find_cut_after(&c) else { return false };
    join_textblocks_around(tr, &cut)
}

/// ProseMirror's `joinPoint(doc, pos, dir)`.
pub(crate) fn join_point(doc: &Node, mut pos: u32, dir: i32) -> Option<u32> {
    let r = doc.resolve(Pos::new(pos)).ok()?;
    for d in (0..=r.depth()).rev() {
        let before = if d == r.depth() {
            r.node_before()
        } else if dir > 0 {
            Some(r.node(d + 1).clone())
        } else {
            let idx = r.index(d);
            idx.checked_sub(1).map(|i| r.node(d).child(i).clone())
        };
        if before.is_some_and(|b| !b.is_textblock()) && can_join(doc, Pos::new(pos)) {
            return Some(pos);
        }
        if d == 0 {
            break;
        }
        pos = if dir < 0 { r.before(d) } else { r.after(d) };
    }
    None
}

/// Tiptap's `joinItemForward`.
pub(crate) fn join_item_forward(tr: &mut Transaction) -> bool {
    let Some((from, _)) = from_to(tr) else { return false };
    let Some(point) = join_point(tr.doc(), from.pos.get(), 1) else { return false };
    let Some(r) = resolve(tr, point) else { return false };
    let (Some(before), Some(after)) = (r.node_before(), r.node_after()) else { return false };
    if before.ty().is_isolating() || after.ty().is_isolating() {
        return false;
    }
    tr.join(Pos::new(point), 2).is_ok()
}

/// ProseMirror's `sinkListItem(listItem)`.
pub(crate) fn sink_list_item(tr: &mut Transaction) -> bool {
    let Some((f, t)) = from_to(tr) else { return false };
    let pred = |n: &Node| n.child_count() > 0 && n.first_child().is_some_and(|c| is_item(c.ty()));
    let Some(range) = f.block_range(&t, Some(&pred)) else { return false };
    let start_index = range.start_index();
    if start_index == 0 {
        return false;
    }
    let parent = range.parent().clone();
    let node_before = parent.child(start_index - 1).clone();
    if !is_item(node_before.ty()) {
        return false;
    }
    let nested_before = node_before.last_child().is_some_and(|c| c.ty().kind() == parent.ty().kind());
    let inner = if nested_before {
        Fragment::from_node(Node::with_fragment(NodeType::ListItem, Fragment::empty(), Default::default(), crate::node::BlockKey::fresh()))
    } else {
        Fragment::empty()
    };
    let list_node = Node::with_fragment(parent.ty().clone(), inner, Default::default(), crate::node::BlockKey::fresh());
    let item_node = Node::with_fragment(NodeType::ListItem, Fragment::from_node(list_node), Default::default(), crate::node::BlockKey::fresh());
    let open = if nested_before { 3 } else { 1 };
    let slice = Slice::new(Fragment::from_node(item_node), open, 0);
    let (before, after) = (range.start(), range.end());
    tr.step(Step::ReplaceAround {
        from: Pos::new(before - open),
        to: Pos::new(after),
        gap_from: Pos::new(before),
        gap_to: Pos::new(after),
        slice,
        insert: 1,
        structure: true,
    })
    .is_ok()
}

/// ProseMirror's `wrapIn(nodeType)`.
pub(crate) fn wrap_in(tr: &mut Transaction, ty: &NodeType) -> bool {
    let Some((f, t)) = from_to(tr) else { return false };
    let Some(range) = f.block_range(&t, None) else { return false };
    let Some(wrapping) = find_wrapping(&range, ty, None) else { return false };
    tr.wrap(&range, &wrapping).is_ok()
}

/// ProseMirror's `lift`.
pub(crate) fn lift(tr: &mut Transaction) -> bool {
    let Some((f, t)) = from_to(tr) else { return false };
    let Some(range) = f.block_range(&t, None) else { return false };
    let Some(target) = lift_target(&range) else { return false };
    tr.lift(&range, target).is_ok()
}
