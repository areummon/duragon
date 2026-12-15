//! `InkText` renderer (`src/lib/components/InkText.svelte`, `src/lib/rich.ts`, spec 3.6 & 3.10).
//!
//! Parses model replies into paragraphs (prose + inline code + inline math), fenced code blocks
//! (syntax highlighted via `editor::code`), and display math blocks (rendered via `editor::math`).
//! Fresh messages animate word by word (19ms stagger, 640ms `Ease::Ink`, sepia-to-riddle color
//! shift), respecting `reduced_motion`. Formula symbols explained by the model get dotted underlines,
//! hover tooltips, and click-to-ask handlers.
use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex};

use crate::ui::KeyStop;
use duragon_core::model::Symbol;
use gpui_kit::*;

use crate::cursors;
use crate::editor::code;
use crate::editor::math::{render_math, render_math_svg, SymbolBox, MARKER_RED};
use crate::motion::Ease;
use crate::theme::{self, theme, TextColor, Theme};
use crate::ui::{self, icon, r, Icon};

const INK_WORD_STAGGER_MS: f32 = 19.0;
const INK_WORD_DURATION_MS: f32 = 640.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    Code(String),
    Math(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Para(Vec<Inline>),
    Code { lang: String, code: String },
    Math { tex: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MathRange {
    pub from: usize,
    pub to: usize,
    pub tex: String,
    pub display: bool,
}

/// Located symbol bounding box in logical formula image pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct LocatedSymbol {
    pub index: usize,
    pub tex: String,
    pub meaning: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Height of the symbol tip: 12.5px text at 1.4 line height plus 4px padding top and bottom.
const SYMBOL_TIP_HEIGHT: f32 = 26.0;
const SYMBOL_TIP_MAX_WIDTH: f32 = 240.0;

/// RaTeX em per body em. Its KaTeX glyphs have a taller x-height than Alegreya, so an em-for-em render reads about a
/// fifth too large beside the prose; these bring the x-heights level.
const INLINE_MATH_EM: f32 = 0.86;
const DISPLAY_MATH_EM: f32 = 0.9;

/// Follow-up prompt when the writer clicks an explained formula symbol (`symbolTip.ts:129`).
pub fn ask_about_symbol(symbol: &Symbol) -> String {
    format!("Explain ${}$ in more detail: what does it represent here?", symbol.tex)
}

fn closing(text: &str, close: &str, from: usize, stop_at_newline: bool) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\\' {
            if text[i..].starts_with(close) {
                return Some(i);
            }
            i += 1;
            if i < bytes.len() {
                let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
                i += ch_len;
            }
            continue;
        }
        if stop_at_newline && c == b'\n' {
            return None;
        }
        if text[i..].starts_with(close) {
            return Some(i);
        }
        i += text[i..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

/// Finds `$$...$$`, `\[...\]`, `$...$`, and `\(...\)` math spans (`src/lib/rich.ts:115-159`).
pub fn find_math(text: &str) -> Vec<MathRange> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\\' {
            let next = bytes.get(i + 1).copied();
            if matches!(next, Some(b'(' | b'[')) {
                let is_display = next == Some(b'[');
                let close = if is_display { "\\]" } else { "\\)" };
                if let Some(end) = closing(text, close, i + 2, !is_display) {
                    let tex = text[i + 2..end].trim();
                    if !tex.is_empty() {
                        out.push(MathRange { from: i, to: end + 2, tex: tex.to_string(), display: is_display });
                        i = end + 2;
                        continue;
                    }
                }
            }
            i += 1;
            if i < bytes.len() {
                i += text[i..].chars().next().map_or(1, char::len_utf8);
            }
            continue;
        }
        if c != b'$' {
            i += text[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        if bytes.get(i + 1) == Some(&b'$') {
            if let Some(end) = closing(text, "$$", i + 2, false) {
                let tex = text[i + 2..end].trim();
                if !tex.is_empty() {
                    out.push(MathRange { from: i, to: end + 2, tex: tex.to_string(), display: true });
                    i = end + 2;
                    continue;
                }
            }
            i += 2;
            continue;
        }
        if let Some(end) = closing(text, "$", i + 1, true) {
            let next_after_open = text[i + 1..].chars().next();
            let prev_before_close = text[i + 1..end].chars().next_back();
            let next_after_close = text[end + 1..].chars().next();
            let valid = end > i + 1
                && next_after_open.is_some_and(|ch| !ch.is_whitespace())
                && prev_before_close.is_some_and(|ch| !ch.is_whitespace())
                && !next_after_close.is_some_and(|ch| ch.is_ascii_digit());
            if valid {
                out.push(MathRange {
                    from: i,
                    to: end + 1,
                    tex: text[i + 1..end].to_string(),
                    display: false,
                });
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn parse_fence_open(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix("```")?;
    let lang = rest.trim();
    if lang.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '#' | '.' | '-')) {
        Some(lang.to_ascii_lowercase())
    } else {
        None
    }
}

fn is_fence_close(line: &str) -> bool {
    line.trim() == "```"
}

/// Parses a model reply into blocks (`src/lib/rich.ts:165-188`).
pub fn parse_reply(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut para: Vec<&str> = Vec::new();
    let flush = |para: &mut Vec<&str>, blocks: &mut Vec<Block>| {
        if !para.is_empty() {
            let joined = para.join("\n");
            blocks.extend(parse_paragraph(&joined));
            para.clear();
        }
    };
    let lines: Vec<&str> = text.split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        if let Some(lang) = parse_fence_open(lines[i]) {
            flush(&mut para, &mut blocks);
            let mut code_lines = Vec::new();
            i += 1;
            while i < lines.len() && !is_fence_close(lines[i]) {
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(Block::Code { lang, code: code_lines.join("\n") });
        } else if lines[i].trim().is_empty() {
            flush(&mut para, &mut blocks);
        } else {
            para.push(lines[i]);
        }
        i += 1;
    }
    flush(&mut para, &mut blocks);
    blocks
}

fn parse_paragraph(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut inlines: Vec<Inline> = Vec::new();

    let push_inline = |inlines: &mut Vec<Inline>, kind: u8, s: &str| {
        let s = if kind == 0 { s.replace("\\$", "$") } else { s.to_string() };
        if s.is_empty() {
            return;
        }
        match kind {
            0 => inlines.push(Inline::Text(s)),
            1 => inlines.push(Inline::Code(s)),
            _ => inlines.push(Inline::Math(s)),
        }
    };

    let end_para = |inlines: &mut Vec<Inline>, blocks: &mut Vec<Block>| {
        if let Some(Inline::Text(s)) = inlines.first_mut() {
            *s = s.trim_start().to_string();
        }
        if let Some(Inline::Text(s)) = inlines.last_mut() {
            *s = s.trim_end().to_string();
        }
        inlines.retain(|x| match x {
            Inline::Text(s) | Inline::Code(s) | Inline::Math(s) => !s.is_empty(),
        });
        if !inlines.is_empty() {
            blocks.push(Block::Para(std::mem::take(inlines)));
        }
    };

    let trimmed = text.trim();
    let mut pos = 0;
    let bytes = trimmed.as_bytes();
    while pos < bytes.len() {
        // Scan for inline backtick code spans (no newlines inside).
        let mut next_tick = None;
        for (j, &b) in bytes[pos..].iter().enumerate() {
            if b == b'`' {
                next_tick = Some(pos + j);
                break;
            }
        }
        if let Some(start) = next_tick {
            if let Some(rel_end) = trimmed[start + 1..].find(['`', '\n']) {
                let end = start + 1 + rel_end;
                if bytes[end] == b'`' && end > start + 1 {
                    // Process plain segment before backtick for math.
                    push_math_and_text(&trimmed[pos..start], &mut inlines, &mut blocks, &push_inline, &end_para);
                    push_inline(&mut inlines, 1, &trimmed[start + 1..end]);
                    pos = end + 1;
                    continue;
                }
            }
            // Unmatched backtick: consume through it as plain text.
            push_math_and_text(&trimmed[pos..start + 1], &mut inlines, &mut blocks, &push_inline, &end_para);
            pos = start + 1;
            continue;
        }
        push_math_and_text(&trimmed[pos..], &mut inlines, &mut blocks, &push_inline, &end_para);
        break;
    }
    end_para(&mut inlines, &mut blocks);
    blocks
}

fn push_math_and_text(
    part: &str,
    inlines: &mut Vec<Inline>,
    blocks: &mut Vec<Block>,
    push_inline: &dyn Fn(&mut Vec<Inline>, u8, &str),
    end_para: &dyn Fn(&mut Vec<Inline>, &mut Vec<Block>),
) {
    let mut at = 0;
    for m in find_math(part) {
        push_inline(inlines, 0, &part[at..m.from]);
        if m.display {
            end_para(inlines, blocks);
            blocks.push(Block::Math { tex: m.tex });
        } else {
            push_inline(inlines, 2, &m.tex);
        }
        at = m.to;
    }
    push_inline(inlines, 0, &part[at..]);
}

// --- TeX symbol tagging (port of `markSymbols` in `src/lib/rich.ts:271-359`) ---

const OPAQUE_COMMANDS: &[&str] = &[
    "\\text", "\\textrm", "\\textit", "\\textbf", "\\textsf", "\\texttt", "\\mbox", "\\hbox",
    "\\mathrm", "\\operatorname", "\\begin", "\\end", "\\color", "\\textcolor", "\\label", "\\htmlData",
];

fn tex_tokens(tex: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = tex.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            let start = i;
            i += 1;
            if i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                    i += 1;
                }
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
            } else if i < bytes.len() {
                i += tex[i..].chars().next().map_or(1, char::len_utf8);
            }
            out.push(tex[start..i].to_string());
        } else if b.is_ascii_whitespace() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push(tex[start..i].to_string());
        } else {
            let len = tex[i..].chars().next().map_or(1, char::len_utf8);
            out.push(tex[i..i + len].to_string());
            i += len;
        }
    }
    out
}

