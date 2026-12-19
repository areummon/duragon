//! Projection: a top-level block of the document becomes our own container tree plus the text leaves that gpui-base lays
//! out. The tree owns spacing, list markers, the quote rule, the rule and the code box. Leaves own only their text.
//!
//! A projected block is cached on its node, so a block an edit did not touch is not projected again. It is cached without
//! its place in the document: leaf maps are relative to the block and the view shifts them to where the block is now.
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use duragon_editor::math::{scan_block, MathRange};
use duragon_editor::{BlockKey, Mark, Node, NodeType, Pos, TextColor as DocColor};
use gpui_kit::base::text::editor_host::{BlockNode, InlineNode, Paragraph, TextMark};
use gpui_kit::base::text::MarkdownNode;
use gpui_kit::{Hsla, Rgba};

use super::leafmap::{LeafMap, LeafMapBuilder};
use super::math::{
    math_font_size, render_math, IndentInlineAtom, QMarkInlineAtom, RenderedMath, INDENT_NODE_NAME, MATH_NODE_NAME,
    QMARK_NODE_NAME,
};
use crate::theme::{TextColor, Theme};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextRole {
    Title,
    Paragraph,
    Heading(u8),
}

/// A rendered math atom inside a text leaf (relative to its top-level block).
#[derive(Clone, Debug)]
pub struct MathAtom {
    pub from: Pos,
    pub to: Pos,
    pub open_len: u32,
    pub tex: Arc<str>,
    pub display: bool,
    pub whole_block: bool,
}

/// Our layout of one block. Children are in document order.
#[derive(Clone)]
pub enum Container {
    Text { leaf: usize, role: TextRole },
    MathBlock { leaf: usize, from: Pos, open_len: u32, rendered: Arc<RenderedMath> },
    Code { leaf: usize, language: Option<Arc<str>>, rel_pos: u32 },
    Quote(Vec<Container>),
    List { start: Option<u32>, items: Vec<Vec<Container>> },
    Rule,
    /// A picture. `rel_pos` is the block's offset from the top-level block's start, so a click can select it.
    Image { id: Arc<str>, ext: Arc<str>, alt: Arc<str>, w: u32, h: u32, rel_pos: u32 },
    /// A stored node the schema does not know. It keeps its place and draws nothing.
    Unknown,
}

/// A line painted over or under the leaf's text from its geometry, which gpui-base has no style for.
#[derive(Clone, Debug)]
pub struct Underline {
    pub bytes: Range<usize>,
    pub color: Hsla,
    /// Distance from the baseline to the line's top, in pixels (`text-underline-offset`).
    pub offset: f32,
    /// `None` is the font's own (the text's underline).
    pub thickness: Option<f32>,
}

#[derive(Clone)]
pub struct Leaf {
    pub key: u64,
    pub text: Arc<str>,
    pub node: BlockNode,
    /// Relative to the top-level block; see `LeafMap::shifted`.
    pub map: LeafMap,
    /// Colours of ranges, in leaf bytes (`with_foreground_ranges`).
    pub foreground: Vec<(Range<usize>, Hsla)>,
    pub underlines: Vec<Underline>,
    /// The text's own font and size, for its baseline.
    pub font: &'static str,
    pub font_size: f32,
    pub role: TextRole,
    /// Rendered inline math atoms in this leaf (relative to top-level block).
    pub math_atoms: Vec<MathAtom>,
}

#[derive(Clone)]
pub struct Projected {
    pub tree: Container,
    pub leaves: Vec<Leaf>,
}

/// Returns a copy of `projected` with a zero-doc-width first-line indent atom (`INDENT_NODE_NAME`)
/// prepended to its top-level paragraph leaf, preserving all inline marks, math atoms, foreground
/// ranges, underlines, and `LeafMap` document-position mappings.
pub fn splice_indent(projected: &Projected, indent_px: f32) -> Projected {
    let Container::Text { leaf: leaf_idx, role: TextRole::Paragraph } = projected.tree else {
        return projected.clone();
    };
    let Some(orig_leaf) = projected.leaves.get(leaf_idx) else {
        return projected.clone();
    };
    if orig_leaf.text.is_empty() || indent_px <= 0.0 {
        return projected.clone();
    }

    let atom_len = '\u{FFFC}'.len_utf8();
    let mut out = projected.clone();
    let leaf = &mut out.leaves[leaf_idx];

    let mut para = Paragraph::default().with_leaf_key(leaf.key);
    para.push(InlineNode::custom(MarkdownNode::new(INDENT_NODE_NAME, IndentInlineAtom(indent_px))));
    if let BlockNode::Paragraph(existing) = &leaf.node {
        for child in existing.children() {
            para.push(child.clone());
        }
    }

    let mut new_text = String::with_capacity(atom_len + leaf.text.len());
    new_text.push('\u{FFFC}');
    new_text.push_str(&leaf.text);

    leaf.text = new_text.into();
    leaf.node = BlockNode::Paragraph(para);
    leaf.map = leaf.map.insert_opaque_zero(0, atom_len);
    for (range, _) in &mut leaf.foreground {
        range.start += atom_len;
        range.end += atom_len;
    }
    for u in &mut leaf.underlines {
        u.bytes.start += atom_len;
        u.bytes.end += atom_len;
    }
    out
}

