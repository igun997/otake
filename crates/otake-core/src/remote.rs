//! Two-way sync of a workspace with the same workspace on another Otake instance.
//!
//! The linking side does all the work. Each pass reads the local manifest and the
//! server's, compares both with the base remembered from the last sync, and acts per
//! path (see [`decide`]). The server only answers the `sync` routes of `docs/api.md`,
//! the ordinary raw download and the event stream.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use reqwest::{Method, RequestBuilder, Response, StatusCode, Url};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{broadcast, Notify};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::history::{Actor, Hint, Intent, Journal};
use crate::kind::Kind;
use crate::workspace::Workspace;
use crate::{now_ms, paths, Error, Result};

const HASHES_FILE: &str = "hashes.json";
const SYNC_FILE: &str = "sync.json";
/// Conflict copies remembered for the status.
const CONFLICTS_KEPT: usize = 20;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Bound for the small JSON calls. File transfers and the event stream have none.
const CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// Passes also run this often, to catch whatever the other triggers missed.
const PERIOD: Duration = Duration::from_secs(5 * 60);
/// Local changes are synced once they have been quiet this long...
const QUIET: Duration = Duration::from_millis(1500);
/// ...or after this long of continuous change.
const QUIET_MAX: Duration = Duration::from_secs(10);
const RETRY_MIN: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(60);
/// The server's answer to a token it does not accept, as the API reports it.
/// A file larger than this goes to the server in parts of this size: what the server's upload
/// sessions take, and well below what proxies in front of a server refuse (Cloudflare: 100 MB).
const PART: u64 = 8 * 1024 * 1024;
/// One part may take this long on a slow line.
const PART_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// A part is tried this often in a row before the upload counts as failed for this pass.
const PART_TRIES: u32 = 4;

const REFUSED: &str = "the server refused the token";

/// Called with the paths a pass changed on this side, once they are written.
pub(crate) type Applied =
    Arc<dyn Fn(Vec<String>) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// What one side has for a file: path, size, mtime (ms) and SHA-256 hex.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileState {
    pub path: String,
    pub size: u64,
    pub mtime: i64,
    pub hash: String,
    /// The author of the server's latest revision of the file, when the server names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Actor>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Cached {
    size: u64,
    mtime: i64,
    hash: String,
}

/// Content hashes by path, kept in `hashes.json` of the data folder. An entry is used only
/// while the file still has the size and mtime it was recorded with.
#[derive(Debug)]
pub struct HashCache {
    path: PathBuf,
    entries: Mutex<HashMap<String, Cached>>,
}

impl HashCache {
    pub fn new(data_dir: &Path) -> HashCache {
        let path = data_dir.join(HASHES_FILE);
        let entries: HashMap<String, Cached> = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        HashCache {
            path,
            entries: Mutex::new(entries),
        }
    }

    fn entries(&self) -> MutexGuard<'_, HashMap<String, Cached>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn get(&self, path: &str, size: u64, mtime: i64) -> Option<String> {
        self.entries()
            .get(path)
            .filter(|c| c.size == size && c.mtime == mtime)
            .map(|c| c.hash.clone())
    }

    fn put(&self, path: &str, size: u64, mtime: i64, hash: &str) {
        let mut entries = self.entries();
        entries.insert(
            path.to_string(),
            Cached {
                size,
                mtime,
                hash: hash.to_string(),
            },
        );
        self.save(&entries);
    }

    /// The path last recorded with this content, if any.
    pub(crate) fn path_of(&self, hash: &str) -> Option<String> {
        self.entries()
            .iter()
            .find(|(_, cached)| cached.hash == hash)
            .map(|(path, _)| path.clone())
    }

    fn forget(&self, path: &str) {
        let mut entries = self.entries();
        if entries.remove(path).is_some() {
            self.save(&entries);
        }
    }

    /// Best effort: a cache that cannot be written only costs hashing again.
    fn save(&self, entries: &HashMap<String, Cached>) {
        let written = serde_json::to_vec(entries)
            .map_err(io::Error::other)
            .and_then(|bytes| {
                // Unique temporary name: two caches may share the folder.
                let tmp = self
                    .path
                    .with_extension(format!("{}.tmp", uuid::Uuid::new_v4().simple()));
                std::fs::write(&tmp, bytes)?;
                std::fs::rename(&tmp, &self.path)
            });
        if let Err(e) = written {
            tracing::warn!("cannot save {}: {e}", self.path.display());
        }
    }
}

/// SHA-256 of a file, read in chunks. Blocking.
pub(crate) fn hash_file(path: &Path) -> io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(crate::hex(&hasher.finalize()))
}

fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

fn changed_meanwhile(path: &str) -> Error {
    Error::Conflict(format!("{path} changed meanwhile"))
}

/// Hash of the file at `path` now, `None` when there is none.
fn current_hash(workspace: &Workspace, cache: &HashCache, path: &str) -> Result<Option<String>> {
    let abs = workspace.abs(path)?;
    let meta = match std::fs::metadata(&abs) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if meta.is_dir() {
        return Err(Error::Conflict(format!("a folder is in the way of {path}")));
    }
    let (size, mtime) = (meta.len(), mtime_ms(&meta));
    if let Some(hash) = cache.get(path, size, mtime) {
        return Ok(Some(hash));
    }
    let hash = hash_file(&abs)?;
    cache.put(path, size, mtime, &hash);
    Ok(Some(hash))
}

/// Every file of the workspace with its hash. Blocking: call it from `spawn_blocking`.
pub fn manifest(workspace: &Workspace, cache: &HashCache) -> Result<Vec<FileState>> {
    let mut known = cache.entries();
    let mut next = HashMap::new();
    let mut files = Vec::new();
    for entry in workspace
        .scan()?
        .into_iter()
        .filter(|e| !matches!(e.kind, Kind::Folder))
    {
        let hash = match known.get(&entry.path) {
            Some(c) if c.size == entry.size && c.mtime == entry.mtime => c.hash.clone(),
            _ => match hash_file(&workspace.abs(&entry.path)?) {
                Ok(hash) => hash,
                // Removed since the scan: it is simply not in the manifest.
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            },
        };
        next.insert(
            entry.path.clone(),
            Cached {
                size: entry.size,
                mtime: entry.mtime,
                hash: hash.clone(),
            },
        );
        files.push(FileState {
            path: entry.path,
            size: entry.size,
            mtime: entry.mtime,
            hash,
            by: None,
        });
    }
    if *known != next {
        cache.save(&next);
        *known = next;
    }
    Ok(files)
}

/// Server side of `PUT sync/file`: moves `tmp` to `path` when the current content is `base`
/// (`""`: no file). `tmp` must be in the workspace's temporary folder, so the move is a rename.
/// A temporary file that was not moved is removed.
pub fn store_file(
    workspace: &Workspace,
    cache: &HashCache,
    path: &str,
    base: &str,
    tmp: &Path,
) -> Result<FileState> {
    let stored = paths::normalize_entry(path).and_then(|path| {
        let hash = hash_file(tmp)?;
        install(workspace, cache, &path, base, tmp, &hash)
    });
    if stored.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    stored
}

