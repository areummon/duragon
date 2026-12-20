//! Markdown import into ProseMirror JSON.
use std::io::Read;
use std::path::Path;

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};

use crate::db::Db;
use crate::doc;
use crate::model::Note;

pub const MAX_IMPORT_BYTES: u64 = 5 * 1024 * 1024;
const MAX_DEPTH: usize = 24;
const MAX_LINK_SCAN_BYTES: usize = 1024;

/// Reads a Markdown file (capped at 5 MB, UTF-8), parses it, and inserts a note atomically into `folder_id`.
/// A line that is only `![alt](path)` becomes an image block when `path` is a local png, jpeg, webp or gif (relative
/// to the file, or absolute) that stores into `data_root`; any other image, including every http(s) one, and any
/// image in the middle of a paragraph, stays as the Markdown text it was.
pub fn import_markdown_file(db: &Db, data_root: &Path, path: &Path, folder_id: Option<&str>) -> Result<Note> {
    let file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        bail!("Markdown import path is not a regular file");
    }
    if meta.len() > MAX_IMPORT_BYTES {
        bail!("Markdown file is larger than 5 MB");
    }
    let mut bytes = Vec::with_capacity(meta.len().min(MAX_IMPORT_BYTES) as usize);
    file.take(MAX_IMPORT_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_IMPORT_BYTES {
        bail!("Markdown file is larger than 5 MB");
    }
    let md = String::from_utf8(bytes).map_err(|_| anyhow!("file is not valid UTF-8 text"))?;
    let fallback = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled");
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    let mut resolve = |alt: &str, dest: &str| local_image(data_root, base, alt, dest);
    let (title, document) = from_markdown_with(&md, fallback, &mut resolve);
    db.create_note_in_folder(&title, document, folder_id)
}

/// Parses Markdown into `(title, ProseMirror doc JSON)`.
///
/// If the first non-empty line is `# Heading`, that becomes the note title and body heading levels
/// are shifted down by one (`##` -> H1, `###` -> H2, ...) to invert `to_markdown`; otherwise
/// `fallback_title` is used.
pub fn from_markdown(md: &str, fallback_title: &str) -> (String, Value) {
    from_markdown_with(md, fallback_title, &mut |_, _| None)
}

/// Turns an image line into a node for `(alt, destination)`, or `None` to keep the line as text.
type ImageResolver<'a> = &'a mut dyn FnMut(&str, &str) -> Option<Value>;

/// `from_markdown`, with `images` asked about each image-only line.
fn from_markdown_with(md: &str, fallback_title: &str, images: ImageResolver) -> (String, Value) {
    let lines: Vec<&str> = md.lines().collect();
    let mut start = 0;
    while start < lines.len() && lines[start].trim().is_empty() {
        start += 1;
    }

    let (title, shift_headings) = if start < lines.len() {
        if let Some((1, text)) = parse_heading_line(lines[start]) {
            start += 1;
            (text.to_string(), true)
        } else {
            (fallback_title.trim().to_string(), false)
        }
    } else {
        (fallback_title.trim().to_string(), false)
    };

    let mut body = parse_blocks(&lines[start..], shift_headings, 0, images);
    if body.is_empty() {
        body.push(doc::paragraph(""));
    }

    let mut content = Vec::with_capacity(1 + body.len());
    content.push(doc::title(&title));
    content.extend(body);
    (title, doc::doc(content))
}

