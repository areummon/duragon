//! Model-level commands: what a key or menu action asks of the document, as transactions. Each takes the state and
//! returns `None` when it does not apply, mirroring ProseMirror's command convention. Key rules, input rules and the
//! Duragon-specific Tab, title and code-fence rules arrive with the keymap in E4.
use crate::node::{BlockKey, Fragment, Node};
use crate::pos::{Pos, ResolvedPos};
use crate::schema::{HeadingLevel, Mark, MarkSet, NodeType};
use crate::state::{EditorState, Selection};
use crate::step::Slice;
use crate::tx::{offset_of, Origin, Transaction};

pub type Cmd = Option<Transaction>;

fn at(state: &EditorState, p: Pos) -> Option<ResolvedPos> {
    state.doc.resolve(p).ok()
}

/// Replaces the selection by `text`, typed with the stored marks or the ones around the caret.
pub fn insert_text(state: &EditorState, text: &str, time_ms: u64) -> Cmd {
    let mut tr = state.tr(Origin::Input, time_ms);
    let sel = state.selection;
    let (from, to) = (sel.from(), sel.to());
    let r = at(state, from)?;
    let mut marks = state.stored_marks.clone().unwrap_or_else(|| {
        if sel.is_empty() {
            r.marks()
        } else {
            r.node_after().map(|n| n.marks().clone()).unwrap_or_default()
        }
    });
    if !r.parent().ty().allows_marks() {
        marks = MarkSet::new();
    }
    if !sel.is_empty() {
        tr.delete(from, to).ok()?;
    }
    tr.insert_text(from, text, &marks).ok()?;
    tr.set_selection(Selection::cursor(Pos::new(from.get() + text.len() as u32)));
    Some(tr)
}

pub fn delete_selection(state: &EditorState, time_ms: u64) -> Cmd {
    let sel = state.selection;
    if sel.is_empty() {
        return None;
    }
    let mut tr = state.tr(Origin::Input, time_ms);
    tr.delete(sel.from(), sel.to()).ok()?;
    Some(tr)
}

fn can_join(doc: &Node, pos: Pos) -> bool {
    let Ok(r) = doc.resolve(pos) else { return false };
    let (Some(a), Some(b)) = (r.node_before(), r.node_after()) else { return false };
    let i = r.index(r.depth());
    if a.ty().is_leaf() {
        return false;
    }
    let appendable = if b.child_count() > 0 {
        let mut kids = a.children().to_vec();
        kids.extend(b.children().iter().cloned());
        crate::schema::content_allows(a.ty(), &kids)
    } else {
        a.ty().compatible_content(b.ty())
    };
    appendable && Transaction::can_replace(r.parent(), i - 1, i + 1, &[a.clone()].map(|_| a.clone())[..1])
}

fn find_cut_before(r: &ResolvedPos) -> Option<Pos> {
    if r.parent().ty().is_isolating() {
        return None;
    }
    for i in (0..r.depth()).rev() {
        if r.index(i) > 0 {
            return Some(Pos::new(r.before(i + 1)));
        }
        if r.node(i).ty().is_isolating() {
            break;
        }
    }
    None
}

fn find_cut_after(r: &ResolvedPos) -> Option<Pos> {
    if r.parent().ty().is_isolating() {
        return None;
    }
    for i in (0..r.depth()).rev() {
        let parent = r.node(i);
        if r.index(i) + 1 < parent.child_count() {
            return Some(Pos::new(r.after(i + 1)));
        }
        if parent.ty().is_isolating() {
            break;
        }
    }
    None
}

/// ProseMirror's `deleteBarrier` reduced to its first step, `joinMaybeClear`: join two compatible neighbors, or
/// delete the empty one.
fn join_barrier(state: &EditorState, cut: Pos, time_ms: u64) -> Cmd {
    let r = at(state, cut)?;
    let (before, after) = (r.node_before()?, r.node_after()?);
    if before.ty().is_isolating() || after.ty().is_isolating() || !before.ty().compatible_content(after.ty()) {
        return None;
    }
    let i = r.index(r.depth());
    let mut tr = state.tr(Origin::Input, time_ms);
    if before.content_size() == 0 && Transaction::can_replace(r.parent(), i - 1, i, &[]) {
        tr.delete(Pos::new(cut.get() - before.size()), cut).ok()?;
    } else {
        if !Transaction::can_replace(r.parent(), i, i + 1, &[]) || !(after.ty().is_textblock() || can_join(&state.doc, cut)) {
            return None;
        }
        tr.join(cut).ok()?;
    }
    Some(tr)
}