/// Moves `tmp` to `path` over whatever is there: a write that does not depend on what its
/// writer read before. `tmp` must be in the workspace's temporary folder.
pub fn replace_file(
    workspace: &Workspace,
    cache: &HashCache,
    path: &str,
    tmp: &Path,
) -> Result<FileState> {
    let stored = paths::normalize_entry(path).and_then(|path| {
        let hash = hash_file(tmp)?;
        let base = current_hash(workspace, cache, &path)?.unwrap_or_default();
        install(workspace, cache, &path, &base, tmp, &hash)
    });
    if stored.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    stored
}

/// Server side of `DELETE sync/file`: trashes `path` when its content is `base`.
/// A missing file is not an error.
pub fn remove_file(workspace: &Workspace, cache: &HashCache, path: &str, base: &str) -> Result<()> {
    let path = paths::normalize_entry(path)?;
    match current_hash(workspace, cache, &path)? {
        None => Ok(()),
        Some(hash) if hash == base => {
            workspace.trash(&path)?;
            cache.forget(&path);
            Ok(())
        }
        Some(_) => Err(changed_meanwhile(&path)),
    }
}

/// Moves `tmp` (whose content hashes to `hash`) to `path`, if `path` currently holds `base`.
fn install(
    workspace: &Workspace,
    cache: &HashCache,
    path: &str,
    base: &str,
    tmp: &Path,
    hash: &str,
) -> Result<FileState> {
    let abs = workspace.abs(path)?;
    if current_hash(workspace, cache, path)?
        .as_deref()
        .unwrap_or("")
        != base
    {
        return Err(changed_meanwhile(path));
    }
    if let Some(dir) = abs.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::rename(tmp, &abs)?;
    let meta = std::fs::metadata(&abs)?;
    let (size, mtime) = (meta.len(), mtime_ms(&meta));
    cache.put(path, size, mtime, hash);
    Ok(FileState {
        path: path.to_string(),
        size,
        mtime,
        hash: hash.to_string(),
        by: None,
    })
}

/// `Name (conflict <server> <when>).ext`: the other side's version of a file changed on both
/// sides. The extension is the last one, as for the file itself.
pub fn conflict_name(name: &str, server: &str, when: &str) -> String {
    let stem = paths::stem(name);
    let ext = &name[stem.len()..];
    // The label becomes part of a file name, so characters that cannot be in one go.
    let cleaned: String = server
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    let label = match cleaned.trim() {
        "" => "server",
        trimmed => trimmed,
    };
    format!("{stem} (conflict {label} {when}){ext}")
}

/// What a pass does with one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    /// Both sides agree, or nothing is there. Only the remembered hash may change.
    Keep,
    /// Send this side's version; the server's hash is the base.
    Upload,
    /// Fetch the server's version.
    Download,
    /// The server deleted it: trash the local copy.
    DeleteLocal,
    /// This side deleted it: delete it on the server.
    DeleteRemote,
    /// Both sides changed it differently: keep the server's version as a copy, send both.
    Conflict,
}

/// The rule of `docs/api.md` (Sync), from the hash here, there, and at the last sync.
/// A change on one side wins over no change on the other, a deletion is a change, and
/// both sides changing to the same content is nothing to do.
fn decide(local: Option<&str>, remote: Option<&str>, base: Option<&str>) -> Action {
    let local_changed = local != base;
    let remote_changed = remote != base;
    match (local_changed, remote_changed) {
        (false, false) => Action::Keep,
        (true, false) if local.is_some() => Action::Upload,
        (true, false) => Action::DeleteRemote,
        (false, true) if remote.is_some() => Action::Download,
        (false, true) => Action::DeleteLocal,
        (true, true) if local == remote => Action::Keep,
        (true, true) if remote.is_none() => Action::Upload,
        (true, true) if local.is_none() => Action::Download,
        (true, true) => Action::Conflict,
    }
}

/// A failed call, kept apart from [`Error`] so the engine can react to its kind.
#[derive(Debug)]
enum Failed {
    /// The server did not answer at all.
    Unreachable(String),
    Status {
        status: StatusCode,
        message: String,
    },
    Other(Error),
}

impl From<Error> for Failed {
    fn from(e: Error) -> Failed {
        Failed::Other(e)
    }
}

impl From<io::Error> for Failed {
    fn from(e: io::Error) -> Failed {
        Failed::Other(Error::Io(e))
    }
}

impl From<Failed> for Error {
    fn from(f: Failed) -> Error {
        match f {
            Failed::Unreachable(message) => Error::unavailable(message),
            Failed::Other(e) => e,
            Failed::Status { status, message } => {
                let or = |default: &str| {
                    if message.is_empty() {
                        default.to_string()
                    } else {
                        message.clone()
                    }
                };
                match status {
                    StatusCode::UNAUTHORIZED => Error::invalid(REFUSED),
                    StatusCode::FORBIDDEN => {
                        Error::invalid(or("this token may not use this workspace on the server"))
                    }
                    StatusCode::NOT_FOUND => Error::not_found(or("not found on the server")),
                    StatusCode::CONFLICT => Error::Conflict(or("changed on the server")),
                    StatusCode::BAD_REQUEST => Error::invalid(or("the server refused the request")),
                    StatusCode::SERVICE_UNAVAILABLE => {
                        Error::unavailable(or("the server is not ready"))
                    }
                    _ => Error::internal(format!("the server answered {status}: {message}")),
                }
            }
        }
    }
}

/// `{"error", "message"}`, the body of every failed API answer.
#[derive(Deserialize)]
struct Problem {
    #[serde(default)]
    message: String,
}

/// One server, as one [`reqwest::Client`] with the token attached to every call.
#[derive(Clone)]
struct Http {
    client: reqwest::Client,
    base: Url,
    origin: String,
    token: String,
}

impl Http {
    fn new(server: &Server) -> Result<Http> {
        let base = Url::parse(server.url.trim())
            .map_err(|_| Error::invalid("the server address is not a valid URL"))?;
        if !matches!(base.scheme(), "http" | "https") || base.host().is_none() {
            return Err(Error::invalid(
                "the server address must start with http:// or https://",
            ));
        }
        let client = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .map_err(|e| Error::internal(format!("cannot start the HTTP client: {e}")))?;
        Ok(Http {
            client,
            origin: base.origin().ascii_serialization(),
            base,
            token: server.token.clone(),
        })
    }

    /// A request for `segments` below the server address, the segments percent-encoded.
    fn request(&self, method: Method, segments: &[&str]) -> Result<RequestBuilder, Failed> {
        let mut url = self.base.clone();
        {
            let mut parts = url
                .path_segments_mut()
                .map_err(|()| Error::invalid("the server address cannot take a path"))?;
            parts.extend(segments);
        }
        Ok(self.client.request(method, url).bearer_auth(&self.token))
    }

    /// Like [`Http::request`], for the small JSON calls: bounded in time.
    fn call(&self, method: Method, segments: &[&str]) -> Result<RequestBuilder, Failed> {
        Ok(self.request(method, segments)?.timeout(CALL_TIMEOUT))
    }

    async fn send_raw(&self, request: RequestBuilder) -> Result<Response, Failed> {
        request
            .send()
            .await
            .map_err(|_| Failed::Unreachable(format!("cannot reach {}", self.origin)))
    }

    /// The answer when it is a success, else what the server said.
    async fn check(response: Response) -> Result<Response, Failed> {
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let message = response
            .json::<Problem>()
            .await
            .map(|p| p.message)
            .unwrap_or_default();
        Err(Failed::Status { status, message })
    }

    async fn send(&self, request: RequestBuilder) -> Result<Response, Failed> {
        Http::check(self.send_raw(request).await?).await
    }

