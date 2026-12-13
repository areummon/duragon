//! Open items left after the parity2 pass.
use std::cell::Cell;
use std::rc::Rc;

use duragon_app::state::Models;
use duragon_app::theme::{self};
use duragon_app::verify::harness::{launch, Fixture};
use duragon_core::model::Appearance;

#[test]
fn the_editor_redraws_itself_when_the_theme_changes() {
    let mut h = launch(Fixture::default());
    h.draw();
    let editor = h.cx.update(|cx| Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone())).expect("open editor");
    let redraws = Rc::new(Cell::new(0));
    let seen = redraws.clone();
    h.cx.update(|cx| cx.observe(&editor, move |_, _| seen.set(seen.get() + 1)).detach());
    h.cx.update(|cx| theme::update_inputs(cx, |i| i.appearance = if i.appearance == Appearance::Dark { Appearance::Light } else { Appearance::Dark }));
    h.draw();
    assert!(redraws.get() > 0, "a theme change must notify the editor view itself");
}
