//! Parity pass 2, unit focusnav: Tab goes round the open dialog, the selection toolbar joins the Tab order, and an open
//! menu answers the arrow keys and Tab (`focus.ts`, `SelectionMenu.svelte`).
#![cfg(feature = "test-support")]

use duragon_app::state::{CustomizePage, Layer, Modal, Models};
use duragon_app::verify::harness::{launch, launch_with, Fixture, Harness, Root};
use duragon_app::views::note_header::HeaderMenu;
use duragon_core::model::{ThreadKind, ThreadStatus};
use duragon_editor::{Origin, Pos, Selection};
use gpui_kit::{px, size, Entity, FocusHandle, Focusable};
use serde_json::{json, Value};

fn doc(title: &str, paragraphs: &[&str]) -> Value {
    let mut content =
        vec![json!({ "type": "title", "content": [{ "type": "text", "text": title }] })];
    for p in paragraphs {
        content.push(json!({ "type": "paragraph", "content": [{ "type": "text", "text": p }] }));
    }
    json!({ "type": "doc", "content": content })
}

fn one_note(paragraphs: &[&str]) -> Harness {
    let mut h = launch(Fixture {
        notes: vec![("Keys".into(), doc("Keys", paragraphs))],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.cx.update_window(h.window, |_, w, _| w.activate_window())
        .expect("activate");
    h.settle();
    h
}

fn open(h: &mut Harness, layer: Layer) {
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(layer, window, cx));
    })
    .expect("open layer");
    h.settle();
    h.draw();
}

fn inside(h: &mut Harness, handle: &FocusHandle) -> bool {
    h.cx.update_window(h.window, |_, window, cx| {
        handle.contains_focused(window, cx)
    })
    .expect("window")
}

fn focused_is(h: &mut Harness, handle: &FocusHandle) -> bool {
    h.cx.update_window(h.window, |_, window, _| handle.is_focused(window))
        .expect("window")
}

/// A key down, and for Enter and Space the key up that a real keyboard sends after it.
fn press(h: &mut Harness, keys: &'static str) {
    h.keys(keys);
    if matches!(keys, "enter" | "space") {
        h.cx.update_window(h.window, |_, window, cx| {
            let keystroke = gpui_kit::Keystroke::parse(keys).expect("keystroke");
            window.dispatch_event(
                gpui_kit::PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke }),
                cx,
            );
        })
        .expect("key up");
    }
    h.draw();
}

fn editor(h: &mut Harness) -> Entity<duragon_app::editor::view::NoteEditor> {
    h.cx.update(|cx| {
        Models::get(cx)
            .session
            .read(cx)
            .scope()
            .and_then(|s| s.editor.clone())
            .expect("active editor")
    })
}

fn focus(h: &mut Harness, handle: &FocusHandle) {
    h.cx.update_window(h.window, |_, window, cx| window.focus(handle, cx))
        .expect("focus");
    h.settle();
    h.draw();
}

/// Tab and Shift+Tab, more times than the dialog has controls, never leave it.
fn assert_tab_is_trapped(h: &mut Harness, dialog: &FocusHandle) {
    assert!(inside(h, dialog), "the dialog takes focus as it opens");
    let mut visited = vec![h
        .cx
        .update_window(h.window, |_, window, cx| window.focused(cx))
        .expect("window")];
    for key in ["tab", "shift-tab"] {
        for n in 0..40 {
            press(h, key);
            assert!(inside(h, dialog), "{key} number {n} left the dialog");
            let now =
                h.cx.update_window(h.window, |_, window, cx| window.focused(cx))
                    .expect("window");
            if !visited.contains(&now) {
                visited.push(now);
            }
        }
    }
    assert!(
        visited.len() >= 2,
        "Tab moves focus between the dialog's controls"
    );
}

fn workspace(h: &Harness) -> Entity<duragon_app::views::workspace::Workspace> {
    h.workspace.clone().expect("workspace")
}

#[test]
fn tab_goes_round_inside_customize() {
    let mut h = one_note(&["Some words."]);
    open(
        &mut h,
        Layer::Modal(Modal::Customize(CustomizePage::General)),
    );
    let ws = workspace(&h);
    let dialog =
        h.cx.update(|cx| ws.read(cx).customize.read(cx).focus_handle());
    assert_tab_is_trapped(&mut h, &dialog);
}