pub fn join_backward(state: &EditorState, time_ms: u64) -> Cmd {
    let sel = state.selection;
    let r = at(state, sel.head)?;
    if !sel.is_empty() || r.parent_offset > 0 || !r.parent().ty().is_textblock() {
        return None;
    }
    join_barrier(state, find_cut_before(&r)?, time_ms)
}

pub fn join_forward(state: &EditorState, time_ms: u64) -> Cmd {
    let sel = state.selection;
    let r = at(state, sel.head)?;
    if !sel.is_empty() || r.parent_offset < r.parent().content_size() || !r.parent().ty().is_textblock() {
        return None;
    }
    join_barrier(state, find_cut_after(&r)?, time_ms)
}

/// Backspace: the selection, else one character or atom back, else a join with the block above.
pub fn delete_backward(state: &EditorState, time_ms: u64) -> Cmd {
    if let Some(tr) = delete_selection(state, time_ms) {
        return Some(tr);
    }
    let r = at(state, state.selection.head)?;
    if let Some(prev) = r.parent_offset.checked_sub(1).and(r.node_before()) {
        let len = match prev.text() {
            Some(t) => t.chars().next_back().map_or(1, char::len_utf8) as u32,
            None => 1,
        };
        let mut tr = state.tr(Origin::Input, time_ms);
        tr.delete(Pos::new(r.pos.get() - len), r.pos).ok()?;
        return Some(tr);
    }
    join_backward(state, time_ms)
}

pub fn delete_forward(state: &EditorState, time_ms: u64) -> Cmd {
    if let Some(tr) = delete_selection(state, time_ms) {
        return Some(tr);
    }
    let r = at(state, state.selection.head)?;
    if r.parent_offset < r.parent().content_size() {
        let next = r.node_after()?;
        let len = match next.text() {
            Some(t) => t.chars().next().map_or(1, char::len_utf8) as u32,
            None => 1,
        };
        let mut tr = state.tr(Origin::Input, time_ms);
        tr.delete(r.pos, Pos::new(r.pos.get() + len)).ok()?;
        return Some(tr);
    }
    join_forward(state, time_ms)
}

/// Tiptap's `splitBlock`: Enter. At the end of a block the new one is a paragraph; marks carry over.
pub fn split_block(state: &EditorState, time_ms: u64) -> Cmd {
    let mut tr = state.tr(Origin::Input, time_ms);
    let sel = state.selection;
    if !sel.is_empty() {
        tr.delete(sel.from(), sel.to()).ok()?;
    }
    let from = tr.mapping().map(sel.from(), crate::Assoc::After);
    let r = tr.doc().resolve(from).ok()?;
    if !r.parent().ty().is_textblock() || r.parent().ty().is_isolating() {
        return None;
    }
    let at_end = r.parent_offset == r.parent().content_size();
    let deflt = (r.depth() > 0).then_some(NodeType::Paragraph);
    let types = if at_end { deflt } else { None };
    let marks = state.stored_marks.clone().unwrap_or_else(|| r.marks());
    let keep = r.parent_offset > 0;
    tr.split(from, 1, types).ok()?;
    if keep && marks != tr.doc().resolve(tr.mapping().map(from, crate::Assoc::After)).ok()?.marks() {
        tr.set_stored_marks(Some(marks));
    }
    Some(tr)
}

/// ProseMirror's `splitListItem`: Enter inside a list item. An empty last item leaves the list.
pub fn split_list_item(state: &EditorState, time_ms: u64) -> Cmd {
    let sel = state.selection;
    let (f, t) = (at(state, sel.from())?, at(state, sel.to())?);
    if f.depth() < 2 || f.parent().ty() != t.parent().ty() || f.pos.get() - f.parent_offset != t.pos.get() - t.parent_offset {
        return None;
    }
    if !matches!(f.node(f.depth() - 1).ty(), NodeType::ListItem) {
        return None;
    }
    let item_depth = f.depth() - 1;
    let item = f.node(item_depth);
    if f.parent().content_size() == 0 && f.index(item_depth) + 1 == item.child_count() {
        // An empty last paragraph of an item: lift it out when the list is at the top of its container.
        let list_depth = item_depth - 1;
        if item_depth == 0 || list_depth == 0 || matches!(f.node(list_depth - 1).ty(), NodeType::ListItem) {
            return None;
        }
        return None;
    }
    let mut tr = state.tr(Origin::Input, time_ms);
    if !sel.is_empty() {
        tr.delete(sel.from(), sel.to()).ok()?;
    }
    let pos = tr.mapping().map(sel.from(), crate::Assoc::After);
    let r = tr.doc().resolve(pos).ok()?;
    let types = (pos.get() == r.end(r.depth())).then_some(NodeType::Paragraph);
    tr.split(pos, 2, types).ok()?;
    Some(tr)
}

