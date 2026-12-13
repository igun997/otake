//! Keeping the adapter in step with the workspace: which document was sent with
//! which content, what still has to go, and the queue of media files waiting
//! for the model.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, Notify};

use crate::adapter::{AdapterState, IndexDocument};
use crate::index::LinkIndex;
use crate::kind::Kind;
use crate::media::{self, Derived, Described, MediaProcessor, Stage};
use crate::session::{lock, Event, Session, DOC_MAX_BYTES};
use crate::settings::{MediaMode, Settings};
use crate::workspace::Entry;
use crate::{paths, Error, Result};

/// Names given to the speakers of a recording, by speaker id.
type Names = std::collections::BTreeMap<String, String>;

const STATE_FILE: &str = "state.json";
/// How often to look again while the adapter is not ready.
const RETRY: Duration = Duration::from_secs(3);

/// What is known about the text derived from a file's content.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", tag = "state")]
enum DerivedMark {
    /// The derived store has not been asked yet.
    #[default]
    Unchecked,
    Missing,
    Text {
        at: i64,
    },
    Failed {
        config: String,
    },
}

impl DerivedMark {
    fn of(derived: Option<&Derived>) -> DerivedMark {
        match derived {
            None => DerivedMark::Missing,
            Some(d) if d.text.is_some() => DerivedMark::Text { at: d.processed_at },
            Some(d) => DerivedMark::Failed {
                config: d.config.clone(),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct HashEntry {
    size: u64,
    mtime: i64,
    pub(crate) hash: String,
    #[serde(default)]
    derived: DerivedMark,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DocState {
    /// Signature of the document as it was last sent.
    sig: String,
    error: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SyncState {
    /// Identity of the store the documents were sent to.
    store: String,
    docs: HashMap<String, DocState>,
    hashes: HashMap<String, HashEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Job {
    Queued,
    Processing,
}

pub(crate) struct MediaJob {
    path: String,
    /// Process even when a text already exists.
    force: bool,
}

pub(crate) struct SyncShared {
    state: Mutex<SyncState>,
    pub(crate) kick: Arc<Notify>,
    pub(crate) running: AtomicBool,
    /// A change was reported that no pass has looked at yet.
    requested: AtomicBool,
    jobs: Mutex<HashMap<String, Job>>,
    media_tx: mpsc::UnboundedSender<MediaJob>,
    /// The adapter state last reported, to emit a status event on change only.
    last_health: Mutex<Option<AdapterState>>,
    /// 0..=100 while the running media job reports progress, else [`NO_PROGRESS`].
    progress: AtomicU8,
    /// The stages the running job runs, in order (empty when none runs).
    stages: Arc<Mutex<Vec<Stage>>>,
    /// Index into `stages` of the stage running, else [`NO_STAGE`].
    stage: Arc<AtomicU8>,
    /// Linked workspaces only: content the server said it makes no text of, by hash and
    /// when it said so. It is not asked about again for a while.
    declined: Mutex<HashMap<String, Instant>>,
    /// Linked workspaces only: content whose text the server was asked to make. What is
    /// on record here is replaced by what the server answers.
    awaited: Mutex<HashSet<String>>,
    /// Files whose text was not ready and that wait to be asked about again: no pass
    /// asks sooner.
    waiting: Mutex<HashSet<String>>,
}

impl SyncShared {
    /// Ask for a pass over the workspace.
    pub(crate) fn request(&self) {
        self.requested.store(true, Ordering::SeqCst);
        self.kick.notify_one();
    }

    /// A pass is running, or one is due.
    pub(crate) fn busy(&self) -> bool {
        self.running.load(Ordering::SeqCst) || self.requested.load(Ordering::SeqCst)
    }
}

impl SyncShared {
    pub(crate) fn load(
        data_dir: &Path,
        store_id: &str,
        persistent: bool,
        media_tx: mpsc::UnboundedSender<MediaJob>,
    ) -> SyncShared {
        let state: SyncState = std::fs::read(data_dir.join(STATE_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let shared = SyncShared {
            state: Mutex::new(state),
            kick: Arc::new(Notify::new()),
            running: AtomicBool::new(false),
            requested: AtomicBool::new(false),
            jobs: Mutex::new(HashMap::new()),
            progress: AtomicU8::new(NO_PROGRESS),
            stages: Arc::new(Mutex::new(Vec::new())),
            stage: Arc::new(AtomicU8::new(NO_STAGE)),
            media_tx,
            last_health: Mutex::new(None),
            declined: Mutex::new(HashMap::new()),
            awaited: Mutex::new(HashSet::new()),
            waiting: Mutex::new(HashSet::new()),
        };
        shared.rebind(store_id, persistent);
        shared
    }

    /// Point the state at a store: documents sent to another store, or to
    /// one that forgets on restart, have to be sent again.
    pub(crate) fn rebind(&self, store_id: &str, persistent: bool) {
        let mut state = lock(&self.state);
        if state.store != store_id || !persistent {
            state.docs.clear();
            state.store = store_id.to_string();
        }
    }

    pub(crate) fn save(&self, data_dir: &Path) {
        let bytes = serde_json::to_vec(&*lock(&self.state)).unwrap_or_default();
        let path = data_dir.join(STATE_FILE);
        let tmp = data_dir.join(format!("{STATE_FILE}.tmp"));
        if let Err(e) = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, &path)) {
            tracing::warn!("could not save {}: {e}", path.display());
        }
    }

    /// Documents sent and documents refused, among the files that exist.
    pub(crate) fn doc_counts(&self, index: &LinkIndex) -> (usize, usize) {
        let state = lock(&self.state);
        let mut sent = 0;
        let mut failed = 0;
        for (path, doc) in &state.docs {
            if index.entry(path).is_some() {
                if doc.error.is_some() {
                    failed += 1;
                } else {
                    sent += 1;
                }
            }
        }
        (sent, failed)
    }

    /// Jobs waiting, the path being processed, and its progress in percent.
    pub(crate) fn job_counts(&self) -> (usize, Option<String>, Option<u8>) {
        let jobs = lock(&self.jobs);
        let queued = jobs.values().filter(|j| **j == Job::Queued).count();
        let processing = jobs
            .iter()
            .find(|(_, j)| **j == Job::Processing)
            .map(|(p, _)| p.clone());
        let progress = Some(self.progress.load(Ordering::Relaxed)).filter(|p| *p != NO_PROGRESS);
        (queued, processing, progress)
    }

    /// The stages of the running job by name, and the index of the one running.
    pub(crate) fn job_stages(&self) -> (Vec<&'static str>, Option<usize>) {
        let names = lock(&self.stages)
            .iter()
            .map(|stage| stage.name())
            .collect();
        let at = Some(self.stage.load(Ordering::Relaxed))
            .filter(|at| *at != NO_STAGE)
            .map(usize::from);
        (names, at)
    }

    /// A job that runs `stages` starts: none of them has begun yet.
    fn begin_stages(&self, stages: Vec<Stage>) {
        *lock(&self.stages) = stages;
        self.stage.store(NO_STAGE, Ordering::Relaxed);
    }

    fn end_stages(&self) {
        self.begin_stages(Vec::new());
    }

    /// Told a stage has begun: it becomes the running one when the job runs it.
    fn stage_reporter(&self) -> impl Fn(Stage) + Send + Sync + 'static {
        let stages = self.stages.clone();
        let at = self.stage.clone();
        move |stage| {
            let found = lock(&stages).iter().position(|listed| *listed == stage);
            if let Some(index) = found {
                at.store(index as u8, Ordering::Relaxed);
            }
        }
    }

    /// Have the next pass send `path` again: what it is indexed as changed
    /// without its file changing.
    pub(crate) fn forget_doc(&self, path: &str) {
        lock(&self.state).docs.remove(path);
    }

    pub(crate) fn job_status(&self, path: &str) -> Option<&'static str> {
        lock(&self.jobs).get(path).map(|job| match job {
            Job::Queued => "queued",
            Job::Processing => "processing",
        })
    }

    /// Media files whose last trip to the model failed.
    pub(crate) fn media_failed(&self, index: &LinkIndex) -> usize {
        lock(&self.state)
            .hashes
            .iter()
            .filter(|(path, h)| {
                matches!(h.derived, DerivedMark::Failed { .. })
                    && index.entry(path).is_some_and(|e| e.kind.is_media())
            })
            .count()
    }

    /// Forget which documents were sent: all of them, or only the refused ones.
    pub(crate) fn forget_docs(&self, all: bool) {
        let mut state = lock(&self.state);
        if all {
            state.docs.clear();
        } else {
            state.docs.retain(|_, doc| doc.error.is_none());
        }
    }

    /// The content hash of `entry`, when it was computed for this size and mtime.
    pub(crate) fn cached_hash(&self, entry: &Entry) -> Option<String> {
        self.cached(entry).map(|h| h.hash)
    }

    fn cached(&self, entry: &Entry) -> Option<HashEntry> {
        lock(&self.state)
            .hashes
            .get(&entry.path)
            .filter(|h| h.size == entry.size && h.mtime == entry.mtime)
            .cloned()
    }

    /// A file known to have the content `hash`.
    pub(crate) fn path_of_hash(&self, hash: &str) -> Option<String> {
        lock(&self.state)
            .hashes
            .iter()
            .find(|(_, entry)| entry.hash == hash)
            .map(|(path, _)| path.clone())
    }

    /// The server said lately that it makes no text of this content.
    pub(crate) fn server_declined(&self, hash: &str) -> bool {
        lock(&self.declined)
            .get(hash)
            .is_some_and(|at| at.elapsed() < DECLINED_FOR)
    }

    /// The server was asked to make the text of this content and has not answered yet.
    pub(crate) fn awaited(&self, hash: &str) -> bool {
        lock(&self.awaited).contains(hash)
    }

    /// The file waits to be asked about again.
    fn waits(&self, path: &str) -> bool {
        lock(&self.waiting).contains(path)
    }

    fn mark(&self, path: &str, mark: DerivedMark) {
        if let Some(entry) = lock(&self.state).hashes.get_mut(path) {
            entry.derived = mark;
        }
    }

    /// Put a media file in the model queue unless it is already there.
    pub(crate) fn enqueue(&self, path: &str, force: bool) {
        let mut jobs = lock(&self.jobs);
        if jobs.contains_key(path) {
            return;
        }
        if self
            .media_tx
            .send(MediaJob {
                path: path.to_string(),
                force,
            })
            .is_ok()
        {
            jobs.insert(path.to_string(), Job::Queued);
        }
    }
}

pub(crate) async fn sync_worker(session: Weak<Session>, kick: Arc<Notify>) {
    loop {
        let retry = {
            let Some(session) = session.upgrade() else {
                return;
            };
            if session.is_closed() {
                return;
            }
            session.sync_pass().await
        };
        if retry {
            tokio::select! {
                () = kick.notified() => {}
                () = tokio::time::sleep(RETRY) => {}
            }
        } else {
            kick.notified().await;
        }
    }
}

pub(crate) async fn media_worker(
    session: Weak<Session>,
    mut jobs: mpsc::UnboundedReceiver<MediaJob>,
) {
    // Ends when the session, which owns the sender, is dropped.
    while let Some(job) = jobs.recv().await {
        let Some(session) = session.upgrade() else {
            return;
        };
        if session.is_closed() {
            return;
        }
        let path = job.path.clone();
        if let Some(force) = session.run_media_job(job).await {
            let waiting = Arc::downgrade(&session);
            tokio::spawn(async move {
                tokio::time::sleep(media_retry()).await;
                if let Some(session) = waiting.upgrade().filter(|s| !s.is_closed()) {
                    lock(&session.sync.waiting).remove(&path);
                    session.sync.enqueue(&path, force);
                }
            });
        }
    }
}

/// A document ready to be compared with what was sent, and built on demand.
struct Plan {
    sig: String,
    content: PlanContent,
}

/// Where a planned document's text comes from; read only when it is sent.
enum PlanContent {
    /// The note file itself.
    Note,
    Inline(String),
    /// The derived text stored under `hash`, followed by `tail`.
    Derived {
        hash: String,
        tail: String,
    },
}

fn short_hash(text: &str) -> String {
    crate::sha256_hex(text.as_bytes())[..12].to_string()
}

fn reference_text(entry: &Entry, referrers: &[&str]) -> String {
    let mut text = format!(
        "{}: {}\nPath: {}\n",
        entry.kind.label(),
        entry.name,
        entry.path
    );
    if !referrers.is_empty() {
        let notes: Vec<String> = referrers
            .iter()
            .map(|r| format!("[[{}]]", paths::strip_md(r)))
            .collect();
        text.push_str(&format!("Referenced in: {}\n", notes.join(", ")));
    }
    text
}

impl Session {
    /// The content hash of a file, computed once per size and mtime.
    pub(crate) async fn hash_entry(&self, entry: &Entry) -> Result<HashEntry> {
        if let Some(cached) = self.sync.cached(entry) {
            return Ok(cached);
        }
        let hash = media::file_hash(&self.workspace.abs(&entry.path)?).await?;
        let fresh = HashEntry {
            size: entry.size,
            mtime: entry.mtime,
            hash,
            derived: DerivedMark::Unchecked,
        };
        lock(&self.sync.state)
            .hashes
            .insert(entry.path.clone(), fresh.clone());
        Ok(fresh)
    }

    /// What should be in the adapter for `entry` right now.
    async fn plan(&self, entry: &Entry, index: &LinkIndex, settings: &Settings) -> Plan {
        if entry.kind == Kind::Note {
            return Plan {
                sig: format!("n:{}:{}", entry.size, entry.mtime),
                content: PlanContent::Note,
            };
        }
        let referrers = index.referrers(&entry.path);
        let refs = short_hash(&referrers.join("\n"));
        let reference = |entry: &Entry| Plan {
            sig: format!("r:{}:{}:{refs}", entry.size, entry.mtime),
            content: PlanContent::Inline(reference_text(entry, &referrers)),
        };

        let wanted = match entry.kind {
            Kind::Pdf | Kind::Document | Kind::Image | Kind::Audio | Kind::Video => {
                self.wants_media(entry.kind)
            }
            // Nothing here reads such a file. A reader from outside (a plugin) may have: its
            // text is on record by the content's hash, and then it is indexed like any other.
            Kind::Other => false,
            _ => return reference(entry),
        };
        // A hash already on record means the file was processed on request
        // before: its text stays indexed whatever the mode says now.
        let hashed = match self.sync.cached(entry) {
            Some(hashed) => hashed,
            None if wanted => match self.hash_entry(entry).await {
                Ok(hashed) => hashed,
                Err(_) => return reference(entry),
            },
            None => return reference(entry),
        };

        let mut mark = hashed.derived.clone();
        if mark == DerivedMark::Unchecked {
            mark = DerivedMark::of(self.derived.get(&hashed.hash).as_ref());
            self.sync.mark(&entry.path, mark.clone());
        }
        // A linked workspace makes no text itself: its server's is fetched, like a
        // transcript.
        let linked = settings.remote.is_linked();
        // A failure an earlier reader left is tried once more by this one: it may have
        // learned to read the file since.
        let unread = match &mark {
            DerivedMark::Missing => true,
            DerivedMark::Failed { config } => config != media::TEXT_READER,
            DerivedMark::Text { .. } | DerivedMark::Unchecked => false,
        };
        if unread && wanted && entry.kind.extracts_text() && !linked {
            mark = self.extract_text(entry, &hashed.hash).await;
        }
        match mark {
            DerivedMark::Text { at } => Plan {
                sig: format!("d:{}:{at}:{refs}", hashed.hash),
                content: PlanContent::Derived {
                    hash: hashed.hash,
                    tail: reference_text(entry, &referrers),
                },
            },
            DerivedMark::Failed { config } => {
                if wanted
                    && entry.kind.is_media()
                    && config != settings.media_signature()
                    && !self.sync.waits(&entry.path)
                {
                    self.sync.enqueue(&entry.path, false);
                }
                reference(entry)
            }
            DerivedMark::Missing | DerivedMark::Unchecked => {
                let asked = if linked {
                    !self.sync.server_declined(&hashed.hash)
                } else {
                    entry.kind.is_media()
                };
                if wanted && asked && !self.sync.waits(&entry.path) {
                    self.sync.enqueue(&entry.path, false);
                }
                reference(entry)
            }
        }
    }

    /// Extract the text of a PDF, Word or PowerPoint file into the derived
    /// store (a failure is stored too, with the reader that met it, so a scanned
    /// PDF is not parsed again on every pass).
    async fn extract_text(&self, entry: &Entry, hash: &str) -> DerivedMark {
        let kind = entry.kind;
        self.read_as_job(entry, hash, media::TEXT_READER, |abs| async move {
            if kind == Kind::Document {
                media::document_text(&abs).await
            } else {
                media::pdf_text(&abs).await
            }
        })
        .await
    }

    /// Files with one of `extensions` that nothing in Otake reads and whose content has
    /// neither a text nor a failed reading on record: what a reader from outside is asked
    /// for.
    pub fn unread(&self, extensions: &[String]) -> Vec<String> {
        self.index()
            .entries()
            .iter()
            .filter(|entry| entry.kind == Kind::Other)
            .filter(|entry| extensions.contains(&paths::ext(&entry.path)))
            .filter(|entry| match self.sync.cached(entry) {
                None => true,
                Some(hashed) => match hashed.derived {
                    DerivedMark::Missing => true,
                    DerivedMark::Unchecked => self.derived.get(&hashed.hash).is_none(),
                    DerivedMark::Text { .. } | DerivedMark::Failed { .. } => false,
                },
            })
            .map(|entry| entry.path.clone())
            .collect()
    }

    /// Has `read` make the text of the file at `path`: shown as a job while it reads, kept
    /// by the content's hash (a failure too, so that it is not tried again for the same
    /// content), and indexed. For readers outside the core.
    pub async fn read_with<F, Fut>(&self, path: &str, read: F) -> Result<()>
    where
        F: FnOnce(std::path::PathBuf) -> Fut,
        Fut: std::future::Future<Output = Result<String>>,
    {
        let entry = self
            .index()
            .entry(path)
            .cloned()
            .ok_or_else(|| crate::Error::not_found(format!("not found: {path}")))?;
        let hashed = self.hash_entry(&entry).await?;
        self.read_as_job(&entry, &hashed.hash, "", read).await;
        // The next pass finds the text and sends it to the index.
        self.sync.kick.notify_one();
        Ok(())
    }

    /// Runs `read` on the file of `entry` as a job with the stage "Reading", and puts what
    /// came of it into the derived store under `hash`.
    async fn read_as_job<F, Fut>(
        &self,
        entry: &Entry,
        hash: &str,
        reader: &str,
        read: F,
    ) -> DerivedMark
    where
        F: FnOnce(std::path::PathBuf) -> Fut,
        Fut: std::future::Future<Output = Result<String>>,
    {
        // Shown as a job while it reads, like a media file.
        lock(&self.sync.jobs).insert(entry.path.clone(), Job::Processing);
        self.sync.begin_stages(vec![Stage::Reading]);
        self.emit(Event::Status);
        let outcome = match self.workspace.abs(&entry.path) {
            Ok(abs) => read(abs).await,
            Err(e) => Err(e),
        };
        self.sync.end_stages();
        lock(&self.sync.jobs).remove(&entry.path);
        let (text, error) = match outcome {
            Ok(text) => (Some(text), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let derived = Derived {
            hash: hash.to_string(),
            kind: entry.kind,
            text,
            error,
            model: None,
            config: reader.to_owned(),
            processed_at: crate::now_ms(),
            speakers: Vec::new(),
            names: std::collections::BTreeMap::new(),
            suggestions: Vec::new(),
        };
        if let Err(e) = self.derived.put(&derived) {
            tracing::warn!("could not store extracted text of {}: {e}", entry.path);
        }
        let mark = DerivedMark::of(Some(&derived));
        self.sync.mark(&entry.path, mark.clone());
        self.emit(Event::Meta {
            path: entry.path.clone(),
        });
        mark
    }

    /// One pass over the workspace: remove what is gone, send what changed.
    /// Returns true when it could not finish and should be tried again soon.
    pub(crate) async fn sync_pass(&self) -> bool {
        let adapter = self.adapter().await;
        let health = adapter.health().await.state;
        if lock(&self.sync.last_health).replace(health) != Some(health) {
            self.emit(Event::Status);
        }
        if health != AdapterState::Ready {
            return true;
        }

        // From here on a reported change needs another pass: this one works
        // on the snapshot taken next.
        self.sync.running.store(true, Ordering::SeqCst);
        self.sync.requested.store(false, Ordering::SeqCst);
        let index = self.index();
        let settings = self.settings();
        let data_dir = self.workspace.data_dir();
        self.emit(Event::Status);
        let mut retry = false;
        let mut reported = Instant::now();

        let gone: Vec<String> = {
            let mut state = lock(&self.sync.state);
            state.hashes.retain(|path, _| index.entry(path).is_some());
            state
                .docs
                .keys()
                .filter(|path| index.entry(path).is_none_or(|e| e.kind == Kind::Folder))
                .cloned()
                .collect()
        };
        for path in gone {
            match adapter.remove(&path).await {
                Err(Error::Unavailable(_)) => {
                    retry = true;
                    break;
                }
                Err(e) => tracing::warn!("could not remove {path} from the index: {e}"),
                Ok(()) => {}
            }
            lock(&self.sync.state).docs.remove(&path);
        }

        for entry in index.entries().iter().filter(|e| e.kind != Kind::Folder) {
            if retry || self.is_closed() {
                break;
            }
            let plan = self.plan(entry, &index, &settings).await;
            let current = lock(&self.sync.state)
                .docs
                .get(&entry.path)
                .is_some_and(|d| d.sig == plan.sig);
            if current {
                continue;
            }
            let content = match plan.content {
                PlanContent::Inline(content) => content,
                PlanContent::Derived { hash, tail } => {
                    let text = self
                        .derived
                        .get(&hash)
                        .and_then(|d| d.rendered())
                        .unwrap_or_default();
                    format!("# {}\n\n{text}\n\n---\n{tail}", entry.name)
                }
                PlanContent::Note => match self.workspace.read_text(&entry.path) {
                    Ok(text) => text,
                    // Removed since the scan; the next pass drops it.
                    Err(_) => continue,
                },
            };
            let doc = IndexDocument {
                id: entry.path.clone(),
                title: index.title(&entry.path),
                kind: entry.kind,
                content: cap(content),
                tags: index
                    .note(&entry.path)
                    .map(|n| n.tags.clone())
                    .unwrap_or_default(),
            };
            let error = match adapter.upsert(&doc).await {
                Ok(()) => None,
                Err(Error::Unavailable(_)) => {
                    retry = true;
                    break;
                }
                Err(e) => {
                    tracing::warn!("could not index {}: {e}", entry.path);
                    Some(e.to_string())
                }
            };
            lock(&self.sync.state).docs.insert(
                entry.path.clone(),
                DocState {
                    sig: plan.sig,
                    error,
                },
            );
            if reported.elapsed() >= Duration::from_secs(1) {
                reported = Instant::now();
                self.sync.save(&data_dir);
                self.emit(Event::Status);
            }
        }

        self.sync.running.store(false, Ordering::SeqCst);
        self.sync.save(&data_dir);
        self.emit(Event::Status);
        retry
    }

    /// Returns how to ask again when the job could not be done yet and should be queued
    /// again in a while: as a request to make the text anew, or not.
    async fn run_media_job(&self, job: MediaJob) -> Option<bool> {
        let path = job.path;
        let index = self.index();
        let settings = self.settings();
        let linked = settings.remote.is_linked();
        let Some(entry) = index
            .entry(&path)
            .filter(|e| e.kind.is_media() || (linked && e.kind.extracts_text()))
        else {
            lock(&self.sync.jobs).remove(&path);
            return None;
        };
        lock(&self.sync.jobs).insert(path.clone(), Job::Processing);
        self.emit(Event::Meta { path: path.clone() });
        self.emit(Event::Status);

        let planned = match self.workspace.abs(&path) {
            Ok(abs) if !linked => {
                media::planned_stages(
                    entry.kind,
                    &abs,
                    &settings.llm.effective(),
                    &settings.stt.effective(),
                )
                .await
            }
            _ => Vec::new(),
        };
        self.sync.begin_stages(planned);
        let later = match self.describe_media(entry, job.force).await {
            Ok(Tried::Done) => None,
            Ok(Tried::Later) => Some(job.force),
            Ok(Tried::Asked) => Some(false),
            Err(e) => {
                tracing::warn!("could not process {path}: {e}");
                None
            }
        };

        self.sync.progress.store(NO_PROGRESS, Ordering::Relaxed);
        self.sync.end_stages();
        if later.is_some() {
            // Before the job is gone: the pass this ends with must not ask at once.
            lock(&self.sync.waiting).insert(path.clone());
        }
        lock(&self.sync.jobs).remove(&path);
        self.sync.save(&self.workspace.data_dir());
        self.emit(Event::Meta { path });
        self.emit(Event::Status);
        self.sync.request();
        later
    }

    /// Whether text is made of files of this kind. A linked workspace makes none itself
    /// and takes whatever its server has.
    pub(crate) fn wants_media(&self, kind: Kind) -> bool {
        let settings = self.settings();
        let linked = settings.remote.is_linked();
        match kind {
            Kind::Pdf | Kind::Document => linked || settings.media.pdf_text,
            Kind::Image => linked || settings.media.image == MediaMode::Advanced,
            Kind::Audio => linked || settings.media.audio == MediaMode::Advanced,
            Kind::Video => linked || settings.media.video == MediaMode::Advanced,
            _ => false,
        }
    }

    /// What the server this workspace is linked to holds for a file's
    /// content, with the names its speakers were given there.
    async fn described_by_server(
        &self,
        server: &crate::remote::Server,
        remote_workspace: &str,
        hash: &str,
    ) -> Answer {
        let remote = match server.derived(remote_workspace, hash).await {
            Ok(Some(remote)) => remote,
            Ok(None) => return Answer::Later,
            // Offline is not an answer about the file.
            Err(Error::Unavailable(_)) => return Answer::Later,
            Err(e) => return Answer::Final(Err(e)),
        };
        Answer::Final(match (remote.status.as_str(), remote.text) {
            ("done", Some(text)) => Ok((
                Described {
                    text: remote.template.unwrap_or(text),
                    model: remote.model.unwrap_or_default(),
                    speakers: remote.speakers,
                    names: Names::new(),
                    suggestions: remote.suggestions,
                },
                remote.names,
            )),
            ("none", _) => return Answer::Declined,
            (_, _) => Err(Error::unavailable(format!(
                "the server could not process it: {}",
                remote.error.unwrap_or_else(|| "no reason given".into())
            ))),
        })
    }

    /// Process one media file and store the text, or the reason it failed,
    /// under the file's content hash. A failed second run keeps the text of
    /// the first: it was paid for and is still true of the file.
    ///
    /// In a linked workspace nothing is made here: the server's text is fetched, and a
    /// request to make it anew is handed to the server.
    async fn describe_media(&self, entry: &Entry, force: bool) -> Result<Tried> {
        let hashed = self.hash_entry(entry).await?;
        let settings = self.settings();
        let linked = settings.remote.is_linked();
        let previous = self.derived.get(&hashed.hash).filter(|d| d.text.is_some());
        if !force && previous.is_some() && !(linked && self.sync.awaited(&hashed.hash)) {
            return Ok(Tried::Done);
        }
        let config = settings.media_signature();
        let outcome = match self.remote_target() {
            Some((server, remote_workspace)) if force => {
                // Asked for by a person: the server makes it, as it makes all the text of a
                // linked workspace. Its answer is fetched once it has one.
                return match server.process_media(&remote_workspace, &entry.path).await {
                    Ok(()) => {
                        lock(&self.sync.declined).remove(&hashed.hash);
                        lock(&self.sync.awaited).insert(hashed.hash);
                        Ok(Tried::Asked)
                    }
                    // The file has not reached the server yet, or the server is away.
                    Err(Error::NotFound(_) | Error::Unavailable(_)) => Ok(Tried::Later),
                    Err(e) => Err(e),
                };
            }
            // Same content, same answer: the server's work is not done twice.
            Some((server, remote_workspace)) => {
                match self
                    .described_by_server(&server, &remote_workspace, &hashed.hash)
                    .await
                {
                    Answer::Later => return Ok(Tried::Later),
                    // Not a failure: the file shows as one no text is made of, and a
                    // person may still ask for it.
                    Answer::Declined => {
                        lock(&self.sync.awaited).remove(&hashed.hash);
                        lock(&self.sync.declined).insert(hashed.hash, Instant::now());
                        return Ok(Tried::Done);
                    }
                    Answer::Final(outcome) => {
                        lock(&self.sync.awaited).remove(&hashed.hash);
                        outcome
                    }
                }
            }
            // Linked, and the connection is not on this device: nothing is made here.
            None if linked => return Ok(Tried::Done),
            None => {
                let processor =
                    MediaProcessor::new(settings.llm.effective(), settings.stt.effective())
                        .keeping_transcripts(
                            &self.workspace.data_dir().join("transcripts"),
                            &hashed.hash,
                        )
                        .knowing(self.terms())
                        .reporting_stages(self.sync.stage_reporter());
                let report = |percent: u8| {
                    if self.sync.progress.swap(percent, Ordering::Relaxed) != percent {
                        self.emit(Event::Status);
                    }
                };
                // A new run numbers the voices anew: old names would land on the wrong ones.
                processor
                    .describe(entry.kind, &self.workspace.abs(&entry.path)?, &report)
                    .await
                    .map(|mut described| {
                        let names = std::mem::take(&mut described.names);
                        (described, names)
                    })
            }
        };
        let derived = match (outcome, previous) {
            (Ok((described, names)), _) => Derived {
                hash: hashed.hash,
                kind: entry.kind,
                text: Some(described.text),
                error: None,
                model: Some(described.model).filter(|model| !model.is_empty()),
                config,
                processed_at: crate::now_ms(),
                speakers: described.speakers,
                names,
                suggestions: described.suggestions,
            },
            (Err(e), Some(previous)) => Derived {
                error: Some(e.to_string()),
                ..previous
            },
            (Err(e), None) => Derived {
                hash: hashed.hash,
                kind: entry.kind,
                text: None,
                error: Some(e.to_string()),
                model: None,
                config,
                processed_at: crate::now_ms(),
                speakers: Vec::new(),
                names: std::collections::BTreeMap::new(),
                suggestions: Vec::new(),
            },
        };
        self.derived.put(&derived)?;
        self.sync.mark(&entry.path, DerivedMark::of(Some(&derived)));
        Ok(Tried::Done)
    }
}

/// Stored in the progress cell while no job reports progress.
const NO_PROGRESS: u8 = u8::MAX;
/// Stored in the stage cell while no stage of a job is running.
const NO_STAGE: u8 = u8::MAX;
/// How long a media job waits before asking again for something that was not ready, in
/// milliseconds.
static MEDIA_RETRY_MS: AtomicU64 = AtomicU64::new(30_000);

fn media_retry() -> Duration {
    Duration::from_millis(MEDIA_RETRY_MS.load(Ordering::Relaxed))
}

/// Sets how long a file whose text was not ready waits to be asked about again. For
/// tests, which cannot wait half a minute.
#[doc(hidden)]
pub fn retry_media_after(wait: Duration) {
    let millis = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
    MEDIA_RETRY_MS.store(millis, Ordering::Relaxed);
}

/// How long a server's word that it makes no text of a file is taken before it is asked
/// again.
const DECLINED_FOR: Duration = Duration::from_secs(600);

/// What came of a try at a file's text.
enum Tried {
    /// Decided: the text, or the reason there is none, is on record, or nothing is to do.
    Done,
    /// Nothing final yet: tried again in a while, the same way.
    Later,
    /// The server was asked to make the text: its answer is fetched in a while.
    Asked,
}

/// What a server said about the text of a file's content.
enum Answer {
    /// Nothing final yet.
    Later,
    /// It makes no text of this kind of file.
    Declined,
    Final(Result<(Described, Names)>),
}

fn cap(mut content: String) -> String {
    if content.len() > DOC_MAX_BYTES {
        let mut end = DOC_MAX_BYTES;
        while !content.is_char_boundary(end) {
            end -= 1;
        }
        content.truncate(end);
    }
    content
}
