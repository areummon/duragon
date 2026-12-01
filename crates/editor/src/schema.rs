//! The note schema as stored in ProseMirror JSON (spec 7.1), plus the content rules.
use std::sync::Arc;

use serde_json::Value;

use crate::node::Node;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HeadingLevel(u8);

impl HeadingLevel {
    pub fn new(level: u8) -> Option<Self> {
        (1..=4).contains(&level).then_some(Self(level))
    }
    pub fn get(self) -> u8 {
        self.0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextColor {
    Gray,
    Brown,
    Red,
    Orange,
    Green,
    Blue,
    Purple,
}

impl TextColor {
    pub fn name(self) -> &'static str {
        match self {
            Self::Gray => "gray",
            Self::Brown => "brown",
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Purple => "purple",
        }
    }
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "gray" => Self::Gray,
            "brown" => Self::Brown,
            "red" => Self::Red,
            "orange" => Self::Orange,
            "green" => Self::Green,
            "blue" => Self::Blue,
            "purple" => Self::Purple,
            _ => return None,
        })
    }
}

/// Node types with their attrs. `Opaque` holds a stored node the schema does not know, verbatim: it is a size-1 atom
/// that survives a round trip and is never edited.
#[derive(Clone, PartialEq, Debug)]
pub enum NodeType {
    Doc,
    Title,
    Paragraph,
    Heading(HeadingLevel),
    Blockquote,
    BulletList,
    OrderedList { start: u32, kind: Option<Arc<str>> },
    ListItem,
    CodeBlock { language: Option<Arc<str>> },
    HorizontalRule,
    HardBreak,
    NoteLink { id: Arc<str>, title: Arc<str> },
    Text,
    Opaque(Arc<Value>),
}

/// Declaration order is Tiptap's schema mark rank, so a `MarkSet` sorts the way stored JSON does.
#[derive(Clone, PartialEq, Debug)]
pub enum Mark {
    Bold,
    Code,
    Italic,
    Strike,
    Underline,
    TextColor(TextColor),
    Opaque(Arc<Value>),
}

impl Mark {
    pub fn rank(&self) -> u8 {
        match self {
            Self::Bold => 0,
            Self::Code => 1,
            Self::Italic => 2,
            Self::Strike => 3,
            Self::Underline => 4,
            Self::TextColor(_) => 5,
            Self::Opaque(_) => 6,
        }
    }
    /// Marks of one type replace each other. Unknown marks only replace an identical one.
    pub fn same_type(&self, other: &Mark) -> bool {
        match (self, other) {
            (Self::Opaque(a), Self::Opaque(b)) => a == b,
            _ => self.rank() == other.rank(),
        }
    }
    /// Tiptap's code mark has `excludes: '_'`.
    pub fn excludes(&self, other: &Mark) -> bool {
        matches!(self, Self::Code) || self.same_type(other)
    }
}

/// Marks on one text node: sorted by rank, one per type.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct MarkSet(Vec<Mark>);

