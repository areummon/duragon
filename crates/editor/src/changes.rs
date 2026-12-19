//! Pure change watcher, mind-addressing detection, and reading-along reactions.
use std::collections::HashMap;

use crate::node::Node;
use crate::pos::Pos;
use crate::schema::NodeType;
use crate::state::EditorState;
use crate::text::{block_start, occurrence};

/// Debounce delay before reading along fires.
pub const PACE_REGULAR_MS: u64 = 900;
pub const PACE_SLOW_MS: u64 = 1800;

/// Minimum trimmed length for a normal reading-along target.
pub const MIN_TARGET: usize = 12;
/// Minimum trimmed length for a question/request reading-along target.
pub const MIN_REQUEST: usize = 6;

const REQUEST_PREFIXES: &[&str] = &[
    "draw",
    "sketch",
    "explain",
    "show",
    "tell",
    "describe",
    "compare",
    "list",
    "summarise",
    "summarize",
    "visualise",
    "visualize",
    "what",
    "why",
    "how",
    "who",
    "when",
    "where",
    "can",
    "could",
    "should",
    "is",
    "are",
    "do",
    "does",
];

/// Names that address the assistant in a line: the active mind's name, `"Duragon"`, and `"Riddled"`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MindNames {
    names: Vec<String>,
}

impl MindNames {
    pub fn new(riddler_name: &str) -> Self {
        let mut names = Vec::with_capacity(3);
        for candidate in [riddler_name, "Duragon", "Riddled"] {
            let trimmed = candidate.trim();
            if !trimmed.is_empty() && !names.iter().any(|n: &String| n.eq_ignore_ascii_case(trimmed)) {
                names.push(trimmed.to_string());
            }
        }
        Self { names }
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }
}

impl Default for MindNames {
    fn default() -> Self {
        Self::new("Duragon")
    }
}

/// Whether `line` addresses the mind:
/// - `^\s*(?:hey\s+)?<name>\s*[,:]` (case-insensitive), OR
/// - `^\s*@<name>(?:\s*[,:]|\s)` (case-insensitive `@<mind>` addressing).
pub fn is_addressed(line: &str, mind: &MindNames) -> bool {
    let trimmed = line.trim_start();
    if trimmed.is_empty() {
        return false;
    }

    // Check `@<name>` prefix.
    if let Some(after_at) = trimmed.strip_prefix('@') {
        for name in &mind.names {
            if let Some(rest) = strip_prefix_ignore_ascii_case(after_at, name) {
                let rest_ws = rest.trim_start();
                if rest.starts_with(char::is_whitespace) || rest_ws.starts_with(',') || rest_ws.starts_with(':') {
                    return true;
                }
            }
        }
        return false;
    }

    // Optional `hey ` prefix (case-insensitive, followed by at least one whitespace).
    let after_hey = if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "hey") {
        if rest.starts_with(char::is_whitespace) {
            rest.trim_start()
        } else {
            trimmed
        }
    } else {
        trimmed
    };

    for name in &mind.names {
        if let Some(rest) = strip_prefix_ignore_ascii_case(after_hey, name) {
            let rest = rest.trim_start();
            if rest.starts_with(',') || rest.starts_with(':') {
                return true;
            }
        }
    }
    false
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let p_len = prefix.len();
    if s.len() < p_len || !s.is_char_boundary(p_len) {
        return None;
    }
    s[..p_len].eq_ignore_ascii_case(prefix).then_some(&s[p_len..])
}

/// Whether `line` is a question or request: ends with `?` or starts with
/// one of the request verbs/interrogatives followed by a word boundary.
pub fn is_request(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.ends_with('?') {
        return true;
    }
    for prefix in REQUEST_PREFIXES {
        if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, prefix) {
            if rest.is_empty() || !rest.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
                return true;
            }
        }
    }
    false
}

/// `block_texts` with every image block blanked. An image reads as `[image: alt]` for AI consumers, but it is not
/// words the writer typed: the mind must neither read along with it nor treat it as a line addressed to it.
fn watch_texts(doc: &Node) -> Vec<String> {
    let mut texts = crate::text::block_texts(doc);
    for (t, b) in texts.iter_mut().zip(doc.children()) {
        if matches!(b.ty(), NodeType::Image { .. }) {
            t.clear();
        }
    }
    texts
}

