//! Workspace files in an S3-compatible bucket (`docs/api.md`, "Storage").
//!
//! With local storage the workspace folder is all there is. With S3 storage the bucket holds the
//! same files under `<prefix>/<workspace id>/<path>`, and a pass keeps the two in step: it lists the
//! bucket, hashes the workspace and decides per path from the local hash, the object's ETag and what
//! the previous pass recorded (see [`decide`]). Files are streamed to and from disk, never held whole.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path as FsPath;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use futures_util::StreamExt;
use md5::Md5;
use otake_core::paths;
use otake_core::remote::FileState;
use otake_core::session::{Event, Session};
use otake_core::{now_ms, Error};
use rusty_s3::actions::{ListObjectsV2, S3Action};
use rusty_s3::{Bucket, Credentials, UrlStyle};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Digest;
use tokio::io::AsyncWriteExt;
use tokio::sync::broadcast::error::TryRecvError;

use crate::http::{origin, Admin, ApiError};
use crate::instance::{StorageKind, StorageSection};
use crate::state::{AppState, Mode};

type App = State<Arc<AppState>>;
type Api<T = Json<Value>> = Result<T, ApiError>;

/// The largest file the server takes, in bytes, wherever a file comes in.
pub const MAX_UPLOAD: u64 = 300 * 1024 * 1024;
/// The answer for a file over `MAX_UPLOAD`.
pub const TOO_LARGE: &str = "a file may be up to 300 MB";
/// How long a presigned address works, in seconds.
pub(crate) const URL_SECONDS: u64 = 30 * 60;
/// Changes in a workspace wait this long before their pass, so that a burst of them is one pass.
const QUIET: Duration = Duration::from_secs(3);
/// The bucket is looked at this often even when nothing changed here.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// How often the worker looks at the workspaces.
const TICK: Duration = Duration::from_secs(2);
/// Where a workspace keeps what its last passes recorded, in its `.otake` folder.
const LEDGER: &str = "storage.json";
/// What the settings test writes and reads back.
const CHECK: &[u8] = b"otake storage check";

// ----- the bucket -------------------------------------------------------

/// Metadata of one object from a `HEAD` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stat {
    pub etag: String,
    pub size: u64,
}

/// One object of a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object {
    pub key: String,
    pub etag: String,
    pub size: u64,
    /// Unix milliseconds of its last change.
    pub modified: i64,
}

/// What a download came to: its ETag, its size and the SHA-256 of its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub etag: String,
    pub size: u64,
    pub hash: String,
}

/// A bucket as this server reaches it: it signs requests with rusty-s3 and sends them with reqwest.
/// Presigned addresses are never part of an error message: each one works for a while.
pub struct Store {
    bucket: Bucket,
    credentials: Credentials,
    region: String,
    /// Without slashes at either end; empty for the bucket's root.
    prefix: String,
    http: reqwest::Client,
}

