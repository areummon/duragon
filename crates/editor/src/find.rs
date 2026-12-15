//! Pure in-note search (`src/lib/editor/find.svelte.ts`, spec 7.8).
//!
//! Case-insensitive substring search over each textblock's contiguous text runs; inline leaf nodes
//! (`NoteLink`, `HardBreak`) split runs so a match never spans them.
use std::ops::Range;

use crate::node::Node;
use crate::pos::Pos;
use crate::state::EditorState;

/// Longest selection, in UTF-16 units as ProseMirror counts positions, that seeds the find query on open
/// (`find.svelte.ts:191`).
const MAX_SEED_LEN: usize = 120;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindState {
    pub open: bool,
    pub query: String,
    pub matches: Vec<Range<Pos>>,
    pub index: Option<usize>,
    pub last_query: String,
}

impl FindState {
    /// Opens the find bar. If closed with an empty query and the editor has a single-line
    /// non-empty selection of at most 120 characters, seeds the query from the selection.
    pub fn open(&mut self, state: &EditorState) {
        if !self.open && self.query.is_empty() {
            let sel = state.selection;
            if !sel.is_empty(&state.doc) {
                let from = sel.from(&state.doc);
                let to = sel.to(&state.doc);
                // A UTF-8 span can be up to four times its UTF-16 length, so this only skips the walk for huge selections.
                if to.get().saturating_sub(from.get()) as usize <= MAX_SEED_LEN * 4 {
                    let selected = text_between(&state.doc, from, to);
                    if !selected.is_empty() && !selected.contains('\n') && selected.encode_utf16().count() <= MAX_SEED_LEN {
                        self.query = selected.clone();
                        self.last_query = selected;
                    }
                }
            }
        }
        self.open = true;
        self.recompute_near_selection(state);
    }

    /// Opens the find bar with an explicit initial query (e.g. Vim `/` passes `""`).
    pub fn open_with_query(&mut self, query: &str, state: &EditorState) {
        self.query = query.to_string();
        if !query.is_empty() {
            self.last_query = self.query.clone();
        }
        self.open = true;
        self.recompute_near_selection(state);
    }

    /// Updates the query and recomputes matches, placing `index` at the first match at or after
    /// the current selection start.
    pub fn set_query(&mut self, query: &str, state: &EditorState) {
        self.query = query.to_string();
        if !query.is_empty() {
            self.last_query = self.query.clone();
        }
        self.recompute_near_selection(state);
    }

    /// Steps to the next (`forward == true`) or previous (`forward == false`) match with wrap-around.
    /// When `query` is empty, revives `last_query` (used by Vim `n`/`N`).
    pub fn step(&mut self, forward: bool, state: &EditorState) -> Option<Range<Pos>> {
        let reviving = self.query.is_empty();
        if reviving {
            if self.last_query.is_empty() {
                return None;
            }
            self.query = self.last_query.clone();
        }
        self.matches = compute_matches(&state.doc, &self.query);
        let len = self.matches.len();
        if len == 0 {
            self.index = None;
            return None;
        }
        let next = if reviving {
            initial_step_index(&self.matches, state.selection.from(&state.doc), forward)
        } else {
            let cur = self.index.unwrap_or(0).min(len - 1);
            if forward {
                (cur + 1) % len
            } else {
                (cur + len - 1) % len
            }
        };
        self.index = Some(next);
        self.matches.get(next).cloned()
    }

    /// Recomputes matches after a document change while keeping the current index clamped.
    pub fn remap(&mut self, state: &EditorState) {
        if self.query.is_empty() {
            self.matches.clear();
            self.index = None;
            return;
        }
        self.matches = compute_matches(&state.doc, &self.query);
        self.index = if self.matches.is_empty() {
            None
        } else {
            Some(self.index.unwrap_or(0).min(self.matches.len() - 1))
        };
    }

    /// Returns the currently highlighted match, if any.
    pub fn current(&self) -> Option<Range<Pos>> {
        self.index.and_then(|i| self.matches.get(i).cloned())
    }

