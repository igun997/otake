//! The workspace as a plugin's host sees it: the folders it was handed, through the session's
//! own file layer (history, trash, index, events), its store, and its settings.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use otake_core::history::{acting, Actor, ActorKind};
use otake_core::session::Session;
use otake_core::{paths, Error, Result};
use otake_plugin::{FileInfo, Host, Manifest};
use serde_json::Value;

use super::auth::Client;
use super::Local;

const STATE: &str = "state.json";

pub struct WorkspaceHost {
    session: Arc<Session>,
    /// Whose doing the plugin's changes are, in the history of the files it touches.
    actor: Actor,
    dir: PathBuf,
    folders: Vec<String>,
    /// The settings of the installation, split by whether the manifest calls them secret.
    settings: BTreeMap<String, String>,
    secrets: BTreeMap<String, String>,
    /// The plugin's store, read from disk when first used.
    state: tokio::sync::Mutex<Option<BTreeMap<String, Value>>>,
    /// The installation's OAuth client for this plugin, when it has a sign-in.
    client: Option<Client>,
    /// One refresh of the access token at a time.
    refreshing: tokio::sync::Mutex<()>,
    /// Files handed to the plugin for one transfer each, by the name it knows them by.
    lent: std::sync::Mutex<std::collections::HashMap<String, PathBuf>>,
}

impl WorkspaceHost {
    pub fn new(
        session: Arc<Session>,
        manifest: &Manifest,
        local: Local,
        filled: BTreeMap<String, String>,
        client: Option<Client>,
    ) -> WorkspaceHost {
        let (secrets, settings) = filled.into_iter().partition(|(key, _)| {
            manifest
                .settings
                .iter()
                .any(|setting| setting.secret && setting.key == *key)
        });
        WorkspaceHost {
            dir: Local::dir(&session, &manifest.id),
            actor: Actor {
                id: format!("plugin:{}", manifest.id),
                name: manifest.name.clone(),
                kind: ActorKind::Token,
            },
            session,
            // A linked folder is in the plugin's hands like one that was handed to it.
            folders: local
                .folders
                .into_iter()
                .chain(local.links.into_iter().map(|link| link.folder))
                .collect(),
            settings,
            secrets,
            state: tokio::sync::Mutex::new(None),
            client,
            refreshing: tokio::sync::Mutex::new(()),
            lent: std::sync::Mutex::default(),
        }
    }

    pub fn actor(&self) -> Actor {
        self.actor.clone()
    }

    fn info(&self, path: &str, meta: &std::fs::Metadata) -> FileInfo {
        FileInfo {
            path: path.to_owned(),
            folder: meta.is_dir(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified: meta
                .modified()
                .ok()
                .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_millis() as i64),
        }
    }

    async fn save_state(&self, state: &BTreeMap<String, Value>) -> Result<()> {
        let bytes = serde_json::to_vec(state).map_err(|e| Error::internal(e.to_string()))?;
        tokio::fs::create_dir_all(&self.dir).await?;
        let staged = self.dir.join(format!("{STATE}.tmp"));
        tokio::fs::write(&staged, bytes).await?;
        Ok(tokio::fs::rename(staged, self.dir.join(STATE)).await?)
    }

    /// The store, loaded. An unreadable file counts as an empty store.
    async fn with_state<R>(
        &self,
        change: impl FnOnce(&mut BTreeMap<String, Value>) -> (R, bool),
    ) -> Result<R> {
        let mut guard = self.state.lock().await;
        if guard.is_none() {
            let stored = tokio::fs::read(self.dir.join(STATE)).await.ok();
            *guard = Some(
                stored
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .unwrap_or_default(),
            );
        }
        let state = guard.get_or_insert_with(BTreeMap::new);
        let (result, changed) = change(state);
        if changed {
            self.save_state(state).await?;
        }
        Ok(result)
    }
}

#[async_trait]
impl Host for WorkspaceHost {
    fn folders(&self) -> Vec<String> {
        self.folders.clone()
    }

    fn model(&self) -> Option<otake_plugin::ModelEndpoint> {
        let llm = self.session.settings().llm.effective();
        Some(otake_plugin::ModelEndpoint {
            base_url: llm.base_url,
            api_key: llm.api_key,
            model: llm.model,
        })
    }

