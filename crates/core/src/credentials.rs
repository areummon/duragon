//! Local `0600` API key storage (`credentials.json`) with environment-variable fallback.
//! Raw keys stay in Rust; the frontend only receives masked status snapshots.
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use crate::ai::search::resolve_search;
use crate::consent::{asks, Asks};
use crate::db::Db;
use crate::model::{
    ProviderConfig, ProviderCredentialStatus, SearchEngine, SearchEngineCredentialStatus, SearchStatus, Settings,
};
use crate::private;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileData {
    keys: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
    #[cfg(unix)]
    unix: (u64, u32, i64, i64),
}

fn file_stamp(meta: &std::fs::Metadata) -> FileStamp {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    FileStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
        #[cfg(unix)]
        unix: (meta.ino(), meta.mode(), meta.ctime(), meta.ctime_nsec()),
    }
}

#[derive(Clone)]
pub struct CredentialsStore {
    path: PathBuf,
    cache: Arc<Mutex<Option<(FileStamp, FileData)>>>,
}

impl CredentialsStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path, cache: Arc::new(Mutex::new(None)) }
    }

    /// Only a missing file holds no keys. The parser's own message is left out, because it can quote a key.
    fn read_file(&self, cache: &mut Option<(FileStamp, FileData)>) -> Result<FileData> {
        let unreadable = |why: String| anyhow!("The saved API keys in {} can't be read: {why}", self.path.display());
        let meta = match std::fs::metadata(&self.path) {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                *cache = None;
                return Ok(FileData::default());
            }
            Err(e) => {
                *cache = None;
                return Err(unreadable(e.to_string()));
            }
        };
        let stamp = file_stamp(&meta);
        if let Some((cached_stamp, cached_data)) = cache.as_ref() {
            if *cached_stamp == stamp {
                return Ok(cached_data.clone());
            }
        }
        let raw = match std::fs::read(&self.path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                *cache = None;
                return Ok(FileData::default());
            }
            Err(e) => {
                *cache = None;
                return Err(unreadable(e.to_string()));
            }
        };
        private::file(&self.path);
        let data: FileData = serde_json::from_slice(&raw).map_err(|_| {
            *cache = None;
            unreadable("the file is damaged. Repair it, or delete it and add the keys again.".into())
        })?;
        if let Ok(after) = std::fs::metadata(&self.path) {
            *cache = Some((file_stamp(&after), data.clone()));
        } else {
            *cache = None;
        }
        Ok(data)
    }

    fn write_file(&self, cache: &mut Option<(FileStamp, FileData)>, data: &FileData) -> Result<()> {
        *cache = None;
        if let Some(parent) = self.path.parent() {
            private::dir(parent)?;
        }
        let json = serde_json::to_string_pretty(data)?;
        let tmp = self.path.with_extension("json.tmp");
        {
            let mut f = private::options().create(true).truncate(true).open(&tmp)?;
            f.write_all(json.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, &self.path)?;
        private::file(&self.path);
        if let Ok(meta) = std::fs::metadata(&self.path) {
            *cache = Some((file_stamp(&meta), data.clone()));
        }
        Ok(())
    }

    /// Resolves an API key: stored key in `credentials.json` first, then `env_var` fallback.
    /// An unreadable file may hold a key that outranks the environment's, so it is an error.
    pub fn resolve(&self, provider_id: &str, env_var: Option<&str>) -> Result<Option<String>> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let data = self.read_file(&mut cache)?;
        if let Some(k) = data.keys.get(provider_id).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            return Ok(Some(k.to_string()));
        }
        Ok(env_var.and_then(env_key))
    }

    /// The key a call to `provider` carries. A server the writer runs works without one, so a damaged file can't stop it.
    pub fn resolve_for(&self, provider: &ProviderConfig) -> Result<Option<String>> {
        let key = || self.resolve(&provider.id, provider.env_var.as_deref());
        if provider.kind.is_local_server() {
            Ok(key().unwrap_or_default())
        } else if provider.kind.needs_key() {
            key()
        } else {
            Ok(None)
        }
    }

    /// Stores or clears a key for `provider_id`.
    pub fn set_key(&self, provider_id: &str, key: &str) -> Result<()> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let mut data = self.read_file(&mut cache)?;
        let trimmed = key.trim();
        if trimmed.is_empty() {
            data.keys.remove(provider_id);
        } else {
            data.keys.insert(provider_id.to_string(), trimmed.to_string());
        }
        self.write_file(&mut cache, &data)
    }

    pub fn delete_key(&self, provider_id: &str) -> Result<()> {
        self.set_key(provider_id, "")
    }

    pub fn forget(&self, provider_ids: &[String]) -> Result<()> {
        if provider_ids.is_empty() {
            return Ok(());
        }
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let mut data = self.read_file(&mut cache)?;
        let before = data.keys.len();
        data.keys.retain(|id, _| !provider_ids.contains(id));
        if data.keys.len() == before {
            return Ok(());
        }
        self.write_file(&mut cache, &data)
    }

    pub fn status_for(&self, provider: &ProviderConfig) -> ProviderCredentialStatus {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let data = self.read_file(&mut cache).map_err(|e| format!("{e:#}"));
        status_from_data(&data, provider)
    }

    pub fn statuses(&self, providers: &[ProviderConfig]) -> Vec<ProviderCredentialStatus> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let data = self.read_file(&mut cache).map_err(|e| format!("{e:#}"));
        providers.iter().map(|p| status_from_data(&data, p)).collect()
    }

    pub fn resolve_search_key(&self, engine: SearchEngine) -> Result<Option<String>> {
        self.resolve(&engine.credential_key(), Some(engine.env_var()))
    }

    /// Resolves all search engine keys under one lock and one `credentials.json` read.
    pub fn resolve_search_keys(&self) -> Result<Vec<(SearchEngine, Option<String>)>> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let data = self.read_file(&mut cache)?;
        Ok(search_keys_from_data(&data))
    }

    pub fn search_statuses(&self) -> Vec<SearchEngineCredentialStatus> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let data = self.read_file(&mut cache).map_err(|e| format!("{e:#}"));
        SearchEngine::ALL
            .into_iter()
            .map(|engine| search_status_from_data(&data, engine))
            .collect()
    }

    fn search_statuses_and_keys(
        &self,
    ) -> (Vec<SearchEngineCredentialStatus>, Vec<(SearchEngine, Option<String>)>) {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let data = self.read_file(&mut cache).map_err(|e| format!("{e:#}"));
        let engines = SearchEngine::ALL
            .into_iter()
            .map(|engine| search_status_from_data(&data, engine))
            .collect();
        let keys = match &data {
            Ok(file) => search_keys_from_data(file),
            Err(_) => SearchEngine::ALL.into_iter().map(|eng| (eng, None)).collect(),
        };
        (engines, keys)
    }

    pub fn set_search_key(&self, engine: SearchEngine, key: &str) -> Result<()> {
        let valid = validate_search_key(engine, key)?;
        self.set_key(&engine.credential_key(), &valid)
    }

    pub fn delete_search_key(&self, engine: SearchEngine) -> Result<()> {
        self.delete_key(&engine.credential_key())
    }
}