impl Store {
    /// The store the settings name. Fails when a setting cannot work, before any request is sent.
    pub fn new(settings: &StorageSection) -> Result<Store, Error> {
        let endpoint = settings.endpoint.trim();
        let url = endpoint
            .parse::<url::Url>()
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some());
        let url = url.ok_or_else(|| {
            Error::invalid(
                "the endpoint is an address such as https://<account id>.r2.cloudflarestorage.com",
            )
        })?;
        let name = settings.bucket.trim();
        if name.is_empty() {
            return Err(Error::invalid("the bucket name is needed"));
        }
        if settings.access_key.trim().is_empty() || settings.secret_key.is_empty() {
            return Err(Error::invalid(
                "the access key and the secret key of the bucket are needed",
            ));
        }
        let region = match settings.region.trim() {
            "" => "auto",
            region => region,
        };
        let style = if settings.path_style {
            UrlStyle::Path
        } else {
            UrlStyle::VirtualHost
        };
        let bucket = Bucket::new(url, style, name.to_owned(), region.to_owned())
            .map_err(|e| Error::invalid(format!("the bucket is not usable: {e}")))?;
        let prefix = settings.prefix.trim().trim_matches('/');
        if prefix
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
            && !prefix.is_empty()
        {
            return Err(Error::invalid(
                "the prefix is folders such as otake/notes, without empty or dot parts",
            ));
        }
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|e| Error::internal(format!("cannot start the HTTP client: {e}")))?;
        Ok(Store {
            bucket,
            credentials: Credentials::new(
                settings.access_key.trim().to_owned(),
                settings.secret_key.clone(),
            ),
            region: region.to_owned(),
            prefix: prefix.to_owned(),
            http,
        })
    }

    /// The key of a path below the bucket's prefix.
    pub fn key_of(&self, rel: &str) -> String {
        if self.prefix.is_empty() {
            rel.to_owned()
        } else {
            format!("{}/{rel}", self.prefix)
        }
    }

    /// A presigned `PUT` for exactly `size` bytes at `key`: the signature covers the length, so
    /// the store refuses any other size.
    pub fn presign_put(&self, key: &str, size: u64) -> String {
        let mut action = self.bucket.put_object(Some(&self.credentials), key);
        action
            .headers_mut()
            .insert("content-length", size.to_string());
        action.sign(Duration::from_secs(URL_SECONDS)).to_string()
    }

    /// Upload a file from disk to `key`, streamed. The ETag the store answers with.
    pub async fn put_file(&self, key: &str, path: &FsPath) -> Result<String, Error> {
        let file = tokio::fs::File::open(path).await?;
        let size = file.metadata().await?.len();
        self.put(key, size, reqwest::Body::from(file)).await
    }

    async fn put(&self, key: &str, size: u64, body: reqwest::Body) -> Result<String, Error> {
        let mut action = self.bucket.put_object(Some(&self.credentials), key);
        action
            .headers_mut()
            .insert("content-length", size.to_string());
        let url = action.sign(Duration::from_secs(URL_SECONDS));
        // Set explicitly: a body read from a file has no length of its own.
        let request = self
            .http
            .put(url.as_str())
            .header(header::CONTENT_LENGTH, size.to_string())
            .body(body);
        let response = check(send(request).await?).await?;
        let etag = etag_of(response.headers());
        if etag.is_empty() {
            return Ok(self
                .head(key)
                .await?
                .map(|stat| stat.etag)
                .unwrap_or_default());
        }
        Ok(etag)
    }

    /// Download `key` into `tmp`, streamed, with its size and hash. `tmp` is removed on failure.
    pub async fn get_to(&self, key: &str, tmp: &FsPath) -> Result<Fetched, Error> {
        let url = self
            .bucket
            .get_object(Some(&self.credentials), key)
            .sign(Duration::from_secs(URL_SECONDS));
        let response = check(send(self.http.get(url.as_str())).await?).await?;
        let etag = etag_of(response.headers());
        let written = async {
            let mut file = tokio::fs::File::create(tmp).await?;
            let mut hasher = sha2::Sha256::new();
            let mut size = 0u64;
            let mut chunks = response.bytes_stream();
            while let Some(chunk) = chunks.next().await {
                let chunk = chunk.map_err(|e| {
                    Error::unavailable(format!("the download was interrupted: {}", e.without_url()))
                })?;
                hasher.update(&chunk);
                size += chunk.len() as u64;
                file.write_all(&chunk).await?;
            }
            file.flush().await?;
            Ok::<_, Error>(Fetched {
                etag,
                size,
                hash: format!("{:x}", hasher.finalize()),
            })
        }
        .await;
        if written.is_err() {
            let _ = tokio::fs::remove_file(tmp).await;
        }
        written
    }

    async fn get_bytes(&self, key: &str) -> Result<Vec<u8>, Error> {
        let url = self
            .bucket
            .get_object(Some(&self.credentials), key)
            .sign(Duration::from_secs(URL_SECONDS));
        let response = check(send(self.http.get(url.as_str())).await?).await?;
        response
            .bytes()
            .await
            .map(|bytes| bytes.to_vec())
            .map_err(|e| {
                Error::unavailable(format!("the download was interrupted: {}", e.without_url()))
            })
    }

    /// The object's ETag and size, `None` when there is no object.
    pub async fn head(&self, key: &str) -> Result<Option<Stat>, Error> {
        let url = self
            .bucket
            .head_object(Some(&self.credentials), key)
            .sign(Duration::from_secs(URL_SECONDS));
        let response = send(self.http.head(url.as_str())).await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let response = check(response).await?;
        Ok(Some(Stat {
            etag: etag_of(response.headers()),
            size: length_of(response.headers()),
        }))
    }

    /// Remove the object at `key`. An object that is not there is not an error.
    pub async fn delete(&self, key: &str) -> Result<(), Error> {
        let url = self
            .bucket
            .delete_object(Some(&self.credentials), key)
            .sign(Duration::from_secs(URL_SECONDS));
        check(send(self.http.delete(url.as_str())).await?)
            .await
            .map(|_| ())
    }

    /// Every object whose key starts with `folder`, all pages of the listing.
    pub async fn list(&self, folder: &str) -> Result<Vec<Object>, Error> {
        let mut objects = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut action = self.bucket.list_objects_v2(Some(&self.credentials));
            action.with_prefix(folder.to_owned());
            if let Some(token) = token.take() {
                action.with_continuation_token(token);
            }
            let url = action.sign(Duration::from_secs(URL_SECONDS));
            let response = check(send(self.http.get(url.as_str())).await?).await?;
            let text = response.text().await.map_err(|e| {
                Error::unavailable(format!("the listing was interrupted: {}", e.without_url()))
            })?;
            let page = ListObjectsV2::parse_response(&text).map_err(|e| {
                Error::unavailable(format!("the bucket's listing is not readable: {e}"))
            })?;
            objects.extend(page.contents.into_iter().map(|item| {
                Object {
                    key: item.key,
                    etag: clean_etag(item.etag.as_deref().unwrap_or_default()),
                    size: item.size.unwrap_or(0),
                    modified: item
                        .last_modified
                        .as_deref()
                        .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok())
                        .map_or(0, |time| time.timestamp_millis()),
                }
            }));
            match page.next_continuation_token {
                Some(next) => token = Some(next),
                None => return Ok(objects),
            }
        }
    }

    /// Write, read back and delete one small object under the prefix. What the settings test does.
    pub async fn check(&self) -> Result<(), Error> {
        let key = self.key_of(&format!(".otake-check-{}", uuid::Uuid::new_v4().simple()));
        let outcome = async {
            self.put(
                &key,
                CHECK.len() as u64,
                reqwest::Body::from(CHECK.to_vec()),
            )
            .await?;
            if self.get_bytes(&key).await? != CHECK {
                return Err(Error::unavailable(
                    "the bucket answered with other bytes than it was given",
                ));
            }
            Ok(())
        }
        .await;
        // The test object goes whatever happened.
        let removed = self.delete(&key).await;
        outcome
            .and(removed)
            .map_err(|e| Error::invalid(e.to_string()))
    }

    /// Set the bucket's CORS rule, so that browsers may PUT to it from `origin`.
    pub async fn set_cors(&self, origin: &str) -> Result<(), Error> {
        let body = cors_xml(origin);
        let md5 = base64::engine::general_purpose::STANDARD.encode(Md5::digest(body.as_bytes()));
        // Signed in the `Authorization` header: stores (R2 among them) take a bucket's settings
        // only that way, not through a presigned address.
        let url = self.bucket.base_url();
        let host = match (url.host_str(), url.port()) {
            (Some(host), Some(port)) => format!("{host}:{port}"),
            (Some(host), None) => host.to_owned(),
            (None, _) => return Err(Error::invalid("the endpoint has no host")),
        };
        let signed = authorization(&Signing {
            method: "PUT",
            path: url.path(),
            query: "cors=",
            host: &host,
            headers: &[("content-md5", md5.as_str())],
            body: body.as_bytes(),
            key: self.credentials.key(),
            secret: self.credentials.secret(),
            region: &self.region,
            now: chrono::Utc::now(),
        });
        let mut target = url.clone();
        target.set_query(Some("cors="));
        let request = self
            .http
            .put(target)
            .header("content-md5", md5)
            .header("x-amz-date", signed.date)
            .header("x-amz-content-sha256", signed.body_hash)
            .header(header::AUTHORIZATION, signed.authorization)
            .body(body);
        check(send(request).await?).await.map(|_| ())
    }
}

