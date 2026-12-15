//! The verification seams: one snapshot, typed element ids, one command set, and two ways to drive it (the headless
//! harness and the debug-only socket driver).
#[cfg(any(test, feature = "test-support"))]
pub mod bounds;
pub mod drive;
#[cfg(all(feature = "driver", unix, debug_assertions))]
pub mod driver;
#[cfg(any(test, feature = "test-support"))]
pub mod harness;
#[cfg(any(test, feature = "test-support"))]
pub mod demos;
#[cfg(any(test, feature = "test-support"))]
pub mod parity;
#[cfg(any(test, feature = "test-support"))]
pub mod probe;
#[cfg(any(test, feature = "test-support"))]
pub mod states;
pub mod snapshot;
pub mod test_id;
