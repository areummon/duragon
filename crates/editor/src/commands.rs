//! Model-level commands: what a key or menu action asks of the document, as transactions. Each is a port of the Tiptap
//! or ProseMirror command of the same name, working on one `Transaction` the way Tiptap's chainable state does, so
//! the steps (and with them history, mapping and selection) are the ones the real editor makes. The keymap proper,
//! input rules and the list, quote and code-block key rules arrive with E4; `key` carries only the rules that
//! decide whether Backspace and Delete reach the document.
use std::borrow::Cow;

use unicode_segmentation::UnicodeSegmentation;

use crate::input_rules;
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
    if !sel.is_empty(&doc) {
        return false;
    }
    let Ok(anchor) = doc.resolve(sel.anchor()) else { return false };
    let parent = anchor.parent();
    if !parent.is_textblock() || parent.ty().kind() == Kind::Paragraph {
        return false;
    }
    if parent.children().iter().any(|c| c.text().is_some_and(|t| !t.is_empty())) {
        return false;
    }
    let pos = anchor.pos.get();
    let parent_pos_r = if pos > 0 { doc.resolve(Pos::new(pos - 1)).ok() } else { Some(anchor.clone()) };
    let Some(parent_pos_r) = parent_pos_r else { return false };
    let parent_is_isolating = parent_pos_r.parent().ty().is_isolating();
    let parent_start = pos - anchor.parent_offset;
    let is_at_start = if parent_is_isolating && parent_pos_r.parent().child_count() == 1 {
        parent_start == pos
    } else {
        at_start(&doc).from(&doc).get() == pos
    };
    if !is_at_start {
        return false;
    }
    clear_nodes(tr)
}

/// Tiptap's `ListKeymap` Backspace:
/// 1. At start of a block right after a list: pulls the block into the list's last item and joins backward.
/// 2. At start of the first child of a `listItem`: lifts the item out of its list.
fn list_keymap_backspace(tr: &mut Transaction) -> bool {
    let doc = tr.doc().clone();
    let sel = tr.selection();
    if !sel.is_empty(&doc) {
        return false;
    }
    let Ok(anchor) = doc.resolve(sel.anchor()) else { return false };
    if anchor.parent_offset != 0 {
        return false;
    }
    let in_item = is_node_active(tr, Kind::ListItem, |_| true);
    if !in_item {
        let prev_pos = anchor.pos.get().saturating_sub(2);
        let has_list_before = doc
            .resolve(Pos::new(prev_pos))
            .ok()
            .is_some_and(|r| matches!(r.parent().ty().kind(), Kind::BulletList | Kind::OrderedList));
        if has_list_before && anchor.depth() >= 1 {
            let before_block = anchor.before(anchor.depth());
            if before_block == 0 {
                return false;
            }
            let Ok(list_r) = doc.resolve(Pos::new(before_block - 1)) else { return false };
            let list_node = list_r.parent();
            let list_start = list_r.start(list_r.depth());
            let mut last_item: Option<(u32, Node)> = None;
            list_node.nodes_between(0, list_node.content_size(), &mut |node, pos, _, _| {
                if node.ty().kind() == Kind::ListItem {
                    last_item = Some((pos, node.clone()));
                }
                true
            });
            let Some((rel_pos, item_node)) = last_item else { return false };
            let target = list_start + rel_pos + item_node.size() - 1;
            let block = anchor.parent().clone();
            let block_after = anchor.after(anchor.depth());
            if tr.delete(Pos::new(before_block), Pos::new(block_after)).is_err() {
                return false;
            }
            if tr.insert(Pos::new(target), vec![block]).is_err() {
                return false;
            }
            tr.set_selection(Selection::cursor(Pos::new(target + 1)));
            pm::join_textblock_backward(tr);
            return true;
        }
        return false;
    }
    if anchor.depth() < 2 {
        return false;
    }
    let item_depth = anchor.depth() - 1;
    if anchor.node(item_depth).ty().kind() != Kind::ListItem || anchor.index(item_depth) != 0 {
        return false;
    }
    pm::lift_list_item(tr)
}

/// Finds the deepest `listItem` ancestor of `$from`, returning `(pos_in_item, depth)`.
fn find_list_item_pos(doc: &Node, pos: Pos) -> Option<(u32, u32)> {
    let r = doc.resolve(pos).ok()?;
    let mut d = r.depth();
    let mut cur = r.pos.get();
    while d > 0 {
        if r.node(d).ty().kind() == Kind::ListItem {
            return Some((cur, d));
        }
        d -= 1;
        cur = cur.saturating_sub(1);
    }
    None
}

/// Depth of the `listItem` at `pos + 4`, matching Tiptap's `getNextListDepth`.
fn next_list_item_depth(doc: &Node, item_pos: u32) -> Option<u32> {
    let probe = item_pos + 4;
    if probe > doc.content_size() {
        return None;
    }
    let r = doc.resolve(Pos::new(probe)).ok()?;
    (1..=r.depth()).rev().find(|&d| r.node(d).ty().kind() == Kind::ListItem)
}