async fn send(request: reqwest::RequestBuilder) -> Result<reqwest::Response, Error> {
    request
        .send()
        .await
        .map_err(|e| Error::unavailable(format!("cannot reach the bucket: {}", e.without_url())))
}

/// The response, or the store's own words about why it refused.
async fn check(response: reqwest::Response) -> Result<reqwest::Response, Error> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let body = response.text().await.unwrap_or_default();
    let message = xml_text(&body, "Message")
        .or_else(|| xml_text(&body, "Code"))
        .unwrap_or_else(|| format!("the store answered {status}"));
    Err(Error::unavailable(message))
}

fn etag_of(headers: &reqwest::header::HeaderMap) -> String {
    headers
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .map(clean_etag)
        .unwrap_or_default()
}

fn length_of(headers: &reqwest::header::HeaderMap) -> u64 {
    headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

/// An ETag without the quotes around it.
fn clean_etag(etag: &str) -> String {
    etag.trim().trim_matches('"').to_owned()
}

/// The text of the first `<tag>` in an XML answer, unescaped.
pub(crate) fn xml_text(body: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let start = body.find(&open)? + open.len();
    let end = start + body[start..].find(&format!("</{tag}>"))?;
    Some(
        body[start..end]
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// The CORS rule a bucket needs for browsers to upload to it from `origin`.
/// One request to sign with AWS Signature Version 4 in its headers.
struct Signing<'a> {
    method: &'a str,
    /// The path as it is sent, already percent-encoded.
    path: &'a str,
    /// The query as it is sent: sorted `name=value` pairs.
    query: &'a str,
    host: &'a str,
    /// Headers signed besides `host` and the two `x-amz` ones, lower case, sorted.
    headers: &'a [(&'a str, &'a str)],
    body: &'a [u8],
    key: &'a str,
    secret: &'a str,
    region: &'a str,
    now: chrono::DateTime<chrono::Utc>,
}

struct Signed {
    authorization: String,
    /// The value of `x-amz-date`.
    date: String,
    /// The value of `x-amz-content-sha256`.
    body_hash: String,
}

fn hmac(key: &[u8], text: &str) -> Vec<u8> {
    use hmac::Mac as _;
    // HMAC takes a key of any length, so this cannot fail.
    let Ok(mut mac) = hmac::Hmac::<sha2::Sha256>::new_from_slice(key) else {
        return Vec::new();
    };
    mac.update(text.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn authorization(request: &Signing) -> Signed {
    let date = request.now.format("%Y%m%dT%H%M%SZ").to_string();
    let day = request.now.format("%Y%m%d").to_string();
    let body_hash = otake_core::sha256_hex(request.body);
    let mut headers: Vec<(&str, &str)> = request.headers.to_vec();
    headers.push(("host", request.host));
    headers.push(("x-amz-content-sha256", &body_hash));
    headers.push(("x-amz-date", &date));
    headers.sort_unstable();
    let names = headers
        .iter()
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(";");
    let lines: String = headers
        .iter()
        .map(|(name, value)| format!("{name}:{}\n", value.trim()))
        .collect();
    let canonical = format!(
        "{}\n{}\n{}\n{lines}\n{names}\n{body_hash}",
        request.method, request.path, request.query
    );
    let scope = format!("{day}/{}/s3/aws4_request", request.region);
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{date}\n{scope}\n{}",
        otake_core::sha256_hex(canonical.as_bytes())
    );
    let mut key = hmac(format!("AWS4{}", request.secret).as_bytes(), &day);
    for part in [request.region, "s3", "aws4_request"] {
        key = hmac(&key, part);
    }
    Signed {
        authorization: format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={names}, Signature={}",
            request.key,
            hex(&hmac(&key, &to_sign))
        ),
        date,
        body_hash,
    }
}

fn cors_xml(origin: &str) -> String {
    format!(
        "<CORSConfiguration><CORSRule><AllowedOrigin>{}</AllowedOrigin>\
         <AllowedMethod>PUT</AllowedMethod><AllowedHeader>*</AllowedHeader>\
         <ExposeHeader>ETag</ExposeHeader><MaxAgeSeconds>3600</MaxAgeSeconds>\
         </CORSRule></CORSConfiguration>",
        xml_escape(origin)
    )
}

/// The same rule as the JSON an admin pastes into the bucket's CORS settings.
fn cors_rule(origin: &str) -> String {
    serde_json::to_string_pretty(&json!([{
        "AllowedOrigins": [origin],
        "AllowedMethods": ["PUT"],
        "AllowedHeaders": ["*"],
        "ExposeHeaders": ["ETag"],
        "MaxAgeSeconds": 3600,
    }]))
    .unwrap_or_default()
}

/// Which bucket a ledger belongs to: its endpoint, name and prefix.
/// Where a browser sends a file that goes straight to the bucket: the origin
/// of the presigned addresses. `None` with local storage.
pub fn upload_origin(state: &AppState) -> Option<String> {
    let settings = state.instance().file().storage.clone();
    if settings.kind != StorageKind::S3 {
        return None;
    }
    let endpoint = url::Url::parse(settings.endpoint.trim()).ok()?;
    let host = endpoint.host_str()?;
    let host = if settings.path_style {
        host.to_owned()
    } else {
        format!("{}.{host}", settings.bucket.trim())
    };
    // Only what a header may carry: the address was typed by an admin.
    if !host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '[' | ']' | ':'))
    {
        return None;
    }
    Some(match endpoint.port() {
        Some(port) => format!("{}://{host}:{port}", endpoint.scheme()),
        None => format!("{}://{host}", endpoint.scheme()),
    })
}