    /// Clears active highlights while retaining `last_query` for Vim `n`/`N`.
    pub fn clear_highlights(&mut self) {
        if !self.query.is_empty() {
            self.last_query = self.query.clone();
        }
        self.query.clear();
        self.matches.clear();
        self.index = None;
    }

    /// Closes the find bar and clears active highlights, preserving `last_query`.
    pub fn close(&mut self) {
        self.clear_highlights();
        self.open = false;
    }

    /// Resets everything (on note switch).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn recompute_near_selection(&mut self, state: &EditorState) {
        self.matches = compute_matches(&state.doc, &self.query);
        self.index = if self.matches.is_empty() {
            None
        } else {
            let pos = state.selection.from(&state.doc);
            Some(self.matches.iter().position(|m| m.start >= pos).unwrap_or(0))
        };
    }
}

fn initial_step_index(matches: &[Range<Pos>], pos: Pos, forward: bool) -> usize {
    if forward {
        matches.iter().position(|m| m.start > pos).unwrap_or(0)
    } else {
        matches.iter().rposition(|m| m.start < pos).unwrap_or(matches.len() - 1)
    }
}

/// Extracts plain text between `from` and `to`, joining separate textblocks with `\n`.
fn text_between(doc: &Node, from: Pos, to: Pos) -> String {
    let mut out = String::new();
    let mut first_block = true;
    walk_textblocks(doc, 0, &mut |block, content_start| {
        let content_end = content_start + block.content_size();
        if content_end <= from.get() || content_start >= to.get() {
            return;
        }
        if !first_block {
            out.push('\n');
        }
        first_block = false;
        let mut cur = content_start;
        for child in block.children() {
            let next = cur + child.size();
            if next > from.get() && cur < to.get() {
                if let Some(t) = child.text() {
                    let s = from.get().saturating_sub(cur) as usize;
                    let e = (to.get().min(next) - cur) as usize;
                    if s < e && e <= t.len() && t.is_char_boundary(s) && t.is_char_boundary(e) {
                        out.push_str(&t[s..e]);
                    }
                } else if matches!(child.ty(), crate::schema::NodeType::HardBreak) {
                    out.push('\n');
                }
            }
            cur = next;
        }
    });
    out
}

fn walk_textblocks(node: &Node, origin: u32, f: &mut impl FnMut(&Node, u32)) {
    if node.is_textblock() {
        f(node, origin + 1);
        return;
    }
    let mut pos = if matches!(node.ty(), crate::schema::NodeType::Doc) { origin } else { origin + 1 };
    for child in node.children() {
        walk_textblocks(child, pos, f);
        pos += child.size();
    }
}

/// Finds all non-overlapping case-insensitive matches of `query` in `doc`.
pub fn compute_matches(doc: &Node, query: &str) -> Vec<Range<Pos>> {
    if query.is_empty() {
        return Vec::new();
    }
    let needle: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    walk_textblocks(doc, 0, &mut |block, content_start| {
        let mut run: Vec<(char, Pos, Pos)> = Vec::new();
        let mut cur = content_start;
        for child in block.children() {
            if let Some(text) = child.text() {
                for (bi, ch) in text.char_indices() {
                    let start = Pos::new(cur + bi as u32);
                    let end = Pos::new(cur + (bi + ch.len_utf8()) as u32);
                    for lc in ch.to_lowercase() {
                        run.push((lc, start, end));
                    }
                }
            } else {
                search_run(&run, &needle, &mut out);
                run.clear();
            }
            cur += child.size();
        }
        search_run(&run, &needle, &mut out);
    });
    out
}

