//! Markdown input rules and `undoInputRule` (spec 7.3, Tiptap StarterKit + Duragon code fence).
//!
//! Block rules match the text before the caret in a non-title, non-code textblock. Inline mark
//! rules match anywhere in a textblock that allows marks (outside an active `code` mark). Every
//! firing rule records its inverted steps as an `UndoableRule` on the transaction so an immediate
//! Backspace restores the raw typed text.
use std::borrow::Cow;
use std::sync::Arc;

use crate::mapping::Assoc;
use crate::node::Node;
use crate::pm_commands as pm;
use crate::pos::Pos;
use crate::schema::{HeadingLevel, Kind, Mark, NodeType};
use crate::state::{EditorState, Selection, UndoableRule};
use crate::structure::can_join;
use crate::tx::{Origin, Transaction};

/// Inserts `text` at the current selection (or `range` if given) and runs any matching input rule.
///
/// If an input rule fires, its steps are applied in the same transaction with `Origin::InputRule`
/// (with the history group closed before the rule when appropriate, and an `UndoableRule` recorded
/// so Backspace immediately undoes the rule back to the raw typed text).
pub fn on_text(state: &EditorState, text: &str, range: Option<(Pos, Pos)>, time_ms: u64) -> Option<Transaction> {
    let mut tr = state.tr(Origin::Input, time_ms);
    if tr.insert_text(text, range).is_err() {
        return None;
    }
    if !tr.doc_changed() && !tr.selection_set() {
        return None;
    }
    let _ = try_apply_input_rules(&mut tr);
    Some(tr)
}

/// Applies `undoInputRule` onto `tr` if `state` has an active undoable input rule.
pub(crate) fn undo_input_rule_cmd(tr: &mut Transaction, state: &EditorState) -> bool {
    let Some(rule) = state.last_input_rule() else { return false };
    let mut probe = tr.clone();
    for step in &rule.inverted {
        if probe.step(step.clone()).is_err() {
            return false;
        }
    }
    probe.set_selection(rule.selection);
    *tr = probe;
    true
}

/// Public command entry point for `undoInputRule`.
pub fn undo_input_rule(state: &EditorState, time_ms: u64) -> Option<Transaction> {
    state.last_input_rule()?;
    let mut tr = state.tr(Origin::Input, time_ms);
    if undo_input_rule_cmd(&mut tr, state) {
        Some(tr)
    } else {
        None
    }
}

/// Runs the code-fence input rule when pressing Enter right after ```` ``` ```` / ```` ```lang ````
/// (or `~~~` / `~~~lang`) at the start of a textblock.
pub(crate) fn try_fence_on_enter(tr: &mut Transaction) -> bool {
    let doc = tr.doc().clone();
    let sel = tr.selection();
    let Some(pos) = sel.cursor_pos() else { return false };
    let Ok(r) = doc.resolve(pos) else { return false };
    let parent = r.parent();
    if !parent.is_textblock() || matches!(parent.ty().kind(), Kind::Title | Kind::CodeBlock) {
        return false;
    }
    let block_start = r.start(r.depth());
    let Some(before) = text_before_caret(parent, r.parent_offset) else { return false };
    let Some(lang) = match_code_fence_without_trailing(&before) else { return false };

    let step_start = tr.steps().len();
    let sel_before = tr.selection();
    let ty = NodeType::CodeBlock { language: lang.map(Arc::from) };
    if !apply_textblock_type_rule(tr, Pos::new(block_start), pos, &ty) {
        return false;
    }
    record_undoable_rule(tr, step_start, sel_before);
    true
}

/// Checks all input rules against the current state of `tr` (after text insertion) and applies the
/// first matching rule, recording an `UndoableRule` on `tr`.
fn try_apply_input_rules(tr: &mut Transaction) -> bool {
    let doc = tr.doc().clone();
    let sel = tr.selection();
    let Some(pos) = sel.cursor_pos() else { return false };
    let Ok(r) = doc.resolve(pos) else { return false };
    let parent = r.parent();
    if !parent.is_textblock() || matches!(parent.ty().kind(), Kind::Title | Kind::CodeBlock) {
        return false;
    }
    let Some(last_ch) = r.text_before().and_then(|t| t.chars().next_back()) else { return false };
    if !(last_ch.is_whitespace() || matches!(last_ch, '-' | '*' | '_' | '~' | '`')) {
        return false;
    }
    let block_start = r.start(r.depth());
    let Some(before) = text_before_caret(parent, r.parent_offset) else { return false };
    if before.is_empty() {
        return false;
    }

    let step_start = tr.steps().len();
    let sel_before = tr.selection();

    // 1. Block input rules (match from start of textblock up to caret).
    if try_block_rules(tr, Pos::new(block_start), pos, &before) {
        record_undoable_rule(tr, step_start, sel_before);
        return true;
    }

    // 2. Inline mark rules (match suffix of text before caret; skipped inside `code` mark).
    if parent.ty().allows_marks() && !in_code_mark(&r, tr) && try_inline_mark_rules(tr, Pos::new(block_start), pos, &before) {
        record_undoable_rule(tr, step_start, sel_before);
        return true;
    }

    false
}

