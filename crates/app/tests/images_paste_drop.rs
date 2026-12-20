//! Pasting a picture, a path to one, or html with pictures in it, and dropping files on the note, all go through the
//! one store-then-insert path that the `/image` picker uses.
use std::path::{Path, PathBuf};
use std::time::Duration;

use duragon_app::verify::harness::{launch, Fixture, Harness};
use duragon_app::verify::snapshot::ImageSnap;
use gpui::{ClipboardEntry, ClipboardItem, ClipboardString, ExternalPaths, FileDropEvent, Image, ImageFormat, InputEvent as _, Point, Pixels};
use serde_json::json;

fn one_note() -> Harness {
    let doc = json!({"type": "doc", "content": [
        {"type": "title", "content": [{"type": "text", "text": "Pics"}]},
        {"type": "paragraph", "content": [{"type": "text", "text": "alpha"}]},
        {"type": "paragraph", "content": [{"type": "text", "text": "bravo"}]}]});
    let mut h = launch(Fixture { notes: vec![("Pics".into(), doc)], replace_default_note: true, ..Fixture::default() });
    h.draw();
    h
}

fn png_bytes(w: u32, h: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(w, h, image::Rgb([30, 120, 200])).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn write_png(dir: &Path, name: &str, w: u32) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, png_bytes(w, 4)).unwrap();
    p
}

fn images(h: &mut Harness) -> Vec<ImageSnap> {
    h.snapshot().editor.map(|e| e.images).unwrap_or_default()
}