#[test]
fn tab_goes_round_inside_history() {
    let mut h = one_note(&["Some words."]);
    open(&mut h, Layer::Modal(Modal::History));
    let ws = workspace(&h);
    let dialog =
        h.cx.update(|cx| ws.read(cx).history.read(cx).focus_handle());
    assert_tab_is_trapped(&mut h, &dialog);
}

#[test]
fn tab_goes_round_inside_trash() {
    let mut h = one_note(&["Some words."]);
    open(&mut h, Layer::Modal(Modal::Trash));
    let ws = workspace(&h);
    let dialog = h.cx.update(|cx| ws.read(cx).trash.read(cx).focus_handle());
    assert_tab_is_trapped(&mut h, &dialog);
}

#[test]
fn enter_presses_the_focused_close_button() {
    let mut h = one_note(&["Some words."]);
    open(&mut h, Layer::Modal(Modal::Trash));
    press(&mut h, "tab");
    press(&mut h, "enter");
    h.advance(std::time::Duration::from_millis(400));
    let still_open = h.cx.update(|cx| {
        Models::get(cx)
            .layers
            .read(cx)
            .has(|l| matches!(l, Layer::Modal(Modal::Trash)))
    });
    assert!(!still_open, "Enter on the close button closes the dialog");
}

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

fn first_toolbar_button(h: &mut Harness) -> Option<FocusHandle> {
    let ws = workspace(h);
    h.cx.update(|cx| ws.read(cx).selection_toolbar.read(cx).first_stop())
}

#[test]
fn tab_from_the_note_goes_to_the_toolbar_and_shift_tab_comes_back() {
    let mut h = one_note(&["Words to select here."]);
    let ed = editor(&mut h);
    let ed_focus = h.cx.update(|cx| ed.read(cx).focus_handle(cx));
    focus(&mut h, &ed_focus);
    select_body(&mut h, 0, 5);
    let first = first_toolbar_button(&mut h).expect("the toolbar is showing");

    press(&mut h, "tab");
    assert!(
        focused_is(&mut h, &first),
        "Tab from the note lands on the toolbar's first button"
    );
    press(&mut h, "tab");
    assert!(
        !focused_is(&mut h, &first) && !focused_is(&mut h, &ed_focus),
        "the next Tab goes on to the second button"
    );
    press(&mut h, "shift-tab");
    assert!(focused_is(&mut h, &first));
    press(&mut h, "shift-tab");
    assert!(
        focused_is(&mut h, &ed_focus),
        "Shift+Tab from the first button returns to the note"
    );
}

#[test]
fn enter_on_a_toolbar_button_acts_and_returns_to_the_note() {
    let mut h = one_note(&["Words to select here."]);
    let ed = editor(&mut h);
    let ed_focus = h.cx.update(|cx| ed.read(cx).focus_handle(cx));
    focus(&mut h, &ed_focus);
    select_body(&mut h, 0, 5);
    press(&mut h, "tab");
    // The first button is "Text"; the second is "Heading 1".
    press(&mut h, "tab");
    press(&mut h, "enter");
    let heading = h.cx.update(|cx| {
        let e = ed.read(cx);
        format!("{:?}", e.state().doc.children()[1].ty())
    });
    assert!(
        heading.contains("Heading"),
        "Enter on Heading 1 made a heading, got {heading}"
    );
    assert!(focused_is(&mut h, &ed_focus), "focus is back in the note");
}

#[test]
fn tab_with_nothing_selected_does_not_reach_a_toolbar() {
    let mut h = one_note(&["Words to select here."]);
    let ed = editor(&mut h);
    let ed_focus = h.cx.update(|cx| ed.read(cx).focus_handle(cx));
    focus(&mut h, &ed_focus);
    assert!(first_toolbar_button(&mut h).is_none());
    let next = h
        .cx
        .update_window(h.window, |_, window, cx| {
            window.focus_next(cx);
            let next = window.focused(cx);
            window.focus(&ed_focus, cx);
            next
        })
        .expect("probe")
        .expect("a stop after the note");
    press(&mut h, "tab");
    assert!(
        focused_is(&mut h, &next),
        "Tab goes to the control after the note"
    );
}

