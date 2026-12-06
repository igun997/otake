//! The knowledge adapter contract.
//!
//! Otake sends every file of the workspace to the adapter as one text document
//! and asks it to search. How documents are stored, chunked, embedded or
//! ranked is the adapter's business; Otake only needs ids back.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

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

#[derive(Debug, Clone, Copy)]
pub struct Capabilities {
    /// Search by meaning (`SearchMode::Semantic`, `SearchMode::Hybrid`).
    pub semantic: bool,
    /// `similar` returns something.
    pub similar: bool,
    /// Documents survive a restart; when false everything is sent again on open.
    pub persistent: bool,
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

/// Keyword search over documents kept in memory. No model, no process, no
/// network: the adapter that always works.
#[derive(Default)]
pub struct BuiltinAdapter {
    docs: RwLock<HashMap<String, (String, String)>>,
}

impl BuiltinAdapter {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock_error() -> Error {
        Error::internal("built-in index lock poisoned")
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
        let adapter = BuiltinAdapter::new();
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
}
