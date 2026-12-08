//! Wave-1 follow-ups: focus given back as a layer leaves, and the smaller parity fixes verifiers found.
#![cfg(feature = "test-support")]

use std::time::Duration;

use duragon_app::editor::view::NoteEditor;
use duragon_app::state::{CustomizePage, Layer, Modal, Models};
use duragon_app::verify::harness::{launch, Fixture, Harness};
use gpui_kit::{Entity, FocusHandle, Focusable};
use serde_json::json;

fn one_note() -> Harness {
    let doc = json!({ "type": "doc", "content": [
        { "type": "title", "content": [{ "type": "text", "text": "Focus" }] },
        { "type": "paragraph", "content": [{ "type": "text", "text": "Alpha beta" }] }
    ] });
    launch(Fixture { notes: vec![("Focus".into(), doc)], replace_default_note: true, ..Fixture::default() })
}

fn editor(h: &mut Harness) -> Entity<NoteEditor> {
    h.cx.update(|cx| Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor"))
}

fn focus(h: &mut Harness, handle: FocusHandle) {
    h.cx.update_window(h.window, |_, window, cx| window.focus(&handle, cx)).expect("focus");
    h.settle();
    h.draw();
}

fn focus_editor(h: &mut Harness) {
    let ed = editor(h);
    let handle = h.cx.update(|cx| ed.read(cx).focus_handle(cx));
    focus(h, handle);
}

fn editor_focused(h: &mut Harness) -> bool {
    let ed = editor(h);
    h.cx.update_window(h.window, |_, window, cx| ed.read(cx).focus_handle(cx).is_focused(window)).expect("window")
}

fn open(h: &mut Harness, layer: Layer) {
    h.cx.update_window(h.window, |_, window, cx| Models::cloned(cx).layers.update(cx, |l, cx| l.open(layer, window, cx))).expect("open");
    h.settle();
    h.draw();
}

fn close_top(h: &mut Harness) {
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.close_top(window, cx));
    })
    .expect("close");
    h.settle();
}

fn focused_in(h: &mut Harness, handle: &FocusHandle) -> bool {
    h.cx.update_window(h.window, |_, window, cx| handle.contains_focused(window, cx)).expect("window")
}

#[test]
fn closing_a_dialog_gives_the_note_focus_before_its_exit_animation_ends() {
    for modal in [Modal::Customize(CustomizePage::General), Modal::History, Modal::Trash] {
        let mut h = one_note();
        focus_editor(&mut h);
        open(&mut h, Layer::Modal(modal.clone()));
        let ws = h.workspace.clone().expect("workspace");
        let dialog = h.cx.update(|cx| match &modal {
            Modal::Customize(_) => Some(ws.read(cx).customize.read(cx).focus_handle()),
            Modal::History => Some(ws.read(cx).history.read(cx).focus_handle()),
            _ => None,
        });
        if let Some(dialog) = &dialog {
            focus(&mut h, dialog.clone());
            assert!(focused_in(&mut h, dialog), "focus moved into {modal:?}");
        }
        close_top(&mut h);
        assert!(editor_focused(&mut h), "{modal:?}: keys typed while it fades out reach the note");
        h.advance(Duration::from_millis(400));
        h.draw();
        assert!(editor_focused(&mut h), "{modal:?}: and the note keeps focus afterwards");
    }
}

#[test]
fn focus_falls_back_to_the_top_dialog_then_the_note_when_the_saved_handle_is_gone() {
    let mut h = one_note();
    focus_editor(&mut h);
    open(&mut h, Layer::Modal(Modal::Customize(CustomizePage::General)));

    let gone = h.cx.update(|cx| cx.focus_handle());
    focus(&mut h, gone);
    open(&mut h, Layer::Modal(Modal::History));
    close_top(&mut h);
    let ws = h.workspace.clone().expect("workspace");
    let customize = h.cx.update(|cx| ws.read(cx).customize.read(cx).focus_handle());
    h.draw();
    assert!(focused_in(&mut h, &customize), "closing a popover over a dialog lands in the dialog");

    close_top(&mut h);
    h.advance(Duration::from_millis(400));
    h.draw();
    assert!(editor_focused(&mut h), "with no dialog left the note takes focus");
}
