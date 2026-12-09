//! The knowledge adapter contract.
//!
//! Otake sends every file of the workspace to the adapter as one text document
//! and asks it to search. How documents are stored, chunked, embedded or
//! ranked is the adapter's business; Otake only needs ids back.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::kind::Kind;
use crate::settings::AdapterSettings;
use crate::{search, Error, Result};

/// One workspace file as the adapter sees it.
#[derive(Debug, Clone)]
pub struct IndexDocument {
    /// The workspace path; stable until the file is moved.
    pub id: String,
    pub title: String,
    pub kind: Kind,
    /// Markdown: the note itself, extracted PDF text, a generated description
    /// or transcript, or a short reference text.
    pub content: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub id: String,
    /// The matching passage, when the adapter knows it.
    pub snippet: String,
    /// The heading the passage sits under, when the adapter knows it.
    pub heading: String,
    pub score: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchMode {
    Hybrid,
    Semantic,
    Fts,
}

impl SearchMode {
    pub fn as_str(self) -> &'static str {
        match self {
            SearchMode::Hybrid => "hybrid",
            SearchMode::Semantic => "semantic",
            SearchMode::Fts => "fts",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AdapterState {
    Ready,
    Starting,
    Unavailable,
}

#[derive(Debug, Clone)]
pub struct AdapterHealth {
    pub state: AdapterState,
    pub message: String,
    pub version: Option<String>,
}

impl AdapterHealth {
    pub fn ready(version: Option<String>) -> Self {
        AdapterHealth {
            state: AdapterState::Ready,
            message: String::new(),
            version,
        }
    }
}

/// One thing the agent has been told to remember about a workspace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Memory {
    pub id: String,
    pub fact: String,
    /// Workspace paths the fact was learned from.
    pub sources: Vec<String>,
    /// Ids of the memories this one is linked to in the engine's graph, either way, without duplicates.
    pub related: Vec<String>,
    /// Unix milliseconds.
    pub time: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct Capabilities {
    /// Search by meaning (`SearchMode::Semantic`, `SearchMode::Hybrid`).
    pub semantic: bool,
    /// `similar` returns something.
    pub similar: bool,
    /// Documents survive a restart; when false everything is sent again on open.
    pub persistent: bool,
    /// The engine keeps memories (`remember`, `recall`, `memories`, `forget`).
    pub memory: bool,
}

#[async_trait]
pub trait KnowledgeAdapter: Send + Sync {
    /// The adapter's name in settings and status (`uteke`, `builtin`).
    fn kind(&self) -> &'static str;
    /// A sub-mode worth showing (`managed`, `external`).
    fn mode(&self) -> Option<&'static str> {
        None
    }
    fn capabilities(&self) -> Capabilities;
    async fn health(&self) -> AdapterHealth;
    /// Store or replace a document. `Error::Unavailable` means "try again later".
    async fn upsert(&self, doc: &IndexDocument) -> Result<()>;
    /// Remove a document; removing one that is not there is not an error.
    async fn remove(&self, id: &str) -> Result<()>;
    /// Remove every document of this workspace.
    async fn clear(&self) -> Result<()>;
    async fn search(&self, query: &str, mode: SearchMode, limit: usize) -> Result<Vec<SearchHit>>;
    /// Documents close to a stored one, best first, without the document itself.
    async fn similar(&self, id: &str, limit: usize) -> Result<Vec<SearchHit>>;
    /// Keep a fact the agent learned; `sources` are the workspace paths it rests on, `related` the ids
    /// of memories it belongs with. Returns its id.
    async fn remember(&self, fact: &str, sources: &[String], related: &[String]) -> Result<String>;
    /// Memories closest in meaning to `query`, best first.
    async fn recall(&self, query: &str, limit: usize) -> Result<Vec<Memory>>;
    /// Memories, newest first.
    async fn memories(&self, limit: usize) -> Result<Vec<Memory>>;
    /// Forget a memory. Forgetting one that is not there is not an error.
    async fn forget(&self, id: &str) -> Result<()>;
    /// Release what the adapter holds (child processes, connections).
    async fn shutdown(&self) {}
}

/// What an adapter may need from the workspace it serves.
#[derive(Debug, Clone)]
pub struct AdapterContext {
    pub workspace_id: String,
    /// `<workspace>/.otake`: an adapter keeps its own files in a subfolder.
    pub data_dir: PathBuf,
}

/// Builds the adapter the settings name. It never fails: an adapter that
/// cannot start reports why through `health`.
#[async_trait]
pub trait AdapterFactory: Send + Sync {
    async fn create(
        &self,
        settings: &AdapterSettings,
        ctx: &AdapterContext,
    ) -> Arc<dyn KnowledgeAdapter>;
    /// Identity of the store behind these settings; documents are sent again
    /// when it changes.
    fn store_id(&self, settings: &AdapterSettings, ctx: &AdapterContext) -> String;
}

/// The file the built-in engine keeps its memories in, under the workspace's data folder.
const BUILTIN_MEMORY_FILE: &str = "agent/memory.json";

/// Keyword search over documents kept in memory, and memories kept in a file.
/// No model, no process, no network: the adapter that always works.
pub struct BuiltinAdapter {
    docs: RwLock<HashMap<String, (String, String)>>,
    /// Newest last. Written through to `memory_file` on every change.
    memories: Mutex<Vec<Memory>>,
    memory_file: PathBuf,
}

impl BuiltinAdapter {
    /// An adapter whose memories live under `data_dir` (`<workspace>/.otake`).
    pub fn new(data_dir: &Path) -> Self {
        let memory_file = data_dir.join(BUILTIN_MEMORY_FILE);
        let memories = std::fs::read(&memory_file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        BuiltinAdapter {
            docs: RwLock::new(HashMap::new()),
            memories: Mutex::new(memories),
            memory_file,
        }
    }

    fn lock_error() -> Error {
        Error::internal("built-in index lock poisoned")
    }

    fn memory_lock(&self) -> Result<std::sync::MutexGuard<'_, Vec<Memory>>> {
        self.memories
            .lock()
            .map_err(|_| Error::internal("built-in memory lock poisoned"))
    }

