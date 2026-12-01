//! The read-only note view: projection, leaf maps, geometry and the element that paints them.
pub mod code;
pub mod element;
pub mod geometry;
pub mod layout;
pub mod leafmap;
pub mod open;
#[cfg(any(test, feature = "test-support"))]
pub mod stage;
pub mod project;
pub mod tracked;
pub mod view;
