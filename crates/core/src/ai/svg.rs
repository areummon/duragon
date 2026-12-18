//! Allow-list SVG sanitizer for model-generated drawings.
use roxmltree::{Document, Node, NodeType};

const ELEMENTS: &[&str] = &[
    "svg", "g", "path", "line", "polyline", "polygon", "rect", "circle", "ellipse", "text", "tspan",
];

const ATTRIBUTES: &[&str] = &[
    "viewBox", "x", "y", "x1", "y1", "x2", "y2", "cx", "cy", "r", "rx", "ry", "width", "height",
    "d", "points", "transform", "text-anchor", "dominant-baseline", "style", "data-step",
    "data-caption", "font-size", "stroke-width", "stroke-dasharray", "opacity", "fill", "stroke",
    "stroke-linecap", "stroke-linejoin", "font-family", "font-weight", "font-style", "marker-start",
    "marker-end",
];

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const ARROWS: &[&str] = &["url(#arrow)", "url(#arrow-quiet)"];

fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

fn contains_ascii_ci(haystack: &str, needle: &[u8]) -> bool {
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

fn unsafe_value(v: &str) -> bool {
    const BAD: [&[u8]; 6] = [
        b"url(",
        b"expression",
        b"javascript:",
        b"@import",
        b"-moz-binding",
        b"behavior",
    ];
    BAD.iter().any(|bad| contains_ascii_ci(v, bad))
}

fn write_clean_style(style: &str, out: &mut String) {
    let mut first = true;
    for decl in style.split(';').map(str::trim) {
        if decl.is_empty() || unsafe_value(decl) {
            continue;
        }
        if !first {
            out.push(';');
        }
        first = false;
        escape(decl, out);
    }
}

fn write(node: Node, out: &mut String, root: bool) {
    let name = node.tag_name().name();
    if !ELEMENTS.contains(&name) {
        return;
    }
    out.push('<');
    out.push_str(name);
    if root {
        out.push_str(" xmlns=\"");
        out.push_str(SVG_NS);
        out.push('"');
    }
    for a in node.attributes() {
        if a.namespace().is_some() || !ATTRIBUTES.contains(&a.name()) {
            continue;
        }
        let attr_name = a.name();
        let attr_val = a.value();
        if attr_name == "style" {
            out.push_str(" style=\"");
            write_clean_style(attr_val, out);
            out.push('"');
            continue;
        }
        if attr_name.starts_with("marker-") {
            // The only markers are the arrowheads the renderer supplies; any other reference is dropped.
            if !ARROWS.contains(&attr_val) {
                continue;
            }
        } else if unsafe_value(attr_val) {
            continue;
        }
        out.push(' ');
        out.push_str(attr_name);
        out.push_str("=\"");
        escape(attr_val, out);
        out.push('"');
    }
    out.push('>');
    for child in node.children() {
        match child.node_type() {
            NodeType::Element => write(child, out, false),
            NodeType::Text if matches!(name, "text" | "tspan") => {
                escape(child.text().unwrap_or(""), out);
            }
            _ => {}
        }
    }
    out.push_str("</");
    out.push_str(name);
    out.push('>');
}

/// More than a drawing needs. The parser and `write` recurse into each element, so nesting costs stack.
const MAX_DEPTH: usize = 64;

/// Whether elements nest past `MAX_DEPTH`. It reads markup the way the parser does, up to where the parser would refuse it.
fn too_deep(mut rest: &str) -> bool {
    let mut depth = 0usize;
    while let Some(at) = rest.find('<') {
        rest = &rest[at..];
        let verbatim = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")];
        if let Some((open, close)) = verbatim.into_iter().find(|(open, _)| rest.starts_with(open)) {
            let Some(end) = rest[open.len()..].find(close) else { return false };
            rest = &rest[open.len() + end + close.len()..];
            continue;
        }
        let mut quote = None;
        let Some(end) = rest.bytes().position(|b| {
            match quote {
                Some(q) if b == q => quote = None,
                None if matches!(b, b'"' | b'\'') => quote = Some(b),
                _ => {}
            }
            quote.is_none() && b == b'>'
        }) else {
            return false;
        };
        let tag = &rest[..end];
        if tag.starts_with("</") {
            depth = depth.saturating_sub(1);
        } else if !tag.ends_with('/') {
            depth += 1;
            if depth > MAX_DEPTH {
                return true;
            }
        }
        rest = &rest[end + 1..];
    }
    false
}

/// Returns a re-serialized, allow-listed SVG, or an error when the input is not an SVG document.
pub fn sanitize(input: &str) -> Result<String, String> {
    if too_deep(input) {
        return Err("elements nest too deep".into());
    }
    let doc = Document::parse(input.trim()).map_err(|e| format!("invalid SVG: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" {
        return Err("root element is not <svg>".into());
    }
    let mut out = String::with_capacity(input.len());
    write(root, &mut out, true);
    Ok(out)
}
