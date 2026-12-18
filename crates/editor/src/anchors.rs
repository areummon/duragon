//! Pure anchor placement, quote matching, and transaction mapping.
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
    pub context: Arc<str>,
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

/// The doc's textblocks joined by `"\n"`, mapping text bytes to `Pos`.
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
    let mut text = String::with_capacity(doc.content_size() as usize);
    let mut runs = Vec::with_capacity(doc.child_count());
    let mut first = true;
    let mut cur = 0u32;
    for child in doc.children() {
        collect_textblocks(child, cur, &mut first, &mut text, &mut runs);
        cur += child.size();
    }
    TextIndex { text, runs }
}

fn index_text_blocks(doc: &Node, range: std::ops::RangeInclusive<usize>) -> TextIndex {
    let start = *range.start();
    let end = (*range.end()).min(doc.child_count().saturating_sub(1));
    if start > end || doc.child_count() == 0 {
        return TextIndex::default();
    }
    let mut text = String::new();
    let mut runs = Vec::with_capacity(end - start + 1);
    let mut first = true;
    let mut cur = doc.content().offset_of(start);
    for child in &doc.children()[start..=end] {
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

/// Places `quote` inside the passage it was raised on. The `context` passage is found in the index (a whole
/// line first, else exact, else whitespace-normalized), then the quote is searched only within that
/// passage's bytes (exact, then whitespace-normalized). `None` when either is missing.
fn locate_in_context(index: &TextIndex, quote: &str, context: &str) -> Option<Range<Pos>> {
    if quote.is_empty() || context.is_empty() || context == quote {
        return None;
    }
    let text = &index.text;
    let whole_line = text.match_indices(context).find(|(at, _)| {
        let end = at + context.len();
        let line_start = text[..*at].rfind('\n').map_or(0, |n| n + 1);
        let line_end = text[end..].find('\n').map_or(text.len(), |n| end + n);
        text[line_start..*at].trim().is_empty() && text[end..line_end].trim().is_empty()
    });
    let (at, len) = match whole_line.or_else(|| text.match_indices(context).next()) {
        Some((at, _)) => (at, context.len()),
        None => normalized_span(text, context)?,
    };
    let span = &text[at..at + len];
    let (off, qlen) = match span.find(quote) {
        Some(i) => (i, quote.len()),
        None => normalized_span(span, quote)?,
    };
    range_from_bytes(index, at + off, qlen)
}

/// Byte span of the whitespace-normalized `needle` within `haystack`, in `haystack`'s own offsets.
fn normalized_span(haystack: &str, needle: &str) -> Option<(usize, usize)> {
    let nn = normalize_ws(needle);
    if nn.is_empty() {
        return None;
    }
    let norm = NormalizedIndex::build(&TextIndex { text: haystack.to_string(), runs: Vec::new() });
    let m = norm.norm_text.find(&nn)?;
    let s = *norm.orig_start.get(m)? as usize;
    let e = *norm.orig_end.get(m + nn.len() - 1)? as usize;
    Some((s, e - s))
}

struct NormalizedIndex {
    norm_text: String,
    orig_start: Vec<u32>,
    orig_end: Vec<u32>,
}

impl NormalizedIndex {
    fn build(index: &TextIndex) -> Self {
        let mut norm_text = String::with_capacity(index.text.len());
        let mut orig_start: Vec<u32> = Vec::with_capacity(index.text.len());
        let mut orig_end: Vec<u32> = Vec::with_capacity(index.text.len());
        let mut in_ws = false;
        for (idx, ch) in index.text.char_indices() {
            let idx32 = idx as u32;
            let len = ch.len_utf8();
            let end32 = (idx + len) as u32;
            if ch.is_whitespace() {
                if !in_ws && !norm_text.is_empty() {
                    norm_text.push(' ');
                    orig_start.push(idx32);
                    orig_end.push(end32);
                    in_ws = true;
                }
            } else {
                in_ws = false;
                norm_text.push(ch);
                for _ in 0..len {
                    orig_start.push(idx32);
                    orig_end.push(end32);
                }
            }
        }
        Self { norm_text, orig_start, orig_end }
    }

    fn locate(&self, index: &TextIndex, quote: &str) -> Option<Range<Pos>> {
        let norm_quote = normalize_ws(quote);
        if norm_quote.is_empty() {
            return None;
        }
        let match_at = self.norm_text.find(&norm_quote)?;
        let match_end = match_at + norm_quote.len();
        let raw_start = *self.orig_start.get(match_at)? as usize;
        let raw_end = *self.orig_end.get(match_end.checked_sub(1)?)? as usize;
        range_from_bytes(index, raw_start, raw_end.saturating_sub(raw_start))
    }
}

/// Whitespace-normalized fallback: collapses runs of whitespace to a single ASCII space and maps the
/// matched span back to the original document range.
pub fn locate_normalized(index: &TextIndex, quote: &str) -> Option<Range<Pos>> {
    if quote.trim().is_empty() {
        return None;
    }
    NormalizedIndex::build(index).locate(index, quote)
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

fn doc_text_equals(doc: &Node, from: Pos, to: Pos, quote: &str) -> bool {
    if from >= to || to.get() > doc.content_size() {
        return quote.is_empty();
    }
    let target = quote.as_bytes();
    let mut matched = 0usize;
    let mut ok = true;
    let mut separated = true;
    let mut visit = |node: &Node, pos: u32, _parent: Option<&Node>, _idx: usize| -> bool {
        if !ok {
            return false;
        }
        if let Some(t) = node.text() {
            let start = from.get().saturating_sub(pos) as usize;
            let end = (to.get() - pos).min(node.size()) as usize;
            if start < end && end <= t.len() && t.is_char_boundary(start) && t.is_char_boundary(end) {
                let slice = &t.as_bytes()[start..end];
                if matched + slice.len() > target.len() || &target[matched..matched + slice.len()] != slice {
                    ok = false;
                    return false;
                }
                matched += slice.len();
                separated = false;
            }
            return false;
        }
        if matches!(node.ty(), NodeType::NoteLink { .. }) {
            return false;
        }
        if node.is_textblock() && !separated && pos >= from.get() {
            if matched >= target.len() || target[matched] != b'\n' {
                ok = false;
                return false;
            }
            matched += 1;
            separated = true;
        }
        true
    };
    doc.content().nodes_between(from.get(), to.get(), &mut visit, 0, Some(doc));
    ok && matched == target.len()
}

struct MappedRange {
    from: Pos,
    to: Pos,
    untouched: bool,
}

fn map_anchor_range(mapping: &crate::mapping::Mapping, r: &Range<Pos>) -> MappedRange {
    if mapping.is_empty() {
        return MappedRange { from: r.start, to: r.end, untouched: true };
    }
    if mapping.has_mirrors() {
        let from = mapping.map(r.start, Assoc::After);
        let to = mapping.map(r.end, Assoc::Before);
        return MappedRange { from, to, untouched: false };
    }
    let mut cur_start = r.start;
    let mut cur_end = r.end;
    let mut touched = false;
    for sm in mapping.maps() {
        if !touched {
            sm.for_each(|old_start, old_end, _, _| {
                if old_end >= cur_start.get() && old_start <= cur_end.get() {
                    touched = true;
                }
            });
        }
        cur_start = sm.map(cur_start, Assoc::After);
        cur_end = sm.map(cur_end, Assoc::Before);
    }
    MappedRange { from: cur_start, to: cur_end, untouched: !touched }
}

/// Tracks placed document ranges for every open thread, mapping them through transactions and
/// re-placing any that were newly added or whose words were edited away.
#[derive(Clone, Debug, Default)]
pub struct Anchors {
    placed: HashMap<Arc<str>, Range<Pos>>,
    placed_quotes: HashMap<Arc<str>, Arc<str>>,
    last_known: HashMap<Arc<str>, Pos>,
    checked_unplaced: HashSet<(Arc<str>, Arc<str>)>,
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
        self.placed_quotes.clear();
        self.last_known.clear();
        self.checked_unplaced.clear();
    }

    /// Maps existing placements through `applied.mapping`, keeps each placement whose text still
    /// matches its quote, and re-places the rest against `applied.state.doc`.
    pub fn update(&mut self, requests: &[AnchorRequest], applied: &Applied) {
        if requests.is_empty() && self.placed.is_empty() && self.last_known.is_empty() && self.checked_unplaced.is_empty() {
            return;
        }
        if requests.is_empty() {
            self.clear();
            return;
        }
        let doc = &applied.state.doc;
        let doc_size = doc.content_size();
        let mut ranges: HashMap<Arc<str>, Range<Pos>> = HashMap::with_capacity(requests.len());
        let mut quotes: HashMap<Arc<str>, Arc<str>> = HashMap::with_capacity(requests.len());
        let mut needs_full: Vec<&AnchorRequest> = Vec::new();
        let mut previously_unplaced: Vec<&AnchorRequest> = Vec::new();

        for req in requests {
            if let Some(old_r) = self.placed.get(&req.thread) {
                let MappedRange { from, to, untouched } = map_anchor_range(&applied.mapping, old_r);
                self.last_known.insert(req.thread.clone(), from);
                if from < to && to.get() <= doc_size {
                    let quote_same = self.placed_quotes.get(&req.thread).is_some_and(|q| q == &req.quote);
                    let still_valid = if untouched && quote_same && (to.get() - from.get() == old_r.end.get() - old_r.start.get()) {
                        true
                    } else {
                        doc_text_equals(doc, from, to, &req.quote)
                    };
                    if still_valid {
                        ranges.insert(req.thread.clone(), from..to);
                        quotes.insert(req.thread.clone(), req.quote.clone());
                        continue;
                    }
                }
                needs_full.push(req);
            } else if self.checked_unplaced.contains(&(req.thread.clone(), req.quote.clone())) {
                previously_unplaced.push(req);
            } else {
                needs_full.push(req);
            }
        }

        if !needs_full.is_empty() {
            let index = index_text(doc);
            let mut norm_index: Option<NormalizedIndex> = None;
            let search_prev = applied.doc_changed && !previously_unplaced.is_empty();
            let iter = needs_full.into_iter().chain(if search_prev { previously_unplaced.into_iter() } else { Vec::new().into_iter() });
            self.search_requests(requests, iter, &index, &mut norm_index, &mut ranges, &mut quotes);
        } else if applied.doc_changed && !previously_unplaced.is_empty() {
            let maps = applied.mapping.maps();
            let mut min_pos = u32::MAX;
            let mut max_pos = 0u32;
            for (idx, sm) in maps.iter().enumerate() {
                sm.for_each(|_, _, ns, ne| {
                    let s = applied.mapping.map_from(idx + 1, Pos::new(ns), Assoc::Before).get();
                    let e = applied.mapping.map_from(idx + 1, Pos::new(ne), Assoc::After).get();
                    min_pos = min_pos.min(s);
                    max_pos = max_pos.max(e);
                });
            }
            if min_pos <= max_pos {
                let max_quote_bytes = previously_unplaced.iter().map(|r| r.quote.len()).max().unwrap_or(0);
                let pad = (max_quote_bytes as u32).saturating_mul(2).saturating_add(64);
                let win_lo = min_pos.saturating_sub(pad);
                let win_hi = max_pos.saturating_add(pad).min(doc_size);
                let total_blocks = doc.child_count();
                let (lo_blk, _) = doc.top_level_at(Pos::new(win_lo));
                let (hi_blk, _) = doc.top_level_at(Pos::new(win_hi));
                let index = if total_blocks == 0 || (hi_blk - lo_blk + 1) * 2 > total_blocks {
                    index_text(doc)
                } else {
                    index_text_blocks(doc, lo_blk..=hi_blk)
                };
                let mut norm_index: Option<NormalizedIndex> = None;
                self.search_requests(requests, previously_unplaced.into_iter(), &index, &mut norm_index, &mut ranges, &mut quotes);
            }
        }

        let live: HashSet<&Arc<str>> = requests.iter().map(|r| &r.thread).collect();
        self.last_known.retain(|k, _| live.contains(k));
        self.checked_unplaced.retain(|(id, q)| live.contains(id) && !ranges.contains_key(id) && requests.iter().any(|r| r.thread == *id && r.quote == *q));
        self.placed = ranges;
        self.placed_quotes = quotes;
    }

    /// Re-syncs anchor placements against `doc` when the thread list changed without a transaction.
    pub fn sync(&mut self, doc: &Node, requests: &[AnchorRequest]) {
        self.checked_unplaced.clear();
        if requests.is_empty() {
            self.clear();
            return;
        }
        let doc_size = doc.content_size();
        let mut ranges: HashMap<Arc<str>, Range<Pos>> = HashMap::with_capacity(requests.len());
        let mut quotes: HashMap<Arc<str>, Arc<str>> = HashMap::with_capacity(requests.len());
        let mut lost: Vec<&AnchorRequest> = Vec::new();

        for req in requests {
            if let Some(r) = self.placed.get(&req.thread) {
                if r.start < r.end && r.end.get() <= doc_size && doc_text_equals(doc, r.start, r.end, &req.quote) {
                    self.last_known.insert(req.thread.clone(), r.start);
                    ranges.insert(req.thread.clone(), r.clone());
                    quotes.insert(req.thread.clone(), req.quote.clone());
                    continue;
                }
            }
            lost.push(req);
        }

        if !lost.is_empty() {
            let index = index_text(doc);
            let mut norm_index: Option<NormalizedIndex> = None;
            self.search_requests(requests, lost.into_iter(), &index, &mut norm_index, &mut ranges, &mut quotes);
        }

        let live: HashSet<&Arc<str>> = requests.iter().map(|r| &r.thread).collect();
        self.last_known.retain(|k, _| live.contains(k));
        self.placed = ranges;
        self.placed_quotes = quotes;
    }

    fn search_requests<'a>(
        &mut self,
        requests: &[AnchorRequest],
        to_search: impl Iterator<Item = &'a AnchorRequest>,
        index: &TextIndex,
        norm_index: &mut Option<NormalizedIndex>,
        ranges: &mut HashMap<Arc<str>, Range<Pos>>,
        quotes: &mut HashMap<Arc<str>, Arc<str>>,
    ) {
        for req in to_search {
            let taken: HashSet<Pos> = requests
                .iter()
                .filter(|o| o.quote == req.quote)
                .filter_map(|o| ranges.get(&o.thread).map(|r| r.start))
                .collect();
            let preferred = self.last_known.get(&req.thread).copied();
            let in_context = if preferred.is_none() { locate_in_context(index, &req.quote, &req.context) } else { None };
            let found = in_context
                .or_else(|| locate_line(index, &req.quote, &taken))
                .or_else(|| locate_nearest(index, &req.quote, preferred))
                .or_else(|| {
                    if req.quote.trim().is_empty() {
                        return None;
                    }
                    let ni = norm_index.get_or_insert_with(|| NormalizedIndex::build(index));
                    ni.locate(index, &req.quote)
                });
            if let Some(r) = found {
                self.last_known.insert(req.thread.clone(), r.start);
                ranges.insert(req.thread.clone(), r);
                quotes.insert(req.thread.clone(), req.quote.clone());
                self.checked_unplaced.remove(&(req.thread.clone(), req.quote.clone()));
            } else {
                self.checked_unplaced.insert((req.thread.clone(), req.quote.clone()));
            }
        }
    }

    /// Sorted, deduplicated top-level block indices that hold at least one placed anchor.
    pub fn covered_top_level_blocks(&self, doc: &Node) -> Vec<usize> {
        let doc_size = doc.content_size();
        let mut blocks: Vec<usize> = self
            .placed
            .values()
            .filter(|r| r.start.get() <= doc_size)
            .map(|r| doc.content().find_index(r.start.get()).0)
            .collect();
        blocks.sort_unstable();
        blocks.dedup();
        blocks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse_doc;
    use crate::state::{EditorState, Selection};
    use crate::tx::Origin;
    use serde_json::json;

    #[test]
    fn previously_unplaced_anchor_is_found_via_local_window_when_typed() {
        let mut content = vec![json!({ "type": "title", "content": [{ "type": "text", "text": "Large" }] })];
        for i in 0..40 {
            content.push(json!({ "type": "paragraph", "content": [{ "type": "text", "text": format!("Paragraph number {i} with filler text") }] }));
        }
        let doc = parse_doc(&json!({ "type": "doc", "content": content }), "Large").unwrap();
        let state = EditorState::new(doc);
        let reqs = vec![
            AnchorRequest {
                thread: "t1".into(),
                quote: "Paragraph number 5".into(),
                context: "".into(),
                kind: AnchorKind::Question,
                status: AnchorStatus::Open,
            },
            AnchorRequest {
                thread: "t2".into(),
                quote: "needle-phrase".into(),
                context: "".into(),
                kind: AnchorKind::Question,
                status: AnchorStatus::Open,
            },
        ];
        let mut anchors = Anchors::new();
        anchors.sync(&state.doc, &reqs);
        assert!(anchors.range("t1").is_some());
        assert!(anchors.range("t2").is_none());

        let mut sel_tr = state.tr(Origin::Command, 1);
        sel_tr.set_selection(Selection::cursor(Pos::new(1)));
        let applied = state.apply(sel_tr);
        anchors.update(&reqs, &applied);
        assert!(anchors.range("t1").is_some());
        assert!(anchors.range("t2").is_none());

        let state = applied.state;
        let p30_start = state.doc.content().offset_of(31) + 1;
        let mut edit_tr = state.tr(Origin::Input, 2);
        edit_tr.insert_text("needle-phrase ", Some((Pos::new(p30_start), Pos::new(p30_start)))).unwrap();
        let applied2 = state.apply(edit_tr);
        anchors.update(&reqs, &applied2);
        let r1 = anchors.range("t1").expect("t1 still placed");
        let r2 = anchors.range("t2").expect("t2 found after typing");
        assert_eq!(doc_text_between(&applied2.state.doc, r1.start, r1.end), "Paragraph number 5");
        assert_eq!(doc_text_between(&applied2.state.doc, r2.start, r2.end), "needle-phrase");
        assert!(doc_text_equals(&applied2.state.doc, r2.start, r2.end, "needle-phrase"));
        assert!(!doc_text_equals(&applied2.state.doc, r2.start, r2.end, "needle-phras"));
    }

    fn monad_doc() -> Node {
        parse_doc(
            &json!({ "type": "doc", "content": [
                { "type": "title", "content": [{ "type": "text", "text": "T" }] },
                { "type": "paragraph", "content": [{ "type": "text", "text": "Hey Duragon, what is a monad?" }] },
                { "type": "paragraph", "content": [{ "type": "text", "text": "A monad wraps values in context" }] },
            ]}),
            "T",
        )
        .unwrap()
    }

    fn placed_start(context: &str) -> u32 {
        let doc = monad_doc();
        let reqs = vec![AnchorRequest {
            thread: "t".into(),
            quote: "monad".into(),
            context: context.into(),
            kind: AnchorKind::Question,
            status: AnchorStatus::Open,
        }];
        let mut anchors = Anchors::new();
        anchors.sync(&doc, &reqs);
        let r = anchors.range("t").expect("placed");
        assert_eq!(doc_text_between(&doc, r.start, r.end), "monad");
        r.start.get()
    }

    #[test]
    fn context_places_a_repeated_quote_in_its_own_passage() {
        let first = placed_start("");
        let second = placed_start("A monad wraps values in context");
        assert!(second > first);
        assert_eq!(placed_start("Hey Duragon, what is a monad?"), first);
    }

    #[test]
    fn missing_context_passage_falls_back_to_the_first_match() {
        assert_eq!(placed_start("a passage that was deleted"), placed_start(""));
    }
}
