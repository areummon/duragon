use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};

use super::{new_id, now_ms, Db};
use crate::doc;
use crate::model::*;

/// A message to store. `thread_id = None` stores a chat-panel message.
pub struct NewMessage<'a> {
    pub note_id: &'a str,
    pub thread_id: Option<&'a str>,
    pub author: Author,
    pub text: &'a str,
    pub drawing: DrawingState,
    pub sources: &'a [Source],
    pub symbols: &'a [Symbol],
    /// The note was cut to fit the call that wrote the message.
    pub trimmed: bool,
}

macro_rules! msg_cols {
    () => {
        "id, note_id, thread_id, author, text, drawing, svg, sources, symbols, trimmed, created_at"
    };
}

const SELECT_NOTE_THREAD_MSGS: &str = concat!(
    "SELECT ",
    msg_cols!(),
    " FROM messages WHERE note_id=?1 AND thread_id IS NOT NULL ORDER BY created_at, rowid"
);
const SELECT_OPEN_THREAD_MSGS: &str = "SELECT m.id, m.note_id, m.thread_id, m.author, m.text, m.drawing, m.svg, m.sources, m.symbols, m.trimmed, m.created_at
     FROM messages m
     JOIN threads t ON t.id = m.thread_id
     WHERE m.note_id=?1 AND m.thread_id IS NOT NULL AND t.status='open'
     ORDER BY m.created_at, m.rowid";
const SELECT_CHAT_MSGS: &str = concat!(
    "SELECT ",
    msg_cols!(),
    " FROM messages WHERE note_id=?1 AND thread_id IS NULL ORDER BY created_at, rowid"
);
const SELECT_THREAD_MSGS: &str = concat!(
    "SELECT ",
    msg_cols!(),
    " FROM messages WHERE thread_id=?1 ORDER BY created_at, rowid"
);
const SELECT_MSG_BY_ID: &str = concat!("SELECT ", msg_cols!(), " FROM messages WHERE id=?1");

fn msg_row(r: &Row) -> rusqlite::Result<Message> {
    let author = r.get_ref(3)?.as_str()?;
    let drawing = r.get_ref(5)?.as_str()?;
    let sources_s = r.get_ref(7)?.as_str()?;
    let symbols_s = r.get_ref(8)?.as_str()?;
    let sources = if sources_s == "[]" { Vec::new() } else { serde_json::from_str(sources_s).unwrap_or_default() };
    let symbols = if symbols_s == "[]" { Vec::new() } else { serde_json::from_str(symbols_s).unwrap_or_default() };
    Ok(Message {
        id: r.get(0)?,
        note_id: r.get(1)?,
        thread_id: r.get(2)?,
        author: Author::parse(author).unwrap_or(Author::Riddled),
        text: r.get(4)?,
        drawing: DrawingState::parse(drawing).unwrap_or(DrawingState::None),
        svg: r.get(6)?,
        sources,
        symbols,
        trimmed: r.get(9)?,
        created_at: r.get(10)?,
    })
}

fn thread_row(r: &Row) -> rusqlite::Result<Thread> {
    let kind = r.get_ref(2)?.as_str()?;
    let status = r.get_ref(4)?.as_str()?;
    Ok(Thread {
        id: r.get(0)?,
        note_id: r.get(1)?,
        kind: ThreadKind::parse(kind).unwrap_or(ThreadKind::Question),
        quote: r.get(3)?,
        status: ThreadStatus::parse(status).unwrap_or(ThreadStatus::Open),
        pinned: r.get(5)?,
        created_at: r.get(6)?,
        context: r.get(7)?,
        messages: Vec::new(),
    })
}

pub(super) fn read_threads(conn: &Connection, note_id: &str) -> rusqlite::Result<Vec<Thread>> {
    let mut threads: Vec<Thread> = conn
        .prepare_cached(
            "SELECT id,note_id,kind,quote,status,pinned,created_at,context FROM threads
             WHERE note_id=?1 ORDER BY created_at, rowid",
        )?
        .query_map([note_id], thread_row)?
        .collect::<Result<_, _>>()?;
    if threads.is_empty() {
        return Ok(threads);
    }
    let index: std::collections::HashMap<String, usize> =
        threads.iter().enumerate().map(|(i, t)| (t.id.clone(), i)).collect();
    let mut st = conn.prepare_cached(SELECT_NOTE_THREAD_MSGS)?;
    for m in st.query_map([note_id], msg_row)? {
        let m = m?;
        if let Some(&i) = m.thread_id.as_deref().and_then(|id| index.get(id)) {
            threads[i].messages.push(m);
        }
    }
    Ok(threads)
}