fn open_settings_menu_from_the_keyboard(h: &mut Harness) -> Option<FocusHandle> {
    let ws = workspace(h);
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .session
            .update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("open sidebar");
    h.settle();
    h.advance(std::time::Duration::from_millis(500));
    // A key press puts focus in keyboard mode, so the menu takes focus as it opens.
    press(h, "tab");
    let next = h.cx.update_window(h.window, |_, window, cx| {
        let opener = window.focused(cx);
        window.focus_next(cx);
        let next = window.focused(cx);
        if let Some(o) = opener {
            window.focus(&o, cx);
        }
        next
    })
    .expect("probe");
    h.cx.update_window(h.window, |_, window, cx| {
        let sidebar = ws.read(cx).sidebar.clone();
        sidebar.update(cx, |s, cx| s.open_settings_menu(true, window, cx));
    })
    .expect("open settings menu");
    h.settle();
    h.draw();
    h.draw();
    next
}

fn just_my_words(h: &mut Harness) -> bool {
    h.cx.update(|cx| Models::get(cx).settings.read(cx).value().just_my_words)
}

fn settings_menu_open(h: &mut Harness) -> bool {
    let ws = workspace(h);
    h.cx.update(|cx| ws.read(cx).sidebar.read(cx).has_open_popover())
}

#[test]
fn arrow_keys_walk_the_settings_menu_and_enter_picks() {
    let mut h = one_note(&["Words."]);
    open_settings_menu_from_the_keyboard(&mut h);
    assert!(settings_menu_open(&mut h));
    // Copy, Export, Import, Export all, Just my words.
    for _ in 0..4 {
        press(&mut h, "down");
    }
    press(&mut h, "enter");
    assert!(
        just_my_words(&mut h),
        "four Downs from the first item reach Just my words"
    );
}

#[test]
fn up_from_the_first_menu_item_wraps_to_the_last() {
    let mut h = one_note(&["Words."]);
    open_settings_menu_from_the_keyboard(&mut h);
    press(&mut h, "up");
    press(&mut h, "enter");
    h.advance(std::time::Duration::from_millis(400));
    let minds = h.cx.update(|cx| {
        Models::get(cx)
            .layers
            .read(cx)
            .has(|l| matches!(l, Layer::Modal(Modal::Customize(CustomizePage::Minds))))
    });
    assert!(minds, "the last item is Minds");
}

#[test]
fn tab_closes_the_menu_and_goes_on_from_its_opener() {
    let mut h = one_note(&["Words."]);
    let next = open_settings_menu_from_the_keyboard(&mut h).expect("a stop after the opener");
    press(&mut h, "down");
    press(&mut h, "tab");
    assert!(!settings_menu_open(&mut h), "Tab closes the menu");
    assert!(
        focused_is(&mut h, &next),
        "focus goes on to the control after the opener"
    );
}

#[test]
fn arrow_keys_walk_a_header_menu() {
    let mut h = one_note(&["Words."]);
    press(&mut h, "tab");
    let ws = workspace(&h);
    h.cx.update_window(h.window, |_, _, cx| {
        let header = ws.read(cx).page.read(cx).header.clone();
        header.update(cx, |hd, cx| hd.set_menu(Some(HeaderMenu::Mode), cx));
    })
    .expect("open mode menu");
    h.settle();
    h.draw();
    h.draw();
    press(&mut h, "down");
    press(&mut h, "enter");
    let mode = h.cx.update(|cx| {
        Models::get(cx)
            .session
            .read(cx)
            .scope()
            .map(|s| s.note.read(cx).note.mode)
    });
    assert_eq!(
        format!("{:?}", mode.expect("note")),
        "Asks",
        "Down from the first mode picks the second"
    );
}

fn thread_menu_h() -> Harness {
    let mut h = launch_with(
        Fixture {
            notes: vec![("Keys".into(), doc("Keys", &["Water boils at 90 degrees."]))],
            replace_default_note: true,
            open_threads: vec![("Keys".into(), "Water boils at 90 degrees.".into())],
            ..Fixture::default()
        },
        Root::App,
        size(px(1280.), px(860.)),
    );
    h.cx.update_window(h.window, |_, w, _| w.activate_window())
        .expect("activate");
    h.settle();
    h
}

fn thread_status(h: &mut Harness, id: &str) -> ThreadStatus {
    let id = id.to_string();
    h.cx.update(|cx| {
        let scope = Models::get(cx)
            .session
            .read(cx)
            .scope()
            .cloned()
            .expect("scope");
        scope
            .threads
            .read(cx)
            .list
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.status)
            .expect("thread")
    })
}

