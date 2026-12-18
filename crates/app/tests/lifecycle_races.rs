//! Note lifecycle against its saves (master e065034): deleting, opening, restoring and copying while words are still
//! on their way, as the writer sees it and as the notebook stores it.
use std::sync::Arc;
use std::time::Duration;

use duragon_app::state::{Layer, Modal, Models, SaveDoc};
use duragon_app::verify::harness::{launch, Fixture, Harness};
use duragon_core::model::DeleteMode;
use duragon_core::trash::{OsTrash, Trash};
use duragon_editor::{Node, NodeType};
use futures::channel::oneshot;
use gpui_kit::{point, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, Point, Pixels};
use serde_json::{json, Value};

const SAVE_FAILED: &str = "Your last words couldn’t be saved. Trying again.";

fn note_doc(title: &str, body: &str) -> Value {
    json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": title }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": body }] }
        ]
    })
}

fn two_notes() -> Harness {
    launch(Fixture {
        notes: vec![("Alpha".into(), note_doc("Alpha", "First body.")), ("Beta".into(), note_doc("Beta", "Second body."))],
        replace_default_note: true,
        ..Fixture::default()
    })
}

fn id_of(h: &mut Harness, title: &str) -> String {
    h.snapshot().notes.iter().find(|n| n.title == title).unwrap_or_else(|| panic!("{title}")).id.clone()
}

fn open(h: &mut Harness, id: &str) {
    let id = id.to_string();
    h.cx.update(|cx| Models::cloned(cx).session.update(cx, |s, cx| s.open_note(id, cx)));
    h.settle();
}

fn delete(h: &mut Harness, id: &str) {
    let id = id.to_string();
    h.cx.update(|cx| Models::cloned(cx).session.update(cx, |s, cx| s.delete_note(id, DeleteMode::Duragon, cx)));
}

fn trash(h: &Harness) -> Trash {
    Trash::new(h.db(), h.dirs.trash(), Arc::new(OsTrash))
}

fn plain(h: &Harness, id: &str) -> String {
    duragon_core::doc::plain_text(&h.db().get_note(id).expect("note in db").doc)
}

fn editor_text(h: &mut Harness) -> String {
    h.cx.update(|cx| {
        let editor = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
        editor.read(cx).state().doc.text_content()
    })
}

/// Toasts seen while the clock moves `total` in `step`s.
fn toasts_over(h: &mut Harness, total: Duration, step: Duration) -> Vec<String> {
    let mut seen = Vec::new();
    let mut gone = Duration::ZERO;
    while gone < total {
        h.advance(step);
        gone += step;
        if let Some(t) = h.snapshot().toast {
            seen.push(t);
        }
    }
    seen
}

#[test]
fn deleting_the_open_note_keeps_every_last_word_in_the_trash_and_writes_nothing_after() {
    let mut h = two_notes();
    let beta = id_of(&mut h, "Beta");
    open(&mut h, &beta);
    h.keys("ctrl-end").type_text(" typed before");
    delete(&mut h, &beta);
    // The delete has not run yet: these land in the editor it is about to leave.
    h.type_text(" and during");
    h.settle();

    let snap = h.snapshot();
    assert_eq!(snap.open_note_title.as_deref(), Some("Alpha"));
    assert!(snap.notes.iter().all(|n| n.id != beta));
    assert_eq!(snap.toast.as_deref(), Some("Moved to Trash"));

    let seen = toasts_over(&mut h, Duration::from_millis(7000), Duration::from_millis(500));
    assert!(!seen.iter().any(|t| t == SAVE_FAILED), "nothing writes to the deleted note: {seen:?}");
    assert!(!h.cx.update(|cx| Models::get(cx).saves.read(cx).is_busy(&beta)));

    trash(&h).restore(&beta.parse().expect("id")).expect("restore from trash");
    assert_eq!(plain(&h, &beta), "Beta\nSecond body.\n typed before and during");
}

