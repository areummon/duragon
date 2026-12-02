//! Model-level commands: what a key or menu action asks of the document, as transactions. Each is a port of the Tiptap
//! or ProseMirror command of the same name, working on one `Transaction` the way Tiptap's chainable state does, so
//! the steps (and with them history, mapping and selection) are the ones the real editor makes. The keymap proper,
//! input rules and the list, quote and code-block key rules arrive with E4; `key` carries only the rules that
//! decide whether Backspace and Delete reach the document.
use crate::node::{Fragment, Node};
use crate::pm_commands::{self as pm, from_to, resolve};
use crate::pos::Pos;
use crate::schema::{HeadingLevel, Kind, Mark, MarkSet, NodeType};
use crate::slice::Slice;
use crate::state::{at_start, EditorState, Selection};
use crate::structure::{can_join, can_split, lift_target};
use crate::transform::MarkMatch;
use crate::tx::{Origin, Transaction};

/// What a command did. `handled` is the command's boolean result; `tr` is what Tiptap would dispatch, which can
/// exist when the command reports false (it still made steps or set stored marks) and is `None` when it carries
/// nothing.
pub struct Outcome {
    pub handled: bool,
    pub tr: Option<Transaction>,
}

pub type Cmd = Outcome;

impl Outcome {
    fn nothing() -> Self {
        Self { handled: false, tr: None }
    }
}

/// Runs `f` on a fresh transaction of `state`; the transaction is kept when it carries a change (Tiptap's `SkipEmpty`).
fn run(state: &EditorState, origin: Origin, time_ms: u64, f: impl FnOnce(&mut Transaction) -> bool) -> Outcome {
    let mut tr = state.tr(origin, time_ms);
    let handled = f(&mut tr);
    let carries = tr.doc_changed() || tr.selection_set() || tr.stored_marks_set();
    Outcome { handled, tr: carries.then_some(tr) }
}

fn is_empty_line(n: &Node) -> bool {
    n.ty().kind() == Kind::Paragraph && n.child_count() == 0
}

// ----- text -----

/// `tr.insertText(text)`: replaces the selection by `text`, typed with the stored marks or the ones around the caret.
pub fn insert_text(state: &EditorState, text: &str, time_ms: u64) -> Cmd {
    run(state, Origin::Input, time_ms, |tr| tr.insert_text(text, None).is_ok())
}

/// Tiptap's `deleteSelection`.
fn delete_selection_cmd(tr: &mut Transaction) -> bool {
    let sel = tr.selection();
    if sel.is_empty(tr.doc()) {
        return false;
    }
    let (from, to) = (sel.from(tr.doc()), sel.to(tr.doc()));
    let marks = match sel {
        Selection::Text { .. } => tr.doc().resolve(from).ok().and_then(|f| f.marks_across()),
        _ => None,
    };
    // Tiptap widens the range at inline-text parents, which this schema has none of (a textblock is not inline).
    if tr.delete_range(from, to).is_err() {
        return false;
    }
    let sel = tr.selection();
    if !sel.is_empty(tr.doc()) {
        let from = sel.from(tr.doc());
        let near = pm::near_sel(tr, from.get(), 1);
        tr.set_selection(near);
    }
    if let Some(m) = marks {
        tr.ensure_marks(&m);
    }
    true
}

pub fn delete_selection(state: &EditorState, time_ms: u64) -> Cmd {
    run(state, Origin::Input, time_ms, delete_selection_cmd)
}

pub fn join_backward(state: &EditorState, time_ms: u64) -> Cmd {
    run(state, Origin::Input, time_ms, pm::join_backward)
}

pub fn join_forward(state: &EditorState, time_ms: u64) -> Cmd {
    run(state, Origin::Input, time_ms, pm::join_forward)
}

// ----- keys -----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Backspace,
    Delete,
}

fn first(tr: &mut Transaction, cmds: &[fn(&mut Transaction) -> bool]) -> bool {
    cmds.iter().any(|c| c(tr))
}

/// LastLine's Backspace: from the last empty line, go up to the text without an edit.
fn last_line_backspace(tr: &mut Transaction) -> bool {
    let doc = tr.doc().clone();
    let sel = tr.selection();
    let start = doc.content_size() - doc.last_child().map_or(0, Node::size);
    let above = doc.child(doc.child_count().saturating_sub(2));
    if !sel.is_empty(&doc) || sel.from(&doc).get() != start + 1 || is_empty_line(above) {
        return false;
    }
    let near = crate::state::near_at(&doc, Pos::new(start), -1);
    tr.set_selection(near);
    true
}

/// LastLine's Delete before the last line does nothing.
fn last_line_delete(tr: &mut Transaction) -> bool {
    let doc = tr.doc();
    let sel = tr.selection();
    let Ok(from) = doc.resolve(sel.from(doc)) else { return false };
    let at_end = from.pos.get() + from.depth() == doc.content_size() - doc.last_child().map_or(0, Node::size);
    sel.is_empty(doc) && at_end && from.depth() > 0 && !is_empty_line(from.parent())
}

fn title_backspace(tr: &mut Transaction) -> bool {
    let Some(c) = tr.selection().cursor_pos().and_then(|p| tr.doc().resolve(p).ok()) else { return false };
    c.depth() == 1 && c.index(0) == 1 && c.parent_offset == 0
}

fn title_delete(tr: &mut Transaction) -> bool {
    let Some(c) = tr.selection().cursor_pos().and_then(|p| tr.doc().resolve(p).ok()) else { return false };
    c.parent().ty().kind() == Kind::Title && c.parent_offset == c.parent().content_size()
}

