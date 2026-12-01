//! `doc-corpus <db>`: checks every note of a Duragon database (opened read-only) against the editor model.
//!
//! For each note: parse then serialize must give JSON equal to the stored doc, and the derived text must equal
//! `duragon_core::doc`'s. Prints `round-trip N/N`, `block_texts N/N` and, per mismatch, a diff.
//!
//! `doc-corpus --make-bad-control <src.db> <dst.db>` copies a database and corrupts one note, to show the check can
//! fail.
use std::path::Path;
use std::process::ExitCode;

use duragon_editor::corpus;

fn make_bad_control(src: &Path, dst: &Path) -> anyhow::Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let (mut s, mut d) = (src.as_os_str().to_owned(), dst.as_os_str().to_owned());
        s.push(suffix);
        d.push(suffix);
        if Path::new(&s).exists() {
            std::fs::copy(&s, &d)?;
        }
    }
    let db = duragon_core::db::Db::open(dst)?;
    let meta = db.list_notes()?.into_iter().next().ok_or_else(|| anyhow::anyhow!("no notes to corrupt"))?;
    // Shapes the editor normalizes: a heading without attrs, an empty content array, an unknown attr on a paragraph.
    let bad = serde_json::json!({"type": "doc", "content": [
        {"type": "title", "content": [{"type": "text", "text": &meta.title}]},
        {"type": "heading", "content": [{"type": "text", "text": "no attrs"}]},
        {"type": "paragraph", "content": []},
        {"type": "paragraph", "attrs": {"textAlign": "left"}, "content": [{"type": "text", "text": "aligned"}]},
    ]});
    db.save_note_raw(&meta.id, &meta.title, &bad.to_string(), "")?;
    println!("wrote {} with note {} corrupted", dst.display(), meta.id);
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--make-bad-control") && args.len() == 3 {
        return match make_bad_control(Path::new(&args[1]), Path::new(&args[2])) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    let [path] = args.as_slice() else {
        eprintln!("usage: doc-corpus <duragon.db>\n       doc-corpus --make-bad-control <src.db> <dst.db>");
        return ExitCode::from(2);
    };
    let db = match duragon_core::db::Db::open_read_only(Path::new(path)) {
        Ok(db) => db,
        Err(e) => {
            eprintln!("cannot open {path}: {e}");
            return ExitCode::from(2);
        }
    };
    let report = match corpus::check_db(&db) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("cannot read notes: {e}");
            return ExitCode::from(2);
        }
    };
    for r in &report.results {
        if let Err(d) = &r.round_trip {
            println!("MISMATCH round-trip {} ({:?})", r.id, r.title);
            d.iter().for_each(|l| println!("    {l}"));
        }
        if let Some(e) = &r.schema_invalid {
            println!("NOTE schema-invalid, loads as in Tiptap {} ({:?}): {e}", r.id, r.title);
        }
        if let Err(d) = &r.text {
            println!("MISMATCH text {} ({:?})", r.id, r.title);
            d.iter().for_each(|l| println!("    {l}"));
        }
    }
    println!("round-trip {}/{}", report.round_trip_ok(), report.total());
    println!("block_texts {}/{}", report.text_ok(), report.total());
    println!("opaque nodes or marks: {}", report.opaque());
    println!("schema-invalid docs (loaded as Tiptap loads them): {}", report.schema_invalid());
    if report.all_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
