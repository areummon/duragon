use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

use super::revisions::maybe_snapshot_conn;
use super::{new_id, now_ms, Db};
use crate::doc;
use crate::model::*;

macro_rules! meta_cols {
    () => {
        "n.id, n.title, n.folder_id, n.updated_at,
  EXISTS(SELECT 1 FROM threads t WHERE t.note_id=n.id AND t.status='open')"
    };
}

macro_rules! note_cols {
    () => {
        "n.id, n.title, n.folder_id, n.updated_at,
  EXISTS(SELECT 1 FROM threads t WHERE t.note_id=n.id AND t.status='open'),
  n.doc, n.riddler_id, n.mode, n.voice_on, n.web_on, n.brief, n.created_at"
    };
}

const SELECT_NOTE: &str = concat!("SELECT ", note_cols!(), " FROM notes n WHERE n.id=?1");
const SELECT_NOTE_WITH_PLAIN: &str = concat!("SELECT ", note_cols!(), ", n.plain FROM notes n WHERE n.id=?1");
const SELECT_NOTE_META: &str = concat!("SELECT ", meta_cols!(), " FROM notes n WHERE n.id=?1");
const SELECT_LIST_NOTES: &str = concat!(
    "SELECT ",
    meta_cols!(),
    " FROM notes n ORDER BY n.updated_at DESC, n.rowid DESC"
);
const SELECT_SEARCH_NOTES: &str = concat!(
    "SELECT ",
    meta_cols!(),
    " FROM notes_fts f JOIN notes n ON n.rowid=f.rowid
     WHERE notes_fts MATCH ?1 ORDER BY rank"
);
const SELECT_BACKLINKS: &str = concat!(
    "SELECT ",
    meta_cols!(),
    " FROM note_links l
     JOIN notes n ON n.id = l.from_note_id
     WHERE l.to_note_id = ?1 AND n.id != ?1
     ORDER BY n.updated_at DESC, n.rowid DESC"
);

pub struct ExportNote {
    pub title: String,
    pub folder_id: Option<String>,
    pub doc: Value,
}

fn meta_row(r: &Row) -> rusqlite::Result<NoteMeta> {
    Ok(NoteMeta {
        id: r.get(0)?,
        title: r.get(1)?,
        folder_id: r.get(2)?,
        updated_at: r.get(3)?,
        has_open_question: r.get(4)?,
    })
}

fn note_row(r: &Row) -> rusqlite::Result<Note> {
    let doc_s = r.get_ref(5)?.as_str()?;
    let mode_s = r.get_ref(7)?.as_str()?;
    Ok(Note {
        meta: meta_row(r)?,
        doc: serde_json::from_str(doc_s).unwrap_or(Value::Null),
        riddler_id: r.get(6)?,
        mode: ReadingMode::parse(mode_s).unwrap_or(ReadingMode::Thinks),
        voice_on: r.get(8)?,
        web_on: r.get(9)?,
        brief: r.get(10)?,
        created_at: r.get(11)?,
    })
}

pub(super) fn read_note(conn: &Connection, id: &str) -> rusqlite::Result<Option<Note>> {
    conn.prepare_cached(SELECT_NOTE)?.query_row([id], note_row).optional()
}

pub(super) fn read_note_with_plain(conn: &Connection, id: &str) -> rusqlite::Result<Option<(Note, String)>> {
    conn.prepare_cached(SELECT_NOTE_WITH_PLAIN)?
        .query_row([id], |r| Ok((note_row(r)?, r.get(12)?)))
        .optional()
}

pub(super) fn read_note_meta(conn: &Connection, id: &str) -> rusqlite::Result<Option<NoteMeta>> {
    conn.prepare_cached(SELECT_NOTE_META)?.query_row([id], meta_row).optional()
}

pub(super) fn insert_note_links(conn: &Connection, from_note_id: &str, targets: &[String]) -> rusqlite::Result<()> {
    let mut insert = conn.prepare_cached(
        "INSERT OR IGNORE INTO note_links(from_note_id, to_note_id) VALUES (?1, ?2)",
    )?;
    for target in targets {
        if target != from_note_id {
            insert.execute(params![from_note_id, target])?;
        }
    }
    Ok(())
}

