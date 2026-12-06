//! Headless harness integration tests for the P4 app shell.
use std::time::Duration;

use duragon_app::state::{AppAction, CustomizePage, DragSide, Layer, Modal, Models, SidebarMode, APP_ACTIONS};
use duragon_app::verify::harness::{launch, Fixture};
use duragon_core::model::DeleteMode;
use gpui_kit::{Keystroke, Modifiers};
use serde_json::json;

fn note_doc(title: &str, body: &str) -> serde_json::Value {
    json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": title }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": body }] }
        ]
    })
}

#[test]
fn escape_closes_newest_layer_first_and_restores_focus() {
    let mut h = launch(Fixture::default());
    let ws = h.workspace.clone().expect("workspace");

    // Create three distinct focus handles to prove exact focus restoration across nested layers.
    let (f_base, f_sidebar, f_modal) = h.cx.update(|cx| (cx.focus_handle(), cx.focus_handle(), cx.focus_handle()));

    h.cx.update_window(h.window, |_, window, cx| {
        window.focus(&f_base, cx);
        assert!(f_base.is_focused(window));

        // 1. Open Sidebar while f_base has focus.
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Sidebar(SidebarMode::Pinned), window, cx));
        // Move focus into sidebar.
        window.focus(&f_sidebar, cx);
        assert!(f_sidebar.is_focused(window));

        // 2. Open Palette modal while f_sidebar has focus.
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Palette), window, cx));
        window.focus(&f_modal, cx);
        assert!(f_modal.is_focused(window));

        // 3. Open FindBar on top while f_modal has focus.
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::FindBar, window, cx));
    })
    .expect("open layers");
    h.settle();

    assert_eq!(h.snapshot().layers, vec!["sidebar:pinned", "modal:palette", "find-bar"]);

    // Escape #1: closes newest layer (FindBar) and restores f_modal.
    h.cx.update_window(h.window, |_, window, cx| {
        assert!(ws.update(cx, |ws, cx| ws.handle_escape(window, cx)));
        assert!(f_modal.is_focused(window), "Escape #1 must restore f_modal");
    })
    .expect("esc 1");
    assert_eq!(h.snapshot().layers, vec!["sidebar:pinned", "modal:palette"]);

    // Escape #2: closes Palette and restores f_sidebar.
    h.cx.update_window(h.window, |_, window, cx| {
        assert!(ws.update(cx, |ws, cx| ws.handle_escape(window, cx)));
        assert!(f_sidebar.is_focused(window), "Escape #2 must restore f_sidebar");
    })
    .expect("esc 2");
    assert_eq!(h.snapshot().layers, vec!["sidebar:pinned"]);

    // Escape #3: closes Sidebar and restores f_base.
    h.cx.update_window(h.window, |_, window, cx| {
        assert!(ws.update(cx, |ws, cx| ws.handle_escape(window, cx)));
        assert!(f_base.is_focused(window), "Escape #3 must restore f_base");
    })
    .expect("esc 3");
    assert!(h.snapshot().layers.is_empty());

    // Also verify keyboard Escape event dispatches through Workspace when focused.
    h.cx.update_window(h.window, |_, window, cx| {
        let ws_focus = ws.read(cx).focus_handle();
        window.focus(&ws_focus, cx);
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Customize(CustomizePage::General)), window, cx));
    })
    .expect("open customize");
    assert_eq!(h.snapshot().layers, vec!["modal:customize:general"]);
    h.keys("escape");
    assert!(h.snapshot().layers.is_empty(), "Escape keystroke must close top layer");
}

