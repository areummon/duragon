//! Pure export and PDF HTML rendering helpers (design 3.3, synthesis amendment 8, spec 4.8 & 5.1).
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_json::Value;

use crate::theme::{to_hex, Theme};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExportFormat {
    Markdown,
    Docx,
    Pdf,
}

impl ExportFormat {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Docx => "docx",
            Self::Pdf => "pdf",
        }
    }
}

/// Writes `duragon_core::export::to_markdown_with(doc)` to `path`, and copies the images it links into an
/// `attachments/` folder beside it (made only when there are images).
pub fn export_note_markdown(doc: &Value, root: &Path, path: &Path) -> Result<()> {
    let links = duragon_core::export::ImageLinks { root, prefix: "attachments" };
    let md = duragon_core::export::to_markdown_with(doc, Some(links));
    std::fs::write(path, md.as_bytes())?;
    let folder = path.parent().unwrap_or_else(|| Path::new("."));
    duragon_core::export::copy_attachments(root, doc, &folder.join("attachments"))
}

/// Writes `duragon_core::export::to_docx(doc, root, path)`.
pub fn export_note_docx(doc: &Value, root: &Path, path: &Path) -> Result<()> {
    duragon_core::export::to_docx(doc, root, path)
}

/// Markdown-flavoured plain text for the clipboard, as `markdownish`:
/// marks are dropped, a heading takes one `#` per level, a note link reads as its title.
pub fn markdownish(doc: &Value) -> String {
    let mut out = Vec::new();
    for b in content(doc) {
        md(b, "", &mut out, None);
    }
    let mut text = String::new();
    let mut newlines = 0;
    for ch in out.join("\n").chars() {
        newlines = if ch == '\n' { newlines + 1 } else { 0 };
        if newlines <= 2 {
            text.push(ch);
        }
    }
    format!("{}\n", text.trim_matches(js_space))
}

/// What JavaScript's `trim` removes.
fn js_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

fn content(n: &Value) -> &[Value] {
    n.get("content").and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn attr<'a>(n: &'a Value, key: &str) -> Option<&'a Value> {
    n.get("attrs").and_then(|a| a.get(key)).filter(|v| !v.is_null())
}

/// JavaScript's `Number(attr ?? 1)`.
fn number_attr(n: &Value, key: &str) -> f64 {
    match attr(n, key) {
        None => 1.0,
        Some(Value::Number(v)) => v.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) if s.trim().is_empty() => 0.0,
        Some(Value::String(s)) => s.trim().parse().unwrap_or(f64::NAN),
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(_) => f64::NAN,
    }
}

fn js_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e21 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

fn inline_text(n: &Value) -> String {
    match n.get("type").and_then(Value::as_str) {
        Some("text") => n.get("text").and_then(Value::as_str).unwrap_or_default().to_string(),
        Some("hardBreak") => "\n".to_string(),
        Some("noteLink") => attr(n, "title").and_then(Value::as_str).unwrap_or_default().to_string(),
        _ => content(n).iter().map(inline_text).collect(),
    }
}

fn md(n: &Value, indent: &str, out: &mut Vec<String>, counter: Option<&mut f64>) {
    match n.get("type").and_then(Value::as_str).unwrap_or_default() {
        "title" => out.extend([format!("# {}", inline_text(n)), String::new()]),
        "heading" => {
            let level = number_attr(n, "level");
            let hashes = if level.is_finite() && level >= 0.0 { "#".repeat(level as usize) } else { String::new() };
            out.extend([format!("{hashes} {}", inline_text(n)), String::new()]);
        }
        "paragraph" => out.extend([format!("{indent}{}", inline_text(n)), String::new()]),
        "codeBlock" => {
            let lang = attr(n, "language").and_then(Value::as_str).unwrap_or_default();
            out.extend([format!("```{lang}"), inline_text(n), "```".into(), String::new()]);
        }
        "image" => out.extend([duragon_core::doc::image_text(n), String::new()]),
        "horizontalRule" => out.extend(["---".into(), String::new()]),
        "blockquote" => {
            let mut inner = Vec::new();
            for c in content(n) {
                md(c, "", &mut inner, None);
            }
            if inner.last().is_some_and(String::is_empty) {
                inner.pop();
            }
            out.extend(inner.iter().map(|l| format!("> {l}").trim_end_matches(js_space).to_string()));
            out.push(String::new());
        }
        ty @ ("bulletList" | "orderedList") => {
            let mut c = number_attr(n, "start");
            for li in content(n) {
                md(li, indent, out, (ty == "orderedList").then_some(&mut c));
            }
            out.push(String::new());
        }
        "listItem" => {
            let bullet = match counter {
                Some(c) => {
                    let b = format!("{}. ", js_number(*c));
                    *c += 1.0;
                    b
                }
                None => "- ".into(),
            };
            let (first, rest) = content(n).split_first().map_or((None, &[][..]), |(f, r)| (Some(f), r));
            out.push(format!("{indent}{bullet}{}", first.map(inline_text).unwrap_or_default()));
            for c in rest {
                let ty = c.get("type").and_then(Value::as_str);
                if matches!(ty, Some("bulletList" | "orderedList")) {
                    let mut nested = Vec::new();
                    md(c, &format!("{indent}  "), &mut nested, None);
                    out.extend(nested.into_iter().filter(|l| !l.is_empty()));
                } else {
                    out.push(format!("{indent}  {}", inline_text(c)));
                }
            }
        }
        _ => {
            for c in content(n) {
                md(c, indent, out, None);
            }
        }
    }
}