/// The core keymap's guard before `deleteSelection` on Backspace: an empty first block that is not a paragraph is
/// cleared to a paragraph.
fn clear_first_block(tr: &mut Transaction) -> bool {
    let doc = tr.doc().clone();
    let sel = tr.selection();
    let Some(anchor) = doc.resolve(sel.anchor()).ok() else { return false };
    let (pos, parent) = (anchor.pos.get(), anchor.parent().clone());
    let parent_pos_r = if parent.is_textblock() && pos > 0 { doc.resolve(Pos::new(pos - 1)).ok() } else { Some(anchor.clone()) };
    let Some(parent_pos_r) = parent_pos_r else { return false };
    let parent_is_isolating = parent_pos_r.parent().ty().is_isolating();
    let parent_start = anchor.pos.get() - anchor.parent_offset;
    let is_at_start = if parent_is_isolating && parent_pos_r.parent().child_count() == 1 {
        parent_start == anchor.pos.get()
    } else {
        at_start(&doc).from(&doc).get() == pos
    };
    if !sel.is_empty(&doc) || !parent.is_textblock() || !parent.text_content().is_empty() || !is_at_start || anchor.parent().ty().kind() == Kind::Paragraph {
        return false;
    }
    clear_nodes(tr)
}

/// Backspace or Delete through the rules this crate has, then the browser's own deletion of one character. `handled`
/// is whether anything took the key. Rules that arrive with E4 (list, quote and code-block key handlers) are not here.
pub fn key(state: &EditorState, key: Key, time_ms: u64) -> Cmd {
    let mut tr = state.tr(Origin::Input, time_ms);
    let handled = match key {
        Key::Backspace => {
            last_line_backspace(&mut tr)
                || title_backspace(&mut tr)
                || first(&mut tr, &[clear_first_block, delete_selection_cmd, pm::join_backward, pm::select_node_backward])
        }
        Key::Delete => {
            last_line_delete(&mut tr)
                || title_delete(&mut tr)
                || first(&mut tr, &[delete_selection_cmd, pm::delete_current_node, pm::join_forward, pm::select_node_forward])
        }
    };
    if handled {
        let carries = tr.doc_changed() || tr.selection_set() || tr.stored_marks_set();
        return Outcome { handled, tr: carries.then_some(tr) };
    }
    native_delete(state, key, time_ms)
}

/// What the browser does when no key handler takes Backspace or Delete at a caret: remove one character.
fn native_delete(state: &EditorState, key: Key, time_ms: u64) -> Cmd {
    let mut tr = state.tr(Origin::Input, time_ms);
    let sel = state.selection;
    let Some(c) = sel.cursor_pos().and_then(|p| state.doc.resolve(p).ok()) else { return Outcome::nothing() };
    let ok = match key {
        Key::Backspace if c.parent_offset > 0 => {
            let len = c.node_before().map_or(1, |n| n.text().and_then(|t| t.chars().next_back()).map_or(1, |ch| ch.len_utf8() as u32));
            tr.delete(Pos::new(c.pos.get() - len), c.pos).is_ok()
        }
        Key::Delete if c.parent_offset < c.parent().content_size() => {
            let len = c.node_after().map_or(1, |n| n.text().and_then(|t| t.chars().next()).map_or(1, |ch| ch.len_utf8() as u32));
            tr.delete(c.pos, Pos::new(c.pos.get() + len)).is_ok()
        }
        _ => false,
    };
    if ok {
        Outcome { handled: true, tr: Some(tr) }
    } else {
        Outcome::nothing()
    }
}

// ----- marks -----

fn mark_range_sum(ranges: &[(Mark, u32, u32)], pred: impl Fn(&Mark) -> bool) -> u32 {
    ranges.iter().filter(|(m, _, _)| pred(m)).map(|(_, f, t)| t - f).sum()
}

/// Tiptap's `isMarkActive`: whether the mark covers the whole selection (counting ranges excluded by it, such as
/// code, as covered), or sits in the stored marks or around a caret.
fn is_mark_active(tr: &Transaction, mark: &Mark) -> bool {
    let doc = tr.doc();
    let sel = tr.selection();
    let Ok(from_r) = doc.resolve(sel.from(doc)) else { return false };
    if sel.is_empty(doc) {
        return tr.stored_marks().unwrap_or_else(|| from_r.marks()).iter().any(|m| m.same_type(mark) && m == mark);
    }
    let (from, to) = (sel.from(doc).get(), sel.to(doc).get());
    let mut selection_range = 0u32;
    let mut ranges: Vec<(Mark, u32, u32)> = Vec::new();
    doc.nodes_between(from, to, &mut |node, pos, _, _| {
        if node.ty().inline_content() && !node.ty().allows_marks() {
            return false;
        }
        if !node.is_text() && node.marks().is_empty() {
            return true;
        }
        let (rf, rt) = (from.max(pos), to.min(pos + node.size()));
        selection_range += rt - rf;
        ranges.extend(node.marks().iter().map(|m| (m.clone(), rf, rt)));
        true
    });
    if selection_range == 0 {
        return false;
    }
    let matched = mark_range_sum(&ranges, |m| m == mark);
    let excluded = mark_range_sum(&ranges, |m| !m.same_type(mark) && m.excludes(mark));
    (if matched > 0 { matched + excluded } else { matched }) >= selection_range
}

fn mark_attrs_of_type(tr: &Transaction, mark: &Mark) -> Option<Mark> {
    let doc = tr.doc();
    let sel = tr.selection();
    let (from, to) = (sel.from(doc), sel.to(doc));
    if sel.is_empty(doc) {
        let r = doc.resolve(from).ok()?;
        return tr.stored_marks().unwrap_or_else(|| r.marks()).iter().find(|m| m.same_type(mark)).cloned();
    }
    let mut found = None;
    doc.nodes_between(from.get(), to.get(), &mut |node, _, _, _| {
        if found.is_none() {
            found = node.marks().iter().find(|m| m.same_type(mark)).cloned();
        }
        found.is_none()
    });
    found
}