#[test]
fn deleting_a_note_twice_deletes_it_once() {
    let mut h = two_notes();
    let alpha = id_of(&mut h, "Alpha");
    open(&mut h, &alpha);
    h.keys("ctrl-end").type_text(" typed");
    let before = h.cx.update(|cx| Models::get(cx).toasts.read(cx).seq());
    delete(&mut h, &alpha);
    delete(&mut h, &alpha);
    let seen = toasts_over(&mut h, Duration::from_millis(7000), Duration::from_millis(250));

    assert!(seen.iter().any(|t| t == "Moved to Trash"), "{seen:?}");
    assert!(!seen.iter().any(|t| t == "That note couldn’t be deleted."), "the second delete is dropped, not run: {seen:?}");
    let shown = h.cx.update(|cx| Models::get(cx).toasts.read(cx).seq()) - before;
    assert_eq!(shown, 1, "one delete, one toast");
    let snap = h.snapshot();
    assert_eq!(snap.notes.len(), 1);
    assert_eq!(trash(&h).list().expect("trash").notes.len(), 1);
}

#[test]
fn a_note_opened_while_it_is_being_deleted_stays_closed() {
    let mut h = two_notes();
    let alpha = id_of(&mut h, "Alpha");
    let beta = id_of(&mut h, "Beta");
    open(&mut h, &beta);
    delete(&mut h, &alpha);
    h.cx.update(|cx| Models::cloned(cx).session.update(cx, |s, cx| s.open_note(alpha.clone(), cx)));
    h.settle();

    let snap = h.snapshot();
    assert_eq!(snap.open_note_id.as_deref(), Some(beta.as_str()));
    assert!(snap.notes.iter().all(|n| n.id != alpha));
}

#[test]
fn undo_after_deleting_the_open_note_reopens_it_and_closes_the_trash() {
    let mut h = two_notes();
    let beta = id_of(&mut h, "Beta");
    open(&mut h, &beta);
    delete(&mut h, &beta);
    h.settle();
    assert_eq!(h.snapshot().toast_action.as_deref(), Some("Undo"));

    h.cx.update_window(h.window, |_, window, cx| {
        let models = Models::cloned(cx);
        models.layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Trash), window, cx));
        models.toasts.update(cx, |t, cx| t.trigger_action(window, cx));
    })
    .expect("undo");
    h.settle();

    let snap = h.snapshot();
    assert_eq!(snap.open_note_id.as_deref(), Some(beta.as_str()));
    assert!(!snap.layers.iter().any(|l| l == "modal:trash"), "{:?}", snap.layers);
    assert_eq!(snap.notes.len(), 2);
}

#[test]
fn a_restored_draft_is_what_stays_even_with_words_typed_just_before() {
    let mut h = two_notes();
    let ws = h.workspace.clone().expect("workspace");
    let beta = id_of(&mut h, "Beta");
    open(&mut h, &beta);
    let earlier = note_doc("Beta", "The earlier draft.");
    h.db()
        .maybe_snapshot(&beta, "Beta", &earlier.to_string(), "Beta\nThe earlier draft.", 1_700_000_000_000)
        .expect("seed revision");
    h.keys("ctrl-end").type_text(" unsaved");
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::History), window, cx));
    })
    .expect("open history");
    h.settle();

    h.cx.update_window(h.window, |_, window, cx| {
        let history = ws.read(cx).history.clone();
        history.update(cx, |hd, cx| hd.restore_selected(window, cx));
    })
    .expect("restore");
    h.settle();
    h.advance(Duration::from_millis(2000));

    assert_eq!(h.snapshot().toast.as_deref(), Some("Restored earlier draft"));
    assert_eq!(plain(&h, &beta), "Beta\nThe earlier draft.");
    assert!(editor_text(&mut h).contains("The earlier draft."));
    assert!(!editor_text(&mut h).contains("unsaved"));
    // The words typed before the restore were stored first, so the draft they made is in History.
    let drafts = h.db().list_revisions(&beta).expect("revisions");
    assert!(drafts.iter().any(|r| r.plain.contains("unsaved")), "{drafts:?}");
}

#[test]
fn a_failed_restore_lets_history_restore_again() {
    let mut h = two_notes();
    let ws = h.workspace.clone().expect("workspace");
    let beta = id_of(&mut h, "Beta");
    open(&mut h, &beta);
    h.db()
        .maybe_snapshot(&beta, "Beta", &note_doc("Beta", "old").to_string(), "Beta\nold", 1_700_000_000_000)
        .expect("seed revision");
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::History), window, cx));
    })
    .expect("open history");
    h.settle();
    // The note goes away behind the app's back, so restoring it fails.
    trash(&h).delete(&beta.parse().expect("id"), DeleteMode::Permanent).expect("delete behind the app");

    h.cx.update_window(h.window, |_, window, cx| {
        let history = ws.read(cx).history.clone();
        history.update(cx, |hd, cx| hd.restore_selected(window, cx));
    })
    .expect("restore");
    h.settle();

    assert_eq!(h.snapshot().toast.as_deref(), Some("That draft couldn’t be restored."));
    assert!(!h.cx.update(|cx| ws.read(cx).history.read(cx).restoring()));
}

