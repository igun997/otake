//! Revision history: every change of a file, with who made it.
//!
//! A file's changes are found by comparing the workspace with what the log
//! says it looked like last time (see [`Journal::observe`]). That comparison
//! runs in one place, under the session's rescan lock, so a change is recorded
//! once however many scans see it, whether a write or the file watcher found it
//! first.
//!
//! Who made a change is told in advance: a writer registers an [`Intent`] for
//! the paths it is about to change, before it changes them. The scan that
//! records a change uses the intent of its path and uses the intent up. A
//! change without an intent is a change made outside Otake: its author is
//! `None`.

mod store;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::kind::Kind;
use crate::session::{lock, Session};
use crate::workspace::{Entry, Workspace};
use crate::{now_ms, paths, Error, Result};
use store::{Fact, Rec, Store, Stored};

/// Where the log of a workspace's history lives, under its data folder.
pub(crate) const DIR: &str = "history";
/// Edits of one file by one actor this close to the previous one are one revision.
const COALESCE_MS: i64 = 10 * 60 * 1000;

tokio::task_local! {
    static ACTOR: Actor;
}

/// Who made a change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Actor {
    pub id: String,
    pub name: String,
    pub kind: ActorKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActorKind {
    Member,
    Token,
    Local,
}

/// Run `work` with `actor` as the one who makes the changes it causes. The
/// server runs each request this way.
pub async fn acting<F: Future>(actor: Actor, work: F) -> F::Output {
    ACTOR.scope(actor, work).await
}

/// The actor of the request this code runs for, if any. Read it where a change
/// is made, not in a task the change is handed to: use [`carried`] there.
pub fn current() -> Option<Actor> {
    ACTOR.try_with(Clone::clone).ok()
}

/// Run `work` as `by` when there is one, for work a request starts and that
/// outlives it (a spawned task).
pub(crate) async fn carried<F: Future>(by: Option<Actor>, work: F) -> F::Output {
    match by {
        Some(by) => acting(by, work).await,
        None => work.await,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Created,
    Edited,
    Deleted,
    Moved,
    Restored,
}

/// One recorded change of one file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Revision {
    pub id: String,
    /// The file's path: where it is now, or was last if it is gone.
    pub path: String,
    /// Unix milliseconds.
    pub time: i64,
    pub action: Action,
    /// For a move: the path it came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// `None`: the change was made outside Otake.
    pub by: Option<Actor>,
    pub size: u64,
    /// The content is kept: the revision can be opened and restored.
    pub text: bool,
}

/// A revision with its content, when it is kept.
#[derive(Debug, Clone, Serialize)]
pub struct RevisionView {
    pub revision: Revision,
    pub content: Option<String>,
}

/// The latest change of a file.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Edited {
    pub by: Option<Actor>,
    pub time: i64,
}

