//! Connectors: a folder of a workspace and a folder of an outside store, kept in step by a
//! plugin that only lists the store and moves single files.
//!
//! A pass lists both sides and decides per path from the local content hash, the store's
//! version and what the last pass recorded (see [`decide`]). A change on one side goes to the
//! other. A file changed on both sides keeps both versions: the store's is saved beside it as
//! `Name (conflict <plugin> <when>).ext`. A deletion gives way to a change. What comes in
//! goes through the session's own file layer, so it has its place in the history, and what is
//! deleted goes to the trash.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path as FsPath;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use otake_core::history::acting;
use otake_core::remote::{conflict_name, FileState};
use otake_core::session::{Event, Session};
use otake_core::{now_ms, paths, Error};
use otake_plugin::protocol::{Entry, RemoteFolder, Stored};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::broadcast::error::TryRecvError;

use super::{auth, Live, Local};
use crate::http::{Admin, Api, ApiError, App, Ws};
use crate::state::AppState;
use crate::storage::lock;

/// Changes in a workspace wait this long before their pass, so that a burst of them is one.
const QUIET: Duration = Duration::from_secs(3);
/// The store is looked at this often even when nothing changed here.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// How often the worker looks at the links.
const TICK: Duration = Duration::from_secs(2);
/// How often a running pass says how many files are left.
const SAY_EVERY: Duration = Duration::from_secs(1);

/// A folder of a workspace joined to a folder of the outside store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub id: String,
    /// The folder of the workspace; `""` is all of it.
    pub folder: String,
    pub remote: RemoteFolder,
    pub created: i64,
}

impl Link {
    /// The link as the plugin is told about it.
    fn wire(&self) -> Value {
        json!({"id": self.id, "folder": self.folder, "remote": self.remote})
    }

    /// The workspace path of a path of the link.
    fn local(&self, rel: &str) -> String {
        paths::join(&self.folder, rel)
    }
}

// ----- what a pass decides ----------------------------------------------

/// What a pass recorded about a file the last time it handled it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Seen {
    /// The content here then.
    hash: String,
    /// The store's version then.
    version: String,
    /// The store's name for the file.
    id: String,
}

/// What a pass does with one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Keep,
    /// Send the local file; the store's file becomes the local content.
    Upload,
    /// Fetch the store's file into the workspace.
    Download,
    /// Deleted in the store: move the local file to the workspace's trash.
    Trash,
    /// Deleted here: remove the file from the store.
    DeleteRemote,
    /// Changed on both sides: keep the store's version beside the local one.
    Conflict,
    /// Both sides hold the same content already: only write that down.
    Record,
    /// Gone on both sides: forget what was recorded.
    Forget,
}

/// What a pass does with one path, from the local content hash, the store's entry and what
/// the last pass recorded. An entry that is read-only is fetched and never sent or removed.
fn decide(local: Option<&str>, remote: Option<&Entry>, seen: Option<&Seen>) -> Step {
    let local_changed = match (local, seen) {
        (Some(hash), Some(seen)) => hash != seen.hash,
        (Some(_), None) => true,
        (None, _) => false,
    };
    let remote_changed = match (remote, seen) {
        (Some(entry), Some(seen)) => entry.version != seen.version,
        (Some(_), None) => true,
        (None, _) => false,
    };
    let read_only = remote.is_some_and(|entry| entry.read_only);
    match (local, remote) {
        (None, None) => Step::Forget,
        (Some(_), None) if seen.is_none() || local_changed => Step::Upload,
        (Some(_), None) => Step::Trash,
        (None, Some(_)) if seen.is_none() || remote_changed => Step::Download,
        // Deleted here, and the store does not take deletions of it: it stays away here
        // until the store has a newer one.
        (None, Some(_)) if read_only => Step::Keep,
        (None, Some(_)) => Step::DeleteRemote,
        (Some(hash), Some(entry)) => match (local_changed, remote_changed) {
            (false, false) => Step::Keep,
            (true, false) if read_only => Step::Keep,
            (true, false) => Step::Upload,
            (false, true) => Step::Download,
            (true, true) if entry.sha256.as_deref() == Some(hash) => Step::Record,
            (true, true) => Step::Conflict,
        },
    }
}

/// One thing a pass does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Task {
    /// What [`decide`] says for one path.
    Step(String, Step),
    /// Renamed or moved here: the store's file gets the new path and stays the file it was.
    RenameThere { from: String, to: String },
    /// Renamed or moved in the store: the file here follows.
    RenameHere { from: String, to: String },
}

impl Task {
    /// The path the file has when the task is done.
    fn path(&self) -> &str {
        match self {
            Task::Step(path, _) => path,
            Task::RenameThere { to, .. } | Task::RenameHere { to, .. } => to,
        }
    }
}

/// The plan of a pass, with one file under two paths seen as a rename instead of a deletion
/// and a new file. Here a file is known by its content: gone from a path the store still
/// has unchanged, and new at a path neither side knew. In the store it is known by its id:
/// gone from a path that is unchanged here, and new at another. Everything else stays what
/// [`decide`] said.
fn renames(
    plan: Vec<(String, Step)>,
    local: &BTreeMap<String, FileState>,
    remote: &BTreeMap<String, Entry>,
    seen: &BTreeMap<String, Seen>,
) -> Vec<Task> {
    let mut gone_here: Vec<(&str, &str)> = plan
        .iter()
        .filter(|(_, step)| *step == Step::DeleteRemote)
        .filter_map(|(path, _)| Some((path.as_str(), seen.get(path)?.hash.as_str())))
        .collect();
    let mut gone_there: HashMap<&str, &str> = plan
        .iter()
        .filter(|(_, step)| *step == Step::Trash)
        .filter_map(|(path, _)| Some((seen.get(path)?.id.as_str(), path.as_str())))
        .collect();
    // By the new path, and the old paths they take out of the plan.
    let mut renamed: HashMap<String, Task> = HashMap::new();
    let mut old: BTreeSet<String> = BTreeSet::new();
    for (path, step) in &plan {
        if seen.contains_key(path) {
            continue;
        }
        let from = match step {
            Step::Upload if !remote.contains_key(path) => local.get(path).and_then(|file| {
                let same = |old: &(&str, &str)| old.1 == file.hash;
                // Of several files with this content, the one that kept its name.
                let at = gone_here
                    .iter()
                    .position(|old| same(old) && paths::name(old.0) == paths::name(path))
                    .or_else(|| gone_here.iter().position(same))?;
                Some((gone_here.remove(at).0, true))
            }),
            Step::Download if !local.contains_key(path) => remote
                .get(path)
                .and_then(|entry| gone_there.remove(entry.id.as_str()))
                .map(|from| (from, false)),
            _ => None,
        };
        if let Some((from, here)) = from {
            let (from, to) = (from.to_owned(), path.clone());
            old.insert(from.clone());
            let task = if here {
                Task::RenameThere { from, to }
            } else {
                Task::RenameHere { from, to }
            };
            renamed.insert(path.clone(), task);
        }
    }
    plan.into_iter()
        .filter(|(path, _)| !old.contains(path))
        .map(|(path, step)| match renamed.remove(&path) {
            Some(task) => task,
            None => Task::Step(path, step),
        })
        .collect()
}

// ----- the ledger ---------------------------------------------------------

/// What the passes of one link have recorded, kept beside the plugin's other files of the
/// workspace.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Ledger {
    /// Per path of the link.
    files: BTreeMap<String, Seen>,
    /// Unix milliseconds of the last pass that finished.
    last_sync: Option<i64>,
}