    /// Write the memories to their file, through a temporary one so a crash keeps the old file.
    fn save(&self, memories: &[Memory]) -> Result<()> {
        if let Some(dir) = self.memory_file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.memory_file.with_extension("json.tmp");
        let bytes = serde_json::to_vec(memories).map_err(|e| Error::internal(e.to_string()))?;
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, &self.memory_file)?;
        Ok(())
    }
}

#[async_trait]
impl KnowledgeAdapter for BuiltinAdapter {
    fn kind(&self) -> &'static str {
        "builtin"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            semantic: false,
            similar: false,
            persistent: false,
            memory: true,
        }
    }

    async fn health(&self) -> AdapterHealth {
        AdapterHealth::ready(None)
    }

    async fn upsert(&self, doc: &IndexDocument) -> Result<()> {
        let mut docs = self.docs.write().map_err(|_| Self::lock_error())?;
        docs.insert(doc.id.clone(), (doc.title.clone(), doc.content.clone()));
        Ok(())
    }

    async fn remove(&self, id: &str) -> Result<()> {
        self.docs
            .write()
            .map_err(|_| Self::lock_error())?
            .remove(id);
        Ok(())
    }

    async fn clear(&self) -> Result<()> {
        self.docs.write().map_err(|_| Self::lock_error())?.clear();
        Ok(())
    }

    async fn search(&self, query: &str, _mode: SearchMode, limit: usize) -> Result<Vec<SearchHit>> {
        let terms = search::terms(query);
        let docs = self.docs.read().map_err(|_| Self::lock_error())?;
        let mut hits: Vec<SearchHit> = docs
            .iter()
            .filter_map(|(id, (title, content))| {
                let score = search::score(&terms, title, content)?;
                Some(SearchHit {
                    id: id.clone(),
                    snippet: search::snippet(&terms, content),
                    heading: String::new(),
                    score,
                })
            })
            .collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
        hits.truncate(limit);
        Ok(hits)
    }

    async fn similar(&self, _id: &str, _limit: usize) -> Result<Vec<SearchHit>> {
        Ok(Vec::new())
    }

    async fn remember(&self, fact: &str, sources: &[String], related: &[String]) -> Result<String> {
        let mut memories = self.memory_lock()?;
        let mut linked: Vec<String> = Vec::new();
        for id in related {
            if !memories.iter().any(|memory| &memory.id == id) {
                return Err(Error::invalid(format!("there is no memory {id}")));
            }
            if !linked.contains(id) {
                linked.push(id.clone());
            }
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        for memory in memories.iter_mut().filter(|m| linked.contains(&m.id)) {
            memory.related.push(id.clone());
        }
        memories.push(Memory {
            id: id.clone(),
            fact: fact.to_owned(),
            sources: sources.to_vec(),
            related: linked,
            time: crate::now_ms(),
        });
        self.save(&memories)?;
        Ok(id)
    }

    async fn recall(&self, query: &str, limit: usize) -> Result<Vec<Memory>> {
        let terms = search::terms(query);
        let memories = self.memory_lock()?;
        let mut scored: Vec<(f32, &Memory)> = memories
            .iter()
            .filter_map(|memory| Some((search::score(&terms, "", &memory.fact)?, memory)))
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.time.cmp(&a.1.time)));
        Ok(scored
            .into_iter()
            .take(limit)
            .map(|(_, memory)| memory.clone())
            .collect())
    }

    async fn memories(&self, limit: usize) -> Result<Vec<Memory>> {
        let memories = self.memory_lock()?;
        Ok(memories.iter().rev().take(limit).cloned().collect())
    }

    async fn forget(&self, id: &str) -> Result<()> {
        let mut memories = self.memory_lock()?;
        let before = memories.len();
        memories.retain(|memory| memory.id != id);
        for memory in memories.iter_mut() {
            memory.related.retain(|related| related != id);
        }
        if memories.len() != before {
            self.save(&memories)?;
        }
        Ok(())
    }
}

