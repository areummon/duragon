//! Pure anchor placement, quote matching, and transaction mapping (`src/lib/editor/quote.ts` & `anchors.ts`).
//!
//! An anchor stays on the exact words it was placed on through edits via `Mapping`. When a thread is new
//! or its words were edited away, it is re-placed by text: whole-line match not already held by another
//! thread with the same quote (falling back to the last whole-line copy), then exact substring match
//! (disambiguated by nearest previous offset when available), then whitespace-normalized match.
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use crate::mapping::Assoc;
use crate::node::Node;
use crate::pos::Pos;
use crate::schema::NodeType;
use crate::state::Applied;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AnchorKind {
    Question,
    Reply,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AnchorStatus {
    Open,
    Resolved,
    Dismissed,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AnchorRequest {
    pub thread: Arc<str>,
    pub quote: Arc<str>,
    pub kind: AnchorKind,
    pub status: AnchorStatus,
}

/// One text node inside `TextIndex`: its byte offset in `text`, its document `Pos`, and byte length.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TextRun {
    pub at: usize,
    pub pos: u32,
    pub len: usize,
}

/// The doc's textblocks joined by `"\n"` (mirroring `quote.ts:indexText`), mapping text bytes to `Pos`.
#[derive(Clone, Debug, Default)]
pub struct TextIndex {
    pub text: String,
    pub runs: Vec<TextRun>,
}

fn collect_textblocks(node: &Node, base_pos: u32, first: &mut bool, text: &mut String, runs: &mut Vec<TextRun>) {
    if node.is_textblock() {
        if !*first {
            text.push('\n');
        }
        *first = false;
        let mut offset = 0u32;
        for child in node.children() {
            if let Some(t) = child.text() {
                if !t.is_empty() {
                    let at = text.len();
                    text.push_str(t);
                    runs.push(TextRun { at, pos: base_pos + 1 + offset, len: t.len() });
                }
            }
            offset += child.size();
        }
        return;
    }
    let mut cur = base_pos + 1;
    for child in node.children() {
        collect_textblocks(child, cur, first, text, runs);
        cur += child.size();
    }
}

/// Indexes every textblock in `doc`, joined by `"\n"`, recording each text node's document position.
pub fn index_text(doc: &Node) -> TextIndex {
    let mut text = String::new();
    let mut runs = Vec::new();
    let mut first = true;
    let mut cur = 0u32;
    for child in doc.children() {
        collect_textblocks(child, cur, &mut first, &mut text, &mut runs);
        cur += child.size();
    }
    TextIndex { text, runs }
}

/// The document position of byte `i` in `index.text`, or `None` for a block separator.
pub fn pos_of(index: &TextIndex, i: usize) -> Option<Pos> {
    let runs = &index.runs;
    if runs.is_empty() {
        return None;
    }
    let mut lo = 0usize;
    let mut hi = runs.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let r = runs[mid];
        if i < r.at {
            hi = mid;
        } else if i >= r.at + r.len {
            lo = mid + 1;
        } else {
            return Some(Pos::new(r.pos + (i - r.at) as u32));
        }
    }
    None
}

fn range_from_bytes(index: &TextIndex, at: usize, len: usize) -> Option<Range<Pos>> {
    if len == 0 {
        return None;
    }
    let from = pos_of(index, at)?;
    let last_pos = pos_of(index, at + len - 1)?;
    let to = Pos::new(last_pos.get() + 1);
    (to > from).then_some(from..to)
}

/// Where `quote` first occurs in `index` (exact match).
pub fn locate(index: &TextIndex, quote: &str) -> Option<Range<Pos>> {
    if quote.is_empty() {
        return None;
    }
    let at = index.text.find(quote)?;
    range_from_bytes(index, at, quote.len())
}

/// Exact occurrence of `quote` whose document start is closest to `preferred` (or first if `None`).
pub fn locate_nearest(index: &TextIndex, quote: &str, preferred: Option<Pos>) -> Option<Range<Pos>> {
    if quote.is_empty() {
        return None;
    }
    let Some(pref) = preferred else {
        return locate(index, quote);
    };
    let mut best: Option<(u32, Range<Pos>)> = None;
    let mut start = 0usize;
    while let Some(rel) = index.text[start..].find(quote) {
        let at = start + rel;
        if let Some(r) = range_from_bytes(index, at, quote.len()) {
            let dist = r.start.get().abs_diff(pref.get());
            if best.as_ref().is_none_or(|(d, _)| dist < *d) {
                best = Some((dist, r));
            }
        }
        start = at + index.text[at..].chars().next().map_or(1, char::len_utf8);
    }
    best.map(|(_, r)| r)
}

