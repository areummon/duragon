//! Pure in-note search.
//!
//! Case-insensitive substring search over each textblock's contiguous text runs; inline leaf nodes
//! (`NoteLink`, `HardBreak`) split runs so a match never spans them.
use std::ops::Range;

use crate::node::{DocToken, Node};
use crate::pos::Pos;
use crate::state::EditorState;

/// Longest selection, in UTF-16 units as ProseMirror counts positions, that seeds the find query on open.
const MAX_SEED_LEN: usize = 120;

#[derive(Clone, Debug, Default)]
pub struct FindState {
    pub open: bool,
    pub query: String,
    pub matches: Vec<Range<Pos>>,
    pub index: Option<usize>,
    pub last_query: String,
    cached_doc: Option<DocToken>,
    cached_query: String,
}

impl PartialEq for FindState {
    fn eq(&self, other: &Self) -> bool {
        self.open == other.open
            && self.query == other.query
            && self.matches == other.matches
            && self.index == other.index
            && self.last_query == other.last_query
    }
}

impl Eq for FindState {}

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
        self.ensure_matches(&state.doc);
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
            self.cached_doc = None;
            self.cached_query.clear();
            return;
        }
        self.ensure_matches(&state.doc);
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
        self.cached_doc = None;
        self.cached_query.clear();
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

    fn ensure_matches(&mut self, doc: &Node) {
        if self.cached_query == self.query && self.cached_doc.as_ref().is_some_and(|t| t.matches(doc)) {
            return;
        }
        self.matches = compute_matches(doc, &self.query);
        self.cached_doc = Some(doc.token());
        self.cached_query.clear();
        self.cached_query.push_str(&self.query);
    }

    fn recompute_near_selection(&mut self, state: &EditorState) {
        self.ensure_matches(&state.doc);
        self.index = if self.matches.is_empty() {
            None
        } else {
            let pos = state.selection.from(&state.doc);
            let idx = self.matches.partition_point(|m| m.start < pos);
            Some(if idx < self.matches.len() { idx } else { 0 })
        };
    }
}

fn initial_step_index(matches: &[Range<Pos>], pos: Pos, forward: bool) -> usize {
    if forward {
        let idx = matches.partition_point(|m| m.start <= pos);
        if idx < matches.len() { idx } else { 0 }
    } else {
        let idx = matches.partition_point(|m| m.start < pos);
        if idx > 0 { idx - 1 } else { matches.len() - 1 }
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
    let mut out = Vec::new();
    if query.is_ascii() {
        let needle_ascii: Vec<u8> = query.as_bytes().iter().map(u8::to_ascii_lowercase).collect();
        let mut needle_chars: Option<Vec<char>> = None;
        let mut ascii_buf: Vec<u8> = Vec::new();
        let mut run: Vec<(char, Pos, Pos)> = Vec::new();
        walk_textblocks(doc, 0, &mut |block, content_start| {
            let children = block.children();
            if children.len() == 1 {
                if let Some(text) = children[0].text() {
                    if text.is_ascii() {
                        search_ascii_bytes(text.as_bytes(), content_start, &needle_ascii, &mut out);
                        return;
                    }
                }
            }
            let mut cur = content_start;
            let mut run_start = content_start;
            let mut unicode_mode = false;
            ascii_buf.clear();
            run.clear();
            for child in children {
                if let Some(text) = child.text() {
                    if !unicode_mode && text.is_ascii() {
                        if ascii_buf.is_empty() {
                            run_start = cur;
                        }
                        ascii_buf.extend_from_slice(text.as_bytes());
                    } else {
                        if !unicode_mode {
                            unicode_mode = true;
                            for (bi, &b) in ascii_buf.iter().enumerate() {
                                let s = Pos::new(run_start + bi as u32);
                                run.push((b.to_ascii_lowercase() as char, s, Pos::new(s.get() + 1)));
                            }
                            ascii_buf.clear();
                        }
                        push_unicode_run(text, cur, &mut run);
                    }
                } else {
                    if unicode_mode {
                        let nc = needle_chars.get_or_insert_with(|| query.chars().flat_map(char::to_lowercase).collect());
                        search_run(&run, nc, &mut out);
                        run.clear();
                        unicode_mode = false;
                    } else if !ascii_buf.is_empty() {
                        search_ascii_bytes(&ascii_buf, run_start, &needle_ascii, &mut out);
                        ascii_buf.clear();
                    }
                }
                cur += child.size();
            }
            if unicode_mode {
                let nc = needle_chars.get_or_insert_with(|| query.chars().flat_map(char::to_lowercase).collect());
                search_run(&run, nc, &mut out);
                run.clear();
            } else if !ascii_buf.is_empty() {
                search_ascii_bytes(&ascii_buf, run_start, &needle_ascii, &mut out);
                ascii_buf.clear();
            }
        });
        return out;
    }

    let needle: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut run: Vec<(char, Pos, Pos)> = Vec::new();
    walk_textblocks(doc, 0, &mut |block, content_start| {
        run.clear();
        let mut cur = content_start;
        for child in block.children() {
            if let Some(text) = child.text() {
                push_unicode_run(text, cur, &mut run);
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

fn push_unicode_run(text: &str, cur: u32, run: &mut Vec<(char, Pos, Pos)>) {
    for (bi, ch) in text.char_indices() {
        let start = Pos::new(cur + bi as u32);
        let end = Pos::new(cur + (bi + ch.len_utf8()) as u32);
        for lc in ch.to_lowercase() {
            run.push((lc, start, end));
        }
    }
}

fn search_ascii_bytes(bytes: &[u8], base_pos: u32, needle: &[u8], out: &mut Vec<Range<Pos>>) {
    let nlen = needle.len();
    if bytes.len() < nlen {
        return;
    }
    let first = needle[0];
    let mut i = 0;
    while i + nlen <= bytes.len() {
        if bytes[i].to_ascii_lowercase() == first && (1..nlen).all(|j| bytes[i + j].to_ascii_lowercase() == needle[j]) {
            let from = Pos::new(base_pos + i as u32);
            let to = Pos::new(base_pos + (i + nlen) as u32);
            out.push(from..to);
            i += nlen;
        } else {
            i += 1;
        }
    }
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

    #[test]
    fn ascii_fast_path_and_unicode_fallback_match_identically() {
        let state = sample_state(vec![
            json!({
                "type": "paragraph",
                "content": [
                    { "type": "text", "text": "Alpha " },
                    { "type": "text", "text": "\u{212A}elvin", "marks": [{ "type": "bold" }] },
                    { "type": "text", "text": " alpha ALPHA" }
                ]
            }),
        ]);
        let m_k = compute_matches(&state.doc, "kelvin");
        assert_eq!(m_k.len(), 1);
        let m_a = compute_matches(&state.doc, "alpha");
        assert_eq!(m_a.len(), 3);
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
