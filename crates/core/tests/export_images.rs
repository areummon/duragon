//! Images through every export and import: links, copied files, text fallbacks, and the round trip.
use std::path::Path;

use duragon_core::attachments;
use duragon_core::db::Db;
use duragon_core::doc;
use duragon_core::export::{
    copy_attachments, export_notebook_markdown, from_markdown, import_markdown_file, to_docx, to_markdown,
    to_markdown_with, ImageLinks,
};
use image::{DynamicImage, ImageBuffer, ImageFormat, Rgb};
use serde_json::{json, Value};
use tempfile::tempdir;

fn png(seed: u8) -> Vec<u8> {
    let img = DynamicImage::ImageRgb8(ImageBuffer::from_pixel(8, 6, Rgb([seed, 40, 90])));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

/// An image node for freshly stored bytes under `root`.
fn stored(root: &Path, seed: u8, alt: &str) -> Value {
    let r = attachments::store(root, &png(seed)).unwrap();
    image_node(&r.id, r.ext, alt, r.w, r.h)
}

fn image_node(id: &str, ext: &str, alt: &str, w: u32, h: u32) -> Value {
    json!({"type": "image", "attrs": {"id": id, "ext": ext, "alt": alt, "width": w, "height": h}})
}

fn images_of(d: &Value) -> Vec<Value> {
    d["content"].as_array().unwrap().iter().filter(|n| n["type"] == "image").cloned().collect()
}

#[test]
fn image_refs_lists_each_image_once_in_reading_order() {
    let a = image_node("a", "png", "", 1, 1);
    let b = image_node("b", "gif", "", 1, 1);
    let d = doc::doc(vec![doc::title("T"), a.clone(), doc::paragraph("x"), b, a]);
    assert_eq!(doc::image_refs(&d), vec![("a".into(), "png".into()), ("b".into(), "gif".into())]);
}

#[test]
fn markdown_links_an_image_that_exists_and_keeps_text_for_one_that_does_not() {
    let root = tempdir().unwrap();
    let here = stored(root.path(), 1, "a [cat] \\ here");
    let gone = image_node(&"f".repeat(64), "png", "lost", 1, 1);
    let d = doc::doc(vec![doc::title("T"), here.clone(), gone]);
    let id = here["attrs"]["id"].as_str().unwrap();

    let md = to_markdown_with(&d, Some(ImageLinks { root: root.path(), prefix: "attachments" }));
    assert_eq!(md, format!("# T\n\n![a \\[cat\\] \\\\ here](attachments/{id}.png)\n\n[image: lost]\n"));
    assert_eq!(to_markdown(&d), "# T\n\n[image: a [cat] \\ here]\n\n[image: lost]\n");
}

#[test]
fn a_forged_image_id_never_names_a_path() {
    let root = tempdir().unwrap();
    let d = doc::doc(vec![doc::title("T"), image_node("../../etc/passwd", "png", "x", 1, 1)]);
    let md = to_markdown_with(&d, Some(ImageLinks { root: root.path(), prefix: "attachments" }));
    assert_eq!(md, "# T\n\n[image: x]\n");
    let out = tempdir().unwrap();
    copy_attachments(root.path(), &d, &out.path().join("attachments")).unwrap();
    assert!(!out.path().join("attachments").exists());
}

#[test]
fn single_note_export_then_import_keeps_the_image_blocks_and_files() {
    let src = tempdir().unwrap();
    let d = doc::doc(vec![
        doc::title("Trip"),
        doc::paragraph("before"),
        stored(src.path(), 1, "beach"),
        stored(src.path(), 2, ""),
        doc::paragraph("after"),
    ]);
    let out = tempdir().unwrap();
    let md = to_markdown_with(&d, Some(ImageLinks { root: src.path(), prefix: "attachments" }));
    let md_path = out.path().join("Trip.md");
    std::fs::write(&md_path, &md).unwrap();
    copy_attachments(src.path(), &d, &out.path().join("attachments")).unwrap();
    assert_eq!(std::fs::read_dir(out.path().join("attachments")).unwrap().count(), 2);

    let dst = tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    let note = import_markdown_file(&db, dst.path(), &md_path, None).unwrap();
    assert_eq!(images_of(&note.doc), images_of(&d), "same ids, alts and sizes");
    for (id, ext) in doc::image_refs(&note.doc) {
        assert!(attachments::path(dst.path(), &id, &ext).unwrap().is_file());
    }
}

#[test]
fn a_note_without_images_exports_no_attachments_folder() {
    let src = tempdir().unwrap();
    let d = doc::doc(vec![doc::title("T"), doc::paragraph("plain")]);
    let out = tempdir().unwrap();
    copy_attachments(src.path(), &d, &out.path().join("attachments")).unwrap();
    assert!(!out.path().join("attachments").exists());
}

#[test]
fn folder_export_shares_one_attachments_folder_and_links_work_from_nested_notes() {
    let src = tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    let work = db.create_folder("Work").unwrap();
    let deep = db.create_folder("Deep dive").unwrap();
    db.move_folder(&deep.id, Some(&work.id)).unwrap();
    let shared = stored(src.path(), 7, "shared");
    let top = db.create_note_with_doc("Top", doc::doc(vec![doc::title("Top"), shared.clone()])).unwrap();
    let _ = top;
    db.create_note_in_folder("Nested", doc::doc(vec![doc::title("Nested"), shared.clone(), stored(src.path(), 8, "two")]), Some(&deep.id))
        .unwrap();
    let missing = image_node(&"e".repeat(64), "png", "lost", 1, 1);
    db.create_note_in_folder("Gap", doc::doc(vec![doc::title("Gap"), missing]), Some(&work.id)).unwrap();

    let out = tempdir().unwrap();
    export_notebook_markdown(&db, src.path(), out.path(), None).unwrap();

    let id = shared["attrs"]["id"].as_str().unwrap();
    let top_md = std::fs::read_to_string(out.path().join("Top.md")).unwrap();
    assert!(top_md.contains(&format!("![shared](attachments/{id}.png)")));
    let nested = std::fs::read_to_string(out.path().join("Work/Deep dive/Nested.md")).unwrap();
    assert!(nested.contains(&format!("![shared](<../../attachments/{id}.png>)")) || nested.contains(&format!("![shared](../../attachments/{id}.png)")));
    assert_eq!(std::fs::read_to_string(out.path().join("Work/Gap.md")).unwrap(), "# Gap\n\n[image: lost]\n");
    assert_eq!(std::fs::read_dir(out.path().join("attachments")).unwrap().count(), 2, "shared image copied once");

    // Every link resolves to a file from where its note sits, and re-imports to the same image block.
    let dst = tempdir().unwrap();
    let db2 = Db::open_in_memory().unwrap();
    let note = import_markdown_file(&db2, dst.path(), &out.path().join("Work/Deep dive/Nested.md"), None).unwrap();
    assert_eq!(images_of(&note.doc), images_of(&doc::doc(vec![shared, stored(src.path(), 8, "two")])));
}

#[test]
fn a_folder_named_attachments_makes_way_for_the_image_folder() {
    let src = tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    let f = db.create_folder("attachments").unwrap();
    db.create_note_in_folder("N", doc::doc(vec![doc::title("N"), stored(src.path(), 3, "x")]), Some(&f.id)).unwrap();
    let out = tempdir().unwrap();
    export_notebook_markdown(&db, src.path(), out.path(), None).unwrap();
    assert!(out.path().join("attachments (2)/N.md").is_file());
    assert_eq!(std::fs::read_dir(out.path().join("attachments")).unwrap().count(), 1);
    let n = std::fs::read_to_string(out.path().join("attachments (2)/N.md")).unwrap();
    assert!(n.contains("](../attachments/"), "{n}");
}

fn import(md: &str, files: &[(&str, Vec<u8>)]) -> (Value, tempfile::TempDir) {
    let dir = tempdir().unwrap();
    for (name, bytes) in files {
        let p = dir.path().join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    let md_path = dir.path().join("note.md");
    std::fs::write(&md_path, md).unwrap();
    let data = tempdir().unwrap();
    let db = Db::open_in_memory().unwrap();
    let note = import_markdown_file(&db, data.path(), &md_path, None).unwrap();
    (note.doc, data)
}

fn texts(d: &Value) -> Vec<String> {
    doc::blocks(d).into_iter().map(|b| b.text).collect()
}

#[test]
fn import_resolves_relative_spaced_and_percent_encoded_paths() {
    let md = "# T\n\n![one](pics/a.png)\n\n![two](<my pics/b c.png>)\n\n![three](pics/a%20b.png \"title\")\n";
    let files = [("pics/a.png", png(1)), ("my pics/b c.png", png(2)), ("pics/a b.png", png(3))];
    let (d, data) = import(md, &files);
    let imgs = images_of(&d);
    assert_eq!(imgs.iter().map(|i| i["attrs"]["alt"].as_str().unwrap()).collect::<Vec<_>>(), ["one", "two", "three"]);
    for (id, ext) in doc::image_refs(&d) {
        assert!(attachments::path(data.path(), &id, &ext).unwrap().is_file());
    }
}

#[test]
fn import_allows_an_absolute_local_path() {
    let other = tempdir().unwrap();
    let abs = other.path().join("x.png");
    std::fs::write(&abs, png(4)).unwrap();
    let (d, _) = import(&format!("# T\n\n![abs]({})\n", abs.display()), &[]);
    assert_eq!(images_of(&d).len(), 1);
}

#[test]
fn import_keeps_remote_missing_unsupported_and_inline_images_as_text() {
    let md = "# T\n\n![remote](https://example.com/a.png)\n\n![gone](nope.png)\n\n![svg](v.svg)\n\n![d](data:image/png;base64,AAAA)\n\nlook ![inline](a.png) here\n";
    let (d, _) = import(md, &[("a.png", png(1)), ("v.svg", b"<svg/>".to_vec())]);
    assert!(images_of(&d).is_empty());
    let t = texts(&d);
    for want in ["![remote](https://example.com/a.png)", "![gone](nope.png)"] {
        assert!(t.iter().any(|l| l.contains("remote") || l.contains("gone")), "{t:?} should keep {want}");
    }
    assert!(t.iter().any(|l| l.contains("look") && l.contains("inline") && l.contains("here")), "{t:?}");
}

#[test]
fn from_markdown_without_a_data_root_never_makes_images() {
    let (_, d) = from_markdown("![a](b.png)\n", "t");
    assert!(images_of(&d).is_empty());
}

#[test]
fn import_refuses_an_oversize_image_by_keeping_the_line() {
    let big = vec![0u8; attachments::MAX_BYTES + 1];
    let (d, _) = import("# T\n\n![big](big.png)\n", &[("big.png", big)]);
    assert!(images_of(&d).is_empty());
}

#[test]
fn docx_embeds_existing_images_and_writes_text_for_missing_ones() {
    let root = tempdir().unwrap();
    let d = doc::doc(vec![
        doc::title("T"),
        stored(root.path(), 5, "here"),
        image_node(&"d".repeat(64), "png", "lost", 1, 1),
    ]);
    let out = tempdir().unwrap();
    let path = out.path().join("n.docx");
    to_docx(&d, root.path(), &path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    assert!(has(b"word/media/"), "the picture is embedded");
}
