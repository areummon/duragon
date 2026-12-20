//! Headless harness integration tests for P5: command palette, note lifecycle, Trash & History dialogs,
//! NoteHeaderRow metadata updates, copy note, import and export (Markdown & PDF).
use std::time::Duration;

use duragon_app::state::export::{export_note_markdown, render_pdf_html, ExportFormat};
use duragon_app::state::{Layer, Modal, Models};
use duragon_app::theme::theme;
use duragon_app::verify::harness::{launch, Fixture};
use duragon_core::model::{DeleteMode, NoteMetaPatch, ReadingMode};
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
fn palette_creates_and_opens_note_against_real_db() {
    let mut h = launch(Fixture {
        notes: vec![("Welcome".into(), note_doc("Welcome", "Hello world"))],
        replace_default_note: true,
        ..Fixture::default()
    });
    let ws = h.workspace.clone().expect("workspace");

    // Open Command Palette via Mod+K.
    h.keys("ctrl-k");
    assert_eq!(h.snapshot().layers, vec!["modal:palette"]);

    // Type a new title that does not match any existing note and press Enter.
    h.type_text("Groceries");
    h.settle();
    let palette_query = h.cx.update(|cx| ws.read(cx).palette.read(cx).query(cx).to_string());
    assert_eq!(palette_query, "Groceries");

    h.keys("enter");
    h.settle();

    let snap = h.snapshot();
    assert!(snap.layers.is_empty(), "Palette should close after picking: {:?}", snap.layers);
    assert_eq!(snap.open_note_title.as_deref(), Some("Groceries"));
    assert_eq!(snap.notes.len(), 2);

    // Real SQLite DB must contain the newly created note.
    let db_notes = h.db().list_notes().expect("list notes");
    assert_eq!(db_notes.len(), 2);
    assert!(db_notes.iter().any(|n| n.title == "Groceries"));
}

#[test]
fn delete_then_trash_dialog_restore_returns_note_to_library_and_db() {
    let mut h = launch(Fixture {
        notes: vec![
            ("Alpha".into(), note_doc("Alpha", "Keep me")),
            ("Beta".into(), note_doc("Beta", "Trashed and restored")),
        ],
        replace_default_note: true,
        ..Fixture::default()
    });
    let ws = h.workspace.clone().expect("workspace");

    let beta_id = h
        .snapshot()
        .notes
        .iter()
        .find(|n| n.title == "Beta")
        .expect("Beta")
        .id
        .clone();

    // Delete Beta to Duragon's Trash.
    h.cx.update(|cx| {
        Models::cloned(cx)
            .session
            .update(cx, |s, cx| s.delete_note(beta_id.clone(), DeleteMode::Duragon, cx));
    });
    h.settle();

    assert_eq!(h.snapshot().notes.len(), 1);
    assert_eq!(h.db().list_notes().expect("db list").len(), 1);

    // Open Trash dialog.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(Layer::Modal(Modal::Trash), window, cx));
    })
    .expect("open trash");
    h.settle();

    let trashed = h.cx.update(|cx| ws.read(cx).trash.read(cx).notes().to_vec());
    assert_eq!(trashed.len(), 1, "Trash dialog should list Beta");
    assert_eq!(trashed[0].title, "Beta");
    let trashed_id = trashed[0].id;

    // Restore from Trash dialog.
    h.cx.update(|cx| {
        let trash = ws.read(cx).trash.clone();
        trash.update(cx, |t, cx| t.restore(trashed_id, cx));
    });
    h.settle();

    let after = h.snapshot();
    assert_eq!(after.notes.len(), 2, "Restored note must be back in Library");
    assert!(after.notes.iter().any(|n| n.id == beta_id && n.title == "Beta"));

    let restored = h.db().get_note(&beta_id).expect("restored note in real DB");
    assert_eq!(restored.meta.title, "Beta");
    assert!(duragon_core::doc::plain_text(&restored.doc).contains("Trashed and restored"));

    let trashed_after = h.cx.update(|cx| ws.read(cx).trash.read(cx).notes().to_vec());
    assert!(trashed_after.is_empty(), "Trash dialog list should be empty after restore");
}

