//! ProseMirror JSON ⇄ `Node`: the boundary with stored notes. Whole nodes and marks the schema does not know, or whose
//! attrs are out of range, parse into `Opaque` and are written back untouched. Attrs on a node that declares none
//! (a paragraph's `textAlign`) are dropped, as Tiptap drops them on load; `doc-corpus` reports each such note.
use std::fmt::Write as _;
use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::node::{Fragment, Node};
use crate::schema::{HeadingLevel, Mark, MarkSet, NodeType, TextColor};

#[derive(Debug, Clone, PartialEq)]
pub enum ParseError {
    NotADoc,
    Malformed(String),
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotADoc => f.write_str("not a doc node"),
            Self::Malformed(m) => write!(f, "malformed: {m}"),
        }
    }
}
impl std::error::Error for ParseError {}

fn str_attr(attrs: &Map<String, Value>, key: &str) -> Option<Option<Arc<str>>> {
    match attrs.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.as_str().into())),
        _ => None,
    }
}

/// Attrs that exactly match the known set, or `None` so the node falls back to `Opaque`.
fn known_attrs<'a>(obj: &'a Map<String, Value>, allowed: &[&str]) -> Option<Option<&'a Map<String, Value>>> {
    match obj.get("attrs") {
        None => Some(None),
        Some(Value::Object(a)) if a.keys().all(|k| allowed.contains(&k.as_str())) => Some(Some(a)),
        _ => None,
    }
}

fn parse_mark(v: &Value) -> Mark {
    let opaque = || Mark::Opaque(Arc::new(v.clone()));
    let Some(obj) = v.as_object() else { return opaque() };
    let name = obj.get("type").and_then(Value::as_str).unwrap_or("");
    let plain = |m: Mark| if obj.len() == 1 { m } else { opaque() };
    match name {
        "bold" => plain(Mark::Bold),
        "code" => plain(Mark::Code),
        "italic" => plain(Mark::Italic),
        "strike" => plain(Mark::Strike),
        "underline" => plain(Mark::Underline),
        "textColor" if obj.len() == 2 => known_attrs(obj, &["color"])
            .flatten()
            .and_then(|a| a.get("color").and_then(Value::as_str).and_then(TextColor::from_name))
            .map_or_else(opaque, Mark::TextColor),
        _ => opaque(),
    }
}

