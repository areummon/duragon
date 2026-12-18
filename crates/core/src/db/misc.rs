use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};

use super::{new_id, now_ms, Db};
use crate::model::*;

fn riddler_row(r: &Row) -> rusqlite::Result<Riddler> {
    let tone = r.get_ref(4)?.as_str()?;
    let freq = r.get_ref(5)?.as_str()?;
    Ok(Riddler {
        id: r.get(0)?,
        name: r.get(1)?,
        description: r.get(2)?,
        how_it_thinks: r.get(3)?,
        tone: Tone::parse(tone).unwrap_or(Tone::Plain),
        frequency: Frequency::parse(freq).unwrap_or(Frequency::Matters),
        builtin: r.get(6)?,
    })
}

macro_rules! riddler_cols {
    () => {
        "id,name,description,how_it_thinks,tone,frequency,builtin"
    };
}

const SELECT_RIDDLERS: &str = concat!(
    "SELECT ",
    riddler_cols!(),
    " FROM riddlers ORDER BY builtin DESC, name COLLATE NOCASE, rowid"
);
const SELECT_RIDDLER_BY_ID: &str = concat!("SELECT ", riddler_cols!(), " FROM riddlers WHERE id=?1");

fn read_stored_settings(conn: &Connection) -> Result<Option<Settings>> {
    let raw: Option<String> = conn
        .prepare_cached("SELECT value FROM kv WHERE key='settings'")?
        .query_row([], |r| r.get(0))
        .optional()?;
    Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
}

impl Db {
    pub fn list_folders(&self) -> Result<Vec<Folder>> {
        let conn = self.conn();
        let mut st = conn.prepare_cached("SELECT id,name,parent_id,created_at FROM folders ORDER BY name COLLATE NOCASE, rowid")?;
        let rows = st
            .query_map([], |r| Ok(Folder { id: r.get(0)?, name: r.get(1)?, parent_id: r.get(2)?, created_at: r.get(3)? }))?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub fn create_folder(&self, name: &str) -> Result<Folder> {
        let f = Folder { id: new_id(), name: name.trim().to_string(), parent_id: None, created_at: now_ms() };
        self.conn()
            .prepare_cached("INSERT INTO folders(id,name,created_at) VALUES (?1,?2,?3)")?
            .execute(params![f.id, f.name, f.created_at])?;
        Ok(f)
    }

    pub fn rename_folder(&self, id: &str, name: &str) -> Result<()> {
        self.conn()
            .prepare_cached("UPDATE folders SET name=?2 WHERE id=?1")?
            .execute(params![id, name.trim()])?;
        Ok(())
    }

    /// `None` moves the folder to the top level. Walking up from the new parent refuses a cycle.
    pub fn move_folder(&self, id: &str, parent_id: Option<&str>) -> Result<()> {
        let conn = self.conn();
        let mut at = parent_id.map(str::to_owned);
        while let Some(p) = at {
            if p == id {
                return Err(anyhow!("a folder can't go inside itself"));
            }
            let up: Option<Option<String>> = conn
                .prepare_cached("SELECT parent_id FROM folders WHERE id=?1")?
                .query_row([&p], |r| r.get(0))
                .optional()?;
            at = up.ok_or_else(|| anyhow!("no folder {p}"))?;
        }
        conn.prepare_cached("UPDATE folders SET parent_id=?2 WHERE id=?1")?
            .execute(params![id, parent_id])?;
        Ok(())
    }

    /// Notes and folders inside move up to the deleted folder's parent.
    pub fn delete_folder(&self, id: &str) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let parent: Option<String> = tx
            .prepare_cached("SELECT parent_id FROM folders WHERE id=?1")?
            .query_row([id], |r| r.get(0))
            .optional()?
            .flatten();
        tx.prepare_cached("UPDATE notes SET folder_id=?2 WHERE folder_id=?1")?
            .execute(params![id, parent])?;
        tx.prepare_cached("UPDATE folders SET parent_id=?2 WHERE parent_id=?1")?
            .execute(params![id, parent])?;
        tx.prepare_cached("DELETE FROM folders WHERE id=?1")?.execute([id])?;
        tx.commit()?;
        Ok(())
    }