fn parse_blocks(lines: &[&str], shift_headings: bool, depth: usize, images: ImageResolver) -> Vec<Value> {
    let mut out = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        if line.trim().is_empty() {
            i += 1;
            continue;
        }

        if let Some((fence_ch, fence_len, lang)) = parse_fence_open(line) {
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !is_fence_close(lines[i], fence_ch, fence_len) {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            let code = code_lines.join("\n");
            let lang_val = if lang.is_empty() { Value::Null } else { Value::String(lang.to_string()) };
            let mut node = json!({
                "type": "codeBlock",
                "attrs": { "language": lang_val },
            });
            if !code.is_empty() {
                node["content"] = json!([doc::text_node(&code)]);
            }
            out.push(node);
            continue;
        }

        if is_horizontal_rule(line) {
            out.push(json!({ "type": "horizontalRule" }));
            i += 1;
            continue;
        }

        if let Some((level, text)) = parse_heading_line(line) {
            let mapped = if shift_headings {
                level.saturating_sub(1).clamp(1, 4)
            } else {
                level.clamp(1, 4)
            };
            out.push(heading_node(mapped, parse_inline(text)));
            i += 1;
            continue;
        }

        if strip_blockquote(line).is_some() {
            let mut inner_lines = Vec::new();
            while i < lines.len() {
                if let Some(rest) = strip_blockquote(lines[i]) {
                    inner_lines.push(rest);
                    i += 1;
                } else {
                    break;
                }
            }
            let mut inner = if depth >= MAX_DEPTH {
                let literal = inner_lines.join("\n");
                if literal.is_empty() {
                    vec![doc::paragraph("")]
                } else {
                    vec![paragraph_node(vec![doc::text_node(&literal)])]
                }
            } else {
                parse_blocks(&inner_lines, shift_headings, depth + 1, &mut |_, _| None)
            };
            if inner.is_empty() {
                inner.push(doc::paragraph(""));
            }
            out.push(json!({ "type": "blockquote", "content": inner }));
            continue;
        }

        if strip_bullet_item(line).is_some() {
            let mut items = Vec::new();
            while i < lines.len() {
                if is_horizontal_rule(lines[i]) {
                    break;
                }
                if let Some(item_text) = strip_bullet_item(lines[i]) {
                    items.push(json!({
                        "type": "listItem",
                        "content": [paragraph_node(parse_inline(item_text))],
                    }));
                    i += 1;
                } else {
                    break;
                }
            }
            out.push(json!({ "type": "bulletList", "content": items }));
            continue;
        }

        if let Some((start_num, _)) = strip_ordered_item(line) {
            let mut items = Vec::new();
            while i < lines.len() {
                if let Some((_, item_text)) = strip_ordered_item(lines[i]) {
                    items.push(json!({
                        "type": "listItem",
                        "content": [paragraph_node(parse_inline(item_text))],
                    }));
                    i += 1;
                } else {
                    break;
                }
            }
            out.push(json!({
                "type": "orderedList",
                "attrs": { "start": start_num },
                "content": items,
            }));
            continue;
        }

        if depth == 0 {
            if let Some((alt, dest)) = parse_image_line(line) {
                if let Some(node) = images(&alt, &dest) {
                    out.push(node);
                    i += 1;
                    continue;
                }
            }
        }

        let mut para_lines = Vec::new();
        while i < lines.len() && !lines[i].trim().is_empty() && !is_block_start(lines[i]) {
            para_lines.push(lines[i]);
            i += 1;
        }
        if para_lines.is_empty() {
            para_lines.push(lines[i]);
            i += 1;
        }
        let mut inline = Vec::new();
        for (idx, raw) in para_lines.iter().enumerate() {
            let is_last = idx + 1 == para_lines.len();
            let hard_break = !is_last && raw.ends_with("  ");
            parse_inline_with_marks(raw.trim(), &[], 0, &mut inline);
            if !is_last {
                if hard_break {
                    inline.push(json!({ "type": "hardBreak" }));
                } else {
                    push_text(&mut inline, " ", &[]);
                }
            }
        }
        out.push(paragraph_node(inline));
    }

    out
}

