//! Syntax highlighting for code blocks: syntect's grammars (bat's collection through `two-face`, the backend
//! gpui-component's own highlighter uses) with their TextMate scopes folded into the seven `code-*` roles of spec 1.3.
//!
//! highlight.js, names a language by its own name or an alias (`js`, `py`) and falls back to
//! auto-detection for an unlabeled or unknown-language block. Here a label resolves through `LANGUAGES`, and `detect` stands in
//! for `highlightAuto` on the rest. bat has no grammar for vbnet or wasm: 35 of the 37.
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::sync::{LazyLock, Mutex};

use gpui_kit::{FontStyle, HighlightStyle};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

use crate::theme::Theme;

/// What a token is coloured as. `Comment` is `faint` and italic, the rest are `code-*` roles.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Keyword,
    String,
    Number,
    Title,
    Type,
    Attr,
    Comment,
}

impl Role {
    pub fn style(self, t: &Theme) -> HighlightStyle {
        let s = &t.c.syntax;
        let color = match self {
            Role::Keyword => s.keyword,
            Role::String => s.string,
            Role::Number => s.number,
            Role::Title => s.title,
            Role::Type => s.ty,
            Role::Attr => s.attr,
            Role::Comment => t.c.faint,
        };
        HighlightStyle {
            color: Some(color.into()),
            font_style: (self == Role::Comment).then_some(FontStyle::Italic),
            ..Default::default()
        }
    }
}

/// The 37 languages of `COMMON_LANGUAGES`, each with the highlight.js aliases and the syntect
/// tokens (extension or name) that stand for it. The first syntect token that exists wins.
pub const LANGUAGES: &[(&str, &[&str], &[&str])] = &[
    ("arduino", &["ino"], &["ino", "Arduino", "cpp"]),
    ("bash", &["sh", "zsh"], &["bash", "sh", "Bourne Again Shell (bash)"]),
    ("c", &["h"], &["c", "C"]),
    ("cpp", &["hpp", "cc", "hh", "c++", "h++", "cxx", "hxx"], &["cpp", "C++"]),
    ("csharp", &["cs", "c#"], &["cs", "C#"]),
    ("css", &[], &["css", "CSS"]),
    ("diff", &["patch"], &["diff", "Diff"]),
    ("go", &["golang"], &["go", "Go"]),
    ("graphql", &["gql"], &["graphql", "GraphQL"]),
    ("ini", &[], &["ini", "INI"]),
    ("java", &["jsp"], &["java", "Java"]),
    ("javascript", &["js", "jsx", "mjs", "cjs"], &["js", "JavaScript"]),
    ("json", &["jsonc", "json5"], &["json", "JSON"]),
    ("kotlin", &["kt", "kts"], &["kt", "Kotlin"]),
    ("less", &[], &["less", "Less"]),
    ("lua", &[], &["lua", "Lua"]),
    ("makefile", &["mk", "mak", "make"], &["mk", "Makefile"]),
    ("markdown", &["md", "mkdown", "mkd"], &["md", "Markdown"]),
    ("objectivec", &["mm", "objc", "obj-c", "obj-c++", "objective-c++"], &["m", "Objective-C", "ObjC"]),
    ("perl", &["pl", "pm"], &["pl", "Perl"]),
    ("php", &[], &["php", "PHP"]),
    ("php-template", &[], &["blade.php", "HTML (Rails)", "PHP", "php"]),
    ("plaintext", &["text", "txt"], &[]),
    ("python", &["py", "gyp", "ipython"], &["py", "Python"]),
    ("python-repl", &["pycon"], &["py", "Python"]),
    ("r", &[], &["r", "R"]),
    ("ruby", &["rb", "gemspec", "podspec", "thor", "irb"], &["rb", "Ruby"]),
    ("rust", &["rs"], &["rs", "Rust"]),
    ("scss", &[], &["scss", "SCSS", "Sass"]),
    ("shell", &["console", "shellsession"], &["sh", "Shell-Unix-Generic", "bash"]),
    ("sql", &[], &["sql", "SQL"]),
    ("swift", &[], &["swift", "Swift"]),
    ("typescript", &["ts", "tsx", "mts", "cts"], &["ts", "TypeScript"]),
    ("vbnet", &["vb"], &["vb", "VB.NET", "Visual Basic"]),
    ("wasm", &[], &["wat", "WebAssembly"]),
    ("xml", &["html", "xhtml", "rss", "atom", "xjb", "xsd", "xsl", "plist", "wsf", "svg"], &["xml", "XML"]),
    ("yaml", &["yml"], &["yaml", "YAML"]),
];

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// The syntect grammar for a code block's language label, case-insensitively, or `None` for plain text.
pub fn syntax_for(label: &str) -> Option<&'static SyntaxReference> {
    let label = label.trim().to_ascii_lowercase();
    let (_, _, tokens) = LANGUAGES.iter().find(|(name, aliases, _)| *name == label || aliases.contains(&label.as_str()))?;
    tokens
        .iter()
        .find_map(|t| SYNTAXES.find_syntax_by_token(t))
        .filter(|s| s.name != "Plain Text")
}