fn closes_brace(t: &[String]) -> Option<usize> {
    let mut depth = 0usize;
    for (i, tok) in t.iter().enumerate() {
        if tok == "{" {
            depth += 1;
        } else if tok == "}" {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn symbol_pattern(tex: &str) -> Vec<String> {
    let mut t: Vec<String> = tex_tokens(tex)
        .into_iter()
        .map(|s| s.trim_end().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    while t.first().is_some_and(|s| s == "{") && closes_brace(&t) == Some(t.len() - 1) {
        t = t[1..t.len() - 1].to_vec();
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        if t[i] == "{" && t.get(i + 2).is_some_and(|s| s == "}") && t[i + 1] != "{" && t[i + 1] != "}" {
            out.push(t[i + 1].clone());
            i += 3;
        } else {
            out.push(t[i].clone());
            i += 1;
        }
    }
    out
}

fn skip_group(toks: &[String], mut i: usize) -> usize {
    while i < toks.len() && (toks[i].trim().is_empty() || toks[i] == "*") {
        i += 1;
    }
    if toks.get(i).map(String::as_str) != Some("{") {
        return (i + 1).min(toks.len());
    }
    let mut depth = 0usize;
    while i < toks.len() {
        if toks[i] == "{" {
            depth += 1;
        } else if toks[i] == "}" {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return i + 1;
            }
        }
        i += 1;
    }
    i
}

fn match_at(toks: &[String], mut i: usize, pat: &[String]) -> Option<usize> {
    for p in pat {
        while i < toks.len() && toks[i].trim().is_empty() {
            i += 1;
        }
        let cur = toks.get(i).map(|s| s.trim_end()).unwrap_or("");
        if cur == p {
            i += 1;
        } else if cur == "{"
            && toks.get(i + 1).map(|s| s.trim_end()) == Some(p.as_str())
            && toks.get(i + 2).map(String::as_str) == Some("}")
        {
            i += 3;
        } else {
            return None;
        }
    }
    Some(i)
}

/// Encodes symbol index `i` (0..250) as a unique marker color `#fe00XX` for RaTeX `SymbolBox` lookup.
fn marker_color_hex(index: usize) -> String {
    let tag = (index + 1).min(254) as u8;
    format!("#{MARKER_RED:02x}00{tag:02x}")
}

/// Extends a match over the `^x` and `_x` scripts that follow it. A group around the base alone would turn
/// `g_t^2` into `{g_t}^2`, which TeX lays out differently, so the symbol takes its scripts along.
fn with_scripts(toks: &[String], mut end: usize) -> usize {
    loop {
        let mut at = end;
        while toks.get(at).is_some_and(|t| t.trim().is_empty()) {
            at += 1;
        }
        if !toks.get(at).is_some_and(|t| t == "^" || t == "_") {
            return end;
        }
        end = skip_group(toks, at + 1);
    }
}

/// Wraps each occurrence of `symbols` in `tex` with a unique `{\color{#fe00XX}{...}}` tag so
/// `render_math_svg` reports a tight bounding box per occurrence, returning `(marked_tex, occ_to_sym)`.
pub fn mark_symbols_with_color(tex: &str, symbols: &[Symbol]) -> (String, Vec<usize>) {
    let mut pats: Vec<(usize, Vec<String>)> = symbols
        .iter()
        .enumerate()
        .map(|(i, s)| (i, symbol_pattern(&s.tex)))
        .filter(|(_, p)| !p.is_empty() && !p.iter().all(|t| t == "{" || t == "}"))
        .collect();
    pats.sort_by_key(|a| std::cmp::Reverse(a.1.len()));

    let toks = tex_tokens(tex);
    let mut out = String::with_capacity(tex.len() + 32);
    let mut occ_to_sym = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        if !toks[i].trim().is_empty() {
            if let Some((idx, end)) = pats.iter().find_map(|(idx, pat)| match_at(&toks, i, pat).map(|e| (*idx, with_scripts(&toks, e)))) {
                let body: String = toks[i..end].concat();
                let trimmed = body.trim_end();
                let trailing = &body[trimmed.len()..];
                let occ = occ_to_sym.len();
                occ_to_sym.push(idx);
                let hex = marker_color_hex(occ);
                out.push_str("{\\color{");
                out.push_str(&hex);
                out.push_str("}{");
                out.push_str(trimmed);
                out.push_str("}}");
                out.push_str(trailing);
                i = end;
                continue;
            }
            if OPAQUE_COMMANDS.contains(&toks[i].trim_end()) {
                let end = skip_group(&toks, i + 1);
                for tok in &toks[i..end] {
                    out.push_str(tok);
                }
                i = end;
                continue;
            }
        }
        out.push_str(&toks[i]);
        i += 1;
    }
    (out, occ_to_sym)
}

const SYMBOL_LOCATE_CACHE: usize = 128;

struct SymbolLocateEntry {
    tex: String,
    display: bool,
    font_size_bits: u32,
    symbols: Vec<(String, String)>,
    located: Vec<LocatedSymbol>,
}

impl SymbolLocateEntry {
    fn matches(&self, tex: &str, display: bool, font_size_bits: u32, symbols: &[Symbol]) -> bool {
        self.display == display
            && self.font_size_bits == font_size_bits
            && self.tex == tex
            && self.symbols.len() == symbols.len()
            && self.symbols.iter().zip(symbols).all(|((t, m), s)| t == &s.tex && m == &s.meaning)
    }
}

#[derive(Default)]
struct SymbolLocateCache {
    map: HashMap<u64, SymbolLocateEntry>,
    order: VecDeque<u64>,
}

static LOCATE_CACHE: LazyLock<Mutex<SymbolLocateCache>> = LazyLock::new(Default::default);

/// Heap held by the symbol-locate cache, approximated from its strings and boxes.
#[cfg(feature = "test-support")]
pub fn symbol_locate_cache_bytes() -> usize {
    let cache = LOCATE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache
        .map
        .values()
        .map(|e| {
            e.tex.len()
                + e.symbols.iter().map(|(t, m)| t.len() + m.len()).sum::<usize>()
                + e.located.iter().map(|l| std::mem::size_of::<LocatedSymbol>() + l.tex.len() + l.meaning.len()).sum::<usize>()
        })
        .sum()
}

/// Locates explained `symbols` inside a formula rendered at `font_size`, returning their bounding boxes.
pub fn locate_symbols_in_tex(tex: &str, display: bool, font_size: f32, symbols: &[Symbol]) -> Vec<LocatedSymbol> {
    if symbols.is_empty() {
        return Vec::new();
    }
    let font_size_bits = font_size.to_bits();
    let key = {
        let mut h = DefaultHasher::new();
        tex.hash(&mut h);
        display.hash(&mut h);
        font_size_bits.hash(&mut h);
        symbols.len().hash(&mut h);
        for s in symbols {
            s.tex.hash(&mut h);
            s.meaning.hash(&mut h);
        }
        h.finish()
    };
    {
        let cache = LOCATE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = cache.map.get(&key) {
            if entry.matches(tex, display, font_size_bits, symbols) {
                return entry.located.clone();
            }
        }
    }

    let located = locate_symbols_in_tex_uncached(tex, display, font_size, symbols);

    let mut cache = LOCATE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let fresh_key = !cache.map.contains_key(&key);
    if fresh_key {
        while cache.order.len() >= SYMBOL_LOCATE_CACHE {
            if let Some(old) = cache.order.pop_front() {
                cache.map.remove(&old);
            }
        }
        cache.order.push_back(key);
    }
    cache.map.insert(
        key,
        SymbolLocateEntry {
            tex: tex.to_string(),
            display,
            font_size_bits,
            symbols: symbols.iter().map(|s| (s.tex.clone(), s.meaning.clone())).collect(),
            located: located.clone(),
        },
    );
    located
}

fn locate_symbols_in_tex_uncached(tex: &str, display: bool, font_size: f32, symbols: &[Symbol]) -> Vec<LocatedSymbol> {
    let (marked, occ_to_sym) = mark_symbols_with_color(tex, symbols);
    if occ_to_sym.is_empty() {
        return Vec::new();
    }
    let Ok(svg_out) = render_math_svg(&marked, display, font_size) else {
        return Vec::new();
    };
    svg_out
        .symbol_boxes
        .into_iter()
        .filter_map(|b: SymbolBox| {
            let occ = usize::from(b.marker).checked_sub(1)?;
            let idx = *occ_to_sym.get(occ)?;
            let sym = symbols.get(idx)?;
            Some(LocatedSymbol {
                index: idx,
                tex: sym.tex.clone(),
                meaning: sym.meaning.clone(),
                x: b.x,
                y: b.y,
                width: b.width,
                height: b.height,
            })
        })
        .collect()
}

/// Looks up which located symbol covers point `(x, y)` in formula-local coordinates.
pub fn lookup_symbol_at(located: &[LocatedSymbol], x: f32, y: f32) -> Option<&LocatedSymbol> {
    located
        .iter()
        .find(|s| x >= s.x && x <= s.x + s.width && y >= s.y && y <= s.y + s.height)
}

/// Callback invoked when the user clicks an explained symbol in a formula.
pub type OnAskSymbol = Arc<dyn Fn(Symbol, &mut Window, &mut App) + 'static>;

/// Configuration for rendering an `InkText` block.
pub struct InkTextProps<'a> {
    pub id: ElementId,
    pub text: &'a str,
    pub font_family: &'static str,
    pub font_size: f32,
    pub line_height: f32,
    pub para_gap: f32,
    pub color: Rgba,
    /// `Some(ms)` while the message is inside its fresh window; `None` once settled.
    pub elapsed_ms: Option<f32>,
    pub copyable: bool,
    pub symbols: &'a [Symbol],
    pub on_ask: Option<OnAskSymbol>,
}

/// Renders an AI reply (or user message) with prose, inline code, syntax-highlighted fenced code blocks,
/// RaTeX inline/display math, symbol tooltips, and optional word-by-word ink animation.
pub fn render_ink_text(props: InkTextProps<'_>, window: &mut Window, cx: &mut App) -> AnyElement {
    let blocks = parse_reply(props.text);
    render_ink_blocks(props, &blocks, window, cx)
}

/// `render_ink_text` over blocks the caller already parsed, so a settled message is parsed once.
pub fn render_ink_blocks(props: InkTextProps<'_>, blocks: &[Block], window: &mut Window, cx: &mut App) -> AnyElement {
    let t = theme(cx);
    let animate = props.elapsed_ms.is_some();
    let rm = t.reduced_motion;
    let elapsed = props.elapsed_ms.unwrap_or(f32::MAX);

    let mut order: usize = 0;
    let mut still_animating = false;

    let mut col = div()
        .relative()
        .flex()
        .flex_col()
        .w_full()
        .font_family(props.font_family)
        .text_size(px(props.font_size))
        .line_height(relative(props.line_height))
        .text_color(props.color);

    #[cfg(any(test, feature = "test-support"))]
    {
        col = col.child(crate::verify::bounds::mark(format!("ink:{}", props.id)));
    }
    let mut prev_was_para = false;
    for (bi, block) in blocks.iter().enumerate() {
        match block {
            Block::Para(inlines) => {
                let top_gap = if prev_was_para { props.para_gap } else { 0.0 };
                let has_rich_inline = inlines.iter().any(|x| !matches!(x, Inline::Text(_)));
                let el = if !has_rich_inline {
                    let combined: String = inlines
                        .iter()
                        .map(|x| match x {
                            Inline::Text(s) => s.as_str(),
                            _ => "",
                        })
                        .collect();
                    render_plain_para(
                        &combined,
                        props.color,
                        animate,
                        elapsed,
                        &mut order,
                        &mut still_animating,
                        &t,
                    )
                } else {
                    render_rich_para(
                        (props.id.clone(), SharedString::from(format!("p-{bi}"))),
                        inlines,
                        &props,
                        animate,
                        elapsed,
                        &mut order,
                        &mut still_animating,
                        &t,
                        window,
                        cx,
                    )
                };
                let mut wrap = div().w_full().child(el);
                if top_gap > 0.0 {
                    wrap = wrap.mt(px(top_gap));
                }
                col = col.child(wrap);
                prev_was_para = true;
            }
            Block::Code { lang, code: src } => {
                let my_order = order;
                order += 1;
                let (opacity, rise_y) = block_anim(animate, elapsed, my_order, rm, &mut still_animating);
                let top_m = if bi == 0 { props.font_size * 0.15 } else { props.font_size * 0.5 };
                let bot_m = props.font_size * 0.5;
                let block_el = render_code_block(
                    (props.id.clone(), SharedString::from(format!("code-{bi}"))),
                    lang,
                    src,
                    props.copyable,
                    &t,
                    window,
                    cx,
                );
                col = col.child(
                    div()
                        .relative()
                        .top(px(rise_y))
                        .opacity(opacity)
                        .mt(px(top_m))
                        .mb(px(bot_m))
                        .w_full()
                        .child(block_el),
                );
                prev_was_para = false;
            }
            Block::Math { tex } => {
                let my_order = order;
                order += 1;
                let (opacity, rise_y) = block_anim(animate, elapsed, my_order, rm, &mut still_animating);
                let top_m = if bi == 0 { props.font_size * 0.15 } else { props.font_size * 0.5 };
                let bot_m = props.font_size * 0.5;
                let math_el = render_math_element(
                    (props.id.clone(), SharedString::from(format!("math-{bi}"))),
                    tex,
                    true,
                    props.font_size * DISPLAY_MATH_EM,
                    props.color,
                    props.symbols,
                    props.on_ask.clone(),
                    None,
                    &t,
                    window,
                    cx,
                );
                col = col.child(
                    div()
                        .relative()
                        .top(px(rise_y))
                        .opacity(opacity)
                        .mt(px(top_m))
                        .mb(px(bot_m))
                        .py(px(props.font_size * 0.1))
                        .w_full()
                        .id((props.id.clone(), SharedString::from(format!("math-scroll-{bi}"))))
                        .overflow_x_scroll()
                        .flex()
                        .child(div().mx_auto().flex_none().child(math_el)),
                );
                prev_was_para = false;
            }
        }
    }

    if still_animating {
        window.request_animation_frame();
    }

    col.into_any_element()
}

/// `ink-word` opacity: 0 at 0%, 0.55 at 35%, 1 at 100%, with `ease-ink` on each of the two segments.
pub fn ink_word_opacity(local: f32) -> f32 {
    if local < 0.35 {
        0.55 * Ease::Ink.sample(local / 0.35)
    } else {
        0.55 + 0.45 * Ease::Ink.sample((local - 0.35) / 0.65)
    }
}

/// Computes the animated word RGBA (warm sepia -> `base`, alpha `0 -> base.a` with `Ease::Ink`
/// over 640ms and 19ms/word stagger) and whether the word is still animating.
pub fn word_ink_color(base: Rgba, elapsed: f32, order: usize, t: &Theme) -> (Rgba, bool) {
    let local = ((elapsed - INK_WORD_STAGGER_MS * order as f32) / INK_WORD_DURATION_MS).clamp(0.0, 1.0);
    let active = local < 1.0;
    let eased = Ease::Ink.sample(local).clamp(0.0, 1.0);
    let shifted = theme::mix(base, eased, t.mix.ink_word_start);
    (theme::with_alpha(shifted, base.a * ink_word_opacity(local)), active)
}

fn word_anim_color(base: Rgba, elapsed: f32, order: usize, still_animating: &mut bool, t: &Theme) -> Rgba {
    let (c, active) = word_ink_color(base, elapsed, order, t);
    if active {
        *still_animating = true;
    }
    c
}

/// Converts an animated word RGBA into a `HighlightStyle` that sets both RGB and alpha.
///
/// `TextStyle::highlight` blends `style.color` over the parent's opaque text color (preserving
/// parent alpha = 1.0 and turning alpha = 0.0 into a no-op), so RGB is applied at full alpha and
/// the animated opacity is applied via `fade_out`.
pub fn word_highlight_style(c: Rgba) -> HighlightStyle {
    HighlightStyle {
        color: Some(theme::with_alpha(c, 1.0).into()),
        fade_out: Some(1.0 - c.a.clamp(0.0, 1.0)),
        ..Default::default()
    }
}

/// `ink-in`: opacity and translateY(2px) to 0, or opacity only under reduced motion.
fn block_anim(animate: bool, elapsed: f32, order: usize, rm: bool, still_animating: &mut bool) -> (f32, f32) {
    if !animate {
        return (1.0, 0.0);
    }
    let local = ((elapsed - INK_WORD_STAGGER_MS * order as f32) / INK_WORD_DURATION_MS).clamp(0.0, 1.0);
    if local < 1.0 {
        *still_animating = true;
    }
    let eased = Ease::Ink.sample(local).clamp(0.0, 1.0);
    (eased, if rm { 0.0 } else { 2.0 * (1.0 - eased) })
}

fn render_plain_para(
    text: &str,
    color: Rgba,
    animate: bool,
    elapsed: f32,
    order: &mut usize,
    still_animating: &mut bool,
    t: &Theme,
) -> AnyElement {
    if !animate {
        return div().w_full().child(text.to_string()).into_any_element();
    }
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut i = 0;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        let start = i;
        let is_ws = text[i..].chars().next().is_some_and(char::is_whitespace);
        while i < bytes.len() {
            let ch = text[i..].chars().next().unwrap();
            if ch.is_whitespace() != is_ws {
                break;
            }
            i += ch.len_utf8();
        }
        if !is_ws {
            let c = word_anim_color(color, elapsed, *order, still_animating, t);
            *order += 1;
            highlights.push((start..i, word_highlight_style(c)));
        }
    }
    StyledText::new(text.to_string()).with_highlights(highlights).into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_rich_para(
    id: impl Into<ElementId>,
    inlines: &[Inline],
    props: &InkTextProps<'_>,
    animate: bool,
    elapsed: f32,
    order: &mut usize,
    still_animating: &mut bool,
    t: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let base_id: ElementId = id.into();
    let mut flow = div().flex().flex_wrap().items_baseline().w_full();
    let mut item_idx = 0usize;
    let text_drop = {
        let ts = window.text_system();
        let font_id = ts.resolve_font(&font(props.font_family));
        let size = px(props.font_size);
        let (ascent, descent) = (ts.ascent(font_id, size), ts.descent(font_id, size).abs());
        let line = size * props.line_height;
        f32::from((line - ascent - descent) / 2. + descent)
    };

    for inline in inlines {
        match inline {
            Inline::Text(s) => {
                // Split into words keeping trailing space attached so flex-wrap breaks cleanly between words.
                let mut i = 0;
                while i < s.len() {
                    let start = i;
                    let ch = s[i..].chars().next().unwrap();
                    if ch.is_whitespace() {
                        while i < s.len() && s[i..].chars().next().is_some_and(char::is_whitespace) {
                            i += s[i..].chars().next().unwrap().len_utf8();
                        }
                        flow = flow.child(div().whitespace_nowrap().child(" "));
                    } else {
                        while i < s.len() && s[i..].chars().next().is_some_and(|c| !c.is_whitespace()) {
                            i += s[i..].chars().next().unwrap().len_utf8();
                        }
                        let mut end = i;
                        if i < s.len() && s[i..].chars().next().is_some_and(char::is_whitespace) {
                            while i < s.len() && s[i..].chars().next().is_some_and(char::is_whitespace) {
                                i += s[i..].chars().next().unwrap().len_utf8();
                            }
                            end = i;
                        }
                        let word = s[start..end].to_string();
                        let word_color = if animate {
                            let c = word_anim_color(props.color, elapsed, *order, still_animating, t);
                            *order += 1;
                            c
                        } else {
                            props.color
                        };
                        flow = flow.child(div().text_color(word_color).child(word));
                    }
                }
            }
            Inline::Code(src) => {
                let code_color = if animate {
                    let c = word_anim_color(props.color, elapsed, *order, still_animating, t);
                    *order += 1;
                    c
                } else {
                    props.color
                };
                let opacity = if animate { (code_color.a / props.color.a.max(0.001)).clamp(0.0, 1.0) } else { 1.0 };
                let code_sz = props.font_size * 0.86;
                flow = flow.child(
                    div()
                        .px(px(code_sz * 0.32))
                        .py(px(code_sz * 0.06))
                        .rounded(px(4.))
                        .bg(t.c.code)
                        .font_family(t.font.mono)
                        .text_size(px(code_sz))
                        .line_height(relative(1.3))
                        .text_color(theme::with_alpha(code_color, props.color.a))
                        .opacity(opacity)
                        .child(src.clone()),
                );
            }
            Inline::Math(tex) => {
                let my_order = *order;
                *order += 1;
                let opacity = if animate {
                    let c = word_anim_color(props.color, elapsed, my_order, still_animating, t);
                    (c.a / props.color.a.max(0.001)).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let el = render_math_element(
                    (base_id.clone(), SharedString::from(format!("im-{item_idx}"))),
                    tex,
                    false,
                    props.font_size * INLINE_MATH_EM,
                    props.color,
                    props.symbols,
                    props.on_ask.clone(),
                    Some(text_drop),
                    t,
                    window,
                    cx,
                );
                item_idx += 1;
                flow = flow.child(el.mx(px(1.)).opacity(opacity));
            }
        }
    }

    flow.into_any_element()
}

/// `.code-tools`: hidden until the block is pointed at, then `opacity` 0 to 1 over 150ms `ease-ui`, and back.
pub fn code_tools_opacity(id: impl Into<crate::motion::TransitionId>, shown: bool, window: &mut Window, cx: &mut App) -> f32 {
    crate::motion::transition_visual(id, crate::motion::Visual::SHOWN.with_opacity(if shown { 1.0 } else { 0.0 }), crate::motion::tokens::UI, window, cx).opacity
}

fn render_code_block(
    id: impl Into<ElementId>,
    lang: &str,
    src: &str,
    copyable: bool,
    t: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id: ElementId = id.into();
    let (hovered, on_hover) = ui::hover(&id, window, cx);
    let label = (!lang.is_empty()).then_some(lang);
    let spans = code::highlight(label, src);
    let highlights: Vec<(Range<usize>, HighlightStyle)> =
        spans.into_iter().map(|(range, role)| (range, role.style(t))).collect();

    let styled = if highlights.is_empty() {
        div().child(src.to_string()).into_any_element()
    } else {
        StyledText::new(src.to_string()).with_highlights(highlights).into_any_element()
    };

    let mut wrap = div()
        .id(id.clone())
        .relative()
        .w_full()
        .rounded(px(8.))
        .bg(t.c.code)
        .px(px(12.))
        .py(px(10.))
        .font_family(t.font.mono)
        .text_size(px(12.5))
        .line_height(relative(1.55))
        .text_color(t.c.ink)
        .on_hover(on_hover)
        .child(styled);

    if copyable {
        let src_copy = src.to_string();
        let copy_id: ElementId = (id.clone(), "copy").into();
        let (copy_hot, on_copy_hover) = ui::hot(&copy_id, window, cx);
        let copy_fg = copy_hot.color("fg", t.c.graphite, t.c.ink, crate::motion::tokens::UI_FAST, window, cx);
        let tools = code_tools_opacity((id, "tools"), hovered, window, cx);
        wrap = wrap.child(
            div()
                .id(copy_id)
                .opacity(tools)
                .absolute()
                .top(px(4.))
                .right(px(4.))
                .size(px(26.))
                .rounded(px(6.))
                .bg(t.c.code)
                .flex()
                .items_center()
                .justify_center()
                .text_color(copy_fg)
                .on_hover(on_copy_hover)
                .cursor(cursors::hand())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .button_stop(t)
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    cx.write_to_clipboard(ClipboardItem::new_string(src_copy.clone()));
                })
                .child(icon(Icon::Copy, r(14.)).text_color(copy_fg)),
        );
    }

    wrap.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_math_element(
    id: impl Into<ElementId>,
    tex: &str,
    display: bool,
    font_size: f32,
    ink: Rgba,
    symbols: &[Symbol],
    on_ask: Option<OnAskSymbol>,
    text_drop: Option<f32>,
    t: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let id: ElementId = id.into();
    crate::editor::math::release_evicted_images(window);
    let Ok(rendered) = render_math(tex, display, font_size, ink) else {
        return div()
            .font_family(t.font.mono)
            .text_size(px(font_size * 0.85))
            .text_color(t.c.text(TextColor::Red))
            .child(tex.to_string());
    };

    let located = if on_ask.is_some() && !symbols.is_empty() {
        locate_symbols_in_tex(tex, display, font_size, symbols)
    } else {
        Vec::new()
    };

    let k = rendered.px_per_unit();
    // gpui reports no baseline for text, so flex aligns an inline formula bottom to the text line box's bottom. It is
    // lifted so its baseline sits `text_drop` above that edge, where the text baseline is.
    let box_el = div().relative().w(px(rendered.width)).h(px(rendered.height)).child(
        img(ImageSource::Render(rendered.image.clone())).w(px(rendered.width)).h(px(rendered.height)),
    );
    let mut box_el = match text_drop {
        Some(drop) => box_el.top(px(-(drop - (rendered.height - rendered.ascent * k)))),
        None => box_el,
    };
    #[cfg(any(test, feature = "test-support"))]
    {
        box_el = box_el.child(crate::verify::bounds::mark(format!("ink-math:{id}")));
    }

    let mut stops = std::collections::HashSet::new();
    for (si, sym) in located.into_iter().enumerate() {
        let sym_id: ElementId = (id.clone(), SharedString::from(format!("sym-{si}"))).into();
        let (hovered, on_hover) = ui::hover(&sym_id, window, cx);
        // Only the first occurrence of a symbol is a tab stop (`symbolButtons`), and focusing it shows its tip.
        let stop = stops.insert(sym.index).then(|| {
            window
                .use_keyed_state((sym_id.clone(), "focus"), cx, |_, cx| {
                    cx.focus_handle().tab_stop(true)
                })
                .read(cx)
                .clone()
        });
        let focused = stop.as_ref().is_some_and(|h| h.is_focused(window));
        let hushed = window.use_keyed_state((sym_id.clone(), "hushed"), cx, |_, _| false);
        if !focused {
            hushed.update(cx, |h, _| *h = false);
        }
        // A scroll hides the tip until the pointer leaves and returns, or focus does (`symbolTip.ts` `hide`).
        let scrolled = window.use_keyed_state((sym_id.clone(), "scrolled"), cx, |_, _| false);
        if !hovered {
            scrolled.update(cx, |h, _| *h = false);
        }
        #[cfg(any(test, feature = "test-support"))]
        let probe_key = format!("ink-symbol:{id}:{si}");
        let anchor = window.use_keyed_state((sym_id.clone(), "anchor"), cx, |_, _| Bounds::<Pixels>::default());
        let tip_shown = (hovered && !*scrolled.read(cx)) || (focused && !*hushed.read(cx));
        let ask_cb = on_ask.clone();
        let sym_payload = Symbol { tex: sym.tex.clone(), meaning: sym.meaning.clone() };
        let mut hit = div()
            .id(sym_id.clone())
            .absolute()
            .left(px(sym.x))
            .top(px(sym.y))
            .w(px(sym.width))
            .h(px(sym.height))
            .rounded(px(3.))
            .cursor(cursors::hand())
            .on_hover(on_hover)
            .child({
                let anchor = anchor.clone();
                canvas(
                    move |bounds, _, cx| {
                        #[cfg(any(test, feature = "test-support"))]
                        crate::verify::bounds::record(&probe_key, bounds);
                        anchor.update(cx, |b, _| *b = bounds)
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full()
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                if let Some(cb) = &ask_cb {
                    cb(sym_payload.clone(), window, cx);
                }
            })
            // A dotted rule under each explainable symbol, 1px every 3px (`InkText.svelte` `[data-sym]`).
            .child({
                let dot = t.c.faint;
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let y = bounds.bottom() + px(1.);
                        let mut x = bounds.left();
                        while x < bounds.right() {
                            window.paint_quad(fill(Bounds::new(point(x, y), size(px(1.), px(1.))), dot));
                            x += px(3.);
                        }
                    },
                )
                .absolute()
                .size_full()
            });
        if let Some(handle) = stop {
            let (wash, line) = (t.c.riddle_wash, t.c.riddle_line);
            hit = hit.track_focus(&handle).focus_visible(move |s| {
                s.bg(wash).shadow(vec![BoxShadow {
                    color: Hsla::from(line),
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(1.),
                    inset: false,
                }])
            });
            let escape_hushed = hushed.clone();
            hit = hit.on_key_down(move |e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" && !*escape_hushed.read(cx) {
                    escape_hushed.update(cx, |h, _| *h = true);
                    cx.stop_propagation();
                }
            });
        }
        if tip_shown {
            hit = hit.bg(t.c.riddle_wash);
        }
        if let Some(tip_alpha) = crate::views::symbol_tip::tip_opacity(&sym_id, tip_shown, window, cx) {
            let tip = div()
                .debug_selector(|| "symbol-tip".into())
                .max_w(r(SYMBOL_TIP_MAX_WIDTH))
                .px(r(8.))
                .py(r(4.))
                .rounded(r(6.))
                .bg(t.c.paper)
                .shadow(ui::shadows(&t.shadow.lift))
                .text_color(t.c.ink)
                .text_size(r(12.5))
                .line_height(relative(1.4))
                .opacity(tip_alpha)
                .child(sym.meaning.clone());
            #[cfg(any(test, feature = "test-support"))]
            let tip = tip.relative().child(crate::verify::bounds::mark("symbol-tip".into()));
            // The tip sits clear of the whole formula, above it, and flips below when there is no room above (`symbolTip.ts` `place`).
            let formula_top = f32::from(anchor.read(cx).origin.y) - sym.y;
            let room_above = formula_top - 6.0 - SYMBOL_TIP_HEIGHT >= 8.0;
            if tip_shown {
                let (scrolled, hushed) = (scrolled.clone(), hushed.clone());
                hit = hit.child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            window.on_mouse_event(move |_: &ScrollEvent, phase, _, cx| {
                                if phase.capture() {
                                    scrolled.update(cx, |h, _| *h = true);
                                    hushed.update(cx, |h, _| *h = true);
                                }
                            });
                        },
                    )
                    .absolute()
                    .size_full(),
                );
            }
            // Deferred, so the formula's own scroller does not clip a tip that sits outside it.
            // The holder is wide enough for the tip's widest wrap and the tip shrinks to its text inside it; a symbol
            // too near the right edge hangs the tip leftward from its right side instead.
            let tip_max = f32::from(r(SYMBOL_TIP_MAX_WIDTH).to_pixels(window.rem_size()));
            let hang_left = f32::from(anchor.read(cx).origin.x) + tip_max > f32::from(window.viewport_size().width) - 8.0;
            let holder = div().absolute().w(px(tip_max)).flex();
            let holder = if hang_left { holder.right_0().justify_end() } else { holder.left_0() };
            let placed = if room_above {
                holder.bottom(px(sym.y + sym.height + 6.0)).child(tip)
            } else {
                holder.top(px(rendered.height - sym.y + 6.0)).child(tip)
            };
            hit = hit.child(deferred(placed));
        }
        box_el = box_el.child(hit);
    }

    box_el
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn parses_prose_inline_code_inline_math_display_math_and_fenced_code() {
        let reply = [
            "The area is $A = \\pi r^2$, so doubling $r$ quadruples it.",
            "$$A = \\int_0^r 2\\pi s\\,ds = \\pi r^2$$",
            "In code, `area(r)` is one line:",
            "```python\nimport math\ndef area(r):\n    return math.pi * r ** 2\n```",
            "Prices like $5 and $10 stay plain text.",
        ]
        .join("\n\n");

        let blocks = parse_reply(&reply);
        assert_eq!(blocks.len(), 5, "{blocks:?}");
        assert!(matches!(&blocks[0], Block::Para(inlines) if inlines.iter().any(|i| matches!(i, Inline::Math(m) if m == "A = \\pi r^2"))));
        assert_eq!(blocks[1], Block::Math { tex: "A = \\int_0^r 2\\pi s\\,ds = \\pi r^2".into() });
        assert!(matches!(&blocks[2], Block::Para(inlines) if inlines.contains(&Inline::Code("area(r)".into()))));
        assert!(matches!(&blocks[3], Block::Code { lang, code } if lang == "python" && code.contains("import math")));
        assert_eq!(blocks[4], Block::Para(vec![Inline::Text("Prices like $5 and $10 stay plain text.".into())]));
    }

    #[test]
    fn locates_explained_symbols_and_looks_up_tooltips() {
        let symbols = vec![
            Symbol { tex: "A".into(), meaning: "area of the circle".into() },
            Symbol { tex: "\\pi".into(), meaning: "circumference over diameter".into() },
            Symbol { tex: "r".into(), meaning: "radius of the circle".into() },
        ];
        let located = locate_symbols_in_tex(r"A = \pi r^2", false, 18.0, &symbols);
        assert!(located.len() >= 2, "expected located symbols, got {located:?}");
        let first = &located[0];
        let hit = lookup_symbol_at(&located, first.x + first.width * 0.5, first.y + first.height * 0.5);
        assert_eq!(hit.map(|s| s.meaning.as_str()), Some(first.meaning.as_str()));
    }
}

