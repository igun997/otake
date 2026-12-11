//! The uteke knowledge adapter.
//!
//! Every workspace file becomes one uteke document (`/doc/*`): uteke chunks it,
//! embeds it and answers hybrid, semantic and full-text searches. The server
//! is either a `uteke-serve` Otake runs for the workspace, or one that already
//! runs somewhere (another machine, Uteke Cloud) and is shared.

pub mod install;
mod process;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use otake_core::adapter::{
    AdapterContext, AdapterHealth, AdapterState, Capabilities, IndexDocument, KnowledgeAdapter,
    Memory, SearchHit, SearchMode, UnavailableAdapter,
};
use otake_core::settings::{UtekeMode, UtekeSettings};
use otake_core::{Error, Result};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use install::{Version, MIN_VERSION};
use process::ManagedServer;

const KIND: &str = "uteke";
/// The tag every memory of the agent carries; only memories with it are read back.
const MEMORY_TAG: &str = "otake-agent";
/// uteke refuses longer queries.
const MAX_QUERY_CHARS: usize = 2000;
/// uteke's own cap on search results.
const MAX_SEARCH_LIMIT: usize = 50;
/// Cosine floor for "similar notes": below uteke's `similar_to` default, so
/// related documents show up, not only near-duplicates.
const SIMILAR_THRESHOLD: f32 = 0.55;
const HEALTH_TTL: Duration = Duration::from_secs(2);
/// How long an engine that answered before may stay silent and count as busy. One long
/// document takes minutes to embed, and the engine answers nothing meanwhile.
const BUSY_FOR: Duration = Duration::from_secs(30 * 60);
/// Embedding a long document on a CPU takes a while.
const WRITE_TIMEOUT: Duration = Duration::from_secs(900);
const READ_TIMEOUT: Duration = Duration::from_secs(60);
/// uteke answers 429 while two embedding requests already run.
const BUSY_RETRIES: u32 = 8;
/// A semantic search ranks every document by cosine similarity, however
/// unrelated. Hits below this share of the best score are noise.
const SEMANTIC_RELATIVE_FLOOR: f32 = 0.7;

enum Target {
    External { url: String, token: String },
    Managed(Box<ManagedServer>),
}

pub struct UtekeAdapter {
    http: reqwest::Client,
    /// Start of every slug of this workspace; other documents in a shared store are left alone.
    prefix: String,
    target: Target,
    health: tokio::sync::Mutex<Option<(Instant, AdapterHealth)>>,
    /// When the engine last answered its health check as ready, and with which version.
    answered: std::sync::Mutex<Option<(Instant, String)>>,
}

/// What a managed engine is doing when its health check goes unanswered. `answered` is
/// how long ago it last answered as ready, and with which version. One that never did is
/// still starting. One that did is at work on a long document, which it embeds without
/// answering anything else: it is ready, and says so in words. Silent for longer than any
/// document takes, it is not.
fn silent(answered: Option<(Duration, String)>) -> AdapterHealth {
    match answered {
        None => AdapterHealth {
            state: AdapterState::Starting,
            message:
                "uteke is starting (the first start downloads its embedding model, about 200 MB)"
                    .into(),
            version: None,
        },
        Some((since, version)) if since < BUSY_FOR => AdapterHealth {
            state: AdapterState::Ready,
            message: "uteke is busy indexing a long document".into(),
            version: Some(version),
        },
        Some((since, _)) => AdapterHealth {
            state: AdapterState::Unavailable,
            message: format!(
                "uteke has not answered for {} minutes",
                since.as_secs() / 60
            ),
            version: None,
        },
    }
}

