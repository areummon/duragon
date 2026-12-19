//! The note schema's content rules, ProseMirror's `ContentMatch` for the six content expressions the schema has.
//!
//! doc `title block+`, title and code block `text*`, paragraph and heading `inline*`, blockquote `block+`, lists
//! `listItem+`, list item `paragraph block*`. Each parent is a tiny DFA: an optional required first child, then
//! repeats of one child set. This is the only place the content table lives; `valid_content`, `can_replace` and the
//! fitter all go through it.
use crate::node::{Fragment, Node};
use crate::schema::{Kind, MarkSet, NodeType};

#[derive(Clone, Copy)]
enum Set {
    Block,
    Inline,
    Text,
    Item,
}

impl Set {
    /// In schema order, which decides what `fill_before` and `find_wrapping` try first (paragraph is the default
    /// block, as Tiptap gives it priority 1000).
    fn members(self) -> &'static [Kind] {
        match self {
            Set::Block => &[
                Kind::Paragraph,
                Kind::Blockquote,
                Kind::BulletList,
                Kind::Heading,
                Kind::HorizontalRule,
                Kind::Image,
                Kind::OrderedList,
                Kind::CodeBlock,
            ],
            Set::Inline => &[Kind::HardBreak, Kind::Text, Kind::NoteLink],
            Set::Text => &[Kind::Text],
            Set::Item => &[Kind::ListItem],
        }
    }
    /// Unknown stored nodes stand in wherever their position needs: a block among blocks, an inline among inlines.
    fn contains(self, k: Kind) -> bool {
        k == Kind::Opaque && !matches!(self, Set::Text | Set::Item) || self.members().contains(&k)
    }
}

struct Spec {
    prefix: Option<Kind>,
    rest: Option<Set>,
    plus: bool,
}

fn spec(k: Kind) -> Spec {
    let (prefix, rest, plus) = match k {
        Kind::Doc => (Some(Kind::Title), Some(Set::Block), true),
        Kind::Title | Kind::CodeBlock => (None, Some(Set::Text), false),
        Kind::Paragraph | Kind::Heading => (None, Some(Set::Inline), false),
        Kind::Blockquote => (None, Some(Set::Block), true),
        Kind::BulletList | Kind::OrderedList => (None, Some(Set::Item), true),
        Kind::ListItem => (Some(Kind::Paragraph), Some(Set::Block), false),
        _ => (None, None, false),
    };
    Spec { prefix, rest, plus }
}

/// A position inside a parent's content expression. States: 0 before the required first child, 1 after it (or at the
/// start when there is none), 2 after one or more repeats.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ContentMatch {
    parent: Kind,
    state: u8,
}

impl ContentMatch {
    pub fn start(parent: Kind) -> Self {
        Self { parent, state: u8::from(spec(parent).prefix.is_none()) }
    }

    pub fn valid_end(&self) -> bool {
        let s = spec(self.parent);
        match self.state {
            0 => false,
            1 => !s.plus,
            _ => true,
        }
    }

    pub fn match_type(&self, ty: &NodeType) -> Option<ContentMatch> {
        self.match_kind(ty.kind())
    }

    pub fn match_kind(&self, k: Kind) -> Option<ContentMatch> {
        let s = spec(self.parent);
        if self.state == 0 {
            return (s.prefix == Some(k)).then_some(Self { state: 1, ..*self });
        }
        s.rest.filter(|set| set.contains(k)).map(|_| Self { state: 2, ..*self })
    }

    pub fn match_fragment(&self, frag: &Fragment, start: usize, end: usize) -> Option<ContentMatch> {
        let mut cur = *self;
        for i in start..end {
            cur = cur.match_type(frag.child(i).ty())?;
        }
        Some(cur)
    }