/// `![alt](dest)` and nothing else on the line: the alt with its `\` escapes undone, and the destination, bare or
/// in `<...>` (which may hold spaces), with an optional `"title"` dropped.
fn parse_image_line(line: &str) -> Option<(String, String)> {
    let rest = line.trim().strip_prefix("![")?;
    let mut alt = String::new();
    let mut chars = rest.char_indices();
    let after_alt = loop {
        match chars.next()? {
            (_, '\\') => alt.push(chars.next()?.1),
            (i, ']') => break &rest[i + 1..],
            (_, c) => alt.push(c),
        }
    };
    let inner = after_alt.strip_prefix('(')?.strip_suffix(')')?.trim();
    let dest = if let Some(angled) = inner.strip_prefix('<') {
        let end = angled.find('>')?;
        let tail = angled[end + 1..].trim();
        if !tail.is_empty() && !(tail.starts_with('"') && tail.ends_with('"')) {
            return None;
        }
        &angled[..end]
    } else {
        let end = inner.find(char::is_whitespace).unwrap_or(inner.len());
        let tail = inner[end..].trim();
        if !tail.is_empty() && !(tail.starts_with('"') && tail.ends_with('"') && tail.len() >= 2) {
            return None;
        }
        &inner[..end]
    };
    (!dest.is_empty()).then(|| (alt, dest.to_string()))
}

/// Stores the local picture `dest` names (relative to `base`, or absolute) and returns its image block. Remote
/// destinations are never fetched; a missing, unsupported or oversize file returns `None`.
fn local_image(data_root: &Path, base: &Path, alt: &str, dest: &str) -> Option<Value> {
    let lower = dest.to_ascii_lowercase();
    let local = match lower.strip_prefix("file://") {
        Some(_) => &dest[7..],
        None if lower.contains("://") || lower.starts_with("data:") || lower.starts_with("//") => return None,
        None => dest,
    };
    let bytes = crate::attachments::read_file(&base.join(local))
        .or_else(|_| crate::attachments::read_file(&base.join(percent_decode(local).ok_or_else(|| anyhow!("bad escape"))?)))
        .ok()?;
    let r = crate::attachments::store(data_root, &bytes).ok()?;
    Some(json!({
        "type": "image",
        "attrs": { "id": r.id, "ext": r.ext, "alt": alt, "width": r.w, "height": r.h },
    }))
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn is_block_start(line: &str) -> bool {
    parse_fence_open(line).is_some()
        || is_horizontal_rule(line)
        || parse_heading_line(line).is_some()
        || strip_blockquote(line).is_some()
        || strip_bullet_item(line).is_some()
        || strip_ordered_item(line).is_some()
}

fn parse_fence_open(line: &str) -> Option<(char, usize, &str)> {
    let trimmed = line.trim_start();
    let ch = trimmed.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == ch).count();
    if count < 3 {
        return None;
    }
    let info = trimmed[count * ch.len_utf8()..].trim();
    if ch == '`' && info.contains('`') {
        return None;
    }
    let lang = info.split_whitespace().next().unwrap_or("");
    Some((ch, count, lang))
}

fn is_fence_close(line: &str, fence_ch: char, fence_len: usize) -> bool {
    let trimmed = line.trim();
    let count = trimmed.chars().take_while(|&c| c == fence_ch).count();
    count >= fence_len && trimmed[count * fence_ch.len_utf8()..].is_empty()
}

fn is_horizontal_rule(line: &str) -> bool {
    let trimmed = line.trim();
    let mut marker: Option<char> = None;
    let mut count = 0usize;
    for c in trimmed.chars() {
        if c == ' ' || c == '\t' {
            continue;
        }
        if c == '-' || c == '*' || c == '_' {
            match marker {
                None => marker = Some(c),
                Some(m) if m != c => return false,
                Some(_) => {}
            }
            count += 1;
        } else {
            return false;
        }
    }
    count >= 3
}

fn parse_heading_line(line: &str) -> Option<(u64, &str)> {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|&c| c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let text = strip_closing_hashes(rest.trim());
    Some((hashes as u64, text))
}

fn strip_closing_hashes(s: &str) -> &str {
    let trimmed = s.trim_end_matches([' ', '\t']);
    let without_hashes = trimmed.trim_end_matches('#');
    if without_hashes.len() < trimmed.len()
        && (without_hashes.is_empty() || without_hashes.ends_with([' ', '\t']))
    {
        without_hashes.trim_end_matches([' ', '\t'])
    } else {
        trimmed
    }
}