#[cfg(test)]
mod motion_tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn an_ink_word_reaches_0_55_at_35_percent_with_ease_ink_on_each_segment() {
        let e = |t: f32| Ease::Ink.sample(t);
        let cases = [(0.0, 0.0), (0.175, 0.55 * e(0.5)), (0.35, 0.55), (0.675, 0.55 + 0.45 * e(0.5)), (1.0, 1.0)];
        for (local, want) in cases {
            let got = ink_word_opacity(local);
            assert!((got - want).abs() < 1e-4, "at {local}: got {got}, want {want}");
        }
    }

    #[test]
    fn a_word_is_transparent_at_the_start_half_there_at_35_percent_and_settled_at_640ms() {
        let light = Theme::resolve(&theme::ThemeInputs::default(), false);
        let base = light.c.riddle;
        let (c0, _) = word_ink_color(base, 0.0, 0, &light);
        let (c35, _) = word_ink_color(base, 0.35 * INK_WORD_DURATION_MS, 0, &light);
        let (c100, active) = word_ink_color(base, INK_WORD_DURATION_MS, 0, &light);
        assert!(c0.a < 1e-4, "{}", c0.a);
        assert!((c35.a - 0.55 * base.a).abs() < 1e-4, "{}", c35.a);
        assert!((c100.a - base.a).abs() < 1e-4 && !active);
        let (stagger, _) = word_ink_color(base, INK_WORD_STAGGER_MS * 3.0, 3, &light);
        assert!(stagger.a < 1e-4, "word 3 starts 57ms in: {}", stagger.a);
    }

    #[test]
    fn a_block_rises_2px_and_fades_but_only_fades_under_reduced_motion() {
        let mut still = false;
        let (o, y) = block_anim(true, 0.0, 0, false, &mut still);
        assert_eq!((o, y), (0.0, 2.0));
        assert!(still);
        let local = 0.5;
        let e = Ease::Ink.sample(local);
        let (o, y) = block_anim(true, local * INK_WORD_DURATION_MS, 0, false, &mut still);
        assert!((o - e).abs() < 1e-4 && (y - 2.0 * (1.0 - e)).abs() < 1e-4);
        let (o, y) = block_anim(true, local * INK_WORD_DURATION_MS, 0, true, &mut still);
        assert!((o - e).abs() < 1e-4 && y == 0.0, "reduced keeps the fade: {o} {y}");
    }

    #[test]
    fn the_code_tools_fade_over_150ms_ease_ui_on_hover() {
        use crate::verify::probe::Rig;
        use std::cell::Cell;
        use std::rc::Rc;
        let hovered = Rc::new(Cell::new(false));
        let flag = hovered.clone();
        let mut rig = Rig::new(false, move |w, cx| code_tools_opacity("c", flag.get(), w, cx));
        assert_eq!(rig.frame(), 0.0);
        hovered.set(true);
        rig.frame();
        let half = rig.at(75);
        assert!((half - Ease::Ui.sample(0.5)).abs() < 2e-3, "{half}");
        assert!((rig.at(75) - 1.0).abs() < 2e-3);
        hovered.set(false);
        rig.frame();
        assert!((rig.at(75) - (1.0 - Ease::Ui.sample(0.5))).abs() < 2e-3);
    }
}
