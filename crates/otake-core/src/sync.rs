//! Keeping the adapter in step with the vault: which document was sent with
//! which content, what still has to go, and the queue of media files waiting
//! for the model.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, Notify};

use crate::adapter::{AdapterState, IndexDocument};
use crate::index::LinkIndex;
use crate::kind::Kind;
use crate::media::{self, Derived, MediaProcessor};
use crate::session::{lock, Event, Session, DOC_MAX_BYTES};
use crate::settings::{MediaMode, Settings};
use crate::vault::Entry;
use crate::{paths, Error, Result};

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
struct HashEntry {
    size: u64,
    mtime: i64,
    hash: String,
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
}

impl SyncShared {
    /// Ask for a pass over the vault.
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
            media_tx,
            last_health: Mutex::new(None),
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

    pub(crate) fn job_counts(&self) -> (usize, Option<String>) {
        let jobs = lock(&self.jobs);
        let queued = jobs.values().filter(|j| **j == Job::Queued).count();
        let processing = jobs
            .iter()
            .find(|(_, j)| **j == Job::Processing)
            .map(|(p, _)| p.clone());
        (queued, processing)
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
        session.run_media_job(job).await;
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
    async fn hash_entry(&self, entry: &Entry) -> Result<HashEntry> {
        if let Some(cached) = self.sync.cached(entry) {
            return Ok(cached);
        }
        let hash = media::file_hash(&self.vault.abs(&entry.path)?).await?;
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
            Kind::Pdf => settings.media.pdf_text,
            Kind::Image => settings.media.image == MediaMode::Advanced,
            Kind::Audio => settings.media.audio == MediaMode::Advanced,
            Kind::Video => settings.media.video == MediaMode::Advanced,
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
        if mark == DerivedMark::Missing && wanted && entry.kind == Kind::Pdf {
            mark = self.extract_pdf(entry, &hashed.hash).await;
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
                if wanted && entry.kind.is_media() && config != settings.llm.effective().signature()
                {
                    self.sync.enqueue(&entry.path, false);
                }
                reference(entry)
            }
            DerivedMark::Missing | DerivedMark::Unchecked => {
                if wanted && entry.kind.is_media() {
                    self.sync.enqueue(&entry.path, false);
                }
                reference(entry)
            }
        }
    }

    /// Extract a PDF's text into the derived store (a failure is stored too,
    /// so a scanned PDF is not parsed again on every pass).
    async fn extract_pdf(&self, entry: &Entry, hash: &str) -> DerivedMark {
        let outcome = match self.vault.abs(&entry.path) {
            Ok(abs) => media::pdf_text(&abs).await,
            Err(e) => Err(e),
        };
        let (text, error) = match outcome {
            Ok(text) => (Some(text), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let derived = Derived {
            hash: hash.to_string(),
            kind: Kind::Pdf,
            text,
            error,
            model: None,
            config: String::new(),
            processed_at: crate::now_ms(),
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

    /// One pass over the vault: remove what is gone, send what changed.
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
        let data_dir = self.vault.data_dir();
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
                        .and_then(|d| d.text)
                        .unwrap_or_default();
                    format!("# {}\n\n{text}\n\n---\n{tail}", entry.name)
                }
                PlanContent::Note => match self.vault.read_text(&entry.path) {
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

    async fn run_media_job(&self, job: MediaJob) {
        let path = job.path;
        let index = self.index();
        let Some(entry) = index.entry(&path).filter(|e| e.kind.is_media()) else {
            lock(&self.sync.jobs).remove(&path);
            return;
        };
        lock(&self.sync.jobs).insert(path.clone(), Job::Processing);
        self.emit(Event::Meta { path: path.clone() });
        self.emit(Event::Status);

        if let Err(e) = self.describe_media(entry, job.force).await {
            tracing::warn!("could not process {path}: {e}");
        }

        lock(&self.sync.jobs).remove(&path);
        self.sync.save(&self.vault.data_dir());
        self.emit(Event::Meta { path });
        self.emit(Event::Status);
        self.sync.request();
    }

    /// Send one media file to the model and store the answer, or the reason
    /// it failed, under the file's content hash. A failed second run keeps
    /// the text of the first: it was paid for and is still true of the file.
    async fn describe_media(&self, entry: &Entry, force: bool) -> Result<()> {
        let hashed = self.hash_entry(entry).await?;
        let previous = self.derived.get(&hashed.hash).filter(|d| d.text.is_some());
        if !force && previous.is_some() {
            return Ok(());
        }
        let llm = self.settings().llm.effective();
        let config = llm.signature();
        let model = llm.model.clone();
        let outcome = match MediaProcessor::new(llm) {
            Ok(processor) => {
                processor
                    .describe(entry.kind, &self.vault.abs(&entry.path)?)
                    .await
            }
            Err(e) => Err(e),
        };
        let derived = match (outcome, previous) {
            (Ok(text), _) => Derived {
                hash: hashed.hash,
                kind: entry.kind,
                text: Some(text),
                error: None,
                model: Some(model),
                config,
                processed_at: crate::now_ms(),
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
                model: Some(model),
                config,
                processed_at: crate::now_ms(),
            },
        };
        self.derived.put(&derived)?;
        self.sync.mark(&entry.path, DerivedMark::of(Some(&derived)));
        Ok(())
    }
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