impl Ledger {
    fn file(link: &str) -> String {
        format!("link-{link}.json")
    }

    /// An unreadable file counts as none: every path is then decided as a first sync, which
    /// loses nothing.
    fn load(dir: &FsPath, link: &str) -> Ledger {
        std::fs::read(dir.join(Ledger::file(link)))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Written through a temporary file, so that an interrupted save keeps the previous one.
    fn save(&self, dir: &FsPath, link: &str) -> Result<(), Error> {
        let staged = dir.join(format!("{}.tmp", Ledger::file(link)));
        let bytes = serde_json::to_vec(self).map_err(|e| Error::internal(e.to_string()))?;
        std::fs::write(&staged, bytes)?;
        Ok(std::fs::rename(staged, dir.join(Ledger::file(link)))?)
    }
}

// ----- passes -------------------------------------------------------------

#[derive(Debug, Clone)]
struct Progress {
    state: &'static str,
    pending: usize,
    message: Option<String>,
}

impl Default for Progress {
    fn default() -> Progress {
        Progress {
            state: "idle",
            pending: 0,
            message: None,
        }
    }
}

struct Feed {
    session: Weak<Session>,
    events: tokio::sync::broadcast::Receiver<Event>,
}

#[derive(Default)]
struct Queue {
    requested: bool,
    /// When the workspace last changed and no pass has started since.
    changed: Option<Instant>,
    last_pass: Option<Instant>,
    running: bool,
}

/// The sync state of one link.
#[derive(Default)]
pub struct Slot {
    run: Arc<tokio::sync::Mutex<()>>,
    progress: Mutex<Progress>,
    queue: Mutex<Queue>,
    feed: Mutex<Option<Feed>>,
}

impl Slot {
    /// Make the slot follow `session`: a reopened workspace has a new session and new events.
    fn follow(&self, session: &Arc<Session>) {
        let mut feed = lock(&self.feed);
        let open = feed
            .as_ref()
            .and_then(|feed| feed.session.upgrade())
            .is_some_and(|open| Arc::ptr_eq(&open, session));
        if !open {
            *feed = Some(Feed {
                session: Arc::downgrade(session),
                events: session.subscribe(),
            });
        }
    }

    fn read_changes(&self, queue: &mut Queue) {
        let mut feed = lock(&self.feed);
        let Some(feed) = feed.as_mut() else {
            return;
        };
        loop {
            match feed.events.try_recv() {
                Ok(Event::Tree | Event::File { .. }) | Err(TryRecvError::Lagged(_)) => {
                    queue.changed = Some(Instant::now());
                }
                Ok(_) => {}
                Err(TryRecvError::Empty | TryRecvError::Closed) => return,
            }
        }
    }

    fn set_progress(&self, state: &'static str, pending: usize, message: Option<String>) {
        *lock(&self.progress) = Progress {
            state,
            pending,
            message,
        };
    }

    /// Whether a pass is due now; if so it is marked as running.
    fn due(&self) -> bool {
        let mut queue = lock(&self.queue);
        self.read_changes(&mut queue);
        if queue.running {
            return false;
        }
        let now = Instant::now();
        let due = queue.requested
            || queue
                .changed
                .is_some_and(|changed| now.duration_since(changed) >= QUIET)
            || queue
                .last_pass
                .is_none_or(|last| now.duration_since(last) >= EVERY);
        if due {
            queue.running = true;
            queue.requested = false;
            queue.changed = None;
        }
        due
    }
}

/// The sync state of every link that was looked at since this Otake started, by workspace,
/// plugin and link.
#[derive(Default)]
pub struct Links {
    slots: Mutex<HashMap<(String, String, String), Arc<Slot>>>,
}

impl Links {
    fn slot(&self, session: &Arc<Session>, plugin: &str, link: &str) -> Arc<Slot> {
        let key = (session.id(), plugin.to_owned(), link.to_owned());
        let slot = lock(&self.slots).entry(key).or_default().clone();
        slot.follow(session);
        slot
    }

    fn forget(&self, workspace: &str, plugin: &str, link: &str) {
        lock(&self.slots).remove(&(workspace.to_owned(), plugin.to_owned(), link.to_owned()));
    }
}

/// Whether the connectors of this workspace run here. A workspace linked to an Otake server
/// leaves them to the server: there the files meet, and one side talking to the store is
/// enough.
pub(super) fn runs_here(session: &Session) -> bool {
    session.remote_status()["linked"] != json!(true)
}

/// Runs for as long as the state lives: starts the passes that are due.
pub async fn worker(state: Weak<AppState>) {
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let Some(state) = state.upgrade() else { return };
        let connectors: Vec<String> = state
            .plugins
            .installed()
            .iter()
            .filter(|plugin| plugin.manifest.provides.connector)
            .map(|plugin| plugin.manifest.id.clone())
            .collect();
        if connectors.is_empty() {
            continue;
        }
        for session in state.open_sessions().await {
            if !runs_here(&session) {
                continue;
            }
            for plugin in &connectors {
                let local = Local::load(&session, plugin);
                if !local.enabled {
                    continue;
                }
                for link in local.links {
                    let slot = state.plugins.links.slot(&session, plugin, &link.id);
                    if slot.due() {
                        tokio::spawn(run(
                            state.clone(),
                            session.clone(),
                            plugin.clone(),
                            link,
                            slot,
                        ));
                    }
                }
            }
        }
    }
}

/// One pass, and its outcome in the status of the link.
async fn run(
    state: Arc<AppState>,
    session: Arc<Session>,
    plugin: String,
    link: Link,
    slot: Arc<Slot>,
) {
    let _running = Arc::clone(&slot.run).lock_owned().await;
    slot.set_progress("syncing", 0, None);
    session.announce_plugins();
    match pass(&state, &session, &plugin, &link, &slot).await {
        Ok(left) if left.is_empty() => slot.set_progress("idle", 0, None),
        // In step but for these: said with the link, and tried again by every pass.
        Ok(left) => {
            let message = match left.len() {
                1 => format!("One file was left out. {}", left[0]),
                n => format!("{n} files were left out. The first: {}", left[0]),
            };
            slot.set_progress("idle", 0, Some(message));
        }
        Err(e) => {
            tracing::warn!(
                "the sync of {} with {plugin} failed: {e}",
                session.workspace().name()
            );
            slot.set_progress("failed", 0, Some(e.to_string()));
        }
    }
    session.announce_plugins();
    let mut queue = lock(&slot.queue);
    queue.running = false;
    queue.last_pass = Some(Instant::now());
}

fn parsed<T: for<'de> Deserialize<'de>>(value: Value, what: &str) -> Result<T, Error> {
    serde_json::from_value(value)
        .map_err(|e| Error::unavailable(format!("the plugin's answer to {what} is not right: {e}")))
}