#[test]
fn copy_holds_the_words_just_typed_as_markdownish_text() {
    let mut h = two_notes();
    let beta = id_of(&mut h, "Beta");
    open(&mut h, &beta);
    h.keys("ctrl-end").type_text(" fresh");
    h.cx.update(|cx| Models::cloned(cx).session.update(cx, |s, cx| s.copy_note(cx)));
    h.settle();

    let clip = h.cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(clip.as_deref(), Some("# Beta\n\nSecond body.\n\n fresh\n"));
    assert_eq!(h.snapshot().toast, None);
}

#[test]
fn when_the_open_note_cannot_be_stored_a_new_note_is_not_made() {
    let mut h = two_notes();
    let beta = id_of(&mut h, "Beta");
    open(&mut h, &beta);
    trash(&h).delete(&beta.parse().expect("id"), DeleteMode::Permanent).expect("delete behind the app");
    h.keys("ctrl-end").type_text(" lost");
    h.advance(Duration::from_millis(700));
    assert_eq!(h.snapshot().toast.as_deref(), Some(SAVE_FAILED));

    h.cx.update(|cx| Models::cloned(cx).session.update(cx, |s, cx| s.new_note(String::new(), cx)));
    h.settle();

    assert_eq!(h.snapshot().open_note_id.as_deref(), Some(beta.as_str()));
    assert_eq!(h.db().list_notes().expect("notes").len(), 1);
}

#[test]
fn a_hold_stores_what_waits_then_refuses_writes_until_it_is_done() {
    let mut h = two_notes();
    let alpha = id_of(&mut h, "Alpha");
    let doc = |body: &str| {
        let d = note_doc("Alpha", body);
        SaveDoc { title: "Alpha".into(), json: d.to_string(), plain: format!("Alpha\n{body}") }
    };
    let (release, released) = oneshot::channel::<()>();
    let saves = h.cx.update(|cx| Models::get(cx).saves.clone());
    let held = h.cx.update(|cx| {
        saves.update(cx, |s, cx| {
            assert!(s.put(alpha.clone(), doc("before"), cx));
            s.hold(alpha.clone(), cx, async move |_| {
                let _ = released.await;
                Ok(())
            })
        })
    });
    h.settle();
    assert_eq!(plain(&h, &alpha), "Alpha\nbefore");
    assert!(!h.cx.update(|cx| saves.update(cx, |s, cx| s.put(alpha.clone(), doc("during"), cx))));

    release.send(()).expect("release");
    h.settle();
    h.cx.update(|_| drop(held));
    assert!(h.cx.update(|cx| saves.update(cx, |s, cx| s.put(alpha.clone(), doc("after"), cx))));
    h.settle();
    assert_eq!(plain(&h, &alpha), "Alpha\nafter");
}

#[test]
fn closing_writes_the_words_waiting_for_every_note_that_is_not_held() {
    let mut h = two_notes();
    let (alpha, beta) = (id_of(&mut h, "Alpha"), id_of(&mut h, "Beta"));
    let doc = |title: &str, body: &str| SaveDoc {
        title: title.into(),
        json: note_doc(title, body).to_string(),
        plain: format!("{title}\n{body}"),
    };
    let saves = h.cx.update(|cx| Models::get(cx).saves.clone());
    let (release, released) = oneshot::channel::<()>();
    let beta_before = plain(&h, &beta);
    let held = h.cx.update(|cx| {
        saves.update(cx, |s, cx| {
            assert!(s.put(alpha.clone(), doc("Alpha", "typed first"), cx));
            assert!(s.put(alpha.clone(), doc("Alpha", "typed last"), cx));
            s.hold(beta.clone(), cx, async move |_| {
                let _ = released.await;
                Ok(())
            })
        })
    });
    h.settle();
    h.cx.update(|cx| saves.update(cx, |s, cx| s.store_all_now(Some((beta.clone(), doc("Beta", "refused"))), cx)));
    assert_eq!(plain(&h, &alpha), "Alpha\ntyped last");
    assert_eq!(plain(&h, &beta), beta_before);
    release.send(()).expect("release");
    h.settle();
    h.cx.update(|_| drop(held));
}