/// Tiptap's `ListKeymap` Delete at the end of a `listItem`.
fn list_keymap_delete(tr: &mut Transaction) -> bool {
    let doc = tr.doc().clone();
    let sel = tr.selection();
    if !sel.is_empty(&doc) || !is_node_active(tr, Kind::ListItem, |_| true) {
        return false;
    }
    let Some((item_before, item_depth, item_node)) = find_parent(tr, |n| n.ty().kind() == Kind::ListItem) else {
        return false;
    };
    let item_end = item_before + item_node.size() - 1;
    if sel.anchor().get() + 1 != item_end {
        return false;
    }
    if let Some((item_pos, cur_depth)) = find_list_item_pos(&doc, sel.from(&doc)) {
        if let Some(next_depth) = next_list_item_depth(&doc, item_pos) {
            if next_depth > cur_depth {
                let target = Pos::new(sel.from(&doc).get() + 4);
                if target.get() <= doc.content_size() {
                    tr.set_selection(Selection::cursor(target));
                    if pm::lift_list_item(tr) {
                        pm::join_backward(tr);
                        return true;
                    }
                }
                return false;
            }
            if next_depth < cur_depth {
                return pm::join_textblock_forward(tr);
            }
        }
    }
    let _ = item_depth;
    pm::join_item_forward(tr)
}

/// Tiptap's `Blockquote` Backspace:
/// 1. At start of a non-first child of a blockquote: lifts that child out of the blockquote.
/// 2. At start of a block right after a blockquote ending in a textblock: merges inline content into it.
fn blockquote_backspace(tr: &mut Transaction) -> bool {
    let doc = tr.doc().clone();
    let sel = tr.selection();
    if !sel.is_empty(&doc) {
        return false;
    }
    let Ok(from) = doc.resolve(sel.from(&doc)) else { return false };
    if from.parent_offset != 0 || from.depth() == 0 {
        return false;
    }
    let parent_depth = from.depth() - 1;
    let parent = from.node(parent_depth);
    let index = from.index(parent_depth);
    if index == 0 {
        return false;
    }
    if parent.ty().kind() == Kind::Blockquote {
        return pm::lift(tr);
    }
    let previous = parent.child(index - 1);
    if previous.ty().kind() != Kind::Blockquote || !previous.last_child().is_some_and(Node::is_textblock) {
        return false;
    }
    let block_before = from.before(from.depth());
    if block_before < 2 {
        return false;
    }
    let target_pos = block_before - 2;
    let content = from.parent().content().clone();
    let slice = Slice::new(content, 0, 0);
    if tr.replace(Pos::new(target_pos), Pos::new(from.after(from.depth())), slice).is_err() {
        return false;
    }
    tr.set_selection(Selection::cursor(Pos::new(target_pos)));
    true
}

/// Tiptap's `CodeBlock` Backspace: an empty code block (or caret at doc start) clears to a paragraph.
fn code_block_backspace(tr: &mut Transaction) -> bool {
    let doc = tr.doc().clone();
    let sel = tr.selection();
    if !sel.is_empty(&doc) {
        return false;
    }
    let Ok(anchor) = doc.resolve(sel.anchor()) else { return false };
    if anchor.parent().ty().kind() != Kind::CodeBlock {
        return false;
    }
    if anchor.pos.get() == 1 || anchor.parent().content_size() == 0 {
        return clear_nodes(tr);
    }
    false
}

/// Backspace or Delete through all Tiptap and Duragon key rules, then grapheme-cluster deletion.
pub fn key(state: &EditorState, key: Key, time_ms: u64) -> Cmd {
    let mut tr = state.tr(Origin::Input, time_ms);
    if let Some(pos) = state.selection.cursor_pos() {
        if let Ok(c) = state.doc.resolve(pos) {
            let parent = c.parent();
            let fast = match key {
                Key::Backspace => {
                    state.last_input_rule().is_none()
                        && parent.is_textblock()
                        && parent.ty().kind() != Kind::CodeBlock
                        && c.parent_offset > 0
                }
                Key::Delete => parent.is_textblock() && c.parent_offset < parent.content_size(),
            };
            if fast {
                return native_delete_with(tr, &c, key);
            }
        }
    }
    let handled = match key {
        Key::Backspace => {
            input_rules::undo_input_rule_cmd(&mut tr, state)
                || last_line_backspace(&mut tr)
                || code_block_backspace(&mut tr)
                || title_backspace(&mut tr)
                || list_keymap_backspace(&mut tr)
                || blockquote_backspace(&mut tr)
                || first(&mut tr, &[clear_first_block, delete_selection_cmd, pm::select_image_backward, pm::join_backward, pm::select_node_backward])
        }
        Key::Delete => {
            last_line_delete(&mut tr)
                || title_delete(&mut tr)
                || list_keymap_delete(&mut tr)
                || first(&mut tr, &[delete_selection_cmd, pm::delete_current_node, pm::select_image_forward, pm::join_forward, pm::select_node_forward])
        }
    };
    if handled {
        let carries = tr.doc_changed() || tr.selection_set() || tr.stored_marks_set();
        return Outcome { handled, tr: carries.then_some(tr) };
    }
    let tr = if tr.doc_changed() || tr.selection_set() || tr.stored_marks_set() {
        state.tr(Origin::Input, time_ms)
    } else {
        tr
    };
    let Some(c) = state.selection.cursor_pos().and_then(|p| state.doc.resolve(p).ok()) else {
        return Outcome::nothing();
    };
    native_delete_with(tr, &c, key)
}

