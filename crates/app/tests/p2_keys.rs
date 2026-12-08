//! Parity pass 2, unit keys: focus on Escape, the selection toolbar's keyboard and pointer rules, find, and Vim.
#![cfg(feature = "test-support")]

use duragon_app::editor::view::NoteEditor;
use duragon_app::state::{AppAction, Layer, Modal, Models, SidebarMode, VoiceMode};
use duragon_app::verify::harness::{launch, Fixture, Harness};
use duragon_editor::{Origin, Pos, Selection};
use gpui_kit::{Entity, Focusable};
use serde_json::{json, Value};

fn doc(title: &str, paragraphs: &[&str]) -> Value {
    let mut content = vec![json!({ "type": "title", "content": [{ "type": "text", "text": title }] })];
    for p in paragraphs {
        content.push(json!({ "type": "paragraph", "content": [{ "type": "text", "text": p }] }));
    }
    json!({ "type": "doc", "content": content })
}

fn one_note(paragraphs: &[&str]) -> Harness {
    launch(Fixture { notes: vec![("Keys".into(), doc("Keys", paragraphs))], replace_default_note: true, ..Fixture::default() })
}

fn editor(h: &mut Harness) -> Entity<NoteEditor> {
    h.cx.update(|cx| Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("active editor"))
}

fn focus_editor(h: &mut Harness) {
    let ed = editor(h);
    h.cx.update_window(h.window, |_, window, cx| {
        let fh = ed.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
    })
    .expect("focus editor");
    h.settle();
    h.draw();
}

fn editor_focused(h: &mut Harness) -> bool {
    let ed = editor(h);
    h.cx.update_window(h.window, |_, window, cx| ed.read(cx).focus_handle(cx).is_focused(window)).expect("window")
}

/// Selects `from..to` counted in characters from the start of the first body paragraph.
fn select_body(h: &mut Harness, from: u32, to: u32) {
    let ed = editor(h);
    h.cx.update(|cx| {
        ed.update(cx, |e, cx| {
            let base = e.state().doc.children()[0].size() + 1;
            let mut tr = e.state().tr(Origin::Command, e.now_ms());
            tr.set_selection(Selection::new(Pos::new(base + from), Pos::new(base + to)));
            e.dispatch(tr, cx);
        });
    });
    h.draw();
}

fn toolbar_fired(h: &mut Harness) -> bool {
    h.snapshot().last_action.as_deref() == Some(AppAction::RiddleSelection.id())
}

#[test]
fn escape_on_pinned_sidebar_keeps_editor_focus() {
    let mut h = one_note(&["Alpha beta"]);
    let ws_focus = {
        let ws = h.workspace.clone().expect("workspace");
        h.cx.update(|cx| ws.read(cx).focus_handle())
    };
    h.cx.update_window(h.window, |_, window, cx| {
        window.focus(&ws_focus, cx);
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Sidebar(SidebarMode::Pinned), window, cx));
    })
    .expect("open sidebar");
    focus_editor(&mut h);
    h.keys("escape");
    h.draw();
    assert!(!h.snapshot().layers.contains(&"sidebar:pinned".to_string()), "Escape closed the sidebar");
    assert!(editor_focused(&mut h), "the caret stays in the note");
}

#[test]
fn escape_closing_a_modal_gives_focus_back_to_the_note() {
    let mut h = one_note(&["Alpha beta"]);
    focus_editor(&mut h);
    h.keys("ctrl-k");
    h.draw();
    assert!(h.snapshot().layers.iter().any(|l| l == "modal:palette"));
    assert!(!editor_focused(&mut h));
    h.keys("escape");
    h.advance(std::time::Duration::from_millis(400));
    h.draw();
    assert!(editor_focused(&mut h), "focus the palette displaced returns to the note");
}

#[test]
fn mod_enter_ignored_unless_the_editor_has_focus() {
    let mut h = one_note(&["Alpha beta gamma"]);
    focus_editor(&mut h);
    select_body(&mut h, 0, 5);

    let ws_focus = {
        let ws = h.workspace.clone().expect("workspace");
        h.cx.update(|cx| ws.read(cx).focus_handle())
    };
    h.cx.update_window(h.window, |_, window, cx| window.focus(&ws_focus, cx)).expect("blur editor");
    h.keys("ctrl-enter");
    assert!(!toolbar_fired(&mut h), "Mod+Enter with the editor unfocused is left to whoever has focus");

    focus_editor(&mut h);
    h.keys("ctrl-enter");
    assert!(toolbar_fired(&mut h), "Mod+Enter with the editor focused asks the Mind");
}

