//! What the host does for a plugin. A plugin in the sandbox can do nothing by itself: every
//! request to the network, every file and every stored value is a call that lands here, is
//! checked against what the plugin was allowed, and is then done by Otake.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use base64::Engine as _;
use futures_util::StreamExt as _;
use otake_core::{paths, Error, Result};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _, AsyncWriteExt as _};

use crate::manifest::{Manifest, Permissions};

/// The bounds a plugin runs within.
#[derive(Debug, Clone)]
pub struct Limits {
    /// The most memory an instance may hold.
    pub memory: usize,
    /// The longest a plugin may work on its own between two calls to the host.
    pub work: Duration,
    /// The largest body of `http.request` either way, and the largest file read or written
    /// whole. Larger things are streamed with `http.download` and `http.upload`.
    pub body: usize,
    /// The largest value in the plugin's store.
    pub value: usize,
    /// The longest `http.request` may take.
    pub request: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            memory: 256 * 1024 * 1024,
            work: Duration::from_secs(60),
            body: 8 * 1024 * 1024,
            value: 1024 * 1024,
            request: Duration::from_secs(120),
        }
    }
}

/// A file or folder of the workspace, as a plugin sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileInfo {
    /// Workspace-relative, `/`-separated.
    pub path: String,
    pub folder: bool,
    pub size: u64,
    /// Milliseconds since 1970.
    pub modified: i64,
}

/// The chat endpoint of a workspace: an OpenAI-compatible server, its key, and the model the
/// workspace asks.
#[derive(Debug, Clone)]
pub struct ModelEndpoint {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

/// The side of the host that knows the workspace: its files, the plugin's store and settings,
/// and the sign-in. Everything a plugin reaches goes through one of these, after the checks
/// in [`HostCalls`].
#[async_trait]
pub trait Host: Send + Sync {
    /// Whether the workspace handed `path` (a folder, or something in one) to this plugin.
    fn granted(&self, path: &str) -> bool;
    /// The folders the workspace handed to this plugin; "" is the whole workspace.
    fn folders(&self) -> Vec<String> {
        Vec::new()
    }
    /// The workspace's chat endpoint, when one is set up.
    fn model(&self) -> Option<ModelEndpoint> {
        None
    }
    /// A setting the plugin declared, when it is not a secret.
    fn setting(&self, key: &str) -> Option<String>;
    /// A secret the plugin declared. It is put into requests; the plugin never reads it.
    fn secret(&self, key: &str) -> Option<String>;
    /// The access token of the sign-in, refreshed when it ran out.
    async fn access_token(&self) -> Result<String>;

    async fn state_get(&self, key: &str) -> Result<Option<Value>>;
    async fn state_set(&self, key: &str, value: Value) -> Result<()>;
    async fn state_delete(&self, key: &str) -> Result<()>;

    async fn list(&self, folder: &str) -> Result<Vec<FileInfo>>;
    async fn stat(&self, path: &str) -> Result<Option<FileInfo>>;
    /// The content of a file of at most `max` bytes.
    async fn read(&self, path: &str, max: usize) -> Result<Vec<u8>>;
    async fn write(&self, path: &str, bytes: Vec<u8>) -> Result<()>;
    async fn remove(&self, path: &str) -> Result<()>;
    /// Where the file is on disk, to send it from.
    async fn source(&self, path: &str) -> Result<PathBuf>;
    /// A new file to download into, on the workspace's own disk.
    async fn staging(&self) -> Result<PathBuf>;
    /// Takes a finished download into the workspace at `path`.
    async fn store(&self, path: &str, staged: &Path) -> Result<()>;
    /// The file the host named `@handle` for one transfer: the sync engine hands these out
    /// so that what a connector fetches or sends is checked by the engine, not written
    /// straight into the workspace.
    fn transfer(&self, handle: &str) -> Option<PathBuf> {
        let _ = handle;
        None
    }
}

/// A request as a plugin writes it.
#[derive(Debug, Deserialize)]
struct HttpRequest {
    method: String,
    url: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    body_base64: Option<String>,
    /// Add the access token of the sign-in.
    #[serde(default)]
    auth: bool,
}

/// The headers a plugin does not set: the transport's own.
const TRANSPORT_HEADERS: [&str; 4] = ["host", "content-length", "transfer-encoding", "connection"];

/// How much of a failed transfer's answer is handed back for the plugin to read.
const ERROR_BODY: usize = 64 * 1024;

/// The header that carries the address a request was meant for, when it is answered from a
/// record instead ([`HostCalls::rerouted`]).
pub const MEANT_FOR: &str = "x-otake-meant-for";

/// The calls of one plugin in one workspace, checked and carried out.
pub struct HostCalls {
    plugin: String,
    permissions: Permissions,
    /// The keys of the settings that are secrets, and of those that are not.
    secrets: Vec<String>,
    settings: Vec<String>,
    host: Arc<dyn Host>,
    http: reqwest::Client,
    limits: Limits,
    /// The plugin is a program of its own: it may ask where a file is on the machine.
    native: bool,
    /// Tests reach a server on this machine without TLS.
    loopback: bool,
    /// Tests of a plugin answer its requests from a record: every request goes here
    /// instead, with the address it was meant for in a header.
    reroute: Option<String>,
}

impl HostCalls {
    pub fn new(manifest: &Manifest, host: Arc<dyn Host>, limits: Limits) -> Result<HostCalls> {
        Self::build(manifest, host, limits, false)
    }

