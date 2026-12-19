//! The corpus check behind the `doc-corpus` binary: every stored note must parse, serialize back to equal JSON, and
//! derive the same text as `duragon_core::doc`.
use serde_json::{json, Value};

use crate::json::{parse_doc, to_saved_json};
use crate::node::Node;
use crate::schema::{Mark, NodeType};
use crate::text;

pub struct NoteResult {
    pub id: String,
    pub title: String,
    pub round_trip: Result<(), Vec<String>>,
    pub text: Result<(), Vec<String>>,
    pub opaque: usize,
    /// Set when the doc loads but breaks the schema's content rules. Tiptap loads such a doc too, so this is a report,
    /// not a failure.
    pub schema_invalid: Option<String>,
}

/// Where two JSON values first differ, as readable lines (at most `limit`).
pub fn diff(a: &Value, b: &Value, limit: usize) -> Vec<String> {
    fn walk(path: &str, a: &Value, b: &Value, out: &mut Vec<String>, limit: usize) {
        if out.len() >= limit || a == b {
            return;
        }
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => {
                for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                    match (x.get(k), y.get(k)) {
                        (Some(l), Some(r)) => walk(&format!("{path}.{k}"), l, r, out, limit),
                        (Some(l), None) => out.push(format!("{path}.{k}: stored {l}, rewritten has none")),
                        (None, Some(r)) => out.push(format!("{path}.{k}: stored has none, rewritten {r}")),
                        (None, None) => {}
                    }
                }
            }
            (Value::Array(x), Value::Array(y)) => {
                for i in 0..x.len().max(y.len()) {
                    match (x.get(i), y.get(i)) {
                        (Some(l), Some(r)) => walk(&format!("{path}[{i}]"), l, r, out, limit),
                        (Some(l), None) => out.push(format!("{path}[{i}]: stored {l}, rewritten has none")),
                        (None, Some(r)) => out.push(format!("{path}[{i}]: stored has none, rewritten {r}")),
                        (None, None) => {}
                    }
                }
            }
            _ => out.push(format!("{path}: stored {a}, rewritten {b}")),
        }
    }
    let mut out = Vec::new();
    walk("$", a, b, &mut out, limit);
    out
}

fn count_opaque(n: &Node) -> usize {
    let own = usize::from(matches!(n.ty(), NodeType::Opaque(_))) + n.marks().iter().filter(|m| matches!(m, Mark::Opaque(_))).count();
    own + n.children().iter().map(count_opaque).sum::<usize>()
}

fn is_empty_line(v: &Value) -> bool {
    v.get("type").and_then(Value::as_str) == Some("paragraph") && v.get("content").and_then(Value::as_array).is_none_or(|c| c.is_empty())
}

/// `normalizeDoc` on raw JSON: a title first and an empty line last.
fn normalized(doc: &Value, title: &str) -> Value {
    let mut content = doc.get("content").and_then(Value::as_array).cloned().unwrap_or_default();
    if content.first().and_then(|n| n.get("type")).and_then(Value::as_str) != Some("title") {
        let t = if title.is_empty() { json!({"type": "title", "content": []}) } else { json!({"type": "title", "content": [{"type": "text", "text": title}]}) };
        content.insert(0, t);
    }
    if !content.last().is_some_and(is_empty_line) {
        content.push(json!({"type": "paragraph"}));
    }
    json!({"type": "doc", "content": content})
}

/// An independent port of `blockTexts`, straight over JSON.
fn raw_block_texts(doc: &Value) -> Vec<String> {
    fn inline(n: &Value) -> String {
        match n.get("type").and_then(Value::as_str) {
            Some("text") => n.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
            Some("hardBreak") => "\n".to_string(),
            Some("noteLink") => n.get("attrs").and_then(|a| a.get("title")).and_then(Value::as_str).unwrap_or("").to_string(),
            _ => n.get("content").and_then(Value::as_array).map_or(String::new(), |c| c.iter().map(inline).collect()),
        }
    }
    fn lines(n: &Value, out: &mut Vec<String>) {
        if n.get("type").and_then(Value::as_str) == Some("image") {
            let alt = n.get("attrs").and_then(|a| a.get("alt")).and_then(Value::as_str).unwrap_or("");
            out.push(if alt.is_empty() { "[image]".into() } else { format!("[image: {alt}]") });
            return;
        }
        if matches!(n.get("type").and_then(Value::as_str), Some("paragraph" | "heading" | "title" | "codeBlock")) {
            out.push(inline(n));
        } else {
            for c in n.get("content").and_then(Value::as_array).into_iter().flatten() {
                lines(c, out);
            }
        }
    }
    doc.get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|b| {
            let mut v = Vec::new();
            lines(b, &mut v);
            v.join("\n")
        })
        .collect()
}