    async fn json<T: for<'de> Deserialize<'de>>(response: Response) -> Result<T, Failed> {
        response.json::<T>().await.map_err(|_| {
            Failed::Other(Error::invalid(
                "the server answered in a form Otake does not understand",
            ))
        })
    }

    async fn manifest(&self, remote: &str) -> Result<Vec<FileState>, Failed> {
        #[derive(Deserialize)]
        struct Manifest {
            files: Vec<FileState>,
        }
        // No time limit: the server hashes the whole workspace before it answers.
        let request = self.request(Method::GET, &["api", "w", remote, "sync", "manifest"])?;
        let manifest: Manifest = Http::json(self.send(request).await?).await?;
        // Paths that Otake would not write itself are not part of the workspace.
        Ok(manifest
            .files
            .into_iter()
            .filter(|f| paths::normalize_entry(&f.path).is_ok_and(|p| p == f.path))
            .collect())
    }

    /// Uploads `body` to `path` if the server holds `base` there; answers the hash it stored.
    /// A file larger than one part goes up in parts, so that no request is larger than
    /// proxies in front of a server allow, and an interrupted upload resumes.
    async fn upload(
        &self,
        remote: &str,
        path: &str,
        base: &str,
        mut body: tokio::fs::File,
    ) -> Result<String, Failed> {
        #[derive(Deserialize)]
        struct Stored {
            hash: String,
        }
        let size = body.metadata().await?.len();
        let session = if size > PART {
            self.upload_parts(remote, path, size, &mut body).await?
        } else {
            None
        };
        let request = match &session {
            Some(id) => self
                .call(Method::PUT, &["api", "w", remote, "sync", "file"])?
                .query(&[("path", path), ("base", base), ("upload", id)]),
            None => {
                body.seek(io::SeekFrom::Start(0)).await?;
                self.request(Method::PUT, &["api", "w", remote, "sync", "file"])?
                    .query(&[("path", path), ("base", base)])
                    .body(body)
            }
        };
        let stored: Stored = Http::json(self.send(request).await?).await?;
        Ok(stored.hash)
    }

    /// Sends `body` to an upload session of the server in parts and answers the session's id.
    /// `None`: the server offers no sessions for this file (it is older, or the file is larger
    /// than its sessions take), so the file goes in one request as before.
    async fn upload_parts(
        &self,
        remote: &str,
        path: &str,
        size: u64,
        body: &mut tokio::fs::File,
    ) -> Result<Option<String>, Failed> {
        #[derive(Deserialize)]
        struct Offer {
            id: String,
            url: String,
        }
        #[derive(Deserialize)]
        struct Progress {
            received: u64,
        }
        let ask = self
            .call(Method::POST, &["api", "w", remote, "uploads"])?
            .json(&serde_json::json!({
                "name": paths::name(path), "dir": "", "size": size, "direct": false,
            }));
        let offer: Offer = match self.send(ask).await {
            Ok(response) => Http::json(response).await?,
            Err(Failed::Status {
                status:
                    StatusCode::NOT_FOUND
                    | StatusCode::METHOD_NOT_ALLOWED
                    | StatusCode::PAYLOAD_TOO_LARGE,
                ..
            }) => return Ok(None),
            Err(e) => return Err(e),
        };
        // The address of this server as this side reaches it, with the session's ticket.
        let ticket = offer.url.rsplit('/').next().unwrap_or_default();
        let mut offset = 0u64;
        let mut failures = 0u32;
        while offset < size {
            let length = usize::try_from(PART.min(size - offset)).unwrap_or(usize::MAX);
            let mut part = vec![0u8; length];
            body.seek(io::SeekFrom::Start(offset)).await?;
            body.read_exact(&mut part).await?;
            let request = self
                .request(Method::PUT, &["api", "uploads", ticket])?
                .query(&[("offset", offset)])
                .timeout(PART_TIMEOUT)
                .body(part);
            let sent = match self.send_raw(request).await {
                Ok(response) if response.status() == StatusCode::CONFLICT => {
                    // The server holds another count (a part whose answer was lost): go on there.
                    Http::json::<Progress>(response).await.map(|p| p.received)
                }
                Ok(response) => match Http::check(response).await {
                    Ok(response) => Http::json::<Progress>(response).await.map(|p| p.received),
                    Err(e) => Err(e),
                },
                Err(e) => Err(e),
            };
            match sent {
                Ok(received) if received > offset && received <= size => {
                    offset = received;
                    failures = 0;
                }
                Ok(received) if received < offset => offset = received,
                // A lapsed session cannot go on; anything else is tried again a few times.
                Err(Failed::Status { status, message }) if status == StatusCode::NOT_FOUND => {
                    return Err(Failed::Status { status, message })
                }
                other => {
                    failures += 1;
                    if failures >= PART_TRIES {
                        return Err(other.err().unwrap_or_else(|| {
                            Failed::Other(Error::unavailable(
                                "the server did not take a part of the file",
                            ))
                        }));
                    }
                    tokio::time::sleep(RETRY_MIN).await;
                }
            }
        }
        Ok(Some(offer.id))
    }

    async fn delete(&self, remote: &str, path: &str, base: &str) -> Result<(), Failed> {
        let request = self
            .call(Method::DELETE, &["api", "w", remote, "sync", "file"])?
            .query(&[("path", path), ("base", base)]);
        self.send(request).await?;
        Ok(())
    }

    /// The content of `path` as the server has it now, streamed.
    async fn download(&self, remote: &str, path: &str) -> Result<Response, Failed> {
        let request = self
            .request(Method::GET, &["api", "w", remote, "raw"])?
            .query(&[("path", path)]);
        self.send(request).await
    }

    /// The author of the server's latest revision of `path`, when it names one.
    async fn latest_author(&self, remote: &str, path: &str) -> Option<Actor> {
        #[derive(Deserialize)]
        struct Row {
            by: Option<Actor>,
        }
        let request = self
            .call(Method::GET, &["api", "w", remote, "history"])
            .ok()?
            .query(&[("path", path), ("limit", "1")]);
        let rows: Vec<Row> = Http::json(self.send(request).await.ok()?).await.ok()?;
        rows.into_iter().next()?.by
    }
}

/// One server as the client sees it.
#[derive(Debug, Clone)]
pub struct Server {
    pub url: String,
    pub token: String,
    pub name: String,
}

#[derive(Deserialize)]
struct AppInfo {
    workspaces: Vec<RemoteWorkspace>,
}

impl Server {
    /// `POST /api/login {email, password, device}`: signs a member in at the
    /// server at `url` and returns the personal token this device gets.
    /// A wrong password is `Error::Invalid("wrong email or password")`.
    pub async fn sign_in(url: &str, email: &str, password: &str, device: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct SignedIn {
            token: String,
        }
        let http = Http::new(&Server {
            url: url.to_owned(),
            token: String::new(),
            name: String::new(),
        })?;
        let mut target = http.base.clone();
        target
            .path_segments_mut()
            .map_err(|()| Error::invalid("the server address cannot take a path"))?
            .extend(["api", "login"]);
        let request = http
            .client
            .post(target)
            .timeout(CALL_TIMEOUT)
            .json(&serde_json::json!({"email": email, "password": password, "device": device}));
        let response = http.send_raw(request).await?;
        match response.status() {
            StatusCode::UNAUTHORIZED => Err(Error::invalid("wrong email or password")),
            StatusCode::TOO_MANY_REQUESTS => Err(Error::invalid(
                "too many wrong passwords for this address: wait 15 minutes",
            )),
            StatusCode::NOT_FOUND => Err(Error::invalid(
                "the address does not answer as an Otake server",
            )),
            // A server from before accounts wants a token and nothing else.
            StatusCode::UNPROCESSABLE_ENTITY => Err(Error::invalid(
                "this server does not know accounts yet: sign in with an access token",
            )),
            _ => {
                let signed: SignedIn = Http::json(Http::check(response).await?).await?;
                Ok(signed.token)
            }
        }
    }