/// Returns a copy of `projected` with any `Slot::Inline(pos)` `QMarkView` widgets spliced into
/// the matching paragraph leaves as zero-doc-width inline atoms (`QMARK_NODE_NAME`).
pub fn splice_inline_widgets(
    projected: &Projected,
    block_origin: Pos,
    widgets: &[(Pos, gpui_kit::AnyView)],
) -> Projected {
    let mut out = projected.clone();
    let atom_len = '\u{FFFC}'.len_utf8();

    for leaf in &mut out.leaves {
        let shifted_start = Pos::new(block_origin.get() + leaf.map.start().get());
        let shifted_end = Pos::new(block_origin.get() + leaf.map.end().get());
        let mut hits: Vec<(usize, gpui_kit::AnyView)> = widgets
            .iter()
            .filter(|(pos, _)| *pos >= shifted_start && *pos <= shifted_end)
            .map(|(pos, view)| {
                let rel_pos = Pos::new(pos.get() - block_origin.get());
                (leaf.map.to_byte(rel_pos), view.clone())
            })
            .collect();
        if hits.is_empty() {
            continue;
        }
        hits.sort_by_key(|(b, _)| *b);

        // Rebuild the paragraph's text and inline nodes with `\u{FFFC}` QMark atoms spliced in.
        let orig_text = leaf.text.clone();
        let mut new_text = String::with_capacity(orig_text.len() + hits.len() * atom_len);
        let mut para = Paragraph::default().with_leaf_key(leaf.key);
        let mut new_map = leaf.map.clone();
        let mut cursor = 0usize;
        let mut shift = 0usize;

        for (byte_at, view) in hits {
            let split = byte_at.min(orig_text.len());
            if split > cursor {
                let chunk = &orig_text[cursor..split];
                new_text.push_str(chunk);
                para.push(InlineNode::new(chunk.to_string()));
            }
            new_text.push('\u{FFFC}');
            para.push(InlineNode::custom(MarkdownNode::new(QMARK_NODE_NAME, QMarkInlineAtom(view))));
            new_map = new_map.insert_opaque_zero(split + shift, atom_len);
            shift += atom_len;
            cursor = split;
        }
        if cursor < orig_text.len() {
            let tail = &orig_text[cursor..];
            new_text.push_str(tail);
            para.push(InlineNode::new(tail.to_string()));
        }

        leaf.text = new_text.into();
        leaf.node = BlockNode::Paragraph(para);
        leaf.map = new_map;
    }

    out
}

/// What a projection depends on besides the node. Rebuilt when the theme or the note size changes.
#[derive(Clone)]
pub struct Style {
    pub theme: Arc<Theme>,
}

impl Style {
    pub fn size(&self) -> f32 {
        f32::from(self.theme.size.note)
    }
}

/// One run of a textblock's text and how it is marked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunStyle {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub underline: bool,
    pub code: bool,
    pub color: Option<DocColor>,
    pub link: bool,
}

#[derive(Clone, Debug)]
pub struct Run {
    pub bytes: Range<usize>,
    pub style: RunStyle,
}

/// A textblock as leaf text: the string, its runs and the map between its bytes and document positions.
pub struct Flat {
    pub text: String,
    pub runs: Vec<Run>,
    pub map: LeafMap,
}

/// Flattens a textblock. `start` is the position of its content start (relative to its top-level block).
pub fn flatten(block: &Node, start: Pos) -> Flat {
    let mut text = String::new();
    let mut runs: Vec<Run> = Vec::new();
    let mut map = LeafMapBuilder::new(start);
    let mut run = |text: &mut String, piece: &str, style: RunStyle| {
        let from = text.len();
        text.push_str(piece);
        if piece.is_empty() {
            return;
        }
        match runs.last_mut() {
            Some(last) if last.style == style && last.bytes.end == from => last.bytes.end = text.len(),
            _ => runs.push(Run { bytes: from..text.len(), style }),
        }
    };
    for child in block.children() {
        match child.ty() {
            NodeType::Text => {
                let piece = child.text().unwrap_or("");
                run(&mut text, piece, style_of(child));
                map.text(piece.len());
            }
            NodeType::HardBreak => {
                run(&mut text, "\n", RunStyle::default());
                map.text(1);
            }
            NodeType::NoteLink { title, .. } => {
                let display = if title.is_empty() { "Untitled" } else { title.as_ref() };
                run(&mut text, display, RunStyle { link: true, ..Default::default() });
                map.opaque(1, display.len());
            }
            _ => {
                run(&mut text, "\u{fffc}", RunStyle::default());
                map.opaque(child.size(), "\u{fffc}".len());
            }
        }
    }
    Flat { text, runs, map: map.finish() }
}

fn style_of(text: &Node) -> RunStyle {
    let mut s = RunStyle::default();
    for m in text.marks().iter() {
        match m {
            Mark::Bold => s.bold = true,
            Mark::Italic => s.italic = true,
            Mark::Strike => s.strike = true,
            Mark::Underline => s.underline = true,
            Mark::Code => s.code = true,
            Mark::TextColor(c) => s.color = Some(*c),
            Mark::Opaque(_) => {}
        }
    }
    s
}

pub fn text_color_of(c: DocColor) -> TextColor {
    match c {
        DocColor::Gray => TextColor::Gray,
        DocColor::Brown => TextColor::Brown,
        DocColor::Red => TextColor::Red,
        DocColor::Orange => TextColor::Orange,
        DocColor::Green => TextColor::Green,
        DocColor::Blue => TextColor::Blue,
        DocColor::Purple => TextColor::Purple,
    }
}

/// The colour a run is drawn in, when it is not the block's own: a colour mark, or a note link's ink.
fn run_color(style: &RunStyle, t: &Theme) -> Option<Hsla> {
    match (style.link, style.color) {
        (true, _) => Some(t.c.ink.into()),
        (_, Some(c)) => Some(t.c.text(text_color_of(c)).into()),
        _ => None,
    }
}

/// The lines a run asks for: its underline in the run's own colour, a note link's in `rule`.
fn underlines_of(flat: &Flat, t: &Theme, base: Hsla) -> Vec<Underline> {
    flat.runs
        .iter()
        .filter_map(|r| {
            if r.style.link {
                Some(Underline { bytes: r.bytes.clone(), color: t.c.rule.into(), offset: 3.0, thickness: Some(1.0) })
            } else if r.style.underline {
                Some(Underline { bytes: r.bytes.clone(), color: run_color(&r.style, t).unwrap_or(base), offset: 3.0, thickness: None })
            } else {
                None
            }
        })
        .collect()
}

