//! The note editor view: projection, leaf maps, geometry, IME, bindings, and the element that paints them.
pub mod bindings;
pub mod code;
pub mod element;
pub mod geometry;
pub mod ime;
pub mod layout;
pub mod leafmap;
pub mod open;
#[cfg(any(test, feature = "test-support"))]
pub mod stage;
pub mod project;
pub mod view;
pub mod vim_bridge;
