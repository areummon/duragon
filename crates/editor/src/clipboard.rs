//! Clipboard serialization and deserialization: plain text, internal ProseMirror slice JSON,
//! and browser HTML paste (keeping schema marks and blocks, stripping unknown tags/styles).
use std::borrow::Cow;
use std::sync::Arc;

use serde_json::{Map, Value};

use crate::json::{node_json, parse_node};
use crate::node::{Fragment, Node};
use crate::schema::{HeadingLevel, Kind, Mark, MarkSet, NodeType};
use crate::slice::Slice;
use crate::state::EditorState;
use crate::tx::{Origin, Transaction};

/// What `copy` puts on the clipboard: human-readable plain text plus the structured ProseMirror slice.
#[derive(Clone, Debug, PartialEq)]
pub struct Copied {
    pub plain: String,
    pub slice_json: Value,
}

/// Copies the current selection as plain text and a ProseMirror slice JSON. Returns `None` if empty.
pub fn copy(state: &EditorState) -> Option<Copied> {
    let doc = &state.doc;
    let sel = state.selection;
    if sel.is_empty(doc) {
        return None;
    }
    let (from, to) = (sel.from(doc), sel.to(doc));
    let slice = doc.slice(from, to).ok()?;
    let plain = slice_plain_text(&slice);
    let slice_json = serialize_slice(&slice);
    Some(Copied { plain, slice_json })
}

pub fn serialize_slice(slice: &Slice) -> Value {
    let mut o = Map::new();
    o.insert("content".into(), Value::Array(slice.content.as_slice().iter().map(node_json).collect()));
    o.insert("openEnd".into(), Value::from(slice.open_end));
    o.insert("openStart".into(), Value::from(slice.open_start));
    Value::Object(o)
}

pub fn parse_slice_json(v: &Value) -> Option<Slice> {
    let obj = v.as_object()?;
    let content = obj.get("content")?.as_array()?;
    let open_start = obj.get("openStart").and_then(Value::as_u64).unwrap_or(0) as u32;
    let open_end = obj.get("openEnd").and_then(Value::as_u64).unwrap_or(0) as u32;
    let nodes: Vec<Node> = content.iter().map(parse_node).collect::<Result<Vec<_>, _>>().ok()?;
    Some(Slice::new(Fragment::from_vec(nodes), open_start, open_end))
}

fn slice_plain_text(slice: &Slice) -> String {
    let mut blocks = Vec::new();
    collect_slice_blocks(slice.content.as_slice(), &mut blocks);
    blocks.join("\n")
}

fn collect_slice_blocks(nodes: &[Node], out: &mut Vec<String>) {
    let mut inline_buf = String::new();
    for n in nodes {
        if n.is_inline() {
            append_inline_text(n, &mut inline_buf);
        } else {
            if !inline_buf.is_empty() {
                out.push(std::mem::take(&mut inline_buf));
            }
            if n.is_textblock() {
                let mut t = String::new();
                for c in n.children() {
                    append_inline_text(c, &mut t);
                }
                out.push(t);
            } else if let NodeType::Image { alt, .. } = n.ty() {
                out.push(crate::text::image_placeholder(alt));
            } else if n.ty().kind() == Kind::HorizontalRule {
                out.push(String::new());
            } else {
                collect_slice_blocks(n.children(), out);
            }
        }
    }
    if !inline_buf.is_empty() {
        out.push(inline_buf);
    }
}

fn append_inline_text(n: &Node, out: &mut String) {
    if let Some(t) = n.text() {
        out.push_str(t);
    } else if n.ty().kind() == Kind::HardBreak {
        out.push('\n');
    } else if let NodeType::NoteLink { title, .. } = n.ty() {
        out.push_str(title);
    } else {
        for c in n.children() {
            append_inline_text(c, out);
        }
    }
}