pub fn validate_base_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Address cannot be empty".into());
    }
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|_| "Address must be http(s) with no credentials, query, or fragment".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Address must use http or https".into());
    }
    if parsed.host_str().is_none() {
        return Err("Address must include a host".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Address must not contain embedded credentials".into());
    }
    if parsed.query().is_some() {
        return Err("Address must not contain a query string".into());
    }
    if parsed.fragment().is_some() {
        return Err("Address must not contain a fragment".into());
    }
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

pub fn validate_search_key(engine: SearchEngine, raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("{} API key cannot be empty", engine.label());
    }
    if trimmed.chars().any(char::is_whitespace) {
        bail!("{} API key must not contain whitespace", engine.label());
    }
    match engine {
        SearchEngine::Tavily => {
            if !trimmed.starts_with("tvly-") || trimmed.len() < 20 {
                bail!("Tavily API key must start with \"tvly-\" and be at least 20 characters");
            }
        }
        SearchEngine::Firecrawl => {
            if !trimmed.starts_with("fc-") || trimmed.len() < 20 {
                bail!("Firecrawl API key must start with \"fc-\" and be at least 20 characters");
            }
        }
        SearchEngine::Brave => {
            if trimmed.len() < 20 {
                bail!("Brave Search API key must be at least 20 characters");
            }
        }
        SearchEngine::Exa | SearchEngine::Ollama => {
            if trimmed.len() < 12 {
                bail!("{} API key must be at least 12 characters", engine.label());
            }
        }
    }
    Ok(trimmed.to_string())
}