/// Bring the store's folder and the workspace's folder in step: list both, decide per path,
/// carry out the decisions in order. The first step that fails ends the pass; what a step
/// finished stays finished, and what it did not is decided again by the next pass.
pub(super) async fn pass(
    state: &AppState,
    session: &Arc<Session>,
    plugin: &str,
    link: &Link,
    slot: &Slot,
) -> Result<Vec<String>, Error> {
    let live = state.plugins.live(state, session, plugin)?;
    let dir = Local::dir(session, plugin);
    if live.manifest.auth.oauth.is_some() && auth::Account::load(&dir).is_none() {
        return Err(Error::unavailable("Sign in to sync this folder."));
    }
    let mut ledger = Ledger::load(&dir, &link.id);

    let listed = live
        .call("connector.list", json!({"link": link.wire()}))
        .await?;
    let entries: Vec<Entry> = parsed(listed["entries"].clone(), "connector.list")?;
    let mut remote: BTreeMap<String, Entry> = BTreeMap::new();
    for entry in entries {
        // What the workspace could not hold is not synced; of two files with one path the
        // first one listed is the file.
        let sound = paths::normalize_entry(&entry.path).is_ok_and(|path| path == entry.path);
        if sound && !remote.contains_key(&entry.path) {
            remote.insert(entry.path.clone(), entry);
        }
    }
    let prefix = if link.folder.is_empty() {
        String::new()
    } else {
        format!("{}/", link.folder)
    };
    let local: BTreeMap<String, FileState> = session
        .sync_manifest()
        .await?
        .into_iter()
        .filter_map(|file| Some((file.path.strip_prefix(&prefix)?.to_owned(), file)))
        .collect();

    let plan: Vec<(String, Step)> = {
        let every: BTreeSet<&String> = local
            .keys()
            .chain(remote.keys())
            .chain(ledger.files.keys())
            .collect();
        every
            .into_iter()
            .filter_map(|path| {
                let step = decide(
                    local.get(path).map(|file| file.hash.as_str()),
                    remote.get(path),
                    ledger.files.get(path),
                );
                (step != Step::Keep).then(|| (path.clone(), step))
            })
            .collect()
    };
    let plan = renames(plan, &local, &remote, &ledger.files);
    let total = plan.len();
    slot.set_progress("syncing", total, None);
    // What is left is said as it shrinks, not only at the start and the end of the pass.
    if total > 0 {
        session.announce_plugins();
    }
    let mut said = std::time::Instant::now();
    let mover = Mover {
        live: &live,
        session,
        link,
    };
    let mut left = Vec::new();
    for (done, task) in plan.into_iter().enumerate() {
        let carried = match &task {
            Task::Step(path, step) => {
                mover
                    .carry_out(*step, path, local.get(path), remote.get(path), &mut ledger)
                    .await
            }
            Task::RenameThere { from, to } => {
                mover
                    .rename_there(from, to, local.get(to), remote.get(from), &mut ledger)
                    .await
            }
            Task::RenameHere { from, to } => {
                mover
                    .rename_here(from, to, local.get(from), remote.get(to), &mut ledger)
                    .await
            }
        };
        match carried {
            Ok(()) => {}
            // Changed on one side while the pass ran: the next pass decides with what is
            // there then.
            Err(Error::Conflict(_)) => {}
            // The store will not give or take this one file (too large to export, a name it
            // refuses): the others are not held up by it.
            Err(e @ (Error::Invalid(_) | Error::NotFound(_))) => {
                left.push(format!("{}: {e}", task.path()));
            }
            Err(e) => return Err(e),
        }
        slot.set_progress("syncing", total - done - 1, None);
        if said.elapsed() >= SAY_EVERY {
            session.announce_plugins();
            said = std::time::Instant::now();
        }
        ledger.save(&dir, &link.id)?;
    }
    ledger.last_sync = Some(now_ms());
    ledger.save(&dir, &link.id)?;
    Ok(left)
}

fn seen(hash: &str, entry: &Entry) -> Seen {
    Seen {
        hash: hash.to_owned(),
        version: entry.version.clone(),
        id: entry.id.clone(),
    }
}

/// Moves single files between the workspace and the store, by way of the plugin.
struct Mover<'a> {
    live: &'a Live,
    session: &'a Arc<Session>,
    link: &'a Link,
}

impl Mover<'_> {
    /// Carries out what a pass decided for one path, and writes down what the two sides hold
    /// afterwards.
    async fn carry_out(
        &self,
        step: Step,
        path: &str,
        local: Option<&FileState>,
        remote: Option<&Entry>,
        ledger: &mut Ledger,
    ) -> Result<(), Error> {
        let here = || local.ok_or_else(|| Error::internal("a step without its file"));
        let there = || remote.ok_or_else(|| Error::internal("a step without its entry"));
        let sent = |file: &FileState, stored: Stored| Seen {
            hash: file.hash.clone(),
            version: stored.version,
            id: stored.id,
        };
        match step {
            Step::Upload => {
                let file = here()?;
                let stored = self.upload(path, file, remote).await?;
                ledger.files.insert(path.to_owned(), sent(file, stored));
            }
            Step::Download => {
                let entry = there()?;
                let base = local.map_or("", |file| file.hash.as_str());
                let stored = self.download(entry, &self.link.local(path), base).await?;
                ledger
                    .files
                    .insert(path.to_owned(), seen(&stored.hash, entry));
            }
            Step::Trash => {
                let base = ledger
                    .files
                    .get(path)
                    .map(|seen| seen.hash.clone())
                    .unwrap_or_default();
                acting(
                    self.live.actor(),
                    self.session.sync_remove(&self.link.local(path), &base),
                )
                .await?;
                ledger.files.remove(path);
            }
            Step::DeleteRemote => {
                let removed = self
                    .live
                    .call(
                        "connector.remove",
                        json!({"link": self.link.wire(), "entry": there()?}),
                    )
                    .await;
                match removed {
                    // Gone there already is what was wanted.
                    Ok(_) | Err(Error::NotFound(_)) => {
                        ledger.files.remove(path);
                    }
                    Err(e) => return Err(e),
                }
            }
            Step::Conflict => {
                // The store's version is kept beside the local one, under a name that says
                // where it is from. The local one then is the file, here and there.
                let (file, entry) = (here()?, there()?);
                let when = chrono::Local::now().format("%Y-%m-%d %H%M%S").to_string();
                let name = conflict_name(paths::name(path), &self.live.manifest.name, &when);
                let copy = paths::join(paths::parent(path), &name);
                self.download(entry, &self.link.local(&copy), "").await?;
                if entry.read_only {
                    ledger
                        .files
                        .insert(path.to_owned(), seen(&file.hash, entry));
                } else {
                    let stored = self.upload(path, file, Some(entry)).await?;
                    ledger.files.insert(path.to_owned(), sent(file, stored));
                }
            }
            Step::Record => {
                ledger
                    .files
                    .insert(path.to_owned(), seen(&here()?.hash, there()?));
            }
            Step::Forget => {
                ledger.files.remove(path);
            }
            Step::Keep => {}
        }
        Ok(())
    }

    /// Gives the store's file at `from` the path `to`, where the file here is now. A plugin
    /// or a store that cannot rename gets the file sent to its new path and the old one
    /// removed, as before there were renames.
    async fn rename_there(
        &self,
        from: &str,
        to: &str,
        file: Option<&FileState>,
        entry: Option<&Entry>,
        ledger: &mut Ledger,
    ) -> Result<(), Error> {
        let (Some(file), Some(entry)) = (file, entry) else {
            return Err(Error::internal("a rename without its file"));
        };
        let renamed = self
            .live
            .call(
                "connector.rename",
                json!({"link": self.link.wire(), "entry": entry, "to": to}),
            )
            .await;
        match renamed {
            Ok(stored) => {
                let stored: Stored = parsed(stored, "connector.rename")?;
                ledger.files.remove(from);
                ledger.files.insert(
                    to.to_owned(),
                    Seen {
                        hash: file.hash.clone(),
                        version: stored.version,
                        id: stored.id,
                    },
                );
                Ok(())
            }
            Err(Error::Invalid(_) | Error::NotFound(_)) => {
                self.carry_out(Step::Upload, to, Some(file), None, ledger)
                    .await?;
                self.carry_out(Step::DeleteRemote, from, None, Some(entry), ledger)
                    .await
            }
            Err(e) => Err(e),
        }
    }

    /// Gives the file here at `from` the path `to`, where the store's file is now, and with
    /// it the links of the notes that pointed at it. When the store's file also changed, its
    /// content follows. A file that cannot be renamed here (a note that would lose its
    /// extension, a name that is taken) is fetched to its new path and the old one trashed.
    async fn rename_here(
        &self,
        from: &str,
        to: &str,
        file: Option<&FileState>,
        entry: Option<&Entry>,
        ledger: &mut Ledger,
    ) -> Result<(), Error> {
        let (Some(file), Some(entry), Some(was)) = (file, entry, ledger.files.get(from).cloned())
        else {
            return Err(Error::internal("a rename without its file"));
        };
        let moved = acting(
            self.live.actor(),
            self.session
                .move_entry(&self.link.local(from), &self.link.local(to)),
        )
        .await;
        match moved {
            Ok(_) => {
                ledger.files.remove(from);
                // Written down as it is now, so that a fetch that fails is made again.
                ledger.files.insert(
                    to.to_owned(),
                    Seen {
                        hash: file.hash.clone(),
                        ..was.clone()
                    },
                );
                if entry.version != was.version {
                    let stored = self
                        .download(entry, &self.link.local(to), &file.hash)
                        .await?;
                    ledger
                        .files
                        .insert(to.to_owned(), seen(&stored.hash, entry));
                }
                Ok(())
            }
            Err(Error::Invalid(_) | Error::NotFound(_) | Error::Conflict(_)) => {
                self.carry_out(Step::Download, to, None, Some(entry), ledger)
                    .await?;
                self.carry_out(Step::Trash, from, Some(file), None, ledger)
                    .await
            }
            Err(e) => Err(e),
        }
    }

    /// Sends the local file at `path` of the link, in place of `entry` when there is one.
    async fn upload(
        &self,
        path: &str,
        file: &FileState,
        entry: Option<&Entry>,
    ) -> Result<Stored, Error> {
        let abs = self.session.workspace().abs(&file.path)?;
        let lent = self.live.lend(abs);
        let stored = self
            .live
            .call(
                "connector.store",
                json!({
                    "link": self.link.wire(),
                    "upload": {
                        "path": path,
                        "from": lent.name(),
                        "size": file.size,
                        "id": entry.map(|entry| &entry.id),
                        "base": entry.map(|entry| &entry.version),
                    },
                }),
            )
            .await?;
        parsed(stored, "connector.store")
    }

    /// Fetches `entry` and installs it at the workspace path `to` when the content there
    /// still is `base` (`""`: nothing).
    async fn download(&self, entry: &Entry, to: &str, base: &str) -> Result<FileState, Error> {
        let staged = self.session.workspace().temp_path()?;
        let lent = self.live.lend(staged.clone());
        let fetched = self
            .live
            .call(
                "connector.fetch",
                json!({"link": self.link.wire(), "entry": entry, "to": lent.name()}),
            )
            .await;
        drop(lent);
        if let Err(e) = fetched {
            let _ = tokio::fs::remove_file(&staged).await;
            return Err(e);
        }
        if !staged.is_file() {
            return Err(Error::unavailable(format!(
                "the plugin fetched nothing for {}",
                entry.path
            )));
        }
        acting(
            self.live.actor(),
            self.session.sync_store(to, base, &staged),
        )
        .await
    }
}