fn open_thread_menu(h: &mut Harness) -> String {
    h.draw();
    let tid = h.cx.update(|cx| {
        let scope = Models::get(cx)
            .session
            .read(cx)
            .scope()
            .cloned()
            .expect("scope");
        let tid = scope
            .threads
            .read(cx)
            .list
            .iter()
            .find(|t| t.kind == ThreadKind::Question)
            .map(|t| t.id.clone());
        tid.expect("seeded question thread")
    });
    let ws = workspace(h);
    let id = tid.clone();
    h.cx.update_window(h.window, |_, window, cx| {
        if let Some(threads) = Models::get(cx)
            .session
            .read(cx)
            .scope()
            .map(|s| s.threads.clone())
        {
            threads.update(cx, |th, cx| th.open_thread_in(Some(id.clone()), window, cx));
        }
    })
    .expect("open thread");
    h.draw();
    h.advance(std::time::Duration::from_millis(1600));
    press(h, "tab");
    h.cx.update_window(h.window, |_, _, cx| {
        let margin = ws.read(cx).page.read(cx).margin.clone();
        margin.update(cx, |m, cx| m.set_thread_menu(&tid, true, cx));
    })
    .expect("open thread menu");
    h.settle();
    h.draw();
    h.draw();
    tid
}

#[test]
fn arrow_keys_walk_a_thread_menu() {
    let mut h = thread_menu_h();
    let tid = open_thread_menu(&mut h);
    // Open full screen, Resolve, Copy, Read aloud, Make a note, Dismiss.
    press(&mut h, "down");
    press(&mut h, "enter");
    h.advance(std::time::Duration::from_millis(800));
    assert_eq!(
        thread_status(&mut h, &tid),
        ThreadStatus::Resolved,
        "one Down from the first item is Resolve"
    );
}

#[test]
fn up_in_a_thread_menu_wraps_to_dismiss() {
    let mut h = thread_menu_h();
    let tid = open_thread_menu(&mut h);
    press(&mut h, "up");
    press(&mut h, "enter");
    h.advance(std::time::Duration::from_millis(800));
    assert_eq!(thread_status(&mut h, &tid), ThreadStatus::Dismissed);
}

fn close_returns_focus_to_the_note(layer: impl FnOnce(&mut Harness) -> Layer, mut h: Harness) {
    let ed = editor(&mut h);
    let ed_focus = h.cx.update(|cx| ed.read(cx).focus_handle(cx));
    focus(&mut h, &ed_focus);
    let layer = layer(&mut h);
    open(&mut h, layer);
    assert!(
        !focused_is(&mut h, &ed_focus),
        "the dialog took focus as it opened"
    );
    h.advance(std::time::Duration::from_millis(700));
    h.draw();
    h.keys("escape");
    let ws = workspace(&h);
    for _ in 0..40 {
        h.advance(std::time::Duration::from_millis(16));
        h.cx.update(|cx| ws.update(cx, |_, cx| cx.notify()));
        h.draw();
    }
    assert!(
        focused_is(&mut h, &ed_focus),
        "closing the dialog gives focus back to the note"
    );
}

#[test]
fn a_menu_row_that_unmounts_with_focus_sends_it_to_the_note() {
    let mut h = one_note(&["Words."]);
    open_settings_menu_from_the_keyboard(&mut h);
    press(&mut h, "enter");
    h.advance(std::time::Duration::from_millis(600));
    h.draw();
    assert!(!settings_menu_open(&mut h));
    let ed = editor(&mut h);
    let ed_focus = h.cx.update(|cx| ed.read(cx).focus_handle(cx));
    assert!(
        focused_is(&mut h, &ed_focus),
        "focus falls to the note, not the workspace root"
    );
}

#[test]
fn closing_trash_gives_focus_back_to_the_note() {
    close_returns_focus_to_the_note(|_| Layer::Modal(Modal::Trash), one_note(&["Words."]));
}

#[test]
fn closing_a_full_screen_thread_gives_focus_back_to_the_note() {
    let mut h = thread_menu_h();
    h.draw();
    let tid = h.cx.update(|cx| {
        let scope = Models::get(cx)
            .session
            .read(cx)
            .scope()
            .cloned()
            .expect("scope");
        let list = scope.threads.read(cx).list.clone();
        list.first().expect("seeded thread").id.clone()
    });
    close_returns_focus_to_the_note(|_| Layer::Modal(Modal::ThreadFull(tid)), h);
}

#[test]
fn closing_a_drawing_gives_focus_back_to_the_note() {
    close_returns_focus_to_the_note(
        |_| {
            Layer::Modal(Modal::Drawing(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 10 10\"><path d=\"M1 1L9 9\"/></svg>".into(),
            ))
        },
        one_note(&["Words."]),
    );
}

