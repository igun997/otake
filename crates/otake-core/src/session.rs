//! An open workspace: the one object a transport (HTTP, CLI) talks to.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::Duration;

use notify::Watcher;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc};

use crate::adapter::{
    AdapterContext, AdapterFactory, AdapterState, KnowledgeAdapter, Memory, SearchHit, SearchMode,
};
use crate::diarize::SpeakerView;
use crate::history::{self, current, Edited, Hint, Journal};
use crate::index::{Backlink, Graph, Link, LinkIndex};
use crate::kind::Kind;
use crate::llm::{LlmClient, Part};
use crate::markdown::{self, ParsedNote};
use crate::media::DerivedStore;
use crate::recordings::MinutesState;
use crate::remote::{HashCache, RemoteSync, Server};
use crate::settings::LlmSettings;
use crate::settings::{Fixed, MediaMode, Settings};
use crate::sync::SyncShared;
use crate::workspace::{Entry, Workspace};
use crate::{paths, search, Error, Result};

/// Longest generated or extracted text returned with a file's metadata
/// (a transcript of several hours fits).
const META_TEXT_MAX: usize = 400_000;
/// Longest note content sent to the adapter.
pub(crate) const DOC_MAX_BYTES: usize = 1_000_000;

/// What changed, for whoever is watching (the UI's event stream).
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Files were added, removed or renamed.
    Tree,
    /// A file's content changed.
    File { path: String, mtime: i64 },
    /// Derived data of a file changed (backlinks, generated text, minutes).
    Meta { path: String },
    /// Adapter, index or media queue state changed.
    Status,
    /// The state of the link to a server changed.
    Remote,
    /// The workspace's settings changed.
    Settings,
    /// What plugins do here changed: one was switched, signed in or out, or a link moved on.
    Plugins,
    /// An agent run changed (a step, its answer, a plan item applied).
    Agent { run: String },
}

/// Finds the server of a connection by its id.
pub type ServerLookup = Arc<dyn Fn(&str) -> Option<Server> + Send + Sync>;

/// What the instance gives every workspace it opens.
#[derive(Clone)]
pub struct Host {
    pub factory: Arc<dyn AdapterFactory>,
    /// Settings-shaped table a workspace starts from on its first open.
    pub defaults: toml::Table,
    pub servers: ServerLookup,
}

