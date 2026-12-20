//! A note's images through the app's single-note exports and its copy and print text.
use duragon_app::state::export::{markdownish, render_pdf_html, ExportFormat};
use duragon_app::state::Models;
use duragon_app::theme::theme;
use duragon_app::verify::harness::{launch, Fixture, Harness};
use serde_json::{json, Value};

fn png() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(8, 6, image::Rgb([30, 120, 200])))
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn image_doc(id: &str, ext: &str, alt: &str, missing: bool) -> Value {
    let mut nodes = vec![
        json!({"type": "title", "content": [{"type": "text", "text": "Pics"}]}),
        json!({"type": "image", "attrs": {"id": id, "ext": ext, "alt": alt, "width": 8, "height": 6}}),
    ];
    if missing {
        nodes.push(json!({"type": "image", "attrs": {"id": "c".repeat(64), "ext": "png", "alt": "gone <b>", "width": 1, "height": 1}}));
    }
    json!({"type": "doc", "content": nodes})
}

fn with_note() -> (Harness, Value, String) {
    // The harness data root is only known after launch, so store first with a placeholder doc and swap the doc in.
    let mut h = launch(Fixture { notes: vec![("Pics".into(), image_doc("0", "png", "", false))], replace_default_note: true, ..Fixture::default() });
    let r = duragon_core::attachments::store(h.dirs.root(), &png()).unwrap();
    let doc = image_doc(&r.id, r.ext, "a \"cat\" & <dog>", true);
    h.settle();
    (h, doc, r.id)
}

fn export_to(h: &mut Harness, doc: &Value, format: ExportFormat, path: std::path::PathBuf) {
    let db = h.db();
    let id = db.list_notes().unwrap()[0].id.clone();
    db.save_note(&id, "Pics", doc, "").unwrap();
    h.cx.update(|cx| Models::cloned(cx).session.update(cx, |s, cx| s.export_note_to_path(format, path, cx)));
    h.settle();
}

#[test]
fn markdown_export_writes_the_attachments_beside_the_file_and_text_for_a_missing_one() {
    let (mut h, doc, id) = with_note();
    let out = tempfile::tempdir().unwrap();
    export_to(&mut h, &doc, ExportFormat::Markdown, out.path().join("Pics.md"));
    let md = std::fs::read_to_string(out.path().join("Pics.md")).unwrap();
    assert!(md.contains(&format!("(attachments/{id}.png)")), "{md}");
    assert!(md.contains("[image: gone <b>]"), "{md}");
    assert_eq!(std::fs::read(out.path().join(format!("attachments/{id}.png"))).unwrap(), png());
}

#[test]
fn pdf_html_shows_the_image_and_escapes_alt_and_missing_text() {
    let (mut h, doc, id) = with_note();
    let t = h.cx.update(|cx| theme(cx));
    let html = render_pdf_html("Pics", &doc, h.dirs.root(), &t);
    assert!(html.contains(&format!("{id}.png\" alt=\"a &quot;cat&quot; &amp; &lt;dog&gt;\"")), "{html}");
    assert!(html.contains("src=\"file:///"));
    assert!(html.contains("max-width: 100%"));
    assert!(html.contains("[image: gone &lt;b&gt;]"), "{html}");
}

#[test]
fn copying_a_note_reads_images_as_text_not_dead_links() {
    let (_h, doc, _) = with_note();
    let text = markdownish(&doc);
    assert!(text.contains("[image: a \"cat\" & <dog>]"), "{text}");
    assert!(!text.contains("!["), "{text}");
}

#[test]
fn docx_export_embeds_the_picture() {
    let (mut h, doc, _) = with_note();
    let out = tempfile::tempdir().unwrap();
    export_to(&mut h, &doc, ExportFormat::Docx, out.path().join("Pics.docx"));
    let bytes = std::fs::read(out.path().join("Pics.docx")).unwrap();
    assert!(bytes.windows(11).any(|w| w == b"word/media/"));
}
