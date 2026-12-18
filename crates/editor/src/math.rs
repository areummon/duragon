//! Pandoc-style LaTeX math scanner for editor textblocks.
//!
//! Scans `$…$` and `\(…\)` (inline) as well as `$$…$$` and `\[…\]` (display).
//! Inline `$` opens only before a non-space and closes only after a non-space and before a non-digit,
//! so prices like `"$5 and $10"` remain text. `\$` is a literal dollar. Title, code blocks, inline
//! code marks, and inline atoms break or exclude formulas.
use std::collections::HashMap;
use std::sync::Arc;

use crate::node::{BlockKey, Node};
use crate::pos::Pos;
use crate::schema::{Mark, NodeType};

/// A detected LaTeX math span inside a textblock, with document positions.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MathRange {
    pub from: Pos,
    pub to: Pos,
    pub tex: Arc<str>,
    pub display: bool,
    pub whole_block: bool,
    /// Opening delimiter byte length (`1` for `$`, `2` for `$$`, `\(`, `\[`).
    pub open_len: u32,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RawMathRange {
    pub from: usize,
    pub to: usize,
    pub tex: String,
    pub display: bool,
    pub open_len: u32,
}

fn is_space(ch: Option<char>) -> bool {
    ch.is_some_and(char::is_whitespace)
}

fn is_ascii_digit(ch: Option<char>) -> bool {
    ch.is_some_and(|c| c.is_ascii_digit())
}

/// Byte index of the next `close` at or after `from` that is not escaped by `\`, or `None`.
fn closing(text: &str, close: &str, from: usize, stop_at_newline: bool) -> Option<usize> {
    let bytes = text.as_bytes();
    let close_bytes = close.as_bytes();
    let close_first = close_bytes[0];
    let mut i = from;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            if bytes[i..].starts_with(close_bytes) {
                return Some(i);
            }
            // Skip `\` and the following UTF-8 character.
            i += 1;
            if i < bytes.len() {
                if bytes[i] < 0x80 {
                    i += 1;
                } else if let Some(next_ch) = text[i..].chars().next() {
                    i += next_ch.len_utf8();
                }
            }
            continue;
        }
        if stop_at_newline && b == b'\n' {
            return None;
        }
        if b == close_first && bytes[i..].starts_with(close_bytes) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Scans a plain UTF-8 string for pandoc-style math spans.