fn can_set_mark(tr: &Transaction, new: &Mark) -> bool {
    let doc = tr.doc();
    let sel = tr.selection();
    if let Some(c) = sel.cursor_pos().and_then(|p| doc.resolve(p).ok()) {
        let current = tr.stored_marks().unwrap_or_else(|| c.marks());
        return c.parent().ty().allows_marks() && (current.has_type(new) || !current.iter().any(|m| m.excludes(new)));
    }
    let (from, to) = (sel.from(doc).get(), sel.to(doc).get());
    let mut supports = false;
    doc.nodes_between(from, to, &mut |node, _, parent, _| {
        if supports {
            return false;
        }
        if node.is_inline() {
            let parent_allows = parent.is_none_or(|p| p.ty().allows_marks());
            let marks_allow = node.marks().contains(new) || !node.marks().iter().any(|m| m.excludes(new));
            supports = parent_allows && marks_allow;
        }
        !supports
    });
    supports
}

/// Tiptap's `setMark`: adds the mark over the selection (replacing one of its type), or to the stored marks.
fn set_mark_cmd(tr: &mut Transaction, mark: &Mark) -> bool {
    let doc = tr.doc().clone();
    let sel = tr.selection();
    if sel.is_empty(&doc) {
        let merged = mark_attrs_of_type(tr, mark).map_or_else(|| mark.clone(), |_| mark.clone());
        tr.add_stored_mark(&merged);
    } else {
        let (from, to) = (sel.from(&doc), sel.to(&doc));
        let mut adds: Vec<(u32, u32)> = Vec::new();
        doc.nodes_between(from.get(), to.get(), &mut |node, pos, _, _| {
            adds.push((from.get().max(pos), to.get().min(pos + node.size())));
            true
        });
        for (f, t) in adds {
            if tr.add_mark(Pos::new(f), Pos::new(t), mark).is_err() {
                return false;
            }
        }
    }
    can_set_mark(tr, mark)
}

/// Tiptap's `unsetMark`: removes every mark of the type over the selection and from the stored marks.
fn unset_mark_cmd(tr: &mut Transaction, mark: &Mark) -> bool {
    let doc = tr.doc().clone();
    let sel = tr.selection();
    let (from, to) = (sel.from(&doc), sel.to(&doc));
    if tr.remove_mark(from, to, MarkMatch::Type(mark)).is_err() {
        return false;
    }
    tr.remove_stored_mark_type(mark);
    true
}

/// Tiptap's `toggleMark`.
pub fn toggle_mark(state: &EditorState, mark: Mark, time_ms: u64) -> Cmd {
    run(state, Origin::Command, time_ms, |tr| if is_mark_active(tr, &mark) { unset_mark_cmd(tr, &mark) } else { set_mark_cmd(tr, &mark) })
}

/// Tiptap's `setMark`: adds `mark` over the selection, or to the stored marks at a caret.
pub fn set_mark(state: &EditorState, mark: Mark, time_ms: u64) -> Cmd {
    run(state, Origin::Command, time_ms, |tr| set_mark_cmd(tr, &mark))
}

// ----- block types -----

/// Tiptap's `isNodeActive` with an attrs filter on the node type.
fn is_node_active(tr: &Transaction, kind: Kind, attrs_match: impl Fn(&NodeType) -> bool) -> bool {
    let doc = tr.doc();
    let sel = tr.selection();
    let (from, to) = (sel.from(doc).get(), sel.to(doc).get());
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    doc.nodes_between(from, to, &mut |node, pos, _, _| {
        if node.is_text() {
            return true;
        }
        if node.ty().kind() == kind && attrs_match(node.ty()) {
            ranges.push((from.max(pos), to.min(pos + node.size())));
        }
        true
    });
    if sel.is_empty(doc) {
        return !ranges.is_empty();
    }
    ranges.iter().map(|(f, t)| t - f).sum::<u32>() >= to - from
}

/// ProseMirror's `setBlockType` command (`dispatch` false only checks).
fn set_block_type_cmd(tr: &mut Transaction, ty: &NodeType, apply: bool) -> bool {
    let doc = tr.doc().clone();
    let sel = tr.selection();
    let (from, to) = (sel.from(&doc), sel.to(&doc));
    let mut applicable = false;
    doc.nodes_between(from.get(), to.get(), &mut |node, pos, _, _| {
        if applicable {
            return false;
        }
        if !node.is_textblock() || node.has_markup(ty, None) {
            return true;
        }
        if node.ty().kind() == ty.kind() {
            applicable = true;
        } else if let Ok(r) = doc.resolve(Pos::new(pos)) {
            let index = r.index(r.depth());
            applicable = r.parent().can_replace_with(index, index + 1, ty, None);
        }
        true
    });
    if !applicable {
        return false;
    }
    if apply {
        return tr.set_block_type(from, to, ty).is_ok();
    }
    true
}

/// Tiptap's `clearNodes`: lifts the selected blocks out of their wrappers and turns textblocks into paragraphs.
fn clear_nodes(tr: &mut Transaction) -> bool {
    let doc0 = tr.doc().clone();
    let sel = tr.selection();
    let (from, to) = (sel.from(&doc0), sel.to(&doc0));
    let start_maps = tr.mapping().maps().len();
    let (mapped_from, mapped_to) = (tr.mapping().slice_from(start_maps).map(from, crate::Assoc::After), tr.mapping().slice_from(start_maps).map(to, crate::Assoc::After));
    let mut max_sweeps = 1u32;
    tr.doc().clone().nodes_between(mapped_from.get(), mapped_to.get(), &mut |_, pos, _, _| {
        if let Ok(r) = doc0.resolve(Pos::new(pos)) {
            max_sweeps = max_sweeps.max(r.depth() + 1);
        }
        true
    });
    for _ in 0..max_sweeps {
        let doc_before = tr.doc().clone();
        let sweep_maps = tr.mapping().maps().len();
        let range_mapping = tr.mapping().slice_from(start_maps);
        let (mf, mt) = (range_mapping.map(from, crate::Assoc::After), range_mapping.map(to, crate::Assoc::After));
        let mut nodes: Vec<(u32, Node)> = Vec::new();
        doc_before.nodes_between(mf.get(), mt.get(), &mut |node, pos, _, _| {
            if !node.is_text() {
                nodes.push((pos, node.clone()));
            }
            true
        });
        for (pos, node) in nodes {
            let sweep = tr.mapping().slice_from(sweep_maps);
            let (a, b) = (sweep.map(Pos::new(pos), crate::Assoc::After), sweep.map(Pos::new(pos + node.size()), crate::Assoc::After));
            let (Ok(ra), Ok(rb)) = (tr.doc().resolve(a), tr.doc().resolve(b)) else { continue };
            let Some(node_range) = ra.block_range(&rb, None) else { continue };
            let lift = lift_target(&node_range);
            if node.is_textblock() {
                let default = ra.parent().content_match_at(ra.index(ra.depth())).and_then(|m| m.default_type());
                let target = tr.doc().node_at(Pos::new(node_range.start()));
                if let (Some(d), Some(t)) = (default, target) {
                    if !t.has_markup(&d, None) && d.valid_content(t.content()) {
                        let _ = tr.set_node_markup(Pos::new(node_range.start()), Some(d), None);
                    }
                }
            }
            if let Some(target) = lift {
                let _ = tr.lift(&node_range, target);
            }
        }
        if tr.doc() == &doc_before {
            break;
        }
    }
    true
}