fn search_run(run: &[(char, Pos, Pos)], needle: &[char], out: &mut Vec<Range<Pos>>) {
    let nlen = needle.len();
    if run.len() < nlen {
        return;
    }
    let mut i = 0;
    while i + nlen <= run.len() {
        if (0..nlen).all(|j| run[i + j].0 == needle[j]) {
            let from = run[i].1;
            let to = run[i + nlen - 1].2;
            if to > from {
                out.push(from..to);
            }
            i += nlen;
        } else {
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse_doc;
    use crate::state::Selection;
    use serde_json::json;

    fn sample_state(blocks: Vec<serde_json::Value>) -> EditorState {
        let mut content = vec![json!({ "type": "title", "content": [{ "type": "text", "text": "Hello World" }] })];
        content.extend(blocks);
        let doc = parse_doc(&json!({ "type": "doc", "content": content }), "Hello World").unwrap();
        EditorState::load(doc, Selection::cursor(Pos::new(1)))
    }

    #[test]
    fn case_insensitive_search_splits_across_inline_atoms() {
        let state = sample_state(vec![
            json!({
                "type": "paragraph",
                "content": [
                    { "type": "text", "text": "He" },
                    { "type": "noteLink", "attrs": { "id": "n1", "title": "Other" } },
                    { "type": "text", "text": "llo HELLO" }
                ]
            }),
        ]);
        // "Hello" in title (1) + "HELLO" after noteLink (1); "He" + noteLink + "llo" must NOT match.
        let matches = compute_matches(&state.doc, "hello");
        assert_eq!(matches.len(), 2);
    }

    #[test]
    fn open_seeds_from_single_line_selection_and_rejects_multiline_or_long() {
        let mut state = sample_state(vec![
            json!({ "type": "paragraph", "content": [{ "type": "text", "text": "alpha beta alpha" }] }),
        ]);
        // Select "alpha" in the first paragraph (title is size 13 -> content starts at 14).
        state.selection = Selection::new(Pos::new(14), Pos::new(19));
        let mut find = FindState::default();
        find.open(&state);
        assert!(find.open);
        assert_eq!(find.query, "alpha");
        assert_eq!(find.matches.len(), 2);
        assert_eq!(find.index, Some(0));

        // Multiline selection does not seed.
        state.selection = Selection::new(Pos::new(1), Pos::new(19));
        let mut find2 = FindState::default();
        find2.open(&state);
        assert_eq!(find2.query, "");
        assert!(find2.matches.is_empty());
    }

    #[test]
    fn step_wraps_forward_and_backward_and_revives_last_query() {
        let state = sample_state(vec![
            json!({ "type": "paragraph", "content": [{ "type": "text", "text": "cat dog cat bird cat" }] }),
        ]);
        let mut find = FindState::default();
        find.open(&state);
        find.set_query("cat", &state);
        assert_eq!(find.matches.len(), 3);
        assert_eq!(find.index, Some(0));

        find.step(true, &state);
        assert_eq!(find.index, Some(1));
        find.step(true, &state);
        assert_eq!(find.index, Some(2));
        find.step(true, &state);
        assert_eq!(find.index, Some(0), "wraps forward to 0");

        find.step(false, &state);
        assert_eq!(find.index, Some(2), "wraps backward to last");

        // Close preserves last_query so step() revives it.
        find.close();
        assert!(!find.open);
        assert_eq!(find.query, "");
        assert_eq!(find.last_query, "cat");
        let revived = find.step(true, &state);
        assert!(revived.is_some());
        assert_eq!(find.query, "cat");
    }
}

#[cfg(test)]
mod seed_tests {
    use super::*;
    use crate::json::parse_doc;
    use crate::state::Selection;
    use serde_json::json;

    fn state_with(text: &str) -> EditorState {
        let doc = parse_doc(
            &json!({ "type": "doc", "content": [
                { "type": "title", "content": [{ "type": "text", "text": "T" }] },
                { "type": "paragraph", "content": [{ "type": "text", "text": text }] }
            ] }),
            "T",
        )
        .unwrap();
        EditorState::load(doc, Selection::cursor(Pos::new(1)))
    }

    fn seed(chars: usize) -> String {
        let text = "字".repeat(chars);
        let mut state = state_with(&text);
        let start = state.doc.first_child().map_or(0, crate::node::Node::size) + 1;
        state.selection = Selection::new(Pos::new(start), Pos::new(start + text.len() as u32));
        let mut find = FindState::default();
        find.open(&state);
        find.query
    }

    #[test]
    fn seed_limit_counts_characters_not_bytes() {
        assert_eq!(seed(100).chars().count(), 100, "300 bytes of CJK is still 100 characters");
        assert_eq!(seed(120).chars().count(), 120);
        assert!(seed(121).is_empty(), "past 120 characters does not seed");
    }
}