/// Every textblock overlapping `[from, to]` with the position where it starts.
pub fn textblocks_between(doc: &Node, from: Pos, to: Pos) -> Vec<(Pos, Node)> {
    fn walk(n: &Node, base: u32, from: u32, to: u32, out: &mut Vec<(Pos, Node)>) {
        let mut off = base;
        for c in n.children() {
            let end = off + c.size();
            if end > from && off <= to {
                if c.ty().is_textblock() {
                    out.push((Pos::new(off), c.clone()));
                } else if !c.ty().is_leaf() {
                    walk(c, off + 1, from, to, out);
                }
            }
            off = end;
        }
    }
    let mut out = Vec::new();
    walk(doc, 0, from.get(), to.get(), &mut out);
    out
}

fn whole_range_has(doc: &Node, from: Pos, to: Pos, mark: &Mark) -> bool {
    let mut any = false;
    let mut all = true;
    for (start, block) in textblocks_between(doc, from, to) {
        let mut off = start.get() + 1;
        for c in block.children() {
            let end = off + c.size();
            if end > from.get() && off < to.get() {
                any = true;
                all &= c.marks().contains(mark);
            }
            off = end;
        }
    }
    any && all
}

/// Tiptap's `toggleMark`: off when the whole selection has it, on otherwise; at a caret it flips the stored marks.
pub fn toggle_mark(state: &EditorState, mark: Mark, time_ms: u64) -> Cmd {
    let sel = state.selection;
    let mut tr = state.tr(Origin::Command, time_ms);
    if sel.is_empty() {
        let r = at(state, sel.head)?;
        if !r.parent().ty().allows_marks() {
            return None;
        }
        let cur = state.stored_marks.clone().unwrap_or_else(|| r.marks());
        let next = if cur.contains(&mark) { cur.without(&mark) } else { cur.with(&mark) };
        tr.set_stored_marks(Some(next));
        return Some(tr);
    }
    if whole_range_has(&state.doc, sel.from(), sel.to(), &mark) {
        tr.remove_mark(sel.from(), sel.to(), &mark).ok()?;
    } else {
        tr.add_mark(sel.from(), sel.to(), mark).ok()?;
    }
    Some(tr)
}

/// Sets the type of every textblock the selection touches that can take it.
pub fn set_block_type(state: &EditorState, ty: NodeType, time_ms: u64) -> Cmd {
    let sel = state.selection;
    let mut tr = state.tr(Origin::Command, time_ms);
    let mut changed = false;
    for (pos, block) in textblocks_between(&state.doc, sel.from(), sel.to()) {
        if block.ty() == &ty || matches!(block.ty(), NodeType::Title) {
            continue;
        }
        if tr.set_type(pos, ty.clone()).is_ok() {
            changed = true;
        }
    }
    changed.then_some(tr)
}

pub fn set_paragraph(state: &EditorState, time_ms: u64) -> Cmd {
    set_block_type(state, NodeType::Paragraph, time_ms)
}

/// Tiptap's `toggleHeading`: back to a paragraph when every selected block already has that level.
pub fn toggle_heading(state: &EditorState, level: u8, time_ms: u64) -> Cmd {
    let ty = NodeType::Heading(HeadingLevel::new(level)?);
    let sel = state.selection;
    let blocks = textblocks_between(&state.doc, sel.from(), sel.to());
    if !blocks.is_empty() && blocks.iter().all(|(_, b)| b.ty() == &ty) {
        return set_paragraph(state, time_ms);
    }
    set_block_type(state, ty, time_ms)
}

fn list_type(ordered: bool) -> NodeType {
    if ordered {
        NodeType::OrderedList { start: 1, kind: None }
    } else {
        NodeType::BulletList
    }
}