/// Markers that vote for a language when a block names none, as highlight.js's `highlightAuto` lets each grammar's
/// keywords vote. A marker is a literal; its weight is how little it appears in anything else. Prose scores nothing.
const MARKERS: &[(&str, &[(&str, u32)])] = &[
    ("rs", &[("fn ", 1), ("let mut ", 3), ("println!", 3), ("-> ", 1), ("impl ", 2), ("&self", 3), ("use std::", 3), ("pub fn ", 3), ("#[derive", 3), ("match ", 1), ("::new(", 2), ("&mut ", 2)]),
    ("py", &[("def ", 2), ("import ", 1), ("self.", 2), ("elif ", 3), ("print(", 2), ("__init__", 3), ("None", 1), ("lambda ", 2), ("from ", 1), (":\n    ", 2), ("True", 1)]),
    ("js", &[("function ", 2), ("const ", 2), ("=> ", 2), ("console.log", 3), ("let ", 1), ("require(", 3), ("document.", 2), ("===", 2), ("var ", 1), ("export ", 2), ("undefined", 2)]),
    ("ts", &[("interface ", 2), (": string", 3), (": number", 3), ("export type ", 3), (" as const", 3), ("readonly ", 3), (": boolean", 3), ("<T>", 2)]),
    ("go", &[("func ", 3), ("package ", 3), (":= ", 3), ("fmt.", 3), ("go func", 3), ("chan ", 3), ("defer ", 3)]),
    ("java", &[("public class ", 4), ("public static void main", 5), ("System.out.", 4), ("private ", 1), ("new ", 1), ("import java.", 4), ("@Override", 3), ("extends ", 1)]),
    ("cs", &[("using System", 5), ("namespace ", 2), ("Console.Write", 4), ("public static void", 2), ("string[] ", 3), ("var ", 1), (" async Task", 4)]),
    ("c", &[("#include <", 5), ("int main(", 4), ("printf(", 3), ("malloc(", 3), ("->", 1), ("void ", 1), ("sizeof(", 3), ("#define ", 3), ("char *", 2)]),
    ("cpp", &[("std::", 4), ("#include <iostream>", 4), ("cout <<", 4), ("template <", 3), ("nullptr", 3), ("namespace ", 1), ("::", 1), ("vector<", 3)]),
    ("rb", &[("def ", 1), ("end\n", 2), ("puts ", 3), ("attr_accessor", 4), ("require '", 3), ("do |", 3), ("@", 1), ("elsif ", 3), (".each ", 2), ("unless ", 3)]),
    ("php", &[("<?php", 6), ("$this->", 4), ("echo ", 1), ("function ", 1), ("$_", 3), ("->", 1), ("foreach (", 3), ("array(", 2)]),
    ("lua", &[("local ", 3), ("function(", 1), ("end\n", 1), ("then\n", 3), ("require(\"", 2), ("nil", 2), ("elseif ", 4), ("ipairs(", 4)]),
    ("swift", &[("func ", 1), ("let ", 1), ("var ", 1), ("guard ", 4), ("import UIKit", 5), ("import Foundation", 5), ("-> ", 1), ("@objc", 4), ("if let ", 4)]),
    ("kt", &[("fun ", 4), ("val ", 3), ("println(", 2), ("data class ", 5), ("when (", 3), ("override fun", 5), ("?.", 1)]),
    ("sql", &[("SELECT ", 4), ("FROM ", 2), ("WHERE ", 2), ("INSERT INTO ", 5), ("CREATE TABLE ", 5), ("JOIN ", 2), ("GROUP BY ", 3), ("ORDER BY ", 3), ("select ", 2), ("from ", 0), ("where ", 1), ("insert into ", 5), ("create table ", 5)]),
    ("css", &[("{\n  ", 1), (": #", 2), ("px;", 3), ("margin", 2), ("padding", 2), ("display:", 3), ("color:", 3), ("background", 2), ("font-", 2), ("@media", 3), ("rem;", 3)]),
    ("html", &[("</div>", 3), ("</", 1), ("<div", 2), ("<span", 2), ("class=\"", 3), ("<a href", 3), ("<!DOCTYPE", 5), ("<html", 4), ("<p>", 2), ("/>", 1)]),
    ("yaml", &[(": \n  - ", 4), ("\n  - ", 2), ("---\n", 3), (": true", 1), (": false", 1), ("apiVersion:", 5), ("name: ", 1)]),
    ("sh", &[("#!/bin/", 6), ("echo ", 1), ("fi\n", 3), ("then\n", 2), (" && ", 1), ("$(", 2), ("sudo ", 3), ("apt ", 3), (" | grep", 3), ("export ", 1), ("; do", 3), ("done\n", 3)]),
    ("diff", &[("\n+++ ", 5), ("\n--- ", 5), ("@@ -", 5), ("diff --git", 6), ("\n+", 1), ("\n-", 1)]),
];
const DETECT_THRESHOLD: u32 = 5;
const DETECT_WINDOW: usize = 6 * 1024;
const DETECT_CACHE: usize = 200;



