//! The note schema as stored in ProseMirror JSON, plus the content rules.
use std::sync::Arc;

use serde_json::Value;



#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HeadingLevel(u8);

impl HeadingLevel {
    pub const H1: Self = Self(1);
    pub const H2: Self = Self(2);
    pub const H3: Self = Self(3);
    pub const H4: Self = Self(4);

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

/// A node type without its attrs: the identity ProseMirror compares `NodeType` objects by.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Doc,
    Title,
    Paragraph,
    Heading,
    Blockquote,
    BulletList,
    OrderedList,
    ListItem,
    CodeBlock,
    HorizontalRule,
    Image,
    HardBreak,
    NoteLink,
    Text,
    Opaque,
}

impl Kind {
    /// The type with its default attrs, as `type.create()`. `None` for text and unknown nodes.
    pub fn default_type(self) -> Option<NodeType> {
        Some(match self {
            Self::Doc => NodeType::Doc,
            Self::Title => NodeType::Title,
            Self::Paragraph => NodeType::Paragraph,
            Self::Heading => NodeType::Heading(HeadingLevel(1)),
            Self::Blockquote => NodeType::Blockquote,
            Self::BulletList => NodeType::BulletList,
            Self::OrderedList => NodeType::OrderedList { start: 1, kind: None },
            Self::ListItem => NodeType::ListItem,
            Self::CodeBlock => NodeType::CodeBlock { language: None },
            Self::HorizontalRule => NodeType::HorizontalRule,
            Self::Image => NodeType::Image { id: "".into(), ext: "".into(), alt: "".into(), w: 0, h: 0 },
            Self::HardBreak => NodeType::HardBreak,
            Self::NoteLink => NodeType::NoteLink { id: "".into(), title: "".into() },
            Self::Text | Self::Opaque => return None,
        })
    }
    pub fn is_leaf(self) -> bool {
        matches!(self, Self::HorizontalRule | Self::Image | Self::HardBreak | Self::NoteLink | Self::Text | Self::Opaque)
    }
    pub fn is_inline(self) -> bool {
        matches!(self, Self::Text | Self::HardBreak | Self::NoteLink)
    }
    pub fn is_textblock(self) -> bool {
        matches!(self, Self::Title | Self::Paragraph | Self::Heading | Self::CodeBlock)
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
    /// A stored picture: `id` is the sha256 of the file (content-addressed under `attachments/`), `w` and `h` its pixel size.
    Image { id: Arc<str>, ext: Arc<str>, alt: Arc<str>, w: u32, h: u32 },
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
            (Self::Opaque(v), Self::TextColor(_)) | (Self::TextColor(_), Self::Opaque(v)) => v.get("type").and_then(Value::as_str) == Some("textColor"),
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
        let iter = marks.into_iter();
        let mut set = Self(Vec::with_capacity(iter.size_hint().0));
        for m in iter {
            set.insert(m);
        }
        set
    }
    fn insert(&mut self, m: Mark) {
        for other in &self.0 {
            if *other == m || (!m.excludes(other) && other.excludes(&m)) {
                return;
            }
        }
        self.0.retain(|other| !m.excludes(other));
        let pos = self.0.iter().position(|other| other.rank() > m.rank()).unwrap_or(self.0.len());
        self.0.insert(pos, m);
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
        for other in &self.0 {
            if other == m || (!m.excludes(other) && other.excludes(m)) {
                return self.clone();
            }
        }
        let mut out = Vec::with_capacity(self.0.len() + 1);
        let mut placed = false;
        for other in &self.0 {
            if m.excludes(other) {
                continue;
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
        if !self.0.iter().any(|o| o == m) {
            return self.clone();
        }
        MarkSet(self.0.iter().filter(|o| *o != m).cloned().collect())
    }
    pub fn without_type(&self, m: &Mark) -> MarkSet {
        if !self.0.iter().any(|o| o.same_type(m)) {
            return self.clone();
        }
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
            Self::HorizontalRule | Self::Image { .. } | Self::HardBreak | Self::NoteLink { .. } | Self::Text | Self::Opaque(_)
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
                | Self::Image { .. }
        )
    }
    pub fn is_list(&self) -> bool {
        matches!(self, Self::BulletList | Self::OrderedList { .. })
    }
    /// ProseMirror `isolating`: editing never crosses its boundary (the title).
    pub fn is_isolating(&self) -> bool {
        matches!(self, Self::Title)
    }
    /// ProseMirror `defining`: the node keeps its type when its content is replaced around it.
    pub fn is_defining(&self) -> bool {
        matches!(self, Self::Title | Self::Blockquote | Self::Heading(_) | Self::CodeBlock { .. } | Self::ListItem)
    }
    /// ProseMirror `code`: newline-in-code and exit-code apply.
    pub fn is_code(&self) -> bool {
        matches!(self, Self::CodeBlock { .. })
    }
    /// ProseMirror `selectable`: a hard break is the one inline node that is not.
    pub fn is_selectable(&self) -> bool {
        !matches!(self, Self::Text | Self::HardBreak)
    }
    /// ProseMirror `inlineContent`: the node holds inline children.
    pub fn inline_content(&self) -> bool {
        self.is_textblock()
    }
    /// ProseMirror `isAtom`: text and every leaf.
    pub fn is_atom(&self) -> bool {
        self.is_leaf()
    }
    pub fn allows_marks(&self) -> bool {
        !matches!(self, Self::Title | Self::CodeBlock { .. })
    }
    /// ProseMirror `NodeType.allowsMarks`.
    pub fn allows_mark_set(&self, marks: &MarkSet) -> bool {
        self.allows_marks() || marks.is_empty()
    }
    /// ProseMirror `NodeType.allowedMarks`.
    pub fn allowed_marks(&self, marks: &MarkSet) -> MarkSet {
        if self.allows_marks() {
            marks.clone()
        } else {
            MarkSet::new()
        }
    }
    /// Identity of the type, ignoring attrs, as ProseMirror compares `NodeType` objects.
    pub fn kind(&self) -> Kind {
        match self {
            Self::Doc => Kind::Doc,
            Self::Title => Kind::Title,
            Self::Paragraph => Kind::Paragraph,
            Self::Heading(_) => Kind::Heading,
            Self::Blockquote => Kind::Blockquote,
            Self::BulletList => Kind::BulletList,
            Self::OrderedList { .. } => Kind::OrderedList,
            Self::ListItem => Kind::ListItem,
            Self::CodeBlock { .. } => Kind::CodeBlock,
            Self::HorizontalRule => Kind::HorizontalRule,
            Self::Image { .. } => Kind::Image,
            Self::HardBreak => Kind::HardBreak,
            Self::NoteLink { .. } => Kind::NoteLink,
            Self::Text => Kind::Text,
            Self::Opaque(_) => Kind::Opaque,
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
            Self::Image { .. } => "image",
            Self::HardBreak => "hardBreak",
            Self::NoteLink { .. } => "noteLink",
            Self::Text => "text",
            Self::Opaque(_) => "opaque",
        }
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