pub(super) fn sync_note_links_targets(
    conn: &Connection,
    from_note_id: &str,
    targets: &[String],
) -> rusqlite::Result<()> {
    let mut desired: Vec<&str> = targets
        .iter()
        .map(String::as_str)
        .filter(|t| *t != from_note_id)
        .collect();
    if desired.is_empty() {
        let has_existing: bool = conn
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM note_links WHERE from_note_id=?1)")?
            .query_row([from_note_id], |r| r.get(0))?;
        if has_existing {
            conn.prepare_cached("DELETE FROM note_links WHERE from_note_id=?1")?
                .execute([from_note_id])?;
        }
        return Ok(());
    }
    desired.sort_unstable();
    desired.dedup();
    let existing: Vec<String> = {
        let mut st = conn.prepare_cached(
            "SELECT to_note_id FROM note_links WHERE from_note_id=?1 ORDER BY to_note_id",
        )?;
        let rows = st
            .query_map([from_note_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        rows
    };
    if existing.len() == desired.len()
        && existing.iter().zip(desired.iter()).all(|(a, b)| a.as_str() == *b)
    {
        return Ok(());
    }
    if !existing.is_empty() {
        conn.prepare_cached("DELETE FROM note_links WHERE from_note_id=?1")?
            .execute([from_note_id])?;
    }
    let mut insert = conn.prepare_cached(
        "INSERT OR IGNORE INTO note_links(from_note_id, to_note_id) VALUES (?1, ?2)",
    )?;
    for target in desired {
        insert.execute(params![from_note_id, target])?;
    }
    Ok(())
}

pub(super) fn sync_note_links(conn: &Connection, from_note_id: &str, doc_json: &str) -> rusqlite::Result<()> {
    if !doc_json.contains("\"noteLink\"") {
        return sync_note_links_targets(conn, from_note_id, &[]);
    }
    let targets = doc::linked_note_ids_from_json(doc_json).unwrap_or_default();
    sync_note_links_targets(conn, from_note_id, &targets)
}

pub(super) fn backfill_note_links(conn: &Connection) -> rusqlite::Result<()> {
    let rows: Vec<(String, String)> = {
        let mut st = conn.prepare("SELECT id, doc FROM notes")?;
        let out = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        out
    };
    let mut insert = conn.prepare(
        "INSERT OR IGNORE INTO note_links(from_note_id, to_note_id) VALUES (?1, ?2)",
    )?;
    for (from_id, doc_json) in rows {
        if !doc_json.contains("\"noteLink\"") {
            continue;
        }
        let Ok(targets) = doc::linked_note_ids_from_json(&doc_json) else {
            continue;
        };
        for target in targets {
            if target != from_id {
                insert.execute(params![from_id, target])?;
            }
        }
    }
    Ok(())
}

/// Quote each token and append `*`, so user input can never be FTS5 syntax.
fn fts_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split_whitespace()
        .map(|t| t.replace('"', ""))
        .filter(|t| t.chars().any(char::is_alphanumeric))
        .map(|t| format!("\"{t}\"*"))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

impl Db {
    pub fn list_notes(&self) -> Result<Vec<NoteMeta>> {
        let conn = self.conn();
        let mut st = conn.prepare_cached(SELECT_LIST_NOTES)?;
        let rows = st.query_map([], meta_row)?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub fn list_note_ids(&self) -> Result<HashSet<String>> {
        let conn = self.conn();
        let mut st = conn.prepare_cached("SELECT id FROM notes")?;
        let ids = st.query_map([], |r| r.get(0))?.collect::<Result<HashSet<String>, _>>()?;
        Ok(ids)
    }

    pub fn list_note_titles_by_ids(&self, ids: &[String]) -> Result<Vec<(String, String)>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn();
        let mut found = HashMap::with_capacity(ids.len());
        for chunk in ids.chunks(500) {
            let mut sql = String::from("SELECT id, title FROM notes WHERE id IN (");
            for i in 0..chunk.len() {
                if i > 0 {
                    sql.push(',');
                }
                sql.push('?');
            }
            sql.push(')');
            let mut st = conn.prepare(&sql)?;
            let rows = st.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (id, title) = row?;
                found.insert(id, title);
            }
        }
        let mut out = Vec::with_capacity(found.len());
        for id in ids {
            if let Some(title) = found.get(id) {
                out.push((id.clone(), title.clone()));
            }
        }
        Ok(out)
    }

    pub fn list_notes_for_export(&self) -> Result<Vec<ExportNote>> {
        let mut out = Vec::new();
        self.for_each_export_note(None, |n| {
            out.push(n);
            Ok(())
        })?;
        Ok(out)
    }

    pub fn for_each_export_note<F>(&self, folder_ids: Option<&[String]>, mut f: F) -> Result<()>
    where
        F: FnMut(ExportNote) -> Result<()>,
    {
        let conn = self.conn();
        match folder_ids {
            None => {
                let mut st = conn.prepare_cached(
                    "SELECT title, folder_id, doc FROM notes ORDER BY updated_at DESC, rowid DESC",
                )?;
                let mut rows = st.query([])?;
                while let Some(r) = rows.next()? {
                    let doc_s = r.get_ref(2)?.as_str()?;
                    f(ExportNote {
                        title: r.get(0)?,
                        folder_id: r.get(1)?,
                        doc: serde_json::from_str(doc_s).unwrap_or(Value::Null),
                    })?;
                }
            }
            Some([]) => {}
            Some(ids) => {
                let mut sql = String::from("SELECT title, folder_id, doc FROM notes WHERE folder_id IN (");
                for i in 0..ids.len() {
                    if i > 0 {
                        sql.push(',');
                    }
                    sql.push('?');
                }
                sql.push_str(") ORDER BY updated_at DESC, rowid DESC");
                let mut st = conn.prepare(&sql)?;
                let mut rows = st.query(rusqlite::params_from_iter(ids.iter()))?;
                while let Some(r) = rows.next()? {
                    let doc_s = r.get_ref(2)?.as_str()?;
                    f(ExportNote {
                        title: r.get(0)?,
                        folder_id: r.get(1)?,
                        doc: serde_json::from_str(doc_s).unwrap_or(Value::Null),
                    })?;
                }
            }
        }
        Ok(())
    }

    pub fn search_notes(&self, query: &str) -> Result<Vec<NoteMeta>> {
        let Some(q) = fts_query(query) else {
            return self.list_notes();
        };
        let conn = self.conn();
        let mut st = conn.prepare_cached(SELECT_SEARCH_NOTES)?;
        let rows = st.query_map([q], meta_row)?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Notes other than `exclude` matching `query`, best first, each with a short excerpt of its text.
    pub fn search_other_notes(&self, query: &str, exclude: &str, limit: usize) -> Result<Vec<NoteHit>> {
        let Some(q) = fts_query(query) else { return Ok(Vec::new()) };
        let conn = self.conn();
        let mut st = conn.prepare_cached(
            "SELECT n.id, n.title, date(n.updated_at / 1000, 'unixepoch', 'localtime'),
               snippet(notes_fts, 1, '', '', '…', 24)
             FROM notes_fts f JOIN notes n ON n.rowid=f.rowid
             WHERE notes_fts MATCH ?1 AND n.id != ?2 ORDER BY rank LIMIT ?3",
        )?;
        let rows = st
            .query_map(params![q, exclude, limit as i64], |r| {
                Ok(NoteHit { id: r.get(0)?, title: r.get(1)?, edited: r.get(2)?, snippet: r.get(3)? })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Title and plain text of a note, or `None` when there is no such note.
    pub fn note_text(&self, id: &str) -> Result<Option<(String, String)>> {
        Ok(self
            .conn()
            .prepare_cached("SELECT title, plain FROM notes WHERE id=?1")?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?)
    }

    pub(crate) fn note_riddler_id(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .prepare_cached("SELECT riddler_id FROM notes WHERE id=?1")?
            .query_row([id], |r| r.get(0))
            .optional()?)
    }

    /// Notes other than `note_id` whose document contains a `noteLink` referencing `note_id`.
    pub fn list_backlinks(&self, note_id: &str) -> Result<Vec<NoteMeta>> {
        let conn = self.conn();
        let mut st = conn.prepare_cached(SELECT_BACKLINKS)?;
        let rows = st.query_map([note_id], meta_row)?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub fn get_note(&self, id: &str) -> Result<Note> {
        self.find_note(id)?.ok_or_else(|| anyhow!("note not found: {id}"))
    }

    pub(crate) fn find_note(&self, id: &str) -> Result<Option<Note>> {
        Ok(read_note(&self.conn(), id)?)
    }

    pub fn create_note(&self, title: Option<&str>) -> Result<Note> {
        let title = title.unwrap_or("").trim();
        self.create_note_with_doc(
            title,
            doc::doc(vec![doc::title(title), doc::paragraph("")]),
        )
    }

    /// Inserts a note, applying the new-note defaults from settings.
    pub fn create_note_with_doc(&self, title: &str, document: Value) -> Result<Note> {
        self.create_note_in_folder(title, document, None)
    }

    /// Inserts a note into an optional folder in a single transaction, applying new-note defaults from settings.
    pub fn create_note_in_folder(&self, title: &str, document: Value, folder_id: Option<&str>) -> Result<Note> {
        let s = self.get_settings()?;
        let id = new_id();
        let t = now_ms();
        let doc_json = document.to_string();
        let plain = doc::plain_text(&document);
        let links = doc::linked_note_ids(&document);
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.prepare_cached(
            "INSERT INTO notes(id,title,doc,plain,folder_id,riddler_id,mode,voice_on,web_on,brief,created_at,updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'',?10,?10)",
        )?
        .execute(params![
            id,
            title,
            doc_json,
            plain,
            folder_id,
            BUILTIN_RIDDLER_ID,
            s.new_note_mode.as_str(),
            s.voice_in_new_notes,
            s.web_in_new_notes,
            t
        ])?;
        if !links.is_empty() {
            insert_note_links(&tx, &id, &links)?;
        }
        tx.commit()?;
        Ok(Note {
            meta: NoteMeta {
                id,
                title: title.to_string(),
                folder_id: folder_id.map(str::to_owned),
                updated_at: t,
                has_open_question: false,
            },
            doc: document,
            riddler_id: BUILTIN_RIDDLER_ID.to_string(),
            mode: s.new_note_mode,
            voice_on: s.voice_in_new_notes,
            web_on: s.web_in_new_notes,
            brief: String::new(),
            created_at: t,
        })
    }

    pub fn save_note(&self, id: &str, title: &str, document: &Value, plain: &str) -> Result<NoteMeta> {
        let doc_json = document.to_string();
        let links = doc::linked_note_ids(document);
        self.save_note_inner(id, title, &doc_json, plain, Some(&links))
    }

    /// Saves a note whose `doc` is already serialized JSON, avoiding an unnecessary parse + re-serialize cycle.
    pub fn save_note_raw(&self, id: &str, title: &str, doc_json: &str, plain: &str) -> Result<NoteMeta> {
        self.save_note_inner(id, title, doc_json, plain, None)
    }

    fn save_note_inner(
        &self,
        id: &str,
        title: &str,
        doc_json: &str,
        plain: &str,
        precomputed_links: Option<&[String]>,
    ) -> Result<NoteMeta> {
        let now = now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let folder_id: Option<String> = tx
            .prepare_cached(
                "UPDATE notes SET title=?2, doc=?3, plain=?4, updated_at=?5 WHERE id=?1 RETURNING folder_id",
            )?
            .query_row(params![id, title, doc_json, plain, now], |r| r.get(0))
            .optional()?
            .ok_or_else(|| anyhow!("note not found: {id}"))?;
        match precomputed_links {
            Some(links) => sync_note_links_targets(&tx, id, links)?,
            None => sync_note_links(&tx, id, doc_json)?,
        }
        if !plain.trim().is_empty() {
            maybe_snapshot_conn(&tx, id, title, doc_json, plain, now)?;
        }
        let has_open_question: bool = tx
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM threads WHERE note_id=?1 AND status='open')")?
            .query_row([id], |r| r.get(0))?;
        tx.commit()?;
        Ok(NoteMeta {
            id: id.to_string(),
            title: title.to_string(),
            folder_id,
            updated_at: now,
            has_open_question,
        })
    }

    pub fn update_note_meta(&self, id: &str, patch: &NoteMetaPatch) -> Result<Note> {
        let conn = self.conn();
        let (set_folder, folder_val): (bool, Option<&str>) = match &patch.folder_id {
            Some(folder) => (true, folder.as_deref()),
            None => (false, None),
        };
        let n = conn
            .prepare_cached(
                "UPDATE notes SET
                   riddler_id = COALESCE(?2, riddler_id),
                   mode = COALESCE(?3, mode),
                   voice_on = COALESCE(?4, voice_on),
                   web_on = COALESCE(?5, web_on),
                   brief = COALESCE(?6, brief),
                   folder_id = CASE WHEN ?7 THEN ?8 ELSE folder_id END
                 WHERE id=?1",
            )?
            .execute(params![
                id,
                patch.riddler_id,
                patch.mode.map(ReadingMode::as_str),
                patch.voice_on,
                patch.web_on,
                patch.brief,
                set_folder,
                folder_val,
            ])?;
        if n == 0 {
            return Err(anyhow!("note not found: {id}"));
        }
        read_note(&conn, id)?.ok_or_else(|| anyhow!("note not found: {id}"))
    }
}