/// highlight.js's `highlightAuto`, cheaply: a shebang or `<?xml` line, whole-block JSON, then the language whose markers
/// score highest. Under a threshold the block stays plain, as it does when no grammar finds relevance. Cached by text.
pub fn detect(code: &str) -> Option<&'static SyntaxReference> {
    static CACHE: LazyLock<Mutex<HashMap<u64, Option<&'static SyntaxReference>>>> = LazyLock::new(Default::default);
    let key = {
        let mut h = DefaultHasher::new();
        code.hash(&mut h);
        h.finish()
    };
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = cache.get(&key) {
        return *found;
    }
    let found = detect_syntax(code);
    if cache.len() >= DETECT_CACHE {
        cache.clear();
    }
    cache.insert(key, found);
    found
}

fn detect_syntax(code: &str) -> Option<&'static SyntaxReference> {
    let code = code.trim_start();
    if code.is_empty() {
        return None;
    }
    if let Some(first) = SYNTAXES.find_syntax_by_first_line(code.lines().next().unwrap_or("")) {
        if first.name != "Plain Text" {
            return Some(first);
        }
    }
    if matches!(code.as_bytes()[0], b'{' | b'[') && serde_json::from_str::<serde_json::Value>(code).is_ok() {
        return SYNTAXES.find_syntax_by_token("json");
    }
    let mut end = code.len().min(DETECT_WINDOW);
    while !code.is_char_boundary(end) {
        end -= 1;
    }
    let window = &code[..end];
    MARKERS
        .iter()
        .map(|(token, markers)| (*token, markers.iter().filter(|(m, _)| window.contains(m)).map(|(_, w)| w).sum::<u32>()))
        .filter(|(_, score)| *score >= DETECT_THRESHOLD)
        .max_by_key(|(_, score)| *score)
        .and_then(|(token, _)| SYNTAXES.find_syntax_by_token(token))
        .filter(|s| s.name != "Plain Text")
}

/// Whether a label is one highlight.js has registered, so the block is highlighted as that language or, for `plaintext`, as none.
fn names_a_language(label: Option<&str>) -> bool {
    let label = label.map(|l| l.trim().to_ascii_lowercase()).unwrap_or_default();
    LANGUAGES.iter().any(|(name, aliases, _)| *name == label || aliases.contains(&label.as_str()))
}

const HIGHLIGHT_CACHE: usize = 128;
const HIGHLIGHT_CACHE_MAX_BYTES: usize = 32_768;

type HighlightSpan = (Range<usize>, Role);

#[derive(Default)]
struct HighlightCache {
    map: HashMap<(u64, usize), Vec<HighlightSpan>>,
    order: VecDeque<(u64, usize)>,
}

