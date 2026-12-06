//! The workspaces registered with one Otake instance: a list in a JSON file
//! outside any workspace.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegisteredWorkspace {
    /// The workspace's own id (`workspace_id` of its settings).
    pub id: String,
    pub name: String,
    pub path: String,
    /// Unix milliseconds.
    pub last_opened: i64,
    /// It was open when Otake last ran: the desktop app opens it again.
    #[serde(default)]
    pub open: bool,
}

/// An entry of the list Otake 0.1 kept: a folder without its id.
#[derive(Debug, Deserialize)]
struct Recent {
    path: String,
    #[serde(default)]
    last_opened: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct AppFile {
    #[serde(default)]
    workspaces: Vec<RegisteredWorkspace>,
    #[serde(default, skip_serializing)]
    recent: Vec<Recent>,
}

/// The registry file (`app.json` of the desktop app, `server.json` of a server).
#[derive(Debug, Clone)]
pub struct AppStore {
    path: PathBuf,
}

/// The id a folder was given when it was first opened as a workspace.
fn stored_id(folder: &Path) -> Option<String> {
    let settings = folder
        .join(crate::workspace::DATA_DIR)
        .join(crate::settings::FILE);
    let table: toml::Table = toml::from_str(&std::fs::read_to_string(settings).ok()?).ok()?;
    table
        .get("workspace_id")?
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

impl AppStore {
    /// `name` in the user's config directory (`~/.config/otake` on Linux).
    pub fn in_config_dir(name: &str) -> Result<AppStore> {
        let dir = dirs::config_dir()
            .ok_or_else(|| Error::internal("no config directory for this user"))?;
        Ok(AppStore::at(&dir.join("otake").join(name)))
    }

    pub fn at(path: &Path) -> AppStore {
        AppStore {
            path: path.to_path_buf(),
        }
    }

    fn load(&self) -> AppFile {
        let mut file: AppFile = std::fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        // The folders Otake 0.1 remembered are workspaces already.
        for recent in std::mem::take(&mut file.recent) {
            let folder = Path::new(&recent.path);
            let Some(id) = stored_id(folder) else {
                continue;
            };
            if file.workspaces.iter().all(|w| w.id != id) {
                file.workspaces.push(RegisteredWorkspace {
                    id,
                    name: folder
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    path: recent.path,
                    last_opened: recent.last_opened,
                    open: false,
                });
            }
        }
        file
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

    /// Most recently opened first.
    pub fn list(&self) -> Vec<RegisteredWorkspace> {
        let mut workspaces = self.load().workspaces;
        workspaces.sort_by_key(|w| std::cmp::Reverse(w.last_opened));
        workspaces
    }

    pub fn get(&self, id: &str) -> Option<RegisteredWorkspace> {
        self.load().workspaces.into_iter().find(|w| w.id == id)
    }

    /// Register a workspace, or record that a registered one was opened now.
    /// A folder is registered once: an entry with the same id or the same
    /// path is replaced.
    pub fn register(&self, id: &str, name: &str, path: &Path) -> Result<RegisteredWorkspace> {
        let path = path.to_string_lossy().into_owned();
        let mut file = self.load();
        file.workspaces.retain(|w| w.id != id && w.path != path);
        let entry = RegisteredWorkspace {
            id: id.to_owned(),
            name: name.to_owned(),
            path,
            last_opened: crate::now_ms(),
            open: true,
        };
        file.workspaces.push(entry.clone());
        self.save(&file)?;
        Ok(entry)
    }

    /// Remember whether a workspace is open, for the next start.
    pub fn set_open(&self, id: &str, open: bool) -> Result<()> {
        let mut file = self.load();
        match file.workspaces.iter_mut().find(|w| w.id == id) {
            Some(entry) if entry.open != open => entry.open = open,
            _ => return Ok(()),
        }
        self.save(&file)
    }

    pub fn forget(&self, id: &str) -> Result<()> {
        let mut file = self.load();
        file.workspaces.retain(|w| w.id != id);
        self.save(&file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_registered_once_and_the_last_opened_comes_first() {
        let dir = tempfile::tempdir().unwrap();
        let store = AppStore::at(&dir.path().join("app.json"));
        store.register("a1", "A", Path::new("/w/a")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        store.register("b1", "B", Path::new("/w/b")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        store.register("a1", "A", Path::new("/w/a")).unwrap();
        let names: Vec<_> = store.list().into_iter().map(|w| w.name).collect();
        assert_eq!(names, ["A", "B"]);

        // The same folder under a new id (its `.otake` was removed) replaces the entry.
        store.register("a2", "A", Path::new("/w/a")).unwrap();
        assert_eq!(store.list().len(), 2);
        assert!(store.get("a1").is_none());

        // What was open is remembered until it is closed.
        assert!(store.get("b1").unwrap().open);
        store.set_open("b1", false).unwrap();
        assert!(!store.get("b1").unwrap().open);

        store.forget("a2").unwrap();
        assert_eq!(store.list().len(), 1);
    }

    #[test]
    fn folders_remembered_by_the_previous_version_become_workspaces() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Notes");
        std::fs::create_dir_all(folder.join(".otake")).unwrap();
        std::fs::write(
            folder.join(".otake/config.toml"),
            "workspace_id = \"abc123\"\n",
        )
        .unwrap();
        let file = dir.path().join("app.json");
        let old = serde_json::json!({"recent": [
            {"name": "Notes", "path": folder, "last_opened": 5},
            {"name": "Gone", "path": dir.path().join("gone"), "last_opened": 9},
        ]});
        std::fs::write(&file, old.to_string()).unwrap();

        let listed = AppStore::at(&file).list();
        assert_eq!(listed.len(), 1);
        assert_eq!(
            (listed[0].id.as_str(), listed[0].name.as_str()),
            ("abc123", "Notes")
        );
    }
}