pub(crate) fn parse_node(v: &Value) -> Result<Node, ParseError> {
    let opaque = || Node::leaf(NodeType::Opaque(Arc::new(v.clone())));
    let obj = v.as_object().ok_or_else(|| ParseError::Malformed("node is not an object".into()))?;
    let name = obj.get("type").and_then(Value::as_str).ok_or_else(|| ParseError::Malformed("node without type".into()))?;
    let extra_keys = |allowed: &[&str]| obj.keys().all(|k| allowed.contains(&k.as_str()));
    if name == "text" {
        let text = obj.get("text").and_then(Value::as_str).filter(|t| !t.is_empty());
        let marks = match obj.get("marks") {
            None => Some(MarkSet::new()),
            Some(Value::Array(m)) => Some(MarkSet::from_marks(m.iter().map(parse_mark))),
            _ => None,
        };
        return match (text, marks) {
            (Some(t), Some(m)) if extra_keys(&["type", "text", "marks"]) => Ok(Node::new_text(t, m)),
            _ => Ok(opaque()),
        };
    }
    let attrs = |allowed: &[&str]| known_attrs(obj, allowed);
    let ty = match name {
        "doc" => NodeType::Doc,
        "title" => NodeType::Title,
        "paragraph" => NodeType::Paragraph,
        "blockquote" => NodeType::Blockquote,
        "bulletList" => NodeType::BulletList,
        "listItem" => NodeType::ListItem,
        "horizontalRule" => NodeType::HorizontalRule,
        "hardBreak" => NodeType::HardBreak,
        "heading" => {
            let Some(a) = attrs(&["level"]) else { return Ok(opaque()) };
            let level = match a.and_then(|a| a.get("level")) {
                None => Some(1u8),
                Some(l) => l.as_u64().and_then(|l| u8::try_from(l).ok()),
            };
            match level.and_then(HeadingLevel::new) {
                Some(l) => NodeType::Heading(l),
                None => return Ok(opaque()),
            }
        }
        "orderedList" => {
            let Some(a) = attrs(&["start", "type"]) else { return Ok(opaque()) };
            let start = a.and_then(|a| a.get("start")).map_or(Some(1), |s| s.as_u64().and_then(|s| u32::try_from(s).ok()));
            let kind = match a {
                None => Some(None),
                Some(a) => str_attr(a, "type"),
            };
            match (start, kind) {
                (Some(start), Some(kind)) => NodeType::OrderedList { start, kind },
                _ => return Ok(opaque()),
            }
        }
        "codeBlock" => match attrs(&["language"]).and_then(|a| match a {
            None => Some(None),
            Some(a) => str_attr(a, "language"),
        }) {
            Some(language) => NodeType::CodeBlock { language },
            None => return Ok(opaque()),
        },
        "noteLink" => {
            let Some(a) = attrs(&["id", "title"]) else { return Ok(opaque()) };
            let id = a.and_then(|a| a.get("id")).map_or(Some(""), Value::as_str);
            let title = a.and_then(|a| a.get("title")).map_or(Some(""), Value::as_str);
            match (id, title) {
                (Some(id), Some(title)) => NodeType::NoteLink { id: id.into(), title: title.into() },
                _ => return Ok(opaque()),
            }
        }
        "image" => {
            let Some(Some(a)) = attrs(&["id", "ext", "alt", "width", "height"]) else { return Ok(opaque()) };
            let s = |k: &str| a.get(k).and_then(Value::as_str);
            let n = |k: &str| a.get(k).and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok());
            match (s("id"), s("ext"), n("width"), n("height"), a.get("alt").map_or(Some(""), Value::as_str)) {
                (Some(id), Some(ext), Some(w), Some(h), Some(alt)) if !id.is_empty() => {
                    NodeType::Image { id: id.into(), ext: ext.into(), alt: alt.into(), w, h }
                }
                _ => return Ok(opaque()),
            }
        }
        _ => return Ok(opaque()),
    };
    let marks_ok = match obj.get("marks") {
        None => Some(MarkSet::new()),
        Some(Value::Array(m)) => Some(MarkSet::from_marks(m.iter().map(parse_mark))),
        _ => None,
    };
    let content = match obj.get("content") {
        None => Some(Vec::new()),
        Some(Value::Array(c)) => Some(c.iter().map(parse_node).collect::<Result<Vec<_>, _>>()?),
        _ => None,
    };
    let (Some(marks), Some(content)) = (marks_ok, content) else { return Ok(opaque()) };
    if !extra_keys(&["type", "attrs", "content", "marks"]) || (ty.is_leaf() && !content.is_empty()) {
        return Ok(opaque());
    }
    Ok(Node::with_fragment(ty, Fragment::from_vec(content), marks, crate::node::BlockKey::fresh()))
}

fn is_empty_line(n: &Node) -> bool {
    matches!(n.ty(), NodeType::Paragraph) && n.child_count() == 0
}

/// Reads a stored doc. Re-adds the title (from the note's title) and the trailing empty line when missing, as
/// `normalizeDoc` does on load. It does not validate content: Tiptap loads through `Node.fromJSON`, which only checks
/// node and mark names, so any doc an earlier release saved must open here too (ProseMirror's own paste can leave an
/// empty `listItem`, for one). `Node::check` is for tests and property walks.
pub fn parse_doc(json: &Value, note_title: &str) -> Result<Node, ParseError> {
    let obj = json.as_object().filter(|o| o.get("type").and_then(Value::as_str) == Some("doc")).ok_or(ParseError::NotADoc)?;
    let mut kids = match obj.get("content") {
        None => Vec::new(),
        Some(Value::Array(c)) => c.iter().map(parse_node).collect::<Result<Vec<_>, _>>()?,
        _ => return Err(ParseError::Malformed("doc content is not an array".into())),
    };
    if !matches!(kids.first().map(Node::ty), Some(NodeType::Title)) {
        let title = if note_title.is_empty() { Vec::new() } else { vec![Node::new_text(note_title, MarkSet::new())] };
        kids.insert(0, Node::branch(NodeType::Title, title));
    }
    if !kids.last().is_some_and(is_empty_line) {
        kids.push(Node::leaf(NodeType::Paragraph));
    }
    Ok(Node::branch(NodeType::Doc, kids))
}