/// Tiptap's `setNode` for a textblock type.
fn set_node_cmd(tr: &mut Transaction, ty: &NodeType) -> bool {
    if !ty.is_textblock() {
        return false;
    }
    let mut probe = tr.clone();
    if !set_block_type_cmd(&mut probe, ty, false) {
        clear_nodes(tr);
    }
    set_block_type_cmd(tr, ty, true)
}

/// Tiptap's `setNode` spreads the attrs of the parent that anchor and head share under the ones it was given. Of
/// this schema's textblocks only a code block has an attr of its own that a retype can keep: `language`.
fn with_parent_attrs(tr: &Transaction, ty: NodeType) -> NodeType {
    let doc = tr.doc();
    let sel = tr.selection();
    match (doc.resolve(sel.anchor()), doc.resolve(sel.head(doc))) {
        (Ok(a), Ok(h)) if a.same_parent(&h) && a.parent().ty().kind() == ty.kind() => a.parent().ty().clone(),
        _ => ty,
    }
}

/// `setCodeBlock`: a code block that keeps the language of the block the selection is in.
pub fn set_code_block(state: &EditorState, time_ms: u64) -> Cmd {
    run(state, Origin::Command, time_ms, |tr| {
        let ty = with_parent_attrs(tr, NodeType::CodeBlock { language: None });
        set_node_cmd(tr, &ty)
    })
}

pub fn set_paragraph(state: &EditorState, time_ms: u64) -> Cmd {
    run(state, Origin::Command, time_ms, |tr| set_node_cmd(tr, &NodeType::Paragraph))
}

/// Tiptap's `toggleHeading` (through `toggleNode`): back to a paragraph when the selection is already that heading.
pub fn toggle_heading(state: &EditorState, level: u8, time_ms: u64) -> Cmd {
    let Some(l) = HeadingLevel::new(level) else { return Outcome::nothing() };
    let ty = NodeType::Heading(l);
    run(state, Origin::Command, time_ms, |tr| {
        if is_node_active(tr, Kind::Heading, |t| *t == ty) {
            set_node_cmd(tr, &NodeType::Paragraph)
        } else {
            set_node_cmd(tr, &ty)
        }
    })
}

// ----- splitting -----

/// `defaultBlockAt`: the first textblock type the match allows.
fn default_block_at(m: crate::content::ContentMatch) -> Option<NodeType> {
    m.edges().into_iter().find(|(k, _)| k.is_textblock()).and_then(|(k, _)| k.default_type())
}

fn ensure_split_marks(tr: &mut Transaction, state_marks: Option<MarkSet>, from_marks: Option<MarkSet>) {
    if let Some(m) = state_marks.or(from_marks) {
        tr.ensure_marks(&m);
    }
}

/// The marks `splitBlock` keeps: the stored marks, or the ones before the caret when it is not at a block start.
fn marks_to_keep(tr: &Transaction) -> (Option<MarkSet>, Option<MarkSet>) {
    let doc = tr.doc();
    let sel = tr.selection();
    let to = doc.resolve(sel.to(doc)).ok();
    let from = doc.resolve(sel.from(doc)).ok();
    let carried = match (&to, &from) {
        (Some(t), Some(f)) if t.parent_offset > 0 => Some(f.marks()),
        _ => None,
    };
    (tr.stored_marks(), carried)
}