/// The first copy of `line` that fills a whole line (ignoring surrounding whitespace) and does not start
/// at a position in `taken`. When every whole-line copy is taken, returns the last whole-line copy.
pub fn locate_line(index: &TextIndex, line: &str, taken: &HashSet<Pos>) -> Option<Range<Pos>> {
    if line.is_empty() {
        return None;
    }
    let text = &index.text;
    let mut last: Option<Range<Pos>> = None;
    let mut search_from = 0usize;
    while let Some(rel) = text[search_from..].find(line) {
        let at = search_from + rel;
        let end = at + line.len();
        let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
        let line_end = text[end..].find('\n').map_or(text.len(), |n| end + n);
        if text[line_start..at].trim().is_empty() && text[end..line_end].trim().is_empty() {
            if let Some(r) = range_from_bytes(index, at, line.len()) {
                last = Some(r.clone());
                if !taken.contains(&r.start) {
                    return Some(r);
                }
            }
        }
        search_from = at + text[at..].chars().next().map_or(1, char::len_utf8);
    }
    last
}

/// Whitespace-normalized fallback: collapses runs of whitespace to a single ASCII space and maps the
/// matched span back to the original document range.
pub fn locate_normalized(index: &TextIndex, quote: &str) -> Option<Range<Pos>> {
    let norm_quote = normalize_ws(quote);
    if norm_quote.is_empty() {
        return None;
    }
    let mut norm_text = String::with_capacity(index.text.len());
    // `orig_offsets[i]` is the byte offset in `index.text` of the character starting at byte `i` of `norm_text`.
    let mut orig_start: Vec<usize> = Vec::with_capacity(index.text.len());
    let mut orig_end: Vec<usize> = Vec::with_capacity(index.text.len());
    let mut in_ws = false;
    for (idx, ch) in index.text.char_indices() {
        if ch.is_whitespace() {
            if !in_ws && !norm_text.is_empty() {
                norm_text.push(' ');
                orig_start.push(idx);
                orig_end.push(idx + ch.len_utf8());
                in_ws = true;
            }
        } else {
            in_ws = false;
            let len = ch.len_utf8();
            norm_text.push(ch);
            for _ in 0..len {
                orig_start.push(idx);
                orig_end.push(idx + len);
            }
        }
    }
    let match_at = norm_text.find(&norm_quote)?;
    let match_end = match_at + norm_quote.len();
    let raw_start = *orig_start.get(match_at)?;
    let raw_end = *orig_end.get(match_end.checked_sub(1)?)?;
    range_from_bytes(index, raw_start, raw_end.saturating_sub(raw_start))
}

fn normalize_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_ws = false;
    for ch in s.trim().chars() {
        if ch.is_whitespace() {
            if !in_ws {
                out.push(' ');
                in_ws = true;
            }
        } else {
            in_ws = false;
            out.push(ch);
        }
    }
    out
}

/// Finds `quote` in `doc` (exact match first, then whitespace-normalized fallback).
pub fn find_quote(doc: &Node, quote: &str) -> Option<Range<Pos>> {
    let index = index_text(doc);
    locate(&index, quote).or_else(|| locate_normalized(&index, quote))
}

/// Extracts text between `[from, to)` across textblocks, joining separate textblocks with `'\n'`,
/// matching ProseMirror's `doc.textBetween(from, to, '\n')`.
pub fn doc_text_between(doc: &Node, from: Pos, to: Pos) -> String {
    if from >= to || to.get() > doc.content_size() {
        return String::new();
    }
    let mut out = String::new();
    let mut separated = true;
    let mut visit = |node: &Node, pos: u32, _parent: Option<&Node>, _idx: usize| -> bool {
        if let Some(t) = node.text() {
            let start = from.get().saturating_sub(pos) as usize;
            let end = (to.get() - pos).min(node.size()) as usize;
            if start < end && end <= t.len() && t.is_char_boundary(start) && t.is_char_boundary(end) {
                out.push_str(&t[start..end]);
                separated = false;
            }
            return false;
        }
        if matches!(node.ty(), NodeType::NoteLink { .. }) {
            return false;
        }
        if node.is_textblock() && !separated && pos >= from.get() {
            out.push('\n');
            separated = true;
        }
        true
    };
    doc.content().nodes_between(from.get(), to.get(), &mut visit, 0, Some(doc));
    out
}

