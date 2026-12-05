//! Per-user state outside any vault: the list of vaults the picker shows.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

const MAX_RECENT: usize = 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentVault {
    pub name: String,
    pub path: String,
    /// Unix milliseconds.
    pub last_opened: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct AppFile {
    #[serde(default)]
    recent: Vec<RecentVault>,
}

/// `app.json` in Otake's config directory.
#[derive(Debug, Clone)]
pub struct AppStore {
    path: PathBuf,
}

impl AppStore {
    /// The store in the user's config directory (`~/.config/otake` on Linux).
    pub fn default_location() -> Result<AppStore> {
        let dir = dirs::config_dir()
            .ok_or_else(|| Error::internal("no config directory for this user"))?;
        Ok(AppStore::at(&dir.join("otake")))
    }

    pub fn at(dir: &Path) -> AppStore {
        AppStore {
            path: dir.join("app.json"),
        }
    }

    fn load(&self) -> AppFile {
        std::fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, file: &AppFile) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec_pretty(file).map_err(|e| Error::internal(e.to_string()))?,
        )?;
        std::fs::rename(tmp, &self.path)?;
        Ok(())
    }

    /// Newest first.
    pub fn recent(&self) -> Vec<RecentVault> {
        self.load().recent
    }

    pub fn touch(&self, name: &str, path: &Path) -> Result<()> {
        let path = path.to_string_lossy().into_owned();
        let mut file = self.load();
        file.recent.retain(|r| r.path != path);
        file.recent.insert(
            0,
            RecentVault {
                name: name.to_string(),
                path,
                last_opened: crate::now_ms(),
            },
        );
        file.recent.truncate(MAX_RECENT);
        self.save(&file)
    }

    pub fn forget(&self, path: &str) -> Result<()> {
        let mut file = self.load();
        file.recent.retain(|r| r.path != path);
        self.save(&file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_moves_to_front_and_forget_removes() {
        let dir = tempfile::tempdir().unwrap();
        let store = AppStore::at(dir.path());
        store.touch("A", Path::new("/v/a")).unwrap();
        store.touch("B", Path::new("/v/b")).unwrap();
        store.touch("A", Path::new("/v/a")).unwrap();
        let names: Vec<_> = store.recent().into_iter().map(|r| r.name).collect();
        assert_eq!(names, ["A", "B"]);
        store.forget("/v/a").unwrap();
        assert_eq!(store.recent().len(), 1);
    }
}