fn open_settings_menu_with(h: &mut Harness, ed_focus: &FocusHandle) {
    let ws = workspace(h);
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .session
            .update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("open sidebar");
    h.settle();
    h.advance(std::time::Duration::from_millis(500));
    focus(h, ed_focus);
    h.cx.update_window(h.window, |_, window, cx| {
        let sidebar = ws.read(cx).sidebar.clone();
        sidebar.update(cx, |s, cx| s.open_settings_menu(true, window, cx));
    })
    .expect("open settings menu");
    h.settle();
    h.draw();
    h.draw();
}

#[test]
fn a_menu_opened_by_the_mouse_answers_the_arrow_keys() {
    let mut h = one_note(&["Words."]);
    let ed = editor(&mut h);
    let ed_focus = h.cx.update(|cx| ed.read(cx).focus_handle(cx));
    open_settings_menu_with(&mut h, &ed_focus);
    assert!(settings_menu_open(&mut h));
    assert!(
        focused_is(&mut h, &ed_focus),
        "a menu opened without the keyboard leaves focus in the note"
    );
    press(&mut h, "up");
    assert!(
        !focused_is(&mut h, &ed_focus),
        "Up moved focus into the menu"
    );
    press(&mut h, "enter");
    h.advance(std::time::Duration::from_millis(400));
    let minds = h.cx.update(|cx| {
        Models::get(cx)
            .layers
            .read(cx)
            .has(|l| matches!(l, Layer::Modal(Modal::Customize(CustomizePage::Minds))))
    });
    assert!(minds, "Up from outside lands on the last item, Minds");
}

#[test]
fn a_menu_opened_while_the_note_has_keyboard_focus_leaves_focus_in_the_note() {
    let mut h = one_note(&["Words."]);
    let ed = editor(&mut h);
    let ed_focus = h.cx.update(|cx| ed.read(cx).focus_handle(cx));
    focus(&mut h, &ed_focus);
    press(&mut h, "right");
    open_settings_menu_with(&mut h, &ed_focus);
    assert!(settings_menu_open(&mut h));
    assert!(
        focused_is(&mut h, &ed_focus),
        "only a focused button hands focus to its menu"
    );
}

/// Two notes, so the palette lists both. The note has focus, and the Settings menu is open over it as a mouse press leaves it.
fn note_with_settings_menu() -> (Harness, FocusHandle) {
    let mut h = launch(Fixture {
        notes: vec![
            ("Keys".into(), doc("Keys", &["One line.", "Two line."])),
            ("Other".into(), doc("Other", &["More."])),
        ],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.cx.update_window(h.window, |_, w, _| w.activate_window())
        .expect("activate");
    h.settle();
    let ed = editor(&mut h);
    let ed_focus = h.cx.update(|cx| ed.read(cx).focus_handle(cx));
    open_settings_menu_with(&mut h, &ed_focus);
    assert!(settings_menu_open(&mut h));
    (h, ed_focus)
}

fn settle_frames(h: &mut Harness) {
    for _ in 0..20 {
        h.advance(std::time::Duration::from_millis(30));
        h.draw();
    }
}

#[test]
fn the_palette_opened_over_a_menu_keeps_its_arrow_keys() {
    let (mut h, _) = note_with_settings_menu();
    h.keys("ctrl-k");
    settle_frames(&mut h);
    let ws = workspace(&h);
    let palette = h.cx.update(|cx| ws.read(cx).palette.clone());
    let field = h.cx.update(|cx| palette.read(cx).focus_handle(cx));
    let (before, count) = h.cx.update(|cx| (palette.read(cx).selected_index(), palette.read(cx).results().len()));
    assert!(count >= 2, "the palette lists more than one result");
    press(&mut h, "down");
    assert!(inside(&mut h, &field), "focus stays in the palette");
    assert_eq!(
        h.cx.update(|cx| palette.read(cx).selected_index()),
        before + 1,
        "Down moves the palette's selection"
    );
    assert!(!settings_menu_open(&mut h), "focus moving to the palette closes the menu");
}

#[test]
fn customize_opened_over_a_menu_keeps_tab_inside() {
    let (mut h, _) = note_with_settings_menu();
    h.keys("ctrl-,");
    settle_frames(&mut h);
    let ws = workspace(&h);
    let dialog = h.cx.update(|cx| ws.read(cx).customize.read(cx).focus_handle());
    assert_tab_is_trapped(&mut h, &dialog);
    assert!(!settings_menu_open(&mut h), "focus moving to Customize closes the menu");
}

#[test]
fn the_find_bar_opened_over_a_menu_keeps_focus_on_arrows() {
    let (mut h, _) = note_with_settings_menu();
    h.keys("ctrl-f");
    settle_frames(&mut h);
    let ws = workspace(&h);
    let bar = h.cx.update(|cx| ws.read(cx).find_bar.read(cx).focus_handle(cx));
    assert!(inside(&mut h, &bar), "the find bar takes focus");
    for key in ["down", "up", "down"] {
        press(&mut h, key);
        assert!(inside(&mut h, &bar), "{key} left the find bar");
    }
    assert!(!settings_menu_open(&mut h), "focus moving to the find bar closes the menu");
}

#[test]
fn closing_the_sidebar_closes_its_menu_and_arrows_go_back_to_the_note() {
    let (mut h, ed_focus) = note_with_settings_menu();
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .session
            .update(cx, |s, cx| s.set_sidebar(false, window, cx));
    })
    .expect("close sidebar");
    settle_frames(&mut h);
    let ed = editor(&mut h);
    select_body(&mut h, 0, 0);
    let caret = |h: &mut Harness| h.cx.update(|cx| ed.read(cx).state().selection);
    let before = caret(&mut h);
    press(&mut h, "down");
    assert!(focused_is(&mut h, &ed_focus), "Down leaves focus in the note");
    assert_ne!(caret(&mut h), before, "Down moves the note's caret");
    assert!(!settings_menu_open(&mut h), "the menu closes with the sidebar");
}

