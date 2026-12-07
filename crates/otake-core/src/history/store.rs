//! The revision log on disk. Each line is one transaction: a JSON array of
//! records that are applied together when the log is read back. A line that
//! was not finished (a crash while writing) is dropped at open, and every
//! complete line before it is kept. Note contents live beside the log, one
//! file per distinct content, named by its SHA-256.

use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Action, Actor};
use crate::{Error, Result};

const LOG: &str = "log.jsonl";
const CONTENT: &str = "content";
/// Revisions kept per file: the oldest go first.
pub(crate) const KEEP: usize = 100;
/// Records beyond what the state needs before the log is written again.
const SLACK: usize = 4096;

/// What a file looked like when its change was last recorded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Fact {
    pub ino: u64,
    pub size: u64,
    pub mtime: i64,
    /// SHA-256 of the content. `None` for files seen before the log existed.
    pub hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Stored {
    pub id: String,
    /// The file the revision belongs to; a file keeps its key when it moves.
    pub key: String,
    pub action: Action,
    pub from: Option<String>,
    pub time: i64,
    pub by: Option<Actor>,
    pub size: u64,
    /// Hash of the kept content, for notes.
    pub blob: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub(crate) enum Rec {
    /// File `key` is at `path` with `fact`, or gone (`fact` is `None`) and last at `path`.
    File {
        key: String,
        path: String,
        fact: Option<Fact>,
    },
    /// A revision was recorded, or replaced by its newer self (same id).
    Rev { rev: Stored },
    /// A revision fell out of the bound.
    Drop { key: String, id: String },
}

#[derive(Debug, Default)]
pub(crate) struct Key {
    /// Where the file is now, or was last.
    pub path: String,
    pub live: bool,
    /// Oldest first.
    pub revs: VecDeque<String>,
}

#[derive(Debug, Default)]
pub(crate) struct State {
    /// The file at each path: its key and fact.
    pub files: HashMap<String, (String, Fact)>,
    pub keys: HashMap<String, Key>,
    pub revs: HashMap<String, Stored>,
    /// How many revisions refer to each content hash.
    refs: HashMap<String, usize>,
}

impl State {
    /// Apply one record. Returns the content hashes nothing refers to anymore.
    fn apply(&mut self, rec: &Rec) -> Vec<String> {
        let mut released = Vec::new();
        match rec {
            Rec::File { key, path, fact } => {
                if let Some(old) = self.keys.get(key) {
                    if old.live && (old.path != *path || fact.is_none()) {
                        let old_path = old.path.clone();
                        if self.files.get(&old_path).is_some_and(|(k, _)| k == key) {
                            self.files.remove(&old_path);
                        }
                    }
                }
                let entry = self.keys.entry(key.clone()).or_default();
                entry.path = path.clone();
                match fact {
                    Some(fact) => {
                        entry.live = true;
                        self.files.insert(path.clone(), (key.clone(), fact.clone()));
                    }
                    None => entry.live = false,
                }
            }
            Rec::Rev { rev } => {
                let old = self.revs.insert(rev.id.clone(), rev.clone());
                // Count the new content before the old one goes, so a
                // replacement with the same content keeps it.
                self.addref(rev.blob.as_deref());
                match old {
                    Some(old) => self.unref(old.blob.as_deref(), &mut released),
                    None => self
                        .keys
                        .entry(rev.key.clone())
                        .or_default()
                        .revs
                        .push_back(rev.id.clone()),
                }
            }
            Rec::Drop { key, id } => {
                if let Some(key) = self.keys.get_mut(key) {
                    key.revs.retain(|r| r != id);
                }
                if let Some(old) = self.revs.remove(id) {
                    self.unref(old.blob.as_deref(), &mut released);
                }
                if self
                    .keys
                    .get(key)
                    .is_some_and(|k| !k.live && k.revs.is_empty())
                {
                    self.keys.remove(key);
                }
            }
        }
        released
    }

    fn addref(&mut self, blob: Option<&str>) {
        if let Some(blob) = blob {
            *self.refs.entry(blob.to_string()).or_default() += 1;
        }
    }

    fn unref(&mut self, blob: Option<&str>, released: &mut Vec<String>) {
        let Some(blob) = blob else { return };
        if let Some(count) = self.refs.get_mut(blob) {
            *count -= 1;
            if *count == 0 {
                self.refs.remove(blob);
                released.push(blob.to_string());
            }
        }
    }

    pub(crate) fn refers_to(&self, blob: &str) -> bool {
        self.refs.contains_key(blob)
    }

    /// The state as records: one transaction per file, for writing the log again.
    fn snapshot(&self) -> Vec<Vec<Rec>> {
        let mut keys: Vec<&String> = self.keys.keys().collect();
        keys.sort();
        keys.into_iter()
            .map(|key| {
                let known = &self.keys[key];
                let fact = known
                    .live
                    .then(|| self.files.get(&known.path))
                    .flatten()
                    .filter(|(owner, _)| owner == key)
                    .map(|(_, fact)| fact.clone());
                let mut recs = vec![Rec::File {
                    key: key.clone(),
                    path: known.path.clone(),
                    fact,
                }];
                recs.extend(
                    known
                        .revs
                        .iter()
                        .filter_map(|id| self.revs.get(id))
                        .map(|rev| Rec::Rev { rev: rev.clone() }),
                );
                recs
            })
            .collect()
    }
}

pub(crate) struct Store {
    dir: PathBuf,
    log: File,
    /// Bytes and lines in the log, as far as this process wrote them.
    size: u64,
    lines: usize,
    /// The log was empty when opened: nothing is known about the workspace yet.
    fresh: bool,
    pub(crate) state: State,
}

fn open_append(path: &Path) -> Result<File> {
    Ok(OpenOptions::new().create(true).append(true).open(path)?)
}

impl Store {
    /// Read the log in `dir` (created when missing) and keep its content files
    /// that something still refers to.
    pub(crate) fn open(dir: &Path) -> Result<Store> {
        fs::create_dir_all(dir.join(CONTENT))?;
        let path = dir.join(LOG);
        let mut bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e.into()),
        };
        let end = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        if end < bytes.len() {
            tracing::warn!("the history log ends in an unfinished record: dropping it");
            OpenOptions::new()
                .write(true)
                .open(&path)?
                .set_len(end as u64)?;
            bytes.truncate(end);
        }
        let mut state = State::default();
        let mut lines = 0;
        for line in bytes.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            lines += 1;
            match serde_json::from_slice::<Vec<Rec>>(line) {
                Ok(recs) => {
                    for rec in &recs {
                        state.apply(rec);
                    }
                }
                Err(e) => tracing::warn!("skipping a damaged history record: {e}"),
            }
        }
        let mut store = Store {
            dir: dir.to_path_buf(),
            log: open_append(&path)?,
            size: end as u64,
            lines,
            fresh: end == 0,
            state,
        };
        store.drop_unreferenced_content()?;
        Ok(store)
    }

    fn drop_unreferenced_content(&mut self) -> Result<()> {
        for entry in fs::read_dir(self.dir.join(CONTENT))? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if !self.state.refers_to(&name) {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(())
    }

    /// True when the log had nothing in it: the workspace has no history yet.
    pub(crate) fn fresh(&self) -> bool {
        self.fresh
    }

    /// Append one transaction and apply it. A failed write is rolled back, so
    /// the next line does not start after half of this one.
    pub(crate) fn commit(&mut self, recs: Vec<Rec>) -> Result<()> {
        let line = to_line(&recs)?;
        if let Err(e) = self.log.write_all(&line) {
            let _ = self.log.set_len(self.size);
            return Err(e.into());
        }
        self.size += line.len() as u64;
        self.lines += 1;
        let mut released = Vec::new();
        for rec in &recs {
            released.extend(self.state.apply(rec));
        }
        for blob in released {
            let _ = fs::remove_file(self.content_path(&blob));
        }
        if self.lines > 2 * (self.state.keys.len() + self.state.revs.len()) + SLACK {
            let snapshot = self.state.snapshot();
            self.replace(snapshot)?;
        }
        Ok(())
    }

    /// Write the log as exactly `lines` (atomically) and take that as the state.
    pub(crate) fn replace(&mut self, lines: Vec<Vec<Rec>>) -> Result<()> {
        let path = self.dir.join(LOG);
        let tmp = self.dir.join(format!("{LOG}.tmp"));
        let mut file = File::create(&tmp)?;
        let mut size = 0;
        for recs in &lines {
            let line = to_line(recs)?;
            file.write_all(&line)?;
            size += line.len() as u64;
        }
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, &path)?;
        self.log = open_append(&path)?;
        self.size = size;
        self.lines = lines.len();
        self.fresh = false;
        self.state = State::default();
        for recs in &lines {
            for rec in recs {
                self.state.apply(rec);
            }
        }
        Ok(())
    }

    fn content_path(&self, hash: &str) -> PathBuf {
        self.dir.join(CONTENT).join(hash)
    }

    /// Keep `bytes` under their hash. Returns the hash.
    pub(crate) fn put_content(&self, bytes: &[u8]) -> Result<String> {
        let hash = crate::sha256_hex(bytes);
        let path = self.content_path(&hash);
        if !path.is_file() {
            let tmp = self
                .dir
                .join(CONTENT)
                .join(format!("{hash}.{}.tmp", uuid::Uuid::new_v4().simple()));
            let mut file = File::create(&tmp)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, &path)?;
        }
        Ok(hash)
    }

    pub(crate) fn has_content(&self, hash: &str) -> bool {
        self.content_path(hash).is_file()
    }

    pub(crate) fn read_content(&self, hash: &str) -> Option<Vec<u8>> {
        fs::read(self.content_path(hash)).ok()
    }
}

fn to_line(recs: &[Rec]) -> Result<Vec<u8>> {
    let mut line = serde_json::to_vec(recs).map_err(|e| Error::internal(e.to_string()))?;
    line.push(b'\n');
    Ok(line)
}