impl MarkSet {
    pub fn new() -> Self {
        Self(Vec::new())
    }
    /// Builds a set from stored order, applying the schema's sort and exclusion rules.
    pub fn from_marks(marks: impl IntoIterator<Item = Mark>) -> Self {
        marks.into_iter().fold(Self::new(), |set, m| set.with(&m))
    }
    pub fn as_slice(&self) -> &[Mark] {
        &self.0
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = &Mark> {
        self.0.iter()
    }
    pub fn contains(&self, m: &Mark) -> bool {
        self.0.contains(m)
    }
    pub fn has_type(&self, m: &Mark) -> bool {
        self.0.iter().any(|o| o.same_type(m))
    }
    /// ProseMirror's `Mark.addToSet`.
    pub fn with(&self, m: &Mark) -> MarkSet {
        let mut out = Vec::with_capacity(self.0.len() + 1);
        let mut placed = false;
        for other in &self.0 {
            if other == m {
                return self.clone();
            }
            if m.excludes(other) {
                continue;
            }
            if other.excludes(m) {
                return self.clone();
            }
            if !placed && other.rank() > m.rank() {
                out.push(m.clone());
                placed = true;
            }
            out.push(other.clone());
        }
        if !placed {
            out.push(m.clone());
        }
        MarkSet(out)
    }
    pub fn without(&self, m: &Mark) -> MarkSet {
        MarkSet(self.0.iter().filter(|o| *o != m).cloned().collect())
    }
    pub fn without_type(&self, m: &Mark) -> MarkSet {
        MarkSet(self.0.iter().filter(|o| !o.same_type(m)).cloned().collect())
    }
}

impl NodeType {
    pub fn is_text(&self) -> bool {
        matches!(self, Self::Text)
    }
    pub fn is_inline(&self) -> bool {
        matches!(self, Self::Text | Self::HardBreak | Self::NoteLink { .. })
    }
    pub fn is_textblock(&self) -> bool {
        matches!(self, Self::Title | Self::Paragraph | Self::Heading(_) | Self::CodeBlock { .. })
    }
    pub fn is_leaf(&self) -> bool {
        matches!(
            self,
            Self::HorizontalRule | Self::HardBreak | Self::NoteLink { .. } | Self::Text | Self::Opaque(_)
        )
    }
    /// A block that can stand in `block+` positions (everything but doc, title, list items and inline content).
    pub fn is_block(&self) -> bool {
        matches!(
            self,
            Self::Paragraph
                | Self::Heading(_)
                | Self::Blockquote
                | Self::BulletList
                | Self::OrderedList { .. }
                | Self::CodeBlock { .. }
                | Self::HorizontalRule
        )
    }
    pub fn is_list(&self) -> bool {
        matches!(self, Self::BulletList | Self::OrderedList { .. })
    }
    /// ProseMirror `defining`: content is kept when its parent is replaced around it.
    pub fn is_isolating(&self) -> bool {
        matches!(self, Self::Title)
    }
    pub fn allows_marks(&self) -> bool {
        !matches!(self, Self::Title | Self::CodeBlock { .. })
    }
    /// Whether `child` is a legal kind of child at all, ignoring counts and order.
    pub fn accepts(&self, child: &NodeType) -> bool {
        if matches!(child, Self::Opaque(_)) {
            return matches!(self, Self::Doc | Self::Blockquote | Self::ListItem | Self::Paragraph | Self::Heading(_));
        }
        match self {
            Self::Doc => child.is_block() || matches!(child, Self::Title),
            Self::Title | Self::CodeBlock { .. } => child.is_text(),
            Self::Paragraph | Self::Heading(_) => child.is_inline(),
            Self::Blockquote => child.is_block(),
            Self::BulletList | Self::OrderedList { .. } => matches!(child, Self::ListItem),
            Self::ListItem => child.is_block(),
            _ => false,
        }
    }
    pub fn name(&self) -> &str {
        match self {
            Self::Doc => "doc",
            Self::Title => "title",
            Self::Paragraph => "paragraph",
            Self::Heading(_) => "heading",
            Self::Blockquote => "blockquote",
            Self::BulletList => "bulletList",
            Self::OrderedList { .. } => "orderedList",
            Self::ListItem => "listItem",
            Self::CodeBlock { .. } => "codeBlock",
            Self::HorizontalRule => "horizontalRule",
            Self::HardBreak => "hardBreak",
            Self::NoteLink { .. } => "noteLink",
            Self::Text => "text",
            Self::Opaque(_) => "opaque",
        }
    }
    /// ProseMirror's `compatibleContent`: two parents whose content can start with a common type may be joined.
    pub fn compatible_content(&self, other: &NodeType) -> bool {
        fn firsts(t: &NodeType) -> &'static [&'static str] {
            match t {
                NodeType::Doc => &["title"],
                NodeType::Title | NodeType::CodeBlock { .. } => &["text"],
                NodeType::Paragraph | NodeType::Heading(_) => &["text", "hardBreak", "noteLink"],
                NodeType::Blockquote => &["paragraph", "heading", "blockquote", "list", "codeBlock", "horizontalRule"],
                NodeType::BulletList | NodeType::OrderedList { .. } => &["listItem"],
                NodeType::ListItem => &["paragraph"],
                _ => &[],
            }
        }
        let (a, b) = (firsts(self), firsts(other));
        std::mem::discriminant(self) == std::mem::discriminant(other) || a.iter().any(|x| b.contains(x))
    }
    /// The block that fills an empty block position.
    pub fn default_block() -> NodeType {
        NodeType::Paragraph
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SchemaError(pub String);

impl std::fmt::Display for SchemaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for SchemaError {}

/// The content table of spec 7.1, plus the mark rules (title and code take none).
pub fn content_allows(parent: &NodeType, children: &[Node]) -> bool {
    let kinds_ok = children.iter().all(|c| parent.accepts(c.ty()) && (parent.allows_marks() || c.marks().is_empty()));
    if !kinds_ok {
        return false;
    }
    let is_opaque = |n: &Node| matches!(n.ty(), NodeType::Opaque(_));
    match parent {
        NodeType::Doc => {
            children.len() >= 2
                && matches!(children[0].ty(), NodeType::Title)
                && children[1..].iter().all(|c| c.ty().is_block() || is_opaque(c))
        }
        NodeType::Blockquote => !children.is_empty() && children.iter().all(|c| c.ty().is_block() || is_opaque(c)),
        NodeType::BulletList | NodeType::OrderedList { .. } => {
            !children.is_empty() && children.iter().all(|c| matches!(c.ty(), NodeType::ListItem))
        }
        NodeType::ListItem => {
            matches!(children.first().map(|c| c.ty()), Some(NodeType::Paragraph))
                && children[1..].iter().all(|c| c.ty().is_block() || is_opaque(c))
        }
        NodeType::Title | NodeType::CodeBlock { .. } => children.iter().all(|c| c.ty().is_text()),
        NodeType::Paragraph | NodeType::Heading(_) => true,
        _ => children.is_empty(),
    }
}