/// Builds a paste transaction from internal slice JSON, browser HTML, or plain text.
pub fn paste(
    state: &EditorState,
    plain: &str,
    slice_json: Option<&Value>,
    html: Option<&str>,
    time_ms: u64,
) -> Option<Transaction> {
    let doc = &state.doc;
    let sel = state.selection;
    let (from, to) = (sel.from(doc), sel.to(doc));
    let from_r = doc.resolve(from).ok()?;

    let mut tr = state.tr(Origin::Paste, time_ms);

    // Title accepts single-line plain text without marks.
    if from_r.parent().ty().kind() == Kind::Title && doc.resolve(to).ok().is_some_and(|r| r.parent().ty().kind() == Kind::Title) {
        let single_line: Cow<'_, str> = if plain.contains(['\r', '\n']) {
            Cow::Owned(plain.replace("\r\n", " ").replace(['\n', '\r'], " "))
        } else {
            Cow::Borrowed(plain)
        };
        if single_line.is_empty() && from == to {
            return None;
        }
        tr.insert_text(&single_line, Some((from, to))).ok()?;
        return tr.doc_changed().then_some(tr);
    }

    // CodeBlock accepts plain text (with newlines preserved) without marks.
    if from_r.parent().ty().kind() == Kind::CodeBlock && doc.resolve(to).ok().is_some_and(|r| r.parent().ty().kind() == Kind::CodeBlock) {
        let normalized: Cow<'_, str> = if plain.contains('\r') {
            Cow::Owned(plain.replace("\r\n", "\n").replace('\r', "\n"))
        } else {
            Cow::Borrowed(plain)
        };
        if normalized.is_empty() && from == to {
            return None;
        }
        tr.insert_text(&normalized, Some((from, to))).ok()?;
        return tr.doc_changed().then_some(tr);
    }

    // 1. Internal ProseMirror slice
    if let Some(slice) = slice_json.and_then(parse_slice_json) {
        if !slice.content.is_empty() && tr.replace_selection(slice).is_ok() && tr.doc_changed() {
            return Some(tr);
        }
    }

    // 2. Browser HTML paste (synthesis amendment 9)
    if let Some(html_str) = html {
        let slice = parse_html_to_slice(html_str);
        if !slice.content.is_empty() && tr.replace_selection(slice).is_ok() && tr.doc_changed() {
            return Some(tr);
        }
    }

    // 3. Plain text paste
    if plain.is_empty() && from == to {
        return None;
    }
    let normalized: Cow<'_, str> = if plain.contains('\r') {
        Cow::Owned(plain.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(plain)
    };
    if !normalized.contains('\n') {
        tr.insert_text(&normalized, Some((from, to))).ok()?;
        return tr.doc_changed().then_some(tr);
    }
    let lines: Vec<Node> = normalized
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                Node::leaf(NodeType::Paragraph)
            } else {
                Node::branch(NodeType::Paragraph, vec![Node::new_text(line, MarkSet::new())])
            }
        })
        .collect();
    let slice = Slice::new(Fragment::from_vec(lines), 1, 1);
    tr.replace_selection(slice).ok()?;
    tr.doc_changed().then_some(tr)
}

/// Parses browser HTML into a ProseMirror `Slice`, keeping only schema-known marks
/// (`bold`, `italic`, `underline`, `strike`, `code`) and blocks (`paragraph`, `heading` 1-4,
/// `blockquote`, `bulletList`, `orderedList`, `listItem`, `codeBlock`, `horizontalRule`, `hardBreak`)
/// and stripping unknown tags and styles.
pub fn parse_html_to_slice(html: &str) -> Slice {
    let tokens = tokenize_html(html);
    let mut parser = HtmlParser::new();
    for tok in tokens {
        parser.feed(tok);
    }
    parser.finish()
}

// ----- HTML tokenizer -----

#[derive(Debug)]
enum Token {
    Open { tag: String, attrs: Vec<(String, String)>, self_closing: bool },
    Close(String),
    Text(String),
}

fn tokenize_html(input: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        if bytes[i] == b'<' {
            // Comment <!-- ... -->
            if input[i..].starts_with("<!--") {
                if let Some(end) = input[i + 4..].find("-->") {
                    i = i + 4 + end + 3;
                    continue;
                } else {
                    break;
                }
            }
            // Doctype or processing instruction
            if input[i..].starts_with("<!") || input[i..].starts_with("<?") {
                if let Some(end) = input[i..].find('>') {
                    i += end + 1;
                    continue;
                } else {
                    break;
                }
            }
            // Find closing '>' respecting quoted attribute values
            let start = i + 1;
            let mut j = start;
            let mut quote: Option<u8> = None;
            while j < len {
                let b = bytes[j];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    break;
                }
                j += 1;
            }
            if j >= len {
                // Unclosed '<', treat as text
                out.push(Token::Text(decode_entities(&input[i..])));
                break;
            }
            let inner = input[start..j].trim();
            i = j + 1;
            if let Some(rest) = inner.strip_prefix('/') {
                let tag = rest.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
                if !tag.is_empty() {
                    out.push(Token::Close(tag));
                }
            } else if !inner.is_empty() {
                let self_closing = inner.ends_with('/');
                let body = inner.strip_suffix('/').unwrap_or(inner).trim();
                let (tag, attrs) = parse_tag_and_attrs(body);
                if !tag.is_empty() {
                    let is_void = matches!(tag.as_str(), "br" | "hr" | "img" | "meta" | "link" | "input" | "col" | "wbr");
                    out.push(Token::Open { tag, attrs, self_closing: self_closing || is_void });
                }
            }
        } else {
            let start = i;
            while i < len && bytes[i] != b'<' {
                i += 1;
            }
            let decoded = decode_entities(&input[start..i]);
            if !decoded.is_empty() {
                out.push(Token::Text(decoded));
            }
        }
    }
    out
}