#[derive(Debug, Clone, Serialize)]
pub struct HeadingView {
    pub level: u8,
    pub text: String,
    pub line: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaState {
    pub mode: &'static str,
    pub status: &'static str,
    pub text: Option<String>,
    pub error: Option<String>,
    pub model: Option<String>,
    pub processed_at: Option<i64>,
    pub speakers: Option<Vec<SpeakerView>>,
    /// Spellings of a transcript the chat model was not sure of.
    pub suggestions: Vec<crate::spelling::Suggestion>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileMeta {
    pub path: String,
    pub kind: Kind,
    pub title: String,
    pub size: u64,
    pub mtime: i64,
    pub tags: Vec<String>,
    pub headings: Vec<HeadingView>,
    pub links: Vec<Link>,
    pub backlinks: Vec<Backlink>,
    pub media: Option<MediaState>,
    pub minutes: Option<MinutesState>,
    pub edited: Option<Edited>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NoteDoc {
    pub path: String,
    pub content: String,
    pub mtime: i64,
    pub meta: FileMeta,
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub path: String,
    pub title: String,
    pub kind: Kind,
    pub snippet: String,
    pub heading: String,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchAnswer {
    pub hits: Vec<Hit>,
    pub mode: &'static str,
    pub adapter: &'static str,
    /// The adapter was not ready; a plain text scan of the workspace answered.
    pub degraded: bool,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Session {
    pub(crate) workspace: Workspace,
    pub(crate) settings: RwLock<Settings>,
    index: RwLock<Arc<LinkIndex>>,
    adapter: tokio::sync::RwLock<Arc<dyn KnowledgeAdapter>>,
    pub(crate) host: Host,
    pub(crate) derived: DerivedStore,
    events: broadcast::Sender<Event>,
    /// Fires whenever files of the workspace changed, for the link to a server.
    pub(crate) changed: broadcast::Sender<()>,
    pub(crate) sync: SyncShared,
    pub(crate) hashes: HashCache,
    pub(crate) remote: Mutex<Option<RemoteSync>>,
    pub(crate) minutes: Mutex<HashMap<String, MinutesState>>,
    /// The pages of Word and PowerPoint files that are being made.
    pub(crate) pages: crate::pages::Jobs,
    /// Who changed what, recorded with each change (see `history`).
    pub(crate) journal: Arc<Journal>,
    /// Writers take turns, so a change and the scan that records it are one step.
    pub(crate) writes: tokio::sync::Mutex<()>,
    rescan_lock: tokio::sync::Mutex<()>,
    closed: AtomicBool,
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
}

/// Scan the workspace and parse its notes, reusing what `old` already parsed for
/// files whose size and mtime did not change (`force` re-reads regardless).
fn build_index(
    workspace: &Workspace,
    old: Option<&LinkIndex>,
    force: &[String],
) -> Result<LinkIndex> {
    let entries = workspace.scan()?;
    let mut notes: HashMap<String, ParsedNote> = HashMap::new();
    for entry in entries.iter().filter(|e| e.kind == Kind::Note) {
        let reused = old
            .filter(|_| !force.contains(&entry.path))
            .and_then(|old| {
                let before = old.entry(&entry.path)?;
                (before.size == entry.size && before.mtime == entry.mtime)
                    .then(|| old.note(&entry.path).cloned())
                    .flatten()
            });
        let parsed = match reused {
            Some(parsed) => parsed,
            None => workspace
                .read_text(&entry.path)
                .map(|text| markdown::parse(&text))
                .unwrap_or_default(),
        };
        notes.insert(entry.path.clone(), parsed);
    }
    Ok(LinkIndex::new(entries, notes))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Error::internal(e.to_string()))?
}

impl Session {
    /// Open `workspace`: load its settings, read its files, start its adapter,
    /// its file watcher and the background indexing.
    pub async fn open(workspace: Workspace, host: Host) -> Result<Arc<Session>> {
        let data_dir = workspace.data_dir();
        let settings = Settings::load_or_create(&data_dir, &host.defaults)?;
        let scan_workspace = workspace.clone();
        let journal = Journal::open(&data_dir.join(history::DIR))?;
        let scan_journal = journal.clone();
        let index = blocking(move || {
            let index = build_index(&scan_workspace, None, &[])?;
            if let Err(e) = scan_journal.observe(&scan_workspace, index.entries(), &[]) {
                tracing::warn!("the history is not up to date: {e}");
            }
            Ok(index)
        })
        .await?;

        let ctx = AdapterContext {
            workspace_id: settings.workspace_id.clone(),
            data_dir: data_dir.clone(),
        };
        let adapter = host.factory.create(&settings.adapter, &ctx).await;
        let store_id = host.factory.store_id(&settings.adapter, &ctx);
        let (media_tx, media_rx) = mpsc::unbounded_channel();
        let sync = SyncShared::load(
            &data_dir,
            &store_id,
            adapter.capabilities().persistent,
            media_tx,
        );
        let kick = sync.kick.clone();

        let session = Arc::new(Session {
            derived: DerivedStore::new(&data_dir),
            hashes: HashCache::new(&data_dir),
            workspace,
            settings: RwLock::new(settings),
            index: RwLock::new(Arc::new(index)),
            adapter: tokio::sync::RwLock::new(adapter),
            host,
            events: broadcast::channel(512).0,
            changed: broadcast::channel(16).0,
            sync,
            remote: Mutex::new(None),
            minutes: Mutex::new(HashMap::new()),
            pages: crate::pages::Jobs::default(),
            journal,
            writes: tokio::sync::Mutex::new(()),
            rescan_lock: tokio::sync::Mutex::new(()),
            closed: AtomicBool::new(false),
            watcher: Mutex::new(None),
        });
        session.start_watcher();
        tokio::spawn(crate::sync::sync_worker(Arc::downgrade(&session), kick));
        tokio::spawn(crate::sync::media_worker(
            Arc::downgrade(&session),
            media_rx,
        ));
        session.start_remote();
        session.sync.request();
        Ok(session)
    }

    /// Stop background work and release the adapter.
    pub async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        lock(&self.watcher).take();
        self.stop_remote().await;
        self.sync.request();
        self.sync.save(&self.workspace.data_dir());
        self.adapter().await.shutdown().await;
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub(crate) fn index(&self) -> Arc<LinkIndex> {
        self.index
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn settings(&self) -> Settings {
        self.settings
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) async fn adapter(&self) -> Arc<dyn KnowledgeAdapter> {
        self.adapter.read().await.clone()
    }

    pub(crate) fn emit(&self, event: Event) {
        if matches!(event, Event::Tree | Event::File { .. }) {
            let _ = self.changed.send(());
        }
        // No receiver (no UI connected) is fine.
        let _ = self.events.send(event);
    }

    /// The stream of this workspace's events from now on.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// Tell listeners that this workspace's status changed: the storage sync reports through it.
    pub fn announce_status(&self) {
        self.emit(Event::Status);
    }

    /// Tell listeners that what plugins do in this workspace changed.
    pub fn announce_plugins(&self) {
        self.emit(Event::Plugins);
    }

    /// Tell listeners that the agent run `run` changed.
    pub fn announce_agent(&self, run: &str) {
        self.emit(Event::Agent {
            run: run.to_owned(),
        });
    }

    /// The workspace's id: stable for the folder.
    pub fn id(&self) -> String {
        self.settings().workspace_id
    }

    fn adapter_context(&self, settings: &Settings) -> AdapterContext {
        AdapterContext {
            workspace_id: settings.workspace_id.clone(),
            data_dir: self.workspace.data_dir(),
        }
    }

    fn start_watcher(self: &Arc<Self>) {
        let (tx, mut rx) = mpsc::unbounded_channel::<()>();
        let root = self.workspace.root().to_path_buf();
        let watched = root.clone();
        let handler = move |result: notify::Result<notify::Event>| {
            let Ok(event) = result else { return };
            if matches!(event.kind, notify::EventKind::Access(_)) {
                return;
            }
            let visible = |path: &PathBuf| {
                path.strip_prefix(&watched).is_ok_and(|rel| {
                    !rel.components()
                        .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
                })
            };
            if event.paths.iter().any(visible) {
                let _ = tx.send(());
            }
        };
        let started = notify::recommended_watcher(handler).and_then(|mut watcher| {
            watcher.watch(&root, notify::RecursiveMode::Recursive)?;
            Ok(watcher)
        });
        match started {
            Ok(watcher) => *lock(&self.watcher) = Some(watcher),
            Err(e) => {
                tracing::warn!("file watching is off for {}: {e}", root.display());
                return;
            }
        }
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            // The channel closes when the watcher (and its sender) is dropped.
            while rx.recv().await.is_some() {
                tokio::time::sleep(Duration::from_millis(350)).await;
                while rx.try_recv().is_ok() {}
                let Some(session) = weak.upgrade() else {
                    return;
                };
                if session.is_closed() {
                    return;
                }
                if let Err(e) = session.rescan(Vec::new()).await {
                    tracing::warn!("rescan after a file change failed: {e}");
                }
            }
        });
    }

    /// Bring the in-memory index up to date with the folder and tell
    /// listeners what changed. `force` lists notes to re-read regardless of
    /// their mtime (a write within the same millisecond).
    pub async fn rescan(&self, force: Vec<String>) -> Result<()> {
        let _guard = self.rescan_lock.lock().await;
        let old = self.index();
        let workspace = self.workspace.clone();
        let previous = old.clone();
        let forced = force.clone();
        let journal = self.journal.clone();
        let (new, recorded) = blocking(move || {
            let new = build_index(&workspace, Some(&previous), &forced)?;
            let recorded = match journal.observe(&workspace, new.entries(), &forced) {
                Ok(recorded) => recorded,
                Err(e) => {
                    tracing::warn!("the history is not up to date: {e}");
                    Vec::new()
                }
            };
            Ok((new, recorded))
        })
        .await?;
        let new = Arc::new(new);

        let mut tree_changed = old.entries().len() != new.entries().len();
        let mut changed: Vec<&Entry> = Vec::new();
        let mut relinked: HashSet<String> = HashSet::new();
        for entry in new.entries() {
            match old.entry(&entry.path) {
                None => {
                    tree_changed = true;
                    relinked.extend(new.targets_of(&entry.path));
                }
                Some(before) if entry.kind != Kind::Folder => {
                    let touched = before.size != entry.size || before.mtime != entry.mtime;
                    if touched || force.contains(&entry.path) {
                        changed.push(entry);
                        relinked.extend(old.targets_of(&entry.path));
                        relinked.extend(new.targets_of(&entry.path));
                    }
                }
                Some(_) => {}
            }
        }
        for before in old.entries() {
            if new.entry(&before.path).is_none() {
                tree_changed = true;
                relinked.extend(old.targets_of(&before.path));
            }
        }

        *self.index.write().unwrap_or_else(PoisonError::into_inner) = new.clone();
        if tree_changed {
            self.emit(Event::Tree);
        }
        for entry in &changed {
            self.emit(Event::File {
                path: entry.path.clone(),
                mtime: entry.mtime,
            });
        }
        for path in relinked {
            self.emit(Event::Meta { path });
        }
        for path in recorded {
            self.emit(Event::Meta { path });
        }
        if tree_changed || !changed.is_empty() {
            self.sync.request();
        }
        Ok(())
    }

    // ----- settings ---------------------------------------------------

    pub fn settings_view(&self) -> Value {
        self.settings().view()
    }

    /// Apply new settings; a changed adapter is restarted, changed media or
    /// model settings re-plan the index.
    pub async fn update_settings(&self, input: Value) -> Result<Value> {
        let old = self.settings();
        let new = old.updated(input)?;
        new.save(&self.workspace.data_dir())?;
        *self
            .settings
            .write()
            .unwrap_or_else(PoisonError::into_inner) = new.clone();
        if new.adapter != old.adapter {
            self.restart_adapter(&new).await;
        }
        self.sync.request();
        self.emit(Event::Status);
        self.emit(Event::Settings);
        Ok(new.view())
    }

    /// Build the adapter again from the current settings (after something it
    /// depends on appeared, such as a freshly installed engine).
    pub async fn reload_adapter(&self) {
        self.restart_adapter(&self.settings()).await;
        self.sync.request();
        self.emit(Event::Status);
    }

    async fn restart_adapter(&self, settings: &Settings) {
        let ctx = self.adapter_context(settings);
        let mut slot = self.adapter.write().await;
        slot.shutdown().await;
        let adapter = self.host.factory.create(&settings.adapter, &ctx).await;
        let store_id = self.host.factory.store_id(&settings.adapter, &ctx);
        self.sync
            .rebind(&store_id, adapter.capabilities().persistent);
        *slot = adapter;
    }

    /// Ask the configured (or the given, unsaved) model for one word.
    pub async fn llm_test(&self, overrides: &Value) -> Value {
        let stored = self.settings().llm;
        let llm = match stored.for_test(overrides, &Fixed::read().llm) {
            Ok(llm) => llm,
            Err(e) => {
                return json!({"ok": false, "model": stored.effective().model, "message": e.to_string()})
            }
        };
        let answer = async {
            let client = LlmClient::new(&llm.base_url, &llm.api_key)?;
            let parts = [Part::Text("Reply with the single word: ok".into())];
            client
                .chat(&llm.model, "You are a connection test.", &parts)
                .await
        }
        .await;
        match answer {
            Ok(text) => {
                json!({"ok": true, "model": llm.model, "message": text.chars().take(200).collect::<String>()})
            }
            Err(e) => json!({"ok": false, "model": llm.model, "message": e.to_string()}),
        }
    }

    /// The chat model the workspace is set to, with what the instance fixes.
    pub fn chat_model(&self) -> LlmSettings {
        self.settings().llm.effective()
    }

    // ----- memory -----------------------------------------------------

    /// Whether the knowledge engine keeps memories at all.
    pub async fn memory_kept(&self) -> bool {
        self.adapter().await.capabilities().memory
    }

    pub async fn remember(
        &self,
        fact: &str,
        sources: &[String],
        related: &[String],
    ) -> Result<String> {
        self.adapter().await.remember(fact, sources, related).await
    }

    pub async fn recall(&self, query: &str, limit: usize) -> Result<Vec<Memory>> {
        self.adapter().await.recall(query, limit.clamp(1, 50)).await
    }

    pub async fn memories(&self, limit: usize) -> Result<Vec<Memory>> {
        self.adapter().await.memories(limit.clamp(1, 200)).await
    }

    pub async fn forget(&self, id: &str) -> Result<()> {
        self.adapter().await.forget(id).await
    }

    // ----- status -----------------------------------------------------

    pub async fn status(&self) -> Value {
        let adapter = self.adapter().await;
        let health = adapter.health().await;
        let capabilities = adapter.capabilities();
        let ready = health.state == AdapterState::Ready;
        let index = self.index();
        let (indexed, failed) = self.sync.doc_counts(&index);
        let total = index
            .entries()
            .iter()
            .filter(|e| e.kind != Kind::Folder)
            .count();
        let (queued, processing, progress) = self.sync.job_counts();
        let (stages, stage) = self.sync.job_stages();
        json!({
            "adapter": {
                "kind": adapter.kind(),
                "mode": adapter.mode(),
                "state": health.state,
                "message": health.message,
                "version": health.version,
                "semantic": ready && capabilities.semantic,
                "similar": ready && capabilities.similar,
            },
            "index": {
                "total": total,
                "indexed": indexed,
                "pending": total.saturating_sub(indexed + failed),
                "failed": failed,
                "running": ready && self.sync.busy(),
            },
            "media": {
                "queued": queued,
                "processing": processing,
                "progress": progress,
                "stages": stages,
                "stage": stage,
                "failed": self.sync.media_failed(&index),
            },
            "ffmpeg": crate::media::ffmpeg_available(),
        })
    }

    /// Send documents again: only what failed or changed, or with `full`
    /// everything after emptying the adapter's store for this workspace.
    pub async fn reindex(&self, full: bool) -> Result<()> {
        self.rescan(Vec::new()).await?;
        if full {
            self.adapter().await.clear().await?;
        }
        self.sync.forget_docs(full);
        self.sync.request();
        self.emit(Event::Status);
        Ok(())
    }

    // ----- files ------------------------------------------------------

    pub fn tree(&self) -> Value {
        let index = self.index();
        let entries: Vec<Value> = index
            .entries()
            .iter()
            .map(|entry| {
                let mut value = json!(entry);
                // Notes say how many tables they hold, so the UI knows when Excel export applies.
                let tables = index.note(&entry.path).map_or(0, |note| note.tables);
                if tables > 0 {
                    value["tables"] = json!(tables);
                }
                value
            })
            .collect();
        json!({"name": self.workspace.name(), "entries": entries})
    }

    fn note_path(path: &str) -> Result<String> {
        let path = paths::normalize_entry(path)?;
        if Kind::of(&path) != Kind::Note {
            return Err(Error::invalid("notes are Markdown files ending in .md"));
        }
        Ok(path)
    }

    pub fn read_note(&self, path: &str) -> Result<NoteDoc> {
        let path = Self::note_path(path)?;
        let content = self.workspace.read_text(&path)?;
        let meta = self.meta(&path)?;
        Ok(NoteDoc {
            mtime: self.workspace.stat(&path)?.mtime,
            path,
            content,
            meta,
        })
    }

    /// Save a note. With `base_mtime`, refuses when the file changed on disk
    /// since the caller read it.
    pub async fn write_note(
        &self,
        path: &str,
        content: &str,
        base_mtime: Option<i64>,
    ) -> Result<(i64, FileMeta)> {
        let by = current();
        let path = Self::note_path(path)?;
        let _writing = self.writes.lock().await;
        let stat = self.workspace.stat(&path)?;
        if base_mtime.is_some_and(|base| base != stat.mtime) {
            return Err(Error::Conflict(format!("{path} changed on disk")));
        }
        let _intent = self.journal.intend(&path, Hint::by(by));
        let mtime = self.workspace.write_text(&path, content)?;
        self.rescan(vec![path.clone()]).await?;
        Ok((mtime, self.meta(&path)?))
    }

    pub async fn create_note(&self, path: &str, content: &str) -> Result<Entry> {
        let by = current();
        let path = Self::note_path(path)?;
        let _writing = self.writes.lock().await;
        if self.workspace.exists(&path) {
            return Err(Error::Conflict(format!("{path} already exists")));
        }
        let _intent = self.journal.intend(&path, Hint::by(by));
        self.workspace.write_text(&path, content)?;
        self.rescan(vec![path.clone()]).await?;
        self.workspace.stat(&path)
    }

    pub async fn create_folder(&self, path: &str) -> Result<Entry> {
        self.workspace.create_dir(path)?;
        self.rescan(Vec::new()).await?;
        self.workspace.stat(path)
    }

    pub async fn trash(&self, path: &str) -> Result<()> {
        let by = current();
        let path = paths::normalize_entry(path)?;
        let _writing = self.writes.lock().await;
        let _intents = self.intend_all(&self.files_under(&path), by);
        self.workspace.trash(&path)?;
        self.rescan(Vec::new()).await
    }

    /// Absolute path of an existing file, for serving its bytes.
    pub fn raw_path(&self, path: &str) -> Result<PathBuf> {
        let path = paths::normalize_entry(path)?;
        let abs = self.workspace.abs(&path)?;
        if !abs.is_file() {
            return Err(Error::not_found(format!("not found: {path}")));
        }
        Ok(abs)
    }

    /// Move a finished upload (a file in the workspace's temp folder) into the
    /// workspace under a free name.
    pub async fn import_file(&self, tmp: &Path, dir: Option<&str>, name: &str) -> Result<Entry> {
        let by = current();
        let name = paths::valid_name(name)?;
        let dir = match dir {
            Some(dir) => paths::normalize(dir)?,
            None => self.settings().attachments.folder,
        };
        if !dir.is_empty() {
            self.workspace.create_dir(&dir)?;
        }
        let _writing = self.writes.lock().await;
        let name = self.workspace.unique_name(&dir, name);
        let path = paths::join(&dir, &name);
        let _intent = self.journal.intend(&path, Hint::by(by));
        std::fs::rename(tmp, self.workspace.abs(&path)?)?;
        self.rescan(Vec::new()).await?;
        self.workspace.stat(&path)
    }

    /// Rename or move a file or folder and rewrite the links that pointed at
    /// what moved. Returns the new entry and how many notes were edited.
    pub async fn move_entry(&self, from: &str, to: &str) -> Result<(Entry, usize)> {
        let by = current();
        let from = paths::normalize_entry(from)?;
        let to = paths::normalize_entry(to)?;
        if to == from || to.starts_with(&format!("{from}/")) {
            return Err(Error::invalid("cannot move an entry into itself"));
        }
        let index = self.index();
        let source = index
            .entry(&from)
            .ok_or_else(|| Error::not_found(format!("not found: {from}")))?;
        if source.kind == Kind::Note && Kind::of(&to) != Kind::Note {
            return Err(Error::invalid("a note must keep its .md extension"));
        }

        // Old path to new path of every file that moves.
        let mut moved: HashMap<String, String> = HashMap::new();
        if source.kind == Kind::Folder {
            let prefix = format!("{from}/");
            for entry in index.entries().iter().filter(|e| e.kind != Kind::Folder) {
                if let Some(rest) = entry.path.strip_prefix(&prefix) {
                    moved.insert(entry.path.clone(), format!("{to}/{rest}"));
                }
            }
        } else {
            moved.insert(from.clone(), to.clone());
        }
        let rewrites = link_rewrites(&index, &moved);

        let _writing = self.writes.lock().await;
        let mut intents = Vec::new();
        for (old, new) in &moved {
            intents.push(self.journal.intend(
                new,
                Hint {
                    by: by.clone(),
                    from: Some(old.clone()),
                    restore: None,
                },
            ));
        }
        for note in rewrites.keys().filter(|note| !moved.contains_key(*note)) {
            intents.push(self.journal.intend(note, Hint::by(by.clone())));
        }
        self.workspace.rename(&from, &to)?;
        self.settings_follow(&from, &to);

        let mut edited = Vec::new();
        for (note, edits) in rewrites {
            let now_at = moved.get(&note).cloned().unwrap_or(note);
            let Ok(mut content) = self.workspace.read_text(&now_at) else {
                continue;
            };
            let mut applied = false;
            // Back to front, so earlier spans stay valid.
            for edit in edits.iter().rev() {
                let matches = content.get(edit.span.clone()).is_some_and(|text| {
                    if edit.wiki {
                        text == edit.old
                    } else {
                        markdown::percent_decode(text) == edit.old
                    }
                });
                if matches {
                    content.replace_range(edit.span.clone(), &edit.new);
                    applied = true;
                }
            }
            if applied && self.workspace.write_text(&now_at, &content).is_ok() {
                edited.push(now_at);
            }
        }
        let count = edited.len();
        self.rescan(edited).await?;
        Ok((self.workspace.stat(&to)?, count))
    }

    /// Settings that name a file or a folder of the workspace go with it when it moves: the
    /// example the minutes follow, the rules, and the folders that minutes, attachments and
    /// daily notes are kept in. Without this, renaming a folder left the minutes pointing at
    /// an example that was no longer there, and no minutes could be written.
    fn settings_follow(&self, from: &str, to: &str) {
        let old = self.settings();
        let mut new = old.clone();
        for path in [
            &mut new.minutes.example,
            &mut new.minutes.folder,
            &mut new.rules.file,
            &mut new.attachments.folder,
            &mut new.daily.folder,
        ] {
            if *path == from {
                *path = to.to_owned();
            } else if let Some(rest) = path
                .strip_prefix(from)
                .and_then(|rest| rest.strip_prefix('/'))
            {
                *path = format!("{to}/{rest}");
            }
        }
        if new == old {
            return;
        }
        if let Err(e) = new.save(&self.workspace.data_dir()) {
            tracing::warn!("could not carry the settings along with {from}: {e}");
            return;
        }
        *self
            .settings
            .write()
            .unwrap_or_else(PoisonError::into_inner) = new;
        self.emit(Event::Settings);
    }

    /// Today's daily note, created when missing.
    pub async fn daily(&self) -> Result<(String, bool)> {
        let daily = self.settings().daily;
        let name = chrono::Local::now().format(&daily.format).to_string();
        let path = Self::note_path(&paths::join(&daily.folder, &format!("{name}.md")))?;
        let by = current();
        let _writing = self.writes.lock().await;
        if self.workspace.exists(&path) {
            return Ok((path, false));
        }
        let _intent = self.journal.intend(&path, Hint::by(by));
        self.workspace.write_text(&path, "")?;
        self.rescan(vec![path.clone()]).await?;
        Ok((path, true))
    }

    // ----- metadata ---------------------------------------------------

    pub fn meta(&self, path: &str) -> Result<FileMeta> {
        let path = paths::normalize_entry(path)?;
        let index = self.index();
        let entry = index
            .entry(&path)
            .ok_or_else(|| Error::not_found(format!("not found: {path}")))?;
        let note = index.note(&path);
        Ok(FileMeta {
            kind: entry.kind,
            title: index.title(&path),
            size: entry.size,
            mtime: entry.mtime,
            tags: note.map(|n| n.tags.clone()).unwrap_or_default(),
            headings: note
                .map(|n| {
                    n.headings
                        .iter()
                        .map(|h| HeadingView {
                            level: h.level,
                            text: h.text.clone(),
                            line: h.line,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            links: index.links_of(&path),
            backlinks: index.backlinks_of(&path),
            media: self.media_state(entry),
            minutes: self.minutes_state(entry),
            edited: self.journal.edited(&path),
            path,
        })
    }

    pub(crate) fn media_state(&self, entry: &Entry) -> Option<MediaState> {
        let settings = self.settings();
        let media = settings.media;
        let (mode, wanted) = match entry.kind {
            Kind::Pdf | Kind::Document if media.pdf_text => ("text", true),
            Kind::Pdf | Kind::Document => ("reference", false),
            Kind::Image => mode_of(media.image),
            Kind::Audio => mode_of(media.audio),
            Kind::Video => mode_of(media.video),
            // Read by something outside the core, if at all: there is a state to show once
            // it is being read or was.
            Kind::Other => {
                let known = self.sync.job_status(&entry.path).is_some()
                    || self
                        .sync
                        .cached_hash(entry)
                        .is_some_and(|hash| self.derived.get(&hash).is_some());
                if !known {
                    return None;
                }
                ("text", false)
            }
            _ => return None,
        };
        // A linked workspace makes no text itself and takes its server's, whatever its own
        // mode says: of documents as of media, unless the server makes none of the kind.
        let linked =
            settings.remote.is_linked() && (entry.kind.is_media() || entry.kind.extracts_text());
        let hash = self.sync.cached_hash(entry);
        let (mode, wanted) = if linked {
            let declined = hash
                .as_deref()
                .is_some_and(|hash| self.sync.server_declined(hash));
            let mode = if entry.kind.is_media() {
                "advanced"
            } else {
                "text"
            };
            (mode, !declined)
        } else {
            (mode, wanted)
        };
        let mut state = MediaState {
            mode,
            status: "reference",
            text: None,
            error: None,
            model: None,
            processed_at: None,
            speakers: None,
            suggestions: Vec::new(),
        };
        if let Some(job) = self.sync.job_status(&entry.path) {
            state.status = job;
            return Some(state);
        }
        // The server was asked to make the text anew: what is on record is on its way out.
        if linked && hash.as_deref().is_some_and(|hash| self.sync.awaited(hash)) {
            state.status = "queued";
            return Some(state);
        }
        let derived = hash.and_then(|hash| self.derived.get(&hash));
        match derived {
            Some(derived) => {
                state.status = if derived.text.is_some() {
                    "done"
                } else {
                    "failed"
                };
                state.text = derived.rendered().map(|text| truncate(text, META_TEXT_MAX));
                state.speakers = Some(crate::diarize::views(&derived.speakers, &derived.names))
                    .filter(|speakers| !speakers.is_empty());
                state.suggestions = derived.suggestions;
                state.error = derived.error;
                state.model = derived.model;
                state.processed_at = Some(derived.processed_at);
            }
            None if wanted => state.status = "queued",
            None => {}
        }
        Some(state)
    }

    /// Queue one image, audio or video file for the model, whatever its mode.
    pub fn process_media(&self, path: &str) -> Result<()> {
        let path = paths::normalize_entry(path)?;
        let index = self.index();
        let entry = index
            .entry(&path)
            .ok_or_else(|| Error::not_found(format!("not found: {path}")))?;
        if !entry.kind.is_media() {
            return Err(Error::invalid(
                "only image, audio and video files are sent to the model",
            ));
        }
        self.sync.enqueue(&path, true);
        self.emit(Event::Meta { path });
        self.emit(Event::Status);
        Ok(())
    }

    pub fn resolve(&self, from: &str, links: &[String]) -> Value {
        let index = self.index();
        let resolved: BTreeMap<&str, Value> = links
            .iter()
            .map(|link| {
                let file = link.split(['#', '|']).next().unwrap_or("");
                let value = match index.resolve(from, file) {
                    Some(entry) => json!({"path": entry.path, "kind": entry.kind}),
                    None => Value::Null,
                };
                (link.as_str(), value)
            })
            .collect();
        json!({"resolved": resolved})
    }

    pub fn graph(&self) -> Graph {
        self.index().graph()
    }

    pub fn tags(&self) -> Value {
        self.index()
            .tags()
            .into_iter()
            .map(|(tag, count)| json!({"tag": tag, "count": count}))
            .collect()
    }

    pub fn tag_notes(&self, name: &str) -> Value {
        let index = self.index();
        index
            .notes_with_tag(name)
            .into_iter()
            .map(|path| json!({"path": path, "title": index.title(path)}))
            .collect()
    }

    // ----- knowledge --------------------------------------------------

    fn to_hits(&self, index: &LinkIndex, found: Vec<SearchHit>, terms: &[String]) -> Vec<Hit> {
        found
            .into_iter()
            .filter_map(|hit| {
                let entry = index.entry(&hit.id)?;
                let title = index.title(&entry.path);
                let leads = [entry.name.as_str(), title.as_str(), hit.heading.as_str()];
                let mut snippet = search::tidy(&hit.snippet, &leads);
                if snippet.is_empty() {
                    // The adapter matched without a passage, or on a heading
                    // alone: quote the file's own text.
                    let text = if entry.kind == Kind::Note {
                        self.workspace.read_text(&entry.path).ok()
                    } else {
                        self.sync
                            .cached_hash(entry)
                            .and_then(|hash| self.derived.get(&hash))
                            .and_then(|derived| derived.rendered())
                    };
                    if let Some(text) = text {
                        let quote = search::snippet(terms, search::body(&text));
                        snippet = search::tidy(&quote, &leads);
                    }
                }
                Some(Hit {
                    kind: entry.kind,
                    path: hit.id,
                    snippet,
                    title,
                    heading: hit.heading,
                    score: hit.score,
                })
            })
            .collect()
    }

    pub async fn search(
        &self,
        query: &str,
        mode: SearchMode,
        limit: usize,
    ) -> Result<SearchAnswer> {
        let query = query.trim();
        if query.is_empty() {
            return Err(Error::invalid("the query is empty"));
        }
        let limit = limit.clamp(1, 50);
        let adapter = self.adapter().await;
        let index = self.index();
        let terms = search::terms(query);
        // Without a model the adapter can only match words.
        let mode = if adapter.capabilities().semantic {
            mode
        } else {
            SearchMode::Fts
        };
        match adapter.search(query, mode, limit).await {
            Ok(found) => Ok(SearchAnswer {
                hits: self.to_hits(&index, found, &terms),
                mode: mode.as_str(),
                adapter: adapter.kind(),
                degraded: false,
            }),
            Err(Error::Unavailable(_)) => {
                let workspace = self.workspace.clone();
                let scan_index = index.clone();
                let found =
                    blocking(move || Ok(local_search(&workspace, &scan_index, &terms, limit)))
                        .await?;
                Ok(SearchAnswer {
                    hits: self.to_hits(&index, found, &[]),
                    mode: SearchMode::Fts.as_str(),
                    adapter: adapter.kind(),
                    degraded: true,
                })
            }
            Err(e) => Err(e),
        }
    }

    pub async fn similar(&self, path: &str, limit: usize) -> Result<Vec<Hit>> {
        let path = paths::normalize_entry(path)?;
        let adapter = self.adapter().await;
        if !adapter.capabilities().similar {
            return Ok(Vec::new());
        }
        match adapter.similar(&path, limit.clamp(1, 50)).await {
            Ok(found) => Ok(self.to_hits(&self.index(), found, &[])),
            Err(Error::Unavailable(_)) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }
}

fn mode_of(mode: MediaMode) -> (&'static str, bool) {
    match mode {
        MediaMode::Reference => ("reference", false),
        MediaMode::Advanced => ("advanced", true),
    }
}

fn truncate(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n\n…");
    }
    text
}

/// Word matching over the workspace's files: notes by title and content,
/// everything else by name.
fn local_search(
    workspace: &Workspace,
    index: &LinkIndex,
    terms: &[String],
    limit: usize,
) -> Vec<SearchHit> {
    let mut hits: Vec<SearchHit> = index
        .entries()
        .iter()
        .filter(|e| e.kind != Kind::Folder)
        .filter_map(|entry| {
            let title = index.title(&entry.path);
            let content = if entry.kind == Kind::Note {
                workspace.read_text(&entry.path).ok()?
            } else {
                String::new()
            };
            let score = search::score(terms, &title, &content)?;
            let snippet = if content.is_empty() {
                String::new()
            } else {
                search::snippet(terms, search::body(&content))
            };
            Some(SearchHit {
                id: entry.path.clone(),
                snippet,
                heading: String::new(),
                score,
            })
        })
        .collect();
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
    hits.truncate(limit);
    hits
}

struct LinkEdit {
    span: std::ops::Range<usize>,
    /// The file part as parsed (decoded for Markdown links).
    old: String,
    new: String,
    wiki: bool,
}

/// For every note, the links that resolve to a file in `moved` and what to
/// write instead. Computed before the move, while the index still resolves.
fn link_rewrites(
    index: &LinkIndex,
    moved: &HashMap<String, String>,
) -> HashMap<String, Vec<LinkEdit>> {
    let mut out: HashMap<String, Vec<LinkEdit>> = HashMap::new();
    for entry in index.entries().iter().filter(|e| e.kind == Kind::Note) {
        let Some(note) = index.note(&entry.path) else {
            continue;
        };
        for link in &note.links {
            let Some(target) = index.resolve(&entry.path, &link.path) else {
                continue;
            };
            let Some(new_target) = moved.get(&target.path) else {
                continue;
            };
            let new = if link.wiki {
                let new_name = paths::name(new_target);
                let renamed = !new_name.eq_ignore_ascii_case(&target.name);
                // A bare name stays bare unless the new name is already taken elsewhere.
                let by_path = link.path.contains('/') || (renamed && index.name_taken(new_name));
                let written = if by_path {
                    new_target.as_str()
                } else {
                    new_name
                };
                let keeps_md =
                    target.kind != Kind::Note || link.path.to_lowercase().ends_with(".md");
                if keeps_md {
                    written.to_string()
                } else {
                    paths::strip_md(written).to_string()
                }
            } else {
                let note_at = moved.get(&entry.path).unwrap_or(&entry.path);
                markdown::encode_link_path(&paths::relative(paths::parent(note_at), new_target))
            };
            if new != link.path {
                out.entry(entry.path.clone()).or_default().push(LinkEdit {
                    span: link.span.clone(),
                    old: link.path.clone(),
                    new,
                    wiki: link.wiki,
                });
            }
        }
    }
    out
}