pub fn find_math(text: &str) -> Vec<RawMathRange> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            let next = bytes.get(i + 1).copied();
            if next == Some(b'(') || next == Some(b'[') {
                let display = next == Some(b'[');
                let close = if display { "\\]" } else { "\\)" };
                if let Some(end) = closing(text, close, i + 2, !display) {
                    let tex = text[i + 2..end].trim();
                    if !tex.is_empty() {
                        out.push(RawMathRange {
                            from: i,
                            to: end + 2,
                            tex: tex.to_string(),
                            display,
                            open_len: 2,
                        });
                        i = end + 2;
                        continue;
                    }
                }
            }
            i += 1;
            if i < bytes.len() {
                if bytes[i] < 0x80 {
                    i += 1;
                } else if let Some(next_ch) = text[i..].chars().next() {
                    i += next_ch.len_utf8();
                }
            }
            continue;
        }
        if b != b'$' {
            i += 1;
            continue;
        }
        if bytes.get(i + 1) == Some(&b'$') {
            if let Some(end) = closing(text, "$$", i + 2, false) {
                let tex = text[i + 2..end].trim();
                if !tex.is_empty() {
                    out.push(RawMathRange {
                        from: i,
                        to: end + 2,
                        tex: tex.to_string(),
                        display: true,
                        open_len: 2,
                    });
                    i = end + 2;
                    continue;
                }
            }
            i += 2;
            continue;
        }
        if let Some(end) = closing(text, "$", i + 1, true) {
            let after_open = text[i + 1..].chars().next();
            let before_close = text[i + 1..end].chars().next_back();
            let after_close = text[end + 1..].chars().next();
            if end > i + 1 && !is_space(after_open) && !is_space(before_close) && !is_ascii_digit(after_close) {
                out.push(RawMathRange {
                    from: i,
                    to: end + 1,
                    tex: text[i + 1..end].to_string(),
                    display: false,
                    open_len: 1,
                });
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Sentinel byte used to break formulas across inline code marks and inline atoms while keeping
/// a 1:1 byte-to-`Pos` mapping inside the textblock.
const OPAQUE_BYTE: u8 = 0x00;

/// Scans one textblock for math ranges. `start` is the position of the block's content start
/// (relative to its top-level block, or absolute in the document).
pub fn scan_block(block: &Node, start: Pos) -> Vec<MathRange> {
    if !block.is_textblock() || matches!(block.ty(), NodeType::Title | NodeType::CodeBlock { .. }) {
        return Vec::new();
    }
    let has_delim = block.children().iter().any(|c| {
        c.is_text()
            && !c.marks().contains(&Mark::Code)
            && c.text().is_some_and(|t| t.as_bytes().iter().any(|&b| b == b'$' || b == b'\\'))
    });
    if !has_delim {
        return Vec::new();
    }
    let content_size = block.content_size() as usize;
    let mut buf = Vec::with_capacity(content_size);
    for child in block.children() {
        match child.ty() {
            NodeType::Text => {
                let t = child.text().unwrap_or("");
                if child.marks().contains(&Mark::Code) {
                    buf.resize(buf.len() + t.len(), OPAQUE_BYTE);
                } else {
                    buf.extend_from_slice(t.as_bytes());
                }
            }
            _ => {
                buf.resize(buf.len() + child.size() as usize, OPAQUE_BYTE);
            }
        }
    }
    let Ok(s) = std::str::from_utf8(&buf) else {
        return Vec::new();
    };
    find_math(s)
        .into_iter()
        .filter(|m| !s.as_bytes()[m.from..m.to].contains(&OPAQUE_BYTE))
        .map(|m| MathRange {
            from: Pos::new(start.get() + m.from as u32),
            to: Pos::new(start.get() + m.to as u32),
            tex: m.tex.into(),
            display: m.display,
            whole_block: m.display && m.from == 0 && m.to == content_size,
            open_len: m.open_len,
        })
        .collect()
}

/// Per-block scan cache keyed on block identity (`BlockKey` + `Node` pointer equality).
#[derive(Default)]
pub struct MathScanCache {
    by_block: HashMap<BlockKey, (Node, Vec<MathRange>)>,
}

impl MathScanCache {
    pub fn scan(&mut self, block: &Node, start: Pos) -> Vec<MathRange> {
        if let Some((cached_node, ranges)) = self.by_block.get(&block.key()) {
            if cached_node.ptr_eq(block) || cached_node == block {
                if start.get() == 0 {
                    return ranges.clone();
                }
                return ranges
                    .iter()
                    .map(|r| MathRange {
                        from: Pos::new(r.from.get() + start.get()),
                        to: Pos::new(r.to.get() + start.get()),
                        ..r.clone()
                    })
                    .collect();
            }
        }
        let rel = scan_block(block, Pos::new(0));
        self.by_block.insert(block.key(), (block.clone(), rel.clone()));
        if start.get() == 0 {
            rel
        } else {
            rel.into_iter()
                .map(|r| MathRange {
                    from: Pos::new(r.from.get() + start.get()),
                    to: Pos::new(r.to.get() + start.get()),
                    ..r
                })
                .collect()
        }
    }

    pub fn retain(&mut self, keep: impl Fn(BlockKey) -> bool) {
        self.by_block.retain(|k, _| keep(*k));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::MarkSet;

    fn para(children: Vec<Node>) -> Node {
        Node::branch(NodeType::Paragraph, children)
    }

    #[test]
    fn inline_and_display_math_cases() {
        let m = find_math("Energy is $E = mc^2$ here.");
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].tex, "E = mc^2");
        assert!(!m[0].display);
        assert_eq!(m[0].open_len, 1);

        let d = find_math("$$\\int_0^1 x^2 \\, dx = \\frac{1}{3}$$");
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].tex, "\\int_0^1 x^2 \\, dx = \\frac{1}{3}");
        assert!(d[0].display);
        assert_eq!(d[0].open_len, 2);
    }

    #[test]
    fn currency_and_escaped_dollars_stay_text() {
        assert!(find_math("Costs $5 and $10 today.").is_empty());
        assert!(find_math("Price is $5$0 weird.").is_empty());
        assert!(find_math("Literal \\$x\\$ here.").is_empty());
        assert!(find_math("Space $ x $ not math.").is_empty());
        assert!(find_math("Space $x $ not math.").is_empty());
        assert!(find_math("Space $ x$ not math.").is_empty());
    }

    #[test]
    fn paren_and_bracket_delimiters_and_multiline_display() {
        let m = find_math("Inline \\(a + b\\) and display \\[c +\nd\\]");
        assert_eq!(m.len(), 2);
        assert!(!m[0].display);
        assert_eq!(m[0].tex, "a + b");
        assert_eq!(m[0].open_len, 2);
        assert!(m[1].display);
        assert_eq!(m[1].tex, "c +\nd");
        assert_eq!(m[1].open_len, 2);

        // \(...\) cannot cross a newline.
        assert!(find_math("\\(a\nb\\)").is_empty());
        // $$...$$ CAN cross a newline.
        let multi = find_math("$$\nx^2 + y^2\n$$");
        assert_eq!(multi.len(), 1);
        assert!(multi[0].display);
        assert_eq!(multi[0].tex, "x^2 + y^2");
    }

    #[test]
    fn code_spans_title_code_blocks_and_atoms_exclude_math() {
        // Inline code breaks a formula.
        let p = para(vec![
            Node::new_text("See ", MarkSet::new()),
            Node::new_text("$x$", MarkSet::new().with(&Mark::Code)),
            Node::new_text(" and $y$", MarkSet::new()),
        ]);
        let ranges = scan_block(&p, Pos::new(10));
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0].tex.as_ref(), "y");
        // "See " (4) + "$x$" (3) + " and " (5) = 12 -> 10 + 12 = 22..25
        assert_eq!(ranges[0].from, Pos::new(22));
        assert_eq!(ranges[0].to, Pos::new(25));

        // Title and CodeBlock never scan math.
        let title = Node::branch(NodeType::Title, vec![Node::new_text("$E = mc^2$", MarkSet::new())]);
        assert!(scan_block(&title, Pos::new(1)).is_empty());
        let code = Node::branch(NodeType::CodeBlock { language: None }, vec![Node::new_text("$E = mc^2$", MarkSet::new())]);
        assert!(scan_block(&code, Pos::new(1)).is_empty());

        // Whole-block flag set only when display math spans the entire paragraph.
        let whole = para(vec![Node::new_text("$$a + b$$", MarkSet::new())]);
        let r = scan_block(&whole, Pos::new(1));
        assert_eq!(r.len(), 1);
        assert!(r[0].whole_block);
    }
}