/// Which blocks of `after` (by index, never the title at 0, never blank) hold text that is new since `before`.
pub fn changed_blocks(before: &[String], after: &[String]) -> Vec<usize> {
    let mut start = 0usize;
    while start < before.len() && start < after.len() && before[start] == after[start] {
        start += 1;
    }
    let mut end = 0usize;
    let room = before.len().min(after.len()) - start;
    while end < room && before[before.len() - 1 - end] == after[after.len() - 1 - end] {
        end += 1;
    }
    let mut left: HashMap<&str, usize> = HashMap::new();
    for t in &before[start..before.len() - end] {
        *left.entry(t.as_str()).or_insert(0) += 1;
    }
    let mut out = Vec::new();
    for (i, text) in after.iter().enumerate().take(after.len() - end).skip(start) {
        if let Some(n) = left.get_mut(text.as_str()) {
            if *n > 0 {
                *n -= 1;
                continue;
            }
        }
        if i > 0 && !text.trim().is_empty() {
            out.push(i);
        }
    }
    out
}

/// Which occurrence of its trimmed text the line in top-level block `i` is.
pub fn line_occurrence(texts: &[String], i: usize) -> usize {
    let Some(block) = texts.get(i) else {
        return 0;
    };
    let line = block.trim();
    if line.is_empty() {
        return 0;
    }
    let lead = block.find(line).unwrap_or(0);
    occurrence(texts, block_start(texts, i) + lead, line)
}

/// Which occurrence of `text` the selection starting at `from` is.
pub fn selection_occurrence(doc: &Node, from: Pos, text: &str) -> usize {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0;
    }
    let texts = watch_texts(doc);
    let Ok(resolved) = doc.resolve(from) else {
        return 0;
    };
    let top_idx = resolved.index(0);
    let into = if resolved.depth() > 0 {
        let block_content_start = Pos::new(resolved.start(1));
        crate::anchors::doc_text_between(doc, block_content_start, from).len()
    } else {
        0
    };
    let lead = text.len() - text.trim_start().len();
    occurrence(&texts, block_start(&texts, top_idx) + into + lead, trimmed)
}

/// What the mind should do in response to edits or settle.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Reaction {
    Read { target: String, nth: usize },
    Answer { line: String, nth: usize },
    CancelRead,
}

/// Tracks block-level baseline, answered addressed lines, and in-flight read-along target.
#[derive(Clone, Debug, Default)]
pub struct ChangeWatch {
    baseline: Vec<String>,
    answered: HashMap<String, usize>,
    read_target: Option<String>,
    caret_block: usize,
}

impl ChangeWatch {
    pub fn new(state: &EditorState) -> Self {
        let baseline = watch_texts(&state.doc);
        let caret_block = caret_top_level(state);
        Self { baseline, answered: HashMap::new(), read_target: None, caret_block }
    }

    pub fn read_target(&self) -> Option<&str> {
        self.read_target.as_deref()
    }

    pub fn clear_read_target(&mut self) {
        self.read_target = None;
    }

    /// Updates baseline & caret block after a quiet (non-typing) edit such as inserting the line after an answer.
    pub fn sync_baseline(&mut self, state: &EditorState) {
        self.baseline = watch_texts(&state.doc);
        self.caret_block = caret_top_level(state);
    }

    /// Runs on every typing edit:
    /// - Cancels an in-flight read if its target line was removed from the body.
    /// - If the caret moved from block `k` to `k + 1` (Enter) and block `k` addresses the mind,
    ///   emits `Reaction::Answer` immediately.
    pub fn on_edit(
        &mut self,
        state: &EditorState,
        mind: &MindNames,
        just_my_words: bool,
        existing_reply_counts: &HashMap<String, usize>,
    ) -> Vec<Reaction> {
        let mut reactions = Vec::new();
        let block = caret_top_level(state);
        let enter = block == self.caret_block + 1 && !just_my_words;

        if enter {
            let texts = watch_texts(&state.doc);
            let lines: Vec<&str> = texts.iter().map(|t| t.trim()).collect();
            let body = if lines.len() > 1 { &lines[1..] } else { &[] };

            if let Some(ref target) = self.read_target {
                if !body.contains(&target.as_str()) {
                    self.read_target = None;
                    reactions.push(Reaction::CancelRead);
                }
            }

            if self.caret_block > 0 {
                if let Some(&line) = lines.get(self.caret_block) {
                    if is_addressed(line, mind) {
                        let copies = copies_of(body, line);
                        if self.pending(line, copies) {
                            self.take(line);
                            let existing = existing_reply_counts.get(line).copied().unwrap_or(0);
                            if existing < copies {
                                reactions.push(Reaction::Answer {
                                    line: line.to_string(),
                                    nth: line_occurrence(&texts, self.caret_block),
                                });
                            }
                        }
                    }
                }
            }
        } else if let Some(ref target) = self.read_target {
            if !any_body_block_trimmed_equals(&state.doc, target) {
                self.read_target = None;
                reactions.push(Reaction::CancelRead);
            }
        }

        self.caret_block = block;
        reactions
    }