#[test]
fn export_markdown_is_byte_equal_to_core_to_markdown() {
    let doc = json!({
        "type": "doc",
        "content": [
            { "type": "title", "content": [{ "type": "text", "text": "Export Spec" }] },
            { "type": "heading", "attrs": { "level": 1 }, "content": [{ "type": "text", "text": "Section" }] },
            {
                "type": "paragraph",
                "content": [
                    { "type": "text", "text": "Some " },
                    { "type": "text", "text": "bold", "marks": [{ "type": "bold" }] },
                    { "type": "text", "text": " and " },
                    { "type": "text", "text": "code", "marks": [{ "type": "code" }] },
                    { "type": "text", "text": "." }
                ]
            }
        ]
    });
    let mut h = launch(Fixture {
        notes: vec![("Export Spec".into(), doc.clone())],
        replace_default_note: true,
        ..Fixture::default()
    });

    let tmp = tempfile::tempdir().expect("temp dir");
    let out_path = tmp.path().join("export-spec.md");

    // Test via Session::export_note_to_path (real DB read -> file write).
    h.cx.update(|cx| {
        Models::cloned(cx)
            .session
            .update(cx, |s, cx| s.export_note_to_path(ExportFormat::Markdown, out_path.clone(), cx));
    });
    h.settle();

    let expected = duragon_core::export::to_markdown(&doc);
    let written = std::fs::read_to_string(&out_path).expect("read exported md");
    assert_eq!(written.as_bytes(), expected.as_bytes(), "Exported Markdown must be byte-equal to duragon_core::export::to_markdown");

    // Also verify pure helper directly.
    let pure_path = tmp.path().join("pure.md");
    export_note_markdown(&doc, h.dirs.root(), &pure_path).expect("pure export");
    assert_eq!(std::fs::read(&pure_path).expect("read pure"), expected.as_bytes());
}

#[test]
fn export_pdf_generates_valid_styled_html_with_title_and_body() {
    let doc = note_doc("Quarterly Plan", "Ship the GPUI migration cleanly with <zero> regressions & full parity.");
    let mut h = launch(Fixture {
        notes: vec![("Quarterly Plan".into(), doc.clone())],
        replace_default_note: true,
        ..Fixture::default()
    });

    let t = h.cx.update(|cx| theme(cx));
    let html = render_pdf_html("Quarterly Plan", &doc, h.dirs.root(), &t);

    assert!(html.starts_with("<!DOCTYPE html>"), "HTML must have doctype");
    assert!(html.contains("<style>"), "HTML must include Duragon styles");
    assert!(html.contains("@media print"), "HTML must include print media rules");
    assert!(html.contains("<title>Quarterly Plan</title>"), "HTML must include escaped title");
    assert!(html.contains("<h1 class=\"note-title\">Quarterly Plan</h1>"), "HTML must include title heading");
    assert!(
        html.contains("Ship the GPUI migration cleanly with &lt;zero&gt; regressions &amp; full parity."),
        "HTML must include escaped body text"
    );
    assert!(html.contains("window.print()"), "HTML must trigger print dialog on load");
}