// ----- the API --------------------------------------------------------------

/// The links of a plugin in a workspace, with what their sync is doing.
pub(super) fn links_json(
    state: &AppState,
    session: &Arc<Session>,
    plugin: &str,
    local: &Local,
) -> Value {
    let dir = Local::dir(session, plugin);
    let here = runs_here(session);
    let links: Vec<Value> = local
        .links
        .iter()
        .map(|link| {
            let progress =
                lock(&state.plugins.links.slot(session, plugin, &link.id).progress).clone();
            json!({
                "id": link.id,
                "folder": link.folder,
                "remote": link.remote,
                "state": if here { progress.state } else { "elsewhere" },
                "pending": progress.pending,
                "message": progress.message,
                "last_sync": Ledger::load(&dir, &link.id).last_sync,
            })
        })
        .collect();
    json!(links)
}

fn plugin_of(params: &BTreeMap<String, String>) -> String {
    params.get("plugin").cloned().unwrap_or_default()
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct BrowseQuery {
    parent: Option<String>,
}

/// `GET /api/w/{id}/plugins/{plugin}/browse`: the folders of the store, to choose one from.
pub(super) async fn browse(
    State(state): App,
    _: Admin,
    Ws(session): Ws,
    Path(params): Path<BTreeMap<String, String>>,
    Query(query): Query<BrowseQuery>,
) -> Api {
    let live = state.plugins.live(&state, &session, &plugin_of(&params))?;
    let answer = live
        .call("connector.browse", json!({"parent": query.parent}))
        .await?;
    let folders: Vec<RemoteFolder> = parsed(answer["folders"].clone(), "connector.browse")?;
    Ok(Json(json!({"folders": folders})))
}

#[derive(Deserialize)]
pub(super) struct FindQuery {
    address: String,
}

/// `GET /api/w/{id}/plugins/{plugin}/find?address=`: the folder of the store at an address a
/// person pasted, a link copied from the store's own app or the store's id of the folder.
pub(super) async fn find(
    State(state): App,
    _: Admin,
    Ws(session): Ws,
    Path(params): Path<BTreeMap<String, String>>,
    Query(query): Query<FindQuery>,
) -> Api {
    let address = query.address.trim();
    if address.is_empty() || address.len() > 2048 {
        return Err(ApiError::invalid(
            "give the link or the id of a folder of the store",
        ));
    }
    let live = state.plugins.live(&state, &session, &plugin_of(&params))?;
    let answer = live
        .call("connector.find", json!({"address": address}))
        .await?;
    let folder: RemoteFolder = parsed(answer["folder"].clone(), "connector.find")?;
    Ok(Json(json!(folder)))
}

#[derive(Deserialize)]
pub(super) struct LinkBody {
    /// The folder of the workspace; it is made when it is not there.
    folder: String,
    remote: RemoteFolder,
}

/// `POST /api/w/{id}/plugins/{plugin}/links`: joins a folder here to a folder there.
pub(super) async fn link_create(
    State(state): App,
    _: Admin,
    Ws(session): Ws,
    Path(params): Path<BTreeMap<String, String>>,
    Json(body): Json<LinkBody>,
) -> Api<(StatusCode, Json<Value>)> {
    let plugin = plugin_of(&params);
    let installed = state.plugins.store()?.get(&plugin)?;
    if !installed.manifest.provides.connector {
        return Err(ApiError::invalid(format!(
            "{} does not sync folders",
            installed.manifest.name
        )));
    }
    if body.remote.container {
        return Err(ApiError::invalid(format!(
            "{} only holds folders: open it and choose one inside",
            body.remote.name
        )));
    }
    let folder = paths::normalize(&body.folder)?;
    let mut local = Local::load(&session, &plugin);
    if !local.enabled {
        return Err(Error::conflict(format!(
            "switch {} on in this workspace first",
            installed.manifest.name
        ))
        .into());
    }
    // Two links over the same files would each sync what the other brought.
    let within = |outer: &str, inner: &str| {
        outer.is_empty() || inner == outer || inner.starts_with(&format!("{outer}/"))
    };
    if let Some(other) = local
        .links
        .iter()
        .find(|link| within(&link.folder, &folder) || within(&folder, &link.folder))
    {
        return Err(Error::conflict(format!(
            "{} is linked already, with {}",
            if other.folder.is_empty() {
                "the workspace"
            } else {
                other.folder.as_str()
            },
            other.remote.name
        ))
        .into());
    }
    if !folder.is_empty() && !session.workspace().abs(&folder)?.is_dir() {
        session.create_folder(&folder).await?;
    }
    let link = Link {
        id: uuid::Uuid::new_v4().simple().to_string()[..12].to_owned(),
        folder,
        remote: body.remote,
        created: now_ms(),
    };
    local.links.push(link.clone());
    local.save(&session, &plugin)?;
    // The instance was started without this folder in its hands.
    state.plugins.stop(&plugin, Some(&session.id()));
    lock(&state.plugins.links.slot(&session, &plugin, &link.id).queue).requested = true;
    session.announce_plugins();
    Ok((StatusCode::CREATED, Json(json!(link))))
}

/// `DELETE /api/w/{id}/plugins/{plugin}/links/{link}`: the two folders go their own ways.
/// The files stay on both sides.
pub(super) async fn link_delete(
    State(state): App,
    _: Admin,
    Ws(session): Ws,
    Path(params): Path<BTreeMap<String, String>>,
) -> Api<StatusCode> {
    let plugin = plugin_of(&params);
    let id = params.get("link").cloned().unwrap_or_default();
    let mut local = Local::load(&session, &plugin);
    let before = local.links.len();
    local.links.retain(|link| link.id != id);
    if local.links.len() == before {
        return Err(Error::not_found("no such link").into());
    }
    local.save(&session, &plugin)?;
    let slot = state.plugins.links.slot(&session, &plugin, &id);
    // A pass that is running finishes its step first.
    let _idle = Arc::clone(&slot.run).lock_owned().await;
    let _ = std::fs::remove_file(Local::dir(&session, &plugin).join(Ledger::file(&id)));
    state.plugins.links.forget(&session.id(), &plugin, &id);
    state.plugins.stop(&plugin, Some(&session.id()));
    session.announce_plugins();
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/w/{id}/plugins/{plugin}/sync`: a pass of every link as soon as the worker
/// looks next.
pub(super) async fn sync_now(
    State(state): App,
    Ws(session): Ws,
    Path(params): Path<BTreeMap<String, String>>,
) -> Api<StatusCode> {
    let plugin = plugin_of(&params);
    for link in Local::load(&session, &plugin).links {
        lock(&state.plugins.links.slot(&session, &plugin, &link.id).queue).requested = true;
    }
    Ok(StatusCode::ACCEPTED)
}

/// How long a sync someone asked for is waited for before the answer says it goes on.
const ASKED_WAIT: Duration = Duration::from_secs(90);

/// A sync a caller asked for and waits for (an agent, through the plugin's `sync` tool):
/// every link of the plugin gets a pass now, and the answer says how each stands when its
/// pass is over. A pass that takes longer goes on by itself.
pub(super) async fn sync_for(
    state: &Arc<AppState>,
    session: &Arc<Session>,
    plugin: &str,
    name: &str,
) -> Result<String, Error> {
    let links = Local::load(session, plugin).links;
    if links.is_empty() {
        return Ok(format!(
            "No folder of this workspace is linked with {name} yet. An admin links one under Settings, Plugins."
        ));
    }
    if !runs_here(session) {
        return Ok(format!(
            "This workspace is linked to an Otake server, which keeps its folders in step with {name}. Ask for the sync there."
        ));
    }
    let mut lines = Vec::new();
    for link in links {
        let slot = state.plugins.links.slot(session, plugin, &link.id);
        {
            let mut queue = lock(&slot.queue);
            queue.requested = false;
            queue.changed = None;
            queue.running = true;
        }
        // Spawned, so that a caller who stops waiting does not cut a pass in half.
        let pass = tokio::spawn(run(
            state.clone(),
            session.clone(),
            plugin.to_owned(),
            link.clone(),
            slot.clone(),
        ));
        let finished = tokio::time::timeout(ASKED_WAIT, pass).await.is_ok();
        let progress = lock(&slot.progress).clone();
        let folder = if link.folder.is_empty() {
            "The workspace"
        } else {
            link.folder.as_str()
        };
        let stands = match (finished, progress.state, progress.message) {
            (false, _, _) => "still syncing; it goes on by itself".to_owned(),
            (true, "failed", message) => format!(
                "the sync failed: {}",
                message.unwrap_or_else(|| "no reason given".to_owned())
            ),
            (true, _, Some(message)) => format!("in step. {message}"),
            (true, _, None) => "in step".to_owned(),
        };
        lines.push(format!("{folder} and {}: {stands}", link.remote.name));
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(version: &str, sha256: Option<&str>, read_only: bool) -> Entry {
        Entry {
            id: "id-1".into(),
            path: "a.md".into(),
            version: version.into(),
            sha256: sha256.map(str::to_owned),
            size: 1,
            modified: 0,
            read_only,
        }
    }

    fn was(hash: &str, version: &str) -> Seen {
        Seen {
            hash: hash.into(),
            version: version.into(),
            id: "id-1".into(),
        }
    }

    #[test]
    fn a_change_on_one_side_goes_to_the_other() {
        let seen = was("h1", "v1");
        assert_eq!(
            decide(Some("h1"), Some(&entry("v1", None, false)), Some(&seen)),
            Step::Keep
        );
        assert_eq!(
            decide(Some("h2"), Some(&entry("v1", None, false)), Some(&seen)),
            Step::Upload
        );
        assert_eq!(
            decide(Some("h1"), Some(&entry("v2", None, false)), Some(&seen)),
            Step::Download
        );
        // New on one side.
        assert_eq!(decide(Some("h1"), None, None), Step::Upload);
        assert_eq!(
            decide(None, Some(&entry("v1", None, false)), None),
            Step::Download
        );
    }

    #[test]
    fn a_deletion_gives_way_to_a_change() {
        let seen = was("h1", "v1");
        assert_eq!(decide(Some("h1"), None, Some(&seen)), Step::Trash);
        assert_eq!(
            decide(None, Some(&entry("v1", None, false)), Some(&seen)),
            Step::DeleteRemote
        );
        // Edited on the side that still has it: the edit is kept, not deleted.
        assert_eq!(decide(Some("h2"), None, Some(&seen)), Step::Upload);
        assert_eq!(
            decide(None, Some(&entry("v2", None, false)), Some(&seen)),
            Step::Download
        );
        assert_eq!(decide(None, None, Some(&seen)), Step::Forget);
    }

    #[test]
    fn a_change_on_both_sides_keeps_both_unless_they_are_the_same() {
        let seen = was("h1", "v1");
        assert_eq!(
            decide(Some("h2"), Some(&entry("v2", None, false)), Some(&seen)),
            Step::Conflict
        );
        assert_eq!(
            decide(
                Some("h2"),
                Some(&entry("v2", Some("h3"), false)),
                Some(&seen)
            ),
            Step::Conflict
        );
        assert_eq!(
            decide(
                Some("h2"),
                Some(&entry("v2", Some("h2"), false)),
                Some(&seen)
            ),
            Step::Record
        );
        // A first sync that finds a file on both sides.
        assert_eq!(
            decide(Some("h1"), Some(&entry("v1", None, false)), None),
            Step::Conflict
        );
        assert_eq!(
            decide(Some("h1"), Some(&entry("v1", Some("h1"), false)), None),
            Step::Record
        );
    }

    #[test]
    fn what_is_read_only_is_fetched_and_never_sent_or_removed() {
        let seen = was("h1", "v1");
        assert_eq!(
            decide(None, Some(&entry("v1", None, true)), None),
            Step::Download
        );
        assert_eq!(
            decide(Some("h1"), Some(&entry("v2", None, true)), Some(&seen)),
            Step::Download
        );
        // Edited or deleted here: the store is left alone.
        assert_eq!(
            decide(Some("h2"), Some(&entry("v1", None, true)), Some(&seen)),
            Step::Keep
        );
        assert_eq!(
            decide(None, Some(&entry("v1", None, true)), Some(&seen)),
            Step::Keep
        );
        // Deleted here, newer there: it comes back.
        assert_eq!(
            decide(None, Some(&entry("v2", None, true)), Some(&seen)),
            Step::Download
        );
    }

    fn here(path: &str, hash: &str) -> (String, FileState) {
        let file = FileState {
            path: format!("Drive/{path}"),
            size: 1,
            mtime: 0,
            hash: hash.into(),
            by: None,
        };
        (path.to_owned(), file)
    }

    fn there(path: &str, id: &str, version: &str) -> (String, Entry) {
        let entry = Entry {
            id: id.into(),
            path: path.into(),
            ..entry(version, None, false)
        };
        (path.to_owned(), entry)
    }

    fn known(path: &str, hash: &str, version: &str, id: &str) -> (String, Seen) {
        let seen = Seen {
            id: id.into(),
            ..was(hash, version)
        };
        (path.to_owned(), seen)
    }

    /// What [`renames`] makes of the two sides and the ledger.
    fn planned(
        local: &[(String, FileState)],
        remote: &[(String, Entry)],
        seen: &[(String, Seen)],
    ) -> Vec<Task> {
        let local: BTreeMap<String, FileState> = local.iter().cloned().collect();
        let remote: BTreeMap<String, Entry> = remote.iter().cloned().collect();
        let seen: BTreeMap<String, Seen> = seen.iter().cloned().collect();
        let every: BTreeSet<&String> = local
            .keys()
            .chain(remote.keys())
            .chain(seen.keys())
            .collect();
        let plan = every
            .into_iter()
            .filter_map(|path| {
                let step = decide(
                    local.get(path).map(|file| file.hash.as_str()),
                    remote.get(path),
                    seen.get(path),
                );
                (step != Step::Keep).then(|| (path.clone(), step))
            })
            .collect();
        renames(plan, &local, &remote, &seen)
    }

    fn rename_there(from: &str, to: &str) -> Task {
        Task::RenameThere {
            from: from.into(),
            to: to.into(),
        }
    }

    #[test]
    fn one_file_under_two_paths_is_a_rename() {
        // Moved here: the store's file follows, by the content it had.
        assert_eq!(
            planned(
                &[here("Done/a.md", "h1")],
                &[there("a.md", "id-1", "v1")],
                &[known("a.md", "h1", "v1", "id-1")],
            ),
            [rename_there("a.md", "Done/a.md")]
        );
        // Moved in the store: the file here follows, by the store's id of it, even when its
        // content changed there too.
        assert_eq!(
            planned(
                &[here("a.md", "h1")],
                &[there("Done/b.md", "id-1", "v2")],
                &[known("a.md", "h1", "v1", "id-1")],
            ),
            [Task::RenameHere {
                from: "a.md".into(),
                to: "Done/b.md".into(),
            }]
        );
        // Edited before it was moved here: a new file there, and the old one removed.
        assert_eq!(
            planned(
                &[here("Done/a.md", "h2")],
                &[there("a.md", "id-1", "v1")],
                &[known("a.md", "h1", "v1", "id-1")],
            ),
            [
                Task::Step("Done/a.md".into(), Step::Upload),
                Task::Step("a.md".into(), Step::DeleteRemote),
            ]
        );
        // Changed in the store since: that is not the file that was moved here.
        assert_eq!(
            planned(
                &[here("Done/a.md", "h1")],
                &[there("a.md", "id-1", "v2")],
                &[known("a.md", "h1", "v1", "id-1")],
            ),
            [
                Task::Step("Done/a.md".into(), Step::Upload),
                Task::Step("a.md".into(), Step::Download),
            ]
        );
        // Two files with one content, both moved: each store file is renamed once, and the
        // one that kept its name goes with it.
        assert_eq!(
            planned(
                &[here("New/b.md", "h1"), here("New/a.md", "h1")],
                &[there("a.md", "id-1", "v1"), there("b.md", "id-2", "v1")],
                &[
                    known("a.md", "h1", "v1", "id-1"),
                    known("b.md", "h1", "v1", "id-2"),
                ],
            ),
            [
                rename_there("a.md", "New/a.md"),
                rename_there("b.md", "New/b.md")
            ]
        );
        // A copy made here beside the file is a new file.
        assert_eq!(
            planned(
                &[here("a.md", "h1"), here("a copy.md", "h1")],
                &[there("a.md", "id-1", "v1")],
                &[known("a.md", "h1", "v1", "id-1")],
            ),
            [Task::Step("a copy.md".into(), Step::Upload)]
        );
    }

    /// A small store over HTTP, as the sample plugin's connector expects it. Files below
    /// `exports/` are read-only: it refuses to take or remove them. A file keeps its id when
    /// it is renamed, except to a name with `norename` in it, which the store refuses.
    #[derive(Default)]
    struct Bucket {
        files: BTreeMap<String, (Vec<u8>, u64)>,
        serial: u64,
        /// The ids of the files that were renamed; any other file's id is made of its path.
        ids: BTreeMap<String, String>,
        /// How many times a file's content was asked for.
        fetched: u64,
    }

    type Shared = Arc<Mutex<Bucket>>;

    impl Bucket {
        fn put(&mut self, path: &str, content: &str) {
            self.serial += 1;
            self.files
                .insert(path.to_owned(), (content.as_bytes().to_vec(), self.serial));
        }

        fn text(&self, path: &str) -> Option<String> {
            let (bytes, _) = self.files.get(path)?;
            Some(String::from_utf8_lossy(bytes).into_owned())
        }

        fn id(&self, path: &str) -> String {
            self.ids
                .get(path)
                .cloned()
                .unwrap_or_else(|| format!("id:{path}"))
        }

        fn rename(&mut self, from: &str, to: &str) -> bool {
            let Some(file) = self.files.remove(from) else {
                return false;
            };
            let id = self.id(from);
            self.ids.remove(from);
            self.ids.insert(to.to_owned(), id);
            self.files.insert(to.to_owned(), file);
            true
        }
    }

    async fn bucket() -> (Shared, String) {
        use axum::body::Bytes;
        use axum::routing::get;
        use sha2::Digest as _;

        #[derive(Deserialize)]
        struct At {
            path: String,
            #[serde(default)]
            base: String,
        }

        #[derive(Deserialize)]
        struct Move {
            path: String,
            to: String,
            base: String,
        }

        let shared = Shared::default();
        let app = axum::Router::new()
            .route(
                "/list",
                get(|State(bucket): State<Shared>| async move {
                    let bucket = lock(&bucket);
                    let entries: Vec<Value> = bucket
                        .files
                        .iter()
                        .map(|(path, (bytes, version))| {
                            let digest = sha2::Sha256::digest(bytes);
                            let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
                            json!({
                                "id": bucket.id(path),
                                "path": path,
                                "version": format!("v{version}"),
                                "sha256": hex,
                                "size": bytes.len(),
                                "read_only": path.starts_with("exports/"),
                            })
                        })
                        .collect();
                    Json(json!({"entries": entries}))
                }),
            )
            .route(
                "/file",
                get(
                    |State(bucket): State<Shared>, Query(at): Query<At>| async move {
                        let mut bucket = lock(&bucket);
                        bucket.fetched += 1;
                        let found = bucket.files.get(&at.path).map(|(bytes, _)| bytes.clone());
                        found.ok_or(StatusCode::NOT_FOUND)
                    },
                )
                .put(
                    |State(bucket): State<Shared>, Query(at): Query<At>, body: Bytes| async move {
                        let mut bucket = lock(&bucket);
                        if at.path.starts_with("exports/") {
                            return Err(StatusCode::FORBIDDEN);
                        }
                        // A name this store does not take.
                        if at.path.contains("refused") {
                            return Err(StatusCode::BAD_REQUEST);
                        }
                        let current = bucket
                            .files
                            .get(&at.path)
                            .map(|(_, version)| format!("v{version}"));
                        if !at.base.is_empty() && current.as_deref() != Some(at.base.as_str()) {
                            return Err(StatusCode::CONFLICT);
                        }
                        bucket.serial += 1;
                        let version = bucket.serial;
                        bucket
                            .files
                            .insert(at.path.clone(), (body.to_vec(), version));
                        Ok(Json(
                            json!({"id": bucket.id(&at.path), "version": format!("v{version}")}),
                        ))
                    },
                )
                .delete(
                    |State(bucket): State<Shared>, Query(at): Query<At>| async move {
                        if at.path.starts_with("exports/") {
                            return StatusCode::FORBIDDEN;
                        }
                        let mut bucket = lock(&bucket);
                        bucket.files.remove(&at.path);
                        bucket.ids.remove(&at.path);
                        StatusCode::NO_CONTENT
                    },
                ),
            )
            .route(
                "/move",
                axum::routing::post(
                    |State(bucket): State<Shared>, Query(at): Query<Move>| async move {
                        let mut bucket = lock(&bucket);
                        if at.to.contains("norename") {
                            return Err(StatusCode::BAD_REQUEST);
                        }
                        let Some(version) = bucket.files.get(&at.path).map(|(_, version)| *version)
                        else {
                            return Err(StatusCode::NOT_FOUND);
                        };
                        if at.base != format!("v{version}") || !bucket.rename(&at.path, &at.to) {
                            return Err(StatusCode::CONFLICT);
                        }
                        Ok(Json(
                            json!({"id": bucket.id(&at.to), "version": format!("v{version}")}),
                        ))
                    },
                ),
            )
            .with_state(shared.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let address = listener.local_addr().expect("its address");
        tokio::spawn(async move { axum::serve(listener, app).await });
        (shared, format!("http://{address}"))
    }

    /// A folder of a workspace and a folder of a store, through a plugin that only lists and
    /// moves files: changes cross over, what changed on both sides keeps both versions,
    /// deletions follow, exports are fetched and never sent, and nothing outside the linked
    /// folder leaves the workspace.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_linked_folder_and_the_store_are_kept_in_step() {
        use crate::uploads::testing::{call, As};
        use axum::http::Method;
        use otake_plugin::testing::{github, release_manifest, sample, REPOSITORY};

        let (shelf, base) = github().await;
        let manifest = release_manifest("0.1.0")
            .replace(">=0.8.0", ">=0.1.0")
            .replace("tools = true", "tools = true\nconnector = true");
        shelf.publish(&base, "0.1.0", &manifest, sample(), None);
        let (store, address) = bucket().await;

        let root = tempfile::tempdir().expect("a folder");
        let (state, workspace, _) = crate::state::testing::served(root.path()).await;
        state.plugins.use_source(otake_plugin::Source::at(&base));
        let (_, admin) = state
            .instance()
            .add_token("admin", crate::instance::Role::Admin, None)
            .expect("an admin token");
        let admin = As::Token(admin);
        let app = crate::http::router(state.clone());
        let offer = call(
            &app,
            &admin,
            Method::GET,
            &format!("/api/plugins/offer?repository={REPOSITORY}"),
            None,
        )
        .await;
        let install = json!({"repository": REPOSITORY, "approval": offer.body["approval"]});
        let installed = call(&app, &admin, Method::POST, "/api/plugins", Some(install)).await;
        assert_eq!(installed.status, StatusCode::CREATED, "{}", installed.body);
        let plugin = format!("/api/w/{workspace}/plugins/sample");
        let on = call(
            &app,
            &admin,
            Method::PUT,
            &plugin,
            Some(json!({"enabled": true})),
        )
        .await;
        assert_eq!(on.status, StatusCode::OK, "{}", on.body);

        let session = state.session(&workspace).await.expect("the workspace");
        // Writes a file here as a person would: over whatever is there.
        let write = |path: &'static str, content: &'static str| {
            let session = session.clone();
            async move {
                let staged = session.workspace().temp_path().expect("a place");
                std::fs::write(&staged, content).expect("written");
                session.sync_replace(path, &staged).await.expect("stored");
            }
        };
        let read = |path: &str| {
            std::fs::read_to_string(session.workspace().abs(path).expect("a path")).ok()
        };
        let names = |folder: &str| -> Vec<String> {
            let mut names: Vec<String> =
                std::fs::read_dir(session.workspace().abs(folder).expect("a path"))
                    .expect("the folder")
                    .map(|entry| {
                        entry
                            .expect("an entry")
                            .file_name()
                            .to_string_lossy()
                            .into_owned()
                    })
                    .collect();
            names.sort();
            names
        };

        lock(&store).put("a.md", "a from the store");
        lock(&store).put("exports/report.docx", "an export");
        write("Drive/b.md", "b from here").await;
        write("Elsewhere/c.md", "not for the store").await;

        let folders = call(&app, &admin, Method::GET, &format!("{plugin}/browse"), None).await;
        assert_eq!(folders.body["folders"][0]["name"], "Bucket");
        // A place that only holds folders says so, and is opened like a folder.
        assert_eq!(
            folders.body["folders"][1],
            json!({"id": "shared", "name": "Shared with me", "container": true})
        );
        let inside = call(
            &app,
            &admin,
            Method::GET,
            &format!("{plugin}/browse?parent=shared"),
            None,
        )
        .await;
        assert_eq!(inside.body["folders"][0]["name"], "Bucket, as shared");
        assert!(inside.body["folders"][0].get("container").is_none());
        // A folder is also found by the address a person pasted; what is no address of the
        // store is not, and a place that only holds folders is not linked.
        let found = call(
            &app,
            &admin,
            Method::GET,
            &format!("{plugin}/find?address=%20{address}/%20"),
            None,
        )
        .await;
        assert_eq!(found.status, StatusCode::OK, "{}", found.body);
        assert_eq!(found.body, json!({"id": address, "name": "Bucket"}));
        let lost = call(
            &app,
            &admin,
            Method::GET,
            &format!("{plugin}/find?address=nowhere"),
            None,
        )
        .await;
        assert_eq!(lost.status, StatusCode::NOT_FOUND, "{}", lost.body);
        let shelf = call(
            &app,
            &admin,
            Method::POST,
            &format!("{plugin}/links"),
            Some(json!({"folder": "Drive", "remote": {"id": "shelf", "name": "Shelf", "container": true}})),
        )
        .await;
        assert_eq!(shelf.status, StatusCode::BAD_REQUEST, "{}", shelf.body);
        let linked = call(
            &app,
            &admin,
            Method::POST,
            &format!("{plugin}/links"),
            Some(json!({"folder": "Drive", "remote": {"id": address, "name": "Bucket"}})),
        )
        .await;
        assert_eq!(linked.status, StatusCode::CREATED, "{}", linked.body);
        let link: Link = serde_json::from_value(linked.body).expect("a link");
        // A folder is linked once: neither it nor one inside it again.
        let again = call(
            &app,
            &admin,
            Method::POST,
            &format!("{plugin}/links"),
            Some(json!({"folder": "Drive/Sub", "remote": {"id": address, "name": "Bucket"}})),
        )
        .await;
        assert_eq!(again.status, StatusCode::CONFLICT);

        let slot = Slot::default();
        let sync = || async {
            pass(&state, &session, "sample", &link, &slot)
                .await
                .expect("a pass")
        };

        // The first pass: each side gets what the other had.
        sync().await;
        assert_eq!(read("Drive/a.md").as_deref(), Some("a from the store"));
        assert_eq!(
            read("Drive/exports/report.docx").as_deref(),
            Some("an export")
        );
        assert_eq!(lock(&store).text("b.md").as_deref(), Some("b from here"));
        assert!(lock(&store).text("c.md").is_none() && lock(&store).files.len() == 3);

        // A change on one side crosses over.
        write("Drive/a.md", "a, edited here").await;
        lock(&store).put("b.md", "b, edited there");
        sync().await;
        assert_eq!(lock(&store).text("a.md").as_deref(), Some("a, edited here"));
        assert_eq!(read("Drive/b.md").as_deref(), Some("b, edited there"));

        // A pass with nothing to do does nothing.
        let before = lock(&store).serial;
        sync().await;
        assert_eq!(lock(&store).serial, before);

        // An agent asks for a sync through the tool Otake makes for a plugin that syncs:
        // the pass runs now, and the answer says how the link stands.
        lock(&store).put("d.md", "d from the store");
        let (live, offered) = crate::plugins::tools::find(&state, &session, "sample_sync")
            .await
            .expect("the sync tool");
        assert!(offered.sync && offered.writes() && !offered.tool.changes);
        let said = crate::plugins::tools::call(&state, &session, &live, &offered, json!({}))
            .await
            .expect("a sync");
        assert_eq!(said, "Drive and Bucket: in step");
        assert_eq!(read("Drive/d.md").as_deref(), Some("d from the store"));

        // Changed on both sides: this side's stays the file, the store's is kept beside it.
        write("Drive/a.md", "mine").await;
        lock(&store).put("a.md", "theirs");
        sync().await;
        assert_eq!(read("Drive/a.md").as_deref(), Some("mine"));
        assert_eq!(lock(&store).text("a.md").as_deref(), Some("mine"));
        let copy = names("Drive")
            .into_iter()
            .find(|name| name.starts_with("a (conflict Sample "))
            .expect("the store's version, kept");
        assert_eq!(read(&format!("Drive/{copy}")).as_deref(), Some("theirs"));
        // The copy is a file like any other: the next pass takes it to the store.
        sync().await;
        assert_eq!(lock(&store).text(&copy).as_deref(), Some("theirs"));

        // Changed on both sides to the same content: nothing to keep twice.
        write("Drive/b.md", "the same").await;
        lock(&store).put("b.md", "the same");
        sync().await;
        assert_eq!(
            names("Drive")
                .iter()
                .filter(|name| name.contains("conflict"))
                .count(),
            1
        );

        // A file renamed or moved here is renamed in the store: it stays the file it was
        // there, and nothing is sent again.
        write("Drive/Plans/plan.md", "a plan").await;
        sync().await;
        let id = lock(&store).id("Plans/plan.md");
        let sent = lock(&store).serial;
        session
            .move_entry("Drive/Plans/plan.md", "Drive/Done/plan 2026.md")
            .await
            .expect("moved");
        sync().await;
        assert!(lock(&store).text("Plans/plan.md").is_none());
        assert_eq!(
            lock(&store).text("Done/plan 2026.md").as_deref(),
            Some("a plan")
        );
        assert_eq!(lock(&store).id("Done/plan 2026.md"), id);
        assert_eq!(lock(&store).serial, sent);

        // Renamed in the store: the file here follows, and is not fetched again.
        let fetched = lock(&store).fetched;
        assert!(lock(&store).rename("Done/plan 2026.md", "Done/plan final.md"));
        sync().await;
        assert!(read("Drive/Done/plan 2026.md").is_none());
        assert_eq!(read("Drive/Done/plan final.md").as_deref(), Some("a plan"));
        assert_eq!(lock(&store).fetched, fetched);
        // The two are in step: the next pass moves nothing back.
        sync().await;
        assert_eq!(lock(&store).id("Done/plan final.md"), id);
        assert_eq!(names("Drive/Done"), ["plan final.md"]);

        // Renamed and changed in the store: the name and the content both arrive.
        assert!(lock(&store).rename("Done/plan final.md", "Done/plan signed.md"));
        lock(&store).put("Done/plan signed.md", "a plan, signed");
        sync().await;
        assert_eq!(names("Drive/Done"), ["plan signed.md"]);
        assert_eq!(
            read("Drive/Done/plan signed.md").as_deref(),
            Some("a plan, signed")
        );

        // A name the store will not rename to: the file is sent there and the old one removed.
        session
            .move_entry("Drive/Done/plan signed.md", "Drive/Done/norename.md")
            .await
            .expect("moved");
        sync().await;
        assert!(lock(&store).text("Done/plan signed.md").is_none());
        assert_eq!(
            lock(&store).text("Done/norename.md").as_deref(),
            Some("a plan, signed")
        );
        assert_ne!(lock(&store).id("Done/norename.md"), id);

        // An export is fetched and never sent back, whatever happens to it here.
        write("Drive/exports/report.docx", "scribbled on").await;
        sync().await;
        assert_eq!(
            lock(&store).text("exports/report.docx").as_deref(),
            Some("an export")
        );
        assert_eq!(
            read("Drive/exports/report.docx").as_deref(),
            Some("scribbled on")
        );

        // A file the store does not take is left out and said; the others are not held up.
        write("Drive/refused.bin", "not for this store").await;
        write("Drive/taken.md", "for this store").await;
        let left = sync().await;
        assert_eq!(left.len(), 1, "{left:?}");
        assert!(left[0].starts_with("refused.bin: "), "{left:?}");
        assert_eq!(
            lock(&store).text("taken.md").as_deref(),
            Some("for this store")
        );
        session.trash("Drive/refused.bin").await.expect("trashed");

        // Deletions follow, to the trash here.
        session.trash("Drive/b.md").await.expect("trashed");
        lock(&store).files.remove("a.md");
        sync().await;
        assert!(lock(&store).text("b.md").is_none());
        assert!(read("Drive/a.md").is_none());
        assert!(read("Elsewhere/c.md").is_some());

        // The link shows when it last synced.
        let status = call(
            &app,
            &admin,
            Method::GET,
            &format!("/api/w/{workspace}/plugins"),
            None,
        )
        .await;
        let shown = &status.body["plugins"][0]["links"][0];
        assert_eq!(shown["folder"], "Drive");
        assert!(shown["last_sync"].as_i64().is_some(), "{shown}");

        // Unlinked: the files stay on both sides, and the two go their own ways.
        let unlinked = call(
            &app,
            &admin,
            Method::DELETE,
            &format!("{plugin}/links/{}", link.id),
            None,
        )
        .await;
        assert_eq!(unlinked.status, StatusCode::NO_CONTENT);
        assert!(read(&format!("Drive/{copy}")).is_some());
        assert!(lock(&store).text(&copy).is_some());
    }
}