    /// Convenience matching `design.md` §3.2: checks whether moving into the next block after Enter
    /// should trigger an immediate `Reaction::Answer`.
    pub fn on_enter(&mut self, state: &EditorState, mind: &MindNames) -> Option<Reaction> {
        let empty = HashMap::new();
        self.on_edit(state, mind, false, &empty)
            .into_iter()
            .find(|r| matches!(r, Reaction::Answer { .. }))
    }

    /// Runs after the reading-pace settle delay (900ms regular / 1800ms slow).
    pub fn settle(
        &mut self,
        state: &EditorState,
        mind: &MindNames,
        reading: bool,
        just_my_words: bool,
        open_blocks: &[usize],
        existing_reply_counts: &HashMap<String, usize>,
    ) -> Vec<Reaction> {
        let texts = watch_texts(&state.doc);
        let changed = changed_blocks(&self.baseline, &texts);

        if just_my_words || changed.is_empty() {
            self.baseline = texts;
            return Vec::new();
        }

        let reactions = {
            let lines: Vec<&str> = texts.iter().map(|t| t.trim()).collect();
            let body = if lines.len() > 1 { &lines[1..] } else { &[] };
            self.prune(body);

            let mut reactions = Vec::new();
            for &i in &changed {
                let line = lines[i];
                if is_addressed(line, mind) {
                    let copies = copies_of(body, line);
                    if self.pending(line, copies) {
                        self.take(line);
                        let existing = existing_reply_counts.get(line).copied().unwrap_or(0);
                        if existing < copies {
                            reactions.push(Reaction::Answer { line: line.to_string(), nth: line_occurrence(&texts, i) });
                        }
                    }
                }
            }

            if reading {
                let candidate = changed.iter().rev().copied().find(|&i| {
                    let target = lines[i];
                    let min_len = if is_request(target) { MIN_REQUEST } else { MIN_TARGET };
                    !is_addressed(target, mind) && target.chars().count() >= min_len && !open_blocks.contains(&i)
                });
                if let Some(i) = candidate {
                    let target = lines[i];
                    self.read_target = Some(target.to_string());
                    reactions.push(Reaction::Read { target: target.to_string(), nth: line_occurrence(&texts, i) });
                }
            }
            reactions
        };

        self.baseline = texts;
        reactions
    }

    fn pending(&self, line: &str, copies: usize) -> bool {
        self.answered.get(line).copied().unwrap_or(0) < copies
    }

    fn take(&mut self, line: &str) {
        *self.answered.entry(line.to_string()).or_insert(0) += 1;
    }

    fn prune(&mut self, body: &[&str]) {
        self.answered.retain(|line, n| {
            let left = body.iter().filter(|&&l| l == line.as_str()).count();
            if left == 0 {
                false
            } else {
                if left < *n {
                    *n = left;
                }
                true
            }
        });
    }
}

fn any_body_block_trimmed_equals(doc: &Node, target: &str) -> bool {
    let children = doc.children();
    if children.len() <= 1 {
        return false;
    }
    let mut buf = String::new();
    for child in &children[1..] {
        buf.clear();
        let mut first = true;
        crate::text::append_block_text(child, &mut first, &mut buf);
        if buf.trim() == target {
            return true;
        }
    }
    false
}

fn copies_of(body: &[&str], line: &str) -> usize {
    body.iter().filter(|&&l| l == line).count().max(1)
}

fn caret_top_level(state: &EditorState) -> usize {
    let from = state.selection.from(&state.doc);
    if from.get() <= state.doc.content_size() {
        state.doc.content().find_index(from.get()).0
    } else {
        0
    }
}