fn mark_json(m: &Mark) -> Value {
    let mut o = Map::new();
    match m {
        Mark::Bold => {
            o.insert("type".into(), json!("bold"));
        }
        Mark::Code => {
            o.insert("type".into(), json!("code"));
        }
        Mark::Italic => {
            o.insert("type".into(), json!("italic"));
        }
        Mark::Strike => {
            o.insert("type".into(), json!("strike"));
        }
        Mark::Underline => {
            o.insert("type".into(), json!("underline"));
        }
        Mark::TextColor(c) => {
            let mut attrs = Map::new();
            attrs.insert("color".into(), json!(c.name()));
            o.insert("attrs".into(), Value::Object(attrs));
            o.insert("type".into(), json!("textColor"));
        }
        Mark::Opaque(v) => return sort_value_keys(v),
    }
    Value::Object(o)
}

/// Recursively sorts object keys so serialized JSON is deterministic even when
/// `serde_json/preserve_order` is enabled in the workspace.
fn sort_value_keys(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by_key(|(a, _)| *a);
            let mut out = Map::with_capacity(entries.len());
            for (k, val) in entries {
                out.insert(k.clone(), sort_value_keys(val));
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(sort_value_keys).collect()),
        other => other.clone(),
    }
}

/// Tiptap's `toJSON` shape: `attrs` only on types that declare some, `content` and `marks` only when non-empty.
/// Keys are inserted in sorted alphabetical order (`attrs`, `content`, `marks`, `text`, `type`) so output is
/// byte-identical whether or not `serde_json/preserve_order` is enabled.
pub fn node_json(n: &Node) -> Value {
    let mut o = Map::new();
    if let Some(t) = n.text() {
        if !n.marks().is_empty() {
            o.insert("marks".into(), Value::Array(n.marks().iter().map(mark_json).collect()));
        }
        o.insert("text".into(), json!(t));
        o.insert("type".into(), json!("text"));
    } else {
        if let NodeType::Opaque(v) = n.ty() {
            return sort_value_keys(v);
        }
        let attrs = match n.ty() {
            NodeType::Heading(l) => {
                let mut a = Map::new();
                a.insert("level".into(), json!(l.get()));
                Some(Value::Object(a))
            }
            NodeType::OrderedList { start, kind } => {
                let mut a = Map::new();
                a.insert("start".into(), json!(start));
                a.insert("type".into(), json!(kind.as_deref()));
                Some(Value::Object(a))
            }
            NodeType::CodeBlock { language } => {
                let mut a = Map::new();
                a.insert("language".into(), json!(language.as_deref()));
                Some(Value::Object(a))
            }
            NodeType::Image { id, ext, alt, w, h } => {
                let mut a = Map::new();
                a.insert("alt".into(), json!(&**alt));
                a.insert("ext".into(), json!(&**ext));
                a.insert("height".into(), json!(h));
                a.insert("id".into(), json!(&**id));
                a.insert("width".into(), json!(w));
                Some(Value::Object(a))
            }
            NodeType::NoteLink { id, title } => {
                let mut a = Map::new();
                a.insert("id".into(), json!(&**id));
                a.insert("title".into(), json!(&**title));
                Some(Value::Object(a))
            }
            _ => None,
        };
        if let Some(a) = attrs {
            o.insert("attrs".into(), a);
        }
        if n.child_count() > 0 {
            o.insert("content".into(), Value::Array(n.children().iter().map(node_json).collect()));
        }
        if !n.marks().is_empty() {
            o.insert("marks".into(), Value::Array(n.marks().iter().map(mark_json).collect()));
        }
        o.insert("type".into(), json!(n.ty().name()));
    }
    Value::Object(o)
}

/// The doc as the editor holds it, trailing empty line included (`editor.getJSON()`).
pub fn to_json(doc: &Node) -> Value {
    node_json(doc)
}