fn parse_tag_and_attrs(body: &str) -> (String, Vec<(String, String)>) {
    let mut chars = body.char_indices().peekable();
    let tag_end = chars
        .by_ref()
        .find(|(_, c)| c.is_ascii_whitespace())
        .map(|(i, _)| i)
        .unwrap_or(body.len());
    let tag = body[..tag_end].to_ascii_lowercase();
    let mut attrs = Vec::new();
    let rest = &body[tag_end..];
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let name = rest[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let value = if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                let vstart = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                let v = decode_entities(&rest[vstart..i]);
                if i < bytes.len() {
                    i += 1;
                }
                v
            } else {
                let vstart = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                decode_entities(&rest[vstart..i])
            }
        } else {
            String::new()
        };
        if !name.is_empty() {
            attrs.push((name, value));
        }
    }
    (tag, attrs)
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let bytes = s.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi) = s[i + 1..].find(';') {
                if semi <= 12 {
                    let entity = &s[i + 1..i + 1 + semi];
                    if let Some(ch) = decode_entity(entity) {
                        out.push(ch);
                        i += semi + 2;
                        continue;
                    }
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn decode_entity(e: &str) -> Option<char> {
    match e {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        _ => {
            if let Some(hex) = e.strip_prefix("#x").or_else(|| e.strip_prefix("#X")) {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(dec) = e.strip_prefix('#') {
                dec.parse::<u32>().ok().and_then(char::from_u32)
            } else {
                None
            }
        }
    }
}

// ----- HTML parser -> Slice -----

#[derive(Clone, Debug)]
enum ContainerKind {
    Root,
    Paragraph,
    Heading(HeadingLevel),
    Blockquote,
    BulletList,
    OrderedList { start: u32 },
    ListItem,
    CodeBlock { language: Option<Arc<str>> },
}

struct Frame {
    tag: String,
    kind: ContainerKind,
    children: Vec<Node>,
}

struct HtmlParser {
    frames: Vec<Frame>,
    /// Stack of `(tag_name, marks_pushed)` for inline mark scoping.
    mark_stack: Vec<(String, Vec<Mark>)>,
    /// Depth inside ignored elements (`<script>`, `<style>`, `<head>`, `<title>`).
    skip_depth: usize,
    /// True while inside `<pre>`.
    in_pre: bool,
}

impl HtmlParser {
    fn new() -> Self {
        Self {
            frames: vec![Frame { tag: String::new(), kind: ContainerKind::Root, children: Vec::new() }],
            mark_stack: Vec::new(),
            skip_depth: 0,
            in_pre: false,
        }
    }

    fn active_marks(&self) -> MarkSet {
        let mut set = MarkSet::new();
        for (_, marks) in &self.mark_stack {
            for m in marks {
                set = set.with(m);
            }
        }
        set
    }

    fn feed(&mut self, tok: Token) {
        match tok {
            Token::Open { tag, attrs, self_closing } => {
                if matches!(tag.as_str(), "script" | "style" | "head" | "title") {
                    if !self_closing {
                        self.skip_depth += 1;
                    }
                    return;
                }
                if self.skip_depth > 0 {
                    return;
                }
                match tag.as_str() {
                    "br" => {
                        if self.in_pre {
                            self.push_text("\n");
                        } else {
                            self.push_inline(Node::leaf(NodeType::HardBreak));
                        }
                    }
                    "hr" => {
                        self.push_block(Node::leaf(NodeType::HorizontalRule));
                    }
                    "img" => {
                        // Never fetched: a pasted picture keeps only its alt text.
                        if let Some((_, alt)) = attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case("alt")) {
                            if !alt.trim().is_empty() {
                                self.push_text(alt.trim());
                            }
                        }
                    }
                    "p" | "div" => {
                        if !self_closing {
                            self.frames.push(Frame { tag, kind: ContainerKind::Paragraph, children: Vec::new() });
                        }
                    }
                    "h1" | "h2" | "h3" | "h4" => {
                        let level = match tag.as_str() {
                            "h1" => 1,
                            "h2" => 2,
                            "h3" => 3,
                            _ => 4,
                        };
                        if !self_closing {
                            self.frames.push(Frame {
                                tag,
                                kind: ContainerKind::Heading(HeadingLevel::new(level).unwrap()),
                                children: Vec::new(),
                            });
                        }
                    }
                    "h5" | "h6" => {
                        if !self_closing {
                            self.frames.push(Frame { tag, kind: ContainerKind::Paragraph, children: Vec::new() });
                        }
                    }
                    "blockquote" => {
                        if !self_closing {
                            self.frames.push(Frame { tag, kind: ContainerKind::Blockquote, children: Vec::new() });
                        }
                    }
                    "ul" => {
                        if !self_closing {
                            self.frames.push(Frame { tag, kind: ContainerKind::BulletList, children: Vec::new() });
                        }
                    }
                    "ol" => {
                        let start = attrs
                            .iter()
                            .find(|(k, _)| k == "start")
                            .and_then(|(_, v)| v.parse::<u32>().ok())
                            .unwrap_or(1);
                        if !self_closing {
                            self.frames.push(Frame { tag, kind: ContainerKind::OrderedList { start }, children: Vec::new() });
                        }
                    }
                    "li" => {
                        if !self_closing {
                            self.frames.push(Frame { tag, kind: ContainerKind::ListItem, children: Vec::new() });
                        }
                    }
                    "pre" => {
                        if !self_closing {
                            self.in_pre = true;
                            let language = extract_language_attr(&attrs);
                            self.frames.push(Frame { tag, kind: ContainerKind::CodeBlock { language }, children: Vec::new() });
                        }
                    }
                    "code" if self.in_pre => {
                        // `<pre><code class="language-rust">` attaches language to the enclosing CodeBlock.
                        if let Some(lang) = extract_language_attr(&attrs) {
                            if let Some(frame) = self.frames.iter_mut().rev().find(|f| matches!(f.kind, ContainerKind::CodeBlock { .. })) {
                                frame.kind = ContainerKind::CodeBlock { language: Some(lang) };
                            }
                        }
                    }
                    _ => {
                        if !self_closing {
                            let mut marks = Vec::new();
                            match tag.as_str() {
                                "b" | "strong" => marks.push(Mark::Bold),
                                "i" | "em" => marks.push(Mark::Italic),
                                "u" => marks.push(Mark::Underline),
                                "s" | "strike" | "del" => marks.push(Mark::Strike),
                                "code" => marks.push(Mark::Code),
                                _ => {}
                            }
                            if let Some((_, style)) = attrs.iter().find(|(k, _)| k == "style") {
                                parse_inline_style_marks(style, &mut marks);
                            }
                            self.mark_stack.push((tag, marks));
                        }
                    }
                }
            }
            Token::Close(tag) => {
                if matches!(tag.as_str(), "script" | "style" | "head" | "title") {
                    self.skip_depth = self.skip_depth.saturating_sub(1);
                    return;
                }
                if self.skip_depth > 0 {
                    return;
                }
                if tag == "pre" {
                    self.in_pre = false;
                }
                // Check if closing an open block frame
                if let Some(pos) = self.frames.iter().rposition(|f| f.tag == tag && !matches!(f.kind, ContainerKind::Root)) {
                    while self.frames.len() > pos {
                        let frame = self.frames.pop().unwrap();
                        self.close_frame(frame);
                    }
                    return;
                }
                // Otherwise close matching inline mark frame
                if let Some(pos) = self.mark_stack.iter().rposition(|(t, _)| *t == tag) {
                    self.mark_stack.truncate(pos);
                }
            }
            Token::Text(raw) => {
                if self.skip_depth > 0 {
                    return;
                }
                if self.in_pre {
                    self.push_text(&raw);
                } else {
                    let collapsed = collapse_html_ws(&raw);
                    if !collapsed.is_empty() {
                        // Drop pure-whitespace text nodes between block containers.
                        let in_textblock = matches!(
                            self.frames.last().map(|f| &f.kind),
                            Some(ContainerKind::Paragraph | ContainerKind::Heading(_) | ContainerKind::CodeBlock { .. } | ContainerKind::Root)
                        );
                        if in_textblock || !collapsed.trim().is_empty() {
                            self.push_text(&collapsed);
                        }
                    }
                }
            }
        }
    }

    fn push_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let marks = if self.in_pre { MarkSet::new() } else { self.active_marks() };
        self.push_inline(Node::new_text(text, marks));
    }

    fn push_inline(&mut self, node: Node) {
        if let Some(frame) = self.frames.last_mut() {
            frame.children.push(node);
        }
    }

    fn push_block(&mut self, node: Node) {
        if let Some(frame) = self.frames.last_mut() {
            frame.children.push(node);
        }
    }

    fn close_frame(&mut self, frame: Frame) {
        let node = match frame.kind {
            ContainerKind::Root => return,
            ContainerKind::Paragraph => {
                // If a `<div>` only wrapped block nodes (no inline content), flatten its children.
                if frame.tag == "div" && !frame.children.is_empty() && frame.children.iter().all(|c| !c.is_inline()) {
                    for c in frame.children {
                        self.push_block(c);
                    }
                    return;
                }
                let inlines = flatten_inlines(frame.children);
                Node::branch(NodeType::Paragraph, inlines)
            }
            ContainerKind::Heading(level) => {
                let inlines = flatten_inlines(frame.children);
                Node::branch(NodeType::Heading(level), inlines)
            }
            ContainerKind::CodeBlock { language } => {
                let mut text = String::new();
                for c in &frame.children {
                    append_inline_text(c, &mut text);
                }
                let children = if text.is_empty() { Vec::new() } else { vec![Node::new_text(&text, MarkSet::new())] };
                Node::branch(NodeType::CodeBlock { language }, children)
            }
            ContainerKind::Blockquote => {
                let blocks = wrap_inlines_in_paragraphs(frame.children);
                if blocks.is_empty() {
                    return;
                }
                Node::branch(NodeType::Blockquote, blocks)
            }
            ContainerKind::BulletList => {
                let items = wrap_list_items(frame.children);
                if items.is_empty() {
                    return;
                }
                Node::branch(NodeType::BulletList, items)
            }
            ContainerKind::OrderedList { start } => {
                let items = wrap_list_items(frame.children);
                if items.is_empty() {
                    return;
                }
                Node::branch(NodeType::OrderedList { start, kind: None }, items)
            }
            ContainerKind::ListItem => {
                let mut blocks = wrap_inlines_in_paragraphs(frame.children);
                if blocks.is_empty() || !matches!(blocks[0].ty(), NodeType::Paragraph) {
                    blocks.insert(0, Node::leaf(NodeType::Paragraph));
                }
                Node::branch(NodeType::ListItem, blocks)
            }
        };
        self.push_block(node);
    }

    fn finish(mut self) -> Slice {
        while self.frames.len() > 1 {
            let frame = self.frames.pop().unwrap();
            self.close_frame(frame);
        }
        let children = self.frames.pop().map(|f| f.children).unwrap_or_default();
        if children.is_empty() {
            return Slice::empty();
        }
        let has_blocks = children.iter().any(|c| !c.is_inline());
        if !has_blocks {
            // Pure inline fragment (e.g. `<b>hello</b> world`): open_start = 0, open_end = 0.
            return Slice::new(Fragment::from_vec(children), 0, 0);
        }
        let blocks = wrap_inlines_in_paragraphs(children);
        if blocks.is_empty() {
            return Slice::empty();
        }
        // Single paragraph or multiple blocks: open_start = 1, open_end = 1 if endpoints are textblocks.
        let open_start = if blocks.first().is_some_and(Node::is_textblock) { 1 } else { 0 };
        let open_end = if blocks.last().is_some_and(Node::is_textblock) { 1 } else { 0 };
        Slice::new(Fragment::from_vec(blocks), open_start, open_end)
    }
}

fn flatten_inlines(nodes: Vec<Node>) -> Vec<Node> {
    let mut out = Vec::new();
    for n in nodes {
        if n.is_inline() {
            out.push(n);
        } else {
            for c in n.children() {
                if c.is_inline() {
                    out.push(c.clone());
                }
            }
        }
    }
    out
}

fn wrap_inlines_in_paragraphs(nodes: Vec<Node>) -> Vec<Node> {
    let mut blocks = Vec::new();
    let mut inline_buf = Vec::new();
    for n in nodes {
        if n.is_inline() {
            inline_buf.push(n);
        } else {
            flush_inline_buf(&mut inline_buf, &mut blocks);
            blocks.push(n);
        }
    }
    flush_inline_buf(&mut inline_buf, &mut blocks);
    blocks
}

fn flush_inline_buf(buf: &mut Vec<Node>, blocks: &mut Vec<Node>) {
    if buf.is_empty() {
        return;
    }
    let only_ws = buf.iter().all(|n| n.text().is_some_and(|t| t.trim().is_empty()));
    if !only_ws {
        blocks.push(Node::branch(NodeType::Paragraph, std::mem::take(buf)));
    } else {
        buf.clear();
    }
}

fn wrap_list_items(nodes: Vec<Node>) -> Vec<Node> {
    let mut items = Vec::new();
    for n in nodes {
        if n.ty().kind() == Kind::ListItem {
            items.push(n);
        } else if !n.is_inline() {
            items.push(Node::branch(NodeType::ListItem, vec![Node::leaf(NodeType::Paragraph), n]));
        }
    }
    items
}

fn extract_language_attr(attrs: &[(String, String)]) -> Option<Arc<str>> {
    let (_, class) = attrs.iter().find(|(k, _)| k == "class")?;
    for token in class.split_whitespace() {
        if let Some(lang) = token.strip_prefix("language-").or_else(|| token.strip_prefix("lang-")) {
            if !lang.is_empty() {
                return Some(lang.into());
            }
        }
    }
    None
}

fn parse_inline_style_marks(style: &str, out: &mut Vec<Mark>) {
    for decl in style.split(';') {
        let Some((prop, val)) = decl.split_once(':') else { continue };
        let prop = prop.trim().to_ascii_lowercase();
        let val = val.trim().to_ascii_lowercase();
        match prop.as_str() {
            "font-weight" => {
                if val == "bold" || val == "bolder" || val.parse::<u16>().is_ok_and(|w| w >= 600) {
                    out.push(Mark::Bold);
                }
            }
            "font-style" => {
                if val == "italic" || val == "oblique" {
                    out.push(Mark::Italic);
                }
            }
            "text-decoration" | "text-decoration-line" => {
                if val.contains("underline") {
                    out.push(Mark::Underline);
                }
                if val.contains("line-through") {
                    out.push(Mark::Strike);
                }
            }
            _ => {}
        }
    }
}

fn collapse_html_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_ws = false;
    for ch in s.chars() {
        if ch.is_ascii_whitespace() {
            if !last_ws {
                out.push(' ');
                last_ws = true;
            }
        } else {
            out.push(ch);
            last_ws = false;
        }
    }
    out
}