fn bucket_of(settings: &StorageSection) -> String {
    format!(
        "{}\n{}\n{}",
        settings.endpoint.trim(),
        settings.bucket.trim(),
        settings.prefix.trim().trim_matches('/')
    )
}

/// The key of a path below the object folder of `key`: `folder` ends with a slash. Hidden
/// entries (so `.otake`), folder markers and anything the workspace could not hold are not files
/// of the workspace and are not synced.
fn rel_of(folder: &str, key: &str) -> Option<String> {
    let rel = key.strip_prefix(folder)?;
    if rel.is_empty() || rel.ends_with('/') || rel.split('/').any(|part| part.starts_with('.')) {
        return None;
    }
    let normal = paths::normalize_entry(rel).ok()?;
    (normal == rel).then_some(normal)
}

// ----- what a pass decides ----------------------------------------------

/// What a pass recorded about a file the last time it touched it: the content then, and the
/// object's ETag then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Seen {
    hash: String,
    etag: String,
}

/// What a pass does with one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Keep,
    /// Send the local file; the object becomes the local content.
    Upload,
    /// Fetch the object into the workspace.
    Download,
    /// The object was deleted: move the local file to the workspace trash.
    Trash,
    /// The local file was deleted: delete the object.
    DeleteRemote,
    /// Gone on both sides: forget what was recorded.
    Forget,
}

/// What a pass does with one path, from the local file (hash and modification time), the object
/// (ETag and modification time) and what the last pass recorded. A change on one side is applied
/// to the other. A change on both sides goes to the newer of the two. A deletion gives way to a
/// change: a file someone edited is kept, not deleted.
fn decide(local: Option<(&str, i64)>, remote: Option<(&str, i64)>, seen: Option<&Seen>) -> Step {
    let local_changed = match (local, seen) {
        (Some((hash, _)), Some(seen)) => hash != seen.hash,
        (Some(_), None) => true,
        (None, _) => false,
    };
    let remote_changed = match (remote, seen) {
        (Some((etag, _)), Some(seen)) => etag != seen.etag,
        (Some(_), None) => true,
        (None, _) => false,
    };
    match (local, remote) {
        (None, None) => Step::Forget,
        (Some(_), None) if seen.is_none() || local_changed => Step::Upload,
        (Some(_), None) => Step::Trash,
        (None, Some(_)) if seen.is_none() || remote_changed => Step::Download,
        (None, Some(_)) => Step::DeleteRemote,
        (Some((_, mtime)), Some((_, modified))) => match (local_changed, remote_changed) {
            (false, false) => Step::Keep,
            (true, false) => Step::Upload,
            (false, true) => Step::Download,
            (true, true) if mtime >= modified => Step::Upload,
            (true, true) => Step::Download,
        },
    }
}

// ----- the ledger ---------------------------------------------------------

/// What the passes of one workspace have recorded, kept in its `.otake` folder.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Ledger {
    /// The bucket the entries were recorded against (see [`bucket_of`]).
    bucket: String,
    /// Per workspace path: what it was when a pass last handled it.
    files: BTreeMap<String, Seen>,
    /// Unix milliseconds of the last pass that finished.
    last_sync: Option<i64>,
}

impl Ledger {
    /// The ledger of `data`, for `bucket`. Entries recorded against another bucket are dropped:
    /// then every path is decided as a first sync. An unreadable file counts as none.
    fn load(data: &FsPath, bucket: &str) -> Ledger {
        let stored: Ledger = std::fs::read(data.join(LEDGER))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        if stored.bucket == bucket {
            return stored;
        }
        Ledger {
            bucket: bucket.to_owned(),
            ..Ledger::default()
        }
    }

    /// Written through a temporary file, so that an interrupted save keeps the previous one.
    fn save(&self, data: &FsPath) -> Result<(), Error> {
        let tmp = data.join(format!("{LEDGER}.tmp"));
        let bytes = serde_json::to_vec(self).map_err(|e| Error::internal(e.to_string()))?;
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, data.join(LEDGER))?;
        Ok(())
    }
}