/// The coloured spans of `code`: ordered, non-overlapping, with plain stretches left out.
pub fn highlight(label: Option<&str>, code: &str) -> Vec<(Range<usize>, Role)> {
    if code.is_empty() {
        return Vec::new();
    }
    if code.len() > HIGHLIGHT_CACHE_MAX_BYTES {
        return highlight_uncached(label, code);
    }
    static CACHE: LazyLock<Mutex<HighlightCache>> = LazyLock::new(Default::default);
    let key = {
        let mut h = DefaultHasher::new();
        label.hash(&mut h);
        code.hash(&mut h);
        (h.finish(), code.len())
    };
    {
        let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(spans) = cache.map.get(&key) {
            return spans.clone();
        }
    }
    let out = highlight_uncached(label, code);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if !cache.map.contains_key(&key) {
        while cache.order.len() >= HIGHLIGHT_CACHE {
            if let Some(old) = cache.order.pop_front() {
                cache.map.remove(&old);
            }
        }
        cache.order.push_back(key);
        cache.map.insert(key, out.clone());
    }
    out
}

thread_local! {
    static SCOPE_ROLES: RefCell<HashMap<Scope, Option<Option<Role>>>> = RefCell::new(HashMap::new());
}

fn highlight_uncached(label: Option<&str>, code: &str) -> Vec<(Range<usize>, Role)> {
    let Some(syntax) = label.and_then(syntax_for).or_else(|| (!names_a_language(label)).then(|| detect(code)).flatten()) else {
        return Vec::new();
    };
    let mut parser = ParseState::new(syntax);
    let mut scopes = ScopeStack::new();
    let mut out: Vec<(Range<usize>, Role)> = Vec::new();
    SCOPE_ROLES.with(|cell| {
        let mut cache = cell.borrow_mut();
        let mut offset = 0;
        let mut push = |range: Range<usize>, scopes: &ScopeStack, out: &mut Vec<(Range<usize>, Role)>| {
            if range.is_empty() {
                return;
            }
            let role = scopes.scopes.iter().rev().find_map(|s| *cache.entry(*s).or_insert_with(|| decide(*s)));
            if let Some(Some(role)) = role {
                match out.last_mut() {
                    Some((last, r)) if last.end == range.start && *r == role => last.end = range.end,
                    _ => out.push((range, role)),
                }
            }
        };
        for line in LinesWithEndings::from(code) {
            if let Ok(ops) = parser.parse_line(line, &SYNTAXES) {
                let mut cursor = 0;
                for (index, op) in ops {
                    push(offset + cursor..offset + index, &scopes, &mut out);
                    let _ = scopes.apply(&op);
                    cursor = index;
                }
                push(offset + cursor..offset + line.len(), &scopes, &mut out);
            }
            offset += line.len();
        }
    });
    out
}

