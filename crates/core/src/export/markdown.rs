use std::fmt::Write as _;

use serde_json::Value;
use std::path::Path;

use crate::attachments;
use crate::doc::image_text;

/// Where exported images are linked to: `prefix` is the relative folder holding the files (`attachments`,
/// `../attachments`), `root` the data root they are read from. An image whose file is missing stays as text.
#[derive(Clone, Copy)]
pub struct ImageLinks<'a> {
    pub root: &'a Path,
    pub prefix: &'a str,
}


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

fn write_blocks(nodes: &[Value], sep: &str, links: Option<ImageLinks>, out: &mut String) -> bool {
    let mut wrote = false;
    for n in nodes {
        let before = out.len();
        if wrote {
            out.push_str(sep);
        }
        if write_block(n, links, out) {
            wrote = true;
        } else {
            out.truncate(before);
        }
    }
    wrote
}

fn write_block(n: &Value, links: Option<ImageLinks>, out: &mut String) -> bool {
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
            write_list(n, false, links, out);
            true
        }
        "orderedList" => {
            write_list(n, true, links, out);
            true
        }
        "blockquote" => {
            let mut inner = String::new();
            write_blocks(children(n), "\n\n", links, &mut inner);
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
        "image" => {
            write_image(n, links, out);
            true
        }
        "horizontalRule" => {
            out.push_str("---");
            true
        }
        _ => write_blocks(children(n), "\n\n", links, out),
    }
}

fn write_list(n: &Value, ordered: bool, links: Option<ImageLinks>, out: &mut String) {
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
        write_blocks(children(item), "\n", links, &mut body);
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

/// An image whose file is there becomes `![alt](prefix/id.ext)`; without `links`, or without the file, it is the
/// `[image: alt]` text every other reader of a note sees.
fn write_image(n: &Value, links: Option<ImageLinks>, out: &mut String) {
    let link = links.and_then(|l| {
        let (id, ext) = (attr_str(n, "id")?, attr_str(n, "ext")?);
        attachments::path(l.root, id, ext).filter(|p| p.is_file())?;
        Some(format!("{}/{id}.{ext}", l.prefix))
    });
    let Some(link) = link else {
        out.push_str(&image_text(n));
        return;
    };
    out.push_str("![");
    for c in attr_str(n, "alt").unwrap_or("").chars() {
        match c {
            '\\' | '[' | ']' => {
                out.push('\\');
                out.push(c);
            }
            '\n' | '\r' => out.push(' '),
            _ => out.push(c),
        }
    }
    out.push_str("](");
    if link.contains([' ', '(', ')']) {
        out.push('<');
        out.push_str(&link);
        out.push('>');
    } else {
        out.push_str(&link);
    }
    out.push(')');
}

pub fn to_markdown(doc: &Value) -> String {
    to_markdown_with(doc, None)
}

/// `to_markdown` with image blocks linked into the folder `links` names.
pub fn to_markdown_with(doc: &Value, links: Option<ImageLinks>) -> String {
    let mut s = String::new();
    write_blocks(children(doc), "\n\n", links, &mut s);
    s.push('\n');
    s
}

/// Copies the attachment files `doc` shows into `dest`, creating it only when there is something to copy, and
/// skipping files that are missing (their blocks were exported as text). Names are `id.ext` from `attachments::path`,
/// so nothing can land outside `dest`.
pub fn copy_attachments(root: &Path, doc: &Value, dest: &Path) -> anyhow::Result<()> {
    for (id, ext) in crate::doc::image_refs(doc) {
        let Some(src) = attachments::path(root, &id, &ext).filter(|p| p.is_file()) else { continue };
        std::fs::create_dir_all(dest)?;
        let target = dest.join(format!("{id}.{ext}"));
        if !target.exists() {
            std::fs::copy(src, target)?;
        }
    }
    Ok(())
}