pub(crate) fn env_key(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn search_keys_from_data(data: &FileData) -> Vec<(SearchEngine, Option<String>)> {
    SearchEngine::ALL
        .into_iter()
        .map(|eng| {
            let stored = data
                .keys
                .get(&eng.credential_key())
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(String::from);
            (eng, stored.or_else(|| env_key(eng.env_var())))
        })
        .collect()
}

pub fn search_status(db: &Db, store: &CredentialsStore) -> Result<SearchStatus> {
    let pinned = db.get_settings()?.web_search_engine;
    let (engines, keys) = store.search_statuses_and_keys();
    let res = resolve_search(pinned, &keys);
    Ok(SearchStatus {
        available: res.available,
        engine: res.engine,
        pinned,
        reason: res.reason,
        engines,
    })
}

pub fn set_search_key(
    db: &Db,
    store: &CredentialsStore,
    engine: SearchEngine,
    key: &str,
) -> Result<SearchStatus> {
    store.set_search_key(engine, key)?;
    search_status(db, store)
}

pub fn delete_search_key(
    db: &Db,
    store: &CredentialsStore,
    engine: SearchEngine,
) -> Result<SearchStatus> {
    store.delete_search_key(engine)?;
    search_status(db, store)
}

fn search_status_from_data(data: &Result<FileData, String>, engine: SearchEngine) -> SearchEngineCredentialStatus {
    let error = data.as_ref().err().cloned();
    let stored = data
        .as_ref()
        .ok()
        .and_then(|d| d.keys.get(&engine.credential_key()))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let has_env_key = error.is_none() && env_key(engine.env_var()).is_some();
    SearchEngineCredentialStatus {
        engine,
        label: engine.label().to_string(),
        env_var: engine.env_var().to_string(),
        docs_url: engine.docs_url().to_string(),
        has_stored_key: stored.is_some(),
        masked_key: stored.map(mask_key),
        has_env_key,
        error,
    }
}

/// Why a planned save did not happen.
#[derive(Debug)]
pub enum SaveError {
    NotAllowed,
    /// The saved settings changed since the writer was asked, so the answer no longer covers what would be saved.
    Changed,
    Failed(anyhow::Error),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotAllowed => f.write_str("The change was not allowed"),
            Self::Changed => f.write_str("The settings changed while they were being saved"),
            Self::Failed(e) => write!(f, "{e:#}"),
        }
    }
}

impl std::error::Error for SaveError {}

impl From<anyhow::Error> for SaveError {
    fn from(e: anyhow::Error) -> Self {
        Self::Failed(e)
    }
}

/// A settings save split at the consent question, so the UI can ask without blocking.
/// The asks are what the settings would newly let Duragon do: run a program, or send notes somewhere.
/// The page must not answer them: markup that got past the cleaning could otherwise start anything, or send the notes
/// and keys anywhere.
pub struct SavePlan {
    settings: Settings,
    asks: Asks,
}

/// Checks the settings and works out what the writer must allow. Saves nothing.
pub fn plan_save(db: &Db, settings: Settings) -> Result<SavePlan> {
    for provider in &settings.providers {
        if provider.kind.needs_key() || provider.kind.is_local_server() {
            if let Some(url) = provider.base_url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
                if let Err(reason) = validate_base_url(url) {
                    bail!("{}: {reason}", provider.name);
                }
            }
        }
    }
    let asks = asks(db.stored_settings()?.as_ref(), &settings);
    Ok(SavePlan { settings, asks })
}

