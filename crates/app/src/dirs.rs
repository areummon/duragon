//! Where the data lives: `<data>/dev.duragon.app`, where earlier releases kept the notebook, so an existing one opens unchanged.
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

const IDENTIFIER: &str = "dev.duragon.app";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataDirs {
    root: PathBuf,
}

impl DataDirs {
    /// `--data-dir`, else `DURAGON_DATA_DIR`, else the platform's data directory joined with the app id.
    pub fn resolve(explicit: Option<PathBuf>) -> Result<Self> {
        let root = match explicit.or_else(|| std::env::var_os("DURAGON_DATA_DIR").map(PathBuf::from)) {
            Some(root) => root,
            None => platform_data_dir().context("no data directory: set DURAGON_DATA_DIR")?.join(IDENTIFIER),
        };
        std::fs::create_dir_all(&root).with_context(|| format!("could not create {}", root.display()))?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn db(&self) -> PathBuf {
        self.root.join("duragon.db")
    }

    pub fn credentials(&self) -> PathBuf {
        self.root.join("credentials.json")
    }

    pub fn models(&self) -> PathBuf {
        self.root.join("models")
    }

    pub fn trash(&self) -> PathBuf {
        self.root.join(".trash")
    }

    pub fn keymap(&self) -> PathBuf {
        self.root.join("keymap.json")
    }
}

#[cfg(target_os = "linux")]
fn platform_data_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
}

#[cfg(target_os = "macos")]
fn platform_data_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
}

#[cfg(windows)]
fn platform_data_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_explicit_directory_wins_and_is_created() {
        let tmp = tempfile::tempdir().unwrap();
        let dirs = DataDirs::resolve(Some(tmp.path().join("a/b"))).unwrap();
        assert!(dirs.root().is_dir());
        assert_eq!(dirs.db(), tmp.path().join("a/b/duragon.db"));
        assert_eq!(dirs.credentials(), tmp.path().join("a/b/credentials.json"));
    }
}