/// Build the adapter the settings describe. A managed server that cannot be
/// started yields an adapter whose health says why.
pub async fn create(settings: &UtekeSettings, ctx: &AdapterContext) -> Arc<dyn KnowledgeAdapter> {
    let unavailable = |mode: &'static str, message: String| -> Arc<dyn KnowledgeAdapter> {
        Arc::new(UnavailableAdapter {
            kind: KIND,
            mode: Some(mode),
            message,
        })
    };
    let target = match settings.mode {
        UtekeMode::External => Target::External {
            url: settings.url.trim_end_matches('/').to_string(),
            token: settings.token.clone(),
        },
        UtekeMode::Managed => {
            let probe = install::probe(&settings.binary).await;
            let Some(binary) = probe.path.as_deref().filter(|_| probe.ok) else {
                let message = match probe.version {
                    Some(version) => format!(
                        "uteke {version} at {} is older than the required {}",
                        probe.path.unwrap_or_default(),
                        probe.min_version
                    ),
                    None => "uteke-serve was not found; install uteke or let Otake download it"
                        .to_string(),
                };
                return unavailable("managed", message);
            };
            match ManagedServer::spawn(std::path::Path::new(binary), &ctx.data_dir.join("uteke"))
                .await
            {
                Ok(server) => Target::Managed(Box::new(server)),
                Err(e) => return unavailable("managed", e.to_string()),
            }
        }
    };
    match reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .build()
    {
        Ok(http) => Arc::new(UtekeAdapter {
            http,
            prefix: format!("ot-{}-", &ctx.workspace_id[..ctx.workspace_id.len().min(8)]),
            target,
            health: tokio::sync::Mutex::new(None),
            answered: std::sync::Mutex::new(None),
        }),
        Err(e) => unavailable(mode_name(settings.mode), e.to_string()),
    }
}

/// Identity of the store these settings point at.
pub fn store_id(settings: &UtekeSettings, ctx: &AdapterContext) -> String {
    match settings.mode {
        UtekeMode::Managed => format!("uteke:managed:{}", ctx.workspace_id),
        UtekeMode::External => format!("uteke:external:{}:{}", settings.url, ctx.workspace_id),
    }
}

fn mode_name(mode: UtekeMode) -> &'static str {
    match mode {
        UtekeMode::Managed => "managed",
        UtekeMode::External => "external",
    }
}

/// The hits of a semantic search (best first) that stand out with the best one.
fn confident(mut hits: Vec<SearchHit>) -> Vec<SearchHit> {
    if let Some(best) = hits.first().map(|hit| hit.score) {
        hits.retain(|hit| hit.score >= best * SEMANTIC_RELATIVE_FLOOR);
    }
    hits
}

/// The message of a uteke error body.
fn error_text(body: &Value) -> String {
    body["message"]
        .as_str()
        .or_else(|| body["error"].as_str())
        .unwrap_or("no details")
        .to_string()
}

impl UtekeAdapter {
    fn url(&self) -> &str {
        match &self.target {
            Target::External { url, .. } => url,
            Target::Managed(server) => &server.url,
        }
    }

    fn token(&self) -> &str {
        match &self.target {
            Target::External { token, .. } => token,
            Target::Managed(server) => &server.token,
        }
    }

    /// uteke's namespace for this workspace's memories: the prefix the documents share, without its dash.
    fn namespace(&self) -> &str {
        self.prefix.trim_end_matches('-')
    }

    /// A memory of uteke's, when it is one the agent wrote. Its links are filled in afterwards.
    fn memory_of(memory: &Value) -> Option<Memory> {
        let tags = memory["tags"].as_array()?;
        if !tags.iter().any(|tag| tag.as_str() == Some(MEMORY_TAG)) {
            return None;
        }
        Some(Memory {
            id: memory["id"].as_str()?.to_string(),
            fact: memory["content"].as_str().unwrap_or_default().to_string(),
            sources: memory["metadata"]["sources"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|source| source.as_str().map(str::to_string))
                .collect(),
            related: Vec::new(),
            time: memory["created_at"]
                .as_str()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .map_or(0, |at| at.timestamp_millis()),
        })
    }