    /// As [`HostCalls::new`], for the tests of a plugin: what it asks is checked as ever, and
    /// then sent to `service` with the address it was meant for in the header
    /// [`MEANT_FOR`], so that a recorded answer comes back and nothing leaves the machine.
    pub fn rerouted(
        manifest: &Manifest,
        host: Arc<dyn Host>,
        limits: Limits,
        service: &str,
    ) -> Result<HostCalls> {
        let mut calls = Self::build(manifest, host, limits, false)?;
        calls.reroute = Some(service.to_owned());
        Ok(calls)
    }

    fn build(
        manifest: &Manifest,
        host: Arc<dyn Host>,
        limits: Limits,
        loopback: bool,
    ) -> Result<HostCalls> {
        let permissions = manifest.permissions.clone();
        let follow = permissions.clone();
        let http = reqwest::Client::builder()
            .user_agent(format!(
                "Otake/{} ({} {})",
                env!("CARGO_PKG_VERSION"),
                manifest.id,
                manifest.version
            ))
            .connect_timeout(Duration::from_secs(30))
            .read_timeout(Duration::from_secs(60))
            // A provider may send a download elsewhere: only to a host the plugin may reach.
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() >= 5 {
                    return attempt.error("too many redirects");
                }
                match permitted(&follow, attempt.url(), loopback) {
                    Ok(()) => attempt.follow(),
                    Err(e) => attempt.error(e.to_string()),
                }
            }))
            .build()
            .map_err(|e| Error::internal(format!("cannot set up the plugin's requests: {e}")))?;
        let (secrets, settings) = manifest
            .settings
            .iter()
            .partition::<Vec<_>, _>(|setting| setting.secret);
        Ok(HostCalls {
            plugin: manifest.id.clone(),
            permissions,
            secrets: secrets.into_iter().map(|s| s.key.clone()).collect(),
            settings: settings.into_iter().map(|s| s.key.clone()).collect(),
            host,
            http,
            limits,
            native: manifest.runtime == crate::Kind::Native,
            loopback,
            reroute: None,
        })
    }

    /// As [`HostCalls::new`], and reaching services on this machine without TLS and whatever
    /// the manifest lists: for the author of a plugin who runs the service it talks to on
    /// their own machine.
    pub fn with_loopback(
        manifest: &Manifest,
        host: Arc<dyn Host>,
        limits: Limits,
    ) -> Result<HostCalls> {
        Self::build(manifest, host, limits, true)
    }

    #[cfg(test)]
    pub(crate) fn for_tests(
        manifest: &Manifest,
        host: Arc<dyn Host>,
        limits: Limits,
    ) -> Result<HostCalls> {
        Self::build(manifest, host, limits, true)
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Carries out one call of the plugin.
    pub async fn handle(&self, method: &str, params: Value) -> Result<Value> {
        match method {
            "log" => {
                let message: String = field(&params, "message")?;
                let message: String = message.chars().take(2000).collect();
                tracing::info!(plugin = %self.plugin, "{message}");
                Ok(Value::Null)
            }
            "time.now" => Ok(json!(now_ms())),
            "settings.get" => {
                let key: String = field(&params, "key")?;
                if self.secrets.contains(&key) {
                    return Err(Error::invalid(format!(
                        "`{key}` is a secret and is not read: write `${{secret.{key}}}` where a request needs it"
                    )));
                }
                if !self.settings.contains(&key) {
                    return Err(Error::not_found(format!(
                        "the plugin declares no setting `{key}`"
                    )));
                }
                Ok(json!(self.host.setting(&key)))
            }
            "state.get" => {
                let key = self.state_key(&params)?;
                Ok(self.host.state_get(&key).await?.unwrap_or(Value::Null))
            }
            "state.set" => {
                let key = self.state_key(&params)?;
                let value = params.get("value").cloned().unwrap_or(Value::Null);
                let size = serde_json::to_vec(&value)
                    .map(|bytes| bytes.len())
                    .unwrap_or(0);
                if size > self.limits.value {
                    return Err(Error::invalid(format!(
                        "a stored value is at most {} bytes; this one has {size}",
                        self.limits.value
                    )));
                }
                self.host.state_set(&key, value).await?;
                Ok(Value::Null)
            }
            "state.delete" => {
                let key = self.state_key(&params)?;
                self.host.state_delete(&key).await?;
                Ok(Value::Null)
            }
            "http.request" => self.http_request(params).await,
            "model.request" => self.model_request(params).await,
            "http.download" => self.http_download(params).await,
            "http.upload" => self.http_upload(params).await,
            "files.folders" => Ok(json!({"folders": self.host.folders()})),
            "files.list" => {
                let folder = self.workspace_path(&params, "folder", true)?;
                Ok(json!({"entries": self.host.list(&folder).await?}))
            }
            "files.stat" => {
                if let Some(lent) = self.lent(&params)? {
                    let meta = tokio::fs::metadata(&lent).await?;
                    let name: String = field(&params, "path")?;
                    return Ok(json!(FileInfo {
                        path: name,
                        folder: false,
                        size: meta.len(),
                        modified: 0,
                    }));
                }
                let path = self.workspace_path(&params, "path", true)?;
                Ok(json!(self.host.stat(&path).await?))
            }
            "files.read" => {
                // A file handed over for one call (to read its text, say) is read in parts:
                // it may be larger than a plugin takes at once.
                if let Some(lent) = self.lent(&params)? {
                    return self.read_lent(&lent, &params).await;
                }
                let path = self.workspace_path(&params, "path", false)?;
                Ok(encode_body(
                    self.host.read(&path, self.limits.body).await?,
                    "text",
                    "base64",
                ))
            }
            "files.write" => {
                let path = self.workspace_path(&params, "path", false)?;
                let bytes = decode_body(
                    params.get("text").and_then(Value::as_str),
                    params.get("base64").and_then(Value::as_str),
                )?
                .unwrap_or_default();
                if bytes.len() > self.limits.body {
                    return Err(self.too_large("a file written whole"));
                }
                self.host.write(&path, bytes).await?;
                Ok(Value::Null)
            }
            "files.remove" => {
                let path = self.workspace_path(&params, "path", false)?;
                self.host.remove(&path).await?;
                Ok(Value::Null)
            }
            // A program reads and writes with the tools of the system: it is told where a
            // file it may read is, and hands over what it wrote. A module has no such tools.
            "files.locate" => {
                self.program_only(method)?;
                let file = match self.lent(&params)? {
                    Some(lent) => lent,
                    None => {
                        let path = self.workspace_path(&params, "path", false)?;
                        self.host.source(&path).await?
                    }
                };
                Ok(json!({"file": file.to_string_lossy()}))
            }
            "files.store" => {
                self.program_only(method)?;
                let path = self.workspace_path(&params, "path", false)?;
                let from: String = field(&params, "from")?;
                let from = Path::new(&from);
                if !from.is_absolute() || !from.is_file() {
                    return Err(Error::invalid(
                        "`from` is the full path of a file the program wrote",
                    ));
                }
                // A copy is taken: the program keeps its file.
                let staged = self.host.staging().await?;
                tokio::fs::copy(from, &staged).await?;
                self.host.store(&path, &staged).await?;
                Ok(Value::Null)
            }
            other => Err(Error::invalid(format!("the host has no method `{other}`"))),
        }
    }

    fn program_only(&self, method: &str) -> Result<()> {
        if self.native {
            Ok(())
        } else {
            Err(Error::invalid(format!(
                "`{method}` is for a plugin that is a program of its own"
            )))
        }
    }

    fn state_key(&self, params: &Value) -> Result<String> {
        let key: String = field(params, "key")?;
        if key.is_empty() || key.len() > 200 {
            return Err(Error::invalid("a key of the store is 1 to 200 bytes"));
        }
        Ok(key)
    }

    fn too_large(&self, what: &str) -> Error {
        Error::invalid(format!(
            "{what} is at most {} bytes: stream larger content with http.download and http.upload",
            self.limits.body
        ))
    }

    /// The file behind `path` when it names one the host handed over (`@...`).
    fn lent(&self, params: &Value) -> Result<Option<PathBuf>> {
        let Some(handle) = params
            .get("path")
            .and_then(Value::as_str)
            .and_then(|path| path.strip_prefix('@'))
        else {
            return Ok(None);
        };
        self.host
            .transfer(handle)
            .map(Some)
            .ok_or_else(|| Error::not_found("the host handed out no such file"))
    }

    /// The bytes `range` (`[start, end)`, the whole file without one) of a file handed over.
    async fn read_lent(&self, file: &Path, params: &Value) -> Result<Value> {
        let mut file = tokio::fs::File::open(file).await?;
        let total = file.metadata().await?.len();
        let (start, end) = match params.get("range") {
            None | Some(Value::Null) => (0, total),
            Some(range) => serde_json::from_value::<(u64, u64)>(range.clone())
                .map_err(|_| Error::invalid("`range` is [start, end), two byte offsets"))?,
        };
        if start > end || end > total {
            return Err(Error::invalid(format!(
                "the range {start}..{end} is not inside the file's {total} bytes"
            )));
        }
        if end - start > self.limits.body as u64 {
            return Err(Error::invalid(format!(
                "one read is at most {} bytes: read the file in parts with `range`",
                self.limits.body
            )));
        }
        file.seek(std::io::SeekFrom::Start(start)).await?;
        let mut bytes = vec![0u8; (end - start) as usize];
        file.read_exact(&mut bytes).await?;
        Ok(encode_body(bytes, "text", "base64"))
    }

    /// A path of the workspace the plugin named, sound and inside what it was handed.
    /// `root` allows the workspace's root, for listing.
    fn workspace_path(&self, params: &Value, name: &str, root: bool) -> Result<String> {
        let raw: String = field(params, name)?;
        self.granted_path(&raw, root)
    }

    fn granted_path(&self, raw: &str, root: bool) -> Result<String> {
        let path = if root {
            paths::normalize(raw)?
        } else {
            paths::normalize_entry(raw)?
        };
        if !self.permissions.files || !self.host.granted(&path) {
            return Err(Error::invalid(format!(
                "`{path}` is outside the folders this workspace handed to the plugin"
            )));
        }
        Ok(path)
    }

    /// Puts the plugin's secrets where a request names them, as `${secret.key}`.
    fn with_secrets(&self, text: &str) -> Result<String> {
        if !text.contains("${secret.") {
            return Ok(text.to_owned());
        }
        let mut out = text.to_owned();
        for key in &self.secrets {
            let mark = format!("${{secret.{key}}}");
            if out.contains(&mark) {
                let value = self.host.secret(key).ok_or_else(|| {
                    Error::invalid(format!("the secret `{key}` is not filled in yet"))
                })?;
                out = out.replace(&mark, &value);
            }
        }
        if out.contains("${secret.") {
            return Err(Error::invalid(
                "a request names a secret the plugin does not declare",
            ));
        }
        Ok(out)
    }

    /// A request of the plugin, checked and ready to send, without its body.
    async fn prepare(&self, request: &HttpRequest) -> Result<reqwest::RequestBuilder> {
        if !request.method.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(Error::invalid(
                "the method of a request is in capitals, such as GET",
            ));
        }
        let method = reqwest::Method::from_bytes(request.method.as_bytes())
            .map_err(|_| Error::invalid("the method of a request is not one HTTP knows"))?;
        let url = url::Url::parse(&self.with_secrets(&request.url)?)
            .map_err(|_| Error::invalid("the address of a request is not a URL"))?;
        permitted(&self.permissions, &url, self.loopback)?;
        let mut headers = HeaderMap::new();
        for (name, value) in &request.headers {
            let lower = name.to_ascii_lowercase();
            if TRANSPORT_HEADERS.contains(&lower.as_str()) {
                continue;
            }
            if lower == "authorization" && request.auth {
                return Err(Error::invalid(
                    "a request with `auth` gets its Authorization header from the host",
                ));
            }
            let name = HeaderName::from_bytes(lower.as_bytes())
                .map_err(|_| Error::invalid(format!("`{name}` is not a header name")))?;
            let value = HeaderValue::from_str(&self.with_secrets(value)?).map_err(|_| {
                Error::invalid(format!("the value of `{name}` is not a header value"))
            })?;
            headers.insert(name, value);
        }
        let mut builder = match &self.reroute {
            Some(service) => self
                .http
                .request(method, service)
                .headers(headers)
                .header(MEANT_FOR, url.as_str()),
            None => self.http.request(method, url).headers(headers),
        };
        if request.auth {
            builder = builder.bearer_auth(self.host.access_token().await?);
        }
        Ok(builder)
    }

    /// One request to the workspace's chat endpoint, with the workspace's key. The plugin
    /// names a path below the endpoint (`/images/generations`) and a JSON body; a body that
    /// names no model gets the workspace's.
    async fn model_request(&self, params: Value) -> Result<Value> {
        if !self.permissions.model {
            return Err(Error::invalid(
                "the plugin's manifest does not ask for the workspace's model (`permissions.model`)",
            ));
        }
        let path: String = field(&params, "path")?;
        let sound = path.starts_with('/')
            && !path.contains("..")
            && !path.contains("//")
            && path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'.'));
        if !sound {
            return Err(Error::invalid(format!(
                "`{path}` is not a path below the workspace's chat endpoint, such as `/images/generations`"
            )));
        }
        let Some(endpoint) = self
            .host
            .model()
            .filter(|endpoint| !endpoint.base_url.trim().is_empty())
        else {
            return Err(Error::unavailable(
                "this workspace has no chat model set up",
            ));
        };
        let mut body = params.get("body").cloned().unwrap_or_else(|| json!({}));
        let Some(fields) = body.as_object_mut() else {
            return Err(Error::invalid("the body of model.request is a JSON object"));
        };
        if !fields.contains_key("model") {
            fields.insert("model".to_owned(), json!(endpoint.model));
        }
        let sent = serde_json::to_vec(&body).map_err(|e| Error::invalid(e.to_string()))?;
        if sent.len() > self.limits.body {
            return Err(self.too_large("the body of model.request"));
        }
        // A client of its own: an answer made by a model may take longer to start than a
        // plugin's other requests are given, and it follows no redirect to another host.
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(self.limits.request)
            .build()
            .map_err(|e| Error::internal(format!("cannot set up the request: {e}")))?;
        let url = format!("{}{path}", endpoint.base_url.trim().trim_end_matches('/'));
        let mut request = http
            .post(url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(sent);
        if !endpoint.api_key.is_empty() {
            request = request.bearer_auth(&endpoint.api_key);
        }
        let response = request.send().await.map_err(|e| {
            Error::unavailable(format!("the workspace's chat endpoint did not answer: {e}"))
        })?;
        let status = response.status().as_u16();
        let body = read_capped(response, self.limits.body)
            .await?
            .ok_or_else(|| self.too_large("the answer to model.request"))?;
        let mut answer = encode_body(body, "body", "body_base64");
        answer["status"] = json!(status);
        Ok(answer)
    }

    async fn http_request(&self, params: Value) -> Result<Value> {
        let request: HttpRequest = parse(params)?;
        let mut builder = self.prepare(&request).await?.timeout(self.limits.request);
        let text = match &request.body {
            Some(body) => Some(self.with_secrets(body)?),
            None => None,
        };
        if let Some(body) = decode_body(text.as_deref(), request.body_base64.as_deref())? {
            if body.len() > self.limits.body {
                return Err(self.too_large("the body of http.request"));
            }
            builder = builder.body(body);
        }
        let response = builder.send().await.map_err(|e| unreachable_host(&e))?;
        let status = response.status().as_u16();
        let headers = header_map(response.headers());
        let body = read_capped(response, self.limits.body)
            .await?
            .ok_or_else(|| self.too_large("the answer to http.request"))?;
        let mut answer = encode_body(body, "body", "body_base64");
        answer["status"] = json!(status);
        answer["headers"] = json!(headers);
        Ok(answer)
    }

    /// Streams the body of a request into a file. A request that does not succeed writes
    /// nothing and hands back the start of what the provider said.
    async fn http_download(&self, params: Value) -> Result<Value> {
        let request: HttpRequest = parse(params.get("request").cloned().unwrap_or(Value::Null))?;
        let to: String = field(&params, "to")?;
        let target = self.target(&to).await?;
        let response = self
            .prepare(&request)
            .await?
            .send()
            .await
            .map_err(|e| unreachable_host(&e))?;
        let status = response.status();
        let headers = header_map(response.headers());
        if !status.is_success() {
            let body = read_capped(response, ERROR_BODY).await?.unwrap_or_default();
            let mut answer = encode_body(body, "body", "body_base64");
            answer["status"] = json!(status.as_u16());
            answer["headers"] = json!(headers);
            return Ok(answer);
        }
        let staged = target.staged().to_owned();
        let written = async {
            let mut file = tokio::fs::File::create(&staged).await?;
            let mut hasher = <sha2::Sha256 as sha2::Digest>::new();
            let mut size = 0u64;
            let mut stream = response.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk
                    .map_err(|e| Error::unavailable(format!("the download broke off: {e}")))?;
                sha2::Digest::update(&mut hasher, &chunk);
                size += chunk.len() as u64;
                file.write_all(&chunk).await?;
            }
            file.flush().await?;
            let digest = sha2::Digest::finalize(hasher);
            Ok::<_, Error>((size, hex(&digest)))
        }
        .await;
        let (size, sha256) = match written {
            Ok(done) => done,
            Err(e) => {
                if let Target::Workspace { .. } = target {
                    let _ = tokio::fs::remove_file(&staged).await;
                }
                return Err(e);
            }
        };
        if let Target::Workspace { path, staged } = &target {
            let stored = self.host.store(path, staged).await;
            if stored.is_err() {
                let _ = tokio::fs::remove_file(staged).await;
            }
            stored?;
        }
        Ok(json!({"status": status.as_u16(), "headers": headers, "size": size, "sha256": sha256}))
    }

    /// Streams a file, or a part of it, as the body of a request.
    async fn http_upload(&self, params: Value) -> Result<Value> {
        let request: HttpRequest = parse(params.get("request").cloned().unwrap_or(Value::Null))?;
        let from: String = field(&params, "from")?;
        let source = match from.strip_prefix('@') {
            Some(handle) => self.host.transfer(handle).ok_or_else(|| {
                Error::not_found("the host handed out no such file for this transfer")
            })?,
            None => {
                let path = self.granted_path(&from, false)?;
                self.host.source(&path).await?
            }
        };
        let mut file = tokio::fs::File::open(&source).await?;
        let total = file.metadata().await?.len();
        let (start, end) = match params.get("range") {
            None | Some(Value::Null) => (0, total),
            Some(range) => {
                let (start, end): (u64, u64) = serde_json::from_value(range.clone())
                    .map_err(|_| Error::invalid("`range` is [start, end), two byte offsets"))?;
                if start > end || end > total {
                    return Err(Error::invalid(format!(
                        "the range {start}..{end} is not inside the file's {total} bytes"
                    )));
                }
                (start, end)
            }
        };
        file.seek(std::io::SeekFrom::Start(start)).await?;
        let length = end - start;
        let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(file.take(length)));
        let response = self
            .prepare(&request)
            .await?
            .header(reqwest::header::CONTENT_LENGTH, length)
            .body(body)
            .send()
            .await
            .map_err(|e| unreachable_host(&e))?;
        let status = response.status().as_u16();
        let headers = header_map(response.headers());
        let body = read_capped(response, self.limits.body)
            .await?
            .ok_or_else(|| self.too_large("the answer to http.upload"))?;
        let mut answer = encode_body(body, "body", "body_base64");
        answer["status"] = json!(status);
        answer["headers"] = json!(headers);
        answer["sent"] = json!(length);
        Ok(answer)
    }

    /// Where a download goes: a file the host named for the transfer, or the workspace by
    /// way of a staging file.
    async fn target(&self, to: &str) -> Result<Target> {
        match to.strip_prefix('@') {
            Some(handle) => self
                .host
                .transfer(handle)
                .map(Target::Handed)
                .ok_or_else(|| {
                    Error::not_found("the host handed out no such file for this transfer")
                }),
            None => Ok(Target::Workspace {
                path: self.granted_path(to, false)?,
                staged: self.host.staging().await?,
            }),
        }
    }
}

