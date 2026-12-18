//! SQLite storage. `Db` is a cheap clone around one shared connection.
mod bundle;
mod misc;
mod notes;
mod revisions;
mod threads;

pub(crate) use bundle::NoteBundle;
pub use notes::ExportNote;
pub use threads::NewMessage;

use anyhow::Result;
use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::doc;
use crate::model::{Settings, BUILTIN_RIDDLER_ID};
use crate::private;

const MIGRATIONS: &[&str] = &[r#"
CREATE TABLE notes(
  id TEXT PRIMARY KEY, title TEXT NOT NULL, doc TEXT NOT NULL, plain TEXT NOT NULL,
  folder_id TEXT, riddler_id TEXT NOT NULL, mode TEXT NOT NULL,
  voice_on INTEGER NOT NULL, web_on INTEGER NOT NULL, brief TEXT NOT NULL,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
);
CREATE VIRTUAL TABLE notes_fts USING fts5(title, plain, content='notes', content_rowid='rowid');
CREATE TRIGGER notes_ai AFTER INSERT ON notes BEGIN
  INSERT INTO notes_fts(rowid, title, plain) VALUES (new.rowid, new.title, new.plain);
END;
CREATE TRIGGER notes_ad AFTER DELETE ON notes BEGIN
  INSERT INTO notes_fts(notes_fts, rowid, title, plain) VALUES ('delete', old.rowid, old.title, old.plain);
END;
CREATE TRIGGER notes_au AFTER UPDATE ON notes BEGIN
  INSERT INTO notes_fts(notes_fts, rowid, title, plain) VALUES ('delete', old.rowid, old.title, old.plain);
  INSERT INTO notes_fts(rowid, title, plain) VALUES (new.rowid, new.title, new.plain);
END;
CREATE TABLE folders(id TEXT PRIMARY KEY, name TEXT NOT NULL, created_at INTEGER NOT NULL);
CREATE TABLE threads(
  id TEXT PRIMARY KEY, note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
  kind TEXT NOT NULL, quote TEXT NOT NULL, status TEXT NOT NULL, pinned INTEGER NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE INDEX threads_note ON threads(note_id);
CREATE TABLE messages(
  id TEXT PRIMARY KEY, note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
  thread_id TEXT REFERENCES threads(id) ON DELETE CASCADE, author TEXT NOT NULL,
  text TEXT NOT NULL, drawing TEXT NOT NULL, svg TEXT, created_at INTEGER NOT NULL
);
CREATE INDEX messages_note ON messages(note_id);
CREATE INDEX messages_thread ON messages(thread_id);
CREATE TABLE riddlers(
  id TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT NOT NULL, how_it_thinks TEXT NOT NULL,
  tone TEXT NOT NULL, frequency TEXT NOT NULL, builtin INTEGER NOT NULL
);
CREATE TABLE kv(key TEXT PRIMARY KEY, value TEXT NOT NULL);
"#,
r#"ALTER TABLE messages ADD COLUMN sources TEXT NOT NULL DEFAULT '[]';"#,
// Sketches moved to Opus, which recreates Riddled's drawings more faithfully; a stored Sonnet default follows once.
r#"UPDATE kv SET value = json_set(value, '$.drawModel', 'opus')
   WHERE key = 'settings' AND json_extract(value, '$.drawModel') = 'sonnet';"#,
r#"ALTER TABLE folders ADD COLUMN parent_id TEXT;"#,
r#"ALTER TABLE messages ADD COLUMN symbols TEXT NOT NULL DEFAULT '[]';"#,
r#"ALTER TABLE messages ADD COLUMN trimmed INTEGER NOT NULL DEFAULT 0;"#,
r#"CREATE TABLE IF NOT EXISTS chat_summaries(
  note_id TEXT PRIMARY KEY REFERENCES notes(id) ON DELETE CASCADE,
  chat_summary TEXT NOT NULL DEFAULT '', chat_summarized_through TEXT
);"#,
r#"CREATE INDEX IF NOT EXISTS threads_note_status ON threads(note_id, status);
DROP TRIGGER IF EXISTS notes_au;
CREATE TRIGGER notes_au AFTER UPDATE OF title, plain ON notes BEGIN
  INSERT INTO notes_fts(notes_fts, rowid, title, plain) VALUES ('delete', old.rowid, old.title, old.plain);
  INSERT INTO notes_fts(rowid, title, plain) VALUES (new.rowid, new.title, new.plain);
END;"#,
r#"CREATE TABLE IF NOT EXISTS note_revisions(
  id TEXT PRIMARY KEY,
  note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
  title TEXT NOT NULL,
  doc_json TEXT NOT NULL,
  plain TEXT NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_note_revisions_note ON note_revisions(note_id, created_at DESC);"#,
r#"CREATE TABLE IF NOT EXISTS note_links(
  from_note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
  to_note_id TEXT NOT NULL,
  PRIMARY KEY (from_note_id, to_note_id)
);
CREATE INDEX IF NOT EXISTS idx_note_links_to ON note_links(to_note_id);"#,
r#"DROP TRIGGER IF EXISTS notes_au;
CREATE TRIGGER notes_au AFTER UPDATE OF title, plain ON notes
WHEN old.title IS NOT new.title OR old.plain IS NOT new.plain BEGIN
  INSERT INTO notes_fts(notes_fts, rowid, title, plain) VALUES ('delete', old.rowid, old.title, old.plain);
  INSERT INTO notes_fts(rowid, title, plain) VALUES (new.rowid, new.title, new.plain);
