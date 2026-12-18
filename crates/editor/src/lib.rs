//! `duragon-editor`: the note document model. Pure: no UI dependency.
//!
//! The model is a port of ProseMirror's: `step`, `mapping`, `fit`, `structure`, `transform` and `tx` are
//! prosemirror-transform and prosemirror-state's transaction, `history` is prosemirror-history, and `commands` and
//! `pm_commands` are the Tiptap and ProseMirror commands the editor runs. Positions count UTF-8 bytes in text where
//! ProseMirror counts UTF-16 units; that is the one intended difference and no stored value depends on it.
pub mod anchors;
pub mod changes;
pub mod clipboard;
pub mod commands;
pub(crate) mod content;
pub mod corpus;
pub mod decorations;
pub mod find;
pub(crate) mod fit;
pub mod history;
pub mod input_rules;
pub mod json;
pub mod keymap;
pub(crate) mod mapping;
pub mod math;
pub mod menus;
pub mod node;
pub(crate) mod pm_commands;
pub mod pos;
pub mod schema;
pub(crate) mod slice;
pub mod state;
pub(crate) mod step;
pub(crate) mod structure;
pub mod text;
pub(crate) mod transform;
pub mod tx;
pub mod vim;

pub use json::{parse_doc, to_json, to_json_string, to_saved_json, to_saved_json_string};
pub use mapping::{Assoc, MapResult, Mapping, StepMap};
pub use node::{BlockKey, Fragment, Node};
pub use pos::{NodeRange, Pos, ResolvedPos};
pub use schema::{HeadingLevel, Kind, Mark, MarkSet, NodeType, TextColor};
pub use slice::Slice;
pub use state::{Applied, EditorState, Selection};
pub use step::Step;
pub use tx::{Origin, Transaction};