    fn edge_kinds(&self) -> &'static [Kind] {
        let s = spec(self.parent);
        if self.state == 0 {
            return match s.prefix {
                Some(Kind::Title) => &[Kind::Title],
                Some(Kind::Paragraph) => &[Kind::Paragraph],
                _ => &[],
            };
        }
        s.rest.map_or(&[], Set::members)
    }

    /// The creatable child kinds that can come next, with where each leads (ProseMirror's `next` edges).
    pub fn edges(&self) -> Vec<(Kind, ContentMatch)> {
        let next_state = if self.state == 0 { 1 } else { 2 };
        self.edge_kinds().iter().map(|&k| (k, Self { state: next_state, ..*self })).collect()
    }

    /// First creatable non-text child kind: ProseMirror's `defaultType`.
    pub fn default_type(&self) -> Option<NodeType> {
        self.edge_kinds().iter().copied().find(|&k| k != Kind::Text).and_then(Kind::default_type)
    }

    /// ProseMirror's `fillBefore`: the shortest run of nodes to insert so `after` (from `start_index`) fits.
    pub fn fill_before(&self, after: &Fragment, to_end: bool, start_index: usize) -> Option<Fragment> {
        if let Some(done) = self.match_fragment(after, start_index, after.len()) {
            if !to_end || done.valid_end() {
                return Some(Fragment::empty());
            }
        }
        fn search(m: ContentMatch, after: &Fragment, to_end: bool, start: usize, seen: &mut Vec<ContentMatch>, types: &mut Vec<Kind>) -> Option<Fragment> {
            if let Some(done) = m.match_fragment(after, start, after.len()) {
                if !to_end || done.valid_end() {
                    let nodes: Option<Vec<Node>> = types.iter().map(|k| create_and_fill(&k.default_type()?)).collect();
                    return Some(Fragment::from_vec(nodes?));
                }
            }
            let next_state = if m.state == 0 { 1 } else { 2 };
            for &k in m.edge_kinds() {
                let next = ContentMatch { state: next_state, ..m };
                if k != Kind::Text && !seen.contains(&next) {
                    seen.push(next);
                    types.push(k);
                    if let Some(found) = search(next, after, to_end, start, seen, types) {
                        return Some(found);
                    }
                    types.pop();
                }
            }
            None
        }
        search(*self, after, to_end, start_index, &mut vec![*self], &mut Vec::new())
    }

    /// ProseMirror's `findWrapping`: the kinds to nest around a `target` so it fits here, outermost first.
    pub fn find_wrapping(&self, target: Kind) -> Option<Vec<Kind>> {
        struct Active {
            m: ContentMatch,
            kind: Option<Kind>,
            via: Option<usize>,
        }
        let mut arena = vec![Active { m: *self, kind: None, via: None }];
        let mut seen: Vec<Kind> = Vec::new();
        let mut i = 0;
        while i < arena.len() {
            let (m, here) = (arena[i].m, i);
            i += 1;
            if m.match_kind(target).is_some() {
                let mut out = Vec::new();
                let mut cur = Some(here);
                while let Some(c) = cur {
                    if let Some(k) = arena[c].kind {
                        out.push(k);
                    }
                    cur = arena[c].via;
                }
                out.reverse();
                return Some(out);
            }
            let from_type = arena[here].kind.is_some();
            let next_state = if m.state == 0 { 1 } else { 2 };
            for &k in m.edge_kinds() {
                let next = ContentMatch { state: next_state, ..m };
                if !k.is_leaf() && !seen.contains(&k) && (!from_type || next.valid_end()) {
                    seen.push(k);
                    arena.push(Active { m: ContentMatch::start(k), kind: Some(k), via: Some(here) });
                }
            }
        }
        None
    }
}

/// ProseMirror's `createAndFill` with no given content: the node with every required child made up.
pub fn create_and_fill(ty: &NodeType) -> Option<Node> {
    create_and_fill_with(ty, Fragment::empty(), MarkSet::new())
}

pub fn create_and_fill_with(ty: &NodeType, content: Fragment, marks: MarkSet) -> Option<Node> {
    let start = ContentMatch::start(ty.kind());
    let content = if content.size() > 0 {
        let before = start.fill_before(&content, false, 0)?;
        before.append(&content)
    } else {
        content
    };
    let matched = start.match_fragment(&content, 0, content.len())?;
    let after = matched.fill_before(&Fragment::empty(), true, 0)?;
    Some(Node::with_fragment(ty.clone(), content.append(&after), marks, crate::node::BlockKey::fresh()))
}

impl NodeType {
    pub fn content_match(&self) -> ContentMatch {
        ContentMatch::start(self.kind())
    }

    /// ProseMirror's `validContent`.
    pub fn valid_content(&self, content: &Fragment) -> bool {
        match self.content_match().match_fragment(content, 0, content.len()) {
            Some(m) if m.valid_end() => content.iter().all(|c| self.allows_mark_set(c.marks())),
            _ => false,
        }
    }