    /// The saved settings, or `None` when there are none or they can't be parsed.
    pub(crate) fn stored_settings(&self) -> Result<Option<Settings>> {
        read_stored_settings(&self.conn())
    }

    pub fn get_settings(&self) -> Result<Settings> {
        let conn = self.conn();
        let dv: i64 = conn.pragma_query_value(None, "data_version", |r| r.get(0))?;
        {
            let cache = self.settings_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((cached_dv, ref cached)) = *cache {
                if cached_dv == dv {
                    return Ok(cached.clone());
                }
            }
        }
        let mut settings = read_stored_settings(&conn)?.unwrap_or_default();
        settings.providers = settings.resolved_providers();
        *self.settings_cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((dv, settings.clone()));
        Ok(settings)
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        let conn = self.conn();
        conn.prepare_cached(
            "INSERT INTO kv(key,value) VALUES('settings',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        )?
        .execute([serde_json::to_string(settings)?])?;
        let dv: i64 = conn.pragma_query_value(None, "data_version", |r| r.get(0))?;
        let mut resolved = settings.clone();
        resolved.providers = resolved.resolved_providers();
        *self.settings_cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((dv, resolved));
        Ok(())
    }

    pub fn get_local_whisper(&self) -> Result<LocalWhisperConfig> {
        let raw: Option<String> = self
            .conn()
            .prepare_cached("SELECT value FROM kv WHERE key='local_whisper'")?
            .query_row([], |r| r.get(0))
            .optional()?;
        Ok(raw.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
    }

    pub fn save_local_whisper(&self, config: &LocalWhisperConfig) -> Result<()> {
        self.conn()
            .prepare_cached(
                "INSERT INTO kv(key,value) VALUES('local_whisper',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            )?
            .execute([serde_json::to_string(config)?])?;
        Ok(())
    }

    pub fn list_riddlers(&self) -> Result<Vec<Riddler>> {
        let conn = self.conn();
        let mut st = conn.prepare_cached(SELECT_RIDDLERS)?;
        let rows = st.query_map([], riddler_row)?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    pub fn get_riddler(&self, id: &str) -> Result<Riddler> {
        self.conn()
            .prepare_cached(SELECT_RIDDLER_BY_ID)?
            .query_row([id], riddler_row)
            .optional()?
            .ok_or_else(|| anyhow!("riddler not found: {id}"))
    }

    /// Inserts or updates a custom Riddler. The builtin one is read-only.
    pub fn save_riddler(&self, r: &Riddler) -> Result<Riddler> {
        let id = if r.id.is_empty() { new_id() } else { r.id.clone() };
        let conn = self.conn();
        if let Some(existing) = conn.prepare_cached(SELECT_RIDDLER_BY_ID)?.query_row([&id], riddler_row).optional()? {
            if existing.builtin {
                return Err(anyhow!("the builtin Riddler cannot be edited"));
            }
        }
        conn.prepare_cached(
            "INSERT INTO riddlers(id,name,description,how_it_thinks,tone,frequency,builtin) VALUES (?1,?2,?3,?4,?5,?6,0)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, description=excluded.description,
               how_it_thinks=excluded.how_it_thinks, tone=excluded.tone, frequency=excluded.frequency",
        )?
        .execute(params![id, r.name, r.description, r.how_it_thinks, r.tone.as_str(), r.frequency.as_str()])?;
        Ok(Riddler {
            id,
            name: r.name.clone(),
            description: r.description.clone(),
            how_it_thinks: r.how_it_thinks.clone(),
            tone: r.tone,
            frequency: r.frequency,
            builtin: false,
        })
    }

    /// Notes using the deleted Riddler fall back to the builtin one.
    pub fn delete_riddler(&self, id: &str) -> Result<()> {
        let conn = self.conn();
        conn.prepare_cached(
            "UPDATE notes SET riddler_id=?2 WHERE riddler_id=?1 AND ?1 IN (SELECT id FROM riddlers WHERE builtin=0)",
        )?
        .execute(params![id, BUILTIN_RIDDLER_ID])?;
        conn.prepare_cached("DELETE FROM riddlers WHERE id=?1 AND builtin=0")?
            .execute([id])?;
        Ok(())
    }
}