pub fn check_note(id: &str, title: &str, stored: &Value) -> NoteResult {
    let mut result = NoteResult { id: id.into(), title: title.into(), round_trip: Ok(()), text: Ok(()), opaque: 0, schema_invalid: None };
    let parsed: Node = match parse_doc(stored, title) {
        Ok(n) => n,
        Err(e) => {
            result.round_trip = Err(vec![format!("parse failed: {e}")]);
            result.text = Err(vec!["not parsed".into()]);
            return result;
        }
    };
    result.opaque = count_opaque(&parsed);
    result.schema_invalid = parsed.check().err().map(|e| e.to_string());
    let saved = to_saved_json(&parsed);
    // The app saves without a trailing empty line (`withoutLastLine`), so a stored doc that has one is not a fixed point of
    // its own save; compare against what saving the stored doc would give.
    let mut expected = stored.clone();
    if let Some(c) = expected.get_mut("content").and_then(Value::as_array_mut) {
        if c.len() > 2 && c.last().is_some_and(is_empty_line) {
            c.pop();
        }
    }
    let d = diff(&expected, &saved, 6);
    if !d.is_empty() {
        result.round_trip = Err(d);
    }

    let norm = normalized(stored, title);
    let mut problems = Vec::new();
    let (mine, theirs) = (text::textblocks(&parsed), duragon_core::doc::blocks(&norm));
    if mine.len() != theirs.len() || mine.iter().zip(&theirs).any(|(a, b)| a.text != b.text || a.heading != b.heading) {
        let i = mine.iter().zip(&theirs).position(|(a, b)| a.text != b.text || a.heading != b.heading).unwrap_or(mine.len().min(theirs.len()));
        problems.push(format!(
            "textblocks differ at {i} ({} vs {} blocks): editor {:?}, core {:?}",
            mine.len(),
            theirs.len(),
            mine.get(i).map(|b| (&b.text, b.heading)),
            theirs.get(i).map(|b| (&b.text, b.heading))
        ));
    }
    if text::plain(&parsed) != duragon_core::doc::plain_text(&norm) {
        problems.push("plain text differs from core::doc::plain_text".into());
    }
    let (mine_top, raw_top) = (text::block_texts(&parsed), raw_block_texts(&norm));
    problems.extend(compare_block_texts(&mine_top, &raw_top));
    if !problems.is_empty() {
        result.text = Err(problems);
    }
    result
}

pub struct Report {
    pub results: Vec<NoteResult>,
}

impl Report {
    pub fn total(&self) -> usize {
        self.results.len()
    }
    pub fn round_trip_ok(&self) -> usize {
        self.results.iter().filter(|r| r.round_trip.is_ok()).count()
    }
    pub fn text_ok(&self) -> usize {
        self.results.iter().filter(|r| r.text.is_ok()).count()
    }
    pub fn opaque(&self) -> usize {
        self.results.iter().map(|r| r.opaque).sum()
    }
    pub fn schema_invalid(&self) -> usize {
        self.results.iter().filter(|r| r.schema_invalid.is_some()).count()
    }
    pub fn all_ok(&self) -> bool {
        self.round_trip_ok() == self.total() && self.text_ok() == self.total()
    }
}

pub fn check_db(db: &duragon_core::db::Db) -> anyhow::Result<Report> {
    let mut results = Vec::new();
    for meta in db.list_notes()? {
        let note = db.get_note(&meta.id)?;
        results.push(check_note(&meta.id, &meta.title, &note.doc));
    }
    Ok(Report { results })
}

/// Where the editor's per-block text first differs from the port, if it does.
pub fn compare_block_texts(mine: &[String], theirs: &[String]) -> Option<String> {
    if mine == theirs {
        return None;
    }
    let i = mine.iter().zip(theirs).position(|(a, b)| a != b).unwrap_or(mine.len().min(theirs.len()));
    Some(format!("block_texts differ at {i}: editor {:?}, port {:?}", mine.get(i), theirs.get(i)))
}