    /// ProseMirror's `compatibleContent`: two parents whose content can start with a common child may be joined.
    pub fn compatible_content(&self, other: &NodeType) -> bool {
        self.kind() == other.kind() || {
            let a = self.content_match().edge_kinds();
            let b = other.content_match().edge_kinds();
            a.iter().any(|x| b.contains(x))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn kind_of(name: &str) -> Kind {
        match name {
            "doc" => Kind::Doc,
            "title" => Kind::Title,
            "paragraph" => Kind::Paragraph,
            "heading" => Kind::Heading,
            "blockquote" => Kind::Blockquote,
            "bulletList" => Kind::BulletList,
            "orderedList" => Kind::OrderedList,
            "listItem" => Kind::ListItem,
            "codeBlock" => Kind::CodeBlock,
            "horizontalRule" => Kind::HorizontalRule,
            "image" => Kind::Image,
            "hardBreak" => Kind::HardBreak,
            "noteLink" => Kind::NoteLink,
            "text" => Kind::Text,
            other => panic!("the oracle schema has a node type `{other}` that the Rust schema lacks; port it, then regenerate oracle/schema.json"),
        }
    }

    /// The content expression `spec` stands for, in ProseMirror's syntax.
    fn expression(k: Kind) -> String {
        let s = spec(k);
        let rest = match s.rest {
            None => None,
            Some(Set::Block) => Some("block"),
            Some(Set::Inline) => Some("inline"),
            Some(Set::Text) => Some("text"),
            Some(Set::Item) => Some("listItem"),
        };
        let prefix = s.prefix.and_then(Kind::default_type).map(|t| format!("{} ", t.name()));
        let suffix = if s.plus { "+" } else { "*" };
        format!("{}{}", prefix.unwrap_or_default(), rest.map(|r| format!("{r}{suffix}")).unwrap_or_default()).trim().to_string()
    }

    /// `oracle/schema.json` is the committed Tiptap/ProseMirror schema snapshot. This walks each node's ContentMatch
    /// DFA and allowed marks there and the hand-written ones here in lockstep.
    #[test]
    fn dfas_equal_the_schema_in_create_ts() {
        let dump: Value = serde_json::from_str(include_str!("../oracle/schema.json")).unwrap();
        let nodes = dump["nodes"].as_array().unwrap();
        let mut problems = Vec::new();
        let names: Vec<&str> = nodes.iter().map(|n| n["name"].as_str().unwrap()).collect();
        let ours = ["doc", "title", "paragraph", "heading", "blockquote", "bulletList", "orderedList", "listItem", "codeBlock", "horizontalRule", "image", "hardBreak", "noteLink", "text"];
        for n in &names {
            if !ours.contains(n) {
                problems.push(format!("the oracle schema has node `{n}`, which the Rust schema lacks"));
            }
        }
        for n in ours {
            if !names.contains(&n) {
                problems.push(format!("the Rust schema has node `{n}`, which the oracle schema lacks"));
            }
        }
        for n in nodes {
            let name = n["name"].as_str().unwrap();
            if !ours.contains(&name) {
                continue;
            }
            let k = kind_of(name);
            let (want, got) = (n["content"].as_str().unwrap(), expression(k));
            if !(want == got || k.is_leaf() && want.is_empty() && got.is_empty()) {
                problems.push(format!("{name}: content expression is `{want}` in the oracle schema, `{got}` here"));
            }
            // ProseMirror gives a node without inline content an empty mark set; nothing consults it there.
            if k.is_textblock() {
                let allowed: Vec<&str> = n["marks"].as_array().unwrap().iter().map(|m| m.as_str().unwrap()).collect();
                let all = ["bold", "code", "italic", "strike", "underline", "textColor"];
                let ours_allowed: &[&str] = if k.default_type().is_some_and(|t| t.allows_marks()) { &all } else { &[] };
                if allowed != ours_allowed {
                    problems.push(format!("{name}: allowed marks are {allowed:?} in the oracle schema, {ours_allowed:?} here"));
                }
            }
            let dfa = n["dfa"].as_array().unwrap();
            let mut seen: Vec<Vec<ContentMatch>> = vec![Vec::new(); dfa.len()];
            let mut queue = vec![(0usize, ContentMatch::start(k))];
            while let Some((s, m)) = queue.pop() {
                if seen[s].contains(&m) {
                    continue;
                }
                seen[s].push(m);
                let state = &dfa[s];
                if state["validEnd"].as_bool().unwrap() != m.valid_end() {
                    problems.push(format!("{name} state {s}: validEnd differs"));
                }
                let theirs: Vec<(Kind, usize)> = state["edges"].as_array().unwrap().iter().map(|e| (kind_of(e[0].as_str().unwrap()), e[1].as_u64().unwrap() as usize)).collect();
                let mine = m.edges();
                let (tk, mk): (Vec<Kind>, Vec<Kind>) = (theirs.iter().map(|e| e.0).collect(), mine.iter().map(|e| e.0).collect());
                if tk != mk {
                    problems.push(format!("{name} state {s}: edges are {tk:?} in the oracle schema, {mk:?} here"));
                }
                for (kind, next) in mine {
                    if let Some((_, t)) = theirs.iter().find(|e| e.0 == kind) {
                        queue.push((*t, next));
                    }
                }
            }
        }
        let ranks: Vec<&str> = dump["marks"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap()).collect();
        if ranks != ["bold", "code", "italic", "strike", "underline", "textColor"] {
            problems.push(format!("mark order in the oracle schema is {ranks:?}; `Mark`'s declaration order is the stored rank"));
        }
        if dump["marks"].as_array().unwrap().iter().any(|m| m["inclusive"] != true) {
            problems.push("a mark in the oracle schema is not inclusive; `ResolvedPos::marks_across` assumes every mark is".into());
        }
        assert!(problems.is_empty(), "the oracle schema and the DFAs in content.rs disagree:\n{}", problems.join("\n"));
    }
}