/// The doc as it is saved: without the trailing empty line, unless that is the whole body.
pub fn to_saved_json(doc: &Node) -> Value {
    let skip_last = doc.child_count() > 2 && is_empty_line(doc.child(doc.child_count() - 1));
    if !skip_last {
        return node_json(doc);
    }
    let mut o = Map::new();
    let children = &doc.children()[..doc.child_count() - 1];
    if !children.is_empty() {
        o.insert("content".into(), Value::Array(children.iter().map(node_json).collect()));
    }
    if !doc.marks().is_empty() {
        o.insert("marks".into(), Value::Array(doc.marks().iter().map(mark_json).collect()));
    }
    o.insert("type".into(), json!(doc.ty().name()));
    Value::Object(o)
}

/// Serializes `doc` directly into compact sorted-key JSON without building intermediate `serde_json::Value` maps.
/// Byte-for-byte identical to `serde_json::to_string(&to_json(doc))`.
pub fn to_json_string(doc: &Node) -> String {
    let mut out = String::with_capacity(doc.content_size() as usize * 2 + 128);
    write_node_json(doc, &mut out, false);
    out
}

/// Serializes the saved form of `doc` (dropping trailing empty line unless it is the whole body)
/// directly into compact sorted-key JSON. Byte-for-byte identical to `serde_json::to_string(&to_saved_json(doc))`.
pub fn to_saved_json_string(doc: &Node) -> String {
    let skip_last = doc.child_count() > 2 && is_empty_line(doc.child(doc.child_count() - 1));
    let mut out = String::with_capacity(doc.content_size() as usize * 2 + 128);
    write_node_json(doc, &mut out, skip_last);
    out
}

fn write_json_str(s: &str, out: &mut String) {
    out.push('"');
    let bytes = s.as_bytes();
    let mut start = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        let esc: Option<&str> = match b {
            b'"' => Some("\\\""),
            b'\\' => Some("\\\\"),
            0x08 => Some("\\b"),
            0x0c => Some("\\f"),
            b'\n' => Some("\\n"),
            b'\r' => Some("\\r"),
            b'\t' => Some("\\t"),
            0x00..=0x1f => None,
            _ => continue,
        };
        if start < i {
            out.push_str(&s[start..i]);
        }
        if let Some(e) = esc {
            out.push_str(e);
        } else {
            let _ = write!(out, "\\u{b:04x}");
        }
        start = i + 1;
    }
    if start < s.len() {
        out.push_str(&s[start..]);
    }
    out.push('"');
}

fn write_sorted_value(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            let _ = write!(out, "{n}");
        }
        Value::String(s) => write_json_str(s, out),
        Value::Array(arr) => {
            out.push('[');
            for (i, item) in arr.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_sorted_value(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by_key(|(k, _)| *k);
            out.push('{');
            for (i, (k, val)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json_str(k, out);
                out.push(':');
                write_sorted_value(val, out);
            }
            out.push('}');
        }
    }
}