/// Tiptap's `splitBlock` (Enter), keeping marks.
pub fn split_block(state: &EditorState, time_ms: u64) -> Cmd {
    run(state, Origin::Input, time_ms, |tr| {
        let doc = tr.doc().clone();
        let sel = tr.selection();
        let Ok(from) = doc.resolve(sel.from(&doc)) else { return false };
        let Ok(to) = doc.resolve(sel.to(&doc)) else { return false };
        let (state_marks, carried) = marks_to_keep(tr);
        if let Selection::Node { .. } = sel {
            let block = sel.is_node_selection_of_block(&doc);
            if block {
                if from.parent_offset == 0 || !can_split(&doc, from.pos, 1, None) {
                    return false;
                }
                let _ = tr.split(from.pos, 1, None);
                ensure_split_marks(tr, state_marks, carried);
                return true;
            }
        }
        if from.parent().ty().is_inline() {
            return false;
        }
        let at_end = to.parent_offset == to.parent().content_size();
        let deflt = if from.depth() == 0 { None } else { from.node(from.depth() - 1).content_match_at(from.index_after(from.depth() - 1)).and_then(default_block_at) };
        let mut types: Option<Vec<Option<NodeType>>> = if at_end { deflt.clone().map(|d| vec![Some(d)]) } else { None };
        let will_delete = matches!(sel, Selection::Text { .. }) && !sel.is_empty(&doc);
        let (split_doc, split_pos) = if will_delete {
            let mut probe = tr.clone();
            let _ = probe.delete_selection();
            (probe.doc().clone(), probe.mapping().map(from.pos, crate::Assoc::After))
        } else {
            (doc.clone(), from.pos)
        };
        let mut can = can_split(&split_doc, split_pos, 1, types.as_deref());
        if types.is_none() && !can {
            let alt = deflt.clone().map(|d| vec![Some(d)]);
            if can_split(&split_doc, split_pos, 1, alt.as_deref()) {
                can = true;
                types = alt;
            }
        }
        if can {
            let map_from = tr.steps().len();
            if matches!(sel, Selection::Text { .. }) {
                let _ = tr.delete_selection();
            }
            let at = tr.mapping().slice_from(map_from).map(from.pos, crate::Assoc::After);
            if tr.split(at, 1, types.as_deref()).is_err() {
                return false;
            }
            if let Some(d) = &deflt {
                if !at_end && from.parent_offset == 0 && from.parent().ty().kind() != d.kind() {
                    let before = from.before(from.depth());
                    let first = tr.mapping().slice_from(map_from).map(Pos::new(before), crate::Assoc::After);
                    if let Ok(f) = tr.doc().resolve(first) {
                        if from.node(from.depth() - 1).can_replace_with(f.index(f.depth()), f.index(f.depth()) + 1, d, None) {
                            let _ = tr.set_node_markup(first, Some(d.clone()), None);
                        }
                    }
                }
            }
        }
        ensure_split_marks(tr, state_marks, carried);
        can
    })
}

/// Tiptap's `splitListItem` (Enter in a list item), keeping marks.
pub fn split_list_item(state: &EditorState, time_ms: u64) -> Cmd {
    run(state, Origin::Input, time_ms, split_list_item_cmd)
}

fn split_list_item_cmd(tr: &mut Transaction) -> bool {
    let doc = tr.doc().clone();
    let sel = tr.selection();
    let Some((from, to)) = from_to(tr) else { return false };
    if sel.is_node_selection_of_block(&doc) || from.depth() < 2 || !from.same_parent(&to) {
        return false;
    }
    let grand = from.node(from.depth() - 1).clone();
    if grand.ty().kind() != Kind::ListItem {
        return false;
    }
    let d = from.depth();
    if from.parent().content_size() == 0 && grand.child_count() == from.index_after(d - 1) {
        if d == 2 || from.node(d - 3).ty().kind() != Kind::ListItem || from.index(d - 2) != from.node(d - 2).child_count() - 1 {
            return false;
        }
        let depth_before = if from.index(d - 1) > 0 { 1 } else if from.index(d - 2) > 0 { 2 } else { 3 };
        let mut wrap = Fragment::empty();
        let mut dd = d as i64 - depth_before;
        while dd >= d as i64 - 3 {
            wrap = Fragment::from_node(from.node(dd as u32).copy(wrap));
            dd -= 1;
        }
        let depth_after = if from.index_after(d - 1) < from.node(d - 2).child_count() {
            1
        } else if from.index_after(d - 2) < from.node(d - 3).child_count() {
            2
        } else {
            3
        };
        let next = NodeType::ListItem.content_match().default_type().and_then(|t| crate::content::create_and_fill(&t));
        let item = crate::content::create_and_fill_with(&NodeType::ListItem, next.map(Fragment::from_node).unwrap_or_default(), MarkSet::new());
        wrap = wrap.append(&item.map(Fragment::from_node).unwrap_or_default());
        let start = from.before(d - (depth_before as u32 - 1));
        let end = from.after(d - depth_after);
        if tr.replace(Pos::new(start), Pos::new(end), Slice::new(wrap, 4 - depth_before as u32, 0)).is_err() {
            return false;
        }
        let mut sel_pos: Option<u32> = None;
        let size = tr.doc().content_size();
        tr.doc().clone().nodes_between(start, size, &mut |n, pos, _, _| {
            if sel_pos.is_some() {
                return false;
            }
            if n.is_textblock() && n.content_size() == 0 {
                sel_pos = Some(pos + 1);
            }
            true
        });
        if let Some(p) = sel_pos {
            let near = pm::near_sel(tr, p, 1);
            tr.set_selection(near);
        }
        return true;
    }
    let next_type = if to.pos.get() == from.end(d) { grand.content_match_at(0).and_then(|m| m.default_type()) } else { None };
    let splits_at_start = from.parent_offset == 0 && from.index(d - 1) == 0;
    let item_start = from.before(d - 1);
    if tr.delete(from.pos, to.pos).is_err() {
        return false;
    }
    let trailing = NodeType::ListItem;
    let types: Vec<Option<NodeType>> = match next_type {
        Some(n) => vec![Some(trailing), Some(n)],
        None => vec![Some(trailing)],
    };
    if !can_split(tr.doc(), from.pos, 2, None) {
        return false;
    }
    let marks = tr.stored_marks().or_else(|| (to.parent_offset > 0).then(|| from.marks()));
    if tr.split(from.pos, 2, Some(&types)).is_err() {
        return false;
    }
    if splits_at_start {
        let _ = tr.set_node_markup(Pos::new(item_start), None, None);
    }
    if let Some(m) = marks {
        tr.ensure_marks(&m);
    }
    true
}


// ----- lists -----

fn list_type(ordered: bool) -> NodeType {
    if ordered {
        NodeType::OrderedList { start: 1, kind: None }
    } else {
        NodeType::BulletList
    }
}

/// `findParentNode(predicate)(selection)`: the deepest ancestor of `$from` matching, as (pos before it, depth, node).
fn find_parent(tr: &Transaction, pred: impl Fn(&Node) -> bool) -> Option<(u32, u32, Node)> {
    let (from, _) = from_to(tr)?;
    (1..=from.depth()).rev().find(|&d| pred(from.node(d))).map(|d| (from.before(d), d, from.node(d).clone()))
}