fn foreground_of(flat: &Flat, t: &Theme, base: Hsla) -> Vec<(Range<usize>, Hsla)> {
    let ink: Hsla = t.c.ink.into();
    let mut out = Vec::new();
    if base != ink && !flat.text.is_empty() {
        out.push((0..flat.text.len(), base));
    }
    out.extend(flat.runs.iter().filter_map(|r| Some((r.bytes.clone(), run_color(&r.style, t)?))));
    out
}

fn paragraph_node(flat: &Flat, key: u64) -> BlockNode {
    let mut p = Paragraph::default().with_leaf_key(key);
    for r in &flat.runs {
        let m = TextMark {
            bold: r.style.bold,
            italic: r.style.italic,
            strikethrough: r.style.strike,
            code: r.style.code,
            ..Default::default()
        };
        let text = &flat.text[r.bytes.clone()];
        p.push(InlineNode::new(text.to_string()).marks(vec![(0..text.len(), m)]));
    }
    BlockNode::Paragraph(p)
}

/// The font size, weight and tracking (all in em of the size) a heading is set in (greene.sh).
pub fn heading_metrics(level: u8) -> (f32, f32, f32) {
    match level {
        1 => (1.25, 400.0, 0.15),
        2 => (1.25, 450.0, 0.125),
        3 => (1.0, 450.0, 0.0),
        _ => (1.0, 600.0, 0.0),
    }
}

pub const TITLE_SIZE: f32 = 44.0;

struct Projector<'a> {
    style: &'a Style,
    leaves: Vec<Leaf>,
    /// Selection endpoints `(anchor, head)` relative to the top-level block, or `None`.
    sel_rel: Option<(i64, i64)>,
}

fn sel_touches(sel_rel: Option<(i64, i64)>, from: u32, to: u32) -> bool {
    let Some((a, h)) = sel_rel else { return false };
    let (f, t) = (i64::from(from), i64::from(to));
    (a >= f && a <= t) || (h >= f && h <= t)
}

/// Computes a bitmask of which math ranges in `node` are touched by `sel_rel`, for cache keying.
fn math_touched_mask(node: &Node, rel: u32, sel_rel: Option<(i64, i64)>, bit: &mut u32, mask: &mut u64) {
    if node.is_textblock() {
        for m in scan_block(node, Pos::new(rel + 1)) {
            if sel_touches(sel_rel, m.from.get(), m.to.get()) {
                *mask |= 1u64.wrapping_shl(*bit & 63);
            }
            *bit += 1;
        }
        return;
    }
    let mut at = rel + 1;
    for c in node.children() {
        math_touched_mask(c, at, sel_rel, bit, mask);
        at += c.size();
    }
}

/// Builds a `Paragraph`, `Flat`, and `MathAtom` list for a textblock with one or more untouched
/// inline/display math ranges. Invalid LaTeX renders as red raw source text instead of panicking.
fn build_math_textblock(
    block: &Node,
    start: Pos,
    key: u64,
    ranges: &[MathRange],
    sel_rel: Option<(i64, i64)>,
    font_size: f32,
    ink: Rgba,
) -> (Flat, BlockNode, Vec<MathAtom>) {
    let mut text = String::new();
    let mut runs: Vec<Run> = Vec::new();
    let mut map = LeafMapBuilder::new(start);
    let mut p = Paragraph::default().with_leaf_key(key);
    let mut atoms = Vec::new();

    // Active (untouched) math ranges with relative offsets inside block content (0..content_size).
    let active: Vec<&MathRange> = ranges
        .iter()
        .filter(|m| !sel_touches(sel_rel, m.from.get(), m.to.get()))
        .collect();

    let push_text = |text: &mut String, runs: &mut Vec<Run>, p: &mut Paragraph, map: &mut LeafMapBuilder, piece: &str, style: RunStyle| {
        if piece.is_empty() {
            return;
        }
        let from = text.len();
        text.push_str(piece);
        match runs.last_mut() {
            Some(last) if last.style == style && last.bytes.end == from => last.bytes.end = text.len(),
            _ => runs.push(Run { bytes: from..text.len(), style: style.clone() }),
        }
        let m = TextMark {
            bold: style.bold,
            italic: style.italic,
            strikethrough: style.strike,
            code: style.code,
            ..Default::default()
        };
        p.push(InlineNode::new(piece.to_string()).marks(vec![(0..piece.len(), m)]));
        map.text(piece.len());
    };

    let msize = math_font_size(font_size);
    let mut cur_pos = start.get();
    let mut next_math = 0usize;

    for child in block.children() {
        let child_start = cur_pos;
        let child_end = child_start + child.size();
        match child.ty() {
            NodeType::Text => {
                let s = child.text().unwrap_or("");
                let st = style_of(child);
                let mut offset = 0usize;
                while offset < s.len() {
                    let abs = child_start + offset as u32;
                    // Advance next_math past any ranges that ended at or before abs.
                    while next_math < active.len() && active[next_math].to.get() <= abs {
                        next_math += 1;
                    }
                    if let Some(mr) = active.get(next_math) {
                        if mr.from.get() == abs {
                            // Emit math atom or red error fallback.
                            match render_math(&mr.tex, mr.display, msize, ink) {
                                Ok(rendered) => {
                                    let doc_len = mr.to.get() - mr.from.get();
                                    let from_b = text.len();
                                    text.push('\u{FFFC}');
                                    runs.push(Run { bytes: from_b..text.len(), style: RunStyle::default() });
                                    p.push(InlineNode::custom(MarkdownNode::new(MATH_NODE_NAME, rendered)));
                                    map.opaque(doc_len, '\u{FFFC}'.len_utf8());
                                    atoms.push(MathAtom {
                                        from: mr.from,
                                        to: mr.to,
                                        open_len: mr.open_len,
                                        tex: mr.tex.clone(),
                                        display: mr.display,
                                        whole_block: mr.whole_block,
                                    });
                                }
                                Err(_) => {
                                    let end_in_child = (mr.to.get().min(child_end) - child_start) as usize;
                                    let err_style = RunStyle { color: Some(DocColor::Red), ..st.clone() };
                                    push_text(&mut text, &mut runs, &mut p, &mut map, &s[offset..end_in_child], err_style);
                                }
                            }
                            let advance = (mr.to.get().min(child_end) - child_start) as usize;
                            offset = advance;
                            continue;
                        }
                        if mr.from.get() > abs && mr.from.get() < child_end {
                            let end_in_child = (mr.from.get() - child_start) as usize;
                            push_text(&mut text, &mut runs, &mut p, &mut map, &s[offset..end_in_child], st.clone());
                            offset = end_in_child;
                            continue;
                        }
                        if mr.from.get() < abs && mr.to.get() > abs {
                            // Continuation of a multi-node math span (already emitted at mr.from, or error).
                            let end_in_child = (mr.to.get().min(child_end) - child_start) as usize;
                            if atoms.last().is_none_or(|a| a.to != mr.to) {
                                let err_style = RunStyle { color: Some(DocColor::Red), ..st.clone() };
                                push_text(&mut text, &mut runs, &mut p, &mut map, &s[offset..end_in_child], err_style);
                            }
                            offset = end_in_child;
                            continue;
                        }
                    }
                    push_text(&mut text, &mut runs, &mut p, &mut map, &s[offset..], st.clone());
                    offset = s.len();
                }
            }
            NodeType::HardBreak => {
                // Skip if inside an already-emitted math atom.
                let inside = atoms.iter().any(|a| child_start >= a.from.get() && child_start < a.to.get());
                if !inside {
                    push_text(&mut text, &mut runs, &mut p, &mut map, "\n", RunStyle::default());
                }
            }
            NodeType::NoteLink { title, .. } => {
                let display = if title.is_empty() { "Untitled" } else { title.as_ref() };
                let from_b = text.len();
                text.push_str(display);
                runs.push(Run { bytes: from_b..text.len(), style: RunStyle { link: true, ..Default::default() } });
                p.push(InlineNode::new(display.to_string()));
                map.opaque(1, display.len());
            }
            _ => {
                let from_b = text.len();
                text.push('\u{FFFC}');
                runs.push(Run { bytes: from_b..text.len(), style: RunStyle::default() });
                p.push(InlineNode::new("\u{FFFC}".to_string()));
                map.opaque(child.size(), '\u{FFFC}'.len_utf8());
            }
        }
        cur_pos = child_end;
    }

    (Flat { text, runs, map: map.finish() }, BlockNode::Paragraph(p), atoms)
}

