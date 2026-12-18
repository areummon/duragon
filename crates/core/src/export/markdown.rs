use std::fmt::Write as _;

use serde_json::Value;

use crate::doc::children;

fn kind(n: &Value) -> &str {
    n.get("type").and_then(Value::as_str).unwrap_or("")
}

fn attr_str<'a>(n: &'a Value, key: &str) -> Option<&'a str> {
    n.get("attrs")?.get(key)?.as_str()
}

fn write_inline(nodes: &[Value], out: &mut String) {
    for n in nodes {
        match kind(n) {
            "text" => write_marked(n, out),
            "hardBreak" => out.push_str("  \n"),
            "noteLink" => {
                out.push_str("[[");
                out.push_str(attr_str(n, "title").unwrap_or(""));
                out.push_str("]]");
            }
            _ => write_inline(children(n), out),
        }
    }
}

fn write_marked(n: &Value, out: &mut String) {
    let text = n.get("text").and_then(Value::as_str).unwrap_or("");
    let marks = n.get("marks").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    for m in marks.iter().rev() {
        match kind(m) {
            "code" => out.push('`'),
            "bold" => out.push_str("**"),
            "italic" => out.push('*'),
            "strike" => out.push_str("~~"),
            "link" => out.push('['),
            _ => {}
        }
    }
    out.push_str(text);
    for m in marks {
        match kind(m) {
            "code" => out.push('`'),
            "bold" => out.push_str("**"),
            "italic" => out.push('*'),
            "strike" => out.push_str("~~"),
            "link" => {
                out.push_str("](");
                out.push_str(attr_str(m, "href").unwrap_or(""));
                out.push(')');
            }
            _ => {}
        }
    }
}

fn write_blocks(nodes: &[Value], sep: &str, out: &mut String) -> bool {
    let mut wrote = false;
    for n in nodes {
        let before = out.len();
        if wrote {
            out.push_str(sep);
        }
        if write_block(n, out) {
            wrote = true;
        } else {
            out.truncate(before);
        }
    }
    wrote
}

fn write_block(n: &Value, out: &mut String) -> bool {
    match kind(n) {
        "title" => {
            out.push_str("# ");
            write_inline(children(n), out);
            true
        }
        "heading" => {
            let level = n.get("attrs").and_then(|a| a.get("level")).and_then(Value::as_u64).unwrap_or(2);
            // The title is the h1, so document headings start one level lower.
            let count = (level + 1).min(6) as usize;
            for _ in 0..count {
                out.push('#');
            }
            out.push(' ');
            write_inline(children(n), out);
            true
        }
        "paragraph" => {
            write_inline(children(n), out);
            true
        }
        "bulletList" => {
            write_list(n, false, out);
            true
        }
        "orderedList" => {
            write_list(n, true, out);
            true
        }
        "blockquote" => {
            let mut inner = String::new();
            write_blocks(children(n), "\n\n", &mut inner);
            for (i, line) in inner.lines().enumerate() {
                if i > 0 {
                    out.push('\n');
                }
                if line.is_empty() {
                    out.push('>');
                } else {
                    out.push_str("> ");
                    out.push_str(line);
                }
            }
            true
        }
        "codeBlock" => {
            let lang = attr_str(n, "language").unwrap_or("");
            out.push_str("```");
            out.push_str(lang);
            out.push('\n');
            for c in children(n) {
                if let Some(t) = c.get("text").and_then(Value::as_str) {
                    out.push_str(t);
                }
            }
            out.push_str("\n```");
            true
        }
        "horizontalRule" => {
            out.push_str("---");
            true
        }
        _ => write_blocks(children(n), "\n\n", out),
    }
}

fn write_list(n: &Value, ordered: bool, out: &mut String) {
    let start = n.get("attrs").and_then(|a| a.get("start")).and_then(Value::as_u64).unwrap_or(1);
    let mut body = String::new();
    let mut marker = String::new();
    for (i, item) in children(n).iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        marker.clear();
        if ordered {
            let _ = write!(marker, "{}. ", start + i as u64);
        } else {
            marker.push_str("- ");
        }
        body.clear();
        write_blocks(children(item), "\n", &mut body);
        for (j, line) in body.lines().enumerate() {
            if j > 0 {
                out.push('\n');
                for _ in 0..marker.len() {
                    out.push(' ');
                }
            } else {
                out.push_str(&marker);
            }
            out.push_str(line);
        }
    }
}

pub fn to_markdown(doc: &Value) -> String {
    let mut s = String::new();
    write_blocks(children(doc), "\n\n", &mut s);
    s.push('\n');
    s
}
