//! Image blocks, end to end on the headless app: the file is stored under the data directory, the note keeps only its
//! hash, saves and reloads with the node, reads as `[image: alt]` to every AI consumer, and survives trash and revision
//! restores because those hold only the hash.
use std::path::{Path, PathBuf};
use std::time::Duration;

use duragon_app::state::saves::SAVE_DEBOUNCE_MS;
use duragon_app::state::{Layer, Models, Modal};
use duragon_app::verify::drive::DriveCommand;
use duragon_app::verify::harness::{launch, Fixture, Harness};
use duragon_app::verify::snapshot::ImageSnap;
use duragon_core::model::DeleteMode;
use serde_json::{json, Value};

fn doc_with(title: &str, body: &str) -> Value {
    json!({"type": "doc", "content": [
        {"type": "title", "content": [{"type": "text", "text": title}]},
        {"type": "paragraph", "content": [{"type": "text", "text": body}]}]})
}

fn write_png(dir: &Path, name: &str, w: u32, h: u32) -> PathBuf {
    let p = dir.join(name);
    image::RgbImage::from_pixel(w, h, image::Rgb([30, 120, 200])).save(&p).unwrap();
    p
}

fn images(h: &mut Harness) -> Vec<ImageSnap> {
    h.snapshot().editor.map(|e| e.images).unwrap_or_default()
}

/// Settles until `ready` holds; the file is read and decoded on background threads, which the test clock does not drive.
fn until(h: &mut Harness, what: &str, mut ready: impl FnMut(&mut Harness) -> bool) {
    for _ in 0..300 {
        h.settle();
        h.draw();
        if ready(h) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("never reached: {what}");
}

fn insert(h: &mut Harness, path: &Path) {
    let out = h.drive(&DriveCommand::Action { name: "insert_image_file".into(), data: Some(json!({"path": path})) });
    assert!(out.get("error").is_none(), "{out}");
    until(h, "the image block appears", |h| !images(h).is_empty());
}

fn save(h: &mut Harness, note_id: &str) {
    h.advance(Duration::from_millis(SAVE_DEBOUNCE_MS + 100));
    for _ in 0..50 {
        h.settle();
        if !h.cx.update(|cx| Models::get(cx).saves.read(cx).is_busy(note_id)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    h.settle();
}

fn stored_image(doc: &Value) -> Option<Value> {
    doc["content"].as_array()?.iter().find(|n| n["type"] == "image").cloned()
}

fn one_note(body: &str) -> Harness {
    launch(Fixture { notes: vec![("Pics".into(), doc_with("Pics", body))], replace_default_note: true, ..Fixture::default() })
}

#[test]
fn inserting_an_image_stores_the_file_saves_the_node_and_reloads_with_a_text_placeholder() {
    let mut h = one_note("hello");
    h.draw();
    let note_id = h.snapshot().open_note_id.expect("open note");
    let src = tempfile::tempdir().unwrap();
    let png = write_png(src.path(), "sunset.png", 64, 32);

    insert(&mut h, &png);
    let shown = images(&mut h);
    assert_eq!(shown.len(), 1);
    assert_eq!((shown[0].alt.as_str(), shown[0].width, shown[0].height), ("sunset", 64, 32));

    save(&mut h, &note_id);
    let saved = h.db().get_note(&note_id).expect("saved note").doc;
    let node = stored_image(&saved).unwrap_or_else(|| panic!("no image node in {saved}"));
    let id = node["attrs"]["id"].as_str().unwrap();
    assert_eq!(id.len(), 64);
    assert_eq!(node["attrs"]["ext"], "png");
    assert_eq!((node["attrs"]["width"].as_u64(), node["attrs"]["height"].as_u64()), (Some(64), Some(32)));
    assert!(duragon_core::attachments::path(h.dirs.root(), id, "png").unwrap().is_file(), "the attachment is on disk");

    // The save walker, core and the editor all read it as the same placeholder block.
    let plain = duragon_core::doc::plain_text(&saved);
    assert!(plain.contains("[image: sunset]"), "{plain}");
    let reloaded = duragon_editor::parse_doc(&saved, "Pics").unwrap();
    assert!(reloaded.check().is_ok());
    assert_eq!(duragon_editor::text::plain(&reloaded).trim_end(), plain);
}

#[test]
fn the_pixels_load_off_the_main_thread_and_a_missing_file_says_so() {
    let mut h = one_note("hello");
    h.draw();
    let src = tempfile::tempdir().unwrap();
    insert(&mut h, &write_png(src.path(), "ok.png", 20, 10));
    until(&mut h, "pixels ready", |h| images(h).iter().all(|i| i.pixels == "ready"));

}

#[test]
fn an_image_whose_file_is_gone_reports_missing_instead_of_failing() {
    let ghost = json!({"type": "image", "attrs": {"alt": "ghost", "ext": "png", "height": 4, "id": "b".repeat(64), "width": 4}});
    let doc = json!({"type": "doc", "content": [{"type": "title", "content": [{"type": "text", "text": "G"}]}, ghost, {"type": "paragraph"}]});
    let mut h = launch(Fixture { notes: vec![("G".into(), doc)], replace_default_note: true, ..Fixture::default() });
    until(&mut h, "missing", |h| images(h).iter().any(|i| i.pixels == "missing"));
}

#[test]
fn a_file_that_is_not_an_image_changes_nothing_and_toasts() {
    let mut h = one_note("hello");
    h.draw();
    let src = tempfile::tempdir().unwrap();
    let svg = src.path().join("a.svg");
    std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"/>"#).unwrap();
    h.drive(&DriveCommand::Action { name: "insert_image_file".into(), data: Some(json!({"path": svg})) });
    until(&mut h, "a toast", |h| h.snapshot().toast.is_some());
    assert!(images(&mut h).is_empty());
    assert!(!duragon_core::attachments::dir(h.dirs.root()).exists());
}

#[test]
fn backspace_selects_the_image_before_the_caret_and_a_second_backspace_removes_it() {
    let mut h = one_note("hello");
    h.draw();
    let src = tempfile::tempdir().unwrap();
    insert(&mut h, &write_png(src.path(), "a.png", 8, 8));
    h.keys("backspace");
    assert!(images(&mut h).iter().all(|i| i.selected) && images(&mut h).len() == 1, "{:?}", images(&mut h));
    h.keys("backspace");
    assert!(images(&mut h).is_empty());
}

fn image_doc() -> (Value, Value) {
    let node = json!({"type": "image", "attrs": {"alt": "kept", "ext": "png", "height": 4, "id": "a".repeat(64), "width": 4}});
    let doc = json!({"type": "doc", "content": [
        {"type": "title", "content": [{"type": "text", "text": "Keep"}]}, node.clone(), {"type": "paragraph"}]});
    (doc, node)
}

#[test]
fn trash_restore_keeps_the_image_node() {
    let (doc, node) = image_doc();
    let mut h = launch(Fixture { notes: vec![("Keep".into(), doc)], replace_default_note: true, ..Fixture::default() });
    let ws = h.workspace.clone().expect("workspace");
    let id = h.snapshot().notes[0].id.clone();
    h.cx.update(|cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.delete_note(id.clone(), DeleteMode::Duragon, cx));
    });
    h.settle();
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::Trash), window, cx));
    })
    .unwrap();
    h.settle();
    let trashed = h.cx.update(|cx| ws.read(cx).trash.read(cx).notes().to_vec());
    h.cx.update(|cx| {
        let trash = ws.read(cx).trash.clone();
        trash.update(cx, |t, cx| t.restore(trashed[0].id, cx));
    });
    h.settle();
    assert_eq!(stored_image(&h.db().get_note(&id).unwrap().doc), Some(node));
}

