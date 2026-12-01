//! Syntax highlighting for code blocks: syntect's grammars (bat's collection through `two-face`, the backend
//! gpui-component's own highlighter uses) with their TextMate scopes folded into the seven `code-*` roles of spec 1.3.
//!
//! highlight.js, which the Tauri app runs, names a language by its own name or an alias (`js`, `py`) and falls back to
//! auto-detection for an unlabeled block. Here a label resolves through `LANGUAGES`, and a block with no label or an
//! unknown one is plain text. Auto-detection is a known deviation, and bat has no grammar for vbnet or wasm: 35 of the 37.
use std::ops::Range;
use std::sync::LazyLock;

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

/// The 37 languages of `COMMON_LANGUAGES` (`src/lib/rich.ts`), each with the highlight.js aliases and the syntect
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

/// The coloured spans of `code`: ordered, non-overlapping, with plain stretches left out.
pub fn highlight(label: Option<&str>, code: &str) -> Vec<(Range<usize>, Role)> {
    let Some(syntax) = label.and_then(syntax_for) else {
        return Vec::new();
    };
    let mut parser = ParseState::new(syntax);
    let mut scopes = ScopeStack::new();
    let mut out: Vec<(Range<usize>, Role)> = Vec::new();
    let mut cache: std::collections::HashMap<Scope, Option<Option<Role>>> = std::collections::HashMap::new();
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
    fn an_unlabeled_block_is_plain() {
        assert!(highlight(None, "fn main() {}").is_empty());
    }
}