fn record_undoable_rule(tr: &mut Transaction, step_start: usize, sel_before: Selection) {
    let steps = tr.steps();
    let docs = tr.step_docs();
    if steps.len() <= step_start {
        return;
    }
    let inverted = steps[step_start..]
        .iter()
        .zip(&docs[step_start..])
        .rev()
        .map(|(s, d)| s.invert(d))
        .collect();
    tr.set_undoable_rule(UndoableRule { inverted, selection: sel_before });
}

/// Extracts plain text inside `parent` from offset `0` up to `parent_offset`, returning `None` if an
/// inline non-text node (atom/hardBreak) appears in that prefix (no input rule spans atoms).
fn text_before_caret<'a>(parent: &'a Node, parent_offset: u32) -> Option<Cow<'a, str>> {
    if parent_offset == 0 {
        return Some(Cow::Borrowed(""));
    }
    if let Some(first) = parent.first_child() {
        let t = first.text()?;
        let need = parent_offset as usize;
        if need <= t.len() {
            return t.is_char_boundary(need).then(|| Cow::Borrowed(&t[..need]));
        }
    }
    let mut out = String::with_capacity(parent_offset as usize);
    let mut rem = parent_offset;
    for child in parent.children() {
        if rem == 0 {
            break;
        }
        let t = child.text()?;
        let take = (rem as usize).min(t.len());
        if !t.is_char_boundary(take) {
            return None;
        }
        out.push_str(&t[..take]);
        rem -= take as u32;
    }
    Some(Cow::Owned(out))
}

fn in_code_mark(r: &crate::pos::ResolvedPos, tr: &Transaction) -> bool {
    let marks = tr.stored_marks().unwrap_or_else(|| r.marks());
    let has = marks.iter().any(|m| matches!(m, Mark::Code));
    has
}

fn is_rule_space(c: char) -> bool {
    c == ' ' || c == '\u{00A0}'
}

// ----- block rules -----

fn try_block_rules(tr: &mut Transaction, block_start: Pos, caret: Pos, before: &str) -> bool {
    // Headings: `# `..`#### `
    if let Some(level) = match_heading(before) {
        if let Some(l) = HeadingLevel::new(level) {
            return apply_textblock_type_rule(tr, block_start, caret, &NodeType::Heading(l));
        }
    }

    // Code fence: ```[lang] + space/newline or ~~~[lang] + space/newline
    if let Some(lang) = match_code_fence(before) {
        let ty = NodeType::CodeBlock { language: lang.map(Arc::from) };
        return apply_textblock_type_rule(tr, block_start, caret, &ty);
    }

    // Horizontal rule: `---`, `—-`, `___ `, `*** `
    if match_horizontal_rule(before) {
        return apply_horizontal_rule(tr, block_start, caret);
    }

    // Blockquote: `^\s*>\s$`
    if match_blockquote(before) {
        return apply_wrapping_rule(tr, block_start, caret, &NodeType::Blockquote, None);
    }

    // Bullet list: `^\s*([-+*])\s$`
    if match_bullet_list(before) {
        return apply_list_wrapping_rule(tr, block_start, caret, &NodeType::BulletList, None);
    }

    // Ordered list: `^(\d+)\.\s$`
    if let Some(start) = match_ordered_list(before) {
        let ty = NodeType::OrderedList { start, kind: None };
        return apply_list_wrapping_rule(tr, block_start, caret, &ty, Some(start));
    }

    false
}

fn match_heading(s: &str) -> Option<u8> {
    let mut chars = s.chars();
    let mut hashes = 0u8;
    for c in chars.by_ref() {
        if c == '#' {
            hashes += 1;
        } else if is_rule_space(c) && (1..=4).contains(&hashes) && chars.next().is_none() {
            return Some(hashes);
        } else {
            return None;
        }
    }
    None
}

fn match_code_fence_without_trailing(s: &str) -> Option<Option<String>> {
    let rest = s.strip_prefix("```").or_else(|| s.strip_prefix("~~~"))?;
    if rest.is_empty() {
        return Some(None);
    }
    if rest.chars().all(|c| c.is_ascii_lowercase()) {
        Some(Some(rest.to_string()))
    } else {
        None
    }
}

fn match_code_fence(s: &str) -> Option<Option<String>> {
    let last = s.chars().next_back()?;
    if !last.is_whitespace() {
        return None;
    }
    let body = &s[..s.len() - last.len_utf8()];
    match_code_fence_without_trailing(body)
}