/// Records what a file was when it landed from the bucket, so that the next pass has nothing to
/// do for it: the content is what the object holds.
pub(crate) fn remember(
    session: &Session,
    settings: &StorageSection,
    path: &str,
    fetched: &Fetched,
) -> Result<(), Error> {
    let data = session.workspace().data_dir();
    let mut ledger = Ledger::load(&data, &bucket_of(settings));
    ledger.files.insert(
        path.to_owned(),
        Seen {
            hash: fetched.hash.clone(),
            etag: fetched.etag.clone(),
        },
    );
    ledger.save(&data)
}

// ----- passes -------------------------------------------------------------

/// What the sync of a workspace is doing, as its status shows it.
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

/// The session a slot follows, and the events it has not read yet.
struct Feed {
    session: Weak<Session>,
    events: tokio::sync::broadcast::Receiver<Event>,
}

#[derive(Default)]
struct Queue {
    /// A pass was asked for.
    requested: bool,
    /// When the workspace last changed and no pass has started since.
    changed: Option<Instant>,
    last_pass: Option<Instant>,
    running: bool,
}

/// The sync state of one workspace.
#[derive(Default)]
pub struct Slot {
    /// Held by a pass, and by a finishing upload while its file lands in the workspace.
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

    /// Note the file changes since the last look.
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
}

/// A std mutex, whose poisoning is not a reason to stop.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The sync state of every workspace that has been open since the server started.
#[derive(Default)]
pub struct Runtime {
    slots: Mutex<HashMap<String, Arc<Slot>>>,
}

impl Runtime {
    /// The slot of the session's workspace, made when it is first asked for.
    fn slot(&self, session: &Arc<Session>) -> Arc<Slot> {
        let slot = lock(&self.slots).entry(session.id()).or_default().clone();
        slot.follow(session);
        slot
    }

    /// Ask for a pass of this workspace as soon as the worker looks next.
    pub fn request(&self, session: &Arc<Session>) {
        lock(&self.slot(session).queue).requested = true;
    }

    /// Wait for the running pass of this workspace, if any, and keep the others out until the
    /// guard is dropped.
    pub async fn hold(&self, session: &Arc<Session>) -> tokio::sync::OwnedMutexGuard<()> {
        let slot = self.slot(session);
        Arc::clone(&slot.run).lock_owned().await
    }

    /// Forget the slots of workspaces that are not open.
    fn forget_except(&self, open: &[Arc<Session>]) {
        let ids: HashSet<String> = open.iter().map(|session| session.id()).collect();
        lock(&self.slots).retain(|id, _| ids.contains(id));
    }

    /// The slot of `session` when a pass of it is due now, marked as running.
    fn due(&self, s3: bool, session: &Arc<Session>) -> Option<Arc<Slot>> {
        let slot = self.slot(session);
        let mut queue = lock(&slot.queue);
        slot.read_changes(&mut queue);
        if !s3 || queue.running {
            return None;
        }
        let now = Instant::now();
        let due = queue.requested
            || queue
                .changed
                .is_some_and(|changed| now.duration_since(changed) >= QUIET)
            || queue
                .last_pass
                .is_none_or(|last| now.duration_since(last) >= EVERY);
        if !due {
            return None;
        }
        queue.running = true;
        queue.requested = false;
        queue.changed = None;
        drop(queue);
        Some(slot)
    }
}

/// Runs for as long as the server does: starts the passes that are due, for every open workspace.
pub async fn worker(state: Arc<AppState>) {
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        state.uploads.sweep(now_ms());
        let open = state.open_sessions().await;
        state.storage.forget_except(&open);
        let s3 = state.instance().file().storage.kind == StorageKind::S3;
        for session in open {
            if let Some(slot) = state.storage.due(s3, &session) {
                tokio::spawn(run(state.clone(), session, slot));
            }
        }
    }
}

/// One pass, and its outcome in the status of the workspace.
async fn run(state: Arc<AppState>, session: Arc<Session>, slot: Arc<Slot>) {
    let _running = Arc::clone(&slot.run).lock_owned().await;
    slot.set_progress("syncing", 0, None);
    session.announce_status();
    match pass(&state, &session, &slot).await {
        Ok(()) => slot.set_progress("idle", 0, None),
        Err(e) => {
            tracing::warn!(
                "the storage sync of {} failed: {e}",
                session.workspace().name()
            );
            slot.set_progress("failed", 0, Some(e.to_string()));
        }
    }
    session.announce_status();
    let mut queue = lock(&slot.queue);
    queue.running = false;
    queue.last_pass = Some(Instant::now());
}