/// What the editor does when no key handler takes Backspace or Delete at a caret: remove one grapheme cluster.
fn native_delete_with(mut tr: Transaction, c: &crate::pos::ResolvedPos, key: Key) -> Cmd {
    let ok = match key {
        Key::Backspace if c.parent_offset > 0 => {
            let len = if let Some(t) = c.text_before() {
                t.graphemes(true).next_back().map_or(1, |g| g.len() as u32)
            } else {
                c.node_before().map_or(1, |n| n.size())
            };
            tr.delete(Pos::new(c.pos.get() - len), c.pos).is_ok()
        }
        Key::Delete if c.parent_offset < c.parent().content_size() => {
            let len = if let Some(t) = c.text_after() {
                t.graphemes(true).next().map_or(1, |g| g.len() as u32)
            } else {
                c.node_after().map_or(1, |n| n.size())
            };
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

/// Tiptap's `isMarkActive`: whether the mark covers the whole selection (counting ranges excluded by it, such as
/// code, as covered), or sits in the stored marks or around a caret.
fn is_mark_active_in(doc: &Node, sel: Selection, stored: Option<&MarkSet>, mark: &Mark) -> bool {
    let Ok(from_r) = doc.resolve(sel.from(doc)) else { return false };
    if sel.is_empty(doc) {
        return match stored {
            Some(s) => s.iter().any(|m| m.same_type(mark) && m == mark),
            None => from_r.marks().iter().any(|m| m.same_type(mark) && m == mark),
        };
    }
    let (from, to) = (sel.from(doc).get(), sel.to(doc).get());
    let mut selection_range = 0u32;
    let mut matched = 0u32;
    let mut excluded = 0u32;
    doc.nodes_between(from, to, &mut |node, pos, _, _| {
        if node.ty().inline_content() && !node.ty().allows_marks() {
            return false;
        }
        if !node.is_text() && node.marks().is_empty() {
            return true;
        }
        let len = to.min(pos + node.size()) - from.max(pos);
        selection_range += len;
        for m in node.marks().iter() {
            if m == mark {
                matched += len;
            } else if !m.same_type(mark) && m.excludes(mark) {
                excluded += len;
            }
        }
        true
    });
    if selection_range == 0 {
        return false;
    }
    (if matched > 0 { matched + excluded } else { matched }) >= selection_range
}

fn is_mark_active(tr: &Transaction, mark: &Mark) -> bool {
    let stored = tr.stored_marks();
    is_mark_active_in(tr.doc(), tr.selection(), stored.as_ref(), mark)
}

fn mark_attrs_of_type_in(doc: &Node, sel: Selection, stored: Option<&MarkSet>, mark: &Mark) -> Option<Mark> {
    let (from, to) = (sel.from(doc), sel.to(doc));
    if sel.is_empty(doc) {
        let r = doc.resolve(from).ok()?;
        return match stored {
            Some(s) => s.iter().find(|m| m.same_type(mark)).cloned(),
            None => r.marks().iter().find(|m| m.same_type(mark)).cloned(),
        };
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

fn mark_attrs_of_type(tr: &Transaction, mark: &Mark) -> Option<Mark> {
    let stored = tr.stored_marks();
    mark_attrs_of_type_in(tr.doc(), tr.selection(), stored.as_ref(), mark)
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

/// Tiptap's `unsetMark`: removes every mark of `mark`'s type over the selection and stored marks.
pub fn unset_mark(state: &EditorState, mark: Mark, time_ms: u64) -> Cmd {
    run(state, Origin::Command, time_ms, |tr| unset_mark_cmd(tr, &mark))
}

/// Updates a `CodeBlock`'s `language` attribute at `block_pos` via a transaction.
pub fn set_code_block_language(
    state: &EditorState,
    block_pos: Pos,
    language: Option<std::sync::Arc<str>>,
    time_ms: u64,
) -> Cmd {
    run(state, Origin::Command, time_ms, |tr| {
        let Some(node) = tr.doc().node_at(block_pos) else {
            return false;
        };
        if !matches!(node.ty(), NodeType::CodeBlock { .. }) {
            return false;
        }
        tr.set_node_markup(block_pos, Some(NodeType::CodeBlock { language }), None).is_ok()
    })
}

/// Returns whether `mark` is currently active on `state`'s selection (matching `editor.isActive`).
pub fn is_mark_active_state(state: &EditorState, mark: &Mark) -> bool {
    is_mark_active_in(&state.doc, state.selection, state.stored_marks.as_ref(), mark)
}

/// Returns the active `TextColor` on `state`'s selection, if any.
pub fn active_text_color(state: &EditorState) -> Option<crate::schema::TextColor> {
    match mark_attrs_of_type_in(&state.doc, state.selection, state.stored_marks.as_ref(), &Mark::TextColor(crate::schema::TextColor::Gray)) {
        Some(Mark::TextColor(c)) => Some(c),
        _ => None,
    }
}

/// Returns whether a node matching `kind` + `attrs_match` is active on `state`'s selection.
pub fn is_node_active_state(state: &EditorState, kind: Kind, attrs_match: impl Fn(&NodeType) -> bool) -> bool {
    is_node_active_in(&state.doc, state.selection, kind, attrs_match)
}

// ----- block types -----

/// Tiptap's `isNodeActive` with an attrs filter on the node type.
fn is_node_active_in(doc: &Node, sel: Selection, kind: Kind, attrs_match: impl Fn(&NodeType) -> bool) -> bool {
    let (from, to) = (sel.from(doc).get(), sel.to(doc).get());
    if sel.is_empty(doc) {
        let mut found = false;
        doc.nodes_between(from, to, &mut |node, _, _, _| {
            if found {
                return false;
            }
            if !node.is_text() && node.ty().kind() == kind && attrs_match(node.ty()) {
                found = true;
                return false;
            }
            true
        });
        return found;
    }
    let mut covered = 0u32;
    doc.nodes_between(from, to, &mut |node, pos, _, _| {
        if !node.is_text() && node.ty().kind() == kind && attrs_match(node.ty()) {
            covered += to.min(pos + node.size()) - from.max(pos);
        }
        true
    });
    covered >= to - from
}

fn is_node_active(tr: &Transaction, kind: Kind, attrs_match: impl Fn(&NodeType) -> bool) -> bool {
    is_node_active_in(tr.doc(), tr.selection(), kind, attrs_match)
}

fn can_set_block_type(tr: &Transaction, ty: &NodeType) -> bool {
    let doc = tr.doc();
    let sel = tr.selection();
    let (from, to) = (sel.from(doc), sel.to(doc));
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
    applicable
}

fn set_block_type_cmd(tr: &mut Transaction, ty: &NodeType, apply: bool) -> bool {
    if !can_set_block_type(tr, ty) {
        return false;
    }
    if apply {
        let (from, to) = (tr.selection().from(tr.doc()), tr.selection().to(tr.doc()));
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
    let (mapped_from, mapped_to) = (tr.mapping().map_from(start_maps, from, crate::Assoc::After), tr.mapping().map_from(start_maps, to, crate::Assoc::After));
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
        let (mf, mt) = (tr.mapping().map_from(start_maps, from, crate::Assoc::After), tr.mapping().map_from(start_maps, to, crate::Assoc::After));
        let mut nodes: Vec<(u32, Node)> = Vec::new();
        doc_before.nodes_between(mf.get(), mt.get(), &mut |node, pos, _, _| {
            if !node.is_text() {
                nodes.push((pos, node.clone()));
            }
            true
        });
        for (pos, node) in nodes {
            let a = tr.mapping().map_from(sweep_maps, Pos::new(pos), crate::Assoc::After);
            let b = tr.mapping().map_from(sweep_maps, Pos::new(pos + node.size()), crate::Assoc::After);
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
        if tr.doc().ptr_eq(&doc_before) {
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
    if !can_set_block_type(tr, ty) {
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
            let at = tr.mapping().map_from(map_from, from.pos, crate::Assoc::After);
            if tr.split(at, 1, types.as_deref()).is_err() {
                return false;
            }
            if let Some(d) = &deflt {
                if !at_end && from.parent_offset == 0 && from.parent().ty().kind() != d.kind() {
                    let before = from.before(from.depth());
                    let first = tr.mapping().map_from(map_from, Pos::new(before), crate::Assoc::After);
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
        let ok = if pm::wrap_in_list(&mut probe, &want, true) {
            *tr = probe;
            true
        } else {
            clear_nodes(tr);
            pm::wrap_in_list(tr, &want, true)
        };
        join_list_backwards(tr, &want);
        join_list_forwards(tr, &want);
        ok
    })
}

/// ProseMirror's `liftListItem(listItem)`.
pub fn lift_list_item(state: &EditorState, time_ms: u64) -> Cmd {
    run(state, Origin::Command, time_ms, pm::lift_list_item)
}

/// ProseMirror's `sinkListItem(listItem)`.
pub fn sink_list_item(state: &EditorState, time_ms: u64) -> Cmd {
    run(state, Origin::Command, time_ms, pm::sink_list_item)
}

/// Tiptap's `toggleBlockquote`: wraps in a blockquote or lifts out of one.
pub fn toggle_blockquote(state: &EditorState, time_ms: u64) -> Cmd {
    run(state, Origin::Command, time_ms, |tr| {
        if is_node_active(tr, Kind::Blockquote, |_| true) {
            pm::lift(tr)
        } else {
            pm::wrap_in(tr, &NodeType::Blockquote)
        }
    })
}

/// Tiptap's `toggleCodeBlock`: turns the current textblock into a code block, or back to a paragraph.
pub fn toggle_code_block(state: &EditorState, time_ms: u64) -> Cmd {
    run(state, Origin::Command, time_ms, |tr| {
        if is_node_active(tr, Kind::CodeBlock, |_| true) {
            set_node_cmd(tr, &NodeType::Paragraph)
        } else {
            let ty = with_parent_attrs(tr, NodeType::CodeBlock { language: None });
            set_node_cmd(tr, &ty)
        }
    })
}

/// ProseMirror's `exitCode`: when inside a code block, inserts a paragraph below it and moves the caret there.
fn exit_code_cmd(tr: &mut Transaction) -> bool {
    let doc = tr.doc().clone();
    let sel = tr.selection();
    let Ok(from) = doc.resolve(sel.from(&doc)) else { return false };
    let Ok(to) = doc.resolve(sel.to(&doc)) else { return false };
    if from.parent().ty().kind() != Kind::CodeBlock || !from.same_parent(&to) {
        return false;
    }
    let after = from.after(from.depth());
    if tr.insert(Pos::new(after), vec![Node::leaf(NodeType::Paragraph)]).is_err() {
        return false;
    }
    let near = pm::near_sel(tr, after + 1, 1);
    tr.set_selection(near);
    true
}

pub fn exit_code(state: &EditorState, time_ms: u64) -> Cmd {
    run(state, Origin::Input, time_ms, exit_code_cmd)
}

/// Inserts a `horizontalRule` block and moves the caret into the following paragraph.
pub fn insert_horizontal_rule(state: &EditorState, time_ms: u64) -> Cmd {
    insert_leaf_block(state, time_ms, NodeType::HorizontalRule)
}

/// Inserts an `image` block (replacing an empty line, else after the current block) and moves the caret into the
/// following paragraph. `ty` must be a `NodeType::Image`.
pub fn insert_image(state: &EditorState, ty: NodeType, time_ms: u64) -> Cmd {
    debug_assert!(matches!(ty, NodeType::Image { .. }));
    insert_leaf_block(state, time_ms, ty)
}

/// Inserts an `image` block directly before the caret's block, which is right after the image a previous call placed
/// (that call left the caret in the block that follows it). The caret stays where it was. Used to drop several images
/// in a row without each landing after the one before.
pub fn insert_image_before_block(state: &EditorState, ty: NodeType, time_ms: u64) -> Cmd {
    debug_assert!(matches!(ty, NodeType::Image { .. }));
    run(state, Origin::Command, time_ms, |tr| {
        let doc = tr.doc().clone();
        let Ok(from) = doc.resolve(tr.selection().from(&doc)) else { return false };
        if from.parent().ty().kind() == Kind::Title {
            return false;
        }
        tr.insert(Pos::new(from.before(from.depth())), vec![Node::leaf(ty)]).is_ok()
    })
}

fn insert_leaf_block(state: &EditorState, time_ms: u64, ty: NodeType) -> Cmd {
    run(state, Origin::Command, time_ms, |tr| {
        let doc = tr.doc().clone();
        let sel = tr.selection();
        let Ok(from) = doc.resolve(sel.from(&doc)) else { return false };
        if from.parent().ty().kind() == Kind::Title {
            return false;
        }
        let block_before = Pos::new(from.before(from.depth()));
        let block_after = Pos::new(from.after(from.depth()));
        let empty = from.parent().content_size() == 0;
        if empty {
            if tr.replace_with(block_before, block_after, vec![Node::leaf(ty.clone())]).is_err() {
                return false;
            }
            let after_hr = Pos::new(block_before.get() + 1);
            let needs_para = tr
                .doc()
                .resolve(after_hr)
                .ok()
                .and_then(|r| r.node_after().map(|n| !n.is_textblock()))
                .unwrap_or(true);
            if needs_para {
                let _ = tr.insert(after_hr, vec![Node::leaf(NodeType::Paragraph)]);
            }
            let near = pm::near_sel(tr, after_hr.get(), 1);
            tr.set_selection(near);
            true
        } else {
            if tr.insert(block_after, vec![Node::leaf(ty.clone())]).is_err() {
                return false;
            }
            let after_hr = Pos::new(block_after.get() + 1);
            let needs_para = tr
                .doc()
                .resolve(after_hr)
                .ok()
                .and_then(|r| r.node_after().map(|n| !n.is_textblock()))
                .unwrap_or(true);
            if needs_para {
                let _ = tr.insert(after_hr, vec![Node::leaf(NodeType::Paragraph)]);
            }
            let near = pm::near_sel(tr, after_hr.get(), 1);
            tr.set_selection(near);
            true
        }
    })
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

/// Enter key: title jumps to first body block, code block handles fence close / triple-Enter exit / newline,
/// code-fence opening line turns into codeBlock, list item splits or lifts, otherwise splits the block.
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
                return run(state, Origin::Input, time_ms, |tr| {
                    let doc = tr.doc().clone();
                    let sel = tr.selection();
                    if sel.is_empty(&doc) {
                        if let Ok(r) = doc.resolve(sel.from(&doc)) {
                            let block = r.parent();
                            let at_end = r.parent_offset == block.content_size();
                            if at_end {
                                let text: Cow<'_, str> = if block.child_count() == 1 {
                                    Cow::Borrowed(block.child(0).text().unwrap_or(""))
                                } else {
                                    Cow::Owned(block.text_content())
                                };
                                // Duragon code-fence close: ``` or \n``` at end of code block.
                                if text == "```" || text.ends_with("\n```") {
                                    let fence = if text == "```" { 3 } else { 4 };
                                    if tr.delete(Pos::new(r.pos.get() - fence), r.pos).is_ok() {
                                        return exit_code_cmd(tr);
                                    }
                                }
                                // Tiptap exitOnTripleEnter: ends with \n\n at end of code block.
                                if text.ends_with("\n\n") && tr.delete(Pos::new(r.pos.get() - 2), r.pos).is_ok() {
                                    return exit_code_cmd(tr);
                                }
                            }
                        }
                    }
                    tr.insert_text("\n", None).is_ok()
                });
            }
            _ => {}
        }
        // Code fence opening on Enter: ```[lang] or ~~~[lang] at start of textblock.
        if sel.is_empty(doc) {
            let mut tr = state.tr(Origin::Input, time_ms);
            if input_rules::try_fence_on_enter(&mut tr) {
                return Outcome { handled: true, tr: Some(tr) };
            }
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

/// Mod+Enter: exits a code block below, or inserts a hard break elsewhere.
pub fn mod_enter(state: &EditorState, time_ms: u64) -> Cmd {
    let doc = &state.doc;
    let sel = state.selection;
    if let Ok(from) = doc.resolve(sel.from(doc)) {
        if from.parent().ty().kind() == Kind::CodeBlock {
            return exit_code(state, time_ms);
        }
    }
    hard_break(state, time_ms)
}

/// ArrowDown at the end of a code block exits to the next block (or creates one below).
/// Returns `handled: false` when not at the end of a code block so normal vertical movement runs.
pub fn arrow_down_code_exit(state: &EditorState, time_ms: u64) -> Cmd {
    let doc = &state.doc;
    let sel = state.selection;
    if !sel.is_empty(doc) {
        return Outcome::nothing();
    }
    let Ok(from) = doc.resolve(sel.from(doc)) else { return Outcome::nothing() };
    if from.parent().ty().kind() != Kind::CodeBlock || from.parent_offset != from.parent().content_size() {
        return Outcome::nothing();
    }
    let after = from.after(from.depth());
    if doc.node_at(Pos::new(after)).is_some() {
        run(state, Origin::Command, time_ms, |tr| {
            let near = pm::near_sel(tr, after, 1);
            tr.set_selection(near);
            true
        })
    } else {
        exit_code(state, time_ms)
    }
}

/// Default code-block Tab indentation width (Tiptap `CodeBlock` `DEFAULT_TAB_SIZE = 4`, spec 7.3).
pub const CODE_TAB_SIZE: usize = 4;
const CODE_INDENT: &str = "    ";
const _: () = assert!(CODE_INDENT.len() == CODE_TAB_SIZE);

/// Tab key (Duragon Tab rule + CodeBlock indentation + ListItem sink + ListKeymap Tab).
///
/// Returns `handled: false` when Tab should leave the editor to the next focusable control.
pub fn tab(state: &EditorState, time_ms: u64) -> Cmd {
    let doc = &state.doc;
    let sel = state.selection;
    let Ok(from) = doc.resolve(sel.from(doc)) else { return Outcome::nothing() };

    // 1. Inside a code block: insert 4 spaces or indent every selected line.
    if from.parent().ty().kind() == Kind::CodeBlock {
        return run(state, Origin::Input, time_ms, |tr| {
            let doc = tr.doc().clone();
            let sel = tr.selection();
            if sel.is_empty(&doc) {
                return tr.insert_text(CODE_INDENT, None).is_ok();
            }
            let (f, t) = (sel.from(&doc), sel.to(&doc));
            let Ok(rf) = doc.resolve(f) else { return false };
            let Ok(rt) = doc.resolve(t) else { return false };
            if !rf.same_parent(&rt) {
                return false;
            }
            let block_text = rf.parent().text_content();
            let rel_f = rf.parent_offset as usize;
            let rel_t = rt.parent_offset as usize;
            let selected = &block_text[rel_f..rel_t];
            let indented: String = selected
                .split('\n')
                .map(|line| format!("{CODE_INDENT}{line}"))
                .collect::<Vec<_>>()
                .join("\n");
            let new_end = Pos::new(f.get() + indented.len() as u32);
            if tr.replace_with(f, t, vec![Node::new_text(&indented, MarkSet::new())]).is_err() {
                return false;
            }
            tr.set_selection(Selection::new(f, new_end));
            true
        });
    }

    // 2. Inside a list item: sink if possible, and ALWAYS swallow Tab so focus never leaves mid-list.
    let in_list = (1..=from.depth()).any(|d| from.node(d).ty().kind() == Kind::ListItem);
    if in_list {
        let sunk = sink_list_item(state, time_ms);
        return Outcome { handled: true, tr: sunk.tr };
    }

    // 3. ListKeymap Tab: at start of a textblock immediately after a list, pull block into the list's last item.
    if sel.is_empty(doc) && from.parent_offset == 0 && from.parent().is_textblock() && from.depth() >= 1 {
        let idx = from.index(from.depth() - 1);
        if idx > 0 {
            let prev = from.node(from.depth() - 1).child(idx - 1);
            if matches!(prev.ty().kind(), Kind::BulletList | Kind::OrderedList) {
                if let Some(last_item) = prev.last_child() {
                    if last_item.ty().kind() == Kind::ListItem {
                        let block = from.parent().clone();
                        if last_item.can_replace_all(last_item.child_count(), last_item.child_count(), &Fragment::from_node(block.clone())) {
                            let block_start = from.before(from.depth());
                            let block_end = from.after(from.depth());
                            if block_start >= 2 {
                                let inside_last_item_end = block_start - 2;
                                return run(state, Origin::Input, time_ms, |tr| {
                                    if tr.delete(Pos::new(block_start), Pos::new(block_end)).is_err() {
                                        return false;
                                    }
                                    if tr.insert(Pos::new(inside_last_item_end), vec![block]).is_err() {
                                        return false;
                                    }
                                    tr.set_selection(Selection::cursor(Pos::new(inside_last_item_end + 1)));
                                    true
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    // 4. In Title: move caret to start of first body block.
    if from.parent().ty().kind() == Kind::Title {
        let target = crate::state::near_at(doc, Pos::new(doc.child(0).size()), 1);
        return run(state, Origin::Command, time_ms, |tr| {
            tr.set_selection(target);
            true
        });
    }

    // 5. Anywhere else: pass Tab to GPUI focus traversal.
    Outcome::nothing()
}

/// Shift+Tab key: dedents code block lines (up to 4 leading spaces) or lifts list items.
pub fn shift_tab(state: &EditorState, time_ms: u64) -> Cmd {
    let doc = &state.doc;
    let sel = state.selection;
    let Ok(from) = doc.resolve(sel.from(doc)) else { return Outcome::nothing() };

    // 1. Inside a code block: remove up to CODE_TAB_SIZE leading spaces from current line or selected lines.
    if from.parent().ty().kind() == Kind::CodeBlock {
        return run(state, Origin::Input, time_ms, |tr| {
            let doc = tr.doc().clone();
            let sel = tr.selection();
            let Ok(rf) = doc.resolve(sel.from(&doc)) else { return false };
            if sel.is_empty(&doc) {
                let code_start = rf.start(rf.depth());
                let block_text = rf.parent().text_content();
                let rel = rf.parent_offset as usize;
                let line_start_rel = block_text[..rel].rfind('\n').map_or(0, |i| i + 1);
                let leading_spaces = block_text[line_start_rel..].bytes().take_while(|&b| b == b' ').count();
                let remove = leading_spaces.min(CODE_TAB_SIZE);
                if remove == 0 {
                    return true;
                }
                let line_start_pos = code_start + line_start_rel as u32;
                if tr.delete(Pos::new(line_start_pos), Pos::new(line_start_pos + remove as u32)).is_err() {
                    return false;
                }
                if rf.pos.get() - line_start_pos <= remove as u32 {
                    tr.set_selection(Selection::cursor(Pos::new(line_start_pos)));
                }
                return true;
            }
            let (f, t) = (sel.from(&doc), sel.to(&doc));
            let Ok(rt) = doc.resolve(t) else { return false };
            if !rf.same_parent(&rt) {
                return false;
            }
            let block_text = rf.parent().text_content();
            let rel_f = rf.parent_offset as usize;
            let rel_t = rt.parent_offset as usize;
            let selected = &block_text[rel_f..rel_t];
            let dedented: String = selected
                .split('\n')
                .map(|line| {
                    let remove = line.bytes().take_while(|&b| b == b' ').count().min(CODE_TAB_SIZE);
                    &line[remove..]
                })
                .collect::<Vec<_>>()
                .join("\n");
            let new_end = Pos::new(f.get() + dedented.len() as u32);
            if dedented.is_empty() {
                if tr.delete(f, t).is_err() {
                    return false;
                }
            } else if tr.replace_with(f, t, vec![Node::new_text(&dedented, MarkSet::new())]).is_err() {
                return false;
            }
            tr.set_selection(Selection::new(f, new_end));
            true
        });
    }

    // 2. Inside a list item: lift list item.
    let in_list = (1..=from.depth()).any(|d| from.node(d).ty().kind() == Kind::ListItem);
    if in_list {
        return lift_list_item(state, time_ms);
    }

    Outcome::nothing()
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

pub(crate) fn first_textblock_in(node: &Node, node_pos: u32) -> Option<(Pos, Pos, Node)> {
    if node.is_textblock() {
        return Some((Pos::new(node_pos + 1), Pos::new(node_pos + 1 + node.content_size()), node.clone()));
    }
    if node.is_leaf() {
        return None;
    }
    let mut cur = node_pos + 1;
    for child in node.children() {
        if let Some(found) = first_textblock_in(child, cur) {
            return Some(found);
        }
        cur += child.size();
    }
    None
}

pub(crate) fn last_textblock_in(node: &Node, node_pos: u32) -> Option<(Pos, Pos, Node)> {
    if node.is_textblock() {
        return Some((Pos::new(node_pos + 1), Pos::new(node_pos + 1 + node.content_size()), node.clone()));
    }
    if node.is_leaf() {
        return None;
    }
    let mut cur_end = node_pos + node.size() - 1;
    for child in node.children().iter().rev() {
        cur_end -= child.size();
        if let Some(found) = last_textblock_in(child, cur_end) {
            return Some(found);
        }
    }
    None
}

pub(crate) fn adjacent_textblock_from(r: &crate::pos::ResolvedPos, dir: i32) -> Option<(Pos, Pos, Node)> {
    if r.depth() == 0 {
        return None;
    }
    if dir < 0 {
        for d in (1..=r.depth()).rev() {
            let parent = r.node(d - 1);
            let idx = r.index(d - 1);
            let mut cur_end = r.before(d);
            for sib in parent.children()[..idx].iter().rev() {
                cur_end -= sib.size();
                if let Some(found) = last_textblock_in(sib, cur_end) {
                    return Some(found);
                }
            }
        }
    } else {
        for d in (1..=r.depth()).rev() {
            let parent = r.node(d - 1);
            let idx = r.index(d - 1);
            let mut cur_start = r.after(d);
            for sib in &parent.children()[idx + 1..] {
                if let Some(found) = first_textblock_in(sib, cur_start) {
                    return Some(found);
                }
                cur_start += sib.size();
            }
        }
    }
    None
}

/// Moves `pos` by one character (or inline atom) in `dir` (`-1` left, `+1` right), crossing textblocks.
pub fn step_char_pos(doc: &Node, pos: Pos, dir: i32) -> Pos {
    let Ok(r) = doc.resolve(pos) else { return pos };
    if dir < 0 {
        if r.parent_offset > 0 {
            let len = if let Some(t) = r.text_before() {
                t.chars().next_back().map_or(1, |c| c.len_utf8() as u32)
            } else {
                r.node_before().map_or(1, |n| n.size())
            };
            return Pos::new(pos.get().saturating_sub(len));
        }
        adjacent_textblock_from(&r, -1).map_or(pos, |(_, end, _)| end)
    } else {
        if r.parent_offset < r.parent().content_size() {
            let len = if let Some(t) = r.text_after() {
                t.chars().next().map_or(1, |c| c.len_utf8() as u32)
            } else {
                r.node_after().map_or(1, |n| n.size())
            };
            return Pos::new(pos.get() + len);
        }
        adjacent_textblock_from(&r, 1).map_or(pos, |(start, _, _)| start)
    }
}

pub fn move_char(state: &EditorState, dir: i32, extend: bool) -> Selection {
    let doc = &state.doc;
    let sel = state.selection;
    if !extend {
        if let Some(sel) = move_across_image(doc, sel, dir) {
            return sel;
        }
    }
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

/// An arrow onto an image selects it as a node; an arrow off a selected image lands the caret in the adjacent text.
fn move_across_image(doc: &Node, sel: Selection, dir: i32) -> Option<Selection> {
    if let Selection::Node { pos } = sel {
        let node = doc.node_at(pos)?;
        if !matches!(node.ty(), NodeType::Image { .. }) {
            return None;
        }
        let edge = if dir < 0 { pos } else { Pos::new(pos.get() + node.size()) };
        return crate::state::find_from(&doc.resolve(edge).ok()?, dir, true);
    }
    let head = sel.head(doc);
    let r = doc.resolve(head).ok()?;
    let at_edge = if dir < 0 { r.parent_offset == 0 } else { r.parent_offset >= r.parent().content_size() };
    if !r.parent().is_textblock() || !at_edge {
        return None;
    }
    let cut = if dir < 0 { pm::find_cut_before(&r) } else { pm::find_cut_after(&r) }?;
    let node = if dir < 0 { cut.node_before() } else { cut.node_after() }?;
    if !matches!(node.ty(), NodeType::Image { .. }) {
        return None;
    }
    let pos = if dir < 0 { cut.pos.get() - node.size() } else { cut.pos.get() };
    Some(Selection::Node { pos: Pos::new(pos) })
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

fn step_word_byte(text: &str, byte: usize, dir: i32) -> usize {
    if dir < 0 {
        let mut iter = text[..byte].char_indices().rev().peekable();
        while let Some(&(_, c)) = iter.peek() {
            if char_class(c) == CharClass::Space {
                iter.next();
            } else {
                break;
            }
        }
        if let Some(&(_, last)) = iter.peek() {
            let cls = char_class(last);
            while let Some(&(_, c)) = iter.peek() {
                if char_class(c) == cls {
                    iter.next();
                } else {
                    break;
                }
            }
        }
        iter.peek().map_or(0, |&(i, c)| i + c.len_utf8())
    } else {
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
        iter.peek().map_or(text.len(), |&(i, _)| byte + i)
    }
}

/// Moves `pos` by one word in `dir` (`-1` left, `+1` right), crossing textblocks when at block edges.
pub fn step_word_pos(doc: &Node, pos: Pos, dir: i32) -> Pos {
    let Ok(r) = doc.resolve(pos) else { return pos };
    let parent = r.parent();
    let block_start = Pos::new(r.start(r.depth()));

    if parent.child_count() == 0 {
        return step_char_pos(doc, pos, dir);
    }
    if parent.child_count() == 1 {
        if let Some(text) = parent.child(0).text() {
            let byte = (r.parent_offset as usize).min(text.len());
            if (dir < 0 && byte == 0) || (dir >= 0 && byte >= text.len()) {
                return step_char_pos(doc, pos, dir);
            }
            let target_byte = step_word_byte(text, byte, dir);
            return Pos::new(block_start.get() + target_byte as u32);
        }
    }

    let (text, map) = textblock_linear(parent, block_start);
    let byte = byte_for_pos(&map, pos);

    if (dir < 0 && byte == 0) || (dir >= 0 && byte >= text.len()) {
        return step_char_pos(doc, pos, dir);
    }
    let target_byte = step_word_byte(&text, byte, dir);
    pos_for_byte(&map, target_byte)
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

/// The nearest image between a caret at `head` and `target`, selected as a node. A vertical move that would jump over
/// a picture stops on it instead, as ProseMirror's arrow keys do.
pub fn image_between(doc: &Node, head: Pos, target: Pos) -> Option<Selection> {
    let (lo, hi) = (head.get().min(target.get()), head.get().max(target.get()));
    let mut found: Vec<u32> = Vec::new();
    doc.content().nodes_between(lo, hi, &mut |n, pos, _, _| {
        if matches!(n.ty(), NodeType::Image { .. }) && pos >= lo && pos + n.size() <= hi {
            found.push(pos);
        }
        true
    }, 0, Some(doc));
    let pos = if target.get() >= head.get() { found.into_iter().min() } else { found.into_iter().max() }?;
    Some(Selection::Node { pos: Pos::new(pos) })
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