#[test]
fn closing_flushes_queued_words_for_multiple_notes_before_settling() {
    let mut h = two_notes();
    let (alpha, beta) = (id_of(&mut h, "Alpha"), id_of(&mut h, "Beta"));
    let doc = |title: &str, body: &str| SaveDoc {
        title: title.into(),
        json: note_doc(title, body).to_string(),
        plain: format!("{title}\n{body}"),
    };
    let saves = h.cx.update(|cx| Models::get(cx).saves.clone());
    h.cx.update(|cx| {
        saves.update(cx, |s, cx| {
            assert!(s.put(alpha.clone(), doc("Alpha", "alpha first"), cx));
            assert!(s.put(alpha.clone(), doc("Alpha", "alpha last"), cx));
            assert!(s.put(beta.clone(), doc("Beta", "beta first"), cx));
            assert!(s.put(beta.clone(), doc("Beta", "beta last"), cx));
            s.store_all_now(None, cx);
        });
    });
    assert_eq!(plain(&h, &alpha), "Alpha\nalpha last");
    assert_eq!(plain(&h, &beta), "Beta\nbeta last");
    h.settle();
    assert_eq!(plain(&h, &alpha), "Alpha\nalpha last");
    assert_eq!(plain(&h, &beta), "Beta\nbeta last");
}

#[test]
fn in_flight_write_cannot_overwrite_words_flushed_on_close() {
    let mut h = two_notes();
    let alpha = id_of(&mut h, "Alpha");
    let doc = |body: &str| SaveDoc {
        title: "Alpha".into(),
        json: note_doc("Alpha", body).to_string(),
        plain: format!("Alpha\n{body}"),
    };
    let saves = h.cx.update(|cx| Models::get(cx).saves.clone());
    h.cx.update(|cx| {
        saves.update(cx, |s, cx| {
            assert!(s.put(alpha.clone(), doc("typed first"), cx));
            assert!(s.put(alpha.clone(), doc("typed last"), cx));
            s.store_all_now(None, cx);
        });
    });
    assert_eq!(plain(&h, &alpha), "Alpha\ntyped last");
    h.settle();
    assert_eq!(plain(&h, &alpha), "Alpha\ntyped last");
}

#[test]
fn a_failed_write_retried_after_close_cannot_overwrite_what_close_stored() {
    let mut h = two_notes();
    let alpha = id_of(&mut h, "Alpha");
    let doc = |body: &str| SaveDoc {
        title: "Alpha".into(),
        json: note_doc("Alpha", body).to_string(),
        plain: format!("Alpha\n{body}"),
    };
    let saves = h.cx.update(|cx| Models::get(cx).saves.clone());
    // The note is briefly unwritable (moved away behind the app), so the write of "typed first" fails.
    trash(&h).delete(&alpha.parse().unwrap(), DeleteMode::Duragon).expect("delete behind the app");
    h.cx.update(|cx| saves.update(cx, |s, cx| assert!(s.put(alpha.clone(), doc("typed first"), cx))));
    // Tick only the background write, so its failure is not handled until after close.
    let dispatcher = h.cx.background_executor.dispatcher().clone();
    while dispatcher.as_test().expect("test dispatcher").tick(true) {}
    trash(&h).restore(&alpha.parse().unwrap()).expect("note back");
    h.cx.update(|cx| saves.update(cx, |s, cx| s.store_all_now(Some((alpha.clone(), doc("typed last"))), cx)));
    assert_eq!(plain(&h, &alpha), "Alpha\ntyped last");
    h.settle();
    h.advance(Duration::from_millis(3500));
    h.settle();
    assert_eq!(plain(&h, &alpha), "Alpha\ntyped last", "older words overwrote what close stored");
}

/// The document range of each note link, with its target.
fn note_links(doc: &Node) -> Vec<(std::ops::Range<duragon_editor::Pos>, String)> {
    fn walk(node: &Node, base: u32, out: &mut Vec<(std::ops::Range<duragon_editor::Pos>, String)>) {
        let mut pos = base + 1;
        for child in node.children() {
            if let NodeType::NoteLink { id, .. } = child.ty() {
                out.push((duragon_editor::Pos::new(pos)..duragon_editor::Pos::new(pos + child.size()), id.to_string()));
            } else {
                walk(child, pos, out);
            }
            pos += child.size();
        }
    }
    let mut out = Vec::new();
    let mut origin = 0;
    for block in doc.children() {
        walk(block, origin, &mut out);
        origin += block.size();
    }
    out
}