#[test]
fn delete_then_undo_against_real_temp_db() {
    let mut h = launch(Fixture {
        notes: vec![
            ("Alpha".into(), note_doc("Alpha", "Keep me")),
            ("Beta".into(), note_doc("Beta", "Delete and restore me")),
        ],
        replace_default_note: true,
        ..Fixture::default()
    });

    let before = h.snapshot();
    assert_eq!(before.notes.len(), 2);
    // Beta is newest so it is opened on boot.
    assert_eq!(before.open_note_title.as_deref(), Some("Beta"));
    let beta_id = before.notes[0].id.clone();
    assert_eq!(before.notes[0].title, "Beta");

    // Delete Beta to Duragon's Trash.
    h.cx.update(|cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.delete_note(beta_id.clone(), DeleteMode::Duragon, cx));
    });
    h.settle();

    let after_delete = h.snapshot();
    assert_eq!(after_delete.notes.len(), 1);
    assert_eq!(after_delete.notes[0].title, "Alpha");
    assert_eq!(after_delete.open_note_title.as_deref(), Some("Alpha"));
    assert_eq!(after_delete.toast.as_deref(), Some("Moved to Trash"));
    assert_eq!(after_delete.toast_action.as_deref(), Some("Undo"));
    // Real SQLite DB has only Alpha now.
    let db_after_delete = h.db().list_notes().expect("db list");
    assert_eq!(db_after_delete.len(), 1);
    assert_eq!(db_after_delete[0].title, "Alpha");

    // Trigger Undo from the toast.
    h.cx.update_window(h.window, |_, window, cx| {
        assert!(Models::cloned(cx).toasts.update(cx, |t, cx| t.trigger_action(window, cx)));
    })
    .expect("undo");
    h.settle();

    let after_undo = h.snapshot();
    assert_eq!(after_undo.notes.len(), 2);
    assert!(after_undo.toast.is_none(), "toast hides after Undo");
    assert_eq!(after_undo.open_note_id.as_deref(), Some(beta_id.as_str()), "Undo reopens the deleted note");
    // Real SQLite DB has both notes back, with Beta's content intact.
    let restored = h.db().get_note(&beta_id).expect("restored note in real db");
    assert_eq!(restored.meta.title, "Beta");
    assert!(duragon_core::doc::plain_text(&restored.doc).contains("Delete and restore me"));
}

#[test]
fn folder_move_is_persisted_and_rejects_cycles() {
    let mut h = launch(Fixture {
        folders: vec!["Parent".into(), "Child".into()],
        ..Fixture::default()
    });

    let snap = h.snapshot();
    let parent = snap.folders.iter().find(|f| f.name == "Parent").expect("Parent").id.clone();
    let child = snap.folders.iter().find(|f| f.name == "Child").expect("Child").id.clone();

    // Move Child inside Parent.
    h.cx.update(|cx| {
        let res = Models::cloned(cx).library.update(cx, |lib, cx| lib.move_folder(child.clone(), Some(parent.clone()), cx));
        assert!(res.is_ok(), "valid folder move should succeed");
    });
    h.settle();

    // Verify persistence in SQLite.
    let db_folders = h.db().list_folders().expect("list folders");
    let db_child = db_folders.iter().find(|f| f.id == child).expect("child in db");
    assert_eq!(db_child.parent_id.as_deref(), Some(parent.as_str()));

    // Refuses cycle: moving Parent inside Child must error and leave DB unchanged.
    h.cx.update(|cx| {
        let res = Models::cloned(cx).library.update(cx, |lib, cx| lib.move_folder(parent.clone(), Some(child.clone()), cx));
        assert!(res.is_err(), "cycle move must be rejected");
    });
    h.settle();
    let db_folders_after = h.db().list_folders().expect("list folders after cycle");
    let db_parent = db_folders_after.iter().find(|f| f.id == parent).expect("parent in db");
    assert_eq!(db_parent.parent_id, None);
}