    /// `GET /api/app`: fails with `Error::invalid` when the URL does not answer as Otake, `Error::unavailable` when unreachable, and a distinct `Error::Invalid("the server refused the token")` on 401.
    pub async fn workspaces(&self) -> Result<Vec<RemoteWorkspace>> {
        let not_otake = || Error::invalid("the address does not answer as an Otake server");
        let http = Http::new(self)?;
        let request = http.call(Method::GET, &["api", "app"])?;
        let response = http.send_raw(request).await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Err(not_otake());
        }
        let response = Http::check(response).await?;
        let app: AppInfo = response.json().await.map_err(|_| not_otake())?;
        Ok(app.workspaces)
    }

    /// One call to this server with the sign-in kept for it, answered as the server answered
    /// it: its status and its JSON body (`Null` when it sent none). Only a server that does not
    /// answer at all is an error. The caller decides which calls it passes on.
    pub async fn relay(
        &self,
        method: &str,
        segments: &[&str],
        body: Option<&serde_json::Value>,
    ) -> Result<(u16, serde_json::Value)> {
        let http = Http::new(self)?;
        let method = Method::from_bytes(method.as_bytes())
            .map_err(|_| Error::invalid("not an HTTP method"))?;
        let mut request = http.call(method, segments)?;
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = http.send_raw(request).await?;
        let status = response.status().as_u16();
        let bytes = response
            .bytes()
            .await
            .map_err(|_| Error::unavailable(format!("{} stopped answering", http.origin)))?;
        Ok((
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        ))
    }

    /// `POST /api/workspaces {name}`.
    pub async fn create_workspace(&self, name: &str) -> Result<RemoteWorkspace> {
        let http = Http::new(self)?;
        let request = http
            .call(Method::POST, &["api", "workspaces"])?
            .json(&serde_json::json!({ "name": name }));
        let response = http.send(request).await?;
        Http::json(response).await.map_err(Error::from)
    }

    /// `GET sync/derived?hash=` of `workspace`; None while the server has nothing final (`pending`).
    pub async fn derived(&self, workspace: &str, hash: &str) -> Result<Option<RemoteDerived>> {
        let http = Http::new(self)?;
        let request = http
            .call(Method::GET, &["api", "w", workspace, "sync", "derived"])?
            .query(&[("hash", hash)]);
        let derived: RemoteDerived = Http::json(http.send(request).await?).await?;
        Ok((derived.status != "pending").then_some(derived))
    }

    /// `GET pages?path=&hash=` of `workspace`: the pages the server drew of a Word or
    /// PowerPoint file with that content.
    pub async fn pages(&self, workspace: &str, path: &str, hash: &str) -> Result<RemotePages> {
        let http = Http::new(self)?;
        // The server answers within its own short wait, or with the file: which is large.
        let request = http
            .request(Method::GET, &["api", "w", workspace, "pages"])?
            .query(&[("path", path), ("hash", hash)])
            .timeout(PART_TIMEOUT);
        let response = http.send(request).await?;
        if response.status() == StatusCode::ACCEPTED {
            let said: serde_json::Value = Http::json(response).await?;
            let what = said["message"].as_str().unwrap_or("Preparing the pages");
            return Ok(RemotePages::Pending(what.to_owned()));
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|_| Error::unavailable("the server stopped sending the pages"))?;
        Ok(RemotePages::Ready(bytes.to_vec()))
    }

    /// `POST media/process` on the server: has it make the text of a file anew.
    pub async fn process_media(&self, workspace: &str, path: &str) -> Result<()> {
        let http = Http::new(self)?;
        let request = http
            .call(Method::POST, &["api", "w", workspace, "media", "process"])?
            .json(&serde_json::json!({ "path": path }));
        http.send(request).await?;
        Ok(())
    }

    /// `PUT speakers?path=` on the server: names the voices of a recording there.
    pub async fn set_speakers(
        &self,
        workspace: &str,
        path: &str,
        names: &BTreeMap<String, String>,
    ) -> Result<()> {
        let http = Http::new(self)?;
        let request = http
            .call(Method::PUT, &["api", "w", workspace, "speakers"])?
            .query(&[("path", path)])
            .json(&serde_json::json!({ "names": names }));
        http.send(request).await?;
        Ok(())
    }

    /// `POST spelling?path=` on the server: corrects a transcript there.
    pub async fn correct_transcript(
        &self,
        workspace: &str,
        path: &str,
        replace: &[crate::spelling::Correction],
        dismiss: &[String],
        remember: bool,
    ) -> Result<()> {
        let http = Http::new(self)?;
        let request = http
            .call(Method::POST, &["api", "w", workspace, "spelling"])?
            .query(&[("path", path)])
            .json(&serde_json::json!({
                "replace": replace,
                "dismiss": dismiss,
                "remember": remember,
            }));
        http.send(request).await?;
        Ok(())
    }

    /// `POST minutes {path}` on the server.
    pub async fn request_minutes(&self, workspace: &str, path: &str) -> Result<()> {
        let http = Http::new(self)?;
        let request = http
            .call(Method::POST, &["api", "w", workspace, "minutes"])?
            .json(&serde_json::json!({ "path": path }));
        http.send(request).await?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteWorkspace {
    pub id: String,
    pub name: String,
}

/// Where the link stands, as the session reports it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncState {
    Idle,
    Syncing,
    Offline,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SyncStatus {
    pub state: SyncState,
    /// What it is doing, or why it cannot.
    pub message: String,
    /// Unix milliseconds of the last pass that finished.
    pub last_sync: Option<i64>,
    /// Files still to send or fetch.
    pub pending: usize,
    /// Conflict copies written since the link was made, newest first.
    pub conflicts: Vec<String>,
}

/// What a server answered about the pages of a document.
pub enum RemotePages {
    /// The PDF.
    Ready(Vec<u8>),
    /// Still being made there: what it is doing.
    Pending(String),
}

/// The stored text of a file's content, as the server answers it.
#[derive(Debug, Clone, Deserialize)]
pub struct RemoteDerived {
    /// `done`, `failed`, `none` (the server will not produce text for it) or `pending`.
    pub status: String,
    pub text: Option<String>,
    pub model: Option<String>,
    pub error: Option<String>,
    pub processed_at: Option<i64>,
    /// The text with its speaker placeholders, and what they stand for.
    #[serde(default)]
    pub template: Option<String>,
    #[serde(default)]
    pub speakers: Vec<crate::diarize::SpeakerInfo>,
    #[serde(default)]
    pub names: BTreeMap<String, String>,
    /// Spellings of the transcript left for a person to check.
    #[serde(default)]
    pub suggestions: Vec<crate::spelling::Suggestion>,
}

impl Failed {
    fn status(&self) -> Option<StatusCode> {
        match self {
            Failed::Status { status, .. } => Some(*status),
            _ => None,
        }
    }
}

/// Runs blocking work off the async runtime and returns its error as a [`Failed`].
async fn blocking<T, F>(work: F) -> Result<T, Failed>
where
    F: FnOnce() -> Result<T> + Send + 'static,
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result.map_err(Failed::from),
        Err(e) => Err(Failed::Other(Error::internal(e.to_string()))),
    }
}