/// What one scope says about its text: `None` lets an enclosing scope decide, `Some(None)` is plain text and stops the
/// search, `Some(Some(role))` colours it.
fn decide(scope: Scope) -> Option<Option<Role>> {
    let s = scope.build_string();
    let is = |p: &str| s == p || s.strip_prefix(p).is_some_and(|rest| rest.starts_with('.'));
    let role = |r| Some(Some(r));
    if is("punctuation.definition.string") || is("punctuation.definition.comment") || is("source") || is("text") || is("invalid") {
        return None;
    }
    if is("comment") {
        return role(Role::Comment);
    }
    if is("string") {
        return role(Role::String);
    }
    if is("constant.numeric") || is("constant.language") || is("constant.other.symbol") || is("constant.other.color") {
        return role(Role::Number);
    }
    if is("keyword.operator.word") || is("keyword.operator.logical.python") {
        return role(Role::Keyword);
    }
    if is("keyword.operator") || is("keyword.other.unit") {
        return Some(None);
    }
    if is("keyword") || is("storage.modifier") {
        return role(Role::Keyword);
    }
    if is("storage.type") {
        let declares = ["class", "enum", "function", "impl", "interface", "module", "namespace", "struct", "trait", "type", "let", "var", "const"];
        return role(if declares.iter().any(|w| s.contains(w)) { Role::Keyword } else { Role::Type });
    }
    if is("storage") {
        return role(Role::Keyword);
    }
    if is("entity.name.function") || is("entity.name.section") || is("markup.heading") {
        return role(Role::Title);
    }
    if is("entity.name.class") || is("entity.name.type") || is("entity.name.struct") || is("entity.name.enum") || is("entity.name.trait") || is("entity.name.interface") || is("entity.other.inherited-class") {
        return role(Role::Type);
    }
    if is("entity.name.tag") {
        return Some(None);
    }
    if is("support.function") || is("support.macro") || is("support.class") || is("support.type.primitive") || is("support.type.builtin") {
        return role(Role::Type);
    }
    if is("support.type.property-name") || is("entity.other.attribute-name") || is("variable.parameter") || is("variable.other.member") || is("variable.other.property") || is("support.variable.property") {
        return role(Role::Attr);
    }
    if is("support.type") {
        return role(Role::Type);
    }
    if is("support.constant") {
        return role(Role::Number);
    }
    if is("markup.inserted") {
        return role(Role::String);
    }
    if is("markup.deleted") || is("markup.quote") {
        return role(Role::Comment);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_common_language_resolves_or_is_plain_by_design() {
        let plain: Vec<&str> = LANGUAGES.iter().filter(|(n, _, _)| syntax_for(n).is_none()).map(|(n, _, _)| *n).collect();
        eprintln!("resolved {}/{}; plain: {plain:?}", LANGUAGES.len() - plain.len(), LANGUAGES.len());
        assert_eq!(LANGUAGES.len(), 37, "the list is COMMON_LANGUAGES");
        let allowed = ["plaintext", "vbnet", "wasm"];
        let missing: Vec<&&str> = plain.iter().filter(|n| !allowed.contains(n)).collect();
        assert!(missing.is_empty(), "no grammar for {missing:?}");
    }

    #[test]
    fn aliases_reach_their_language() {
        for (alias, language) in [("js", "javascript"), ("ts", "typescript"), ("py", "python"), ("rs", "rust"), ("yml", "yaml"), ("sh", "bash")] {
            assert_eq!(syntax_for(alias).map(|s| &s.name), syntax_for(language).map(|s| &s.name), "{alias}");
        }
        assert!(syntax_for("nope").is_none());
    }

    #[test]
    fn the_rich_content_snippet_gets_the_roles_the_baseline_shows() {
        let code = r#"fn main() { let x = 42; println!("{}", x); }"#;
        let spans: Vec<(&str, Role)> = highlight(Some("rust"), code).into_iter().map(|(r, role)| (&code[r], role)).collect();
        eprintln!("{spans:?}");
        for want in [("fn", Role::Keyword), ("main", Role::Title), ("let", Role::Keyword), ("42", Role::Number)] {
            assert!(spans.contains(&want), "{want:?} in {spans:?}");
        }
        assert!(spans.iter().any(|(t, r)| t.contains("{}") && *r == Role::String), "{spans:?}");
    }

    #[test]
    fn comments_and_strings_across_lines_stay_ordered_and_in_bounds() {
        let code = "// c\nlet s = \"a\nb\";\n";
        let spans = highlight(Some("rust"), code);
        assert!(spans.windows(2).all(|w| w[0].0.end <= w[1].0.start));
        assert!(spans.iter().all(|(r, _)| r.end <= code.len() && code.is_char_boundary(r.start) && code.is_char_boundary(r.end)));
        assert_eq!(spans[0].1, Role::Comment);
    }

    #[test]
    fn an_unlabeled_block_is_detected_and_prose_stays_plain() {
        let spans = highlight(None, "fn main() { let mut x = 42; println!(\"{}\", x); }");
        assert!(spans.iter().any(|(_, r)| *r == Role::Keyword), "{spans:?}");
        assert!(highlight(Some("nope"), "def f(self):\n    print(1)\n").iter().any(|(_, r)| *r == Role::Keyword), "an unknown label is auto-detected");
        assert!(highlight(None, "the quick brown fox jumps over the lazy dog").is_empty());
        assert!(highlight(Some("plaintext"), "fn main() { let mut x = 42; println!(\"{}\", x); }").is_empty());
        assert!(highlight(None, "").is_empty());
    }

    #[test]
    fn detection_picks_the_language_of_common_snippets() {
        for (code, want) in [
            ("#!/bin/sh\necho hi\n", "Bourne Again Shell (bash)"),
            ("{\"a\": [1, 2]}", "JSON"),
            ("def f(self):\n    print(1)\n", "Python"),
            ("package main\nfunc main() {\n    fmt.Println(1)\n}", "Go"),
            ("SELECT id FROM t WHERE a = 1 ORDER BY id", "SQL"),
            ("<?xml version=\"1.0\"?><a/>", "XML"),
            ("console.log(1);\nconst a = () => 2;", "JavaScript"),
        ] {
            assert_eq!(detect(code).map(|s| s.name.as_str()), Some(want), "{code}");
        }
    }
}