fn strip_blockquote(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let rest = trimmed.strip_prefix('>')?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

fn strip_bullet_item(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let rest = trimmed.strip_prefix('-').or_else(|| trimmed.strip_prefix('*'))?;
    if rest.starts_with(' ') || rest.starts_with('\t') {
        Some(rest.trim())
    } else {
        None
    }
}

fn strip_ordered_item(line: &str) -> Option<(u64, &str)> {
    let trimmed = line.trim_start();
    let digits_len = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len == 0 {
        return None;
    }
    let num: u64 = trimmed[..digits_len].parse().ok()?;
    let rest = trimmed[digits_len..].strip_prefix('.')?;
    if rest.starts_with(' ') || rest.starts_with('\t') {
        Some((num, rest.trim()))
    } else {
        None
    }
}

fn paragraph_node(inline: Vec<Value>) -> Value {
    if inline.is_empty() {
        json!({ "type": "paragraph" })
    } else {
        json!({ "type": "paragraph", "content": inline })
    }
}

fn heading_node(level: u64, inline: Vec<Value>) -> Value {
    if inline.is_empty() {
        json!({ "type": "heading", "attrs": { "level": level } })
    } else {
        json!({ "type": "heading", "attrs": { "level": level }, "content": inline })
    }
}

#[derive(Clone, PartialEq)]
enum Mark {
    Bold,
    Italic,
    Strike,
    Code,
}

impl Mark {
    fn as_str(&self) -> &'static str {
        match self {
            Mark::Bold => "bold",
            Mark::Italic => "italic",
            Mark::Strike => "strike",
            Mark::Code => "code",
        }
    }

    fn to_value(&self) -> Value {
        json!({ "type": self.as_str() })
    }
}

fn parse_inline(text: &str) -> Vec<Value> {
    let mut out = Vec::new();
    parse_inline_with_marks(text, &[], 0, &mut out);
    out
}

fn marks_equal(val: Option<&Value>, marks: &[Mark]) -> bool {
    match (val, marks.is_empty()) {
        (None, true) => true,
        (Some(Value::Array(arr)), false) if arr.len() == marks.len() => arr
            .iter()
            .zip(marks.iter())
            .all(|(v, m)| v.get("type").and_then(Value::as_str) == Some(m.as_str())),
        _ => false,
    }
}

fn push_text(out: &mut Vec<Value>, s: &str, marks: &[Mark]) {
    if s.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.get("type").and_then(Value::as_str) == Some("text")
            && marks_equal(last.get("marks"), marks)
        {
            if let Some(Value::String(prev)) = last.get_mut("text") {
                prev.push_str(s);
                return;
            }
        }
    }
    if marks.is_empty() {
        out.push(doc::text_node(s));
    } else {
        let mv = Value::Array(marks.iter().map(Mark::to_value).collect());
        out.push(json!({ "type": "text", "text": s, "marks": mv }));
    }
}