/// Bring the bucket and the workspace in step: list both, decide per path, carry out the
/// decisions in order. The first step that fails ends the pass; what a step finished stays
/// finished, and what it did not is decided again by the next pass.
async fn pass(state: &AppState, session: &Arc<Session>, slot: &Slot) -> Result<(), Error> {
    let settings = state.instance().file().storage.clone();
    if settings.kind != StorageKind::S3 {
        return Ok(());
    }
    let store = Store::new(&settings)?;
    let workspace = session.id();
    let folder = store.key_of(&format!("{workspace}/"));
    let data = session.workspace().data_dir();
    let mut ledger = Ledger::load(&data, &bucket_of(&settings));
    // Objects of upload sessions still open belong to those sessions, not to the sync.
    let reserved = state.uploads.pending_keys(&workspace, now_ms());
    let mut remote: BTreeMap<String, Object> = BTreeMap::new();
    for object in store.list(&folder).await? {
        if reserved.contains(&object.key) {
            continue;
        }
        if let Some(rel) = rel_of(&folder, &object.key) {
            remote.insert(rel, object);
        }
    }
    let local: BTreeMap<String, FileState> = session
        .sync_manifest()
        .await?
        .into_iter()
        .map(|file| (file.path.clone(), file))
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
                    local.get(path).map(|file| (file.hash.as_str(), file.mtime)),
                    remote
                        .get(path)
                        .map(|object| (object.etag.as_str(), object.modified)),
                    ledger.files.get(path),
                );
                (step != Step::Keep).then(|| (path.clone(), step))
            })
            .collect()
    };
    let total = plan.len();
    slot.set_progress("syncing", total, None);
    for (done, (path, step)) in plan.into_iter().enumerate() {
        match step {
            Step::Upload => {
                let file = &local[&path];
                let abs = session.workspace().abs(&path)?;
                let etag = store.put_file(&format!("{folder}{path}"), &abs).await?;
                ledger.files.insert(
                    path.clone(),
                    Seen {
                        hash: file.hash.clone(),
                        etag,
                    },
                );
            }
            Step::Download => {
                let object = &remote[&path];
                let tmp = session.workspace().temp_path()?;
                let fetched = store.get_to(&object.key, &tmp).await?;
                let base = local.get(&path).map_or("", |file| file.hash.as_str());
                match session.sync_store(&path, base, &tmp).await {
                    Ok(_) => {
                        ledger.files.insert(
                            path.clone(),
                            Seen {
                                hash: fetched.hash,
                                etag: fetched.etag,
                            },
                        );
                    }
                    // Changed here meanwhile: the next pass decides with what is there then.
                    Err(Error::Conflict(_)) => {}
                    Err(e) => return Err(e),
                }
            }
            Step::Trash => {
                let base = ledger.files[&path].hash.clone();
                match session.sync_remove(&path, &base).await {
                    Ok(()) => {
                        ledger.files.remove(&path);
                    }
                    // Edited here meanwhile: the next pass keeps it.
                    Err(Error::Conflict(_)) => {}
                    Err(e) => return Err(e),
                }
            }
            Step::DeleteRemote => {
                store.delete(&remote[&path].key).await?;
                ledger.files.remove(&path);
            }
            Step::Forget => {
                ledger.files.remove(&path);
            }
            Step::Keep => {}
        }
        slot.set_progress("syncing", total - done - 1, None);
        ledger.save(&data)?;
    }
    ledger.last_sync = Some(now_ms());
    ledger.save(&data)
}

/// The status of the storage of a workspace, as `GET /api/w/{id}/status` shows it.
pub fn status(state: &AppState, session: &Arc<Session>) -> Value {
    let settings = state.instance().file().storage.clone();
    if settings.kind != StorageKind::S3 {
        return json!({"kind": "local", "state": "idle", "pending": 0, "last_sync": null, "message": null});
    }
    let slot = state.storage.slot(session);
    let progress = lock(&slot.progress).clone();
    let last_sync = Ledger::load(&session.workspace().data_dir(), &bucket_of(&settings)).last_sync;
    json!({
        "kind": "s3",
        "state": progress.state,
        "pending": progress.pending,
        "last_sync": last_sync,
        "message": progress.message,
    })
}

// ----- settings (an admin, server only) -----------------------------------

fn server_only(state: &AppState) -> Result<(), ApiError> {
    match state.mode {
        Mode::Server => Ok(()),
        Mode::Desktop => Err(otake_core::Error::not_found(
            "the app on this machine keeps its files in its workspace folders: storage is for a server",
        )
        .into()),
    }
}

fn settings_json(section: &StorageSection, origin: &str) -> Value {
    json!({
        "kind": section.kind,
        "endpoint": section.endpoint,
        "region": section.region,
        "bucket": section.bucket,
        "prefix": section.prefix,
        "path_style": section.path_style,
        "access_key": section.access_key,
        "secret_set": !section.secret_key.is_empty(),
        "max_upload": MAX_UPLOAD,
        "cors_rule": cors_rule(origin),
    })
}

/// The storage settings as a request names them. A secret that is left out keeps the stored one.
#[derive(Deserialize)]
#[serde(default)]
struct StorageBody {
    kind: StorageKind,
    endpoint: String,
    region: String,
    bucket: String,
    prefix: String,
    path_style: bool,
    access_key: String,
    secret_key: Option<String>,
}

impl Default for StorageBody {
    fn default() -> StorageBody {
        let defaults = StorageSection::default();
        StorageBody {
            kind: defaults.kind,
            endpoint: defaults.endpoint,
            region: defaults.region,
            bucket: defaults.bucket,
            prefix: defaults.prefix,
            path_style: defaults.path_style,
            access_key: defaults.access_key,
            secret_key: None,
        }
    }
}

impl StorageBody {
    fn into_section(self, stored: &StorageSection) -> StorageSection {
        // Local storage keeps the S3 settings it has: switching back to S3 finds them again.
        if self.kind == StorageKind::Local {
            return StorageSection {
                kind: StorageKind::Local,
                ..stored.clone()
            };
        }
        StorageSection {
            kind: self.kind,
            endpoint: self.endpoint.trim().to_owned(),
            region: self.region.trim().to_owned(),
            bucket: self.bucket.trim().to_owned(),
            prefix: self.prefix.trim().trim_matches('/').to_owned(),
            path_style: self.path_style,
            access_key: self.access_key.trim().to_owned(),
            secret_key: self.secret_key.unwrap_or_else(|| stored.secret_key.clone()),
        }
    }
}

