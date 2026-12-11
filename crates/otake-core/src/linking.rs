//! A workspace's link to the same workspace on a server, and the server's
//! side of that link.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::history::{current, Hint};
use crate::remote::{self, Applied, FileState, RemoteSync, RemoteWorkspace, Server, SyncState};
use crate::session::{lock, Event, Session};
use crate::settings::RemoteLink;
use crate::{paths, Error, Result};

impl Session {
    // ----- the linked (client) side -----------------------------------

    /// The server this workspace is linked to and the workspace's id there.
    pub(crate) fn remote_target(&self) -> Option<(Server, String)> {
        let link = self.settings().remote;
        if !link.is_linked() {
            return None;
        }
        let server = (self.host.servers)(&link.connection)?;
        Some((server, link.workspace))
    }

    /// Start syncing when the workspace is linked. Without the connection
    /// (removed from this device) the link stays and reports why it is idle.
    pub(crate) fn start_remote(self: &Arc<Self>) {
        let Some((server, remote_workspace)) = self.remote_target() else {
            return;
        };
        let applied: Applied = {
            let session = Arc::downgrade(self);
            Arc::new(move |paths: Vec<String>| {
                let session = session.upgrade();
                let work: Pin<Box<dyn Future<Output = ()> + Send>> = Box::pin(async move {
                    let Some(session) = session else {
                        return;
                    };
                    if let Err(e) = session.rescan(paths).await {
                        tracing::warn!("rescan after sync failed: {e}");
                    }
                });
                work
            })
        };
        let status_changed = {
            let session = Arc::downgrade(self);
            Arc::new(move || {
                if let Some(session) = session.upgrade() {
                    session.emit(Event::Remote);
                }
            })
        };
        let sync = RemoteSync::start(
            self.workspace.clone(),
            server,
            remote_workspace,
            self.changed.subscribe(),
            self.journal.clone(),
            applied,
            status_changed,
        );
        *lock(&self.remote) = Some(sync);
    }

    pub(crate) async fn stop_remote(&self) {
        let running = lock(&self.remote).take();
        if let Some(sync) = running {
            sync.stop().await;
        }
    }

    /// Starts the sync again after the connection of the link changed, such as the address
    /// of its server.
    pub async fn restart_remote(self: &Arc<Self>) {
        self.stop_remote().await;
        self.start_remote();
        self.emit(Event::Remote);
    }

    pub(crate) fn remote_sync_now(&self) {
        if let Some(sync) = lock(&self.remote).as_ref() {
            sync.sync_now();
        }
    }

    /// Link this workspace to `remote` on the server of `connection` and
    /// start syncing. Both sides keep everything they have: files that
    /// differ become conflict copies.
    pub async fn link_remote(
        self: &Arc<Self>,
        connection: &str,
        remote: &RemoteWorkspace,
    ) -> Result<Value> {
        if (self.host.servers)(connection).is_none() {
            return Err(Error::not_found("no such server connection"));
        }
        self.stop_remote().await;
        self.store_link(RemoteLink {
            connection: connection.to_owned(),
            workspace: remote.id.clone(),
            name: remote.name.clone(),
        })?;
        self.start_remote();
        // Media is described by the server from now on.
        self.sync.request();
        self.emit(Event::Remote);
        Ok(self.remote_status())
    }

    /// End the link. Files stay as they are on both sides.
    pub async fn unlink_remote(&self) -> Result<()> {
        self.stop_remote().await;
        self.store_link(RemoteLink::default())?;
        self.sync.request();
        self.emit(Event::Remote);
        Ok(())
    }

    fn store_link(&self, link: RemoteLink) -> Result<()> {
        let mut settings = self.settings();
        settings.remote = link;
        settings.save(&self.workspace.data_dir())?;
        *self
            .settings
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = settings;
        Ok(())
    }

    pub fn sync_now(&self) -> Result<()> {
        if !self.settings().remote.is_linked() {
            return Err(Error::invalid("this workspace is not linked to a server"));
        }
        self.remote_sync_now();
        Ok(())
    }

    pub fn is_linked(&self) -> bool {
        self.settings().remote.is_linked()
    }

    /// The link as the API shows it.
    pub fn remote_status(&self) -> Value {
        let link = self.settings().remote;
        if !link.is_linked() {
            return json!({
                "linked": false,
                "connection": null,
                "workspace": null,
                "state": "idle",
                "message": "",
                "last_sync": null,
                "pending": 0,
                "conflicts": [],
            });
        }
        let server = (self.host.servers)(&link.connection);
        let status = lock(&self.remote).as_ref().map(RemoteSync::status);
        let connection = server
            .as_ref()
            .map(|server| json!({"id": link.connection, "name": server.name, "url": server.url}));
        let workspace = json!({"id": link.workspace, "name": link.name});
        match status {
            Some(status) => json!({
                "linked": true,
                "connection": connection,
                "workspace": workspace,
                "state": status.state,
                "message": status.message,
                "last_sync": status.last_sync,
                "pending": status.pending,
                "conflicts": status.conflicts,
            }),
            None => json!({
                "linked": true,
                "connection": connection,
                "workspace": workspace,
                "state": SyncState::Error,
                "message": "The server connection of this link was removed from this device. \
                            Unlink the workspace, or add the server again and link it once more.",
                "last_sync": null,
                "pending": 0,
                "conflicts": [],
            }),
        }
    }