fn with_marks(base: &[Mark], add: &[Mark]) -> Vec<Mark> {
    let mut next = base.to_vec();
    for m in add {
        if !next.contains(m) {
            next.push(m.clone());
        }
    }
    next
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

fn next_char_index(s: &str, i: usize) -> usize {
    i + s[i..].chars().next().map_or(1, char::len_utf8)
}

fn is_safe_href(href: &str) -> bool {
    if href.is_empty() || href.chars().any(|c| c.is_ascii_control() || c.is_whitespace()) {
        return false;
    }
    let lower = href.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

fn parse_inline_with_marks(text: &str, marks: &[Mark], depth: usize, out: &mut Vec<Value>) {
    if depth >= MAX_DEPTH {
        push_text(out, text, marks);
        return;
    }
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut plain_start = 0;

    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_punctuation() {
            push_text(out, &text[plain_start..i], marks);
            push_text(out, &text[i + 1..i + 2], marks);
            i += 2;
            plain_start = i;
            continue;
        }

        if bytes[i] == b'`' {
            if let Some(end_rel) = text[i + 1..].find('`') {
                if end_rel > 0 {
                    push_text(out, &text[plain_start..i], marks);
                    let inner = &text[i + 1..i + 1 + end_rel];
                    let next_marks = with_marks(marks, &[Mark::Code]);
                    push_text(out, inner, &next_marks);
                    i = i + 1 + end_rel + 1;
                    plain_start = i;
                    continue;
                }
            }
        } else if bytes[i] == b'[' {
            if let Some((label, href, total_len)) = parse_link(&text[i..]) {
                push_text(out, &text[plain_start..i], marks);
                parse_inline_with_marks(label, marks, depth + 1, out);
                if is_safe_href(href) && label != href {
                    push_text(out, &format!(" ({href})"), marks);
                }
                i += total_len;
                plain_start = i;
                continue;
            }
        } else if bytes[i] == b'~' && i + 1 < bytes.len() && bytes[i + 1] == b'~' {
            if let Some(end_rel) = find_unescaped(&text[i + 2..], "~~") {
                if end_rel > 0 {
                    push_text(out, &text[plain_start..i], marks);
                    let inner = &text[i + 2..i + 2 + end_rel];
                    let next_marks = with_marks(marks, &[Mark::Strike]);
                    parse_inline_with_marks(inner, &next_marks, depth + 1, out);
                    i = i + 2 + end_rel + 2;
                    plain_start = i;
                    continue;
                }
            }
        } else if bytes[i] == b'*' {
            if bytes[i..].starts_with(b"***") {
                if let Some(end_rel) = find_unescaped(&text[i + 3..], "***") {
                    if end_rel > 0 {
                        push_text(out, &text[plain_start..i], marks);
                        let inner = &text[i + 3..i + 3 + end_rel];
                        let next_marks = with_marks(marks, &[Mark::Bold, Mark::Italic]);
                        parse_inline_with_marks(inner, &next_marks, depth + 1, out);
                        i = i + 3 + end_rel + 3;
                        plain_start = i;
                        continue;
                    }
                }
            }
            if bytes[i..].starts_with(b"**") {
                if let Some(end_rel) = find_unescaped(&text[i + 2..], "**") {
                    if end_rel > 0 {
                        push_text(out, &text[plain_start..i], marks);
                        let inner = &text[i + 2..i + 2 + end_rel];
                        let next_marks = with_marks(marks, &[Mark::Bold]);
                        parse_inline_with_marks(inner, &next_marks, depth + 1, out);
                        i = i + 2 + end_rel + 2;
                        plain_start = i;
                        continue;
                    }
                }
            } else if let Some(end_rel) = find_single_delim(&text[i + 1..], b'*', false) {
                if end_rel > 0 {
                    push_text(out, &text[plain_start..i], marks);
                    let inner = &text[i + 1..i + 1 + end_rel];
                    let next_marks = with_marks(marks, &[Mark::Italic]);
                    parse_inline_with_marks(inner, &next_marks, depth + 1, out);
                    i = i + 1 + end_rel + 1;
                    plain_start = i;
                    continue;
                }
            }
        } else if bytes[i] == b'_' && (i == 0 || !is_word_byte(bytes[i - 1])) {
            if bytes[i..].starts_with(b"___") {
                if let Some(end_rel) = find_underscore_delim(&text[i + 3..], "___") {
                    if end_rel > 0 {
                        push_text(out, &text[plain_start..i], marks);
                        let inner = &text[i + 3..i + 3 + end_rel];
                        let next_marks = with_marks(marks, &[Mark::Bold, Mark::Italic]);
                        parse_inline_with_marks(inner, &next_marks, depth + 1, out);
                        i = i + 3 + end_rel + 3;
                        plain_start = i;
                        continue;
                    }
                }
            }
            if bytes[i..].starts_with(b"__") {
                if let Some(end_rel) = find_underscore_delim(&text[i + 2..], "__") {
                    if end_rel > 0 {
                        push_text(out, &text[plain_start..i], marks);
                        let inner = &text[i + 2..i + 2 + end_rel];
                        let next_marks = with_marks(marks, &[Mark::Bold]);
                        parse_inline_with_marks(inner, &next_marks, depth + 1, out);
                        i = i + 2 + end_rel + 2;
                        plain_start = i;
                        continue;
                    }
                }
            } else if let Some(end_rel) = find_single_delim(&text[i + 1..], b'_', true) {
                if end_rel > 0 {
                    push_text(out, &text[plain_start..i], marks);
                    let inner = &text[i + 1..i + 1 + end_rel];
                    let next_marks = with_marks(marks, &[Mark::Italic]);
                    parse_inline_with_marks(inner, &next_marks, depth + 1, out);
                    i = i + 1 + end_rel + 1;
                    plain_start = i;
                    continue;
                }
            }
        }

        i = next_char_index(text, i);
    }

    push_text(out, &text[plain_start..], marks);
}

fn parse_link(s: &str) -> Option<(&str, &str, usize)> {
    let bytes = s.as_bytes();
    if bytes.first().copied() != Some(b'[') {
        return None;
    }
    let mut i = 1;
    let mut bracket_depth = 1usize;
    let label_limit = bytes.len().min(1 + MAX_LINK_SCAN_BYTES);
    while i < label_limit {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i = next_char_index(s, i + 1);
            continue;
        }
        match bytes[i] {
            b'[' => {
                bracket_depth += 1;
                if bracket_depth > MAX_DEPTH {
                    return None;
                }
            }
            b']' => {
                bracket_depth -= 1;
                if bracket_depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        i = next_char_index(s, i);
    }
    if bracket_depth != 0 || i <= 1 {
        return None;
    }
    let label = &s[1..i];
    if bytes.get(i + 1).copied() != Some(b'(') {
        return None;
    }
    let href_start = i + 2;
    let mut j = href_start;
    let mut paren_depth = 1usize;
    let href_limit = bytes.len().min(href_start + MAX_LINK_SCAN_BYTES);
    while j < href_limit {
        if bytes[j] == b'\\' && j + 1 < bytes.len() {
            j = next_char_index(s, j + 1);
            continue;
        }
        match bytes[j] {
            b'(' => {
                paren_depth += 1;
                if paren_depth > MAX_DEPTH {
                    return None;
                }
            }
            b')' => {
                paren_depth -= 1;
                if paren_depth == 0 {
                    let href = &s[href_start..j];
                    return Some((label, href, j + 1));
                }
            }
            _ => {}
        }
        j = next_char_index(s, j);
    }
    None
}

fn find_unescaped(s: &str, needle: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let needle_bytes = needle.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i = next_char_index(s, i + 1);
            continue;
        }
        if bytes[i..].starts_with(needle_bytes) {
            return Some(i);
        }
        i = next_char_index(s, i);
    }
    None
}

fn find_underscore_delim(s: &str, needle: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let needle_bytes = needle.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i = next_char_index(s, i + 1);
            continue;
        }
        if bytes[i..].starts_with(needle_bytes) {
            let after = i + needle_bytes.len();
            if after == bytes.len() || !is_word_byte(bytes[after]) {
                return Some(i);
            }
        }
        i = next_char_index(s, i);
    }
    None
}

fn find_single_delim(s: &str, delim: u8, word_boundary: bool) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i = next_char_index(s, i + 1);
            continue;
        }
        if bytes[i] == delim {
            let prev_same = i > 0 && bytes[i - 1] == delim;
            let next_same = i + 1 < bytes.len() && bytes[i + 1] == delim;
            let boundary_ok = !word_boundary || i + 1 == bytes.len() || !is_word_byte(bytes[i + 1]);
            if !prev_same && !next_same && boundary_ok {
                return Some(i);
            }
        }
        i = next_char_index(s, i);
    }
    None
}