#[test]
fn a_row_that_swaps_the_menu_keeps_it_open_with_focus_on_its_first_row() {
    let mut h = one_note(&["Words."]);
    let ws = workspace(&h);
    let note_id = h.cx.update(|cx| {
        Models::get(cx).session.read(cx).scope().expect("scope").note.read(cx).note.meta.id.clone()
    });
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .session
            .update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("open sidebar");
    h.settle();
    h.advance(std::time::Duration::from_millis(500));
    press(&mut h, "tab");
    h.cx.update_window(h.window, |_, window, cx| {
        let sidebar = ws.read(cx).sidebar.clone();
        sidebar.update(cx, |s, cx| s.open_note_menu_for(&note_id, window, cx));
    })
    .expect("open note menu");
    h.settle();
    h.draw();
    h.draw();
    // Rename, then Move to folder, which swaps the rows for the folder list.
    press(&mut h, "down");
    press(&mut h, "enter");
    settle_frames(&mut h);
    assert!(settings_menu_open(&mut h), "the swapped menu stays open");
    // The folder list starts with No folder, which closes the menu.
    press(&mut h, "enter");
    settle_frames(&mut h);
    assert!(!settings_menu_open(&mut h), "focus was on the folder list's first row");
}

#[test]
fn a_mouse_opened_menu_that_swaps_its_rows_takes_focus_on_the_first_new_row() {
    let mut h = one_note(&["Words."]);
    let ws = workspace(&h);
    let note_id = h.cx.update(|cx| {
        Models::get(cx).session.read(cx).scope().expect("scope").note.read(cx).note.meta.id.clone()
    });
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("open sidebar");
    h.settle();
    h.advance(std::time::Duration::from_millis(500));
    let ed = editor(&mut h);
    let ed_focus = h.cx.update(|cx| ed.read(cx).focus_handle(cx));
    focus(&mut h, &ed_focus);
    h.cx.update_window(h.window, |_, window, cx| {
        let sidebar = ws.read(cx).sidebar.clone();
        sidebar.update(cx, |s, cx| s.open_note_menu_for(&note_id, window, cx));
    })
    .expect("open note menu");
    settle_frames(&mut h);
    assert!(focused_is(&mut h, &ed_focus), "a mouse-opened menu leaves focus in the note");
    press(&mut h, "down");
    press(&mut h, "down");
    press(&mut h, "enter");
    settle_frames(&mut h);
    assert!(settings_menu_open(&mut h), "the swapped menu stays open");
    assert!(!focused_is(&mut h, &ed_focus), "focus left the note for the folder list");
    press(&mut h, "enter");
    settle_frames(&mut h);
    assert!(!settings_menu_open(&mut h), "focus was on the folder list's first row, No folder");
}