    // ----- the server side --------------------------------------------

    /// Every file with its content hash, for a client to compare with.
    pub async fn sync_manifest(self: &Arc<Self>) -> Result<Vec<FileState>> {
        let session = self.clone();
        blocking(move || {
            let mut files = remote::manifest(&session.workspace, &session.hashes)?;
            for file in &mut files {
                file.by = session.journal.edited(&file.path).and_then(|edit| edit.by);
            }
            Ok(files)
        })
        .await
    }

    /// Install an uploaded file (`tmp`, inside the workspace's temporary
    /// folder) at `path` when the content there still is `base`.
    pub async fn sync_store(
        self: &Arc<Self>,
        path: &str,
        base: &str,
        tmp: &Path,
    ) -> Result<FileState> {
        let by = current();
        let key = paths::normalize_entry(path).unwrap_or_default();
        let _writing = self.writes.lock().await;
        let _intent = self.journal.intend(&key, Hint::by(by));
        let session = self.clone();
        let (rel, base, tmp) = (path.to_owned(), base.to_owned(), tmp.to_owned());
        let stored = blocking(move || {
            remote::store_file(&session.workspace, &session.hashes, &rel, &base, &tmp)
        })
        .await?;
        self.rescan(vec![stored.path.clone()]).await?;
        Ok(stored)
    }

    /// Install a file (`tmp`, inside the workspace's temporary folder) at `path` over
    /// whatever is there, with its place in the history as any other change.
    pub async fn sync_replace(self: &Arc<Self>, path: &str, tmp: &Path) -> Result<FileState> {
        let by = current();
        let key = paths::normalize_entry(path).unwrap_or_default();
        let _writing = self.writes.lock().await;
        let _intent = self.journal.intend(&key, Hint::by(by));
        let session = self.clone();
        let (rel, tmp) = (path.to_owned(), tmp.to_owned());
        let stored =
            blocking(move || remote::replace_file(&session.workspace, &session.hashes, &rel, &tmp))
                .await?;
        self.rescan(vec![stored.path.clone()]).await?;
        Ok(stored)
    }

    /// Move `path` to the trash when its content still is `base`.
    pub async fn sync_remove(self: &Arc<Self>, path: &str, base: &str) -> Result<()> {
        let by = current();
        let key = paths::normalize_entry(path).unwrap_or_default();
        let _writing = self.writes.lock().await;
        let _intent = self.journal.intend(&key, Hint::by(by));
        let session = self.clone();
        let (rel, base) = (path.to_owned(), base.to_owned());
        blocking(move || remote::remove_file(&session.workspace, &session.hashes, &rel, &base))
            .await?;
        self.rescan(Vec::new()).await
    }

    /// The text this side made of the content with `hash`: `done` with the
    /// text, `failed`, `pending` while it is still to come, or `none` when
    /// this side will not make any.
    pub fn sync_derived(&self, hash: &str) -> Value {
        // A file a linked app sent is known by its hash from the moment it was stored.
        let path = self
            .sync
            .path_of_hash(hash)
            .or_else(|| self.hashes.path_of(hash));
        // Being made now, perhaps anew: what is on record is about to be replaced.
        let working = path
            .as_deref()
            .is_some_and(|path| self.sync.job_status(path).is_some());
        if working {
            return json!({
                "status": "pending",
                "text": null,
                "model": null,
                "error": null,
                "processed_at": null,
            });
        }
        if let Some(derived) = self.derived.get(hash) {
            let status = if derived.text.is_some() {
                "done"
            } else {
                "failed"
            };
            return json!({
                "status": status,
                "text": derived.rendered(),
                "model": derived.model,
                "error": derived.error,
                "processed_at": derived.processed_at,
                "template": derived.text,
                "speakers": derived.speakers,
                "names": derived.names,
                "suggestions": derived.suggestions,
            });
        }
        // Not processed yet. A file that just arrived may not be hashed
        // yet either: then the answer is `pending` until the index knows.
        let index = self.index();
        let wanted = match path {
            // Stored a moment ago and not listed yet: the kind is not known, so wait.
            Some(path) => index
                .entry(&path)
                .is_none_or(|entry| self.wants_media(entry.kind)),
            None => true,
        };
        json!({
            "status": if wanted { "pending" } else { "none" },
            "text": null,
            "model": null,
            "error": null,
            "processed_at": null,
        })
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Error::internal(e.to_string()))?
}