/// Dropping the selected range at `target`, as ProseMirror's drop handler does: the range moves (deleted, then
/// inserted at the mapped target) or, with `copy`, is inserted again. One transaction, so one undo step, and the
/// dropped content ends up selected. `None` when the selection is empty or `target` lies inside it.
pub fn drop_selection(state: &EditorState, target: crate::pos::Pos, copy: bool, time_ms: u64) -> Option<Transaction> {
    let doc = &state.doc;
    let (from, to) = (state.selection.from(doc), state.selection.to(doc));
    if from == to || (from..=to).contains(&target) {
        return None;
    }
    let slice = doc.slice(from, to).ok()?;
    let mut tr = state.tr(Origin::Paste, time_ms);
    if !copy {
        tr.delete(from, to).ok()?;
    }
    let at = tr.mapping().map(target, crate::mapping::Assoc::After);
    let before = tr.doc().clone();
    let map_from = tr.steps().len();
    tr.replace_range(at, at, slice).ok()?;
    if *tr.doc() == before {
        return None;
    }
    let mut end = at;
    if let Some(last) = tr.mapping().maps().get(tr.steps().len().checked_sub(1)?).filter(|_| tr.steps().len() > map_from) {
        last.for_each(|_, _, _, new_to| end = crate::pos::Pos::new(new_to));
    }
    let (a, b) = (tr.doc().resolve(at).ok()?, tr.doc().resolve(end).ok()?);
    tr.set_selection(crate::state::text_between(&a, &b, None));
    tr.doc_changed().then_some(tr)
}