    /// The links of uteke's memory graph, by memory id, either way: the ones
    /// `remember` made and the ones uteke makes between memories that belong together.
    async fn links(&self) -> Result<HashMap<String, Vec<String>>> {
        let (status, answer) = self
            .call(Method::GET, "/graph", &[], None, READ_TIMEOUT)
            .await?;
        Self::check("/graph", status, &answer)?;
        let mut links: HashMap<String, Vec<String>> = HashMap::new();
        for edge in answer["edges"].as_array().into_iter().flatten() {
            let (Some(source), Some(target)) = (edge["source"].as_str(), edge["target"].as_str())
            else {
                continue;
            };
            for (from, to) in [(source, target), (target, source)] {
                let known = links.entry(from.to_string()).or_default();
                if !known.iter().any(|id| id == to) {
                    known.push(to.to_string());
                }
            }
        }
        Ok(links)
    }

    /// Fill in the links of memories read from uteke.
    async fn with_links(&self, mut memories: Vec<Memory>) -> Result<Vec<Memory>> {
        if memories.is_empty() {
            return Ok(memories);
        }
        let links = self.links().await?;
        for memory in &mut memories {
            memory.related = links.get(&memory.id).cloned().unwrap_or_default();
        }
        Ok(memories)
    }

    /// The slug of a workspace path: this workspace's prefix, a readable tail and a
    /// hash of the whole path that keeps it unique.
    fn slug(&self, id: &str) -> String {
        let mut tail = String::new();
        for c in id
            .chars()
            .rev()
            .take(40)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            if c.is_ascii_alphanumeric() {
                tail.push(c.to_ascii_lowercase());
            } else if !tail.ends_with('-') {
                tail.push('-');
            }
        }
        let tail = tail.trim_matches('-');
        let hash = &otake_core::sha256_hex(id.as_bytes())[..12];
        if tail.is_empty() {
            format!("{}{hash}", self.prefix)
        } else {
            format!("{}{tail}-{hash}", self.prefix)
        }
    }

    /// One request; the status and the JSON body (null when there is none).
    /// Waits and retries while uteke is busy embedding.
    async fn call(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
        timeout: Duration,
    ) -> Result<(StatusCode, Value)> {
        let mut attempt = 0;
        loop {
            let mut request = self
                .http
                .request(method.clone(), format!("{}{path}", self.url()))
                .query(query)
                .timeout(timeout);
            if !self.token().is_empty() {
                request = request.bearer_auth(self.token());
            }
            if let Some(body) = body {
                request = request.json(body);
            }
            let response = request
                .send()
                .await
                .map_err(|e| Error::unavailable(format!("uteke is not reachable: {e}")))?;
            let status = response.status();
            if status == StatusCode::TOO_MANY_REQUESTS && attempt < BUSY_RETRIES {
                attempt += 1;
                tokio::time::sleep(Duration::from_millis(250 * u64::from(attempt))).await;
                continue;
            }
            let text = response
                .text()
                .await
                .map_err(|e| Error::unavailable(format!("uteke: {e}")))?;
            return Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)));
        }
    }

    /// Turn a non-2xx answer into an error.
    fn check(path: &str, status: StatusCode, body: &Value) -> Result<()> {
        if status.is_success() {
            return Ok(());
        }
        let text = error_text(body);
        match status {
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => {
                Err(Error::unavailable(format!("uteke is busy: {text}")))
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(Error::unavailable(format!(
                "uteke refused the token: {text}"
            ))),
            _ => Err(Error::internal(format!(
                "uteke {path} answered {status}: {text}"
            ))),
        }
    }

    async fn post(&self, path: &str, body: &Value, timeout: Duration) -> Result<Value> {
        let (status, answer) = self
            .call(Method::POST, path, &[], Some(body), timeout)
            .await?;
        Self::check(path, status, &answer)?;
        Ok(answer)
    }

    async fn check_health(&self) -> AdapterHealth {
        let managed = match &self.target {
            Target::Managed(server) => {
                if let Some(reason) = server.exited().await {
                    return AdapterHealth {
                        state: AdapterState::Unavailable,
                        message: reason,
                        version: None,
                    };
                }
                true
            }
            Target::External { .. } => false,
        };
        let answer = self
            .call(Method::GET, "/health", &[], None, Duration::from_secs(5))
            .await;
        let (status, body) = match answer {
            Ok(answer) => answer,
            Err(_) if managed => {
                let answered = self
                    .answered
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                return silent(answered.map(|(at, version)| (at.elapsed(), version)));
            }
            Err(e) => {
                return AdapterHealth {
                    state: AdapterState::Unavailable,
                    message: e.to_string(),
                    version: None,
                };
            }
        };
        if let Err(e) = Self::check("/health", status, &body) {
            return AdapterHealth {
                state: AdapterState::Unavailable,
                message: e.to_string(),
                version: None,
            };
        }
        // A server with auth on answers a tokenless or wrong-token health check with {status} only.
        let Some(version) = body["version"].as_str() else {
            return AdapterHealth {
                state: AdapterState::Unavailable,
                message: "uteke did not report its version: the token is missing or wrong".into(),
                version: None,
            };
        };
        if Version::parse(version).is_none_or(|v| v < MIN_VERSION) {
            return AdapterHealth {
                state: AdapterState::Unavailable,
                message: format!("uteke {version} is older than the required {MIN_VERSION}"),
                version: Some(version.to_string()),
            };
        }
        *self
            .answered
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some((Instant::now(), version.to_string()));
        AdapterHealth::ready(Some(version.to_string()))
    }

    /// Search or similarity rows into hits of this workspace, best first, one per document.
    fn hits(&self, rows: &[Value], limit: usize) -> Vec<SearchHit> {
        let mut best: HashMap<&str, SearchHit> = HashMap::new();
        for row in rows {
            let document = &row["document"];
            let (Some(slug), Some(id)) = (document["slug"].as_str(), document["title"].as_str())
            else {
                continue;
            };
            if !slug.starts_with(&self.prefix) {
                continue;
            }
            let score = row["score"].as_f64().unwrap_or(0.0) as f32;
            if best.get(id).is_some_and(|hit| hit.score >= score) {
                continue;
            }
            best.insert(
                id,
                SearchHit {
                    id: id.to_string(),
                    snippet: row["chunk_snippet"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                    heading: row["chunk_heading"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                    score,
                },
            );
        }
        let mut hits: Vec<SearchHit> = best.into_values().collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
        hits.truncate(limit);
        hits
    }
}

#[async_trait]
impl KnowledgeAdapter for UtekeAdapter {
    fn kind(&self) -> &'static str {
        KIND
    }

    fn mode(&self) -> Option<&'static str> {
        Some(match self.target {
            Target::External { .. } => "external",
            Target::Managed(_) => "managed",
        })
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            semantic: true,
            similar: true,
            persistent: true,
            memory: true,
        }
    }

    async fn health(&self) -> AdapterHealth {
        let mut cached = self.health.lock().await;
        if let Some((at, health)) = cached.as_ref() {
            if at.elapsed() < HEALTH_TTL {
                return health.clone();
            }
        }
        let health = self.check_health().await;
        *cached = Some((Instant::now(), health.clone()));
        health
    }

    async fn upsert(&self, doc: &IndexDocument) -> Result<()> {
        // The title carries the workspace path: search results come back with
        // slug and title, and the path is what Otake needs.
        let content = if doc.content.trim().is_empty() {
            doc.title.as_str()
        } else {
            doc.content.as_str()
        };
        let body = json!({
            "slug": self.slug(&doc.id),
            "title": doc.id,
            "content": content,
            "tags": doc.tags,
        });
        let (status, answer) = self
            .call(Method::POST, "/doc/create", &[], Some(&body), WRITE_TIMEOUT)
            .await?;
        if status == StatusCode::CONFLICT {
            self.post("/doc/update", &body, WRITE_TIMEOUT).await?;
            return Ok(());
        }
        Self::check("/doc/create", status, &answer)
    }

    async fn remove(&self, id: &str) -> Result<()> {
        let slug = self.slug(id);
        let (status, answer) = self
            .call(
                Method::DELETE,
                "/doc/delete",
                &[("slug", slug.as_str())],
                None,
                READ_TIMEOUT,
            )
            .await?;
        if status == StatusCode::NOT_FOUND {
            return Ok(());
        }
        Self::check("/doc/delete", status, &answer)
    }

    async fn clear(&self) -> Result<()> {
        loop {
            let listed = self
                .post("/doc/list", &json!({"limit": 500}), READ_TIMEOUT)
                .await?;
            let slugs: Vec<&str> = listed
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|doc| doc["slug"].as_str())
                .filter(|slug| slug.starts_with(&self.prefix))
                .collect();
            if slugs.is_empty() {
                return Ok(());
            }
            for slug in slugs {
                let (status, answer) = self
                    .call(
                        Method::DELETE,
                        "/doc/delete",
                        &[("slug", slug)],
                        None,
                        READ_TIMEOUT,
                    )
                    .await?;
                if status != StatusCode::NOT_FOUND {
                    Self::check("/doc/delete", status, &answer)?;
                }
            }
        }
    }

    async fn search(&self, query: &str, mode: SearchMode, limit: usize) -> Result<Vec<SearchHit>> {
        let query: String = query
            .chars()
            .take(MAX_QUERY_CHARS)
            // uteke hands a full-text query to SQLite FTS5, where `-`, `"`, `:` and
            // friends are operators: "zebra-crossing" would match nothing.
            .map(|c| {
                if mode == SearchMode::Fts && !c.is_alphanumeric() {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        // Several chunks of one document can match; ask for more than needed.
        let body = json!({
            "query": query,
            "limit": (limit * 3).min(MAX_SEARCH_LIMIT),
            "mode": mode.as_str(),
        });
        let answer = self.post("/doc/search", &body, READ_TIMEOUT).await?;
        let hits = self.hits(
            answer.as_array().map(Vec::as_slice).unwrap_or_default(),
            limit,
        );
        Ok(if mode == SearchMode::Semantic {
            confident(hits)
        } else {
            hits
        })
    }

    async fn similar(&self, id: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let body =
            json!({"slug": self.slug(id), "limit": limit + 5, "threshold": SIMILAR_THRESHOLD});
        let (status, answer) = self
            .call(Method::POST, "/doc/similar", &[], Some(&body), READ_TIMEOUT)
            .await?;
        // Not indexed yet: nothing to compare with.
        if status == StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        Self::check("/doc/similar", status, &answer)?;
        Ok(self.hits(
            answer["hits"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
            limit,
        ))
    }

    async fn remember(&self, fact: &str, sources: &[String], related: &[String]) -> Result<String> {
        // The notes a memory rests on go into its metadata: an edge joins two
        // memories only, so no edge links a memory to a note.
        let body = json!({
            "content": fact,
            "tags": [MEMORY_TAG],
            "metadata": {"sources": sources},
            "namespace": self.namespace(),
        });
        let answer = self.post("/remember", &body, WRITE_TIMEOUT).await?;
        let id = answer["id"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| Error::internal("uteke did not return the id of the memory"))?;
        for other in related {
            let edge = json!({"source": id, "target": other, "relation": "related"});
            self.post("/graph/edge", &edge, READ_TIMEOUT).await?;
        }
        Ok(id)
    }

    async fn recall(&self, query: &str, limit: usize) -> Result<Vec<Memory>> {
        let query: String = query.chars().take(MAX_QUERY_CHARS).collect();
        let body = json!({
            "query": query,
            "limit": (limit * 3).min(MAX_SEARCH_LIMIT),
            "namespace": self.namespace(),
        });
        let answer = self.post("/recall", &body, READ_TIMEOUT).await?;
        let memories: Vec<Memory> = answer
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| Self::memory_of(&row["memory"]))
            .take(limit)
            .collect();
        self.with_links(memories).await
    }

    async fn memories(&self, limit: usize) -> Result<Vec<Memory>> {
        let body = json!({"tag": MEMORY_TAG, "limit": limit, "namespace": self.namespace()});
        let answer = self.post("/list", &body, READ_TIMEOUT).await?;
        let mut memories: Vec<Memory> = answer
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Self::memory_of)
            .collect();
        memories.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.id.cmp(&b.id)));
        memories.truncate(limit);
        self.with_links(memories).await
    }

    async fn forget(&self, id: &str) -> Result<()> {
        let (status, answer) = self
            .call(Method::DELETE, "/forget", &[("id", id)], None, READ_TIMEOUT)
            .await?;
        Self::check("/forget", status, &answer)
    }

    async fn shutdown(&self) {
        if let Target::Managed(server) = &self.target {
            server.stop().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter() -> UtekeAdapter {
        UtekeAdapter {
            http: reqwest::Client::new(),
            prefix: "ot-abcd1234-".into(),
            target: Target::External {
                url: "http://127.0.0.1:9".into(),
                token: String::new(),
            },
            health: tokio::sync::Mutex::new(None),
            answered: std::sync::Mutex::new(None),
        }
    }

    #[test]
    fn slugs_are_stable_unique_and_safe() {
        let a = adapter();
        let slug = a.slug("Projects/My Note (v2).md");
        assert!(slug.starts_with("ot-abcd1234-projects-my-note-v2-md-"));
        assert!(slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'));
        assert_eq!(slug, a.slug("Projects/My Note (v2).md"));
        assert_ne!(a.slug("a/b.md"), a.slug("a-b.md"));
        assert!(a.slug("日本語.md").starts_with("ot-abcd1234-md-"));
    }

    #[test]
    fn hits_keep_own_documents_best_chunk_first() {
        let a = adapter();
        let rows = json!([
            {"document": {"slug": "ot-abcd1234-a-1", "title": "a.md"}, "chunk_snippet": "low", "score": 0.2},
            {"document": {"slug": "ot-abcd1234-a-1", "title": "a.md"}, "chunk_snippet": "high", "score": 0.9},
            {"document": {"slug": "someone-elses", "title": "x"}, "score": 1.0},
            {"document": {"slug": "ot-abcd1234-b-2", "title": "b.md"}, "chunk_heading": "H", "score": 0.5},
        ]);
        let hits = a.hits(rows.as_array().unwrap(), 10);
        assert_eq!(hits.len(), 2);
        assert_eq!(
            (hits[0].id.as_str(), hits[0].snippet.as_str()),
            ("a.md", "high")
        );
        assert_eq!(
            (hits[1].id.as_str(), hits[1].heading.as_str()),
            ("b.md", "H")
        );
    }

    /// An engine that answered before and is silent now is at work, not starting again.
    #[test]
    fn a_silent_engine_is_starting_busy_or_gone() {
        assert_eq!(silent(None).state, AdapterState::Starting);
        let busy = silent(Some((Duration::from_secs(400), "0.24.2".into())));
        assert_eq!(busy.state, AdapterState::Ready);
        assert_eq!(busy.version.as_deref(), Some("0.24.2"));
        assert!(busy.message.contains("busy"), "{}", busy.message);
        let gone = silent(Some((Duration::from_secs(31 * 60), "0.24.2".into())));
        assert_eq!(gone.state, AdapterState::Unavailable);
        assert!(gone.message.contains("31 minutes"), "{}", gone.message);
    }

    #[test]
    fn semantic_hits_far_below_the_best_are_dropped() {
        let hit = |id: &str, score: f32| SearchHit {
            id: id.into(),
            snippet: String::new(),
            heading: String::new(),
            score,
        };
        let kept = confident(vec![
            hit("a", 0.57),
            hit("b", 0.41),
            hit("c", 0.35),
            hit("d", 0.27),
        ]);
        assert_eq!(
            kept.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        // Nothing stands out: nothing is hidden.
        assert_eq!(
            confident(vec![hit("a", 0.40), hit("b", 0.35), hit("c", 0.31)]).len(),
            3
        );
        assert!(confident(Vec::new()).is_empty());
    }
}
