//! The note editor view: projection, leaf maps, geometry, IME, bindings, and the element that paints them.
pub mod bindings;
pub mod caret;
pub mod code;
pub mod code_tools;
pub mod element;
pub mod find_bar;
pub mod geometry;
pub mod image_paste;
pub mod images;
pub mod ime;
pub mod layout;
pub mod leafmap;
pub mod math;
pub mod menus;
pub mod open;
#[cfg(any(test, feature = "test-support"))]
pub mod stage;
pub mod project;
pub mod riddle;
pub mod toolbar;
pub mod view;
pub mod vim_bridge;
pub mod widgets;