fn norm_list_type(t: Option<&str>) -> Option<&str> {
    t.filter(|t| *t != "1")
}

fn list_kind_attr(ty: &NodeType) -> Option<&str> {
    match ty {
        NodeType::OrderedList { kind, .. } => kind.as_deref(),
        _ => None,
    }
}

fn list_types_compatible(a: &NodeType, b: &NodeType) -> bool {
    norm_list_type(list_kind_attr(a)) == norm_list_type(list_kind_attr(b))
}

fn join_list_backwards(tr: &mut Transaction, list_ty: &NodeType) {
    let Some((pos, depth, node)) = find_parent(tr, |n| n.ty().kind() == list_ty.kind()) else { return };
    let Some(r) = resolve(tr, pos.saturating_sub(1)) else { return };
    let before = if depth > r.depth() + 1 { return } else { r.before(depth) };
    let Some(node_before) = tr.doc().node_at(Pos::new(before)) else { return };
    if node.ty().kind() == node_before.ty().kind() && can_join(tr.doc(), Pos::new(pos)) && list_types_compatible(node.ty(), node_before.ty()) {
        let _ = tr.join(Pos::new(pos), 1);
    }
}

fn join_list_forwards(tr: &mut Transaction, list_ty: &NodeType) {
    let Some((pos, _, node)) = find_parent(tr, |n| n.ty().kind() == list_ty.kind()) else { return };
    let after = pos + node.size();
    let Some(node_after) = tr.doc().node_at(Pos::new(after)) else { return };
    if node.ty().kind() == node_after.ty().kind() && can_join(tr.doc(), Pos::new(after)) && list_types_compatible(node.ty(), node_after.ty()) {
        let _ = tr.join(Pos::new(after), 1);
    }
}

/// Tiptap's `toggleBulletList` / `toggleOrderedList` (`toggleList` with the list item type, no marks kept).
pub fn toggle_list(state: &EditorState, ordered: bool, time_ms: u64) -> Cmd {
    let want = list_type(ordered);
    run(state, Origin::Command, time_ms, |tr| {
        let Some((from, to)) = from_to(tr) else { return false };
        let Some(range) = from.block_range(&to, None) else { return false };
        let parent_list = find_parent(tr, |n| n.ty().is_list());
        let inside = parent_list.as_ref().is_some_and(|(_, depth, _)| range.depth >= 1 && range.depth - depth <= 1);
        if let (true, Some((pos, _, node))) = (inside, &parent_list) {
            if node.ty().kind() == want.kind() {
                return pm::lift_list_item(tr);
            }
            if want.valid_content(node.content()) {
                let _ = tr.set_node_markup(Pos::new(*pos), Some(want.clone()), None);
                join_list_backwards(tr, &want);
                join_list_forwards(tr, &want);
                return true;
            }
        }
        let mut probe = tr.clone();
        if !pm::wrap_in_list(&mut probe, &want, true) {
            clear_nodes(tr);
        }
        let ok = pm::wrap_in_list(tr, &want, true);
        join_list_backwards(tr, &want);
        join_list_forwards(tr, &want);
        ok
    })
}

/// ProseMirror's `liftListItem(listItem)`.
pub fn lift_list_item(state: &EditorState, time_ms: u64) -> Cmd {
    run(state, Origin::Command, time_ms, pm::lift_list_item)
}

// ----- history -----

pub fn undo(state: &EditorState, time_ms: u64) -> Cmd {
    match state.undo_tr(time_ms) {
        Some(tr) => Outcome { handled: true, tr: Some(tr) },
        None => Outcome::nothing(),
    }
}

pub fn redo(state: &EditorState, time_ms: u64) -> Cmd {
    match state.redo_tr(time_ms) {
        Some(tr) => Outcome { handled: true, tr: Some(tr) },
        None => Outcome::nothing(),
    }
}

/// Every textblock overlapping `[from, to]` with the position where it starts.
pub fn textblocks_between(doc: &Node, from: Pos, to: Pos) -> Vec<(Pos, Node)> {
    let mut out = Vec::new();
    doc.nodes_between(from.get(), to.get(), &mut |node, pos, _, _| {
        if node.is_textblock() {
            out.push((Pos::new(pos), node.clone()));
            return false;
        }
        true
    });
    out
}

// ----- enter, hard break, select all, navigation, word delete -----

/// Enter key: title jumps to first body block, code block inserts newline, list item splits or lifts,
/// otherwise splits the current block.
pub fn enter(state: &EditorState, time_ms: u64) -> Cmd {
    let doc = &state.doc;
    let sel = state.selection;
    if let Ok(from) = doc.resolve(sel.from(doc)) {
        match from.parent().ty().kind() {
            Kind::Title => {
                let target = crate::state::near_at(doc, Pos::new(doc.child(0).size()), 1);
                return run(state, Origin::Input, time_ms, |tr| {
                    tr.set_selection(target);
                    true
                });
            }
            Kind::CodeBlock => {
                return run(state, Origin::Input, time_ms, |tr| tr.insert_text("\n", None).is_ok());
            }
            _ => {}
        }
        // Inside a list item: lift if empty at end, otherwise split list item.
        if from.depth() >= 2 && from.node(from.depth() - 1).ty().kind() == Kind::ListItem {
            let grand = from.node(from.depth() - 1);
            if sel.is_empty(doc) && from.parent().content_size() == 0 && grand.child_count() == from.index_after(from.depth() - 1) {
                let lifted = lift_list_item(state, time_ms);
                if lifted.handled {
                    return lifted;
                }
            }
            let split = split_list_item(state, time_ms);
            if split.handled {
                return split;
            }
        }
    }
    split_block(state, time_ms)
}