async fn settings_get(State(state): App, _: Admin, headers: HeaderMap) -> Api {
    server_only(&state)?;
    let section = state.instance().file().storage.clone();
    Ok(Json(settings_json(&section, &origin(&state, &headers))))
}

async fn settings_put(
    State(state): App,
    _: Admin,
    headers: HeaderMap,
    Json(body): Json<StorageBody>,
) -> Api {
    server_only(&state)?;
    let stored = state.instance().file().storage.clone();
    let next = body.into_section(&stored);
    if next.kind == StorageKind::S3 {
        // Refused, and nothing stored, unless the bucket answers.
        Store::new(&next)?.check().await?;
    }
    {
        let mut instance = state.instance();
        instance.file_mut().storage = next.clone();
        instance.save()?;
    }
    Ok(Json(settings_json(&next, &origin(&state, &headers))))
}

/// The settings a test checks: the stored ones, with what the body names over them. A field the body
/// leaves out, the secret included, is the stored one.
fn tested_section(stored: &StorageSection, body: &Bytes) -> Result<StorageSection, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(stored.clone());
    }
    let given: Value = serde_json::from_slice(body)
        .map_err(|e| ApiError::invalid(format!("invalid JSON body: {e}")))?;
    let mut merged = serde_json::to_value(stored).map_err(|e| Error::internal(e.to_string()))?;
    if let (Some(into), Some(from)) = (merged.as_object_mut(), given.as_object()) {
        for (key, value) in from.iter().filter(|(_, value)| !value.is_null()) {
            into.insert(key.clone(), value.clone());
        }
    }
    let body: StorageBody = serde_json::from_value(merged)
        .map_err(|e| ApiError::invalid(format!("invalid settings: {e}")))?;
    Ok(body.into_section(stored))
}

async fn settings_test(State(state): App, _: Admin, body: Bytes) -> Result<StatusCode, ApiError> {
    server_only(&state)?;
    let stored = state.instance().file().storage.clone();
    let section = tested_section(&stored, &body)?;
    if section.kind != StorageKind::S3 {
        return Err(ApiError::invalid(
            "the storage is local: there is no bucket to test",
        ));
    }
    Store::new(&section)?.check().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn settings_cors(State(state): App, _: Admin, headers: HeaderMap) -> Api {
    server_only(&state)?;
    let section = state.instance().file().storage.clone();
    if section.kind != StorageKind::S3 {
        return Err(ApiError::invalid(
            "the storage is local: set S3 storage first",
        ));
    }
    let outcome = match Store::new(&section) {
        Ok(store) => store.set_cors(&origin(&state, &headers)).await,
        Err(e) => Err(e),
    };
    Ok(Json(match outcome {
        Ok(()) => json!({"applied": true, "message": null}),
        // A key that only reads and writes objects (R2: "Object Read & Write") is refused here.
        Err(e) => json!({"applied": false, "message": format!(
            "The bucket did not take the rule ({e}). The key may not change the bucket's settings: \
        paste the rule into the bucket's CORS settings yourself, or use a key that may administer the bucket."
        )}),
    }))
}

// ----- routes -------------------------------------------------------------

/// Below `/api`, for signed-in callers.
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/storage", get(settings_get).put(settings_put))
        .route("/api/storage/test", post(settings_test))
        .route("/api/storage/cors", post(settings_cors))
}

/// Below `/api/w/{id}`.
pub fn workspace_routes() -> Router<Arc<AppState>> {
    Router::new().route("/storage/sync", post(sync_now))
}

