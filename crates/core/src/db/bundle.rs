//! Everything a note owns, taken out of the database or put back in one transaction.
use anyhow::{anyhow, Result};
use rusqlite::{params, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};

use super::notes::{insert_note_links, read_note_meta, read_note_with_plain};
use super::revisions::{put_revisions, read_revisions_for_bundle, BundledRevision};
use super::threads::{read_chat, read_summary, read_threads, write_summary};
use super::Db;
use crate::doc;
use crate::model::*;

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct NoteBundle {
    pub note: Note,
    pub plain: String,
    pub threads: Vec<Thread>,
    pub chat: Vec<Message>,
    pub summary: ChatSummary,
    #[serde(default)]
    pub revisions: Vec<BundledRevision>,
}

fn put_message(tx: &Transaction, note_id: &str, thread_id: Option<&str>, m: &Message) -> Result<()> {
    let sources_json = if m.sources.is_empty() {
        std::borrow::Cow::Borrowed("[]")
    } else {
        std::borrow::Cow::Owned(serde_json::to_string(&m.sources)?)
    };
    let symbols_json = if m.symbols.is_empty() {
        std::borrow::Cow::Borrowed("[]")
    } else {
        std::borrow::Cow::Owned(serde_json::to_string(&m.symbols)?)
    };
    tx.prepare_cached(
        "INSERT INTO messages(id,note_id,thread_id,author,text,drawing,svg,sources,symbols,trimmed,created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
    )?
    .execute(params![
        m.id,
        note_id,
        thread_id,
        m.author.as_str(),
        m.text,
        m.drawing.as_str(),
        m.svg,
        sources_json.as_ref(),
        symbols_json.as_ref(),
        m.trimmed,
        m.created_at
    ])?;
    Ok(())
}

impl Db {
    /// A transaction that is on disk once this returns, whatever the connection's own `synchronous` is.
    fn durably<T>(&self, work: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let mut conn = self.conn();
        let before: i64 = conn.pragma_query_value(None, "synchronous", |r| r.get(0))?;
        let need_restore = before != 2;
        if need_restore {
            conn.pragma_update(None, "synchronous", "FULL")?;
        }
        let done = (|| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let out = work(&tx)?;
            tx.commit()?;
            Ok(out)
        })();
        if need_restore {
            // Staying on FULL only costs speed, so it can't fail work that is already committed.
            let _ = conn.pragma_update(None, "synchronous", before);
        }
        done
    }

    /// Deletes a note with everything it owns, once `keep` has it. An error from `keep` leaves the note. A note that
    /// is not there is already taken, and `keep` is not called.
    pub(crate) fn take_note(&self, id: &str, keep: impl FnOnce(&NoteBundle) -> Result<()>) -> Result<()> {
        self.durably(|tx| {
            let Some((note, plain)) = read_note_with_plain(tx, id)? else { return Ok(()) };
            let bundle = NoteBundle {
                note,
                plain,
                threads: read_threads(tx, id)?,
                chat: read_chat(tx, id)?,
                summary: read_summary(tx, id)?,
                revisions: read_revisions_for_bundle(tx, id)?,
            };
            keep(&bundle)?;
            tx.prepare_cached("DELETE FROM notes WHERE id=?1")?.execute([id])?;
            Ok(())
        })
    }

    /// Puts a whole note back. What holds a thread or message decides whose it is. A Mind that is gone becomes the
    /// builtin one, and a folder that is gone none.
    pub(crate) fn put_note(&self, b: &NoteBundle) -> Result<NoteMeta> {
        let id = b.note.meta.id.as_str();
        self.durably(|tx| {
            let n = &b.note;
            let doc_json = n.doc.to_string();
            let links = doc::linked_note_ids(&n.doc);
            tx.prepare_cached(
                "INSERT INTO notes(id,title,doc,plain,folder_id,riddler_id,mode,voice_on,web_on,brief,created_at,updated_at)
                 VALUES (?1,?2,?3,?4,(SELECT id FROM folders WHERE id=?5),
                   COALESCE((SELECT id FROM riddlers WHERE id=?6),?7),?8,?9,?10,?11,?12,?13)",
            )?
            .execute(params![
                id, n.meta.title, doc_json, b.plain, n.meta.folder_id, n.riddler_id, BUILTIN_RIDDLER_ID,
                n.mode.as_str(), n.voice_on, n.web_on, n.brief, n.created_at, n.meta.updated_at
            ])?;
            if !links.is_empty() {
                insert_note_links(tx, id, &links)?;
            }
            put_revisions(tx, id, &b.revisions)?;
            for t in &b.threads {
                tx.prepare_cached(
                    "INSERT INTO threads(id,note_id,kind,quote,status,pinned,created_at,context) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                )?
                .execute(params![t.id, id, t.kind.as_str(), t.quote, t.status.as_str(), t.pinned, t.created_at, t.context])?;
                for m in &t.messages {
                    put_message(tx, id, Some(&t.id), m)?;
                }
            }
            for m in &b.chat {
                put_message(tx, id, None, m)?;
            }
            if b.summary != ChatSummary::default() {
                write_summary(tx, id, &b.summary)?;
            }
            read_note_meta(tx, id)?.ok_or_else(|| anyhow!("note not found: {id}"))
        })
    }
}