fn settle_until(h: &mut Harness, what: &str, mut ready: impl FnMut(&mut Harness) -> bool) {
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

/// The note's blocks in order, as `type` or `type:text` or `image:alt`.
fn shape(h: &mut Harness) -> Vec<String> {
    let editor = active_editor(h);
    h.cx.update(|cx| {
        editor
            .read(cx)
            .state()
            .doc
            .children()
            .iter()
            .map(|c| match c.ty() {
                duragon_editor::NodeType::Image { alt, .. } => format!("image:{alt}"),
                ty => format!("{}:{}", ty.name(), c.children().iter().filter_map(|x| x.text()).collect::<String>()),
            })
            .collect()
    })
}

fn active_editor(h: &mut Harness) -> gpui_kit::Entity<duragon_app::editor::view::NoteEditor> {
    h.cx.update(|cx| cx.global::<duragon_app::editor::open::ActiveNote>().0.clone().expect("open editor").1)
}

fn stored_files(h: &Harness) -> usize {
    std::fs::read_dir(duragon_core::attachments::dir(h.dirs.root())).map(|d| d.count()).unwrap_or(0)
}

fn clip(h: &mut Harness, item: ClipboardItem) {
    h.cx.update(|cx| cx.write_to_clipboard(item));
}

fn image_entry(bytes: Vec<u8>) -> ClipboardEntry {
    ClipboardEntry::Image(Image { format: ImageFormat::Png, id: 7, bytes })
}

fn html_item(plain: &str, html: &str) -> ClipboardItem {
    ClipboardItem::new_string_with_json_metadata(plain.to_string(), json!({ "html": html }))
}

/// Caret in the first body line, then the caret's on-screen centre.
fn centre_of_alpha(h: &mut Harness) -> Point<Pixels> {
    h.keys("ctrl-home down");
    h.draw();
    let editor = active_editor(h);
    let c = h.cx.update(|cx| {
        let e = editor.read(cx);
        let head = e.state().selection.head(&e.state().doc);
        e.geometry().borrow().caret(head).expect("caret bounds")
    });
    c.center()
}

fn drop_files(h: &mut Harness, at: Point<Pixels>, paths: Vec<PathBuf>) {
    let paths = ExternalPaths(paths.into_iter().collect());
    let events = [
        FileDropEvent::Entered { position: at, paths },
        FileDropEvent::Pending { position: at },
    ];
    for e in events {
        h.cx.update_window(h.window, |_, w, cx| { w.dispatch_event(e.to_platform_input(), cx); }).expect("window");
        h.draw();
    }
    h.cx.update_window(h.window, |_, w, cx| w.dispatch_event(FileDropEvent::Submit { position: at }.to_platform_input(), cx)).expect("window");
    h.settle();
}

#[test]
fn a_pasted_picture_is_stored_and_inserted_at_the_caret() {
    let mut h = one_note();
    clip(&mut h, ClipboardItem { entries: vec![image_entry(png_bytes(16, 8))] });
    h.keys("ctrl-end ctrl-v");
    settle_until(&mut h, "the image appears", |h| !images(h).is_empty());
    let shown = images(&mut h);
    assert_eq!((shown.len(), shown[0].width, shown[0].height, shown[0].alt.as_str()), (1, 16, 8, "pasted image"));
    assert_eq!(stored_files(&h), 1);
    assert!(shape(&mut h).iter().any(|b| b == "image:pasted image"));
}

#[test]
fn an_in_app_copy_of_a_slice_with_an_image_pastes_the_slice() {
    let img = json!({"type": "image", "attrs": {"alt": "kept", "ext": "png", "height": 4, "id": "a".repeat(64), "width": 4}});
    let doc = json!({"type": "doc", "content": [
        {"type": "title", "content": [{"type": "text", "text": "S"}]}, img,
        {"type": "paragraph", "content": [{"type": "text", "text": "tail"}]}]});
    let mut h = launch(Fixture { notes: vec![("S".into(), doc)], replace_default_note: true, ..Fixture::default() });
    h.draw();
    h.keys("ctrl-end ctrl-shift-home");
    h.keys("ctrl-c");
    h.keys("ctrl-end ctrl-v");
    h.settle();
    assert_eq!(images(&mut h).len(), 2, "{:?}", shape(&mut h));
    assert_eq!(stored_files(&h), 0, "the slice carries the node, nothing is re-stored");
}

#[test]
fn a_pasted_text_that_is_an_image_path_inserts_the_image() {
    let mut h = one_note();
    let src = tempfile::tempdir().unwrap();
    let png = write_png(src.path(), "cat photo.png", 12);
    clip(&mut h, ClipboardItem::new_string(png.display().to_string()));
    h.keys("ctrl-end ctrl-v");
    settle_until(&mut h, "the image appears", |h| !images(h).is_empty());
    assert_eq!(images(&mut h)[0].alt, "cat photo");

    let uri = format!("file://{}\r\n", png.display().to_string().replace(' ', "%20"));
    clip(&mut h, ClipboardItem::new_string(uri));
    h.keys("ctrl-v");
    settle_until(&mut h, "a second image", |h| images(h).len() == 2);
    assert_eq!(stored_files(&h), 1, "the same bytes are one file");
}

#[test]
fn a_text_that_is_not_an_image_path_pastes_as_text() {
    let mut h = one_note();
    clip(&mut h, ClipboardItem::new_string("/etc/hostname".into()));
    h.keys("ctrl-end ctrl-v");
    h.settle();
    assert!(images(&mut h).is_empty());
    assert!(shape(&mut h).iter().any(|b| b.contains("/etc/hostname")), "{:?}", shape(&mut h));
}

#[test]
fn html_with_a_remote_picture_keeps_its_alt_text_and_fetches_nothing() {
    let mut h = one_note();
    clip(&mut h, html_item("see cat", "<p>see <img src=\"https://example.com/cat.png\" alt=\"cat\"></p>"));
    h.keys("ctrl-end ctrl-v");
    h.settle();
    assert!(images(&mut h).is_empty());
    assert_eq!(stored_files(&h), 0);
    assert!(shape(&mut h).iter().any(|b| b.contains("see cat")), "{:?}", shape(&mut h));
}

#[test]
fn html_with_a_local_file_picture_inserts_the_image() {
    let mut h = one_note();
    let src = tempfile::tempdir().unwrap();
    let png = write_png(src.path(), "local.png", 10);
    clip(&mut h, html_item("", &format!("<img src=\"file://{}\" alt=\"local\">", png.display())));
    h.keys("ctrl-end ctrl-v");
    settle_until(&mut h, "the image appears", |h| !images(h).is_empty());
    assert_eq!(images(&mut h)[0].alt, "local");
}

#[test]
fn text_beside_a_copied_picture_wins_unless_it_only_points_at_the_picture() {
    let mut h = one_note();
    let both = |text: &str| ClipboardItem {
        entries: vec![ClipboardEntry::String(ClipboardString::new(text.to_string())), image_entry(png_bytes(8, 8))],
    };
    clip(&mut h, both("a caption for the picture"));
    h.keys("ctrl-end ctrl-v");
    h.settle();
    assert!(images(&mut h).is_empty(), "words win");
    assert!(shape(&mut h).iter().any(|b| b.contains("a caption for the picture")));

    clip(&mut h, both("https://example.com/cat.png"));
    h.keys("ctrl-v");
    settle_until(&mut h, "the picture wins over its own address", |h| images(h).len() == 1);
}

#[test]
fn dropped_images_go_in_at_the_drop_point_in_order() {
    let mut h = one_note();
    let src = tempfile::tempdir().unwrap();
    let (a, b) = (write_png(src.path(), "a.png", 6), write_png(src.path(), "b.png", 7));
    let at = centre_of_alpha(&mut h);
    h.keys("ctrl-end");
    drop_files(&mut h, at, vec![a, b]);
    settle_until(&mut h, "both images", |h| images(h).len() == 2);
    let blocks = shape(&mut h);
    assert_eq!(blocks[1..5].to_vec(), ["paragraph:alpha", "image:a", "image:b", "paragraph:bravo"], "{blocks:?}");
}

#[test]
fn a_dropped_file_that_is_not_an_image_says_so_and_changes_nothing() {
    let mut h = one_note();
    let src = tempfile::tempdir().unwrap();
    let txt = src.path().join("notes.txt");
    std::fs::write(&txt, "hi").unwrap();
    let before = shape(&mut h);
    let at = centre_of_alpha(&mut h);
    drop_files(&mut h, at, vec![txt]);
    let toast = h.snapshot().toast;
    assert!(toast.is_some_and(|t| t.contains("Only images")), "toast");
    assert_eq!(shape(&mut h), before);
    assert_eq!(stored_files(&h), 0);
}

#[test]
fn a_mixed_drop_inserts_the_images_and_toasts_once_for_the_rest() {
    let mut h = one_note();
    let src = tempfile::tempdir().unwrap();
    let png = write_png(src.path(), "ok.png", 5);
    let txt = src.path().join("notes.txt");
    std::fs::write(&txt, "hi").unwrap();
    let at = centre_of_alpha(&mut h);
    drop_files(&mut h, at, vec![txt, png]);
    settle_until(&mut h, "the image", |h| images(h).len() == 1);
    assert!(h.snapshot().toast.is_some_and(|t| t.contains("Only images")));
}
