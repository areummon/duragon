//! `duragon-editor`: the note document model. Pure: no UI dependency.
//!
//! The model is a port of ProseMirror's: `step`, `mapping`, `fit`, `structure`, `transform` and `tx` are
//! prosemirror-transform and prosemirror-state's transaction, `history` is prosemirror-history, and `commands` and
//! `pm_commands` are the Tiptap and ProseMirror commands the editor runs. Positions count UTF-8 bytes in text where
//! ProseMirror counts UTF-16 units; that is the one intended difference and no stored value depends on it.
pub mod commands;
pub mod content;
pub mod corpus;
pub mod fit;
pub mod history;
pub mod json;
pub mod mapping;
pub mod node;
pub mod pm_commands;
pub mod pos;
pub mod schema;
pub mod slice;
pub mod state;
pub mod step;
pub mod structure;
pub mod text;
pub mod transform;
pub mod tx;

pub use json::{parse_doc, to_json, to_saved_json};
pub use mapping::{Assoc, MapResult, Mapping, StepMap};
pub use node::{BlockKey, Fragment, Node};
pub use pos::{NodeRange, Pos, ResolvedPos};
pub use schema::{HeadingLevel, Kind, Mark, MarkSet, NodeType, TextColor};
pub use slice::Slice;
pub use state::{Applied, EditorState, Selection};
pub use step::Step;
pub use tx::{Origin, Transaction};