impl SavePlan {
    pub fn asks(&self) -> &Asks {
        &self.asks
    }

    /// Saves after forgetting the keys of the providers the settings remove. Saved settings that can't be parsed
    /// remove none, because their providers are unknown. Refuses when the answer was no, and when the settings now
    /// ask for something the writer was not asked about. Asking for less than before is fine.
    pub fn commit(self, db: &Db, store: &CredentialsStore, allowed: bool) -> Result<(), SaveError> {
        if !self.asks.is_empty() && !allowed {
            return Err(SaveError::NotAllowed);
        }
        let stored = db.stored_settings()?;
        let now = asks(stored.as_ref(), &self.settings);
        let covered = |now: &[String], asked: &[String]| now.iter().all(|a| asked.contains(a));
        if !covered(&now.programs, &self.asks.programs) || !covered(&now.addresses, &self.asks.addresses) {
            return Err(SaveError::Changed);
        }
        let kept = self.settings.resolved_providers();
        let stored_providers = stored.as_ref().map(|s| s.resolved_providers()).unwrap_or_default();
        let removed: Vec<String> =
            stored_providers.into_iter().map(|p| p.id).filter(|id| kept.iter().all(|p| p.id != *id)).collect();
        store
            .forget(&removed)
            .context("The settings were not saved, because a removed provider's API key could not be deleted")?;
        db.save_settings(&self.settings)?;
        Ok(())
    }
}

pub(crate) fn known_provider(db: &Db, id: &str) -> Result<ProviderConfig> {
    let providers = db.get_settings()?.resolved_providers();
    providers.into_iter().find(|p| p.id == id).with_context(|| format!("there is no provider \"{id}\""))
}

pub fn set_provider_key(
    db: &Db,
    store: &CredentialsStore,
    provider_id: &str,
    key: &str,
) -> Result<ProviderCredentialStatus> {
    let provider = known_provider(db, provider_id)?;
    store.set_key(provider_id, key)?;
    Ok(store.status_for(&provider))
}

pub fn delete_provider_key(db: &Db, store: &CredentialsStore, provider_id: &str) -> Result<ProviderCredentialStatus> {
    let provider = known_provider(db, provider_id)?;
    store.delete_key(provider_id)?;
    Ok(store.status_for(&provider))
}

fn status_from_data(data: &Result<FileData, String>, provider: &ProviderConfig) -> ProviderCredentialStatus {
    let error = data.as_ref().err().filter(|_| provider.kind.needs_key()).cloned();
    let stored = data
        .as_ref()
        .ok()
        .and_then(|d| d.keys.get(&provider.id))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let has_env_key = error.is_none() && provider.env_var.as_deref().and_then(env_key).is_some();
    ProviderCredentialStatus {
        provider_id: provider.id.clone(),
        has_stored_key: stored.is_some(),
        masked_key: stored.map(mask_key),
        env_var: provider.env_var.clone(),
        has_env_key,
        error,
    }
}

pub fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() <= 8 {
        return "••••".into();
    }
    let prefix: String = chars.iter().take(4).collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}…{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::default_providers;

    #[test]
    fn round_trip_and_mask() {
        let dir = tempfile::tempdir().unwrap();
        let store = CredentialsStore::new(dir.path().join("credentials.json"));
        let openai = default_providers().into_iter().find(|p| p.id == "openai").unwrap();

        assert_eq!(store.resolve("openai", None).unwrap(), None);
        store.set_key("openai", "sk-proj-1234567890abcdef").unwrap();
        assert_eq!(store.resolve("openai", None).unwrap().as_deref(), Some("sk-proj-1234567890abcdef"));

        let st = store.status_for(&openai);
        assert!(st.has_stored_key);
        assert_eq!(st.masked_key.as_deref(), Some("sk-p…cdef"));

        store.delete_key("openai").unwrap();
        assert_eq!(store.resolve("openai", None).unwrap(), None);
        assert!(!store.status_for(&openai).has_stored_key);
    }
}