/// Shift+Enter: inserts a `hardBreak` inline node (or `\n` in code blocks; no-op in title).
pub fn hard_break(state: &EditorState, time_ms: u64) -> Cmd {
    let doc = &state.doc;
    let sel = state.selection;
    let Ok(from) = doc.resolve(sel.from(doc)) else { return Outcome::nothing() };
    match from.parent().ty().kind() {
        Kind::Title => return Outcome { handled: true, tr: None },
        Kind::CodeBlock => return run(state, Origin::Input, time_ms, |tr| tr.insert_text("\n", None).is_ok()),
        _ => {}
    }
    run(state, Origin::Input, time_ms, |tr| {
        let marks = tr.stored_marks().or_else(|| tr.doc().resolve(tr.selection().from(tr.doc())).ok().map(|r| r.marks()));
        let (f, t) = (tr.selection().from(tr.doc()), tr.selection().to(tr.doc()));
        if tr.replace_with(f, t, vec![Node::leaf(NodeType::HardBreak)]).is_err() {
            return false;
        }
        let after = Pos::new(f.get() + 1);
        tr.set_selection(Selection::cursor(after));
        if let Some(m) = marks {
            tr.ensure_marks(&m);
        }
        true
    })
}

/// Mod+A: selects the whole document.
pub fn select_all(state: &EditorState, time_ms: u64) -> Cmd {
    run(state, Origin::Command, time_ms, |tr| {
        tr.set_selection(Selection::All);
        true
    })
}

/// All textblocks in document order as `(content_start, content_end)`.
fn all_textblock_ranges(doc: &Node) -> Vec<(Pos, Pos)> {
    let mut out = Vec::new();
    doc.nodes_between(0, doc.content_size(), &mut |node, pos, _, _| {
        if node.is_textblock() {
            out.push((Pos::new(pos + 1), Pos::new(pos + 1 + node.content_size())));
            return false;
        }
        true
    });
    out
}

/// Moves `pos` by one character (or inline atom) in `dir` (`-1` left, `+1` right), crossing textblocks.
pub fn step_char_pos(doc: &Node, pos: Pos, dir: i32) -> Pos {
    let Ok(r) = doc.resolve(pos) else { return pos };
    if dir < 0 {
        if r.parent_offset > 0 {
            let len = r
                .node_before()
                .map_or(1, |n| n.text().and_then(|t| t.chars().next_back()).map_or(n.size(), |c| c.len_utf8() as u32));
            return Pos::new(pos.get().saturating_sub(len));
        }
        let ranges = all_textblock_ranges(doc);
        if let Some(idx) = ranges.iter().position(|&(s, e)| pos >= s && pos <= e) {
            if idx > 0 {
                return ranges[idx - 1].1;
            }
        }
        pos
    } else {
        if r.parent_offset < r.parent().content_size() {
            let len = r
                .node_after()
                .map_or(1, |n| n.text().and_then(|t| t.chars().next()).map_or(n.size(), |c| c.len_utf8() as u32));
            return Pos::new(pos.get() + len);
        }
        let ranges = all_textblock_ranges(doc);
        if let Some(idx) = ranges.iter().position(|&(s, e)| pos >= s && pos <= e) {
            if idx + 1 < ranges.len() {
                return ranges[idx + 1].0;
            }
        }
        pos
    }
}

