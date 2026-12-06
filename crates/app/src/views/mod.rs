//! The app shell views (P4), palette/lifecycle/header/dialog surfaces (P5),
//! and customize/mind/tell surfaces (P6).
pub mod customize;
pub mod history;
pub mod mind_dialog;
pub mod note_header;
pub mod page;
pub mod palette;
pub mod sidebar;
pub mod tell_card;
pub mod time_fmt;
pub mod top_bar;
pub mod trash;
pub mod vim_pill;
pub mod workspace;

pub use workspace::Workspace;