/// Expands tabs in a code block to the next even column (`tab-size: 2`), recording each tab as an
/// opaque `LeafMap` run (1 document byte -> 1 or 2 leaf spaces). Also returns `offset_map` indexed by
/// raw UTF-8 byte offset (`0..=raw.len()`) so syntax-highlight ranges remap into expanded leaf bytes.
pub fn expand_tabs(raw: &str, start: Pos) -> (String, LeafMap, Vec<usize>) {
    let mut out = String::with_capacity(raw.len());
    let mut map = LeafMapBuilder::new(start);
    let mut offset_map = vec![0usize; raw.len() + 1];
    let mut col = 0usize;
    let mut plain_bytes = 0usize;
    for (i, ch) in raw.char_indices() {
        offset_map[i] = out.len();
        match ch {
            '\t' => {
                if plain_bytes > 0 {
                    map.text(plain_bytes);
                    plain_bytes = 0;
                }
                let spaces = 2 - (col % 2);
                out.push_str(&"  "[..spaces]);
                map.opaque(1, spaces);
                col += spaces;
            }
            '\n' => {
                out.push('\n');
                plain_bytes += 1;
                col = 0;
            }
            _ => {
                out.push(ch);
                plain_bytes += ch.len_utf8();
                col += 1;
            }
        }
    }
    if plain_bytes > 0 {
        map.text(plain_bytes);
    }
    offset_map[raw.len()] = out.len();
    (out, map.finish(), offset_map)
}