enum Target {
    Handed(PathBuf),
    Workspace { path: String, staged: PathBuf },
}

impl Target {
    fn staged(&self) -> &Path {
        match self {
            Target::Handed(path) | Target::Workspace { staged: path, .. } => path,
        }
    }
}

/// Whether the plugin may send a request to `url`: over TLS, to a host it was allowed, with
/// no sign-in written into the address.
fn permitted(permissions: &Permissions, url: &url::Url, loopback: bool) -> Result<()> {
    let host = url
        .host_str()
        .ok_or_else(|| Error::invalid("the address of a request has no host"))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Error::invalid(
            "the address of a request carries no user name or password",
        ));
    }
    let local = loopback && matches!(host, "127.0.0.1" | "localhost");
    if url.scheme() != "https" && !(local && url.scheme() == "http") {
        return Err(Error::invalid("a plugin's requests go over https"));
    }
    if !local && !permissions.allows_host(host) {
        return Err(Error::invalid(format!(
            "the plugin was not allowed to reach {host}"
        )));
    }
    Ok(())
}

fn unreachable_host(error: &reqwest::Error) -> Error {
    // A refused redirect carries the reason it was refused.
    if error.is_redirect() {
        let reason = std::error::Error::source(error)
            .map(ToString::to_string)
            .unwrap_or_else(|| "a redirect was refused".to_owned());
        return Error::invalid(reason);
    }
    let host = error
        .url()
        .and_then(url::Url::host_str)
        .unwrap_or("the host")
        .to_owned();
    if error.is_timeout() {
        Error::unavailable(format!("{host} took too long to answer"))
    } else {
        Error::unavailable(format!("cannot reach {host}"))
    }
}