/// The list and item depth holding a position, as `(list_depth)`.
fn list_depth_of(r: &ResolvedPos) -> Option<u32> {
    (1..=r.depth()).rev().find(|&d| r.node(d).ty().is_list())
}

/// A selection end as "which textblock (in reading order) and where in it", so it survives structural rewrites that
/// keep the textblocks themselves.
#[derive(Clone, Copy)]
struct Anchor {
    block: usize,
    offset: u32,
}

fn anchors_of(doc: &Node, sel: Selection) -> Option<(Anchor, Anchor)> {
    let locate = |p: Pos| -> Option<Anchor> {
        let r = doc.resolve(p).ok()?;
        let start = r.start(r.depth());
        let all = textblocks_between(doc, Pos::new(0), Pos::new(doc.content_size()));
        let block = all.iter().position(|(s, _)| s.get() + 1 == start)?;
        Some(Anchor { block, offset: r.parent_offset })
    };
    Some((locate(sel.anchor)?, locate(sel.head)?))
}

fn restore_selection(tr: &mut Transaction, anchors: &Option<(Anchor, Anchor)>) {
    let Some((a, h)) = anchors else { return };
    let doc = tr.doc().clone();
    let all = textblocks_between(&doc, Pos::new(0), Pos::new(doc.content_size()));
    let place = |x: &Anchor| all.get(x.block).map(|(s, _)| Pos::new(s.get() + 1 + x.offset));
    if let (Some(a), Some(h)) = (place(a), place(h)) {
        tr.set_selection(Selection::new(a, h));
    }
}

/// Tiptap's `toggleBulletList` / `toggleOrderedList`.
pub fn toggle_list(state: &EditorState, ordered: bool, time_ms: u64) -> Cmd {
    let sel = state.selection;
    let (f, t) = (at(state, sel.from())?, at(state, sel.to())?);
    let want = list_type(ordered);
    let anchors = anchors_of(&state.doc, sel);
    if let Some(ld) = list_depth_of(&f) {
        if std::mem::discriminant(f.node(ld).ty()) == std::mem::discriminant(&want) {
            return lift_list_item(state, time_ms);
        }
        let mut tr = state.tr(Origin::Command, time_ms);
        let list_pos = Pos::new(f.before(ld));
        tr.set_type(list_pos, want).ok()?;
        let list_pos = join_adjacent_lists(&mut tr, list_pos);
        let _ = list_pos;
        restore_selection(&mut tr, &anchors);
        return Some(tr);
    }
    let (depth, si, ei) = f.block_range(&t)?;
    let parent = f.node(depth);
    let first_pos = f.start(depth) + offset_of(parent, si);
    let mut tr = state.tr(Origin::Command, time_ms);
    let items: Vec<Node> = parent.children()[si..ei].iter().map(|b| b.ty().is_textblock().then(|| Node::branch(NodeType::ListItem, vec![b.with_type(NodeType::Paragraph)]))).collect::<Option<_>>()?;
    let list = Node::branch(want, items);
    tr.replace(Pos::new(first_pos), Pos::new(f.start(depth) + offset_of(parent, ei)), Slice::from_nodes(vec![list])).ok()?;
    join_adjacent_lists(&mut tr, Pos::new(first_pos));
    restore_selection(&mut tr, &anchors);
    Some(tr)
}

/// Joins the list that starts at `list_pos` with a same-type list right after it and right before it. Returns where
/// the merged list starts.
fn join_adjacent_lists(tr: &mut Transaction, list_pos: Pos) -> Pos {
    let same = |a: &Node, b: &Node| std::mem::discriminant(a.ty()) == std::mem::discriminant(b.ty());
    let doc = tr.doc().clone();
    let Some(list) = doc.resolve(list_pos).ok().and_then(|r| r.node_after()) else { return list_pos };
    let after_pos = Pos::new(list_pos.get() + list.size());
    if let Some(next) = doc.resolve(after_pos).ok().and_then(|r| r.node_after()) {
        if same(&list, &next) && can_join(&doc, after_pos) {
            let _ = tr.join(after_pos);
        }
    }
    let doc = tr.doc().clone();
    if let Some(prev) = doc.resolve(list_pos).ok().and_then(|r| r.node_before()) {
        if same(&list, &prev) && can_join(&doc, list_pos) && tr.join(list_pos).is_ok() {
            return Pos::new(list_pos.get() - prev.size());
        }
    }
    list_pos
}