fn write_mark_json(m: &Mark, out: &mut String) {
    match m {
        Mark::Bold => out.push_str(r#"{"type":"bold"}"#),
        Mark::Code => out.push_str(r#"{"type":"code"}"#),
        Mark::Italic => out.push_str(r#"{"type":"italic"}"#),
        Mark::Strike => out.push_str(r#"{"type":"strike"}"#),
        Mark::Underline => out.push_str(r#"{"type":"underline"}"#),
        Mark::TextColor(c) => {
            out.push_str(r#"{"attrs":{"color":"#);
            write_json_str(c.name(), out);
            out.push_str(r#"},"type":"textColor"}"#);
        }
        Mark::Opaque(v) => write_sorted_value(v, out),
    }
}

fn write_marks_field(marks: &MarkSet, out: &mut String) {
    out.push_str(r#""marks":["#);
    for (i, m) in marks.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_mark_json(m, out);
    }
    out.push_str("],");
}

fn write_node_json(n: &Node, out: &mut String, skip_last_child: bool) {
    if let Some(t) = n.text() {
        out.push('{');
        if !n.marks().is_empty() {
            write_marks_field(n.marks(), out);
        }
        out.push_str(r#""text":"#);
        write_json_str(t, out);
        out.push_str(r#","type":"text"}"#);
        return;
    }
    if let NodeType::Opaque(v) = n.ty() {
        write_sorted_value(v, out);
        return;
    }
    out.push('{');
    match n.ty() {
        NodeType::Heading(l) => {
            let _ = write!(out, r#""attrs":{{"level":{}}},"#, l.get());
        }
        NodeType::OrderedList { start, kind } => {
            let _ = write!(out, r#""attrs":{{"start":{start},"type":"#);
            match kind.as_deref() {
                Some(k) => write_json_str(k, out),
                None => out.push_str("null"),
            }
            out.push_str("},");
        }
        NodeType::CodeBlock { language } => {
            out.push_str(r#""attrs":{"language":"#);
            match language.as_deref() {
                Some(l) => write_json_str(l, out),
                None => out.push_str("null"),
            }
            out.push_str("},");
        }
        NodeType::Image { id, ext, alt, w, h } => {
            out.push_str(r#""attrs":{"alt":"#);
            write_json_str(alt, out);
            out.push_str(r#","ext":"#);
            write_json_str(ext, out);
            let _ = write!(out, r#","height":{h},"id":"#);
            write_json_str(id, out);
            let _ = write!(out, r#","width":{w}}},"#);
        }
        NodeType::NoteLink { id, title } => {
            out.push_str(r#""attrs":{"id":"#);
            write_json_str(id, out);
            out.push_str(r#","title":"#);
            write_json_str(title, out);
            out.push_str("},");
        }
        _ => {}
    }
    let children = if skip_last_child && n.child_count() > 0 {
        &n.children()[..n.child_count() - 1]
    } else {
        n.children()
    };
    if !children.is_empty() {
        out.push_str(r#""content":["#);
        for (i, c) in children.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            write_node_json(c, out, false);
        }
        out.push_str("],");
    }
    if !n.marks().is_empty() {
        write_marks_field(n.marks(), out);
    }
    out.push_str(r#""type":"#);
    write_json_str(n.ty().name(), out);
    out.push('}');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_json_string_matches_serde_value_byte_for_byte() {
        let rich = json!({
            "type": "doc",
            "content": [
                { "type": "title", "content": [{ "type": "text", "text": "Title \"quoted\" \\ \t\n\r\u{0008}\u{000c}\u{0000}\u{001f} 日本語 🚀" }] },
                { "type": "heading", "attrs": { "level": 2 }, "content": [{ "type": "text", "text": "Sec" }] },
                {
                    "type": "paragraph",
                    "content": [
                        { "type": "text", "text": "bold ", "marks": [{ "type": "bold" }, { "type": "italic" }, { "type": "underline" }, { "type": "strike" }, { "type": "textColor", "attrs": { "color": "blue" } }] },
                        { "type": "text", "text": "code", "marks": [{ "type": "code" }] },
                        { "type": "noteLink", "attrs": { "id": "id\"1", "title": "Note\\A" } },
                        { "type": "hardBreak" },
                        { "type": "text", "text": "opaque", "marks": [{ "type": "customMark", "z": 1, "a": true }] }
                    ]
                },
                {
                    "type": "orderedList",
                    "attrs": { "start": 3, "type": "a" },
                    "content": [
                        { "type": "listItem", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "item" }] }] }
                    ]
                },
                { "type": "codeBlock", "attrs": { "language": "rust" }, "content": [{ "type": "text", "text": "fn main() {}\n" }] },
                { "type": "codeBlock", "attrs": { "language": null } },
                { "type": "horizontalRule" },
                { "type": "unknownWidget", "z": [3, 2, 1], "a": { "d": null, "b": "hi\n" } },
                { "type": "paragraph" }
            ]
        });
        let doc = parse_doc(&rich, "fallback").unwrap();
        assert_eq!(to_json_string(&doc), serde_json::to_string(&to_json(&doc)).unwrap());
        assert_eq!(to_saved_json_string(&doc), serde_json::to_string(&to_saved_json(&doc)).unwrap());

        let minimal = parse_doc(&json!({ "type": "doc", "content": [{ "type": "title" }, { "type": "paragraph" }] }), "").unwrap();
        assert_eq!(to_json_string(&minimal), serde_json::to_string(&to_json(&minimal)).unwrap());
        assert_eq!(to_saved_json_string(&minimal), serde_json::to_string(&to_saved_json(&minimal)).unwrap());
    }
}