    fn granted(&self, path: &str) -> bool {
        self.folders.iter().any(|folder| {
            folder.is_empty()
                || path == folder
                || path
                    .strip_prefix(folder.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    }

    fn setting(&self, key: &str) -> Option<String> {
        self.settings.get(key).cloned()
    }

    fn secret(&self, key: &str) -> Option<String> {
        self.secrets.get(key).cloned()
    }

    async fn access_token(&self) -> Result<String> {
        let Some(client) = &self.client else {
            return Err(Error::unavailable(
                "this plugin has no sign-in, or its OAuth client is not filled in yet",
            ));
        };
        let _turn = self.refreshing.lock().await;
        client.access_token(&self.dir).await
    }

    async fn state_get(&self, key: &str) -> Result<Option<Value>> {
        self.with_state(|state| (state.get(key).cloned(), false))
            .await
    }

    async fn state_set(&self, key: &str, value: Value) -> Result<()> {
        self.with_state(|state| {
            state.insert(key.to_owned(), value);
            ((), true)
        })
        .await
    }

    async fn state_delete(&self, key: &str) -> Result<()> {
        self.with_state(|state| ((), state.remove(key).is_some()))
            .await
    }

    async fn list(&self, folder: &str) -> Result<Vec<FileInfo>> {
        let abs = self.session.workspace().abs(folder)?;
        let mut entries = Vec::new();
        let mut reading = tokio::fs::read_dir(&abs)
            .await
            .map_err(|_| Error::not_found(format!("there is no folder {folder}")))?;
        while let Some(entry) = reading.next_entry().await? {
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|name| !name.starts_with('.')) else {
                continue;
            };
            let meta = entry.metadata().await?;
            entries.push(self.info(&paths::join(folder, name), &meta));
        }
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(entries)
    }

    async fn stat(&self, path: &str) -> Result<Option<FileInfo>> {
        let abs = self.session.workspace().abs(path)?;
        Ok(tokio::fs::metadata(&abs)
            .await
            .ok()
            .map(|meta| self.info(path, &meta)))
    }

    async fn read(&self, path: &str, max: usize) -> Result<Vec<u8>> {
        let abs = self.session.workspace().abs(path)?;
        let meta = tokio::fs::metadata(&abs)
            .await
            .map_err(|_| Error::not_found(format!("there is no file {path}")))?;
        if meta.is_dir() {
            return Err(Error::invalid(format!("{path} is a folder")));
        }
        if meta.len() > max as u64 {
            return Err(Error::invalid(format!(
                "{path} has {} bytes; a file read whole has at most {max}: send it with http.upload",
                meta.len()
            )));
        }
        Ok(tokio::fs::read(&abs).await?)
    }

    async fn write(&self, path: &str, bytes: Vec<u8>) -> Result<()> {
        let staged = self.session.workspace().temp_path()?;
        tokio::fs::write(&staged, bytes).await?;
        self.store(path, &staged).await
    }

    async fn remove(&self, path: &str) -> Result<()> {
        acting(self.actor.clone(), self.session.trash(path)).await
    }

    async fn source(&self, path: &str) -> Result<PathBuf> {
        let abs = self.session.workspace().abs(path)?;
        if !abs.is_file() {
            return Err(Error::not_found(format!("there is no file {path}")));
        }
        Ok(abs)
    }

    async fn staging(&self) -> Result<PathBuf> {
        self.session.workspace().temp_path()
    }

    async fn store(&self, path: &str, staged: &Path) -> Result<()> {
        acting(self.actor.clone(), self.session.sync_replace(path, staged))
            .await
            .map(drop)
    }

    fn transfer(&self, handle: &str) -> Option<PathBuf> {
        crate::storage::lock(&self.lent).get(handle).cloned()
    }
}

/// A file handed to a plugin for one transfer. The plugin knows it as [`Lent::name`] until
/// this is dropped.
pub struct Lent {
    host: Arc<WorkspaceHost>,
    handle: String,
}

impl Lent {
    pub fn new(host: Arc<WorkspaceHost>, file: PathBuf) -> Lent {
        let handle = uuid::Uuid::new_v4().simple().to_string();
        crate::storage::lock(&host.lent).insert(handle.clone(), file);
        Lent { host, handle }
    }

    /// What the plugin names as the `to` of a download or the `from` of an upload.
    pub fn name(&self) -> String {
        format!("@{}", self.handle)
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        crate::storage::lock(&self.host.lent).remove(&self.handle);
    }
}
