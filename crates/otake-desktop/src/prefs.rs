//! What the desktop app remembers between runs: which workspace was on
//! screen, its open tabs and folders, the panels, the appearance. One small
//! JSON file next to the instance's configuration.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FILE: &str = "desktop.json";

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct SavedTab {
    /// A workspace path: a file's, or a folder's when `folder` is set. Empty for the graph and home.
    pub path: String,
    pub graph: bool,
    pub home: bool,
    pub agent: bool,
    pub tasks: bool,
    pub schedules: bool,
    pub folder: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct WorkspacePrefs {
    pub tabs: Vec<SavedTab>,
    /// The key of the active tab.
    pub active: Option<String>,
    /// The folders open in the file tree.
    pub expanded: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Prefs {
    /// `system`, `light` or `dark`.
    pub appearance: String,
    pub last_workspace: Option<String>,
    pub sidebar_open: bool,
    pub right_open: bool,
    /// Whether notes open in editing (true) or reading (false) mode.
    pub note_editing: bool,
    /// Whether the app checks GitHub for a new release once a day, and installs it when it can.
    pub update_automatically: bool,
    /// When the app last asked GitHub for the latest release (unix milliseconds).
    pub last_update_check: Option<i64>,
    pub workspaces: BTreeMap<String, WorkspacePrefs>,
    #[serde(skip)]
    file: Option<PathBuf>,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            appearance: "system".into(),
            last_workspace: None,
            sidebar_open: true,
            right_open: true,
            note_editing: true,
            update_automatically: true,
            last_update_check: None,
            workspaces: BTreeMap::new(),
            file: None,
        }
    }
}

impl Prefs {
    /// What was remembered in `config_dir`. A missing or unreadable file is
    /// a first run.
    pub fn load(config_dir: &Path) -> Prefs {
        let file = config_dir.join(FILE);
        let mut prefs: Prefs = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        prefs.file = Some(file);
        prefs
    }

    /// Write them down. Losing them costs a little convenience, never data:
    /// a failure is logged and nothing else.
    pub fn save(&self) {
        let Some(file) = &self.file else {
            return;
        };
        let written = serde_json::to_vec_pretty(self)
            .map_err(std::io::Error::other)
            .and_then(|bytes| {
                if let Some(dir) = file.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(file, bytes)
            });
        if let Err(e) = written {
            tracing::warn!(
                "could not remember the window's state in {}: {e}",
                file.display()
            );
        }
    }

    pub fn workspace(&mut self, id: &str) -> &mut WorkspacePrefs {
        self.workspaces.entry(id.to_owned()).or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_saved_is_what_is_loaded() {
        let dir = std::env::temp_dir().join(format!("otake-prefs-{}", std::process::id()));
        let mut prefs = Prefs::load(&dir);
        assert_eq!(prefs.appearance, "system");
        assert!(prefs.sidebar_open);

        prefs.appearance = "dark".into();
        prefs.last_workspace = Some("abc".into());
        prefs.workspace("abc").tabs.push(SavedTab {
            path: "Notes/A.md".into(),
            graph: false,
            ..Default::default()
        });
        prefs.workspace("abc").expanded.push("Notes".into());
        prefs.save();

        let again = Prefs::load(&dir);
        assert_eq!(again, prefs);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
