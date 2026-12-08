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

fn enable_vim(h: &mut Harness) {
    let settings = h.cx.update(|cx| Models::get(cx).settings.clone());
    h.cx.update(|cx| settings.update(cx, |s, cx| s.update(|v| v.vim_mode = true, cx)));
    focus_editor(h);
}

fn head(h: &mut Harness) -> u32 {
    let ed = editor(h);
    h.cx.update(|cx| {
        let e = ed.read(cx);
        e.state().selection.head(&e.state().doc).get()
    })
}

fn body_start(h: &mut Harness) -> u32 {
    let ed = editor(h);
    h.cx.update(|cx| ed.read(cx).state().doc.children()[0].size() + 1)
}

fn put_cursor(h: &mut Harness, pos: u32) {
    let ed = editor(h);
    h.cx.update(|cx| {
        ed.update(cx, |e, cx| {
            let mut tr = e.state().tr(Origin::Command, e.now_ms());
            tr.set_selection(Selection::cursor(Pos::new(pos)));
            e.dispatch(tr, cx);
        });
    });
}

fn find_bar(h: &mut Harness) -> Entity<duragon_app::editor::find_bar::FindBar> {
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update(|cx| ws.read(cx).find_bar.clone())
}

fn open_find_layer(h: &mut Harness) {
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::FindBar, window, cx));
    })
    .expect("open find");
    h.settle();
    h.draw();
}

fn find_query(h: &mut Harness) -> (String, usize) {
    let ed = editor(h);
    h.cx.update(|cx| {
        let f = ed.read(cx).find_state();
        (f.query.clone(), f.matches.len())
    })
}

#[test]
fn vim_n_moves_the_caret_onto_the_next_match() {
    let mut h = one_note(&["cat dog cat bird cat"]);
    enable_vim(&mut h);
    let base = body_start(&mut h);
    put_cursor(&mut h, base);
    let ed = editor(&mut h);
    h.cx.update(|cx| ed.update(cx, |e, cx| e.set_find_query("cat", cx)));
    h.keys("n");
    assert_eq!(head(&mut h), base + 8, "n lands on the second cat");
    h.keys("n");
    assert_eq!(head(&mut h), base + 17, "and the third");
    h.keys("shift-n");
    assert_eq!(head(&mut h), base + 8, "N goes back");
}

#[test]
fn find_scrolls_an_offscreen_match_into_view() {
    let filler: Vec<String> = (0..60).map(|i| format!("Filler paragraph number {i} with a few words in it.")).collect();
    let mut paragraphs: Vec<&str> = filler.iter().map(String::as_str).collect();
    paragraphs.push("the needle is down here");
    let mut h = one_note(&paragraphs);
    focus_editor(&mut h);
    let ws = h.workspace.clone().expect("workspace");
    let scroll = |h: &mut Harness| h.cx.update(|cx| ws.read(cx).page.read(cx).scroll_y());
    assert!(scroll(&mut h) < 1.0);
    open_find_layer(&mut h);
    let ed = editor(&mut h);
    h.cx.update(|cx| ed.update(cx, |e, cx| e.set_find_query("needle", cx)));
    for _ in 0..4 {
        h.draw();
        h.advance(std::time::Duration::from_millis(50));
    }
    assert!(scroll(&mut h) > 500.0, "the match at the bottom was scrolled to, got {}", scroll(&mut h));
}

#[test]
fn find_bar_closes_when_the_note_changes() {
    let mut h = launch(Fixture {
        notes: vec![("One".into(), doc("One", &["alpha"])), ("Two".into(), doc("Two", &["beta"]))],
        replace_default_note: true,
        ..Fixture::default()
    });
    focus_editor(&mut h);
    open_find_layer(&mut h);
    assert!(h.snapshot().layers.iter().any(|l| l == "find-bar"));
    let other = h.snapshot().notes.iter().find(|n| Some(n.title.as_str()) != h.snapshot().open_note_title.as_deref()).map(|n| n.id.clone()).expect("other note");
    h.cx.update(|cx| Models::get(cx).session.clone().update(cx, |s, cx| s.open_note(other, cx)));
    h.settle();
    h.draw();
    h.settle();
    assert!(!h.snapshot().layers.iter().any(|l| l == "find-bar"), "find belongs to one note");
}