/// What the link agreed on at its last sync, and the conflict copies it made.
/// It belongs to the workspace on the server (`remote`), whose id the server made; `server` is
/// the address it was last reached at.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Base {
    server: String,
    remote: String,
    /// Path to the hash both sides had at the last sync.
    files: BTreeMap<String, String>,
    /// Conflict copies written since the link was made, newest first.
    conflicts: Vec<String>,
}

impl Base {
    /// The base of the link to `remote`. A server that moved to another address keeps it:
    /// without it every file changed on one side since the last sync would be taken for a
    /// conflict, and every file deleted on one side would come back.
    fn load(path: &Path, server: &str, remote: &str) -> Base {
        let saved = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Base>(&bytes).ok());
        match saved {
            Some(base) if base.remote == remote => Base {
                server: server.to_string(),
                ..base
            },
            _ => Base {
                server: server.to_string(),
                remote: remote.to_string(),
                ..Base::default()
            },
        }
    }

    fn set(&mut self, path: &str, hash: Option<String>) {
        match hash {
            Some(hash) => self.files.insert(path.to_string(), hash),
            None => self.files.remove(path),
        };
    }

    /// Written through a temporary file, so a crash leaves the previous base or the new one.
    fn save(&self, path: &Path) -> Result<()> {
        let bytes = serde_json::to_vec(self).map_err(|e| Error::internal(e.to_string()))?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

/// The status, and the callback that tells the session when it changed.
struct Shared {
    status: Mutex<SyncStatus>,
    status_changed: Arc<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn update(&self, change: impl FnOnce(&mut SyncStatus)) {
        let differs = {
            let mut status = self.status.lock().unwrap_or_else(PoisonError::into_inner);
            let before = status.clone();
            change(&mut status);
            *status != before
        };
        if differs {
            (self.status_changed)();
        }
    }
}

/// Everything one pass needs. A link has one.
struct Engine {
    workspace: Workspace,
    cache: Arc<HashCache>,
    http: Http,
    remote: String,
    /// The server's name, as conflict copies carry it.
    server_name: String,
    base_path: PathBuf,
    shared: Arc<Shared>,
    applied: Applied,
    journal: Arc<Journal>,
}

/// How a pass ended.
enum PassEnd {
    /// Every path was looked at. `pending` paths wait for the next pass; `failure` is the
    /// first unexpected error of a file.
    Done {
        pending: usize,
        failure: Option<String>,
    },
    /// The server did not answer.
    Offline(String),
    /// The link cannot work until someone fixes it: the token, the workspace, the address.
    Error(String),
}

/// What one planned action came to.
enum Step {
    Applied,
    /// The file changed meanwhile or the server did; the next pass decides again.
    Skipped,
}

/// How a failed file action affects the pass.
enum Verdict {
    End(PassEnd),
    Skip,
    Fail(String),
}

/// A path this side changed, held with the intent that says who changed it until a scan
/// records the change.
struct Touched {
    path: String,
    _intent: Intent,
}

struct Planned {
    path: String,
    action: Action,
    local: Option<String>,
    remote: Option<String>,
    /// The author of the server's version of the file, for a download.
    by: Option<Actor>,
}

async fn sleep_until_opt(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

impl Engine {
    fn link_end(&self, f: Failed) -> PassEnd {
        match f.status() {
            Some(StatusCode::UNAUTHORIZED) => PassEnd::Error(
                "the server refused the token: update the token of this connection".to_string(),
            ),
            Some(StatusCode::FORBIDDEN) => PassEnd::Error(format!(
                "this token may not sync this workspace on {}: use an admin or device token",
                self.server_name
            )),
            Some(StatusCode::NOT_FOUND) => PassEnd::Error(format!(
                "the workspace is no longer on {}: link it again",
                self.server_name
            )),
            _ => match f {
                Failed::Unreachable(message) => PassEnd::Offline(message),
                other => PassEnd::Error(Error::from(other).to_string()),
            },
        }
    }

    /// The effect of a failed file action on the pass.
    fn verdict(&self, f: Failed) -> Verdict {
        match f.status() {
            Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) => {
                Verdict::End(self.link_end(f))
            }
            // Gone on the server, or changed by someone while we worked on it.
            Some(StatusCode::CONFLICT | StatusCode::NOT_FOUND) => Verdict::Skip,
            Some(_) => Verdict::Fail(Error::from(f).to_string()),
            None if matches!(f, Failed::Unreachable(_)) => Verdict::End(self.link_end(f)),
            None if matches!(f, Failed::Other(Error::Conflict(_) | Error::NotFound(_))) => {
                Verdict::Skip
            }
            None => Verdict::Fail(Error::from(f).to_string()),
        }
    }

    async fn pass(&self, base: &mut Base, touched: &mut Vec<Touched>) -> PassEnd {
        self.shared.update(|s| {
            s.state = SyncState::Syncing;
            s.message = "Comparing with the server".to_string();
        });
        let local = match blocking({
            let (ws, cache) = (self.workspace.clone(), self.cache.clone());
            move || manifest(&ws, &cache)
        })
        .await
        {
            Ok(files) => files,
            Err(f) => return PassEnd::Error(Error::from(f).to_string()),
        };
        let remote = match self.http.manifest(&self.remote).await {
            Ok(files) => files,
            Err(f) => return self.link_end(f),
        };
        let local: BTreeMap<String, String> = local.into_iter().map(|f| (f.path, f.hash)).collect();
        let mut remote_by: HashMap<String, Actor> = HashMap::new();
        let remote: BTreeMap<String, String> = remote
            .into_iter()
            .map(|f| {
                if let Some(by) = f.by {
                    remote_by.insert(f.path.clone(), by);
                }
                (f.path, f.hash)
            })
            .collect();

        let mut agreed = Vec::new();
        let mut plan = Vec::new();
        let all: BTreeSet<&str> = local
            .keys()
            .chain(remote.keys())
            .chain(base.files.keys())
            .map(String::as_str)
            .collect();
        for path in all {
            let l = local.get(path).map(String::as_str);
            let r = remote.get(path).map(String::as_str);
            match decide(l, r, base.files.get(path).map(String::as_str)) {
                // Both sides agree: only the remembered hash can need a change.
                Action::Keep => agreed.push((path.to_string(), l.map(str::to_string))),
                action => plan.push(Planned {
                    path: path.to_string(),
                    action,
                    local: l.map(str::to_string),
                    remote: r.map(str::to_string),
                    by: remote_by.get(path).cloned(),
                }),
            }
        }
        let mut agreed_changed = false;
        for (path, hash) in agreed {
            if base.files.get(&path) != hash.as_ref() {
                base.set(&path, hash);
                agreed_changed = true;
            }
        }
        if agreed_changed {
            if let Err(e) = base.save(&self.base_path) {
                return PassEnd::Error(e.to_string());
            }
        }

        let total = plan.len();
        let mut pending = 0;
        let mut failure: Option<String> = None;
        for (done, planned) in plan.into_iter().enumerate() {
            self.shared.update(|s| {
                s.pending = total - done;
                s.message = format!("Syncing {} of {total}", done + 1);
            });
            match self.apply(&planned, base, touched).await {
                Ok(Step::Applied) => {}
                Ok(Step::Skipped) => pending += 1,
                Err(f) => match self.verdict(f) {
                    Verdict::End(end) => return end,
                    Verdict::Skip => pending += 1,
                    Verdict::Fail(message) => {
                        pending += 1;
                        failure.get_or_insert(format!("{}: {message}", planned.path));
                    }
                },
            }
        }
        PassEnd::Done { pending, failure }
    }

    /// Carries out one planned action, saving the base after each one it changes.
    async fn apply(
        &self,
        planned: &Planned,
        base: &mut Base,
        touched: &mut Vec<Touched>,
    ) -> Result<Step, Failed> {
        let path = planned.path.as_str();
        let local = planned.local.as_deref();
        let remote = planned.remote.as_deref();
        match planned.action {
            // Never planned: `pass` settles these before the plan.
            Action::Keep => Ok(Step::Applied),
            Action::Upload => {
                let stored = self.send_local(path, remote.unwrap_or("")).await?;
                base.set(path, Some(stored));
                base.save(&self.base_path)?;
                Ok(Step::Applied)
            }
            Action::Download => {
                let Some(theirs) = remote else {
                    return Ok(Step::Skipped);
                };
                let tmp = self.fetch(path, theirs).await?;
                touched.push(Touched {
                    path: path.to_string(),
                    _intent: self.journal.intend(path, Hint::by(planned.by.clone())),
                });
                self.install_local(path, local.unwrap_or(""), &tmp, theirs)
                    .await?;
                base.set(path, Some(theirs.to_string()));
                base.save(&self.base_path)?;
                Ok(Step::Applied)
            }
            Action::DeleteLocal => {
                let by = self.http.latest_author(&self.remote, path).await;
                touched.push(Touched {
                    path: path.to_string(),
                    _intent: self.journal.intend(path, Hint::by(by)),
                });
                let (ws, cache) = (self.workspace.clone(), self.cache.clone());
                let (p, expected) = (path.to_string(), local.unwrap_or("").to_string());
                blocking(move || remove_file(&ws, &cache, &p, &expected)).await?;
                base.set(path, None);
                base.save(&self.base_path)?;
                Ok(Step::Applied)
            }
            Action::DeleteRemote => {
                let Some(theirs) = remote else {
                    return Ok(Step::Skipped);
                };
                let (ws, cache, p) = (self.workspace.clone(), self.cache.clone(), path.to_string());
                // Recreated locally since the pass looked: that is a new change, not a delete.
                if blocking(move || current_hash(&ws, &cache, &p))
                    .await?
                    .is_some()
                {
                    return Ok(Step::Skipped);
                }
                self.http.delete(&self.remote, path, theirs).await?;
                base.set(path, None);
                base.save(&self.base_path)?;
                Ok(Step::Applied)
            }
            Action::Conflict => {
                let Some(theirs) = remote else {
                    return Ok(Step::Skipped);
                };
                // Keep the server's version next to ours first: nothing is lost if the
                // upload below does not happen.
                let tmp = self.fetch(path, theirs).await?;
                let copy = self.conflict_copy(path);
                touched.push(Touched {
                    path: copy.clone(),
                    _intent: self.journal.intend(&copy, Hint::by(planned.by.clone())),
                });
                self.install_local(&copy, "", &tmp, theirs).await?;
                base.conflicts.insert(0, copy.clone());
                base.conflicts.truncate(CONFLICTS_KEPT);
                base.save(&self.base_path)?;

                let stored = self.send_local(path, theirs).await?;
                base.set(path, Some(stored));
                base.save(&self.base_path)?;
                // The server's version goes up under its copy name; a copy not yet
                // recorded in the base is a new local file, so a failure here leaves it
                // for the next pass.
                let copy_stored = self.send_local(&copy, "").await?;
                base.set(&copy, Some(copy_stored));
                base.save(&self.base_path)?;
                Ok(Step::Applied)
            }
        }
    }

    /// `path`'s local content, sent to the server if the server holds `base` there.
    /// Answers the hash the server stored.
    async fn send_local(&self, path: &str, base: &str) -> Result<String, Failed> {
        let abs = self.workspace.abs(path)?;
        let file = tokio::fs::File::open(&abs)
            .await
            .map_err(|e| local_error(path, e))?;
        self.http.upload(&self.remote, path, base, file).await
    }

    /// `path`'s content on the server, streamed to a file in the workspace's temporary
    /// folder. Fails when the content is not `expected`.
    async fn fetch(&self, path: &str, expected: &str) -> Result<PathBuf, Failed> {
        let tmp = self.workspace.temp_path()?;
        let outcome = self.stream_to(path, expected, &tmp).await;
        if outcome.is_err() {
            let _ = tokio::fs::remove_file(&tmp).await;
        }
        outcome.map(|()| tmp)
    }

    async fn stream_to(&self, path: &str, expected: &str, tmp: &Path) -> Result<(), Failed> {
        let mut response = self.http.download(&self.remote, path).await?;
        let mut file = tokio::fs::File::create(tmp).await?;
        let mut hasher = sha2::Sha256::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| {
            Failed::Unreachable(format!("the connection to {} broke", self.http.origin))
        })? {
            let bytes: &[u8] = &chunk;
            hasher.update(bytes);
            file.write_all(bytes).await?;
        }
        file.flush().await?;
        if crate::hex(&hasher.finalize()) != expected {
            return Err(Failed::Other(changed_meanwhile(path)));
        }
        Ok(())
    }

    /// Moves the downloaded `tmp` into place at `path`, if `path` still holds `base`.
    async fn install_local(
        &self,
        path: &str,
        base: &str,
        tmp: &Path,
        hash: &str,
    ) -> Result<(), Failed> {
        let (ws, cache) = (self.workspace.clone(), self.cache.clone());
        let (p, b, h, t) = (
            path.to_string(),
            base.to_string(),
            hash.to_string(),
            tmp.to_path_buf(),
        );
        let outcome = blocking(move || install(&ws, &cache, &p, &b, &t, &h)).await;
        if outcome.is_err() {
            let _ = tokio::fs::remove_file(tmp).await;
        }
        outcome.map(|_| ())
    }

    /// A free name next to `path` for this side's copy of a file both sides changed.
    fn conflict_copy(&self, path: &str) -> String {
        let when = chrono::Local::now().format("%Y-%m-%d %H%M%S").to_string();
        let dir = paths::parent(path);
        let name = conflict_name(paths::name(path), &self.server_name, &when);
        paths::join(dir, &self.workspace.unique_name(dir, &name))
    }
}