impl Projector<'_> {
    fn textblock(&mut self, node: &Node, rel: u32, base: Hsla, ink: Rgba) -> Container {
        let t = &*self.style.theme;
        let size = self.style.size();
        let start = Pos::new(rel + 1);
        let key = node.key().get();
        let (role, font) = match node.ty() {
            NodeType::Title => (TextRole::Title, t.font.small_caps),
            NodeType::Heading(level) => {
                let l = level.get();
                let font = if l <= 2 { t.font.small_caps } else { t.font.serif };
                (TextRole::Heading(l), font)
            }
            _ => (TextRole::Paragraph, t.font.serif),
        };
        let font_size = match role {
            TextRole::Paragraph => size,
            TextRole::Title => TITLE_SIZE,
            TextRole::Heading(level) => heading_metrics(level).0 * size,
        };

        let math_ranges = scan_block(node, start);
        // Whole-block display math: render as centered MathBlock when selection does not touch it.
        if math_ranges.len() == 1 && math_ranges[0].whole_block && !sel_touches(self.sel_rel, math_ranges[0].from.get(), math_ranges[0].to.get()) {
            let mr = &math_ranges[0];
            if let Ok(rendered) = render_math(&mr.tex, true, math_font_size(font_size), ink) {
                let mut map = LeafMapBuilder::new(start);
                map.hidden(node.content_size());
                let leaf = self.leaves.len();
                self.leaves.push(Leaf {
                    key,
                    text: Arc::from(""),
                    node: BlockNode::Paragraph(Paragraph::default().with_leaf_key(key)),
                    map: map.finish(),
                    foreground: Vec::new(),
                    underlines: Vec::new(),
                    font,
                    font_size,
                    role,
                    math_atoms: vec![MathAtom {
                        from: mr.from,
                        to: mr.to,
                        open_len: mr.open_len,
                        tex: mr.tex.clone(),
                        display: true,
                        whole_block: true,
                    }],
                });
                return Container::MathBlock { leaf, from: mr.from, open_len: mr.open_len, rendered };
            }
        }

        let has_untouched_math = math_ranges.iter().any(|m| !sel_touches(self.sel_rel, m.from.get(), m.to.get()));
        let (flat, block_node, math_atoms) = if has_untouched_math {
            build_math_textblock(node, start, key, &math_ranges, self.sel_rel, font_size, ink)
        } else {
            let flat = flatten(node, start);
            let block_node = paragraph_node(&flat, key);
            (flat, block_node, Vec::new())
        };

        let foreground = foreground_of(&flat, t, base);
        let underlines = underlines_of(&flat, t, base);
        let leaf = self.leaves.len();
        self.leaves.push(Leaf {
            key,
            text: flat.text.into(),
            node: block_node,
            map: flat.map,
            foreground,
            underlines,
            font,
            font_size,
            role,
            math_atoms,
        });
        Container::Text { leaf, role }
    }

    fn code(&mut self, node: &Node, rel: u32, language: Option<Arc<str>>) -> Container {
        let t = &*self.style.theme;
        let raw: String = node.children().iter().filter_map(|c| c.text()).collect();
        let (code, map, offset_map) = expand_tabs(&raw, Pos::new(rel + 1));
        let key = node.key().get();
        let mut p = Paragraph::default().with_leaf_key(key);
        // One run per highlighted span, so a comment's italic reaches the text layout as a mark.
        let spans = super::code::highlight(language.as_deref(), &raw);
        let mut foreground = Vec::new();
        let mut at = 0;
        let push = |p: &mut Paragraph, range: Range<usize>, italic: bool| {
            if range.is_empty() {
                return;
            }
            let m = TextMark { italic, ..Default::default() };
            p.push(InlineNode::new(code[range.clone()].to_string()).marks(vec![(0..range.len(), m)]));
        };
        for (raw_range, role) in &spans {
            let range = offset_map[raw_range.start]..offset_map[raw_range.end];
            push(&mut p, at..range.start, false);
            push(&mut p, range.clone(), *role == super::code::Role::Comment);
            if let Some(c) = role.style(t).color {
                foreground.push((range.clone(), c));
            }
            at = range.end;
        }
        push(&mut p, at..code.len(), false);
        let leaf = self.leaves.len();
        let size = self.style.size() * 0.95;
        self.leaves.push(Leaf {
            key,
            text: code.as_str().into(),
            node: BlockNode::Paragraph(p),
            map,
            foreground,
            underlines: Vec::new(),
            font: t.font.mono,
            font_size: size,
            role: TextRole::Paragraph,
            math_atoms: Vec::new(),
        });
        Container::Code { leaf, language, rel_pos: rel }
    }

    fn block(&mut self, node: &Node, rel: u32, base: Hsla, ink: Rgba) -> Container {
        let t = &*self.style.theme;
        match node.ty() {
            NodeType::Title | NodeType::Paragraph | NodeType::Heading(_) => self.textblock(node, rel, base, ink),
            NodeType::CodeBlock { language } => self.code(node, rel, language.clone()),
            NodeType::HorizontalRule => Container::Rule,
            NodeType::Image { id, ext, alt, w, h } => Container::Image { id: id.clone(), ext: ext.clone(), alt: alt.clone(), w: *w, h: *h, rel_pos: rel },
            NodeType::Blockquote => Container::Quote(self.children(node, rel, t.c.graphite.into(), t.c.graphite)),
            NodeType::BulletList => Container::List { start: None, items: self.items(node, rel, base, ink) },
            NodeType::OrderedList { start, .. } => Container::List { start: Some(*start), items: self.items(node, rel, base, ink) },
            _ => Container::Unknown,
        }
    }

    fn children(&mut self, node: &Node, rel: u32, base: Hsla, ink: Rgba) -> Vec<Container> {
        let mut at = rel + 1;
        let mut out = Vec::new();
        for c in node.children() {
            out.push(self.block(c, at, base, ink));
            at += c.size();
        }
        out
    }

    fn items(&mut self, list: &Node, rel: u32, base: Hsla, ink: Rgba) -> Vec<Vec<Container>> {
        let mut at = rel + 1;
        let mut out = Vec::new();
        for item in list.children() {
            out.push(self.children(item, at, base, ink));
            at += item.size();
        }
        out
    }
}

/// Projects one top-level block. `rel` is 0: the block's own position is the origin.
pub fn project(block: &Node, style: &Style) -> Projected {
    project_with_selection(block, style, None)
}

/// Projects one top-level block with optional relative selection endpoints `(anchor, head)` for math preview.
pub fn project_with_selection(block: &Node, style: &Style, sel_rel: Option<(i64, i64)>) -> Projected {
    let ink = style.theme.c.ink;
    let base: Hsla = ink.into();
    let mut p = Projector { style, leaves: Vec::new(), sel_rel };
    let tree = p.block(block, 0, base, ink);
    Projected { tree, leaves: p.leaves }
}

/// Projected blocks by identity. A hit needs the same node, theme, and touched-math mask.
#[derive(Default)]
pub struct Projection {
    cache: HashMap<BlockKey, (Node, Arc<Theme>, u64, Rc<Projected>)>,
    /// How many blocks the last `get` calls projected, for tests.
    pub projected: usize,
}

impl Projection {
    pub fn get(&mut self, block: &Node, style: &Style) -> Rc<Projected> {
        self.get_with_selection(block, Pos::new(0), None, style)
    }