#[test]
fn every_default_keybinding_dispatches_its_action() {
    let mut h = launch(Fixture::default());

    let dispatch_ks = |h: &mut duragon_app::verify::harness::Harness, ctrl: bool, shift: bool, key: &str| {
        let ks = Keystroke {
            modifiers: Modifiers { control: ctrl, shift, ..Modifiers::default() },
            key: key.to_string(),
            key_char: None,
        };
        h.cx.update_window(h.window, |_, window, cx| {
            window.dispatch_keystroke(ks, cx);
        })
        .expect("dispatch keystroke");
        h.settle();
    };

    let cases: &[(AppAction, bool, bool, &str)] = &[
        (AppAction::FindNote, true, false, "k"),
        (AppAction::NewNote, true, false, "n"),
        (AppAction::ToggleChat, true, false, "j"),
        (AppAction::OpenCustomize, true, false, ","),
        (AppAction::FindInNote, true, false, "f"),
        (AppAction::CopyNote, true, true, "c"),
        (AppAction::ExportNote, true, true, "e"),
        (AppAction::JustMyWords, true, true, "."),
        (AppAction::RiddleSelection, true, false, "enter"),
    ];
    assert_eq!(cases.len(), APP_ACTIONS.len(), "test covers every APP_ACTIONS entry");

    for &(action, ctrl, shift, key) in cases {
        // Close any open modal so toggles are never blocked by another modal.
        h.cx.update_window(h.window, |_, window, cx| {
            Models::cloned(cx).layers.update(cx, |l, cx| {
                while l.close_top(window, cx) {}
            });
        })
        .expect("clear layers");
        h.settle();

        if action == AppAction::RiddleSelection {
            // RiddleSelection (Mod+Enter) is only consumed when the selection toolbar is active
            // over a non-empty body selection (spec 4.11 / E5).
            h.cx.update_window(h.window, |_, _, cx| {
                let ed = Models::get(cx)
                    .session
                    .read(cx)
                    .scope()
                    .and_then(|s| s.editor.clone())
                    .expect("editor");
                ed.update(cx, |e, cx| {
                    let title_size = e.state().doc.children()[0].size();
                    let start = duragon_editor::Pos::new(title_size + 1);
                    let mut tr = e.state().tr(duragon_editor::Origin::Command, e.now_ms());
                    tr.set_selection(duragon_editor::Selection::cursor(start));
                    e.dispatch(tr, cx);
                    let cmd = duragon_editor::commands::insert_text(e.state(), "hello", e.now_ms());
                    e.apply_cmd(cmd, cx);
                    let mut tr = e.state().tr(duragon_editor::Origin::Command, e.now_ms());
                    tr.set_selection(duragon_editor::Selection::new(
                        start,
                        duragon_editor::Pos::new(start.get() + 5),
                    ));
                    e.dispatch(tr, cx);
                });
            })
            .expect("select body text");
            h.draw();
        }

        dispatch_ks(&mut h, ctrl, shift, key);
        let snap = h.snapshot();
        assert_eq!(
            snap.last_action.as_deref(),
            Some(action.id()),
            "default keybinding for {:?} ({key}) must dispatch",
            action,
        );
    }

    // Verify observable side effects for key actions too:
    assert!(h.snapshot().just_my_words, "mod+shift+. toggled just_my_words");
    assert!(h.snapshot().notes.len() >= 2, "mod+n created a new note");
}

#[test]
fn peek_sidebar_is_not_persisted_while_pinned_is_and_page_width_persists() {
    let mut h = launch(Fixture::default());

    // Peek does not save sidebar_open = true.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.peek_sidebar(window, cx));
    })
    .expect("peek");
    h.settle();
    assert_eq!(h.snapshot().sidebar.as_deref(), Some("peek"));
    assert!(!h.db().get_settings().unwrap().sidebar_open);

    // Pinned saves sidebar_open = true.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("pin");
    h.settle();
    assert_eq!(h.snapshot().sidebar.as_deref(), Some("pinned"));
    assert!(h.db().get_settings().unwrap().sidebar_open);

    // Drag page width to 840px and release -> persisted in SQLite.
    let ws = h.workspace.clone().expect("workspace");
    h.cx.update_window(h.window, |_, _, cx| {
        let page = ws.read(cx).page.clone();
        page.update(cx, |p, cx| {
            p.start_width_drag(DragSide::Right, 985.0, 690.0, cx);
            p.update_width_drag(1060.0, cx);
            p.finish_width_drag(cx);
        });
    })
    .expect("drag width");
    h.settle();
    assert_eq!(h.db().get_settings().unwrap().page_width, Some(840.0));

    // Advance clock to verify toast / drawer motions settle cleanly without redraw loops.
    h.draw().advance(Duration::from_millis(800));
}

#[test]
fn idle_workspace_requests_zero_animation_frames() {
    let mut h = launch(Fixture::default());
    h.draw().advance(Duration::from_secs(1));
    // Drain any callbacks queued during the first frame, then draw at t=1s and check for new ones.
    let _ = h.cx.update_window(h.window, |_, window, cx| window.simulate_next_frame(cx)).expect("drain");
    h.draw();
    let pending = h
        .cx
        .update_window(h.window, |_, window, cx| window.simulate_next_frame(cx))
        .expect("simulate_next_frame");
    assert_eq!(pending, 0, "idle workspace must not request animation frames");

    // Open sidebar, let 380ms drawer motion finish, drain in-flight callbacks, draw, and verify 0 new frames.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.set_sidebar(true, window, cx));
    })
    .expect("open sidebar");
    h.draw().advance(Duration::from_secs(1));
    let _ = h.cx.update_window(h.window, |_, window, cx| window.simulate_next_frame(cx)).expect("drain");
    h.draw();
    let pending_open = h
        .cx
        .update_window(h.window, |_, window, cx| window.simulate_next_frame(cx))
        .expect("simulate_next_frame");
    assert_eq!(pending_open, 0, "settled open sidebar must request 0 animation frames");
}