#[test]
fn history_dialog_lists_and_restores_revision_in_real_db() {
    let v1_doc = note_doc("Draft Note", "Original version one content.");
    let v2_doc = note_doc("Draft Note", "Newer version two content.");
    let mut h = launch(Fixture {
        notes: vec![("Draft Note".into(), v2_doc.clone())],
        replace_default_note: true,
        ..Fixture::default()
    });
    let ws = h.workspace.clone().expect("workspace");

    let note_id = h.snapshot().open_note_id.expect("open note id");
    let v1_plain = duragon_core::doc::plain_text(&v1_doc);
    // Seed an earlier revision in the real SQLite DB.
    h.db()
        .maybe_snapshot(&note_id, "Draft Note", &v1_doc.to_string(), &v1_plain, 1_700_000_000_000)
        .expect("seed revision");

    // Open History dialog.
    h.cx.update_window(h.window, |_, window, cx| {
        Models::cloned(cx)
            .layers
            .update(cx, |l, cx| l.open(Layer::Modal(Modal::History), window, cx));
    })
    .expect("open history");
    h.settle();

    let revs = h.cx.update(|cx| ws.read(cx).history.read(cx).revisions().to_vec());
    assert_eq!(revs.len(), 1, "History dialog must list the seeded revision");
    assert!(revs[0].plain.contains("Original version one content."));

    // Restore the selected revision.
    h.cx.update_window(h.window, |_, window, cx| {
        let history = ws.read(cx).history.clone();
        history.update(cx, |hd, cx| hd.restore_selected(window, cx));
    })
    .expect("restore revision");
    h.settle();

    let snap = h.snapshot();
    assert!(snap.layers.is_empty(), "History dialog should close after restore");
    assert_eq!(snap.toast.as_deref(), Some("Restored earlier draft"));

    let restored = h.db().get_note(&note_id).expect("restored note in db");
    assert!(
        duragon_core::doc::plain_text(&restored.doc).contains("Original version one content."),
        "DB note should now hold the restored revision"
    );
    // Restoring saves the previous current draft as a snapshot first.
    let revs_after = h.db().list_revisions(&note_id).expect("revisions after restore");
    assert_eq!(revs_after.len(), 2, "Current draft must have been snapshotted before restoring");
}

#[test]
fn header_meta_updates_copy_note_and_import_markdown_work() {
    let mut h = launch(Fixture {
        notes: vec![("Seed".into(), note_doc("Seed", "Body text here."))],
        replace_default_note: true,
        ..Fixture::default()
    });
    let note_id = h.snapshot().open_note_id.expect("open note");

    // Update note metadata (mode, voice, web) via Session::update_meta.
    h.cx.update(|cx| {
        Models::cloned(cx).session.update(cx, |s, cx| {
            s.update_meta(
                NoteMetaPatch {
                    mode: Some(ReadingMode::Asks),
                    voice_on: Some(true),
                    web_on: Some(true),
                    ..Default::default()
                },
                cx,
            );
        });
    });
    h.settle();
    let persisted = h.db().get_note(&note_id).expect("persisted note");
    assert_eq!(persisted.mode, ReadingMode::Asks);
    assert!(persisted.voice_on);
    assert!(persisted.web_on);

    // Copy note writes the stored note as Markdown-flavoured text, without a toast.
    h.cx.update(|cx| {
        Models::cloned(cx).session.update(cx, |s, cx| s.copy_note(cx));
    });
    h.settle();
    let clip = h.cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(clip.as_deref(), Some("# Seed\n\nBody text here.\n"));
    assert_eq!(h.snapshot().toast, None);

    // Import Markdown file creates & opens a new note.
    let tmp = tempfile::tempdir().expect("temp dir");
    let md_path = tmp.path().join("imported.md");
    std::fs::write(&md_path, "# Imported Title\n\nImported paragraph.\n").expect("write md");
    h.cx.update(|cx| {
        Models::cloned(cx)
            .session
            .update(cx, |s, cx| s.import_markdown_from_path(md_path.clone(), None, cx));
    });
    h.settle();
    let snap = h.snapshot();
    assert_eq!(snap.open_note_title.as_deref(), Some("Imported Title"));
    assert_eq!(snap.toast.as_deref(), Some("Imported “Imported Title”"));
    assert_eq!(h.db().list_notes().expect("list").len(), 2);

    // Let any animations settle cleanly.
    h.advance(Duration::from_millis(250));
}