async fn sync_now(State(state): App, Path(id): Path<String>) -> Api<StatusCode> {
    let session = state.session(&id).await?;
    state.storage.request(&session);
    Ok(StatusCode::ACCEPTED)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::Role;
    use crate::uploads::testing::{call, As};
    use axum::http::Method;

    /// The example "GET Bucket Lifecycle" of the AWS Signature Version 4 documentation for S3.
    #[test]
    fn a_request_is_signed_as_the_published_example() {
        use chrono::TimeZone as _;
        let signed = authorization(&Signing {
            method: "GET",
            path: "/",
            query: "lifecycle=",
            host: "examplebucket.s3.amazonaws.com",
            headers: &[],
            body: b"",
            key: "AKIAIOSFODNN7EXAMPLE",
            secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            region: "us-east-1",
            now: chrono::Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap(),
        });
        assert_eq!(signed.date, "20130524T000000Z");
        assert_eq!(
            signed.authorization,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, \
SignedHeaders=host;x-amz-content-sha256;x-amz-date, \
Signature=fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543"
        );
    }

    fn seen(hash: &str, etag: &str) -> Seen {
        Seen {
            hash: hash.into(),
            etag: etag.into(),
        }
    }

    #[test]
    fn a_pass_applies_a_change_on_one_side_and_the_newer_change_when_both_changed() {
        let recorded = seen("h1", "e1");
        // Nothing changed.
        assert_eq!(
            decide(Some(("h1", 5)), Some(("e1", 5)), Some(&recorded)),
            Step::Keep
        );
        // One side changed: that change goes to the other side.
        assert_eq!(
            decide(Some(("h2", 9)), Some(("e1", 5)), Some(&recorded)),
            Step::Upload
        );
        assert_eq!(
            decide(Some(("h1", 5)), Some(("e2", 9)), Some(&recorded)),
            Step::Download
        );
        // Both changed: the newer one wins.
        assert_eq!(
            decide(Some(("h2", 9)), Some(("e2", 5)), Some(&recorded)),
            Step::Upload
        );
        assert_eq!(
            decide(Some(("h2", 5)), Some(("e2", 9)), Some(&recorded)),
            Step::Download
        );
    }

    #[test]
    fn a_deletion_gives_way_to_a_change_on_the_other_side() {
        let recorded = seen("h1", "e1");
        // Gone from the bucket, unchanged here: the local file goes to the trash.
        assert_eq!(decide(Some(("h1", 5)), None, Some(&recorded)), Step::Trash);
        // Gone from the bucket, edited here: the edit is kept and sent again.
        assert_eq!(decide(Some(("h2", 5)), None, Some(&recorded)), Step::Upload);
        // Deleted here, unchanged in the bucket: the object is deleted.
        assert_eq!(
            decide(None, Some(("e1", 5)), Some(&recorded)),
            Step::DeleteRemote
        );
        // Deleted here, changed in the bucket: the change is fetched.
        assert_eq!(
            decide(None, Some(("e2", 5)), Some(&recorded)),
            Step::Download
        );
        // Only in the bucket, or only here, with nothing recorded: first sync.
        assert_eq!(decide(None, Some(("e1", 5)), None), Step::Download);
        assert_eq!(decide(Some(("h1", 5)), None, None), Step::Upload);
        assert_eq!(decide(None, None, Some(&recorded)), Step::Forget);
    }

    #[test]
    fn only_the_workspace_files_of_a_listing_are_synced() {
        let folder = "otake/ws1/";
        assert_eq!(
            rel_of(folder, "otake/ws1/Notes/Plan.md").as_deref(),
            Some("Notes/Plan.md")
        );
        for key in [
            "otake/ws1/.otake/storage.json",
            "otake/ws1/.hidden.md",
            "otake/ws1/Folder/",
            "otake/ws2/Plan.md",
            "otake/ws1/",
        ] {
            assert_eq!(rel_of(folder, key), None, "{key}");
        }
    }

    #[test]
    fn a_store_refuses_settings_it_cannot_use() {
        let good = StorageSection {
            kind: StorageKind::S3,
            endpoint: "https://acct.r2.cloudflarestorage.com".into(),
            bucket: "notes".into(),
            access_key: "key".into(),
            secret_key: "secret".into(),
            ..StorageSection::default()
        };
        assert!(Store::new(&good).is_ok());
        let no_secret = StorageSection {
            secret_key: String::new(),
            ..good.clone()
        };
        assert!(Store::new(&no_secret).is_err());
        let not_a_url = StorageSection {
            endpoint: "acct.example".into(),
            ..good.clone()
        };
        assert!(Store::new(&not_a_url).is_err());
        let escaping = StorageSection {
            prefix: "a/../b".into(),
            ..good
        };
        assert!(Store::new(&escaping).is_err());
    }

    #[tokio::test]
    async fn secrets_stay_on_the_server_and_an_s3_bucket_that_does_not_answer_is_refused() {
        let root = tempfile::tempdir().expect("a folder");
        let (state, notes, _) = crate::state::testing::served(root.path()).await;
        let (_, admin) = state
            .instance()
            .add_token("owner", Role::Admin, None)
            .expect("an admin token");
        let (admin, app) = (As::Token(admin), crate::http::router(state.clone()));
        let shown = call(&app, &admin, Method::GET, "/api/storage", None).await;
        assert_eq!(shown.status, StatusCode::OK);
        assert_eq!(shown.body["kind"], "local");
        assert_eq!(shown.body["region"], "auto");
        assert_eq!(shown.body["path_style"], true);
        assert_eq!(shown.body["secret_set"], false);
        assert_eq!(shown.body["max_upload"], MAX_UPLOAD);

        // A port that nothing listens on: the bucket cannot answer.
        let closed = std::net::TcpListener::bind("127.0.0.1:0")
            .expect("a port")
            .local_addr()
            .expect("an address")
            .port();
        let refused = call(
            &app,
            &admin,
            Method::PUT,
            "/api/storage",
            Some(json!({
                "kind": "s3",
                "endpoint": format!("http://127.0.0.1:{closed}"),
                "bucket": "notes",
                "access_key": "key",
                "secret_key": "a secret that must not be shown",
            })),
        )
        .await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST);
        assert_eq!(refused.body["error"], "invalid");
        let after = call(&app, &admin, Method::GET, "/api/storage", None).await;
        assert_eq!(after.body["kind"], "local");
        assert_eq!(after.body["secret_set"], false);
        assert!(!after
            .body
            .to_string()
            .contains("a secret that must not be shown"));

        // Members do not administer storage: a member is refused, and reads nothing either.
        let joined = {
            let invited = call(
                &app,
                &admin,
                Method::POST,
                &format!("/api/w/{notes}/members/invite"),
                Some(json!({"email": "member@example.com", "role": "editor"})),
            )
            .await;
            let link = invited.body["link"].as_str().unwrap_or_default().to_owned();
            let code = link.rsplit('/').next().unwrap_or_default().to_owned();
            call(
                &app,
                &As::Nobody,
                Method::POST,
                &format!("/api/invite/{code}"),
                Some(json!({"name": "Sari", "password": "a long password"})),
            )
            .await
        };
        let member = As::Cookie(joined.cookie.expect("a session"));
        let refused = call(&app, &member, Method::GET, "/api/storage", None).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN);
    }
}
