//! `duragon-editor`: the note document model. Pure: no UI dependency.
pub mod commands;
pub mod corpus;
pub mod history;
pub mod json;
pub mod mapping;
pub mod node;
pub mod pos;
pub mod schema;
pub mod state;
pub mod step;
pub mod text;
pub mod tx;

pub use json::{parse_doc, to_json, to_saved_json};
pub use mapping::{Assoc, Mapping, StepMap};
pub use node::{BlockKey, Fragment, Node};
pub use pos::{Pos, ResolvedPos};
pub use schema::{HeadingLevel, Mark, MarkSet, NodeType, TextColor};
pub use state::{EditorState, Selection};
pub use step::{Slice, Step};
pub use tx::{Origin, Transaction};
