//! A Svelte transition on a `{#key}` block is local: it plays when the key changes, and not when the block comes into
//! being with its parent (a menu opening, a dialog mounting). A switch always starts from the beginning, since the old
//! block is destroyed at once and a new one made.
use gpui_kit::*;

use super::{presence, Enter, Visual};

/// Which view a scope shows and how many times it has changed since the scope was last reset.
type Switches = (Option<String>, u32);

fn switches(scope: &str, window: &mut Window, cx: &mut App) -> Entity<Switches> {
    window.use_keyed_state(ElementId::from(SharedString::from(format!("{scope}-switches"))), cx, |_, _| Switches::default())
}

/// The key and visual of the view `view` of `scope`. The first view after a reset is shown as it is.
pub fn on_switch(scope: &str, view: &str, enter: Enter, window: &mut Window, cx: &mut App) -> (SharedString, Visual) {
    let state = switches(scope, window, cx);
    let (last, n) = state.read(cx).clone();
    let n = match last.as_deref() {
        Some(l) if l == view => n,
        Some(_) => n + 1,
        None => 0,
    };
    state.update(cx, |s, _| *s = (Some(view.to_string()), n));
    let key = SharedString::from(format!("{scope}-view-{n}"));
    if n == 0 {
        return (key, Visual::SHOWN);
    }
    let v = presence(key.clone(), true, enter, window, cx).unwrap_or(Visual::SHOWN);
    (key, v)
}

/// The scope went away: its next first view mounts with it, without a transition.
pub fn reset_switches(scope: &str, window: &mut Window, cx: &mut App) {
    let state = switches(scope, window, cx);
    if state.read(cx).0.is_some() {
        state.update(cx, |s, _| *s = Switches::default());
    }
}
