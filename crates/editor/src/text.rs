//! Derived text. `textblocks` mirrors `duragon_core::doc::blocks` and `block_texts` is the frontend's `blockTexts`
//! (one string per top-level block); both are checked against the real thing by `doc-corpus`.
use serde_json::Value;

use crate::node::Node;
use crate::schema::NodeType;

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub text: String,
    pub heading: bool,
}

fn inline_text(n: &Node, out: &mut String) {
    if let Some(t) = n.text() {
        out.push_str(t);
        return;
    }
    match n.ty() {
        NodeType::HardBreak => out.push('\n'),
        NodeType::NoteLink { title, .. } => out.push_str(title),
        NodeType::Opaque(v) => raw_inline(v, out),
        _ => n.children().iter().for_each(|c| inline_text(c, out)),
    }
}

/// An unknown node's text, the way `duragon_core::doc` reads raw JSON: `text` fields, breaks, links, then children.
fn raw_inline(v: &Value, out: &mut String) {
    if let Some(t) = v.get("text").and_then(Value::as_str) {
        out.push_str(t);
    }
    match v.get("type").and_then(Value::as_str) {
        Some("hardBreak") => out.push('\n'),
        Some("noteLink") => {
            if let Some(t) = v.get("attrs").and_then(|a| a.get("title")).and_then(Value::as_str) {
                out.push_str(t);
            }
        }
        _ => {}
    }
    for c in v.get("content").and_then(Value::as_array).into_iter().flatten() {
        raw_inline(c, out);
    }
}

/// What an image contributes to every text derivation: AI readers never see pixels, so they learn it exists.
pub fn image_placeholder(alt: &str) -> String {
    if alt.is_empty() { "[image]".into() } else { format!("[image: {alt}]") }
}

fn raw_image_text(v: &Value) -> String {
    image_placeholder(v.get("attrs").and_then(|a| a.get("alt")).and_then(Value::as_str).unwrap_or(""))
}

fn raw_blocks(v: &Value, out: &mut Vec<Block>) {
    let kind = v.get("type").and_then(Value::as_str);
    if kind == Some("image") {
        out.push(Block { text: raw_image_text(v), heading: false });
        return;
    }
    if matches!(kind, Some("title" | "paragraph" | "heading" | "codeBlock")) {
        let mut text = String::new();
        raw_inline(v, &mut text);
        out.push(Block { text, heading: matches!(kind, Some("title" | "heading")) });
    } else {
        for c in v.get("content").and_then(Value::as_array).into_iter().flatten() {
            raw_blocks(c, out);
        }
    }
}

fn walk(n: &Node, out: &mut Vec<Block>) {
    if let NodeType::Image { alt, .. } = n.ty() {
        out.push(Block { text: image_placeholder(alt), heading: false });
        return;
    }
    if let NodeType::Opaque(v) = n.ty() {
        raw_blocks(v, out);
    } else if n.ty().is_textblock() {
        let mut text = String::new();
        n.children().iter().for_each(|c| inline_text(c, &mut text));
        out.push(Block { text, heading: matches!(n.ty(), NodeType::Title | NodeType::Heading(_)) });
    } else {
        n.children().iter().for_each(|c| walk(c, out));
    }
}

fn raw_append_block_text(v: &Value, first: &mut bool, out: &mut String, images: bool) {
    let kind = v.get("type").and_then(Value::as_str);
    if kind == Some("image") {
        if images {
            if !*first {
                out.push('\n');
            }
            *first = false;
            out.push_str(&raw_image_text(v));
        }
        return;
    }
    if matches!(kind, Some("title" | "paragraph" | "heading" | "codeBlock")) {
        if !*first {
            out.push('\n');
        }
        *first = false;
        raw_inline(v, out);
    } else {
        for c in v.get("content").and_then(Value::as_array).into_iter().flatten() {
            raw_append_block_text(c, first, out, images);
        }
    }
}

pub(crate) fn append_block_text(n: &Node, first: &mut bool, out: &mut String, images: bool) {
    if let NodeType::Image { alt, .. } = n.ty() {
        if images {
            if !*first {
                out.push('\n');
            }
            *first = false;
            out.push_str(&image_placeholder(alt));
        }
        return;
    }
    if let NodeType::Opaque(v) = n.ty() {
        raw_append_block_text(v, first, out, images);
    } else if n.ty().is_textblock() {
        if !*first {
            out.push('\n');
        }
        *first = false;
        n.children().iter().for_each(|c| inline_text(c, out));
    } else {
        n.children().iter().for_each(|c| append_block_text(c, first, out, images));
    }
}

/// The textblocks in reading order (title first); equals `duragon_core::doc::blocks` of the stored doc.
pub fn textblocks(doc: &Node) -> Vec<Block> {
    let mut out = Vec::new();
    walk(doc, &mut out);
    out
}

/// One string per top-level block: its textblocks joined by `\n`, as the frontend's `blockTexts`.
pub fn block_texts(doc: &Node) -> Vec<String> {
    let mut out = Vec::with_capacity(doc.child_count());
    for b in doc.children() {
        let mut s = String::new();
        let mut first = true;
        append_block_text(b, &mut first, &mut s, true);
        out.push(s);
    }
    out
}

/// `block_texts` without the `[image: alt]` placeholders, at any depth: the words the writer typed.
pub fn typed_block_texts(doc: &Node) -> Vec<String> {
    doc.children()
        .iter()
        .map(|b| {
            let mut s = String::new();
            append_block_text(b, &mut true, &mut s, false);
            s
        })
        .collect()
}

/// Block text joined by newlines, as `duragon_core::doc::plain_text`.
pub fn plain(doc: &Node) -> String {
    let mut out = String::with_capacity(doc.content_size() as usize);
    let mut first = true;
    append_block_text(doc, &mut first, &mut out, true);
    out
}

/// Which occurrence of `target` (counted without overlaps) starts at char/byte offset `at` of `texts` joined by `\n`.
pub fn occurrence(texts: &[String], at: usize, target: &str) -> usize {
    let plain = texts.join("\n");
    if target.is_empty() {
        return 0;
    }
    let (mut n, mut k) = (0, plain.find(target));
    while let Some(i) = k {
        if i >= at {
            break;
        }
        n += 1;
        k = plain[i + target.len()..].find(target).map(|j| j + i + target.len());
    }
    n
}

pub fn block_start(texts: &[String], i: usize) -> usize {
    texts[..i].iter().map(|t| t.len() + 1).sum()
}