/// Tracks placed document ranges for every open thread, mapping them through transactions and
/// re-placing any that were newly added or whose words were edited away.
#[derive(Clone, Debug, Default)]
pub struct Anchors {
    placed: HashMap<Arc<str>, Range<Pos>>,
    last_known: HashMap<Arc<str>, Pos>,
}

impl Anchors {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn range(&self, thread: &str) -> Option<Range<Pos>> {
        self.placed.get(thread).cloned()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Arc<str>, &Range<Pos>)> {
        self.placed.iter()
    }

    pub fn clear(&mut self) {
        self.placed.clear();
        self.last_known.clear();
    }

    /// Maps existing placements through `applied.mapping`, keeps each placement whose text still
    /// matches its quote, and re-places the rest against `applied.state.doc`.
    pub fn update(&mut self, requests: &[AnchorRequest], applied: &Applied) {
        let mut kept: HashMap<Arc<str>, Range<Pos>> = HashMap::with_capacity(self.placed.len());
        for (id, r) in &self.placed {
            let from = applied.mapping.map(r.start, Assoc::After);
            let to = applied.mapping.map(r.end, Assoc::Before);
            if from < to {
                kept.insert(id.clone(), from..to);
            }
            self.last_known.insert(id.clone(), from);
        }
        self.place_with_kept(&applied.state.doc, requests, &kept);
    }

    /// Re-syncs anchor placements against `doc` when the thread list changed without a transaction.
    pub fn sync(&mut self, doc: &Node, requests: &[AnchorRequest]) {
        let kept = self.placed.clone();
        self.place_with_kept(doc, requests, &kept);
    }

    fn place_with_kept(&mut self, doc: &Node, requests: &[AnchorRequest], kept: &HashMap<Arc<str>, Range<Pos>>) {
        let mut ranges: HashMap<Arc<str>, Range<Pos>> = HashMap::with_capacity(requests.len());
        let mut lost: Vec<&AnchorRequest> = Vec::new();
        let doc_size = doc.content_size();

        for req in requests {
            if let Some(r) = kept.get(&req.thread) {
                if r.start < r.end && r.end.get() <= doc_size && doc_text_between(doc, r.start, r.end) == req.quote.as_ref() {
                    self.last_known.insert(req.thread.clone(), r.start);
                    ranges.insert(req.thread.clone(), r.clone());
                    continue;
                }
            }
            lost.push(req);
        }

        if !lost.is_empty() {
            let index = index_text(doc);
            for req in lost {
                let taken: HashSet<Pos> = requests
                    .iter()
                    .filter(|o| o.quote == req.quote)
                    .filter_map(|o| ranges.get(&o.thread).map(|r| r.start))
                    .collect();
                let preferred = self.last_known.get(&req.thread).copied();
                let found = locate_line(&index, &req.quote, &taken)
                    .or_else(|| locate_nearest(&index, &req.quote, preferred))
                    .or_else(|| locate_normalized(&index, &req.quote));
                if let Some(r) = found {
                    self.last_known.insert(req.thread.clone(), r.start);
                    ranges.insert(req.thread.clone(), r);
                }
            }
        }

        // Retain `last_known` only for live requests so it doesn't grow unbounded.
        let live: HashSet<&Arc<str>> = requests.iter().map(|r| &r.thread).collect();
        self.last_known.retain(|k, _| live.contains(k));
        self.placed = ranges;
    }

    /// Sorted, deduplicated top-level block indices that hold at least one placed anchor.
    pub fn covered_top_level_blocks(&self, doc: &Node) -> Vec<usize> {
        let mut blocks: Vec<usize> = self
            .placed
            .values()
            .filter_map(|r| doc.resolve(r.start).ok().map(|res| res.index(0)))
            .collect();
        blocks.sort_unstable();
        blocks.dedup();
        blocks
    }
}