fn revision(stored: &Stored, path: &str) -> Revision {
    Revision {
        id: stored.id.clone(),
        path: path.to_string(),
        time: stored.time,
        action: stored.action,
        from: stored.from.clone(),
        by: stored.by.clone(),
        size: stored.size,
        text: stored.blob.is_some(),
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Who made a change, and what it was, as told before the change is made.
#[derive(Debug, Clone, Default)]
pub(crate) struct Hint {
    pub by: Option<Actor>,
    /// A move: the path the file moves from.
    pub from: Option<String>,
    /// A restore: the file whose content comes back.
    pub restore: Option<String>,
}

impl Hint {
    pub(crate) fn by(by: Option<Actor>) -> Hint {
        Hint {
            by,
            ..Hint::default()
        }
    }
}

struct Pending {
    id: u64,
    path: String,
    hint: Hint,
}

/// A registered [`Hint`]. Dropping it forgets the hint if no scan has used it.
pub(crate) struct Intent {
    journal: Arc<Journal>,
    id: u64,
}

impl Drop for Intent {
    fn drop(&mut self) {
        lock(&self.journal.intents).retain(|p| p.id != self.id);
    }
}

fn hint_at(pending: &[Pending], path: &str) -> Hint {
    pending
        .iter()
        .rev()
        .find(|p| p.path == path)
        .map(|p| p.hint.clone())
        .unwrap_or_default()
}

/// The history of one workspace: its log, its content and the hints not yet used.
pub(crate) struct Journal {
    store: Mutex<Store>,
    intents: Mutex<Vec<Pending>>,
    next_intent: AtomicU64,
}

/// A file as the scan found it, with what its content hashes to.
struct Read {
    hash: Option<String>,
    bytes: Option<Vec<u8>>,
}

struct Changed {
    entry: Entry,
    hint: Hint,
    key: String,
    old: Fact,
}

struct Moved {
    entry: Entry,
    hint: Hint,
    from: String,
    key: String,
    old: Fact,
}

struct Gone {
    path: String,
    key: String,
    fact: Fact,
}

/// What differs between the log and the scan, before any file is read.
struct Plan {
    news: Vec<(Entry, Hint)>,
    changed: Vec<Changed>,
    moved: Vec<Moved>,
    gone: Vec<Gone>,
}

struct Reads {
    news: Vec<(Entry, Hint, Read)>,
    changed: Vec<(Changed, Read)>,
    moved: Vec<(Moved, Read)>,
    gone: Vec<Gone>,
}

/// What a change does to the revisions of its file.
enum Revise {
    Nothing,
    New(Stored),
    Replace(Stored),
}

impl Journal {
    pub(crate) fn open(dir: &Path) -> Result<Arc<Journal>> {
        Ok(Arc::new(Journal {
            store: Mutex::new(Store::open(dir)?),
            intents: Mutex::new(Vec::new()),
            next_intent: AtomicU64::new(0),
        }))
    }

    /// Tell the next scan who makes the change at `path`, and how. Keep the
    /// guard alive until the change has been recorded.
    pub(crate) fn intend(self: &Arc<Self>, path: &str, hint: Hint) -> Intent {
        let id = self.next_intent.fetch_add(1, Ordering::Relaxed);
        lock(&self.intents).push(Pending {
            id,
            path: path.to_string(),
            hint,
        });
        Intent {
            journal: self.clone(),
            id,
        }
    }

    /// Record every change between the log and `entries` (the scan of the
    /// workspace), and return the paths whose history changed.
    pub(crate) fn observe(
        &self,
        workspace: &Workspace,
        entries: &[Entry],
        force: &[String],
    ) -> Result<Vec<String>> {
        let files: Vec<&Entry> = entries.iter().filter(|e| e.kind != Kind::Folder).collect();
        if lock(&self.store).fresh() {
            // The first scan of a workspace: what is there is the baseline, not news.
            let lines = files
                .iter()
                .map(|e| {
                    vec![Rec::File {
                        key: new_id(),
                        path: e.path.clone(),
                        fact: Some(Fact {
                            ino: e.ino,
                            size: e.size,
                            mtime: e.mtime,
                            hash: None,
                        }),
                    }]
                })
                .collect();
            lock(&self.store).replace(lines)?;
            return Ok(Vec::new());
        }
        let plan = self.plan(&files, force);
        let reads = read_all(workspace, plan);
        self.record(reads, now_ms())
    }

    /// Compare the scan with the log. Only reads state, under one lock.
    fn plan(&self, files: &[&Entry], force: &[String]) -> Plan {
        let store = lock(&self.store);
        let pending = lock(&self.intents);
        let state = &store.state;
        let present: HashSet<&str> = files.iter().map(|e| e.path.as_str()).collect();
        let mut gone: Vec<Gone> = state
            .files
            .iter()
            .filter(|(path, _)| !present.contains(path.as_str()))
            .map(|(path, (key, fact))| Gone {
                path: path.clone(),
                key: key.clone(),
                fact: fact.clone(),
            })
            .collect();
        gone.sort_by(|a, b| a.path.cmp(&b.path));

        let mut plan = Plan {
            news: Vec::new(),
            changed: Vec::new(),
            moved: Vec::new(),
            gone: Vec::new(),
        };
        for &entry in files {
            let hint = hint_at(&pending, &entry.path);
            match state.files.get(&entry.path) {
                Some((key, fact)) => {
                    if !fact.matches(entry.ino, entry.size, entry.mtime)
                        || force.contains(&entry.path)
                    {
                        plan.changed.push(Changed {
                            entry: entry.clone(),
                            hint,
                            key: key.clone(),
                            old: fact.clone(),
                        });
                    }
                }
                None => plan.news.push((entry.clone(), hint)),
            }
        }
        pair_moves(&mut plan, gone);
        plan
    }

    /// Write the changes found by `plan` to the log. The reads of the files
    /// happened before, without the lock.
    fn record(&self, reads: Reads, now: i64) -> Result<Vec<String>> {
        let mut store = lock(&self.store);
        let mut pending = lock(&self.intents);
        let mut recorded = Vec::new();
        let mut settled: HashSet<String> = HashSet::new();

        for gone in reads.gone {
            settled.insert(gone.path.clone());
            let hint = hint_at(&pending, &gone.path);
            let blob = gone
                .fact
                .hash
                .as_deref()
                .filter(|h| store.has_content(h))
                .map(str::to_string);
            let rev = Stored {
                id: new_id(),
                key: gone.key.clone(),
                action: Action::Deleted,
                from: None,
                time: now,
                by: hint.by,
                size: gone.fact.size,
                blob,
            };
            commit_change(&mut store, &gone.key, &gone.path, None, Revise::New(rev))?;
            recorded.push(gone.path);
        }

        for (entry, hint, read) in reads.news {
            settled.insert(entry.path.clone());
            let revived = hint
                .restore
                .filter(|key| store.state.keys.get(key).is_some_and(|k| !k.live));
            let (key, action) = match revived {
                Some(key) => (key, Action::Restored),
                None => (new_id(), Action::Created),
            };
            let blob = match read.bytes {
                Some(bytes) => Some(store.put_content(&bytes)?),
                None => None,
            };
            let fact = Fact {
                ino: entry.ino,
                size: entry.size,
                mtime: entry.mtime,
                hash: read.hash,
            };
            let rev = Stored {
                id: new_id(),
                key: key.clone(),
                action,
                from: None,
                time: now,
                by: hint.by,
                size: entry.size,
                blob,
            };
            commit_change(&mut store, &key, &entry.path, Some(fact), Revise::New(rev))?;
            recorded.push(entry.path);
        }

        for (moved, read) in reads.moved {
            settled.insert(moved.from.clone());
            settled.insert(moved.entry.path.clone());
            let blob = match read.bytes {
                Some(bytes) => Some(store.put_content(&bytes)?),
                None => read
                    .hash
                    .as_deref()
                    .filter(|h| store.has_content(h))
                    .map(str::to_string),
            };
            let fact = Fact {
                ino: moved.entry.ino,
                size: moved.entry.size,
                mtime: moved.entry.mtime,
                hash: read.hash,
            };
            let rev = Stored {
                id: new_id(),
                key: moved.key.clone(),
                action: Action::Moved,
                from: Some(moved.from.clone()),
                time: now,
                by: moved.hint.by,
                size: moved.entry.size,
                blob,
            };
            commit_change(
                &mut store,
                &moved.key,
                &moved.entry.path,
                Some(fact),
                Revise::New(rev),
            )?;
            recorded.push(moved.from);
            recorded.push(moved.entry.path);
        }

        for (change, read) in reads.changed {
            settled.insert(change.entry.path.clone());
            let fact = Fact {
                ino: change.entry.ino,
                size: change.entry.size,
                mtime: change.entry.mtime,
                hash: read.hash.clone(),
            };
            if read.hash.is_some() && read.hash == change.old.hash {
                // Same content: a touch, not a change worth a revision.
                commit_change(
                    &mut store,
                    &change.key,
                    &change.entry.path,
                    Some(fact),
                    Revise::Nothing,
                )?;
                continue;
            }
            let restored = change.hint.restore.as_deref() == Some(change.key.as_str());
            let action = if restored {
                Action::Restored
            } else {
                Action::Edited
            };
            let blob = match read.bytes {
                Some(bytes) => Some(store.put_content(&bytes)?),
                None => None,
            };
            let coalesce = if action == Action::Edited {
                coalesce_target(&store, &change.key, change.hint.by.as_ref(), now)
            } else {
                None
            };
            let stored = Stored {
                id: coalesce.clone().unwrap_or_else(new_id),
                key: change.key.clone(),
                action,
                from: None,
                time: now,
                by: change.hint.by,
                size: change.entry.size,
                blob,
            };
            let revise = match coalesce {
                Some(_) => Revise::Replace(stored),
                None => Revise::New(stored),
            };
            commit_change(
                &mut store,
                &change.key,
                &change.entry.path,
                Some(fact),
                revise,
            )?;
            recorded.push(change.entry.path);
        }

        pending.retain(|p| !settled.contains(&p.path));
        Ok(recorded)
    }

    /// The revisions of the files at `path` (now or last), newest first.
    pub(crate) fn of_path(&self, path: &str, limit: usize) -> Vec<Revision> {
        let store = lock(&self.store);
        let mut out = Vec::new();
        for key in store.state.keys.values().filter(|k| k.path == path) {
            out.extend(
                key.revs
                    .iter()
                    .rev()
                    .filter_map(|id| store.state.revs.get(id))
                    .map(|rev| revision(rev, path)),
            );
        }
        out.sort_by_key(|r| std::cmp::Reverse(r.time));
        out.truncate(limit);
        out
    }

    /// Every revision of the workspace since `since`, newest first.
    pub(crate) fn activity(&self, since: i64, limit: usize) -> Vec<Revision> {
        let store = lock(&self.store);
        let mut out = Vec::new();
        for key in store.state.keys.values() {
            for rev in key
                .revs
                .iter()
                .rev()
                .filter_map(|id| store.state.revs.get(id))
            {
                if rev.time >= since {
                    out.push(revision(rev, &key.path));
                }
            }
        }
        out.sort_by_key(|r| std::cmp::Reverse(r.time));
        out.truncate(limit);
        out
    }

    /// The latest change of the file at `path`.
    pub(crate) fn edited(&self, path: &str) -> Option<Edited> {
        let store = lock(&self.store);
        let (key, _) = store.state.files.get(path)?;
        let last = store.state.keys.get(key)?.revs.back()?;
        let rev = store.state.revs.get(last)?;
        Some(Edited {
            by: rev.by.clone(),
            time: rev.time,
        })
    }

    pub(crate) fn view(&self, id: &str) -> Result<RevisionView> {
        let (revision, blob) = {
            let store = lock(&self.store);
            let stored = store
                .state
                .revs
                .get(id)
                .ok_or_else(|| Error::not_found("no such revision"))?;
            let path = store
                .state
                .keys
                .get(&stored.key)
                .map(|k| k.path.clone())
                .unwrap_or_default();
            (revision(stored, &path), stored.blob.clone())
        };
        let content = match blob {
            Some(hash) => lock(&self.store)
                .read_content(&hash)
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()),
            None => None,
        };
        Ok(RevisionView { revision, content })
    }

    /// The kept content of a revision, with its file's key.
    fn content_of(&self, id: &str) -> Result<(String, Vec<u8>)> {
        let store = lock(&self.store);
        let stored = store
            .state
            .revs
            .get(id)
            .ok_or_else(|| Error::not_found("no such revision"))?;
        let blob = stored.blob.as_deref().ok_or_else(|| {
            Error::invalid("this revision has no kept content: only notes keep their text")
        })?;
        let bytes = store
            .read_content(blob)
            .ok_or_else(|| Error::internal("the kept content of this revision is missing"))?;
        Ok((stored.key.clone(), bytes))
    }

    /// Where the file `key` is now (or was last) and whether it is there.
    fn place_of(&self, key: &str) -> Option<(String, bool)> {
        let store = lock(&self.store);
        store.state.keys.get(key).map(|k| (k.path.clone(), k.live))
    }
}

/// The revision a new edit of `key` by `by` extends instead of starting one:
/// the file's latest revision is an edit by the same actor, made recently.
fn coalesce_target(store: &Store, key: &str, by: Option<&Actor>, now: i64) -> Option<String> {
    let by = by?;
    let last = store.state.keys.get(key)?.revs.back()?;
    let rev = store.state.revs.get(last)?;
    (rev.action == Action::Edited && rev.by.as_ref() == Some(by) && now - rev.time < COALESCE_MS)
        .then(|| last.clone())
}

/// Write one file's change to the log: its record and its revision, and the
/// oldest revisions the bound drops.
fn commit_change(
    store: &mut Store,
    key: &str,
    path: &str,
    fact: Option<Fact>,
    revise: Revise,
) -> Result<()> {
    let mut recs = vec![Rec::File {
        key: key.to_string(),
        path: path.to_string(),
        fact,
    }];
    match revise {
        Revise::Nothing => {}
        Revise::Replace(rev) => recs.push(Rec::Rev { rev }),
        Revise::New(rev) => {
            let len = store.state.keys.get(key).map_or(0, |k| k.revs.len());
            let drops: Vec<String> = store
                .state
                .keys
                .get(key)
                .map(|k| {
                    k.revs
                        .iter()
                        .take((len + 1).saturating_sub(store::KEEP))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            recs.push(Rec::Rev { rev });
            recs.extend(drops.into_iter().map(|id| Rec::Drop {
                key: key.to_string(),
                id,
            }));
        }
    }
    store.commit(recs)
}

/// Pair the files that disappeared with the files that appeared where they
/// went: a move Otake made names its source in the hint; a move made on disk
/// keeps the inode, size and mtime, which is the same file.
fn pair_moves(plan: &mut Plan, gone: Vec<Gone>) {
    let mut gone: Vec<Option<Gone>> = gone.into_iter().map(Some).collect();
    let mut news = Vec::new();
    for (entry, hint) in std::mem::take(&mut plan.news) {
        let slot = hint.from.as_deref().and_then(|from| {
            gone.iter()
                .position(|g| g.as_ref().is_some_and(|g| g.path == from))
        });
        match slot.and_then(|i| gone[i].take()) {
            Some(g) => plan.moved.push(Moved {
                entry,
                hint,
                from: g.path,
                key: g.key,
                old: g.fact,
            }),
            None => news.push((entry, hint)),
        }
    }

    let mut by_identity: HashMap<(u64, u64, i64), Vec<usize>> = HashMap::new();
    for (i, g) in gone.iter().enumerate() {
        if let Some(g) = g.as_ref().filter(|g| g.fact.ino != 0) {
            by_identity
                .entry((g.fact.ino, g.fact.size, g.fact.mtime))
                .or_default()
                .push(i);
        }
    }
    for (entry, hint) in news {
        let slot = (entry.ino != 0)
            .then(|| {
                by_identity
                    .get_mut(&(entry.ino, entry.size, entry.mtime))?
                    .pop()
            })
            .flatten();
        match slot.and_then(|i| gone[i].take()) {
            Some(g) => plan.moved.push(Moved {
                entry,
                hint,
                from: g.path,
                key: g.key,
                old: g.fact,
            }),
            None => plan.news.push((entry, hint)),
        }
    }
    plan.gone = gone.into_iter().flatten().collect();
}

fn read_all(workspace: &Workspace, plan: Plan) -> Reads {
    let news = plan
        .news
        .into_iter()
        .filter_map(|(entry, hint)| read_entry(workspace, &entry).map(|read| (entry, hint, read)))
        .collect();
    let changed = plan
        .changed
        .into_iter()
        .filter_map(|c| read_entry(workspace, &c.entry).map(|read| (c, read)))
        .collect();
    let moved = plan
        .moved
        .into_iter()
        .filter_map(|m| {
            // A move Otake made keeps the content unless it rewrote links in it.
            let read = if m.old.size == m.entry.size && m.old.mtime == m.entry.mtime {
                Some(Read {
                    hash: m.old.hash.clone(),
                    bytes: None,
                })
            } else {
                read_entry(workspace, &m.entry)
            };
            read.map(|read| (m, read))
        })
        .collect();
    Reads {
        news,
        changed,
        moved,
        gone: plan.gone,
    }
}

/// The content of a file for its record: notes in full (they are kept), other
/// files as a hash. `None` when the file is gone or cannot be read now; the
/// next scan decides what became of it.
fn read_entry(workspace: &Workspace, entry: &Entry) -> Option<Read> {
    let abs = workspace.abs(&entry.path).ok()?;
    let result = if entry.kind == Kind::Note {
        std::fs::read(&abs).map(|bytes| Read {
            hash: Some(crate::sha256_hex(&bytes)),
            bytes: Some(bytes),
        })
    } else {
        crate::remote::hash_file(&abs).map(|hash| Read {
            hash: Some(hash),
            bytes: None,
        })
    };
    match result {
        Ok(read) => Some(read),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            tracing::warn!("cannot read {} for its history: {e}", entry.path);
            None
        }
    }
}

impl Fact {
    fn matches(&self, ino: u64, size: u64, mtime: i64) -> bool {
        self.ino == ino && self.size == size && self.mtime == mtime
    }
}

impl Session {
    /// Register `by` as the author of the change at each of `paths`, for the
    /// life of the returned guards. Call before changing them.
    pub(crate) fn intend_all(&self, paths: &[String], by: Option<Actor>) -> Vec<Intent> {
        paths
            .iter()
            .map(|path| self.journal.intend(path, Hint::by(by.clone())))
            .collect()
    }

    /// The files at `path` or below it, as the workspace has them now.
    pub(crate) fn files_under(&self, path: &str) -> Vec<String> {
        let prefix = format!("{path}/");
        self.index()
            .entries()
            .iter()
            .filter(|e| e.kind != Kind::Folder)
            .filter(|e| e.path == path || e.path.starts_with(&prefix))
            .map(|e| e.path.clone())
            .collect()
    }

    /// The revisions of the file at `path`, newest first.
    pub fn history(&self, path: &str, limit: usize) -> Result<Vec<Revision>> {
        let path = paths::normalize_entry(path)?;
        Ok(self.journal.of_path(&path, limit.clamp(1, 100)))
    }

    /// One revision, with its content when it is kept.
    pub fn revision(&self, id: &str) -> Result<RevisionView> {
        self.journal.view(id)
    }

    /// The latest changes in the workspace since `since` (unix ms), newest first.
    pub fn activity(&self, since: i64, limit: usize) -> Vec<Revision> {
        self.journal.activity(since, limit.clamp(1, 500))
    }

    /// Write the kept content of revision `id` back to its file, as a new
    /// revision. The file is the one the revision belongs to, wherever it is
    /// now; a file that is gone comes back at its last path unless another
    /// file took it. Returns the path and its mtime.
    pub async fn restore(&self, id: &str) -> Result<(String, i64)> {
        let by = current();
        let (key, bytes) = self.journal.content_of(id)?;
        let _writing = self.writes.lock().await;
        let (path, live) = self
            .journal
            .place_of(&key)
            .ok_or_else(|| Error::not_found("the file of this revision is unknown"))?;
        if !live && self.workspace.exists(&path) {
            return Err(Error::Conflict(format!(
                "{path} exists now: a file took the name of the deleted one"
            )));
        }
        let _intent = self.journal.intend(
            &path,
            Hint {
                by,
                from: None,
                restore: Some(key),
            },
        );
        let mtime = self.workspace.write_bytes(&path, &bytes)?;
        self.rescan(vec![path.clone()]).await?;
        Ok((path, mtime))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actor(id: &str) -> Actor {
        Actor {
            id: id.into(),
            name: id.into(),
            kind: ActorKind::Member,
        }
    }

    #[test]
    fn carried_actor_is_seen_inside_the_scope_only() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            assert_eq!(current(), None);
            let seen = acting(actor("ana"), async { current() }).await;
            assert_eq!(seen, Some(actor("ana")));
            assert_eq!(current(), None);
        });
    }

    #[test]
    fn hint_lookup_prefers_the_latest_intent() {
        let pending = vec![
            Pending {
                id: 1,
                path: "a.md".into(),
                hint: Hint::by(Some(actor("ana"))),
            },
            Pending {
                id: 2,
                path: "a.md".into(),
                hint: Hint::by(Some(actor("bo"))),
            },
        ];
        assert_eq!(hint_at(&pending, "a.md").by, Some(actor("bo")));
        assert!(hint_at(&pending, "b.md").by.is_none());
    }

    #[test]
    fn a_torn_last_line_loses_only_itself() {
        use std::io::Write;
        use store::{Fact, Rec, Store};

        let dir = tempfile::tempdir().unwrap();
        let file = |key: &str, path: &str| Rec::File {
            key: key.into(),
            path: path.into(),
            fact: Some(Fact {
                ino: 1,
                size: 1,
                mtime: 1,
                hash: None,
            }),
        };
        {
            let mut store = Store::open(dir.path()).unwrap();
            store.commit(vec![file("k1", "a.md")]).unwrap();
            store.commit(vec![file("k2", "b.md")]).unwrap();
        }
        // A write that stopped halfway: its line never got its end.
        let mut log = std::fs::OpenOptions::new()
            .append(true)
            .open(dir.path().join("log.jsonl"))
            .unwrap();
        log.write_all(br#"[{"t":"file","key":"k3","path":"c.md""#)
            .unwrap();
        drop(log);

        let mut store = Store::open(dir.path()).unwrap();
        assert!(store.state.files.contains_key("a.md"));
        assert!(store.state.files.contains_key("b.md"));
        assert!(!store.state.files.contains_key("c.md"));
        // The next write starts a line of its own, and survives a reopen.
        store.commit(vec![file("k4", "d.md")]).unwrap();
        drop(store);
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.state.files.len(), 3);
        assert!(store.state.files.contains_key("d.md"));
    }
}