fn local_error(path: &str, e: io::Error) -> Failed {
    match e.kind() {
        io::ErrorKind::NotFound => {
            Failed::Other(Error::not_found(format!("{path} was removed meanwhile")))
        }
        _ => Failed::Other(Error::Io(e)),
    }
}

/// Follows the server's event stream until it ends. Reports `tree` and `file` events as
/// changes to look at. True when the stream had connected.
async fn follow_events(http: &Http, remote: &str, wake: &Notify) -> bool {
    let Ok(request) = http.request(Method::GET, &["api", "w", remote, "events"]) else {
        return false;
    };
    let Ok(mut response) = http.send(request).await else {
        return false;
    };
    // Changes made while we were not listening are found by a pass.
    wake.notify_one();
    let mut buffered: Vec<u8> = Vec::new();
    let mut event = String::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        buffered.extend_from_slice(&chunk);
        while let Some(end) = buffered.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buffered.drain(..=end).collect();
            let text = String::from_utf8_lossy(&line);
            let text = text.trim_end();
            if text.is_empty() {
                if matches!(event.as_str(), "tree" | "file") {
                    wake.notify_one();
                }
                event.clear();
            } else if let Some(name) = text.strip_prefix("event:") {
                event = name.trim().to_string();
            }
        }
    }
    true
}