#[test]
fn press_outside_the_editor_hides_the_selection_toolbar() {
    let mut h = one_note(&["Alpha beta gamma"]);
    focus_editor(&mut h);
    select_body(&mut h, 0, 5);
    let ws = h.workspace.clone().expect("workspace");
    let tb = h.cx.update(|cx| ws.read(cx).selection_toolbar.clone());
    assert!(h.cx.update(|cx| tb.read(cx).is_active(cx)), "toolbar shows for the selection");
    h.cx.update_window(h.window, |_, window, cx| tb.update(cx, |t, cx| t.on_outside_press(window, cx))).expect("window");
    assert!(!h.cx.update(|cx| tb.read(cx).is_active(cx)), "an outside press hides it");
}

#[test]
fn toolbar_shows_for_a_selection_in_a_code_block() {
    let mut h = launch(Fixture {
        notes: vec![(
            "Code".into(),
            json!({ "type": "doc", "content": [
                { "type": "title", "content": [{ "type": "text", "text": "Code" }] },
                { "type": "codeBlock", "attrs": { "language": "rust" }, "content": [{ "type": "text", "text": "let x = 1;" }] }
            ] }),
        )],
        replace_default_note: true,
        ..Fixture::default()
    });
    focus_editor(&mut h);
    select_body(&mut h, 0, 3);
    let ws = h.workspace.clone().expect("workspace");
    let tb = h.cx.update(|cx| ws.read(cx).selection_toolbar.clone());
    assert!(h.cx.update(|cx| tb.read(cx).is_active(cx)));
}

#[test]
fn escape_closes_a_modal_before_the_selection_toolbar() {
    let mut h = one_note(&["Alpha beta gamma"]);
    focus_editor(&mut h);
    select_body(&mut h, 0, 5);
    let ws = h.workspace.clone().expect("workspace");
    let tb = h.cx.update(|cx| ws.read(cx).selection_toolbar.clone());
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Trash), window, cx));
    })
    .expect("open trash");
    h.draw();
    h.cx.update_window(h.window, |_, window, cx| ws.update(cx, |w, cx| w.handle_escape(window, cx))).expect("esc");
    assert!(!h.snapshot().layers.iter().any(|l| l == "modal:trash"), "the modal closed first");
    assert!(h.cx.update(|cx| tb.read(cx).is_active(cx)), "the toolbar waited its turn");
}

#[test]
fn escape_stops_hands_free_listening_even_when_the_find_bar_swallows_it() {
    let mut h = one_note(&["Alpha"]);
    h.cx.update_window(h.window, |_, window, cx| {
        let models = Models::cloned(cx);
        models.layers.update(cx, |l, cx| l.open(Layer::FindBar, window, cx));
        models.voice.update(cx, |v, cx| v.seed_listening(VoiceMode::Hands, [0.2; 5], cx));
    })
    .expect("open find and listen");
    h.draw();
    h.keys("escape");
    assert_eq!(h.cx.update(|cx| Models::get(cx).voice.read(cx).mode), VoiceMode::Off);
}

#[test]
fn keymap_matches_after_rebinding_and_reset() {
    use duragon_app::state::Chord;
    let mut h = one_note(&["Alpha"]);
    h.cx.update(|cx| {
        let km = Models::get(cx).keymap.clone();
        km.update(cx, |k, cx| {
            k.set_override(AppAction::FindNote, Chord::parse("mod+p").unwrap(), cx).expect("rebind");
            let ks = gpui_kit::Keystroke::parse("ctrl-p").unwrap();
            assert_eq!(k.match_keystroke(&ks), Some(AppAction::FindNote));
            let old = gpui_kit::Keystroke::parse("ctrl-k").unwrap();
            assert_eq!(k.match_keystroke(&old), None, "the old chord no longer matches");
            k.reset(AppAction::FindNote, cx);
            assert_eq!(k.match_keystroke(&old), Some(AppAction::FindNote));
        });
    });
}