/// Renders a self-contained styled HTML document matching Duragon's typography and colors
/// for browser print-to-PDF (synthesis amendment 8).
pub fn render_pdf_html(title: &str, doc: &Value, root: &Path, theme: &Theme) -> String {
    let page_title = if title.trim().is_empty() { "Untitled" } else { title.trim() };
    let paper = to_hex(theme.c.paper);
    let ink = to_hex(theme.c.ink);
    let graphite = to_hex(theme.c.graphite);
    let faint = to_hex(theme.c.faint);
    let rule = to_hex(theme.c.rule);
    let code_bg = to_hex(theme.c.code);

    let mut body_html = String::new();
    if let Some(nodes) = doc.get("content").and_then(Value::as_array) {
        for node in nodes {
            render_block(node, root, &mut body_html);
        }
    }
    if body_html.is_empty() {
        let _ = write!(body_html, "<h1 class=\"note-title\">{}</h1>", escape_html(page_title));
    }

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title_esc}</title>
<style>
  :root {{
    --paper: {paper};
    --ink: {ink};
    --graphite: {graphite};
    --faint: {faint};
    --rule: {rule};
    --code: {code_bg};
  }}
  * {{ box-sizing: border-box; }}
  html, body {{
    margin: 0;
    padding: 0;
    background: var(--paper);
    color: var(--ink);
    font-family: "Alegreya", Georgia, "Times New Roman", serif;
    font-size: 16px;
    line-height: 1.65;
    -webkit-font-smoothing: antialiased;
  }}
  main {{
    max-width: 680px;
    margin: 48px auto;
    padding: 0 24px 64px;
  }}
  h1.note-title {{
    font-family: "Alegreya SC", "Alegreya", Georgia, serif;
    font-size: 32px;
    font-weight: 600;
    line-height: 1.2;
    letter-spacing: -0.02em;
    margin: 0 0 20px;
  }}
  h1, h2, h3, h4 {{
    font-family: "Alegreya SC", "Alegreya", Georgia, serif;
    font-weight: 600;
    line-height: 1.3;
    letter-spacing: -0.015em;
    margin: 1.4em 0 0.45em;
  }}
  h1 {{ font-size: 24px; }}
  h2 {{ font-size: 20px; }}
  h3 {{ font-size: 17px; }}
  h4 {{ font-size: 15px; color: var(--graphite); }}
  p {{ margin: 0 0 12px; }}
  blockquote {{
    margin: 14px 0;
    padding: 2px 0 2px 16px;
    border-left: 1.5px solid var(--rule);
    color: var(--graphite);
  }}
  ul, ol {{ margin: 8px 0 14px; padding-left: 24px; }}
  li {{ margin: 4px 0; }}
  code {{
    font-family: "Courier Prime", ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 0.86em;
    background: var(--code);
    padding: 0.1em 0.35em;
    border-radius: 4px;
  }}
  pre {{
    margin: 14px 0;
    padding: 14px 16px;
    background: var(--code);
    border-radius: 10px;
    overflow-x: auto;
    line-height: 1.55;
  }}
  pre code {{
    background: transparent;
    padding: 0;
    font-size: 13.5px;
  }}
  img {{ max-width: 100%; height: auto; }}
  .missing-image {{ color: var(--faint); font-style: italic; }}
  hr {{
    border: 0;
    border-top: 1.5px solid var(--rule);
    margin: 24px 0;
  }}
  .note-link {{
    color: var(--graphite);
    text-decoration: underline;
    text-decoration-color: var(--rule);
    text-underline-offset: 3px;
  }}
  @media print {{
    html, body {{ background: #ffffff; color: #000000; }}
    main {{ margin: 0 auto; padding: 0; max-width: none; }}
  }}
</style>
</head>
<body>
<main>
{body_html}
</main>
<script>window.addEventListener('load', () => window.print());</script>
</body>
</html>
"#,
        title_esc = escape_html(page_title),
    )
}