    pub fn get_with_selection(
        &mut self,
        block: &Node,
        origin: Pos,
        selection: Option<(Pos, Pos)>,
        style: &Style,
    ) -> Rc<Projected> {
        let sel_rel = selection.map(|(a, h)| (i64::from(a.get()) - i64::from(origin.get()), i64::from(h.get()) - i64::from(origin.get())));
        let (mut bit, mut mask) = (0u32, 0u64);
        if let Some((a, h)) = sel_rel {
            let limit = i64::from(block.size());
            if (0..=limit).contains(&a) || (0..=limit).contains(&h) {
                math_touched_mask(block, 0, sel_rel, &mut bit, &mut mask);
            }
        }
        if let Some((node, theme, cached_mask, p)) = self.cache.get(&block.key()) {
            if (node.ptr_eq(block) || node == block) && Arc::ptr_eq(theme, &style.theme) && *cached_mask == mask {
                return p.clone();
            }
        }
        self.projected += 1;
        let p = Rc::new(project_with_selection(block, style, sel_rel));
        self.cache.insert(block.key(), (block.clone(), style.theme.clone(), mask, p.clone()));
        p
    }

    /// Forgets the blocks no longer in the document, so the cache does not grow with every edit.
    pub fn len(&self) -> usize {
        self.cache.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }

