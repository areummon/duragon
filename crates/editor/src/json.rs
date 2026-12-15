//! ProseMirror JSON ⇄ `Node`: the boundary with stored notes. Whole nodes and marks the schema does not know, or whose
//! attrs are out of range, parse into `Opaque` and are written back untouched. Attrs on a node that declares none
//! (a paragraph's `textAlign`) are dropped, as Tiptap drops them on load; `doc-corpus` reports each such note.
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
fn known_attrs(obj: &Map<String, Value>, allowed: &[&str]) -> Option<Map<String, Value>> {
    match obj.get("attrs") {
        None => Some(Map::new()),
        Some(Value::Object(a)) if a.keys().all(|k| allowed.contains(&k.as_str())) => Some(a.clone()),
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
            None => Some(Vec::new()),
            Some(Value::Array(m)) => Some(m.iter().map(parse_mark).collect()),
            _ => None,
        };
        return match (text, marks) {
            (Some(t), Some(m)) if extra_keys(&["type", "text", "marks"]) => Ok(Node::new_text(t, MarkSet::from_marks(m))),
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
            let level = attrs(&["level"]).map(|a| a.get("level").cloned().unwrap_or(json!(1)));
            match level.and_then(|l| l.as_u64()).and_then(|l| u8::try_from(l).ok()).and_then(HeadingLevel::new) {
                Some(l) => NodeType::Heading(l),
                None => return Ok(opaque()),
            }
        }
        "orderedList" => {
            let Some(a) = attrs(&["start", "type"]) else { return Ok(opaque()) };
            let start = a.get("start").map_or(Some(1), |s| s.as_u64().and_then(|s| u32::try_from(s).ok()));
            let kind = str_attr(&a, "type");
            match (start, kind) {
                (Some(start), Some(kind)) => NodeType::OrderedList { start, kind },
                _ => return Ok(opaque()),
            }
        }
        "codeBlock" => match attrs(&["language"]).and_then(|a| str_attr(&a, "language")) {
            Some(language) => NodeType::CodeBlock { language },
            None => return Ok(opaque()),
        },
        "noteLink" => {
            let a = attrs(&["id", "title"]);
            let id = a.as_ref().and_then(|a| a.get("id").map_or(Some(""), Value::as_str));
            let title = a.as_ref().and_then(|a| a.get("title").map_or(Some(""), Value::as_str));
            match (id, title) {
                (Some(id), Some(title)) => NodeType::NoteLink { id: id.into(), title: title.into() },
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
    let mut v = node_json(doc);
    if doc.child_count() > 2 && is_empty_line(doc.child(doc.child_count() - 1)) {
        if let Some(Value::Array(c)) = v.get_mut("content") {
            c.pop();
        }
    }
    v
}