/// Writes the rendered PDF HTML to a temporary `.html` file and returns its path.
pub fn write_pdf_html_temp(title: &str, doc: &Value, root: &Path, theme: &Theme) -> Result<PathBuf> {
    let html = render_pdf_html(title, doc, root, theme);
    let safe = sanitize_filename(title);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("duragon-{safe}-{stamp}.html"));
    std::fs::write(&path, html.as_bytes())?;
    Ok(path)
}

pub fn sanitize_filename(raw: &str) -> String {
    let mut out: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '-'
            } else {
                c
            }
        })
        .collect();
    out = out.trim_matches(|c: char| c.is_whitespace() || c == '.').to_string();
    if out.is_empty() {
        "Untitled".to_string()
    } else {
        out
    }
}

fn render_block(node: &Value, root: &Path, out: &mut String) {
    let ty = node.get("type").and_then(Value::as_str).unwrap_or("");
    let children = node.get("content").and_then(Value::as_array);
    match ty {
        "title" => {
            out.push_str("<h1 class=\"note-title\">");
            if let Some(ch) = children {
                render_inlines(ch, out);
            }
            out.push_str("</h1>\n");
        }
        "paragraph" => {
            out.push_str("<p>");
            if let Some(ch) = children {
                render_inlines(ch, out);
            }
            out.push_str("</p>\n");
        }
        "heading" => {
            let level = node
                .get("attrs")
                .and_then(|a| a.get("level"))
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .clamp(1, 4);
            let _ = write!(out, "<h{level}>");
            if let Some(ch) = children {
                render_inlines(ch, out);
            }
            let _ = writeln!(out, "</h{level}>");
        }
        "blockquote" => {
            out.push_str("<blockquote>\n");
            if let Some(ch) = children {
                for child in ch {
                    render_block(child, root, out);
                }
            }
            out.push_str("</blockquote>\n");
        }
        "bulletList" => {
            out.push_str("<ul>\n");
            if let Some(ch) = children {
                for child in ch {
                    render_block(child, root, out);
                }
            }
            out.push_str("</ul>\n");
        }
        "orderedList" => {
            let start = node.get("attrs").and_then(|a| a.get("start")).and_then(Value::as_u64).unwrap_or(1);
            if start != 1 {
                let _ = writeln!(out, "<ol start=\"{start}\">");
            } else {
                out.push_str("<ol>\n");
            }
            if let Some(ch) = children {
                for child in ch {
                    render_block(child, root, out);
                }
            }
            out.push_str("</ol>\n");
        }
        "listItem" => {
            out.push_str("<li>");
            if let Some(ch) = children {
                for child in ch {
                    render_block(child, root, out);
                }
            }
            out.push_str("</li>\n");
        }
        "codeBlock" => {
            let lang = node.get("attrs").and_then(|a| a.get("language")).and_then(Value::as_str);
            match lang.filter(|l| !l.is_empty()) {
                Some(l) => {
                    let _ = write!(out, "<pre><code class=\"language-{}\">", escape_html(l));
                }
                None => out.push_str("<pre><code>"),
            }
            if let Some(ch) = children {
                for child in ch {
                    if let Some(t) = child.get("text").and_then(Value::as_str) {
                        out.push_str(&escape_html(t));
                    }
                }
            }
            out.push_str("</code></pre>\n");
        }
        "image" => {
            let alt = escape_html(n_alt(node));
            let src = attr_str(node, "id")
                .zip(attr_str(node, "ext"))
                .and_then(|(id, ext)| duragon_core::attachments::path(root, id, ext))
                .filter(|p| p.is_file());
            match src {
                Some(p) => {
                    let _ = writeln!(out, "<p><img src=\"{}\" alt=\"{alt}\"></p>", file_url(&p));
                }
                None => {
                    let _ = writeln!(out, "<p class=\"missing-image\">{}</p>", escape_html(&duragon_core::doc::image_text(node)));
                }
            }
        }
        "horizontalRule" => out.push_str("<hr>\n"),
        _ => {
            if let Some(ch) = children {
                for child in ch {
                    render_block(child, root, out);
                }
            }
        }
    }
}