/// The body of an answer, or `None` when it is larger than `max`.
async fn read_capped(response: reqwest::Response, max: usize) -> Result<Option<Vec<u8>>> {
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| Error::unavailable(format!("the answer broke off: {e}")))?;
        if body.len() + chunk.len() > max {
            return Ok(None);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Some(body))
}

/// Header names in lower case; a header sent several times has its values joined.
fn header_map(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    for (name, value) in headers {
        let Ok(value) = value.to_str() else {
            continue;
        };
        map.entry(name.as_str().to_owned())
            .and_modify(|joined| {
                joined.push_str(", ");
                joined.push_str(value);
            })
            .or_insert_with(|| value.to_owned());
    }
    map
}

/// Bytes as JSON: under `text` when they are UTF-8, else in base64 under `encoded`.
fn encode_body(bytes: Vec<u8>, text: &str, encoded: &str) -> Value {
    match String::from_utf8(bytes) {
        Ok(body) => json!({ text: body }),
        Err(not_text) => json!({
            encoded: base64::engine::general_purpose::STANDARD.encode(not_text.into_bytes())
        }),
    }
}

fn decode_body(text: Option<&str>, encoded: Option<&str>) -> Result<Option<Vec<u8>>> {
    match (text, encoded) {
        (Some(_), Some(_)) => Err(Error::invalid("give a body as text or as base64, not both")),
        (Some(text), None) => Ok(Some(text.as_bytes().to_vec())),
        (None, Some(encoded)) => base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map(Some)
            .map_err(|_| Error::invalid("the base64 of a body does not decode")),
        (None, None) => Ok(None),
    }
}

fn parse<T: for<'de> Deserialize<'de>>(value: Value) -> Result<T> {
    serde_json::from_value(value)
        .map_err(|e| Error::invalid(format!("the call's parameters are not right: {e}")))
}

fn field<T: for<'de> Deserialize<'de>>(params: &Value, name: &str) -> Result<T> {
    let value = params
        .get(name)
        .cloned()
        .ok_or_else(|| Error::invalid(format!("the call needs `{name}`")))?;
    serde_json::from_value(value)
        .map_err(|_| Error::invalid(format!("`{name}` has the wrong type")))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as i64)
        .unwrap_or(0)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}