fn match_horizontal_rule(s: &str) -> bool {
    s == "---" || s == "\u{2014}-" || s == "___ " || s == "*** " || s == "___\u{00A0}" || s == "***\u{00A0}"
}

fn match_blockquote(s: &str) -> bool {
    let trimmed = s.trim_start_matches(char::is_whitespace);
    let Some(after) = trimmed.strip_prefix('>') else { return false };
    let mut chars = after.chars();
    matches!(chars.next(), Some(c) if is_rule_space(c)) && chars.next().is_none()
}

fn match_bullet_list(s: &str) -> bool {
    let trimmed = s.trim_start_matches(char::is_whitespace);
    let mut chars = trimmed.chars();
    matches!(chars.next(), Some('-' | '+' | '*'))
        && matches!(chars.next(), Some(c) if is_rule_space(c))
        && chars.next().is_none()
}

fn match_ordered_list(s: &str) -> Option<u32> {
    let last = s.chars().next_back()?;
    if !is_rule_space(last) {
        return None;
    }
    let without_space = &s[..s.len() - last.len_utf8()];
    let digits = without_space.strip_suffix('.')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok().filter(|&n| n >= 1)
}

fn apply_textblock_type_rule(tr: &mut Transaction, from: Pos, to: Pos, ty: &NodeType) -> bool {
    let Ok(r) = tr.doc().resolve(from) else { return false };
    if r.depth() == 0 {
        return false;
    }
    let parent_idx = r.index(r.depth() - 1);
    if !r.node(r.depth() - 1).can_replace_with(parent_idx, parent_idx + 1, ty, None) {
        return false;
    }
    let block_pos = Pos::new(r.before(r.depth()));
    if tr.delete(from, to).is_err() {
        return false;
    }
    if tr.set_block_type(from, from, ty).is_err() {
        // Fallback: set_node_markup directly on the block position.
        if tr.set_node_markup(block_pos, Some(ty.clone()), None).is_err() {
            return false;
        }
    }
    tr.set_selection(Selection::cursor(from));
    true
}

fn apply_wrapping_rule(
    tr: &mut Transaction,
    from: Pos,
    to: Pos,
    wrapper: &NodeType,
    _join_ordered_start: Option<u32>,
) -> bool {
    let mut probe = tr.clone();
    if probe.delete(from, to).is_err() {
        return false;
    }
    if !pm::wrap_in(&mut probe, wrapper) {
        return false;
    }
    *tr = probe;
    true
}