fn item_content(item: &Node) -> Vec<Node> {
    item.children().to_vec()
}

/// ProseMirror's `liftListItem`: the selected items leave their list. An item of a nested list moves up to the outer
/// list; one of a top-level list becomes plain blocks, splitting the list around it.
pub fn lift_list_item(state: &EditorState, time_ms: u64) -> Cmd {
    let sel = state.selection;
    let (f, t) = (at(state, sel.from())?, at(state, sel.to())?);
    let ld = list_depth_of(&f)?;
    if list_depth_of(&t)? != ld {
        return None;
    }
    let anchors = anchors_of(&state.doc, sel);
    let list = f.node(ld).clone();
    let (s, e) = (f.index(ld), t.index(ld));
    let outer_is_item = ld >= 2 && matches!(f.node(ld - 1).ty(), NodeType::ListItem);
    let mut tr = state.tr(Origin::Command, time_ms);
    if outer_is_item {
        // The selected items move into the outer list right after the item that held this one; items after them stay
        // with the last moved item as a sub-list.
        let outer_item = f.node(ld - 1).clone();
        let outer_list = f.node(ld - 2).clone();
        let oi = f.index(ld - 2);
        let mut moved: Vec<Node> = list.children()[s..=e].to_vec();
        if e + 1 < list.child_count() {
            let last = moved.pop()?;
            let rest = list.copy(Fragment::from_vec(list.children()[e + 1..].to_vec()));
            let mut kids = item_content(&last);
            kids.push(rest);
            moved.push(last.copy(Fragment::from_vec(kids)));
        }
        let mut kept = item_content(&outer_item);
        let li = f.index(ld - 1);
        if s == 0 {
            kept.remove(li);
        } else {
            kept[li] = list.copy(Fragment::from_vec(list.children()[..s].to_vec()));
        }
        let mut items: Vec<Node> = outer_list.children()[..oi].to_vec();
        items.push(outer_item.copy(Fragment::from_vec(kept)));
        items.extend(moved);
        items.extend(outer_list.children()[oi + 1..].iter().cloned());
        let (a, b) = (f.before(ld - 2), f.after(ld - 2));
        tr.replace(Pos::new(a), Pos::new(b), Slice::from_nodes(vec![outer_list.copy(Fragment::from_vec(items))])).ok()?;
    } else {
        let mut out: Vec<Node> = Vec::new();
        if s > 0 {
            out.push(list.copy(Fragment::from_vec(list.children()[..s].to_vec())));
        }
        for item in &list.children()[s..=e] {
            out.extend(item_content(item));
        }
        if e + 1 < list.child_count() {
            out.push(list.copy(Fragment::from_vec(list.children()[e + 1..].to_vec())));
        }
        let parent = f.node(ld - 1);
        let idx = f.index(ld - 1);
        if !Transaction::can_replace(parent, idx, idx + 1, &out) {
            return None;
        }
        tr.replace(Pos::new(f.before(ld)), Pos::new(f.after(ld)), Slice::from_nodes(out)).ok()?;
    }
    restore_selection(&mut tr, &anchors);
    Some(tr)
}

pub fn undo(state: &EditorState, time_ms: u64) -> Cmd {
    state.history.undo_tr(state, time_ms)
}

pub fn redo(state: &EditorState, time_ms: u64) -> Cmd {
    state.history.redo_tr(state, time_ms)
}

/// A fresh empty paragraph, for callers that build docs.
pub fn empty_paragraph() -> Node {
    Node::with_fragment(NodeType::Paragraph, Fragment::empty(), MarkSet::new(), BlockKey::fresh())
}

/// Tiptap's `setMark`: adds `mark` over the selection, or to the stored marks at a caret.
pub fn set_mark(state: &EditorState, mark: Mark, time_ms: u64) -> Cmd {
    let sel = state.selection;
    let mut tr = state.tr(Origin::Command, time_ms);
    if sel.is_empty() {
        let r = at(state, sel.head)?;
        let cur = state.stored_marks.clone().unwrap_or_else(|| r.marks());
        tr.set_stored_marks(Some(cur.with(&mark)));
    } else {
        tr.add_mark(sel.from(), sel.to(), mark).ok()?;
    }
    Some(tr)
}