fn read_open_threads(conn: &Connection, note_id: &str) -> rusqlite::Result<Vec<Thread>> {
    let mut threads: Vec<Thread> = conn
        .prepare_cached(
            "SELECT id,note_id,kind,quote,status,pinned,created_at,context FROM threads
             WHERE note_id=?1 AND status='open' ORDER BY created_at, rowid",
        )?
        .query_map([note_id], thread_row)?
        .collect::<Result<_, _>>()?;
    if threads.is_empty() {
        return Ok(threads);
    }
    let index: std::collections::HashMap<String, usize> =
        threads.iter().enumerate().map(|(i, t)| (t.id.clone(), i)).collect();
    let mut st = conn.prepare_cached(SELECT_OPEN_THREAD_MSGS)?;
    for m in st.query_map([note_id], msg_row)? {
        let m = m?;
        if let Some(&i) = m.thread_id.as_deref().and_then(|id| index.get(id)) {
            threads[i].messages.push(m);
        }
    }
    Ok(threads)
}

pub(super) fn read_chat(conn: &Connection, note_id: &str) -> rusqlite::Result<Vec<Message>> {
    conn.prepare_cached(SELECT_CHAT_MSGS)?
        .query_map([note_id], msg_row)?
        .collect()
}

pub(super) fn read_summary(conn: &Connection, note_id: &str) -> rusqlite::Result<ChatSummary> {
    conn.prepare_cached("SELECT chat_summary, chat_summarized_through FROM chat_summaries WHERE note_id=?1")?
        .query_row([note_id], |r| Ok(ChatSummary { text: r.get(0)?, through: r.get(1)? }))
        .optional()
        .map(Option::unwrap_or_default)
}

pub(super) fn write_summary(conn: &Connection, note_id: &str, s: &ChatSummary) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO chat_summaries(note_id, chat_summary, chat_summarized_through) VALUES (?1,?2,?3)
         ON CONFLICT(note_id) DO UPDATE SET chat_summary=excluded.chat_summary,
           chat_summarized_through=excluded.chat_summarized_through",
    )?
    .execute(params![note_id, s.text, s.through])?;
    Ok(())
}

impl Db {
    pub fn list_threads(&self, note_id: &str) -> Result<Vec<Thread>> {
        Ok(read_threads(&self.conn(), note_id)?)
    }

    pub fn list_open_threads(&self, note_id: &str) -> Result<Vec<Thread>> {
        Ok(read_open_threads(&self.conn(), note_id)?)
    }

    pub fn get_thread(&self, id: &str) -> Result<Thread> {
        let conn = self.conn();
        let mut t = conn
            .prepare_cached(
                "SELECT id,note_id,kind,quote,status,pinned,created_at,context FROM threads WHERE id=?1",
            )?
            .query_row([id], thread_row)
            .optional()?
            .ok_or_else(|| anyhow!("thread not found: {id}"))?;
        let mut st = conn.prepare_cached(SELECT_THREAD_MSGS)?;
        t.messages = st.query_map([id], msg_row)?.collect::<Result<_, _>>()?;
        Ok(t)
    }

    pub fn create_thread(&self, note_id: &str, kind: ThreadKind, quote: &str) -> Result<Thread> {
        self.create_thread_with_context(note_id, kind, quote, "")
    }

    pub fn create_thread_with_context(&self, note_id: &str, kind: ThreadKind, quote: &str, context: &str) -> Result<Thread> {
        let id = new_id();
        let created_at = now_ms();
        self.conn()
            .prepare_cached(
                "INSERT INTO threads(id,note_id,kind,quote,status,pinned,created_at,context) VALUES (?1,?2,?3,?4,'open',0,?5,?6)",
            )?
            .execute(params![id, note_id, kind.as_str(), quote, created_at, context])?;
        Ok(Thread {
            id,
            note_id: note_id.to_string(),
            kind,
            quote: quote.to_string(),
            context: context.to_string(),
            status: ThreadStatus::Open,
            pinned: false,
            created_at,
            messages: Vec::new(),
        })
    }

    /// `thread_id = None` stores a chat-panel message.
    pub fn add_message(
        &self,
        note_id: &str,
        thread_id: Option<&str>,
        author: Author,
        text: &str,
        drawing: DrawingState,
    ) -> Result<Message> {
        self.add_message_with(&NewMessage { note_id, thread_id, author, text, drawing, sources: &[], symbols: &[], trimmed: false })
    }

    pub fn add_message_with(&self, m: &NewMessage) -> Result<Message> {
        let id = new_id();
        let created_at = now_ms();
        let sources_json = if m.sources.is_empty() {
            std::borrow::Cow::Borrowed("[]")
        } else {
            std::borrow::Cow::Owned(serde_json::to_string(m.sources)?)
        };
        let symbols_json = if m.symbols.is_empty() {
            std::borrow::Cow::Borrowed("[]")
        } else {
            std::borrow::Cow::Owned(serde_json::to_string(m.symbols)?)
        };
        self.conn()
            .prepare_cached(
                "INSERT INTO messages(id,note_id,thread_id,author,text,drawing,svg,sources,symbols,trimmed,created_at) VALUES (?1,?2,?3,?4,?5,?6,NULL,?7,?8,?9,?10)",
            )?
            .execute(params![
                id,
                m.note_id,
                m.thread_id,
                m.author.as_str(),
                m.text,
                m.drawing.as_str(),
                sources_json.as_ref(),
                symbols_json.as_ref(),
                m.trimmed,
                created_at,
            ])?;
        Ok(Message {
            id,
            note_id: m.note_id.to_string(),
            thread_id: m.thread_id.map(str::to_owned),
            author: m.author,
            text: m.text.to_string(),
            drawing: m.drawing,
            svg: None,
            sources: m.sources.to_vec(),
            symbols: m.symbols.to_vec(),
            trimmed: m.trimmed,
            created_at,
        })
    }

