//! Where a named element was last painted, so a test can click it by position.
use std::cell::RefCell;
use std::collections::HashMap;

use gpui_kit::{canvas, div, Bounds, IntoElement, ParentElement, Pixels, Styled};

thread_local! {
    static PAINTED: RefCell<HashMap<String, Bounds<Pixels>>> = RefCell::new(HashMap::new());
}

pub fn record(key: &str, bounds: Bounds<Pixels>) {
    PAINTED.with(|p| {
        p.borrow_mut().insert(key.to_owned(), bounds);
    });
}

/// An invisible box over its parent, which must be positioned, that records the parent's bounds under `key`.
pub fn mark(key: String) -> impl IntoElement {
    div().absolute().top_0().left_0().size_full().child(canvas(move |bounds, _, _| record(&key, bounds), |_, _, _, _| {}).absolute().size_full())
}

pub fn painted(key: &str) -> Option<Bounds<Pixels>> {
    PAINTED.with(|p| p.borrow().get(key).copied())
}

pub fn forget() {
    PAINTED.with(|p| p.borrow_mut().clear());
}

pub fn matching(prefix: &str) -> Vec<(String, Bounds<Pixels>)> {
    PAINTED.with(|p| p.borrow().iter().filter(|(k, _)| k.starts_with(prefix)).map(|(k, b)| (k.clone(), *b)).collect())
}