END;
CREATE INDEX IF NOT EXISTS idx_notes_meta ON notes(updated_at DESC, id, title, folder_id);
CREATE INDEX IF NOT EXISTS idx_messages_chat ON messages(note_id, created_at) WHERE thread_id IS NULL;
CREATE INDEX IF NOT EXISTS idx_messages_note_threads ON messages(note_id, created_at) WHERE thread_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_messages_thread_order ON messages(thread_id, created_at);
CREATE INDEX IF NOT EXISTS idx_threads_note_created ON threads(note_id, created_at);
DROP INDEX IF EXISTS threads_note;"#,
r#"ALTER TABLE threads ADD COLUMN context TEXT NOT NULL DEFAULT '';"#];

const NOTE_LINKS_MIGRATION_INDEX: usize = 9;

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    pub(super) settings_cache: Arc<Mutex<Option<(i64, Settings)>>>,
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // SQLite gives the log beside it the same mode, so the database is private before SQLite opens it. One that
        // exists is never opened here: closing it again would drop the locks of a connection already on it.
        match private::options().create_new(true).open(path) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e.into()),
            _ => {}
        }
        for suffix in ["", "-wal", "-shm"] {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            private::file(Path::new(&name));
        }
        Self::init(Connection::open(path)?)
    }

    /// For a second process that only reads, such as the notes search server: no migrations, no seeding, no writes.
    pub fn open_read_only(path: &Path) -> Result<Self> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        let _ = conn.busy_timeout(std::time::Duration::from_secs(5));
        let _ = conn.pragma_update(None, "cache_size", -2000);
        let _ = conn.pragma_update(None, "mmap_size", 0);
        Ok(Self { conn: Arc::new(Mutex::new(conn)), settings_cache: Arc::new(Mutex::new(None)) })
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // Each save waits for the disk, so a power cut loses no words.
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        conn.pragma_update(None, "cache_size", -2000)?;
        conn.pragma_update(None, "mmap_size", 0)?;
        let db = Self { conn: Arc::new(Mutex::new(conn)), settings_cache: Arc::new(Mutex::new(None)) };
        db.migrate()?;
        db.seed()?;
        Ok(db)
    }

    pub(crate) fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn migrate(&self) -> Result<()> {
        let mut conn = self.conn();
        let version: usize = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            if i == NOTE_LINKS_MIGRATION_INDEX {
                notes::backfill_note_links(&tx)?;
            }
            tx.pragma_update(None, "user_version", i + 1)?;
            tx.commit()?;
        }
        Ok(())
    }

    fn seed(&self) -> Result<()> {
        {
            let conn = self.conn();
            // The builtin Mind can't be edited, so the code owns its row and rewrites it on every start.
            conn.execute(
                "INSERT INTO riddlers(id,name,description,how_it_thinks,tone,frequency,builtin)
                 VALUES (?1,'Duragon',?2,?3,'plain','matters',1)
                 ON CONFLICT(id) DO UPDATE SET name=excluded.name, description=excluded.description,
                   how_it_thinks=excluded.how_it_thinks, tone=excluded.tone, frequency=excluded.frequency, builtin=1",
                [
                    BUILTIN_RIDDLER_ID,
                    "Thinks alongside you, and speaks up when it has something worth saying.",
                    "Read along like a curious, careful friend. Ask about what is unclear, unsupported, or worth a second look. Stay quiet when nothing is.",
                ],
            )?;
            let seeded: bool = conn
                .query_row("SELECT 1 FROM kv WHERE key='seeded'", [], |_| Ok(true))
                .unwrap_or(false);
            if seeded {
                return Ok(());
            }
            conn.execute("INSERT INTO kv(key,value) VALUES('seeded','1')", [])?;
            let notes: i64 = conn.query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))?;
            if notes > 0 {
                return Ok(());
            }
        }
        self.create_note_with_doc(
            "Welcome to Duragon",
            doc::doc(vec![
                doc::title("Welcome to Duragon"),
                doc::paragraph("Duragon is a quiet notebook. You write, and Claude reads along. When something is worth a second look, it speaks up in the margin instead of interrupting."),
                doc::paragraph("Want it quieter? Set the note to \"When you ask\" in the row above its title, and it will stay silent until you call on it."),
                doc::paragraph("To ask it something, write \"Duragon, ...\" on a line of its own. Ask it to draw, and it will sketch a diagram right there."),
                doc::paragraph("Photosynthesis happens in the mitochondria."),
            ]),
        )?;
        Ok(())
    }
}