#[test]
fn revision_restore_keeps_the_image_node() {
    let (with_image, node) = image_doc();
    let mut h = launch(Fixture { notes: vec![("Keep".into(), doc_with("Keep", "later draft"))], replace_default_note: true, ..Fixture::default() });
    let ws = h.workspace.clone().expect("workspace");
    let id = h.snapshot().notes[0].id.clone();
    let plain = duragon_core::doc::plain_text(&with_image);
    h.db().maybe_snapshot(&id, "Keep", &with_image.to_string(), &plain, 1_700_000_000_000).unwrap();
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx).layers.update(cx, |l, cx| l.open(Layer::Modal(Modal::History), window, cx));
    })
    .unwrap();
    h.settle();
    h.cx.update_window(h.window, |_, window, cx| {
        let history = ws.read(cx).history.clone();
        history.update(cx, |hd, cx| hd.restore_selected(window, cx));
    })
    .unwrap();
    h.settle();
    assert_eq!(stored_image(&h.db().get_note(&id).unwrap().doc), Some(node));
}

fn active_editor(h: &mut Harness) -> gpui_kit::Entity<duragon_app::editor::view::NoteEditor> {
    h.cx.update(|cx| cx.global::<duragon_app::editor::open::ActiveNote>().0.clone().expect("open editor").1)
}