/// Keeps one event stream open, reconnecting with backoff for as long as the link lives.
async fn listen_events(http: Http, remote: String, wake: Arc<Notify>) {
    let mut backoff = RETRY_MIN;
    loop {
        backoff = if follow_events(&http, &remote, &wake).await {
            RETRY_MIN
        } else {
            (backoff * 2).min(RETRY_MAX)
        };
        tokio::time::sleep(backoff).await;
    }
}

/// The trigger loop: starts a pass at once, after local changes once they have settled,
/// after a retry when the last pass could not finish, when asked, and every few minutes.
async fn run(
    engine: Engine,
    mut base: Base,
    mut changed: broadcast::Receiver<()>,
    wake: Arc<Notify>,
) {
    let mut changes_open = true;
    // First and last local change since the last pass started.
    let mut dirty: Option<(Instant, Instant)> = None;
    let mut retry_at: Option<Instant> = None;
    let mut backoff = RETRY_MIN;
    let mut due = true;
    let mut periodic = tokio::time::interval_at(Instant::now() + PERIOD, PERIOD);
    loop {
        let quiet_at = dirty.map(|(first, last)| (last + QUIET).min(first + QUIET_MAX));
        if !due {
            let now = Instant::now();
            due = quiet_at.is_some_and(|at| at <= now) || retry_at.is_some_and(|at| at <= now);
        }
        if due {
            due = false;
            dirty = None;
            let mut touched = Vec::new();
            let end = engine.pass(&mut base, &mut touched).await;
            if !touched.is_empty() {
                let paths = touched.iter().map(|t| t.path.clone()).collect();
                (engine.applied)(paths).await;
            }
            drop(touched);
            let conflicts = base.conflicts.clone();
            let wait = |backoff: &mut Duration| {
                let delay = *backoff;
                *backoff = (*backoff * 2).min(RETRY_MAX);
                (delay, Instant::now() + delay)
            };
            retry_at = match end {
                PassEnd::Done {
                    pending: 0,
                    failure: None,
                } => {
                    backoff = RETRY_MIN;
                    engine.shared.update(|s| {
                        s.state = SyncState::Idle;
                        s.message = "Up to date".to_string();
                        s.pending = 0;
                        s.last_sync = Some(now_ms());
                        s.conflicts = conflicts;
                    });
                    None
                }
                PassEnd::Done { pending, failure } => {
                    let (state, message) = match failure {
                        Some(message) => (SyncState::Error, message),
                        None => (
                            SyncState::Idle,
                            format!("{pending} files wait for the server"),
                        ),
                    };
                    engine.shared.update(|s| {
                        s.state = state;
                        s.message = message;
                        s.pending = pending;
                        s.last_sync = Some(now_ms());
                        s.conflicts = conflicts;
                    });
                    Some(wait(&mut backoff).1)
                }
                PassEnd::Offline(message) => {
                    let (delay, at) = wait(&mut backoff);
                    engine.shared.update(|s| {
                        s.state = SyncState::Offline;
                        s.message = format!("{message}; retrying in {} s", delay.as_secs());
                        s.conflicts = conflicts;
                    });
                    Some(at)
                }
                PassEnd::Error(message) => {
                    let (delay, at) = wait(&mut backoff);
                    engine.shared.update(|s| {
                        s.state = SyncState::Error;
                        s.message = format!("{message}; retrying in {} s", delay.as_secs());
                        s.conflicts = conflicts;
                    });
                    Some(at)
                }
            };
            continue;
        }

        let next = [quiet_at, retry_at].into_iter().flatten().min();
        tokio::select! {
            received = changed.recv(), if changes_open => match received {
                Ok(()) | Err(broadcast::error::RecvError::Lagged(_)) => {
                    let now = Instant::now();
                    dirty = Some(match dirty {
                        Some((first, _)) => (first, now),
                        None => (now, now),
                    });
                }
                Err(broadcast::error::RecvError::Closed) => changes_open = false,
            },
            () = wake.notified() => due = true,
            _ = periodic.tick() => due = true,
            () = sleep_until_opt(next) => {}
        }
    }
}

/// A running link. Dropping it or calling `stop` ends the background tasks.
pub struct RemoteSync {
    shared: Arc<Shared>,
    wake: Arc<Notify>,
    tasks: Vec<JoinHandle<()>>,
}

impl RemoteSync {
    /// Starts the link; must be called inside the Tokio runtime.
    ///
    /// `changed` fires (any value) whenever local files changed; `journal` records who changed
    /// what; `applied` is awaited with the paths this engine wrote or removed locally.
    /// `status_changed` whenever `status()` would answer differently. Callbacks must not block.
    pub(crate) fn start(
        workspace: Workspace,
        server: Server,
        remote_workspace: String,
        changed: broadcast::Receiver<()>,
        journal: Arc<Journal>,
        applied: Applied,
        status_changed: Arc<dyn Fn() + Send + Sync>,
    ) -> RemoteSync {
        let shared = Arc::new(Shared {
            status: Mutex::new(SyncStatus {
                state: SyncState::Syncing,
                message: "Starting".to_string(),
                last_sync: None,
                pending: 0,
                conflicts: Vec::new(),
            }),
            status_changed,
        });
        let wake = Arc::new(Notify::new());
        let http = match Http::new(&server) {
            Ok(http) => http,
            Err(e) => {
                shared.update(|s| {
                    s.state = SyncState::Error;
                    s.message = e.to_string();
                });
                return RemoteSync {
                    shared,
                    wake,
                    tasks: Vec::new(),
                };
            }
        };
        let base_path = workspace.data_dir().join(SYNC_FILE);
        let key = server.url.trim().trim_end_matches('/');
        let base = Base::load(&base_path, key, &remote_workspace);
        shared.update(|s| s.conflicts = base.conflicts.clone());
        let cache = Arc::new(HashCache::new(&workspace.data_dir()));
        let engine = Engine {
            workspace,
            cache,
            http: http.clone(),
            remote: remote_workspace.clone(),
            server_name: server.name,
            base_path,
            shared: shared.clone(),
            applied,
            journal,
        };
        let pass_task = tokio::spawn(run(engine, base, changed, wake.clone()));
        let events = tokio::spawn(listen_events(http, remote_workspace, wake.clone()));
        RemoteSync {
            shared,
            wake,
            tasks: vec![pass_task, events],
        }
    }