fn render_inlines(nodes: &[Value], out: &mut String) {
    for node in nodes {
        let ty = node.get("type").and_then(Value::as_str).unwrap_or("");
        match ty {
            "text" => {
                let text = escape_html(node.get("text").and_then(Value::as_str).unwrap_or(""));
                let marks = node.get("marks").and_then(Value::as_array);
                let mut wrapped = text;
                if let Some(marks) = marks {
                    for mark in marks {
                        let mty = mark.get("type").and_then(Value::as_str).unwrap_or("");
                        wrapped = match mty {
                            "bold" => format!("<strong>{wrapped}</strong>"),
                            "italic" => format!("<em>{wrapped}</em>"),
                            "underline" => format!("<u>{wrapped}</u>"),
                            "strike" => format!("<s>{wrapped}</s>"),
                            "code" => format!("<code>{wrapped}</code>"),
                            _ => wrapped,
                        };
                    }
                }
                out.push_str(&wrapped);
            }
            "hardBreak" => out.push_str("<br>"),
            "noteLink" => {
                let label = node
                    .get("attrs")
                    .and_then(|a| a.get("title"))
                    .and_then(Value::as_str)
                    .unwrap_or("Untitled");
                let _ = write!(out, "<span class=\"note-link\">{}</span>", escape_html(label));
            }
            _ => {}
        }
    }
}

fn n_alt(node: &Value) -> &str {
    attr_str(node, "alt").unwrap_or("")
}

fn attr_str<'a>(n: &'a Value, key: &str) -> Option<&'a str> {
    n.get("attrs")?.get(key)?.as_str()
}

/// `file:///...` for an absolute path, with everything outside the URL-safe set percent-encoded.
fn file_url(p: &Path) -> String {
    #[cfg(unix)]
    let (path, keep_colon) = {
        use std::os::unix::ffi::OsStrExt;
        (p.as_os_str().as_bytes().to_vec(), false)
    };
    #[cfg(windows)]
    let (path, keep_colon) = {
        let mut s = p.to_string_lossy().replace('\\', "/");
        if !s.starts_with('/') {
            s.insert(0, '/');
        }
        (s.into_bytes(), true)
    };
    let mut s = String::from("file://");
    for b in path {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') || (keep_colon && b == b':') {
            s.push(b as char);
        } else {
            let _ = write!(s, "%{b:02X}");
        }
    }
    s
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn file_url_percent_encodes_unix_path_bytes() {
        assert_eq!(super::file_url(std::path::Path::new("/tmp/a b/é.png")), "file:///tmp/a%20b/%C3%A9.png");
    }

    #[cfg(windows)]
    #[test]
    fn file_url_turns_drive_path_into_file_url() {
        assert_eq!(super::file_url(std::path::Path::new(r"C:\a b\x.png")), "file:///C:/a%20b/x.png");
    }

    /// Expected strings come from master's `markdownish` under node: `tests/fixtures/markdownish_oracle.sh`.
    #[test]
    fn markdownish_matches_master_byte_for_byte() {
        let docs: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../tests/fixtures/markdownish_docs.json")).expect("docs");
        let expected: Vec<String> =
            serde_json::from_str(include_str!("../../tests/fixtures/markdownish_expected.json")).expect("expected");
        assert_eq!(docs.len(), expected.len());
        for (doc, want) in docs.iter().zip(&expected) {
            assert_eq!(&super::markdownish(doc), want);
        }
    }

    #[test]
    fn pdf_html_uses_greene_typography_and_rules() {
        let t = crate::theme::Theme::resolve(&crate::theme::ThemeInputs::default(), false);
        let doc = serde_json::json!({ "type": "doc", "content": [] });
        let html = super::render_pdf_html("Note", &doc, std::path::Path::new("/nonexistent"), &t);
        assert!(html.contains("\"Alegreya\""), "body font should be Alegreya");
        assert!(html.contains("\"Alegreya SC\""), "heading font should be Alegreya SC");
        assert!(html.contains("\"Courier Prime\""), "code font should be Courier Prime");
        assert!(html.contains("max-width: 680px"), "column width should be 680px");
        assert!(html.contains("1.5px solid var(--rule)"), "rule border should be 1.5px");
        assert!(html.contains("background: #ffffff; color: #000000;"), "print colors should be #ffffff/#000000");
        assert!(!html.contains("Instrument Sans"));
        assert!(!html.contains("JetBrains Mono"));
        assert!(!html.contains("#1d1c1a"));
    }
}