#[test]
fn an_image_that_cannot_go_in_the_title_says_so_instead_of_vanishing() {
    let mut h = one_note("hello");
    h.draw();
    h.keys("ctrl-home");
    let src = tempfile::tempdir().unwrap();
    let out = h.drive(&DriveCommand::Action { name: "insert_image_file".into(), data: Some(json!({"path": write_png(src.path(), "t.png", 8, 8)})) });
    assert!(out.get("error").is_none(), "{out}");
    until(&mut h, "a toast", |h| h.snapshot().toast.is_some());
    assert!(images(&mut h).is_empty());
}

#[test]
fn an_image_picked_for_a_note_that_was_switched_away_says_so() {
    let mut h = one_note("hello");
    h.draw();
    let src = tempfile::tempdir().unwrap();
    let png = write_png(src.path(), "late.png", 8, 8);
    let editor = active_editor(&mut h);
    h.cx.update(|cx| {
        editor.update(cx, |e, cx| {
            e.insert_image_file(png, cx);
            e.retire(cx);
        });
    });
    until(&mut h, "a toast", |h| h.snapshot().toast.is_some());
    assert!(h.cx.update(|cx| editor.read(cx).state().doc.children().iter().all(|c| c.ty().name() != "image")));
}

#[test]
fn a_file_over_the_size_cap_is_refused_with_the_toast() {
    let mut h = one_note("hello");
    h.draw();
    let src = tempfile::tempdir().unwrap();
    let big = src.path().join("big.png");
    std::fs::File::create(&big).unwrap().set_len(duragon_core::attachments::MAX_BYTES as u64 + 1).unwrap();
    h.drive(&DriveCommand::Action { name: "insert_image_file".into(), data: Some(json!({"path": big})) });
    until(&mut h, "a toast", |h| h.snapshot().toast.is_some_and(|t| t.contains("larger")));
}

fn sandwich() -> Harness {
    let img = json!({"type": "image", "attrs": {"alt": "mid", "ext": "png", "height": 4, "id": "c".repeat(64), "width": 4}});
    let doc = json!({"type": "doc", "content": [
        {"type": "title", "content": [{"type": "text", "text": "S"}]},
        {"type": "paragraph", "content": [{"type": "text", "text": "above"}]}, img,
        {"type": "paragraph", "content": [{"type": "text", "text": "below"}]}]});
    let mut h = launch(Fixture { notes: vec![("S".into(), doc)], replace_default_note: true, ..Fixture::default() });
    h.draw();
    h
}

fn selected(h: &mut Harness) -> bool {
    images(h).iter().any(|i| i.selected)
}

fn caret_text_before(h: &mut Harness) -> String {
    let editor = active_editor(h);
    h.cx.update(|cx| {
        let e = editor.read(cx);
        let s = e.state();
        let head = s.selection.head(&s.doc);
        let r = s.doc.resolve(head).unwrap();
        r.parent().children().iter().filter_map(|c| c.text().map(str::to_string)).collect()
    })
}

#[test]
fn the_real_backspace_below_an_image_selects_it_before_the_second_press_removes_it() {
    let mut h = sandwich();
    h.keys("ctrl-end left home backspace");
    assert!(selected(&mut h) && images(&mut h).len() == 1, "{:?}", images(&mut h));
    h.keys("backspace");
    assert!(images(&mut h).is_empty());
}

#[test]
fn the_real_delete_above_an_image_selects_it_before_the_second_press_removes_it() {
    let mut h = sandwich();
    h.keys("ctrl-home down end delete");
    assert!(selected(&mut h) && images(&mut h).len() == 1, "{:?}", images(&mut h));
    h.keys("delete");
    assert!(images(&mut h).is_empty());
}

#[test]
fn left_and_right_step_onto_the_image_and_off_it() {
    let mut h = sandwich();
    h.keys("ctrl-end left home left");
    assert!(selected(&mut h), "left from the line below");
    h.keys("left");
    assert!(!selected(&mut h) && caret_text_before(&mut h) == "above", "left off it lands in the line above");
    h.keys("right");
    assert!(selected(&mut h), "right from the end of the line above");
    h.keys("right");
    assert!(!selected(&mut h) && caret_text_before(&mut h) == "below", "right off it lands at the start of the line below");
}

#[test]
fn up_and_down_stop_on_the_image_instead_of_jumping_over_it() {
    let mut h = sandwich();
    h.keys("ctrl-end left home up");
    assert!(selected(&mut h), "up from the line below");
    h.keys("up");
    assert!(!selected(&mut h) && caret_text_before(&mut h) == "above");
    h.keys("down");
    assert!(selected(&mut h), "down from the line above");
    h.keys("down");
    assert!(!selected(&mut h));
}