fn click(h: &mut Harness, at: Point<Pixels>) {
    h.cx.update_window(h.window, |_, window, cx| {
        let modifiers = Modifiers::default();
        let down = MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1, first_mouse: false };
        window.dispatch_event(PlatformInput::MouseDown(down), cx);
        let up = MouseUpEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1 };
        window.dispatch_event(PlatformInput::MouseUp(up), cx);
    })
    .expect("click");
    h.settle();
}

/// Where the note link to `target` is drawn.
fn link_center(h: &mut Harness, target: &str) -> Point<Pixels> {
    h.draw();
    h.cx.update(|cx| {
        let editor = Models::get(cx).session.read(cx).scope().and_then(|s| s.editor.clone()).expect("editor");
        let editor = editor.read(cx);
        let (range, _) = note_links(&editor.state().doc).into_iter().find(|(_, id)| id == target).expect("link");
        let rect = editor.geometry().borrow().line_rects(range)[0];
        point(rect.origin.x + rect.size.width / 2., rect.origin.y + rect.size.height / 2.)
    })
}

#[test]
fn clicking_a_note_link_opens_its_note_or_says_it_is_gone() {
    let mut h = two_notes();
    let alpha = id_of(&mut h, "Alpha");
    let linking = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Links" }] },
            { "type": "paragraph", "content": [
                { "type": "text", "text": "See " },
                { "type": "noteLink", "attrs": { "id": alpha, "title": "Alpha" } },
                { "type": "text", "text": " or " },
                { "type": "noteLink", "attrs": { "id": "gone", "title": "Gone" } }
            ] }
        ]
    });
    let links = h.db().create_note_with_doc("Links", linking).expect("note").meta.id;
    h.cx.update(|cx| Models::cloned(cx).library.update(cx, |l, cx| l.refresh(cx)));
    open(&mut h, &links);

    let gone = link_center(&mut h, "gone");
    click(&mut h, gone);
    let snap = h.snapshot();
    assert_eq!(snap.toast.as_deref(), Some("That note no longer exists."));
    assert_eq!(snap.open_note_id.as_deref(), Some(links.as_str()));

    let to_alpha = link_center(&mut h, &alpha);
    click(&mut h, to_alpha);
    assert_eq!(h.snapshot().open_note_id.as_deref(), Some(alpha.as_str()));
}

#[test]
fn the_palette_offers_no_new_note_when_one_has_that_title_in_any_case() {
    let mut h = launch(Fixture {
        notes: vec![("ÉCOLE".into(), note_doc("ÉCOLE", "Notes from class."))],
        replace_default_note: true,
        ..Fixture::default()
    });
    h.keys("ctrl-k").type_text("école");
    h.settle();
    // With no "New note" row under the one result, Down stays on it and Enter opens it.
    h.keys("down enter");
    h.settle();

    assert_eq!(h.db().list_notes().expect("notes").len(), 1);
    assert_eq!(h.snapshot().open_note_title.as_deref(), Some("ÉCOLE"));
}

#[test]
fn shift_clicking_a_note_link_opens_it_too() {
    let mut h = two_notes();
    let alpha = id_of(&mut h, "Alpha");
    let linking = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Links" }] },
            { "type": "paragraph", "content": [
                { "type": "text", "text": "See " },
                { "type": "noteLink", "attrs": { "id": alpha, "title": "Alpha" } }
            ] }
        ]
    });
    let links = h.db().create_note_with_doc("Links", linking).expect("note").meta.id;
    h.cx.update(|cx| Models::cloned(cx).library.update(cx, |l, cx| l.refresh(cx)));
    open(&mut h, &links);

    let at = link_center(&mut h, &alpha);
    h.cx.update_window(h.window, |_, window, cx| {
        let modifiers = Modifiers::shift();
        let down = MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1, first_mouse: false };
        window.dispatch_event(PlatformInput::MouseDown(down), cx);
        let up = MouseUpEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1 };
        window.dispatch_event(PlatformInput::MouseUp(up), cx);
    })
    .expect("shift click");
    h.settle();
    assert_eq!(h.snapshot().open_note_id.as_deref(), Some(alpha.as_str()));
}