pub fn move_char(state: &EditorState, dir: i32, extend: bool) -> Selection {
    let doc = &state.doc;
    let sel = state.selection;
    if !extend && !sel.is_empty(doc) {
        return Selection::cursor(if dir < 0 { sel.from(doc) } else { sel.to(doc) });
    }
    let head = sel.head(doc);
    let next = step_char_pos(doc, head, dir);
    if extend {
        Selection::new(sel.anchor(), next)
    } else {
        Selection::cursor(next)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Space,
    Word,
    Punct,
}

fn char_class(c: char) -> CharClass {
    if c.is_whitespace() {
        CharClass::Space
    } else if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

/// Extracts `(text, pos_for_byte)` for a textblock starting at `start`. Inline atoms become `\u{FFFC}` (3 bytes, 1 doc pos).
fn textblock_linear(node: &Node, start: Pos) -> (String, Vec<(usize, Pos)>) {
    let mut s = String::new();
    let mut map = Vec::new();
    let mut p = start.get();
    for c in node.children() {
        if let Some(t) = c.text() {
            for (bi, ch) in t.char_indices() {
                map.push((s.len(), Pos::new(p + bi as u32)));
                s.push(ch);
            }
            p += t.len() as u32;
        } else {
            map.push((s.len(), Pos::new(p)));
            s.push('\u{FFFC}');
            p += c.size();
        }
    }
    map.push((s.len(), Pos::new(p)));
    (s, map)
}

fn byte_for_pos(map: &[(usize, Pos)], pos: Pos) -> usize {
    match map.binary_search_by_key(&pos, |&(_, p)| p) {
        Ok(i) => map[i].0,
        Err(i) => map.get(i).or_else(|| map.last()).map_or(0, |&(b, _)| b),
    }
}

fn pos_for_byte(map: &[(usize, Pos)], byte: usize) -> Pos {
    match map.binary_search_by_key(&byte, |&(b, _)| b) {
        Ok(i) => map[i].1,
        Err(i) => map.get(i).or_else(|| map.last()).map_or(Pos::new(0), |&(_, p)| p),
    }
}

/// Moves `pos` by one word in `dir` (`-1` left, `+1` right), crossing textblocks when at block edges.
pub fn step_word_pos(doc: &Node, pos: Pos, dir: i32) -> Pos {
    let Ok(r) = doc.resolve(pos) else { return pos };
    let block_start = Pos::new(r.start(r.depth()));
    let (text, map) = textblock_linear(r.parent(), block_start);
    let byte = byte_for_pos(&map, pos);

    if dir < 0 {
        if byte == 0 {
            return step_char_pos(doc, pos, -1);
        }
        let mut chars: Vec<(usize, char)> = text[..byte].char_indices().collect();
        while let Some(&(_, c)) = chars.last() {
            if char_class(c) == CharClass::Space {
                chars.pop();
            } else {
                break;
            }
        }
        if let Some(&(_, last)) = chars.last() {
            let cls = char_class(last);
            while let Some(&(_, c)) = chars.last() {
                if char_class(c) == cls {
                    chars.pop();
                } else {
                    break;
                }
            }
        }
        let target_byte = chars.last().map_or(0, |&(i, c)| i + c.len_utf8());
        pos_for_byte(&map, target_byte)
    } else {
        if byte >= text.len() {
            return step_char_pos(doc, pos, 1);
        }
        let mut iter = text[byte..].char_indices().peekable();
        while let Some(&(_, c)) = iter.peek() {
            if char_class(c) == CharClass::Space {
                iter.next();
            } else {
                break;
            }
        }
        if let Some(&(_, first)) = iter.peek() {
            let cls = char_class(first);
            while let Some(&(_, c)) = iter.peek() {
                if char_class(c) == cls {
                    iter.next();
                } else {
                    break;
                }
            }
        }
        let target_byte = iter.peek().map_or(text.len(), |&(i, _)| byte + i);
        pos_for_byte(&map, target_byte)
    }
}

pub fn move_word(state: &EditorState, dir: i32, extend: bool) -> Selection {
    let doc = &state.doc;
    let sel = state.selection;
    let head = sel.head(doc);
    let next = step_word_pos(doc, head, dir);
    if extend {
        Selection::new(sel.anchor(), next)
    } else {
        Selection::cursor(next)
    }
}

pub fn move_block_edge(state: &EditorState, end: bool, extend: bool) -> Selection {
    let doc = &state.doc;
    let sel = state.selection;
    let head = sel.head(doc);
    let target = match doc.resolve(head) {
        Ok(r) => {
            if end {
                Pos::new(r.end(r.depth()))
            } else {
                Pos::new(r.start(r.depth()))
            }
        }
        Err(_) => head,
    };
    if extend {
        Selection::new(sel.anchor(), target)
    } else {
        Selection::cursor(target)
    }
}

pub fn move_doc_edge(state: &EditorState, end: bool, extend: bool) -> Selection {
    let doc = &state.doc;
    let sel = state.selection;
    let target = if end { crate::state::at_end(doc).head(doc) } else { at_start(doc).head(doc) };
    if extend {
        Selection::new(sel.anchor(), target)
    } else {
        Selection::cursor(target)
    }
}

/// Deletes one word backward (`dir < 0`) or forward (`dir > 0`), or deletes the selection if non-empty.
pub fn delete_word(state: &EditorState, dir: i32, time_ms: u64) -> Cmd {
    let doc = &state.doc;
    let sel = state.selection;
    if !sel.is_empty(doc) {
        return delete_selection(state, time_ms);
    }
    let Some(pos) = sel.cursor_pos() else { return Outcome::nothing() };
    let Ok(r) = doc.resolve(pos) else { return Outcome::nothing() };
    // At block edge, delegate to normal Backspace/Delete so title and last-line guards hold.
    if (dir < 0 && r.parent_offset == 0) || (dir > 0 && r.parent_offset == r.parent().content_size()) {
        return key(state, if dir < 0 { Key::Backspace } else { Key::Delete }, time_ms);
    }
    let target = step_word_pos(doc, pos, dir);
    let (from, to) = if dir < 0 { (target, pos) } else { (pos, target) };
    if from == to {
        return Outcome::nothing();
    }
    run(state, Origin::Input, time_ms, |tr| tr.delete(from, to).is_ok())
}

/// Word range around `pos` within its textblock (for double-click selection).
pub fn word_range_at(doc: &Node, pos: Pos) -> (Pos, Pos) {
    let Ok(r) = doc.resolve(pos) else { return (pos, pos) };
    let block_start = Pos::new(r.start(r.depth()));
    let (text, map) = textblock_linear(r.parent(), block_start);
    if text.is_empty() {
        return (pos, pos);
    }
    let byte = byte_for_pos(&map, pos);
    // Pick the char at `byte`, or immediately before `byte` if at end of text.
    let (anchor_byte, anchor_char) = if byte < text.len() {
        (byte, text[byte..].chars().next().unwrap())
    } else {
        let (i, c) = text.char_indices().next_back().unwrap();
        (i, c)
    };
    let cls = char_class(anchor_char);
    let mut start_byte = anchor_byte;
    for (i, c) in text[..anchor_byte].char_indices().rev() {
        if char_class(c) == cls {
            start_byte = i;
        } else {
            break;
        }
    }
    let mut end_byte = anchor_byte + anchor_char.len_utf8();
    for (rel, c) in text[end_byte..].char_indices() {
        if char_class(c) == cls {
            end_byte = anchor_byte + anchor_char.len_utf8() + rel + c.len_utf8();
        } else {
            break;
        }
    }
    (pos_for_byte(&map, start_byte), pos_for_byte(&map, end_byte))
}

/// Content range of the textblock containing `pos` (for triple-click selection).
pub fn block_range_at(doc: &Node, pos: Pos) -> (Pos, Pos) {
    match doc.resolve(pos) {
        Ok(r) => (Pos::new(r.start(r.depth())), Pos::new(r.end(r.depth()))),
        Err(_) => (pos, pos),
    }
}

/// Content range of the title block.
pub fn title_range(doc: &Node) -> (Pos, Pos) {
    let title = doc.child(0);
    (Pos::new(1), Pos::new(1 + title.content_size()))
}

/// Initial selection on opening a note (spec 7.3 Autofocus):
/// - `select_title`: selects the title text (new note / sidebar Rename).
/// - untitled note: caret at title start (`Pos(1)`).
/// - titled note: caret at the end of the document.
pub fn autofocus_selection(doc: &Node, select_title: bool) -> Selection {
    let (t_start, t_end) = title_range(doc);
    if select_title {
        Selection::new(t_start, t_end)
    } else if t_start == t_end {
        Selection::cursor(t_start)
    } else {
        crate::state::at_end(doc)
    }
}


