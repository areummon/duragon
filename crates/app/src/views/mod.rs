//! The app shell views (P4), palette/lifecycle/header/dialog surfaces (P5),
//! customize/mind/tell surfaces (P6), and chat/InkText/drawings (P7).
pub mod chat;
pub mod customize;
pub mod drawing;
pub mod history;
pub mod ink_text;
pub mod listening_pill;
pub mod margin;
pub mod mind_dialog;
pub mod note_header;
pub mod page;
pub mod palette;
pub mod sidebar;
pub mod tell_card;
pub mod symbol_tip;
pub mod thread_card;
pub mod thread_dialog;
pub mod thread_motion;
pub mod time_fmt;
pub mod top_bar;
pub mod trash;
pub mod vim_pill;
pub mod workspace;

pub use workspace::Workspace;