fn apply_list_wrapping_rule(
    tr: &mut Transaction,
    from: Pos,
    to: Pos,
    list_ty: &NodeType,
    join_ordered_start: Option<u32>,
) -> bool {
    let mut probe = tr.clone();
    if probe.delete(from, to).is_err() {
        return false;
    }
    if !pm::wrap_in_list(&mut probe, list_ty, true) {
        return false;
    }
    // For ordered lists: join with a preceding orderedList if `node.childCount + node.start == match_start`.
    if let Some(expected_next) = join_ordered_start {
        if let Ok(r) = probe.doc().resolve(probe.selection().from(probe.doc())) {
            // Find the enclosing OrderedList depth.
            if let Some(list_depth) = (1..=r.depth()).rev().find(|&d| r.node(d).ty().kind() == Kind::OrderedList) {
                let list_pos = r.before(list_depth);
                if list_pos > 0 {
                    if let Ok(before_r) = probe.doc().resolve(Pos::new(list_pos)) {
                        if let Some(prev) = before_r.node_before() {
                            if let NodeType::OrderedList { start, kind } = prev.ty() {
                                let numeric = kind.as_deref().is_none_or(|k| k == "1");
                                if numeric && prev.child_count() as u32 + *start == expected_next && can_join(probe.doc(), Pos::new(list_pos)) {
                                    let _ = probe.join(Pos::new(list_pos), 1);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    *tr = probe;
    true
}

fn apply_horizontal_rule(tr: &mut Transaction, from: Pos, to: Pos) -> bool {
    let doc = tr.doc().clone();
    let Ok(r) = doc.resolve(from) else { return false };
    if r.depth() == 0 {
        return false;
    }
    let parent_idx = r.index(r.depth() - 1);
    if !r.node(r.depth() - 1).can_replace_with(parent_idx, parent_idx + 1, &NodeType::HorizontalRule, None) {
        return false;
    }
    let block_before = Pos::new(r.before(r.depth()));
    let block_after = Pos::new(r.after(r.depth()));
    let only_marker = r.parent().content_size() == to.get() - from.get();

    let mut probe = tr.clone();
    if only_marker {
        if probe.replace_with(block_before, block_after, vec![Node::leaf(NodeType::HorizontalRule)]).is_err() {
            return false;
        }
        let after_hr = Pos::new(block_before.get() + 1);
        // Place caret in the following textblock, or insert a paragraph if none follows.
        let needs_para = probe
            .doc()
            .resolve(after_hr)
            .ok()
            .and_then(|ar| ar.node_after().map(|n| !n.is_textblock()))
            .unwrap_or(true);
        if needs_para {
            let _ = probe.insert(after_hr, vec![Node::leaf(NodeType::Paragraph)]);
        }
        let sel = pm::near_sel(&probe, after_hr.get(), 1);
        probe.set_selection(sel);
    } else {
        // Text remains after the marker in the same block: delete marker, split/insert HR before it.
        if probe.delete(from, to).is_err() {
            return false;
        }
        if probe.insert(block_before, vec![Node::leaf(NodeType::HorizontalRule)]).is_err() {
            return false;
        }
        let mapped = probe.mapping().map(from, Assoc::After);
        probe.set_selection(Selection::cursor(mapped));
    }
    *tr = probe;
    true
}

// ----- inline mark rules -----

struct InlineMatch {
    /// Byte offset inside `before` where the opening delimiter starts.
    open_start: usize,
    /// Length of the opening/closing delimiter in bytes.
    delim_len: usize,
    mark: Mark,
}

fn try_inline_mark_rules(tr: &mut Transaction, block_start: Pos, caret: Pos, before: &str) -> bool {
    let m = match_delimited(before, "**", Mark::Bold)
        .or_else(|| match_delimited(before, "__", Mark::Bold))
        .or_else(|| match_delimited(before, "~~", Mark::Strike))
        .or_else(|| match_delimited(before, "*", Mark::Italic))
        .or_else(|| match_delimited(before, "_", Mark::Italic))
        .or_else(|| match_inline_code(before));
    let Some(m) = m else { return false };

    let open_from = Pos::new(block_start.get() + m.open_start as u32);
    let open_to = Pos::new(open_from.get() + m.delim_len as u32);
    let close_from = Pos::new(caret.get() - m.delim_len as u32);
    let close_to = caret;

    let mut probe = tr.clone();
    // Delete closing delimiter first so earlier positions stay stable, then opening delimiter.
    if probe.delete(close_from, close_to).is_err() {
        return false;
    }
    if probe.delete(open_from, open_to).is_err() {
        return false;
    }
    let mark_from = open_from;
    let mark_to = Pos::new(close_from.get() - m.delim_len as u32);
    if probe.add_mark(mark_from, mark_to, &m.mark).is_err() {
        return false;
    }
    probe.set_selection(Selection::cursor(mark_to));
    probe.remove_stored_mark_type(&m.mark);
    *tr = probe;
    true
}

/// Matches Tiptap's `(?:^|\s)(<delim>(?!\s+<delim>)([^<ch>]+)<delim>(?!\s+<delim>))$`.
fn match_delimited(before: &str, delim: &str, mark: Mark) -> Option<InlineMatch> {
    if !before.ends_with(delim) {
        return None;
    }
    let delim_ch = delim.chars().next()?;
    let without_close = &before[..before.len() - delim.len()];
    // Find the nearest preceding `delim` with no `delim_ch` inside the inner text.
    let mut inner_start = without_close.len();
    for (idx, ch) in without_close.char_indices().rev() {
        if ch == delim_ch {
            inner_start = idx + ch.len_utf8();
            break;
        }
        inner_start = idx;
    }
    let inner = &without_close[inner_start..];
    if inner.is_empty() {
        return None;
    }
    // Check that the opening delimiter sits right before `inner_start`.
    if inner_start < delim.len() {
        return None;
    }
    let open_start = inner_start - delim.len();
    if &without_close[open_start..inner_start] != delim {
        return None;
    }
    // Must be at start of block or preceded by whitespace.
    if open_start > 0 {
        let prev = without_close[..open_start].chars().next_back()?;
        if !prev.is_whitespace() {
            return None;
        }
    }
    // Inner text must not be purely whitespace (matches Tiptap's `(?!\s+<delim>)`).
    if inner.chars().all(char::is_whitespace) {
        return None;
    }
    Some(InlineMatch { open_start, delim_len: delim.len(), mark })
}

/// Matches Tiptap's inline code rule: `` `([^`]+)`(?!`)$ `` where char before opening `` ` `` is not `` ` ``.
fn match_inline_code(before: &str) -> Option<InlineMatch> {
    if !before.ends_with('`') {
        return None;
    }
    let without_close = &before[..before.len() - 1];
    let open_start = without_close.rfind('`')?;
    let inner = &without_close[open_start + 1..];
    if inner.is_empty() {
        return None;
    }
    if open_start > 0 && without_close.as_bytes()[open_start - 1] == b'`' {
        return None;
    }
    Some(InlineMatch { open_start, delim_len: 1, mark: Mark::Code })
}