/// Stands in for an adapter that could not be built; `health` says why.
pub struct UnavailableAdapter {
    pub kind: &'static str,
    pub mode: Option<&'static str>,
    pub message: String,
}

#[async_trait]
impl KnowledgeAdapter for UnavailableAdapter {
    fn kind(&self) -> &'static str {
        self.kind
    }

    fn mode(&self) -> Option<&'static str> {
        self.mode
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            semantic: false,
            similar: false,
            persistent: true,
            memory: false,
        }
    }

    async fn health(&self) -> AdapterHealth {
        AdapterHealth {
            state: AdapterState::Unavailable,
            message: self.message.clone(),
            version: None,
        }
    }

    async fn upsert(&self, _doc: &IndexDocument) -> Result<()> {
        Err(Error::unavailable(self.message.clone()))
    }

    async fn remove(&self, _id: &str) -> Result<()> {
        Err(Error::unavailable(self.message.clone()))
    }

    async fn clear(&self) -> Result<()> {
        Err(Error::unavailable(self.message.clone()))
    }

    async fn search(
        &self,
        _query: &str,
        _mode: SearchMode,
        _limit: usize,
    ) -> Result<Vec<SearchHit>> {
        Err(Error::unavailable(self.message.clone()))
    }

    async fn similar(&self, _id: &str, _limit: usize) -> Result<Vec<SearchHit>> {
        Err(Error::unavailable(self.message.clone()))
    }

    async fn remember(
        &self,
        _fact: &str,
        _sources: &[String],
        _related: &[String],
    ) -> Result<String> {
        Err(Error::unavailable(self.message.clone()))
    }

    async fn recall(&self, _query: &str, _limit: usize) -> Result<Vec<Memory>> {
        Err(Error::unavailable(self.message.clone()))
    }

    async fn memories(&self, _limit: usize) -> Result<Vec<Memory>> {
        Err(Error::unavailable(self.message.clone()))
    }

    async fn forget(&self, _id: &str) -> Result<()> {
        Err(Error::unavailable(self.message.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(id: &str, content: &str) -> IndexDocument {
        IndexDocument {
            id: id.into(),
            title: id.into(),
            kind: Kind::Note,
            content: content.into(),
            tags: vec![],
        }
    }

    #[tokio::test]
    async fn builtin_upsert_search_remove() {
        let dir = tempfile::tempdir().unwrap();
        let adapter = BuiltinAdapter::new(dir.path());
        adapter
            .upsert(&doc("a.md", "the deploy runs at three"))
            .await
            .unwrap();
        adapter.upsert(&doc("b.md", "nothing here")).await.unwrap();
        let hits = adapter.search("DEPLOY", SearchMode::Fts, 10).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "a.md");
        assert!(hits[0].snippet.contains("deploy"));

        adapter.upsert(&doc("a.md", "rewritten")).await.unwrap();
        assert!(adapter
            .search("deploy", SearchMode::Fts, 10)
            .await
            .unwrap()
            .is_empty());
        adapter.remove("b.md").await.unwrap();
        adapter.remove("b.md").await.unwrap();
        assert!(adapter
            .search("nothing", SearchMode::Fts, 10)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn builtin_memory_is_recalled_by_words_and_kept_in_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let adapter = BuiltinAdapter::new(dir.path());
        let deploy = adapter
            .remember(
                "The deploy runs at three",
                &["Ops/deploy.md".to_string()],
                &[],
            )
            .await
            .unwrap();
        let invoices = adapter
            .remember(
                "Invoices go out on Fridays",
                &[],
                std::slice::from_ref(&deploy),
            )
            .await
            .unwrap();
        assert!(adapter
            .remember("Unknown link", &[], &["nope".to_string()])
            .await
            .is_err());
        let found = adapter.recall("deploy", 5).await.unwrap();
        assert_eq!(found[0].related, vec![invoices.clone()]);

        let found = adapter.recall("deploy", 5).await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, deploy);
        assert_eq!(found[0].sources, vec!["Ops/deploy.md".to_string()]);
        assert!(adapter.recall("holiday", 5).await.unwrap().is_empty());

        // Newest first, and the file survives a restart of the adapter.
        let reopened = BuiltinAdapter::new(dir.path());
        let all = reopened.memories(10).await.unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].fact, "Invoices go out on Fridays");

        assert_eq!(all[0].related, vec![deploy.clone()]);

        reopened.forget(&deploy).await.unwrap();
        reopened.forget(&deploy).await.unwrap();
        let left = BuiltinAdapter::new(dir.path()).memories(10).await.unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].fact, "Invoices go out on Fridays");
        assert!(left[0].related.is_empty(), "a forgotten memory is unlinked");
        assert_eq!(left[0].id, invoices);
    }
}
