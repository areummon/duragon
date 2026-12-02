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

/// Writes `duragon_core::export::to_markdown(doc)` to `path`.
pub fn export_note_markdown(doc: &Value, path: &Path) -> Result<()> {
    let md = duragon_core::export::to_markdown(doc);
    std::fs::write(path, md.as_bytes())?;
    Ok(())
}

/// Writes `duragon_core::export::to_docx(doc, path)`.
pub fn export_note_docx(doc: &Value, path: &Path) -> Result<()> {
    duragon_core::export::to_docx(doc, path)
}

/// Renders a self-contained styled HTML document matching Duragon's typography and colors
/// for browser print-to-PDF (synthesis amendment 8).
pub fn render_pdf_html(title: &str, doc: &Value, theme: &Theme) -> String {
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
            render_block(node, &mut body_html);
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
    font-family: "Instrument Sans", -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
    font-size: 16px;
    line-height: 1.65;
    -webkit-font-smoothing: antialiased;
  }}
  main {{
    max-width: 690px;
    margin: 48px auto;
    padding: 0 24px 64px;
  }}
  h1.note-title {{
    font-size: 32px;
    font-weight: 600;
    line-height: 1.2;
    letter-spacing: -0.02em;
    margin: 0 0 20px;
  }}
  h1, h2, h3, h4 {{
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
    border-left: 2px solid var(--rule);
    color: var(--graphite);
  }}
  ul, ol {{ margin: 8px 0 14px; padding-left: 24px; }}
  li {{ margin: 4px 0; }}
  code {{
    font-family: "JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, monospace;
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
  hr {{
    border: 0;
    border-top: 1px solid var(--rule);
    margin: 24px 0;
  }}
  .note-link {{
    color: var(--graphite);
    text-decoration: underline;
    text-decoration-color: var(--rule);
    text-underline-offset: 3px;
  }}
  @media print {{
    html, body {{ background: #ffffff; color: #1d1c1a; }}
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
pub fn write_pdf_html_temp(title: &str, doc: &Value, theme: &Theme) -> Result<PathBuf> {
    let html = render_pdf_html(title, doc, theme);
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

fn render_block(node: &Value, out: &mut String) {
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
                    render_block(child, out);
                }
            }
            out.push_str("</blockquote>\n");
        }
        "bulletList" => {
            out.push_str("<ul>\n");
            if let Some(ch) = children {
                for child in ch {
                    render_block(child, out);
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
                    render_block(child, out);
                }
            }
            out.push_str("</ol>\n");
        }
        "listItem" => {
            out.push_str("<li>");
            if let Some(ch) = children {
                for child in ch {
                    render_block(child, out);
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
        "horizontalRule" => out.push_str("<hr>\n"),
        _ => {
            if let Some(ch) = children {
                for child in ch {
                    render_block(child, out);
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