#[test]
fn vim_enter_in_find_keeps_highlights_until_escape() {
    let mut h = one_note(&["cat dog cat"]);
    enable_vim(&mut h);
    let base = body_start(&mut h);
    put_cursor(&mut h, base);
    open_find_layer(&mut h);
    let bar = find_bar(&mut h);
    h.cx.update(|cx| bar.update(cx, |b, cx| b.set_query("cat", cx)));
    h.keys("enter");
    h.settle();
    assert!(!h.snapshot().layers.iter().any(|l| l == "find-bar"), "Enter closes the bar");
    assert_eq!(find_query(&mut h), ("cat".to_string(), 2), "and keeps the matches highlighted");
    assert!(editor_focused(&mut h));
    h.keys("escape");
    assert_eq!(find_query(&mut h).0, "", "Escape in Normal mode clears them");
}

#[test]
fn vim_slash_clears_and_refocuses_an_open_find_bar() {
    let mut h = one_note(&["cat dog cat"]);
    enable_vim(&mut h);
    open_find_layer(&mut h);
    let bar = find_bar(&mut h);
    h.cx.update(|cx| bar.update(cx, |b, cx| b.set_query("cat", cx)));
    focus_editor(&mut h);
    h.keys("/");
    h.settle();
    h.draw();
    assert_eq!(h.cx.update(|cx| bar.read(cx).query(cx).to_string()), "", "/ starts a fresh search");
    assert_eq!(find_query(&mut h).0, "");
    let focused = h.cx.update_window(h.window, |_, window, cx| bar.read(cx).focus_handle(cx).is_focused(window)).expect("window");
    assert!(focused, "the find input has focus again");
}

#[test]
fn turning_vim_on_resets_to_normal_mode() {
    use duragon_editor::vim::VimMode;
    let mut h = one_note(&["alpha"]);
    let settings = h.cx.update(|cx| Models::get(cx).settings.clone());
    h.cx.update(|cx| settings.update(cx, |s, cx| s.update(|v| v.vim_mode = true, cx)));
    focus_editor(&mut h);
    h.keys("i");
    let ed = editor(&mut h);
    assert_eq!(h.cx.update(|cx| ed.read(cx).vim_mode()), VimMode::Insert);
    h.cx.update(|cx| settings.update(cx, |s, cx| s.update(|v| v.vim_mode = false, cx)));
    h.cx.update(|cx| settings.update(cx, |s, cx| s.update(|v| v.vim_mode = true, cx)));
    h.settle();
    assert_eq!(h.cx.update(|cx| ed.read(cx).vim_mode()), VimMode::Normal);
}

#[test]
fn escape_in_vim_insert_with_an_open_slash_menu_keeps_insert_mode() {
    use duragon_editor::vim::VimMode;
    let mut h = one_note(&[""]);
    enable_vim(&mut h);
    let base = body_start(&mut h);
    put_cursor(&mut h, base);
    h.keys("i");
    h.type_text("/");
    h.draw();
    let ed = editor(&mut h);
    assert!(h.cx.update(|cx| ed.read(cx).inline_menu().is_open()), "slash menu is open");
    h.keys("escape");
    assert!(!h.cx.update(|cx| ed.read(cx).inline_menu().is_open()), "Escape closes the menu");
    assert_eq!(h.cx.update(|cx| ed.read(cx).vim_mode()), VimMode::Insert, "and leaves Insert mode alone");
}

#[test]
fn escape_during_ime_composition_leaves_layers_alone() {
    use gpui_kit::EntityInputHandler;
    let mut h = one_note(&["Alpha"]);
    focus_editor(&mut h);
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Trash), window, cx));
    })
    .expect("open trash");
    let ed = editor(&mut h);
    h.cx.update_window(h.window, |_, window, cx| {
        ed.update(cx, |e, cx| e.replace_and_mark_text_in_range(None, "ni", None, window, cx));
    })
    .expect("compose");
    assert!(h.cx.update(|cx| ed.read(cx).is_composing()));
    let ws = h.workspace.clone().expect("workspace");
    let closed = h.cx.update_window(h.window, |_, window, cx| ws.update(cx, |w, cx| w.handle_escape(window, cx))).expect("esc");
    assert!(!closed);
    assert!(h.snapshot().layers.iter().any(|l| l == "modal:trash"), "Escape belongs to the IME while composing");
}