    pub fn retain(&mut self, keep: impl Fn(BlockKey) -> bool) {
        self.cache.retain(|k, _| keep(*k));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use duragon_editor::{Assoc, HeadingLevel, MarkSet, Node, NodeType, Pos};

    fn test_theme() -> Arc<Theme> {
        Arc::new(Theme::resolve(&crate::theme::ThemeInputs::default(), false))
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    const ALPHABET: &[&str] = &["a", "b", " ", "z", "é", "日", "本", "😀", "ß", "\t"];

    fn words(rng: &mut Rng, max: usize) -> String {
        (0..rng.below(max + 1)).map(|_| ALPHABET[rng.below(ALPHABET.len())]).collect()
    }

    fn marks(rng: &mut Rng) -> MarkSet {
        let mut m = MarkSet::new();
        for mark in [Mark::Bold, Mark::Italic, Mark::Code, Mark::Strike, Mark::Underline, Mark::TextColor(DocColor::Red)] {
            if rng.below(4) == 0 {
                m = m.with(&mark);
            }
        }
        m
    }

    fn textblock(rng: &mut Rng, ty: NodeType) -> Node {
        let mut kids = Vec::new();
        for _ in 0..rng.below(6) {
            match rng.below(5) {
                0 => kids.push(Node::leaf(NodeType::HardBreak)),
                1 => kids.push(Node::leaf(NodeType::NoteLink { id: "n".into(), title: words(rng, 6).into() })),
                _ => kids.push(Node::new_text(&words(rng, 8), marks(rng))),
            }
        }
        let kids = kids.into_iter().filter(|k| !k.is_text() || k.size() > 0).collect();
        Node::branch(ty, kids)
    }

    fn block(rng: &mut Rng, depth: usize) -> Node {
        match rng.below(if depth > 2 { 3 } else { 6 }) {
            0 => textblock(rng, NodeType::Paragraph),
            1 => {
                let level = 1 + rng.below(4) as u8;
                textblock(rng, NodeType::Heading(HeadingLevel::new(level).unwrap()))
            }
            2 => Node::branch(NodeType::CodeBlock { language: Some("rust".into()) }, vec![Node::new_text(&words(rng, 12), MarkSet::new())].into_iter().filter(|t| t.size() > 0).collect()),
            3 => Node::branch(NodeType::Blockquote, (0..1 + rng.below(3)).map(|_| block(rng, depth + 1)).collect()),
            4 => Node::branch(
                NodeType::BulletList,
                (0..1 + rng.below(3)).map(|_| Node::branch(NodeType::ListItem, vec![textblock(rng, NodeType::Paragraph), block(rng, depth + 1)])).collect(),
            ),
            _ => Node::leaf(NodeType::HorizontalRule),
        }
    }

    fn random_doc(rng: &mut Rng) -> Node {
        let mut kids = vec![textblock(rng, NodeType::Title)];
        kids.extend((0..1 + rng.below(6)).map(|_| block(rng, 0)));
        Node::branch(NodeType::Doc, kids)
    }

    /// What the leaf byte of document offset `at` (counted from the content start) is, by walking the children.
    fn reference_byte(block: &Node, at: u32) -> usize {
        if matches!(block.ty(), NodeType::CodeBlock { .. }) {
            let raw: String = block.children().iter().filter_map(|c| c.text()).collect();
            let (mut d, mut b, mut col) = (0u32, 0usize, 0usize);
            for ch in raw.chars() {
                if at <= d {
                    break;
                }
                let dsz = ch.len_utf8() as u32;
                let bsz = match ch {
                    '\t' => {
                        let spaces = 2 - (col % 2);
                        col += spaces;
                        spaces
                    }
                    '\n' => {
                        col = 0;
                        1
                    }
                    _ => {
                        col += 1;
                        ch.len_utf8()
                    }
                };
                if at < d + dsz {
                    return b + (at - d) as usize;
                }
                d += dsz;
                b += bsz;
            }
            return b;
        }
        let (mut d, mut b) = (0u32, 0usize);
        for c in block.children() {
            let (dsz, bsz) = match c.ty() {
                NodeType::Text => (c.size(), c.size() as usize),
                NodeType::HardBreak => (1, 1),
                NodeType::NoteLink { title, .. } => (1, if title.is_empty() { "Untitled".len() } else { title.len() }),
                _ => (1, 3),
            };
            if at <= d {
                break;
            }
            if at < d + dsz {
                return b + (at - d) as usize;
            }
            d += dsz;
            b += bsz;
        }
        b
    }

    /// The expected rendered text of a textblock: core's block text with empty note links shown as
    /// `"Untitled"` and code block tabs expanded to tab-size 2.
    fn reference_text(block: &Node) -> String {
        if matches!(block.ty(), NodeType::CodeBlock { .. }) {
            let raw: String = block.children().iter().filter_map(|c| c.text()).collect();
            return expand_tabs(&raw, Pos::new(0)).0;
        }
        let mut out = String::new();
        for c in block.children() {
            match c.ty() {
                NodeType::Text => out.push_str(c.text().unwrap_or("")),
                NodeType::HardBreak => out.push('\n'),
                NodeType::NoteLink { title, .. } => out.push_str(if title.is_empty() { "Untitled" } else { title }),
                _ => out.push('\u{fffc}'),
            }
        }
        out
    }

    fn textblock_nodes(n: &Node, out: &mut Vec<Node>) {
        if n.ty().is_textblock() {
            out.push(n.clone());
        } else {
            n.children().iter().for_each(|c| textblock_nodes(c, out));
        }
    }

    #[test]
    fn leaf_maps_round_trip_bytes_and_positions_over_random_docs() {
        let style = Style { theme: test_theme() };
        let (mut leaves_seen, mut atoms_seen, mut multibyte_seen) = (0, 0, 0);
        for seed in 1..=300u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
            let doc = random_doc(&mut rng);
            let blocks = duragon_editor::text::textblocks(&doc);
            let mut origin = 0u32;
            let mut expected_texts = blocks.iter();
            for top in doc.children() {
                let projected = project(top, &style);
                let mut nodes = Vec::new();
                textblock_nodes(top, &mut nodes);
                assert_eq!(nodes.len(), projected.leaves.len(), "seed {seed}: one leaf per textblock");
                for (node, leaf) in nodes.iter().zip(&projected.leaves) {
                    let _ = expected_texts.next().expect("a block text");
                    assert_eq!(*leaf.text, reference_text(node), "seed {seed}: the leaf's text matches expected rendered text");
                    let map = leaf.map.shifted(Pos::new(origin));
                    let (s, e) = (map.start().get(), map.end().get());
                    assert_eq!(e - s, node.content_size(), "seed {seed}: the map spans the textblock");
                    assert_eq!(doc.resolve(map.start()).expect("start").parent().key(), node.key(), "seed {seed}: the map starts inside its textblock");
                    leaves_seen += 1;
                    atoms_seen += map.opaques().count();
                    multibyte_seen += leaf.text.chars().filter(|c| c.len_utf8() > 1).count();
                    let text = &*leaf.text;
                    for p in s..=e {
                        let at = p - s;
                        let byte = map.to_byte(Pos::new(p));
                        assert_eq!(byte, reference_byte(node, at), "seed {seed}: to_byte({at})");
                        if map.opaques().any(|(q, r)| r.is_empty() && (q.get() == p || q.get() + 1 == p)) {
                            continue;
                        }
                        let (lo, hi) = (map.to_pos(byte, Assoc::Before).get(), map.to_pos(byte, Assoc::After).get());
                        assert!(lo <= p && p <= hi, "seed {seed}: position {at} is among those that byte {byte} stands for ({lo}..{hi})");
                        if map.opaques().all(|(q, r)| !(r.start <= byte && byte <= r.end) || r.is_empty() || q.get() == p || q.get() + 1 == p) {
                            assert_eq!(lo, p, "seed {seed}: {at} survives bytes and back");
                        }
                    }
                    for byte in 0..=text.len() {
                        if !text.is_char_boundary(byte) {
                            continue;
                        }
                        for assoc in [Assoc::Before, Assoc::After] {
                            let p = map.to_pos(byte, assoc);
                            assert!(map.contains(p), "seed {seed}: byte {byte} lands in the textblock");
                            let back = map.to_byte(p);
                            let inside_opaque = map.opaques().find(|(_, r)| r.start < byte && byte < r.end);
                            match inside_opaque {
                                None => assert_eq!(back, byte, "seed {seed}: byte {byte} {assoc:?}"),
                                Some((_, r)) => assert!(back == r.start || back == r.end, "seed {seed}: a byte inside an atom snaps to its edge"),
                            }
                        }
                    }
                }
                origin += top.size();
            }
        }
        eprintln!("leaf map property: {leaves_seen} leaves, {atoms_seen} note links, {multibyte_seen} multibyte chars over 300 random docs");
        assert!(leaves_seen > 500 && atoms_seen > 100 && multibyte_seen > 500, "the generator covers what it claims");
    }

    #[test]
    fn hidden_and_opaque_runs_round_trip_against_a_naive_model() {
        use super::super::leafmap::LeafMapBuilder;
        for seed in 1..=400u64 {
            let mut rng = Rng(seed.wrapping_mul(0xD1B54A32D192ED03) | 1);
            let mut b = LeafMapBuilder::new(Pos::new(7));
            // Per document position: the leaf byte a caret there sits at.
            let mut byte_at: Vec<usize> = vec![0];
            let mut bytes = 0usize;
            for _ in 0..rng.below(10) {
                match rng.below(3) {
                    0 => {
                        let n = 1 + rng.below(5);
                        b.text(n);
                        for _ in 0..n {
                            bytes += 1;
                            byte_at.push(bytes);
                        }
                    }
                    1 => {
                        let n = rng.below(6);
                        b.opaque(1, n);
                        bytes += n;
                        byte_at.push(bytes);
                    }
                    _ => {
                        let n = 1 + rng.below(5);
                        b.hidden(n as u32);
                        for _ in 0..n {
                            byte_at.push(bytes);
                        }
                    }
                }
            }
            let map = b.finish();
            assert_eq!(map.byte_len(), bytes);
            for (at, want) in byte_at.iter().enumerate() {
                let p = Pos::new(7 + at as u32);
                assert_eq!(map.to_byte(p), *want, "seed {seed}: position {at}");
                let (lo, hi) = (map.to_pos(*want, Assoc::Before).get() - 7, map.to_pos(*want, Assoc::After).get() - 7);
                assert!(lo <= at as u32 && at as u32 <= hi, "seed {seed}: position {at} is among those byte {want} stands for");
            }
            for byte in 0..=bytes {
                for assoc in [Assoc::Before, Assoc::After] {
                    let p = map.to_pos(byte, assoc);
                    let back = map.to_byte(p);
                    let in_opaque = map.opaques().any(|(_, r)| r.start < byte && byte < r.end);
                    assert!(back == byte || in_opaque, "seed {seed}: byte {byte} {assoc:?} came back as {back}");
                }
            }
        }
    }

    #[test]
    fn an_unchanged_block_is_not_projected_again() {
        let style = Style { theme: test_theme() };
        let mut rng = Rng(42);
        let doc = random_doc(&mut rng);
        let mut cache = Projection::default();
        for b in doc.children() {
            cache.get(b, &style);
        }
        let first = cache.projected;
        for b in doc.children() {
            cache.get(b, &style);
        }
        assert_eq!(cache.projected, first, "a second pass over the same blocks projects nothing");
        let edited = textblock(&mut rng, NodeType::Paragraph);
        cache.get(&edited, &style);
        assert_eq!(cache.projected, first + 1, "a new block is projected once");
    }

    #[test]
    fn empty_note_link_title_renders_as_untitled() {
        let style = Style { theme: test_theme() };
        let link = Node::leaf(NodeType::NoteLink { id: "n1".into(), title: "".into() });
        let para = Node::branch(NodeType::Paragraph, vec![Node::new_text("See ", MarkSet::new()), link, Node::new_text(".", MarkSet::new())]);
        let projected = project(&para, &style);
        let leaf = &projected.leaves[0];
        assert_eq!(&*leaf.text, "See Untitled.");
        // "See " is 4 bytes (pos 1..5), the noteLink is 1 doc pos -> 8 leaf bytes (4..12), "." is pos 6 -> byte 12..13.
        assert_eq!(leaf.map.opaque_at(Pos::new(5)), Some(4..12));
        assert_eq!(leaf.map.to_byte(Pos::new(5)), 4);
        assert_eq!(leaf.map.to_byte(Pos::new(6)), 12);
        assert_eq!(leaf.map.to_pos(8, Assoc::Before), Pos::new(5));
        assert_eq!(leaf.map.to_pos(8, Assoc::After), Pos::new(6));
    }

    #[test]
    fn code_block_tabs_expand_to_even_columns_and_round_trip_leaf_map() {
        let style = Style { theme: test_theme() };
        // Mirrors WebKit measurement: "    for (x)\n\tletters\n\t    break;\na\tb\tab\tc"
        let raw = "    for (x)\n\tletters\n\t    break;\na\tb\tab\tc";
        let block = Node::branch(NodeType::CodeBlock { language: Some("cpp".into()) }, vec![Node::new_text(raw, MarkSet::new())]);
        let projected = project(&block, &style);
        let leaf = &projected.leaves[0];
        assert_eq!(&*leaf.text, "    for (x)\n  letters\n      break;\na b ab  c");
        // First tab is at raw offset 12 (doc pos 13), expands to 2 spaces (bytes 12..14).
        assert_eq!(leaf.map.opaque_at(Pos::new(13)), Some(12..14));
        // Tab after 'a' is at col 1 -> expands to 1 space.
        let tab_after_a = raw.find("a\tb").unwrap() + 1;
        let expected_byte = leaf.text.find("a b").unwrap() + 1;
        assert_eq!(leaf.map.opaque_at(Pos::new(1 + tab_after_a as u32)), Some(expected_byte..expected_byte + 1));
        // Tab after "ab" is at col 6 -> expands to 2 spaces.
        let tab_after_ab = raw.find("ab\tc").unwrap() + 2;
        let expected_byte2 = leaf.text.find("ab  c").unwrap() + 2;
        assert_eq!(leaf.map.opaque_at(Pos::new(1 + tab_after_ab as u32)), Some(expected_byte2..expected_byte2 + 2));
    }

    #[test]
    fn splice_indent_preserves_leaf_map_round_trips_and_shifts_decorations() {
        let style = Style { theme: test_theme() };
        let para = Node::branch(
            NodeType::Paragraph,
            vec![
                Node::new_text("Hello ", MarkSet::new()),
                Node::new_text("world", MarkSet::new().with(&Mark::Underline).with(&Mark::TextColor(DocColor::Red))),
            ],
        );
        let projected = project(&para, &style);
        let indented = splice_indent(&projected, 24.0);
        let leaf = &indented.leaves[0];
        let atom_len = '\u{FFFC}'.len_utf8();

        assert_eq!(&*leaf.text, "\u{FFFC}Hello world");
        // Start of paragraph maps AFTER the indent atom so caret sits before 'H'.
        assert_eq!(leaf.map.to_byte(Pos::new(1)), atom_len);
        assert_eq!(leaf.map.to_byte(Pos::new(2)), atom_len + 1);
        assert_eq!(leaf.map.to_byte(Pos::new(12)), atom_len + 11);

        // Clicking anywhere on or before the indent atom maps back to paragraph start.
        assert_eq!(leaf.map.to_pos(0, Assoc::Before), Pos::new(1));
        assert_eq!(leaf.map.to_pos(atom_len, Assoc::Before), Pos::new(1));
        assert_eq!(leaf.map.to_pos(atom_len, Assoc::After), Pos::new(1));
        for offset in 0..=11u32 {
            let p = Pos::new(1 + offset);
            let b = leaf.map.to_byte(p);
            assert_eq!(b, atom_len + offset as usize);
            assert_eq!(leaf.map.to_pos(b, Assoc::Before), p);
            assert_eq!(leaf.map.to_pos(b, Assoc::After), p);
        }

        // Foreground & underline ranges shift by atom_len.
        assert_eq!(leaf.foreground.len(), 1);
        assert_eq!(leaf.foreground[0].0, (atom_len + 6)..(atom_len + 11));
        assert_eq!(leaf.underlines.len(), 1);
        assert_eq!(leaf.underlines[0].bytes, (atom_len + 6)..(atom_len + 11));

        // Empty paragraphs stay unindented.
        let empty = Node::branch(NodeType::Paragraph, vec![]);
        let empty_indented = splice_indent(&project(&empty, &style), 24.0);
        assert_eq!(&*empty_indented.leaves[0].text, "");
    }
}