    pub fn get_message(&self, id: &str) -> Result<Message> {
        self.conn()
            .prepare_cached(SELECT_MSG_BY_ID)?
            .query_row([id], msg_row)
            .optional()?
            .ok_or_else(|| anyhow!("message not found: {id}"))
    }

    pub fn set_message_drawing(&self, id: &str, state: DrawingState, svg: Option<&str>) -> Result<Message> {
        let conn = self.conn();
        conn.prepare_cached("UPDATE messages SET drawing=?2, svg=?3 WHERE id=?1")?
            .execute(params![id, state.as_str(), svg])?;
        let msg = conn
            .prepare_cached(SELECT_MSG_BY_ID)?
            .query_row([id], msg_row)
            .optional()?
            .ok_or_else(|| anyhow!("message not found: {id}"))?;
        Ok(msg)
    }

    pub fn list_chat(&self, note_id: &str) -> Result<Vec<Message>> {
        Ok(read_chat(&self.conn(), note_id)?)
    }

    pub fn get_chat_summary(&self, note_id: &str) -> Result<ChatSummary> {
        Ok(read_summary(&self.conn(), note_id)?)
    }

    /// Replaces the summary and its watermark together, only if they are still `expected` and the messages it
    /// covers still exist; false when they moved on or the chat was cleared while it ran.
    pub fn fold_chat_summary(&self, note_id: &str, expected: &ChatSummary, next: &ChatSummary) -> Result<bool> {
        let conn = self.conn();
        if read_summary(&conn, note_id)? != *expected {
            return Ok(false);
        }
        if let Some(through) = &next.through {
            let kept: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE id=?1)", [through], |r| r.get(0))?;
            if !kept {
                return Ok(false);
            }
        }
        write_summary(&conn, note_id, next)?;
        Ok(true)
    }

    /// Deletes the side chat and its summary; margin threads are untouched.
    pub fn clear_chat(&self, note_id: &str) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM messages WHERE note_id=?1 AND thread_id IS NULL", [note_id])?;
        tx.execute("DELETE FROM chat_summaries WHERE note_id=?1", [note_id])?;
        tx.commit()?;
        Ok(())
    }

    /// The writer's own edit of the summary they last saw, `base`: the text changes, the watermark stays. False when
    /// the summary moved on since, so a stale draft never overwrites a fold.
    pub fn edit_chat_summary(&self, note_id: &str, base: &str, text: &str) -> Result<bool> {
        let conn = self.conn();
        let prev = read_summary(&conn, note_id)?;
        if prev.text != base {
            return Ok(false);
        }
        let text = text.chars().take(SUMMARY_MAX_CHARS).collect();
        write_summary(&conn, note_id, &ChatSummary { text, through: prev.through })?;
        Ok(true)
    }

    pub fn set_thread_status(&self, id: &str, status: ThreadStatus) -> Result<()> {
        self.conn()
            .execute("UPDATE threads SET status=?2 WHERE id=?1", params![id, status.as_str()])?;
        Ok(())
    }

    pub fn set_thread_pinned(&self, id: &str, pinned: bool) -> Result<()> {
        self.conn()
            .execute("UPDATE threads SET pinned=?2 WHERE id=?1", params![id, pinned])?;
        Ok(())
    }

    pub fn set_thread_kind(&self, id: &str, kind: ThreadKind) -> Result<()> {
        self.conn()
            .execute("UPDATE threads SET kind=?2 WHERE id=?1", params![id, kind.as_str()])?;
        Ok(())
    }

    /// "Make a note": the quote as a blockquote, then each message prefixed by its author.
    pub fn thread_to_note(&self, id: &str) -> Result<Note> {
        let thread = self.get_thread(id)?;
        let note = self.get_note(&thread.note_id)?;
        let riddler_name = self
            .get_riddler(&note.riddler_id)
            .map(|r| r.name)
            .unwrap_or_else(|_| "Duragon".into());
        let title: String = thread.quote.trim().chars().take(60).collect();
        let mut blocks = vec![doc::title(&title), doc::blockquote(&thread.quote)];
        for m in &thread.messages {
            let who = match m.author {
                Author::You => "You",
                Author::Riddled => riddler_name.as_str(),
            };
            blocks.push(doc::paragraph(&format!("{who}: {}", m.text)));
        }
        self.create_note_with_doc(&title, doc::doc(blocks))
    }
}