    pub fn status(&self) -> SyncStatus {
        self.shared
            .status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Asks for a pass as soon as the running one (if any) ends.
    pub fn sync_now(&self) {
        self.wake.notify_one();
    }

    /// Ends the link. A pass cut short leaves nothing half done: its files are either
    /// installed or not, and the base is only saved after each finished action.
    pub async fn stop(mut self) {
        for task in self.tasks.drain(..) {
            task.abort();
            let _ = task.await;
        }
    }
}

impl Drop for RemoteSync {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> (tempfile::TempDir, Workspace, HashCache) {
        let dir = tempfile::tempdir().expect("temp dir");
        let ws = Workspace::open(dir.path()).expect("workspace");
        let cache = HashCache::new(&ws.data_dir());
        (dir, ws, cache)
    }

    /// A file in the workspace's temporary folder, as the server stages an upload.
    fn staged(ws: &Workspace, bytes: &[u8]) -> PathBuf {
        let tmp = ws.temp_path().expect("temp path");
        std::fs::write(&tmp, bytes).expect("stage");
        tmp
    }

    #[test]
    fn a_server_that_moved_keeps_the_base_and_another_workspace_starts_anew() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(SYNC_FILE);
        let mut base = Base::load(&path, "https://old.example", "workspace-1");
        base.set("Note.md", Some("abc".into()));
        base.conflicts.push("Note (conflict).md".into());
        base.save(&path).expect("saved");

        let moved = Base::load(&path, "https://new.example", "workspace-1");
        assert_eq!(moved.server, "https://new.example");
        assert_eq!(moved.files.get("Note.md").map(String::as_str), Some("abc"));
        assert_eq!(moved.conflicts, ["Note (conflict).md"]);

        let other = Base::load(&path, "https://new.example", "workspace-2");
        assert!(other.files.is_empty() && other.conflicts.is_empty());
        assert_eq!(other.remote, "workspace-2");
    }

    #[test]
    fn decide_covers_every_row() {
        use super::Action::*;
        // Unchanged on both sides.
        assert_eq!(decide(Some("a"), Some("a"), Some("a")), Keep);
        assert_eq!(decide(None, None, None), Keep);
        // Changed on one side only.
        assert_eq!(decide(Some("b"), Some("a"), Some("a")), Upload);
        assert_eq!(decide(Some("a"), Some("b"), Some("a")), Download);
        // Changed on both sides to the same content.
        assert_eq!(decide(Some("b"), Some("b"), Some("a")), Keep);
        // Changed on both sides to different content.
        assert_eq!(decide(Some("b"), Some("c"), Some("a")), Conflict);
        // Deleted on one side, unchanged on the other.
        assert_eq!(decide(None, Some("a"), Some("a")), DeleteRemote);
        assert_eq!(decide(Some("a"), None, Some("a")), DeleteLocal);
        // Deleted on one side, changed on the other: the change wins.
        assert_eq!(decide(None, Some("c"), Some("a")), Download);
        assert_eq!(decide(Some("c"), None, Some("a")), Upload);
        // Deleted on both sides.
        assert_eq!(decide(None, None, Some("a")), Keep);
        // New on one side.
        assert_eq!(decide(Some("a"), None, None), Upload);
        assert_eq!(decide(None, Some("a"), None), Download);
        // New on both sides, first link: identical files do not conflict, differing ones do.
        assert_eq!(decide(Some("a"), Some("a"), None), Keep);
        assert_eq!(decide(Some("a"), Some("b"), None), Conflict);
    }

    #[test]
    fn conflict_copy_name_keeps_the_extension() {
        let when = "2026-12-05 101112";
        assert_eq!(
            conflict_name("Notes.md", "Office", when),
            "Notes (conflict Office 2026-12-05 101112).md"
        );
        assert_eq!(
            conflict_name("README", "Office", when),
            "README (conflict Office 2026-12-05 101112)"
        );
        assert_eq!(
            conflict_name("draft.v2.md", "Office", when),
            "draft.v2 (conflict Office 2026-12-05 101112).md"
        );
    }

    #[test]
    fn conflict_copy_name_has_no_path_separators() {
        assert_eq!(
            conflict_name("x.md", "team/office", "t"),
            "x (conflict team-office t).md"
        );
    }

    #[test]
    fn store_file_creates_a_missing_file_with_its_parents() {
        let (_dir, ws, cache) = workspace();
        let tmp = staged(&ws, b"hello");
        let state = store_file(&ws, &cache, "docs/a.md", "", &tmp).expect("stored");
        assert_eq!(state.path, "docs/a.md");
        assert_eq!(state.size, 5);
        assert_eq!(state.hash, crate::sha256_hex(b"hello"));
        assert_eq!(ws.read_text("docs/a.md").expect("read"), "hello");
        assert!(!tmp.exists());
    }

    #[test]
    fn store_file_refuses_a_file_the_sender_does_not_know() {
        let (_dir, ws, cache) = workspace();
        ws.write_text("a.md", "local").expect("write");
        let tmp = staged(&ws, b"remote");
        let err = store_file(&ws, &cache, "a.md", "", &tmp).expect_err("refused");
        assert!(matches!(err, Error::Conflict(_)));
        assert_eq!(ws.read_text("a.md").expect("read"), "local");
        assert!(!tmp.exists());
    }

    #[test]
    fn store_file_replaces_the_base_content_only() {
        let (_dir, ws, cache) = workspace();
        ws.write_text("a.md", "local").expect("write");

        let tmp = staged(&ws, b"stale");
        let stale = crate::sha256_hex(b"something else");
        assert!(matches!(
            store_file(&ws, &cache, "a.md", &stale, &tmp),
            Err(Error::Conflict(_))
        ));
        assert_eq!(ws.read_text("a.md").expect("read"), "local");

        let tmp = staged(&ws, b"new");
        let base = crate::sha256_hex(b"local");
        let state = store_file(&ws, &cache, "a.md", &base, &tmp).expect("replaced");
        assert_eq!(state.hash, crate::sha256_hex(b"new"));
        assert_eq!(ws.read_text("a.md").expect("read"), "new");
    }

    #[test]
    fn remove_file_trashes_only_the_base_content() {
        let (_dir, ws, cache) = workspace();
        ws.write_text("a.md", "one").expect("write");

        let changed = crate::sha256_hex(b"two");
        assert!(matches!(
            remove_file(&ws, &cache, "a.md", &changed),
            Err(Error::Conflict(_))
        ));
        assert!(ws.exists("a.md"));

        let base = crate::sha256_hex(b"one");
        remove_file(&ws, &cache, "a.md", &base).expect("removed");
        assert!(!ws.exists("a.md"));
        let trashed = std::fs::read_dir(ws.data_dir().join("trash"))
            .expect("trash")
            .count();
        assert_eq!(trashed, 1);

        // A file that is already gone is what the caller wanted.
        remove_file(&ws, &cache, "a.md", &base).expect("already gone");
    }

    #[test]
    fn manifest_lists_visible_files_with_their_hashes() {
        let (_dir, ws, cache) = workspace();
        ws.write_text("a.md", "one").expect("write");
        ws.write_text("sub/b.md", "two").expect("write");
        std::fs::write(ws.root().join(".hidden.md"), "three").expect("hidden");
        let files = manifest(&ws, &cache).expect("manifest");
        let listed: Vec<(&str, &str)> = files
            .iter()
            .map(|f| (f.path.as_str(), f.hash.as_str()))
            .collect();
        let (one, two) = (crate::sha256_hex(b"one"), crate::sha256_hex(b"two"));
        assert_eq!(
            listed,
            vec![("a.md", one.as_str()), ("sub/b.md", two.as_str())]
        );
    }
}
