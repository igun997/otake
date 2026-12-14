//! The Model Context Protocol server (`docs/api.md`, "MCP"). JSON-RPC 2.0 is written
//! by hand: `POST /mcp` answers with plain JSON (Streamable HTTP without streams), and
//! `otake mcp` speaks newline-delimited JSON-RPC on stdin and stdout.

use std::future::Future;
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use base64::Engine as _;
use otake_core::adapter::SearchMode;
use otake_core::export::Format;
use otake_core::gather::{Gathered, Part};
use otake_core::kind::Kind;
use otake_core::session::{FileMeta, Hit, NoteDoc, Session};
use otake_core::{paths, Error};
use serde::Serialize;
use serde_json::{json, Map, Value};
use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};
use tokio::sync::mpsc;

use crate::http::ApiError;
use crate::instance::Access;
use crate::plugins::tools::Offered;
use crate::state::{AppState, Caller};
use crate::storage::{xml_text, MAX_UPLOAD};
use crate::uploads;

const LATEST: &str = "2025-06-18";
const SUPPORTED: &[&str] = &[LATEST, "2025-03-26", "2024-11-05"];
const PROTOCOL_HEADER: &str = "mcp-protocol-version";
const INSTRUCTIONS: &str = "Otake is a knowledge base of Markdown notes and attachments in workspaces \
on this machine, with links, tags, search by meaning and meeting minutes made from recordings. \
Every tool except list_workspaces and create_workspace takes a `workspace` argument (an id or a name), \
which may be left out while exactly one workspace is registered. To change part of a note use edit_note; \
to add a recording or another file use upload_file (up to 10 MB), or request_upload and finish_upload for a larger one, then process_media to have it transcribed or described. \
A workspace may keep its documents by rules of its own: call rules before you file, name, write or rewrite a document. \
It also says how a document here is written so that the people of the business understand it.";

/// How a document is written here, given with the workspace's rules.
const WRITING: &str = otake_core::writing::RULES;

/// Longest tool result given to the model, in characters.
const MAX_RESULT_CHARS: usize = 60_000;
/// Most replacements one edit_note call makes.
const MAX_EDITS: usize = 50;
/// Room kept inside that limit for a notice that the result was cut.
const NOTICE_ROOM: usize = 400;
/// Shortest part of a text `read` can be asked for, in characters.
const PART_MIN: usize = 1000;
/// A part ends on a line end when one is this near its limit, so that a row of a table is
/// never split between two parts.
const LINE_REACH: usize = 400;

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;

const WORKSPACE: &str =
    "Workspace id or name. May be left out while exactly one workspace is registered.";
const PATH: &str =
    "Path inside the workspace, '/'-separated, e.g. \"Projects/Plan.md\" or \"pics/photo.png\". \
Never absolute, never contains '..'.";

// ----- public interface -------------------------------------------------

/// Name and description of every tool, for `GET /api/mcp`: Otake's own, then those of
/// the plugins that are switched on somewhere.
pub fn tool_summaries(plugins: &[Offered]) -> Vec<Value> {
    let own = tools();
    let listed = own
        .iter()
        .map(|tool| json!({"name": tool.name, "description": tool.description}));
    let added = plugins
        .iter()
        .filter(|offered| !own.iter().any(|tool| tool.name == offered.name))
        .map(|offered| json!({"name": offered.name, "description": offered.tool.description}));
    listed.chain(added).collect()
}

/// Who is on the other end of the protocol.
#[derive(Debug, Clone)]
pub struct Who {
    pub caller: Caller,
    /// The MCP process runs on the user's machine (`otake mcp`), so a tool may
    /// read a file the user names there.
    pub local: bool,
    /// The address this server is reached at: what the address of an upload session starts with.
    pub origin: String,
}

/// One JSON-RPC message in, its response out (`None` for notifications and for
/// responses, which this server never waits for).
pub async fn handle(state: &Arc<AppState>, who: &Who, message: Value) -> Option<Value> {
    // The tools of plugins are tools of this server too: known only when asked for.
    let plugins = match message.get("method").and_then(Value::as_str) {
        Some("tools/list" | "tools/call") => crate::plugins::tools::offered_anywhere(state).await,
        _ => Vec::new(),
    };
    match route(message, who.caller.access, &plugins) {
        Routed::Answer(answer) => answer,
        // Over stdio no request wraps the call: what a tool changes is the caller's doing.
        Routed::Invoke { id, invocation } => Some(result_response(
            id,
            tool_result(
                otake_core::history::acting(who.caller.actor.clone(), run(state, who, invocation))
                    .await,
            ),
        )),
    }
}

/// `POST /mcp`: Streamable HTTP with plain JSON answers.
pub async fn http(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let who = Who {
        caller,
        local: false,
        origin: crate::http::origin(&state, &headers),
    };
    // Checked first: a page on another site must not reach the tools by DNS rebinding.
    if !origin_allowed(&headers) {
        return (
            StatusCode::FORBIDDEN,
            "this origin may not use the MCP endpoint",
        )
            .into_response();
    }
    if !is_json(&headers) {
        return (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "the Content-Type must be application/json",
        )
            .into_response();
    }
    let version = match headers
        .get(PROTOCOL_HEADER)
        .map(|value| value.to_str().unwrap_or(""))
    {
        None => None,
        Some(version) if SUPPORTED.contains(&version) => Some(version),
        Some(version) => {
            return bad_request(error_response(
                Value::Null,
                INVALID_REQUEST,
                &format!("unsupported MCP-Protocol-Version: {version}"),
            ));
        }
    };
    let message: Value = match serde_json::from_slice(&body) {
        Ok(message) => message,
        Err(error) => {
            return bad_request(error_response(
                Value::Null,
                PARSE_ERROR,
                &format!("parse error: {error}"),
            ));
        }
    };
    match message {
        Value::Array(items) => {
            // Batches were removed in 2025-06-18; older clients may still send them.
            if version.is_some_and(|version| version >= LATEST) {
                return bad_request(error_response(
                    Value::Null,
                    INVALID_REQUEST,
                    "JSON-RPC batches are not part of this protocol version",
                ));
            }
            if items.is_empty() {
                return bad_request(error_response(
                    Value::Null,
                    INVALID_REQUEST,
                    "an empty batch is not a request",
                ));
            }
            let mut answers = Vec::with_capacity(items.len());
            for item in items {
                if let Some(answer) = handle(&state, &who, item).await {
                    answers.push(answer);
                }
            }
            if answers.is_empty() {
                StatusCode::ACCEPTED.into_response()
            } else {
                Json(Value::Array(answers)).into_response()
            }
        }
        message => match handle(&state, &who, message).await {
            Some(answer) => Json(answer).into_response(),
            None => StatusCode::ACCEPTED.into_response(),
        },
    }
}

/// `GET` and `DELETE` on `/mcp`: this server opens no streams and keeps no sessions.
pub async fn method_not_allowed() -> Response {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        [(header::ALLOW, "POST")],
        "this endpoint takes POST only",
    )
        .into_response()
}

/// `otake mcp` on this machine: newline-delimited JSON-RPC on stdin and stdout.
pub async fn serve_stdio(state: Arc<AppState>, origin: String) -> Result<(), String> {
    // Whoever starts `otake mcp` on this machine already owns its files.
    let who = Who {
        caller: state.owner(),
        local: true,
        origin,
    };
    run_stdio(move |message| {
        let state = state.clone();
        let who = who.clone();
        async move { handle(&state, &who, message).await }
    })
    .await
}

/// `otake mcp --url … --token …`: the same stdio protocol, each message sent to `<url>/mcp`.
pub async fn bridge_stdio(url: &str, token: &str) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .build()
        .map_err(|error| format!("cannot start the HTTP client: {error}"))?;
    let base = url.trim_end_matches('/').to_string();
    let bridge = Arc::new(Bridge {
        client,
        endpoint: format!("{base}/mcp"),
        base,
        authorization: format!("Bearer {token}"),
        version: Mutex::new(None),
    });
    run_stdio(move |message| {
        let bridge = bridge.clone();
        async move { bridge.forward(message).await }
    })
    .await
}

// ----- HTTP helpers -----------------------------------------------------

fn bad_request(body: Value) -> Response {
    (StatusCode::BAD_REQUEST, Json(body)).into_response()
}

/// A request without `Origin` comes from a program, not a browser page; one with
/// it must name this server's own origin as its `Host` header does.
fn origin_allowed(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let host = headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok());
    let (Ok(origin), Some(host)) = (origin.to_str(), host) else {
        return false;
    };
    ["http", "https"]
        .iter()
        .any(|scheme| origin.eq_ignore_ascii_case(&format!("{scheme}://{host}")))
}

fn is_json(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
}

// ----- stdio ------------------------------------------------------------

/// Reads lines until stdin closes, runs each message on its own task (a slow tool
/// must not hold up a ping) and writes the replies in whatever order they finish.
/// Stdout carries protocol messages only.
async fn run_stdio<F, Fut>(process: F) -> Result<(), String>
where
    F: Fn(Value) -> Fut + Clone + Send + 'static,
    Fut: Future<Output = Option<Value>> + Send + 'static,
{
    let (line_tx, mut line_rx) = mpsc::channel::<String>(64);
    // Blocking reads: the runtime is built without tokio's stdin support.
    let _reader = tokio::task::spawn_blocking(move || {
        for line in std::io::stdin().lock().lines() {
            match line {
                Ok(line) => {
                    if line_tx.blocking_send(line).is_err() {
                        break;
                    }
                }
                Err(error) => {
                    eprintln!("otake mcp: cannot read stdin: {error}");
                    break;
                }
            }
        }
    });

    let (out_tx, mut out_rx) = mpsc::channel::<String>(64);
    let writer = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        let mut out = std::io::stdout().lock();
        while let Some(line) = out_rx.blocking_recv() {
            let mut bytes = line.into_bytes();
            bytes.push(b'\n');
            out.write_all(&bytes)?;
            out.flush()?;
        }
        Ok(())
    });

    while let Some(line) = line_rx.recv().await {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(&line) {
            Ok(message) => {
                let process = process.clone();
                let out_tx = out_tx.clone();
                tokio::spawn(async move {
                    if let Some(reply) = process(message).await {
                        send(&out_tx, &reply).await;
                    }
                });
            }
            Err(error) => {
                let reply =
                    error_response(Value::Null, PARSE_ERROR, &format!("parse error: {error}"));
                send(&out_tx, &reply).await;
            }
        }
    }
    // The writer ends once every task still answering has dropped its sender.
    drop(out_tx);
    match writer.await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(format!("cannot write stdout: {error}")),
        Err(error) => Err(format!("the output task stopped: {error}")),
    }
}

async fn send(tx: &mpsc::Sender<String>, reply: &Value) {
    match serde_json::to_string(reply) {
        Ok(line) => {
            let _ = tx.send(line).await;
        }
        Err(error) => tracing::error!("cannot encode a reply: {error}"),
    }
}

/// Forwards each message to a running Otake and carries its answer back.
struct Bridge {
    client: reqwest::Client,
    /// The server's address, without a trailing slash.
    base: String,
    endpoint: String,
    authorization: String,
    /// The protocol version the server agreed to, sent on every later request.
    version: Mutex<Option<String>>,
}

impl Bridge {
    async fn forward(&self, message: Value) -> Option<Value> {
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        let is_request = message.get("id").is_some() && message.get("method").is_some();
        let initializing = message.get("method").and_then(Value::as_str) == Some("initialize");
        if let Some(upload) = LocalUpload::of(&message) {
            return Some(result_response(id, tool_text(self.upload(upload).await)));
        }
        match (self.post(&message).await, is_request) {
            (Ok(Some(reply)), true) => {
                if initializing {
                    self.remember_version(&reply);
                }
                Some(reply)
            }
            (Ok(_), true) => Some(error_response(
                id,
                INTERNAL_ERROR,
                "the server sent no answer to this request",
            )),
            (Ok(_), false) => None,
            (Err(error), true) => Some(error_response(id, INTERNAL_ERROR, &error)),
            (Err(error), false) => {
                eprintln!("otake mcp: {error}");
                None
            }
        }
    }

    /// `Ok(None)` for an empty success answer (a notification was accepted).
    async fn post(&self, message: &Value) -> Result<Option<Value>, String> {
        let mut request = self
            .client
            .post(&self.endpoint)
            .header("Authorization", self.authorization.as_str())
            .header("Accept", "application/json, text/event-stream")
            .json(message);
        if let Some(version) = self.version() {
            request = request.header("MCP-Protocol-Version", version);
        }
        let response = request
            .send()
            .await
            .map_err(|error| format!("cannot reach {}: {error}", self.endpoint))?;
        let status = response.status();
        let body = response
            .bytes()
            .await
            .map_err(|error| format!("cannot read the answer of {}: {error}", self.endpoint))?;
        // A JSON-RPC error body is forwarded whatever the status says.
        if let Some(reply) = serde_json::from_slice::<Value>(&body)
            .ok()
            .filter(|reply| reply.get("jsonrpc").is_some())
        {
            return Ok(Some(reply));
        }
        if !status.is_success() {
            return Err(format!(
                "{} answered {status}: {}",
                self.endpoint,
                String::from_utf8_lossy(&body).trim()
            ));
        }
        if body.is_empty() {
            return Ok(None);
        }
        Err(format!(
            "{} answered with something that is not JSON-RPC",
            self.endpoint
        ))
    }

    /// `upload_file` with `source_path`: the file is on this machine, so it goes through an upload
    /// session, as any large file does: straight to the bucket when the server has one, else in parts.
    async fn upload(&self, upload: LocalUpload) -> Result<String, String> {
        let listed = self
            .post(&json!({
                "jsonrpc": "2.0",
                "id": "otake-bridge",
                "method": "tools/call",
                "params": {"name": "list_workspaces", "arguments": {}},
            }))
            .await?
            .unwrap_or(Value::Null);
        let workspaces = listed["result"]["structuredContent"]["workspaces"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let id = pick_workspace(&workspaces, upload.workspace.as_deref())?;
        let size = tokio::fs::metadata(&upload.source)
            .await
            .map_err(|error| format!("cannot read {}: {error}", upload.source))?
            .len();
        let offered = self
            .client
            .post(format!("{}/api/w/{id}/uploads", self.base))
            .header("Authorization", self.authorization.as_str())
            .json(&json!({
                "name": paths::name(&upload.path),
                "dir": paths::parent(&upload.path),
                "size": size,
            }))
            .send()
            .await
            .map_err(|error| format!("cannot reach {}: {}", self.base, error.without_url()))?;
        let offer = answered(offered).await?;
        let session = offer["id"].as_str().unwrap_or_default().to_owned();
        let url = offer["url"].as_str().unwrap_or_default().to_owned();
        if offer["mode"] == "direct" {
            self.to_bucket(&url, &upload.source, size).await?;
        } else {
            let chunk = offer["chunk"].as_u64().unwrap_or_default();
            self.in_parts(&url, chunk, &upload.source, size).await?;
        }
        let finished = self
            .client
            .post(format!(
                "{}/api/w/{id}/uploads/{session}/complete",
                self.base
            ))
            .header("Authorization", self.authorization.as_str())
            .send()
            .await
            .map_err(|error| format!("cannot reach {}: {}", self.base, error.without_url()))?;
        let stored = answered(finished).await?;
        Ok(stored_text(
            stored["path"].as_str().unwrap_or(&upload.path),
            stored["size"].as_u64().unwrap_or(0),
        ))
    }

    /// The file straight to the bucket, at the presigned address of its session. The token is not
    /// sent: the bucket has no use for it.
    async fn to_bucket(&self, url: &str, source: &str, size: u64) -> Result<(), String> {
        let file = tokio::fs::File::open(source)
            .await
            .map_err(|error| format!("cannot read {source}: {error}"))?;
        let response = self
            .client
            .put(url)
            .header(reqwest::header::CONTENT_LENGTH, size.to_string())
            .body(reqwest::Body::from(file))
            .send()
            .await
            .map_err(|error| {
                format!(
                    "cannot send the file to the bucket: {}",
                    error.without_url()
                )
            })?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let body = response.text().await.unwrap_or_default();
        Err(format!(
            "the bucket refused the file: {}",
            xml_text(&body, "Message").unwrap_or_else(|| format!("the bucket answered {status}"))
        ))
    }

    /// The file in parts of the size the server gives, each at the offset the server has for it. A
    /// part that does not reach the server is sent again; one the server answers with another offset
    /// goes on from the offset the server gives.
    async fn in_parts(&self, url: &str, chunk: u64, source: &str, size: u64) -> Result<(), String> {
        if chunk == 0 {
            return Err("the server named no part size".to_owned());
        }
        let mut file = tokio::fs::File::open(source)
            .await
            .map_err(|error| format!("cannot read {source}: {error}"))?;
        let mut offset = 0u64;
        let mut lost = 0u32;
        while offset < size {
            let mut part = vec![0u8; chunk.min(size - offset) as usize];
            file.seek(SeekFrom::Start(offset))
                .await
                .map_err(|error| format!("cannot read {source}: {error}"))?;
            file.read_exact(&mut part)
                .await
                .map_err(|error| format!("cannot read {source}: {error}"))?;
            match self.send_part(url, offset, part).await {
                Ok(received) => {
                    offset = received;
                    lost = 0;
                }
                Err(PartError::Refused(message)) => return Err(message),
                Err(PartError::Lost) => {
                    lost += 1;
                    if lost == 5 {
                        return Err(
                            "the server could not be reached five times in a row".to_owned()
                        );
                    }
                }
            }
        }
        Ok(())
    }

    /// One part at `offset`. Answers the offset the server has in place afterwards.
    async fn send_part(&self, url: &str, offset: u64, part: Vec<u8>) -> Result<u64, PartError> {
        let response = self
            .client
            .put(format!("{url}?offset={offset}"))
            .body(part)
            .send()
            .await
            .map_err(|_| PartError::Lost)?;
        let status = response.status();
        let body: Value = response.json().await.map_err(|_| PartError::Lost)?;
        let received = body["received"].as_u64();
        match received {
            Some(received)
                if status == reqwest::StatusCode::OK || status == reqwest::StatusCode::CONFLICT =>
            {
                Ok(received)
            }
            _ => Err(PartError::Refused(body["message"].as_str().map_or_else(
                || format!("the server answered {status}"),
                str::to_owned,
            ))),
        }
    }

    fn remember_version(&self, reply: &Value) {
        let Some(version) = reply["result"]["protocolVersion"].as_str() else {
            return;
        };
        if let Ok(mut current) = self.version.lock() {
            *current = Some(version.to_string());
        }
    }

    fn version(&self) -> Option<String> {
        self.version
            .lock()
            .ok()
            .and_then(|current| (*current).clone())
    }
}

/// An `upload_file` call that names a file on the machine `otake mcp` runs on.
struct LocalUpload {
    workspace: Option<String>,
    path: String,
    source: String,
}

impl LocalUpload {
    fn of(message: &Value) -> Option<LocalUpload> {
        let params = &message["params"];
        if message["method"] != "tools/call" || params["name"] != "upload_file" {
            return None;
        }
        let args = &params["arguments"];
        Some(LocalUpload {
            source: args["source_path"].as_str()?.to_owned(),
            path: args["path"].as_str()?.to_owned(),
            workspace: args["workspace"]
                .as_str()
                .map(str::trim)
                .filter(|workspace| !workspace.is_empty())
                .map(str::to_owned),
        })
    }
}

/// The id of the workspace `wanted` names among those the server listed: an
/// id, a name, or nothing while there is exactly one.
fn pick_workspace(workspaces: &[Value], wanted: Option<&str>) -> Result<String, String> {
    let id = |workspace: &Value| workspace["id"].as_str().unwrap_or_default().to_owned();
    let Some(wanted) = wanted else {
        return match workspaces {
            [only] => Ok(id(only)),
            [] => Err("no workspace is registered on the server".to_owned()),
            _ => Err("several workspaces exist: name one with `workspace`".to_owned()),
        };
    };
    if let Some(found) = workspaces.iter().find(|w| w["id"] == wanted) {
        return Ok(id(found));
    }
    let mut named = workspaces.iter().filter(|w| {
        w["name"]
            .as_str()
            .is_some_and(|name| name.to_lowercase() == wanted.to_lowercase())
    });
    match (named.next(), named.next()) {
        (Some(found), None) => Ok(id(found)),
        (Some(_), Some(_)) => Err(format!(
            "several workspaces are named {wanted}: use the id from list_workspaces"
        )),
        (None, _) => Err(format!(
            "no workspace {wanted}: list_workspaces shows the ones there are"
        )),
    }
}

fn stored_text(path: &str, size: u64) -> String {
    format!("Stored {path} ({size} bytes).")
}

/// Why a part did not go in: the connection failed, so it is sent again, or the server refused it.
enum PartError {
    Lost,
    Refused(String),
}

/// The JSON of an answer the server gives as JSON; its message when it refused.
async fn answered(response: reqwest::Response) -> Result<Value, String> {
    let status = response.status();
    if !status.is_success() {
        let body: Value = response.json().await.unwrap_or(Value::Null);
        return Err(body["message"]
            .as_str()
            .map_or_else(|| format!("the server answered {status}"), str::to_owned));
    }
    response.json().await.map_err(|error| {
        format!(
            "the server's answer could not be read: {}",
            error.without_url()
        )
    })
}

// ----- protocol ---------------------------------------------------------

/// What a message needs: an answer that does not touch a workspace, or a tool
/// call whose arguments have already been checked.
enum Routed {
    Answer(Option<Value>),
    Invoke { id: Value, invocation: Invocation },
}

fn route(message: Value, access: Access, plugins: &[Offered]) -> Routed {
    let Some(object) = message.as_object() else {
        return Routed::Answer(Some(error_response(
            Value::Null,
            INVALID_REQUEST,
            "a JSON-RPC message must be an object",
        )));
    };
    let id = object.get("id");
    let id_is_valid = id.is_none_or(|id| id.is_string() || id.is_number() || id.is_null());
    let reply_id = match id {
        Some(id) if id_is_valid => id.clone(),
        _ => Value::Null,
    };
    if object.get("jsonrpc") != Some(&json!("2.0")) {
        return Routed::Answer(Some(error_response(
            reply_id,
            INVALID_REQUEST,
            "jsonrpc must be \"2.0\"",
        )));
    }
    if !id_is_valid {
        return Routed::Answer(Some(error_response(
            Value::Null,
            INVALID_REQUEST,
            "id must be a string, a number or null",
        )));
    }
    let Some(method) = object.get("method") else {
        // Answers to requests this server never makes need no reply.
        if object.contains_key("result") || object.contains_key("error") {
            return Routed::Answer(None);
        }
        return Routed::Answer(Some(error_response(
            reply_id,
            INVALID_REQUEST,
            "the message has no method",
        )));
    };
    let Some(method) = method.as_str() else {
        return Routed::Answer(Some(error_response(
            reply_id,
            INVALID_REQUEST,
            "method must be a string",
        )));
    };
    // A notification gets no answer, whatever it asks for.
    if id.is_none() {
        return Routed::Answer(None);
    }
    let empty = Map::new();
    let params = match object.get("params") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(params)) => params,
        Some(_) => {
            return Routed::Answer(Some(error_response(
                reply_id,
                INVALID_PARAMS,
                "params must be an object",
            )));
        }
    };
    match method {
        "initialize" => Routed::Answer(Some(match initialize(params) {
            Ok(result) => result_response(reply_id, result),
            Err(message) => error_response(reply_id, INVALID_PARAMS, &message),
        })),
        "ping" => Routed::Answer(Some(result_response(reply_id, json!({})))),
        "tools/list" => Routed::Answer(Some(result_response(
            reply_id,
            json!({"tools": tool_catalogue(access, plugins)}),
        ))),
        "tools/call" => tool_call(reply_id, params, access, plugins),
        other => Routed::Answer(Some(error_response(
            reply_id,
            METHOD_NOT_FOUND,
            &format!("method not found: {other}"),
        ))),
    }
}

fn initialize(params: &Map<String, Value>) -> Result<Value, String> {
    let requested = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .ok_or("protocolVersion is required")?;
    Ok(json!({
        "protocolVersion": negotiate(requested),
        "capabilities": {"tools": {"listChanged": false}},
        "serverInfo": {"name": "otake", "title": "Otake", "version": env!("CARGO_PKG_VERSION")},
        "instructions": INSTRUCTIONS,
    }))
}

/// The client's version when this server speaks it, otherwise the latest one.
fn negotiate(requested: &str) -> &'static str {
    SUPPORTED
        .iter()
        .copied()
        .find(|version| *version == requested)
        .unwrap_or(LATEST)
}

fn tool_call(
    id: Value,
    params: &Map<String, Value>,
    access: Access,
    plugins: &[Offered],
) -> Routed {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return Routed::Answer(Some(error_response(id, INVALID_PARAMS, "name is required")));
    };
    let empty = Map::new();
    let args = match params.get("arguments") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(args)) => args,
        Some(_) => {
            return Routed::Answer(Some(error_response(
                id,
                INVALID_PARAMS,
                "arguments must be an object",
            )));
        }
    };
    let own = tools().into_iter().find(|tool| tool.name == name);
    // A tool of Otake wins over a plugin's of the same name; the plugin's id in the name
    // keeps the two apart anyway.
    let plugin = match own {
        Some(_) => None,
        None => plugins.iter().find(|offered| offered.name == name),
    };
    let needed = match (&own, plugin) {
        (Some(tool), _) => tool.needs(),
        (None, Some(offered)) => plugin_needs(offered),
        (None, None) => Access::Read,
    };
    if access < needed {
        // A result the model can read and act on, as any failed tool.
        let message = if needed == Access::Admin {
            format!("{name} needs admin access: use an admin token, or connect again and choose Full access.")
        } else {
            format!("This connection is read-only and {name} changes data: use a token or a connection that may write.")
        };
        return Routed::Answer(Some(result_response(id, tool_text(Err(message)))));
    }
    let parsed = match plugin {
        Some(offered) => plugin_call(offered, args),
        None => parse_call(name, args),
    };
    match parsed {
        Ok(mut invocation) => {
            invocation.needs = needed;
            Routed::Invoke { id, invocation }
        }
        Err(message) => Routed::Answer(Some(error_response(id, INVALID_PARAMS, &message))),
    }
}

/// What a plugin's tool needs: one that writes, in the workspace or outside, is not for a
/// connection that only reads.
fn plugin_needs(offered: &Offered) -> Access {
    if offered.writes() {
        Access::Write
    } else {
        Access::Read
    }
}

/// A call of a plugin's tool: `workspace` is Otake's, everything else goes to the tool,
/// which checks its own arguments.
fn plugin_call(offered: &Offered, args: &Map<String, Value>) -> Result<Invocation, String> {
    let workspace = text_arg(args, "workspace")?
        .map(|workspace| workspace.trim().to_string())
        .filter(|workspace| !workspace.is_empty());
    let mut arguments = args.clone();
    arguments.remove("workspace");
    Ok(Invocation {
        workspace,
        call: Call::Session(Action::PluginCall {
            tool: offered.name.clone(),
            arguments: Value::Object(arguments),
        }),
        needs: Access::Read,
    })
}

/// A plugin's tool as this server lists it: under its own name, with the workspace it
/// works in as one more argument.
fn plugin_tool_json(offered: &Offered) -> Value {
    let mut input = offered.tool.schema.clone();
    // A client is given an object schema, whatever the plugin wrote.
    if !input.get("properties").is_some_and(Value::is_object) {
        input = json!({"type": "object", "properties": {}});
    }
    input["properties"]["workspace"] = text(WORKSPACE);
    json!({
        "name": offered.name,
        "title": format!("{}: {}", offered.plugin, offered.tool.name.replace('_', " ")),
        "description": format!(
            "{} A tool of the plugin {}: it works in a workspace where that plugin is switched on, and what it reaches is outside Otake.",
            offered.tool.description, offered.plugin
        ),
        "inputSchema": input,
        "annotations": {
            "readOnlyHint": !offered.writes(),
            "destructiveHint": offered.tool.changes,
            "idempotentHint": offered.sync,
            "openWorldHint": true,
        },
    })
}

/// A tool result that is one line of text.
fn tool_text(outcome: Result<String, String>) -> Value {
    let (text, failed) = match outcome {
        Ok(text) => (text, false),
        Err(text) => (text, true),
    };
    json!({"content": [{"type": "text", "text": text}], "isError": failed})
}

fn result_response(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn tool_result(outcome: Result<Output, ApiError>) -> Value {
    match outcome {
        Ok(output) => {
            let mut result = json!({
                "content": [{"type": "text", "text": output.text}],
                "isError": false,
            });
            if let Some(structured) = output.structured {
                result["structuredContent"] = structured;
            }
            result
        }
        // A failed tool is a result the model can read, not a protocol error.
        Err(error) => json!({
            "content": [{"type": "text", "text": error.message()}],
            "isError": true,
        }),
    }
}

// ----- tool catalogue ---------------------------------------------------

struct ToolDef {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    input: Value,
    hints: Hints,
}

#[derive(Clone, Copy)]
struct Hints {
    read_only: bool,
    destructive: bool,
    idempotent: bool,
}

/// Changes nothing.
const READ_ONLY: Hints = Hints {
    read_only: true,
    destructive: false,
    idempotent: true,
};
/// Adds content; a repeat adds again.
const APPEND: Hints = Hints {
    read_only: false,
    destructive: false,
    idempotent: false,
};
/// Creates a note only when it is missing; a repeat changes nothing.
const CREATE_ONCE: Hints = Hints {
    read_only: false,
    destructive: false,
    idempotent: true,
};
/// Can replace a note's content; a repeat with the same arguments changes nothing more.
const REPLACE: Hints = Hints {
    read_only: false,
    destructive: true,
    idempotent: true,
};
/// Rewrites part of a note; a repeat no longer finds the text it replaced.
const EDIT: Hints = Hints {
    read_only: false,
    destructive: true,
    idempotent: false,
};
/// Moves a file to the trash; a repeat finds nothing to move.
const REMOVE: Hints = Hints {
    read_only: false,
    destructive: true,
    idempotent: true,
};

fn tools() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "list_workspaces",
            title: "List workspaces",
            description: "List the workspaces registered with this Otake: name, id, folder and whether each is open. Call it first when several may exist; the name or id it shows is what the other tools take as `workspace`.",
            input: schema(false, Vec::new(), &[]),
            hints: READ_ONLY,
        },
        ToolDef {
            name: "search",
            title: "Search",
            description: "Search the notes and attachments of a workspace. Mode `hybrid` (default) matches words and meaning, `semantic` meaning only, `fts` words only. Each hit gives its path, title, heading and a snippet.",
            input: schema(
                true,
                vec![
                    ("query", text("What to look for: words, or a question.")),
                    (
                        "mode",
                        json!({
                            "type": "string",
                            "enum": ["hybrid", "semantic", "fts"],
                            "default": "hybrid",
                            "description": "hybrid (default): words and meaning; semantic: meaning only; fts: words only.",
                        }),
                    ),
                    ("limit", whole("Number of hits, from 1 to 50.", 1, 50, 20)),
                ],
                &["query"],
            ),
            hints: READ_ONLY,
        },
        ToolDef {
            name: "read",
            title: "Read",
            description: "Read a note's Markdown, or the transcript, description or extracted text of an attachment (image, audio, video, PDF, Word, PowerPoint or Excel file). A note's answer also lists its tags, outgoing links and backlinks. A long text comes in parts: an answer that is not the whole text says which characters it holds, the `from` that continues it, and the headings that follow with where each starts. Minutes longer than `max` come in their short form first: every part with its tables and lists, without the discussion under each topic, which `from` gives.",
            input: schema(
                true,
                vec![
                    ("path", text(PATH)),
                    (
                        "from",
                        whole(
                            "Where the text starts, counted in characters from 0. An answer that was cut says the number to go on from.",
                            0,
                            u64::from(u32::MAX),
                            0,
                        ),
                    ),
                    (
                        "max",
                        whole(
                            "Most characters of the text in one answer.",
                            PART_MIN as u64,
                            MAX_RESULT_CHARS as u64,
                            MAX_RESULT_CHARS as u64,
                        ),
                    ),
                ],
                &["path"],
            ),
            hints: READ_ONLY,
        },
        ToolDef {
            name: "history",
            title: "History",
            description: "Show who changed a file and when, newest first: each line gives the time (UTC), who did it and what (created, edited, moved, deleted, restored). A change made outside Otake has no author.",
            input: schema(
                true,
                vec![
                    ("path", text(PATH)),
                    ("limit", whole("Number of changes, from 1 to 100.", 1, 100, 20)),
                ],
                &["path"],
            ),
            hints: READ_ONLY,
        },
        ToolDef {
            name: "list",
            title: "List",
            description: "List the entries below a folder, the whole workspace by default, as an indented tree. Folders end with '/'; attachments show their kind in brackets. Hidden files are not listed.",
            input: schema(
                true,
                vec![(
                    "folder",
                    text("Folder to list, e.g. \"Projects/2026\". Left out lists the whole workspace."),
                )],
                &[],
            ),
            hints: READ_ONLY,
        },
        ToolDef {
            name: "write_note",
            title: "Write note",
            description: "Create a note, with its parent folders. An existing note is replaced only with overwrite: true; use append_note to add to a note instead.",
            input: schema(
                true,
                vec![
                    ("path", text(PATH)),
                    ("content", text("The note's Markdown, written as given.")),
                    (
                        "overwrite",
                        flag("Replace the note when it exists. Without it an existing note is refused."),
                    ),
                ],
                &["path", "content"],
            ),
            hints: REPLACE,
        },
        ToolDef {
            name: "append_note",
            title: "Append to note",
            description: "Append Markdown to the end of a note, separated from its content by one blank line. The note is created when it is missing.",
            input: schema(
                true,
                vec![
                    ("path", text(PATH)),
                    ("content", text("Markdown to add at the end.")),
                ],
                &["path", "content"],
            ),
            hints: APPEND,
        },
        ToolDef {
            name: "edit_note",
            title: "Edit note",
            description: "Change parts of a note without sending all of it. Each edit replaces `old_text` with `new_text`; `old_text` must match the note exactly (spaces and line breaks included) and exactly once, unless `replace_all` is true. The edits apply in order, and if one does not match nothing is written. Read the note first.",
            input: schema(
                true,
                vec![("path", text(PATH)), ("edits", edits_property())],
                &["path", "edits"],
            ),
            hints: EDIT,
        },
        ToolDef {
            name: "move",
            title: "Move",
            description: "Rename or move a note or folder. Links in other notes that point at it are rewritten. Fails when the new path exists.",
            input: schema(
                true,
                vec![
                    ("from", text(PATH)),
                    ("to", text("New path. Must not exist yet.")),
                ],
                &["from", "to"],
            ),
            hints: APPEND,
        },
        ToolDef {
            name: "delete",
            title: "Delete",
            description: "Move a note, folder or attachment to the workspace trash. Nothing is erased.",
            input: schema(true, vec![("path", text(PATH))], &["path"]),
            hints: REMOVE,
        },
        ToolDef {
            name: "upload_file",
            title: "Upload file",
            description: "Put a file into a workspace: an image, a recording, a PDF, any attachment. Give a file of up to 10 MB as `content_base64`. For a larger file use request_upload, send the bytes there and call finish_upload. When Otake's MCP process runs on the machine that has the file (`otake mcp`), `source_path` sends a file of any size through an upload session by itself. A name that is taken gets a number; the answer gives the path written. Audio, video and images are transcribed or described by themselves when their kind is set to advanced in the settings, or on request with process_media.",
            input: schema(
                true,
                vec![
                    ("path", text("Where the file goes inside the workspace, with its name, e.g. \"recordings/standup.mp3\". Folders are created.")),
                    ("content_base64", text("The file's bytes in standard base64, for a file of up to 10 MB. Give this or `source_path`.")),
                    ("source_path", text("Absolute path of the file on the machine that runs `otake mcp`. Give this or `content_base64`.")),
                ],
                &["path"],
            ),
            hints: APPEND,
        },
        ToolDef {
            name: "request_upload",
            title: "Request upload",
            description: "Start putting a file of up to 300 MB into a workspace, for a file too large for upload_file. The answer says how to send the bytes: a curl command for the address it gives, which takes this one file and works for 30 minutes. Send the bytes there, then call finish_upload with the upload_id. Needs write access to the workspace.",
            input: schema(
                true,
                vec![
                    ("path", text("Where the file goes inside the workspace, with its name, e.g. \"recordings/standup.mp4\". Folders are created.")),
                    ("size", json!({"type": "integer", "minimum": 0, "maximum": MAX_UPLOAD, "description": "The file's size in bytes. The bytes sent must be exactly this many."})),
                ],
                &["path", "size"],
            ),
            hints: APPEND,
        },
        ToolDef {
            name: "finish_upload",
            title: "Finish upload",
            description: "Store a file whose bytes were sent for request_upload. It lands in the workspace under the name it was asked for (a taken name gets a number), and the answer gives the path. Needs write access to the workspace.",
            input: schema(true, vec![("upload_id", text("The upload_id that request_upload answered."))], &["upload_id"]),
            hints: APPEND,
        },
        ToolDef {
            name: "process_media",
            title: "Process media",
            description: "Send one image, audio or video file to the models now, whatever the workspace's media mode: a recording is transcribed (its speakers told apart when that is on), an image or a video described. The file is queued and worked on in the background, which takes from seconds to many minutes; `read` it later for the result and its status.",
            input: schema(true, vec![("path", text("Path of the image, audio or video file."))], &["path"]),
            hints: APPEND,
        },
        ToolDef {
            name: "reindex",
            title: "Reindex",
            description: "Send the workspace to the knowledge engine again: only what failed or changed, or with full: true everything from scratch, which is slow on a large workspace. Use it when search misses notes that exist.",
            input: schema(
                true,
                vec![("full", flag("Empty the engine's store for this workspace and send everything again."))],
                &[],
            ),
            hints: CREATE_ONCE,
        },
        ToolDef {
            name: "rules",
            title: "Documentation rules",
            description: "The rules this workspace keeps its documents by, when it has any (which folders there are, what goes in each, how documents are named and which documents come from which), and how a document here is written so that its reader understands it. Read them before filing, naming, moving, writing or rewriting a document, and follow them.",
            input: schema(true, Vec::new(), &[]),
            hints: READ_ONLY,
        },
        ToolDef {
            name: "tags",
            title: "Tags",
            description: "List every tag with how many notes use it, or, with `tag`, the notes that carry that tag or a nested tag below it.",
            input: schema(
                true,
                vec![(
                    "tag",
                    text("A tag, with or without '#'. Left out lists every tag."),
                )],
                &[],
            ),
            hints: READ_ONLY,
        },
        ToolDef {
            name: "similar",
            title: "Similar notes",
            description: "List notes close in meaning to a note. Empty when the knowledge engine cannot compare notes.",
            input: schema(
                true,
                vec![
                    ("path", text(PATH)),
                    ("limit", whole("Number of notes, from 1 to 50.", 1, 50, 8)),
                ],
                &["path"],
            ),
            hints: READ_ONLY,
        },
        ToolDef {
            name: "daily_note",
            title: "Daily note",
            description: "Return today's daily note, creating it when it is missing.",
            input: schema(true, Vec::new(), &[]),
            hints: CREATE_ONCE,
        },
        ToolDef {
            name: "create_minutes",
            title: "Create meeting minutes",
            description: "Write meeting minutes of an audio or video recording as a new note in the minutes folder, transcribing the recording first when needed. Can take several minutes; the answer names the note.",
            input: schema(true, vec![("path", text("Path of the audio or video recording."))], &["path"]),
            hints: APPEND,
        },
        ToolDef {
            name: "gather_minutes",
            title: "Gather rows of minutes",
            description: "Gather one kind of row from the minutes of every meeting into one note: all decisions, action items, risks or requirements of the minutes under a folder, in one table that names the minutes each row comes from. Otake copies the rows as they stand, so the list is whole however long it is: use this instead of copying rows by hand. An existing note is replaced only with overwrite: true.",
            input: schema(
                true,
                vec![
                    ("path", text(PATH)),
                    ("part", format_property(&Part::NAMES)),
                    (
                        "folder",
                        text("The folder whose minutes are gathered, with its subfolders. Without it, the whole workspace."),
                    ),
                    (
                        "overwrite",
                        flag("Replace the note when it exists. Without it an existing note is refused."),
                    ),
                ],
                &["path", "part"],
            ),
            hints: REPLACE,
        },
        ToolDef {
            name: "export_note",
            title: "Export note",
            description: "Write a note as a Word (docx) or PDF file of the whole note, or as an Excel (xlsx) workbook of its tables, one sheet each named after the heading above the table. Front matter becomes a table, images of the workspace are embedded. The file goes next to the note unless `destination` names another path; the answer gives the path written. An existing file is replaced only with overwrite: true.",
            input: schema(
                true,
                vec![
                    ("path", text(PATH)),
                    ("format", format_property(&["docx", "pdf", "xlsx"])),
                    (
                        "destination",
                        text("Where to write the file, e.g. \"Exports/Plan.pdf\". Its extension must match the format; left out, the file goes beside the note with the note's name."),
                    ),
                    ("overwrite", flag("Replace the file when it exists. Without it an existing file is refused.")),
                ],
                &["path", "format"],
            ),
            hints: REPLACE,
        },
        ToolDef {
            name: "create_document",
            title: "Create document",
            description: "Create a Word (docx) or PDF document from Markdown given in the call. Headings, paragraphs with emphasis, nested and task lists, tables, code blocks, links and images of the workspace (relative to the document's folder) are kept; wikilinks become their label. The title is the first heading, or the file name. An existing file is replaced only with overwrite: true.",
            input: schema(
                true,
                vec![
                    ("path", text("Where to write the document, e.g. \"Reports/Plan.docx\". Its extension must match the format; it is added when missing.")),
                    ("format", format_property(&["docx", "pdf"])),
                    ("markdown", text("The document as Markdown.")),
                    ("overwrite", flag("Replace the file when it exists. Without it an existing file is refused.")),
                ],
                &["path", "format", "markdown"],
            ),
            hints: REPLACE,
        },
        ToolDef {
            name: "create_spreadsheet",
            title: "Create spreadsheet",
            description: "Create an Excel workbook (xlsx) in the workspace from sheets of cells. A cell is a number, true or false, text, null (empty), a date as {\"date\": \"2026-12-06\"}, or a formula: text starting with '=' such as \"=SUM(B2:B5)\", or {\"formula\": \"=...\", \"format\": \"0.00%\"} for a format of its own. Formulas are calculated when the file is opened. The first row is a bold, frozen header unless bold_header or freeze_header is false. An existing file is replaced only with overwrite: true.",
            input: schema(
                true,
                vec![
                    ("path", text("Where to write the workbook, e.g. \"Finance/Budget.xlsx\". Its extension is added when missing.")),
                    ("sheets", sheets_property()),
                    ("overwrite", flag("Replace the file when it exists. Without it an existing file is refused.")),
                ],
                &["path", "sheets"],
            ),
            hints: REPLACE,
        },
        ToolDef {
            name: "create_workspace",
            title: "Create workspace",
            description: "Create a workspace: a new folder for notes, registered and opened, with a welcome note. A server keeps it in its root folder; the app on a desktop needs `parent`, the folder to create it in. The answer gives its id and folder.",
            input: schema(
                false,
                vec![
                    ("name", text("The workspace's name, which is also its folder's name.")),
                    ("parent", text("Absolute path of the folder to create it in. Needed by the app on a desktop, ignored by a server.")),
                ],
                &["name"],
            ),
            hints: APPEND,
        },
        ToolDef {
            name: "get_settings",
            title: "Get settings",
            description: "Show a workspace's settings: knowledge engine, chat model, speech to text, media modes, folders. Secrets are never shown, only whether they are set. Needs admin access.",
            input: schema(true, Vec::new(), &[]),
            hints: READ_ONLY,
        },
        ToolDef {
            name: "update_settings",
            title: "Update settings",
            description: "Change a workspace's settings. `settings` holds only what changes, in the shape get_settings shows, e.g. {\"media\": {\"audio\": \"advanced\"}}; everything else stays as it is. A secret (an api_key) is set by giving it and cleared with an empty string. Setting a media kind to advanced sends every such file of the workspace that has no result yet to the models, which can cost model usage. Needs admin access.",
            input: schema(
                true,
                vec![(
                    "settings",
                    json!({"type": "object", "description": "The settings to change, nested as get_settings shows them."}),
                )],
                &["settings"],
            ),
            hints: REPLACE,
        },
    ]
}

fn edits_property() -> Value {
    json!({
        "type": "array",
        "minItems": 1,
        "maxItems": MAX_EDITS,
        "description": "The replacements, applied in order.",
        "items": {
            "type": "object",
            "properties": {
                "old_text": {"type": "string", "minLength": 1, "description": "Text in the note, copied exactly."},
                "new_text": {"type": "string", "description": "What replaces it. Empty removes the text."},
                "replace_all": {"type": "boolean", "default": false, "description": "Replace every occurrence instead of requiring exactly one."},
            },
            "required": ["old_text", "new_text"],
            "additionalProperties": false,
        },
    })
}

fn format_property(formats: &[&str]) -> Value {
    json!({
        "type": "string",
        "enum": formats,
        "description": format!("One of: {}.", formats.join(", ")),
    })
}

fn sheets_property() -> Value {
    json!({
        "type": "array",
        "minItems": 1,
        "description": "The sheets, in order. Sheet names are unique, at most 31 characters, and contain none of []:*?/\\.",
        "items": {
            "type": "object",
            "properties": {
                "name": {"type": "string", "maxLength": 31, "description": "The sheet's name."},
                "columns": {
                    "type": "array",
                    "items": {"type": "number", "minimum": 0, "maximum": 255},
                    "description": "Column widths in characters, from the first column.",
                },
                "rows": {
                    "type": "array",
                    "description": "The rows from the top. Each row is an array of cells.",
                    "items": {"type": "array", "items": {}},
                },
                "bold_header": {"type": "boolean", "default": true, "description": "Bold the first row."},
                "freeze_header": {"type": "boolean", "default": true, "description": "Keep the first row in view when scrolling."},
                "number_format": {"type": "string", "description": "Excel number format for numbers and formulas, e.g. #,##0.00 or 0.0%."},
            },
            "required": ["name", "rows"],
            "additionalProperties": false,
        },
    })
}

/// The tools a caller with this access may use: Otake's own, then those of plugins.
fn tool_catalogue(access: Access, plugins: &[Offered]) -> Value {
    let own = tools();
    let listed = own
        .iter()
        .filter(|tool| tool.needs() <= access)
        .map(ToolDef::to_json);
    let added = plugins
        .iter()
        .filter(|offered| !own.iter().any(|tool| tool.name == offered.name))
        .filter(|offered| plugin_needs(offered) <= access)
        .map(plugin_tool_json);
    Value::Array(listed.chain(added).collect())
}

impl ToolDef {
    /// The least access that may call the tool.
    fn needs(&self) -> Access {
        match self.name {
            "get_settings" | "update_settings" => Access::Admin,
            _ if self.hints.read_only => Access::Read,
            _ => Access::Write,
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "title": self.title,
            "description": self.description,
            "inputSchema": self.input,
            "annotations": {
                "readOnlyHint": self.hints.read_only,
                "destructiveHint": self.hints.destructive,
                "idempotentHint": self.hints.idempotent,
                "openWorldHint": false,
            },
        })
    }
}

/// An object schema that refuses unknown arguments.
fn schema(workspace: bool, properties: Vec<(&str, Value)>, required: &[&str]) -> Value {
    let mut all = Map::new();
    if workspace {
        all.insert("workspace".to_string(), text(WORKSPACE));
    }
    for (name, property) in properties {
        all.insert(name.to_string(), property);
    }
    json!({
        "type": "object",
        "properties": all,
        "required": required,
        "additionalProperties": false,
    })
}

fn text(description: &str) -> Value {
    json!({"type": "string", "description": description})
}

fn flag(description: &str) -> Value {
    json!({"type": "boolean", "default": false, "description": description})
}

fn whole(description: &str, min: u64, max: u64, default: u64) -> Value {
    json!({
        "type": "integer",
        "minimum": min,
        "maximum": max,
        "default": default,
        "description": description,
    })
}

// ----- arguments --------------------------------------------------------

/// A tool call with its arguments checked against the schema.
pub(crate) struct Invocation {
    /// The workspace to work in; `None` for the one that is registered alone.
    pub(crate) workspace: Option<String>,
    call: Call,
    /// What the tool needs in the workspace it works in.
    needs: Access,
}

enum Call {
    Workspaces,
    CreateWorkspace {
        name: String,
        parent: Option<String>,
    },
    Session(Action),
}

impl Call {
    fn hint(&self) -> &'static str {
        match self {
            Call::Workspaces | Call::CreateWorkspace { .. } => "Narrow the request.",
            Call::Session(action) => action.hint(),
        }
    }
}

/// One replacement of `edit_note`.
#[derive(Debug, PartialEq)]
struct Edit {
    old: String,
    new: String,
    all: bool,
}

/// Where the bytes of `upload_file` come from.
enum Source {
    Base64(String),
    /// A file on the machine the MCP process runs on.
    Local(String),
}

/// A tool that works inside one workspace.
enum Action {
    Search {
        query: String,
        mode: SearchMode,
        limit: usize,
    },
    Read {
        path: String,
        from: usize,
        max: usize,
    },
    History {
        path: String,
        limit: usize,
    },
    List {
        folder: String,
    },
    WriteNote {
        path: String,
        content: String,
        overwrite: bool,
    },
    AppendNote {
        path: String,
        content: String,
    },
    EditNote {
        path: String,
        edits: Vec<Edit>,
    },
    UploadFile {
        path: String,
        source: Source,
    },
    RequestUpload {
        path: String,
        size: u64,
    },
    FinishUpload {
        upload_id: String,
    },
    ProcessMedia {
        path: String,
    },
    Reindex {
        full: bool,
    },
    GetSettings,
    UpdateSettings {
        settings: Value,
    },
    Move {
        from: String,
        to: String,
    },
    Delete {
        path: String,
    },
    Tags {
        tag: Option<String>,
    },
    Rules,
    Similar {
        path: String,
        limit: usize,
    },
    DailyNote,
    GatherMinutes {
        path: String,
        part: Part,
        folder: String,
        overwrite: bool,
    },
    CreateMinutes {
        path: String,
    },
    ExportNote {
        path: String,
        format: Format,
        destination: Option<String>,
        overwrite: bool,
    },
    CreateDocument {
        path: String,
        format: Format,
        markdown: String,
        overwrite: bool,
    },
    CreateSpreadsheet {
        path: String,
        sheets: Value,
        overwrite: bool,
    },
    /// A tool of a plugin, by the name this server lists it under.
    PluginCall {
        tool: String,
        arguments: Value,
    },
}

impl Action {
    fn hint(&self) -> &'static str {
        match self {
            Action::Read { .. } => "Ask for a smaller `max` and read on with `from`.",
            Action::List { .. } => "List a subfolder to see the rest.",
            Action::Search { .. } | Action::Similar { .. } => "Ask for a lower limit.",
            Action::Tags { .. } => "Ask for the notes of one tag.",
            _ => "Narrow the request.",
        }
    }
}

/// Checks a call's arguments against its schema. Everything that can be decided
/// without the workspace is decided here.
fn parse_call(name: &str, args: &Map<String, Value>) -> Result<Invocation, String> {
    let definition = tools()
        .into_iter()
        .find(|tool| tool.name == name)
        .ok_or_else(|| format!("unknown tool: {name}"))?;
    let known = definition
        .input
        .get("properties")
        .and_then(Value::as_object);
    if let Some(key) = args
        .keys()
        .find(|key| !known.is_some_and(|props| props.contains_key(key.as_str())))
    {
        return Err(format!("{name} has no argument `{key}`"));
    }
    let workspace = text_arg(args, "workspace")?
        .map(|workspace| workspace.trim().to_string())
        .filter(|workspace| !workspace.is_empty());
    let call = match name {
        "list_workspaces" => Ok(Call::Workspaces),
        "search" => in_workspace(Action::Search {
            query: required_text(args, "query")?,
            mode: mode_arg(args)?,
            limit: number_arg(args, "limit", 20, 1..=50)?,
        }),
        "read" => in_workspace(Action::Read {
            path: required_text(args, "path")?,
            from: number_arg(args, "from", 0, 0..=u32::MAX as usize)?,
            max: number_arg(args, "max", MAX_RESULT_CHARS, PART_MIN..=MAX_RESULT_CHARS)?,
        }),
        "history" => in_workspace(Action::History {
            path: required_text(args, "path")?,
            limit: number_arg(args, "limit", 20, 1..=100)?,
        }),
        "list" => in_workspace(Action::List {
            folder: text_arg(args, "folder")?.unwrap_or_default(),
        }),
        "write_note" => in_workspace(Action::WriteNote {
            path: required_text(args, "path")?,
            content: required_text(args, "content")?,
            overwrite: flag_arg(args, "overwrite")?,
        }),
        "append_note" => in_workspace(Action::AppendNote {
            path: required_text(args, "path")?,
            content: required_text(args, "content")?,
        }),
        "edit_note" => in_workspace(Action::EditNote {
            path: required_text(args, "path")?,
            edits: edits_arg(args)?,
        }),
        "upload_file" => in_workspace(Action::UploadFile {
            path: required_text(args, "path")?,
            source: match (
                text_arg(args, "content_base64")?,
                text_arg(args, "source_path")?,
            ) {
                (Some(data), None) => Source::Base64(data),
                (None, Some(path)) => Source::Local(path),
                _ => {
                    return Err("give exactly one of `content_base64` and `source_path`".to_string())
                }
            },
        }),
        "request_upload" => in_workspace(Action::RequestUpload {
            path: required_text(args, "path")?,
            size: size_arg(args)?,
        }),
        "finish_upload" => in_workspace(Action::FinishUpload {
            upload_id: required_text(args, "upload_id")?,
        }),
        "process_media" => in_workspace(Action::ProcessMedia {
            path: required_text(args, "path")?,
        }),
        "reindex" => in_workspace(Action::Reindex {
            full: flag_arg(args, "full")?,
        }),
        "get_settings" => in_workspace(Action::GetSettings),
        "update_settings" => in_workspace(Action::UpdateSettings {
            settings: match args.get("settings") {
                Some(settings @ Value::Object(_)) => settings.clone(),
                Some(_) => return Err("`settings` must be an object".to_string()),
                None => return Err("`settings` is required".to_string()),
            },
        }),
        "create_workspace" => Ok(Call::CreateWorkspace {
            name: required_text(args, "name")?,
            parent: text_arg(args, "parent")?,
        }),
        "move" => in_workspace(Action::Move {
            from: required_text(args, "from")?,
            to: required_text(args, "to")?,
        }),
        "delete" => in_workspace(Action::Delete {
            path: required_text(args, "path")?,
        }),
        "rules" => in_workspace(Action::Rules),
        "tags" => in_workspace(Action::Tags {
            tag: text_arg(args, "tag")?
                .map(|tag| tag.trim().trim_start_matches('#').to_string())
                .filter(|tag| !tag.is_empty()),
        }),
        "similar" => in_workspace(Action::Similar {
            path: required_text(args, "path")?,
            limit: number_arg(args, "limit", 8, 1..=50)?,
        }),
        "daily_note" => in_workspace(Action::DailyNote),
        "create_minutes" => in_workspace(Action::CreateMinutes {
            path: required_text(args, "path")?,
        }),
        "gather_minutes" => in_workspace(Action::GatherMinutes {
            path: required_text(args, "path")?,
            part: part_arg(args)?,
            folder: text_arg(args, "folder")?.unwrap_or_default(),
            overwrite: flag_arg(args, "overwrite")?,
        }),
        "export_note" => in_workspace(Action::ExportNote {
            path: required_text(args, "path")?,
            format: format_arg(args, &["docx", "pdf", "xlsx"])?,
            destination: text_arg(args, "destination")?,
            overwrite: flag_arg(args, "overwrite")?,
        }),
        "create_document" => in_workspace(Action::CreateDocument {
            path: required_text(args, "path")?,
            format: format_arg(args, &["docx", "pdf"])?,
            markdown: required_text(args, "markdown")?,
            overwrite: flag_arg(args, "overwrite")?,
        }),
        "create_spreadsheet" => in_workspace(Action::CreateSpreadsheet {
            path: required_text(args, "path")?,
            sheets: match args.get("sheets") {
                Some(sheets @ Value::Array(_)) => sheets.clone(),
                Some(_) => return Err("`sheets` must be an array of sheets".to_string()),
                None => return Err("`sheets` is required".to_string()),
            },
            overwrite: flag_arg(args, "overwrite")?,
        }),
        _ => Err(format!("unknown tool: {name}")),
    }?;
    Ok(Invocation {
        workspace,
        call,
        needs: Access::Read,
    })
}

/// The call a tool with these arguments makes, checked as `tools/call` checks
/// it, and the access it needs.
pub(crate) fn invocation_of(name: &str, args: &Map<String, Value>) -> Result<Invocation, String> {
    let needs = tools()
        .iter()
        .find(|tool| tool.name == name)
        .map_or(Access::Read, ToolDef::needs);
    let mut invocation = parse_call(name, args)?;
    invocation.needs = needs;
    Ok(invocation)
}

/// A tool's description and input schema for the agent. The workspace is the
/// agent's own, so the `workspace` argument is left out.
pub(crate) fn agent_tool(name: &str) -> Option<(&'static str, Value)> {
    let tool = tools().into_iter().find(|tool| tool.name == name)?;
    let mut input = tool.input;
    if let Some(properties) = input.get_mut("properties").and_then(Value::as_object_mut) {
        properties.remove("workspace");
    }
    Some((tool.description, input))
}

/// The workspace arm of `parse_call`, with the error type of its other arms.
fn in_workspace(action: Action) -> Result<Call, String> {
    Ok(Call::Session(action))
}

fn text_arg(args: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("`{key}` must be a string")),
    }
}

fn required_text(args: &Map<String, Value>, key: &str) -> Result<String, String> {
    text_arg(args, key)?.ok_or_else(|| format!("`{key}` is required"))
}

/// The `edits` argument of edit_note, checked as its schema says.
fn edits_arg(args: &Map<String, Value>) -> Result<Vec<Edit>, String> {
    let items = match args.get("edits") {
        Some(Value::Array(items)) => items,
        Some(_) => return Err("`edits` must be an array of edits".to_string()),
        None => return Err("`edits` is required".to_string()),
    };
    if items.is_empty() || items.len() > MAX_EDITS {
        return Err(format!("`edits` holds 1 to {MAX_EDITS} edits"));
    }
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let at = index + 1;
            let item = item
                .as_object()
                .ok_or_else(|| format!("edit {at} must be an object"))?;
            if let Some(key) = item
                .keys()
                .find(|key| !matches!(key.as_str(), "old_text" | "new_text" | "replace_all"))
            {
                return Err(format!("edit {at} has no field `{key}`"));
            }
            let old = required_text(item, "old_text").map_err(|e| format!("edit {at}: {e}"))?;
            let new = required_text(item, "new_text").map_err(|e| format!("edit {at}: {e}"))?;
            if old.is_empty() {
                return Err(format!("edit {at}: `old_text` is empty"));
            }
            if old == new {
                return Err(format!("edit {at}: `new_text` is the same as `old_text`"));
            }
            Ok(Edit {
                old,
                new,
                all: flag_arg(item, "replace_all").map_err(|e| format!("edit {at}: {e}"))?,
            })
        })
        .collect()
}

fn flag_arg(args: &Map<String, Value>, key: &str) -> Result<bool, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(_) => Err(format!("`{key}` must be true or false")),
    }
}

fn number_arg(
    args: &Map<String, Value>,
    key: &str,
    default: usize,
    range: std::ops::RangeInclusive<usize>,
) -> Result<usize, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value
            .as_u64()
            .and_then(|number| usize::try_from(number).ok())
            .filter(|number| range.contains(number))
            .ok_or_else(|| {
                format!(
                    "`{key}` must be a whole number from {} to {}",
                    range.start(),
                    range.end()
                )
            }),
    }
}

/// The `format` argument, one of `allowed`.
fn format_arg(args: &Map<String, Value>, allowed: &[&str]) -> Result<Format, String> {
    let given = required_text(args, "format")?;
    if !allowed.contains(&given.as_str()) {
        return Err(format!("`format` must be one of: {}", allowed.join(", ")));
    }
    Format::parse(&given).map_err(|e| e.to_string())
}

/// The kind of row `gather_minutes` is asked for.
pub(crate) fn part_arg(args: &Map<String, Value>) -> Result<Part, String> {
    let given = required_text(args, "part")?;
    Part::named(&given).ok_or_else(|| format!("`part` must be one of: {}", Part::NAMES.join(", ")))
}

fn mode_arg(args: &Map<String, Value>) -> Result<SearchMode, String> {
    Ok(match text_arg(args, "mode")?.as_deref() {
        None | Some("hybrid") => SearchMode::Hybrid,
        Some("semantic") => SearchMode::Semantic,
        Some("fts") => SearchMode::Fts,
        Some(other) => {
            return Err(format!(
                "`mode` must be hybrid, semantic or fts, not `{other}`"
            ))
        }
    })
}

// ----- running tools ----------------------------------------------------

/// What a tool answers: text for the model, and the full data where structure helps.
pub(crate) struct Output {
    pub(crate) text: String,
    pub(crate) structured: Option<Value>,
}

impl Output {
    fn text(text: impl Into<String>) -> Output {
        Output {
            text: text.into(),
            structured: None,
        }
    }

    fn with(text: impl Into<String>, structured: Value) -> Output {
        Output {
            text: text.into(),
            structured: Some(structured),
        }
    }
}

/// Run one tool call as `who`: the same executor a client of `/mcp` reaches.
pub(crate) async fn run(
    state: &Arc<AppState>,
    who: &Who,
    invocation: Invocation,
) -> Result<Output, ApiError> {
    let hint = invocation.call.hint();
    let Invocation {
        workspace,
        call,
        needs,
    } = invocation;
    let mut output = match call {
        Call::Workspaces => list_workspaces(state, &who.caller).await,
        Call::CreateWorkspace { name, parent } => {
            if !who.caller.everywhere() {
                return Err(ApiError::forbidden(
                    "members are invited into workspaces: only an admin of this Otake creates one",
                ));
            }
            let created = state
                .create_workspace(&name, parent.as_deref(), true)
                .await?;
            Output::with(
                format!(
                    "Created the workspace {} (id {}) in {}.",
                    created.name, created.id, created.path
                ),
                to_json(&created),
            )
        }
        Call::Session(action) => {
            let session = state.resolve(&who.caller, workspace.as_deref()).await?;
            let here = who.caller.in_workspace(&session.id());
            if here.is_none_or(|access| access < needs) {
                return Err(ApiError::forbidden(format!(
                    "you can read the workspace {} but not change it",
                    session.workspace().name()
                )));
            }
            session_tool(state, who, &session, action).await?
        }
    };
    output.text = fit(output.text, hint);
    Ok(output)
}

async fn list_workspaces(state: &AppState, caller: &Caller) -> Output {
    let workspaces = state.visible(caller).await;
    let text = if workspaces.is_empty() {
        "No workspace is registered. Create or open one in Otake first.".to_string()
    } else {
        let mut lines = vec![format!("{} workspace(s):", workspaces.len())];
        lines.extend(workspaces.iter().map(|workspace| {
            format!(
                "- {} (id {}, {}{}): {}",
                workspace.name,
                workspace.id,
                if workspace.open { "open" } else { "closed" },
                if workspace.exists {
                    ""
                } else {
                    ", folder missing"
                },
                workspace.path,
            )
        }));
        lines.join("\n")
    };
    Output::with(text, json!({"workspaces": to_json(&workspaces)}))
}

async fn session_tool(
    state: &Arc<AppState>,
    who: &Who,
    session: &Arc<Session>,
    action: Action,
) -> Result<Output, ApiError> {
    Ok(match action {
        Action::EditNote { path, edits } => edit_note(session, &checked(&path)?, &edits).await?,
        Action::UploadFile { path, source } => {
            upload_file(session, &checked(&path)?, source, who.local).await?
        }
        Action::RequestUpload { path, size } => {
            request_upload(state, who, session, &checked(&path)?, size).await?
        }
        Action::FinishUpload { upload_id } => {
            finish_upload(state, who, session, &upload_id).await?
        }
        Action::ProcessMedia { path } => {
            let path = checked(&path)?;
            session.process_media(&path)?;
            Output::text(format!(
                "Queued {path} for the models. Read it later for the result and its status."
            ))
        }
        Action::Reindex { full } => {
            session.reindex(full).await?;
            Output::text(if full {
                "Emptied the engine's store for this workspace; everything is being sent again."
            } else {
                "What failed or changed is being sent to the engine again."
            })
        }
        Action::GetSettings => settings_output("Settings", session.settings_view()),
        Action::UpdateSettings { settings } => {
            let mut next = session.settings_view();
            merge(&mut next, settings);
            settings_output("Settings now", session.update_settings(next).await?)
        }
        Action::Search { query, mode, limit } => search(session, &query, mode, limit).await?,
        Action::Read { path, from, max } => read(session, &checked(&path)?, from, max)?,
        Action::History { path, limit } => history(session, &checked(&path)?, limit)?,
        Action::List { folder } => list(session, &folder_arg(&folder)?)?,
        Action::WriteNote {
            path,
            content,
            overwrite,
        } => write_note(session, &checked(&path)?, &content, overwrite).await?,
        Action::AppendNote { path, content } => {
            append_note(session, &checked(&path)?, &content).await?
        }
        Action::Move { from, to } => rename(session, &checked(&from)?, &checked(&to)?).await?,
        Action::Delete { path } => {
            let path = checked(&path)?;
            session.trash(&path).await?;
            Output::text(format!("Moved {path} to the workspace trash."))
        }
        Action::Tags { tag } => tags(session, tag),
        Action::Rules => {
            let file = session.settings().rules.file;
            match session.house_rules().await? {
                Some(rules) => Output::text(format!(
                    "The documentation rules of this workspace, from {file}:\n\n{rules}\n\n{WRITING}\
Where the rules above say how documents are written, they come first."
                )),
                None => Output::text(format!(
                    "This workspace has no documentation rules. An administrator names the file that holds them in Settings, Files.\n\n{WRITING}"
                )),
            }
        }
        Action::Similar { path, limit } => similar(session, &checked(&path)?, limit).await?,
        Action::DailyNote => {
            let (path, created) = session.daily().await?;
            Output::text(if created {
                format!("Created today's daily note: {path}.")
            } else {
                format!("Today's daily note is {path}.")
            })
        }
        Action::CreateMinutes { path } => {
            let note = session.minutes(&checked(&path)?).await?;
            Output::text(format!("Meeting minutes are in {note}."))
        }
        Action::GatherMinutes {
            path,
            part,
            folder,
            overwrite,
        } => {
            let (path, folder) = (checked(&path)?, folder_arg(&folder)?);
            let gathered = gathered(session, &path, part, &folder)?;
            let written = write_note(session, &path, &gathered.markdown, overwrite).await?;
            Output::text(format!(
                "{} {}",
                written.text,
                found(&gathered, part, &folder)
            ))
        }
        Action::ExportNote {
            path,
            format,
            destination,
            overwrite,
        } => {
            let note = checked(&path)?;
            let destination = destination.as_deref().map(checked).transpose()?;
            let entry = session
                .save_export(&note, format, destination.as_deref(), overwrite)
                .await?;
            Output::with(
                format!(
                    "Exported {note} as {} to {}.",
                    format.extension(),
                    entry.path
                ),
                to_json(&entry),
            )
        }
        Action::CreateDocument {
            path,
            format,
            markdown,
            overwrite,
        } => {
            let entry = session
                .create_document(&checked(&path)?, format, &markdown, overwrite)
                .await?;
            Output::with(format!("Created {}.", entry.path), to_json(&entry))
        }
        Action::CreateSpreadsheet {
            path,
            sheets,
            overwrite,
        } => {
            let entry = session
                .create_spreadsheet(&checked(&path)?, &sheets, overwrite)
                .await?;
            Output::with(format!("Created {}.", entry.path), to_json(&entry))
        }
        Action::PluginCall { tool, arguments } => {
            let (live, offered) = crate::plugins::tools::find(state, session, &tool).await?;
            // A tool an agent of a plugin keeps to itself is not listed, and not called.
            if offered.owned {
                return Err(Error::not_found(format!(
                    "no plugin that is switched on in this workspace has a tool `{tool}`"
                ))
                .into());
            }
            let may_write = who
                .caller
                .in_workspace(&session.id())
                .is_some_and(|access| access >= Access::Write);
            if offered.writes() && !may_write {
                return Err(ApiError::forbidden(format!(
                    "{tool} changes data and this connection is read-only"
                )));
            }
            Output::text(
                crate::plugins::tools::call(state, session, &live, &offered, arguments).await?,
            )
        }
    })
}

/// `request_upload`: a session for a file too large for `upload_file`, and how to send its bytes.
async fn request_upload(
    state: &AppState,
    who: &Who,
    session: &Arc<Session>,
    path: &str,
    size: u64,
) -> Result<Output, ApiError> {
    let offer = uploads::start(
        state,
        session,
        &who.caller.actor,
        uploads::Request {
            name: paths::name(path).to_owned(),
            dir: Some(paths::parent(path).to_owned()),
            size,
            direct: true,
        },
        &who.origin,
    )
    .await?;
    let id = &offer.id;
    let text = if offer.mode == "direct" {
        format!(
            "Send {path} ({size} bytes) to the address below in one request; curl streams the file with -T:\n  curl -sS -T <file> '{}'\nThe address takes this one file, of exactly this size, for 30 minutes. Then call finish_upload with upload_id {id}.",
            offer.url
        )
    } else {
        let part = uploads::CHUNK;
        format!(
            "Send {path} ({size} bytes) in parts of {part} bytes, in order, each to the address below with the offset of its first byte. In a shell:\n  f=<file>; u='{}'; o=0\n  while [ \"$o\" -lt {size} ]; do dd if=\"$f\" bs={part} skip=$((o/{part})) count=1 2>/dev/null | curl -sS -X PUT --data-binary @- \"$u?offset=$o\"; o=$((o+{part})); done\nA part sent at the wrong offset is answered 409 with {{\"received\": n}}: go on from n. The address works for 30 minutes. When all bytes are in place, call finish_upload with upload_id {id}.",
            offer.url
        )
    };
    Ok(Output::with(text, offer.json()))
}

/// `finish_upload`: stores the file of a session whose bytes were sent.
async fn finish_upload(
    state: &AppState,
    who: &Who,
    session: &Arc<Session>,
    upload_id: &str,
) -> Result<Output, ApiError> {
    let stored = uploads::finish(state, session, &who.caller.actor.id, upload_id).await?;
    Ok(Output::with(
        stored_text(&stored.path, stored.size),
        to_json(&stored),
    ))
}

/// The `size` argument: a whole number of bytes.
fn size_arg(args: &Map<String, Value>) -> Result<u64, String> {
    args.get("size")
        .and_then(Value::as_u64)
        .ok_or_else(|| "`size` must be a whole number of bytes".to_string())
}

/// A path from a caller: relative to the workspace, normalised, never escaping it.
fn checked(path: &str) -> otake_core::Result<String> {
    if path.starts_with('/') {
        return Err(Error::invalid(format!(
            "'{path}' is absolute: give the path inside the workspace, without a leading '/'"
        )));
    }
    if path.split('/').any(|part| part == "..") {
        return Err(Error::invalid(format!(
            "'{path}' contains '..': paths stay inside the workspace"
        )));
    }
    paths::normalize_entry(path)
}

/// The folder argument: empty is the workspace root.
fn folder_arg(folder: &str) -> otake_core::Result<String> {
    if folder.trim().is_empty() {
        Ok(String::new())
    } else {
        checked(folder)
    }
}

async fn search(
    session: &Session,
    query: &str,
    mode: SearchMode,
    limit: usize,
) -> Result<Output, ApiError> {
    let answer = session.search(query, mode, limit).await?;
    let mut text = String::new();
    if answer.degraded {
        text.push_str(
            "The knowledge engine is not ready, so a plain text scan answered: results match words only.\n\n",
        );
    }
    if answer.hits.is_empty() {
        text.push_str(&format!("No matches for \"{query}\"."));
    } else {
        text.push_str(&hit_blocks(&answer.hits));
    }
    Ok(Output::with(text, to_json(&answer)))
}

fn read(session: &Session, path: &str, from: usize, max: usize) -> Result<Output, ApiError> {
    if Kind::of(path) == Kind::Note {
        let doc = session.read_note(path)?;
        Ok(note_output(&doc, from, max))
    } else {
        attachment(&session.meta(path)?, from, max)
    }
}

/// Most headings a notice lists.
const MOST_HEADINGS: usize = 40;

/// What a notice says about the rest of a text: its headings from character `from` on and
/// the character each starts at, so that a reader goes straight to the part it needs. The
/// decisions of a meeting stand near the end of its minutes; a reader that is told only
/// "there is more" tends to stop at the first part. Empty for a text without headings.
fn headings_from(text: &str, from: usize) -> String {
    let headings = otake_core::markdown::parse(text).headings;
    if headings.is_empty() {
        return String::new();
    }
    // Where every heading's line starts, in characters.
    let mut starts = Vec::with_capacity(headings.len());
    let mut wanted = headings.iter().peekable();
    let mut at = 0;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        let Some(heading) = wanted.peek() else {
            break;
        };
        if heading.line == index + 1 {
            starts.push((at, *heading));
            wanted.next();
        }
        at += line.chars().count();
    }
    let rest: Vec<_> = starts.into_iter().filter(|(at, _)| *at >= from).collect();
    // The parts of the document; what stands under them only when it has no parts.
    let parts: Vec<_> = rest.iter().filter(|(_, h)| h.level <= 2).collect();
    let listed: Vec<_> = if parts.is_empty() {
        rest.iter().collect()
    } else {
        parts
    };
    if listed.is_empty() {
        return String::new();
    }
    let mut out = String::from(" Headings in what follows, each with the character it starts at:");
    for (at, heading) in listed.iter().take(MOST_HEADINGS) {
        let (title, _) = prefix(&heading.text, 60);
        out.push_str(&format!(" \"{title}\" {at};"));
    }
    out.pop();
    if listed.len() > MOST_HEADINGS {
        out.push_str(&format!(", and {} more", listed.len() - MOST_HEADINGS));
    }
    out.push('.');
    out
}

/// A part of a text: at most `max` characters from character `from`, and the notice that
/// says which characters these are and where the text goes on. The whole text has no notice.
pub(crate) fn excerpt(text: &str, from: usize, max: usize) -> String {
    let total = text.chars().count();
    if from >= total && from > 0 {
        return format!("[Nothing from character {from}: the text has {total} characters.]");
    }
    let start = text
        .char_indices()
        .nth(from)
        .map_or(text.len(), |(at, _)| at);
    let (mut kept, cut) = prefix(&text[start..], max);
    if cut {
        if let Some(line_end) = kept.rfind('\n') {
            if kept[line_end..].chars().count() <= LINE_REACH && line_end > 0 {
                kept = &kept[..=line_end];
            }
        }
    }
    let end = from + kept.chars().count();
    match (from, end < total) {
        (0, false) => kept.to_owned(),
        (_, true) => format!(
            "{kept}\n\n[Part: characters {from} to {end} of {total}. Read again with `from` {end} for what follows, or search for the passage you need.{}]",
            headings_from(text, end)
        ),
        (_, false) => {
            format!("{kept}\n\n[Part: characters {from} to {end} of {total}, the end of the text.]")
        }
    }
}

fn history(session: &Session, path: &str, limit: usize) -> Result<Output, ApiError> {
    let revisions = session.history(path, limit)?;
    if revisions.is_empty() {
        return Ok(Output::text(format!(
            "No changes of {path} are recorded: it has not changed since history began."
        )));
    }
    let lines: Vec<String> = revisions
        .iter()
        .map(|revision| {
            let when = chrono::DateTime::from_timestamp_millis(revision.time)
                .map_or_else(String::new, |time| {
                    time.format("%Y-%m-%d %H:%M").to_string()
                });
            let who = revision
                .by
                .as_ref()
                .map_or("outside Otake", |by| by.name.as_str());
            let what = to_json(&revision.action);
            let what = what.as_str().unwrap_or("changed");
            match &revision.from {
                Some(from) => format!("- {when}  {who}  {what} (from {from})"),
                None => format!("- {when}  {who}  {what}"),
            }
        })
        .collect();
    Ok(Output::with(
        format!(
            "Changes of {path}, newest first (UTC):\n{}",
            lines.join("\n")
        ),
        json!({"revisions": to_json(&revisions)}),
    ))
}

fn note_output(doc: &NoteDoc, from: usize, max: usize) -> Output {
    let header = format!(
        "Path: {}\nKind: note\nTitle: {}\nTags: {}\n\n",
        doc.path,
        flat(&doc.meta.title),
        tags_line(&doc.meta.tags),
    );
    let trailer = trailer(&doc.meta);
    // The note is cut, never the links and backlinks after it.
    let room = MAX_RESULT_CHARS
        .saturating_sub(header.chars().count() + trailer.chars().count() + NOTICE_ROOM)
        .min(max);
    let body = match short_minutes(&doc.content, from, room) {
        Some(short) => short,
        None => excerpt(&doc.content, from, room),
    };
    Output::text(format!("{header}{body}{trailer}"))
}

/// How many parts the short form of long minutes may take: the tables of a long meeting
/// (decisions, action items, risks, requirements) are two thirds of its minutes, and they
/// are what the reader came for.
pub(crate) const SHORT_PARTS: usize = 4;

/// Long minutes read from their start, at a glance: every part, without what stands under
/// its third-level headings (the discussion of each topic, the diagrams), and where each of
/// those starts.
///
/// The decisions, the action items and the open points of a meeting stand after the
/// discussion, in the last third of the text. A reader that takes one part of each of
/// eight minutes sees none of them, and reports as undecided what a meeting settled. The
/// short form is what one reading of each has to give. `None` when the text is not minutes,
/// fits into `room` whole, is not read from its start, or has too much left even so.
fn short_minutes(content: &str, from: usize, room: usize) -> Option<String> {
    let total = content.chars().count();
    if from != 0 || total <= room {
        return None;
    }
    let note = otake_core::markdown::parse(content);
    if note.properties.get("type").map(String::as_str) != Some("minutes") {
        return None;
    }
    let mut headings = note.headings.iter().peekable();
    let mut short = String::with_capacity(room);
    let mut left_out = Vec::new();
    let (mut at, mut under) = (0, false);
    for (index, line) in content.split_inclusive('\n').enumerate() {
        let heading = headings.next_if(|heading| heading.line == index + 1);
        if let Some(heading) = heading {
            under = heading.level > 2;
            if under {
                left_out.push((at, heading));
            }
        }
        if heading.is_some() || !under {
            short.push_str(line);
        }
        at += line.chars().count();
    }
    if left_out.is_empty() || short.chars().count() > room * SHORT_PARTS {
        return None;
    }
    let mut notice = format!(
        "\n\n[The short form of long minutes: every part, without what stands under its {} \
third-level headings (the discussion of each topic, the diagrams). It holds the tables of the meeting: \
what it decided, what it asked for where the minutes have a table of requirements, and what it left \
open. How a process runs, the figures named and what the tables do not hold stand under those headings: \
a request about them is answered only after they are read. The whole text has {total} \
characters. To read one of them in full, read again with `from` set to the character it starts at:",
        left_out.len()
    );
    for (at, heading) in left_out.iter().take(MOST_HEADINGS) {
        let (title, _) = prefix(&heading.text, 60);
        notice.push_str(&format!(" \"{title}\" {at};"));
    }
    notice.pop();
    if left_out.len() > MOST_HEADINGS {
        notice.push_str(&format!(
            ", and {} more after it",
            left_out.len() - MOST_HEADINGS
        ));
    }
    notice.push_str(".]");
    Some(format!("{}{notice}", short.trim_end()))
}

fn attachment(meta: &FileMeta, from: usize, max: usize) -> Result<Output, ApiError> {
    if meta.kind == Kind::Folder {
        return Err(Error::invalid(format!(
            "{} is a folder: use list to see what it holds",
            meta.path
        ))
        .into());
    }
    let mut header = format!("Path: {}\nKind: {}\n", meta.path, kind_name(meta.kind));
    let trailer = trailer(meta);
    let body = match &meta.media {
        None => format!("{} has no text Otake can read.", meta.path),
        Some(media) => match (&media.text, &media.error) {
            (Some(text), _) => {
                if let Some(model) = &media.model {
                    header.push_str(&format!("Text from: {model}\n"));
                }
                let room = MAX_RESULT_CHARS
                    .saturating_sub(header.chars().count() + trailer.chars().count() + NOTICE_ROOM)
                    .min(max);
                excerpt(text, from, room)
            }
            (None, Some(error)) => format!(
                "{} has not been processed (media status: {}): {error}",
                meta.path, media.status
            ),
            (None, None) => format!(
                "{} has not been processed (media status: {}).",
                meta.path, media.status
            ),
        },
    };
    Ok(Output::text(format!("{header}\n{body}{trailer}")))
}

/// Links out (notes only) and backlinks, each a section of the answer.
fn trailer(meta: &FileMeta) -> String {
    let mut sections = Vec::new();
    if meta.kind == Kind::Note {
        let links: Vec<String> = meta
            .links
            .iter()
            .map(|link| {
                let bang = if link.embed { "!" } else { "" };
                let alias = link
                    .display
                    .as_ref()
                    .map(|display| format!("|{display}"))
                    .unwrap_or_default();
                let target = link.resolved.as_deref().unwrap_or("not found");
                format!(
                    "- {bang}[[{}{alias}]] -> {target} (line {})",
                    link.target, link.line
                )
            })
            .collect();
        sections.push(section("Links out", links));
    }
    let backlinks: Vec<String> = meta
        .backlinks
        .iter()
        .map(|backlink| {
            format!(
                "- {} - {} (line {}): {}",
                backlink.path,
                flat(&backlink.title),
                backlink.line,
                flat(&backlink.context),
            )
        })
        .collect();
    sections.push(section("Backlinks", backlinks));
    format!("\n\n{}", sections.join("\n\n"))
}

fn section(title: &str, lines: Vec<String>) -> String {
    if lines.is_empty() {
        format!("{title}: none")
    } else {
        format!("{title}:\n{}", lines.join("\n"))
    }
}

/// Most folders named to someone who asked for one that is not there.
const NEAR_FOLDERS: usize = 5;

/// What is said when `asked` is no folder: with the folders it may have meant. A model asked
/// for "folder 05" lists `05`, and then concluded that the folder was missing while it was
/// there under its whole name.
fn no_folder(entries: &[Value], asked: &str) -> String {
    let wanted = asked.trim_matches('/').to_lowercase();
    let (parent, start) = match wanted.rsplit_once('/') {
        Some((parent, start)) => (format!("{parent}/"), start),
        None => (String::new(), wanted.as_str()),
    };
    let near: Vec<&str> = entries
        .iter()
        .filter(|entry| entry["kind"] == "folder")
        .filter_map(|entry| entry["path"].as_str())
        .filter(|path| {
            let path = path.to_lowercase();
            path.strip_prefix(parent.as_str())
                .is_some_and(|name| !name.contains('/') && name.starts_with(start))
        })
        .take(NEAR_FOLDERS)
        .collect();
    if start.is_empty() || near.is_empty() {
        return format!("no folder {asked}");
    }
    format!(
        "no folder {asked}. A folder is asked for by its whole name. These start that way: {}",
        near.join("; ")
    )
}

fn list(session: &Session, folder: &str) -> Result<Output, ApiError> {
    let tree = session.tree();
    let entries: &[Value] = tree["entries"]
        .as_array()
        .map_or(&[], |items| items.as_slice());
    if !folder.is_empty()
        && !entries
            .iter()
            .any(|entry| entry["path"] == folder && entry["kind"] == "folder")
    {
        return Err(Error::not_found(no_folder(entries, folder)).into());
    }
    let prefix = if folder.is_empty() {
        String::new()
    } else {
        format!("{folder}/")
    };
    let mut lines = Vec::new();
    for entry in entries {
        let Some(path) = entry["path"].as_str() else {
            continue;
        };
        let Some(rest) = path.strip_prefix(prefix.as_str()) else {
            continue;
        };
        // The folder itself is the heading, not an entry below it.
        if rest.is_empty() {
            continue;
        }
        let depth = rest.matches('/').count();
        let name = rest.rsplit('/').next().unwrap_or(rest);
        let label = match entry["kind"].as_str().unwrap_or("other") {
            "folder" => format!("{name}/"),
            "note" => name.to_string(),
            other => format!("{name} ({other})"),
        };
        lines.push(format!("{}{label}", "  ".repeat(depth)));
    }
    let heading = if folder.is_empty() {
        "Folder: / (workspace root)".to_string()
    } else {
        format!("Folder: {folder}")
    };
    let body = if lines.is_empty() {
        "(empty)".to_string()
    } else {
        lines.join("\n")
    };
    Ok(Output::text(format!("{heading}\n{body}")))
}

/// The rows of `part` from the minutes under `folder`, as the note `path` would hold them now.
/// Refused when no minutes there have such rows: an empty list is not worth a note.
pub(crate) fn gathered(
    session: &Session,
    path: &str,
    part: Part,
    folder: &str,
) -> otake_core::Result<Gathered> {
    let gathered = session.gather(part, folder, paths::stem(paths::name(path)))?;
    if gathered.rows == 0 {
        return Err(Error::not_found(found(&gathered, part, folder)));
    }
    Ok(gathered)
}

/// What a gathering found, in a sentence a model can pass on.
pub(crate) fn found(gathered: &Gathered, part: Part, folder: &str) -> String {
    let place = match folder {
        "" => "the workspace".to_owned(),
        folder => folder.to_owned(),
    };
    let mut line = match gathered.rows {
        0 => format!("No minutes under {place} have rows of {}.", part.words()),
        rows => format!(
            "{rows} rows of {} from {} minutes under {place}.",
            part.words(),
            gathered.minutes
        ),
    };
    if !gathered.without.is_empty() {
        line.push_str(&format!(
            " Minutes without a table of {}: {}.",
            part.words(),
            gathered.without.join(", ")
        ));
    }
    line
}

async fn write_note(
    session: &Session,
    path: &str,
    content: &str,
    overwrite: bool,
) -> Result<Output, ApiError> {
    if session.workspace().exists(path) {
        if !overwrite {
            return Err(Error::Conflict(format!(
                "{path} already exists: pass overwrite: true to replace it, or use append_note to add to it"
            ))
            .into());
        }
        session.write_note(path, content, None).await?;
        Ok(Output::text(format!("Replaced {path}.")))
    } else {
        session.create_note(path, content).await?;
        Ok(Output::text(format!("Created {path}.")))
    }
}

async fn append_note(session: &Session, path: &str, addition: &str) -> Result<Output, ApiError> {
    if session.workspace().exists(path) {
        let doc = session.read_note(path)?;
        // Based on the read's mtime, so an edit made in between is refused, not lost.
        session
            .write_note(path, &join_append(&doc.content, addition), Some(doc.mtime))
            .await?;
    } else {
        session
            .create_note(path, &join_append("", addition))
            .await?;
    }
    Ok(Output::text(format!("Appended to {path}.")))
}

async fn edit_note(session: &Session, path: &str, edits: &[Edit]) -> Result<Output, ApiError> {
    let doc = session.read_note(path)?;
    let (content, replaced) = apply_edits(&doc.content, edits)
        .map_err(|problem| ApiError::invalid(format!("{path} was not changed: {problem}")))?;
    // Based on the read's mtime, so an edit made in between is refused, not lost.
    session.write_note(path, &content, Some(doc.mtime)).await?;
    Ok(Output::text(format!(
        "Edited {path}: {replaced} replacement(s)."
    )))
}

/// `content` after every edit in turn, and how many replacements that took.
/// One edit that does not apply fails them all.
fn apply_edits(content: &str, edits: &[Edit]) -> Result<(String, usize), String> {
    let mut content = content.to_string();
    let mut replaced = 0;
    for (index, edit) in edits.iter().enumerate() {
        let at = index + 1;
        match content.matches(edit.old.as_str()).count() {
            0 => {
                return Err(format!(
                    "edit {at}: `old_text` is not in the note. It must match exactly, spaces and line breaks included: read the note again"
                ))
            }
            1 => content = content.replacen(edit.old.as_str(), &edit.new, 1),
            many if edit.all => {
                content = content.replace(edit.old.as_str(), &edit.new);
                replaced += many - 1;
            }
            many => {
                return Err(format!(
                    "edit {at}: `old_text` occurs {many} times. Add surrounding text until it is unique, or pass replace_all: true"
                ))
            }
        }
        replaced += 1;
    }
    Ok((content, replaced))
}

async fn upload_file(
    session: &Session,
    path: &str,
    source: Source,
    local: bool,
) -> Result<Output, ApiError> {
    let tmp = session.workspace().temp_path()?;
    let written = match source {
        Source::Base64(data) => {
            let compact: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
            match base64::engine::general_purpose::STANDARD.decode(compact) {
                Ok(bytes) => tokio::fs::write(&tmp, bytes).await.map_err(Error::from),
                Err(error) => Err(Error::invalid(format!(
                    "`content_base64` is not standard base64: {error}"
                ))),
            }
        }
        Source::Local(_) if !local => Err(Error::invalid(
            "`source_path` is read by `otake mcp` on the machine that has the file. This connection goes straight to a server: give `content_base64`, or connect through `otake mcp --url`",
        )),
        Source::Local(from) => {
            let from = std::path::Path::new(&from);
            if from.is_absolute() && from.is_file() {
                tokio::fs::copy(from, &tmp)
                    .await
                    .map(|_| ())
                    .map_err(Error::from)
            } else {
                Err(Error::invalid(format!(
                    "{} is not an absolute path of a file on this machine",
                    from.display()
                )))
            }
        }
    };
    let stored = match written {
        Ok(()) => {
            session
                .import_file(&tmp, Some(paths::parent(path)), paths::name(path))
                .await
        }
        Err(error) => Err(error),
    };
    match stored {
        Ok(entry) => Ok(Output::with(
            stored_text(&entry.path, entry.size),
            to_json(&entry),
        )),
        Err(error) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            Err(error.into())
        }
    }
}

fn settings_output(title: &str, view: Value) -> Output {
    let shown = serde_json::to_string_pretty(&view).unwrap_or_default();
    Output::with(format!("{title}:\n{shown}"), view)
}

/// `patch` laid over `base`: objects are merged key by key, anything else replaces.
fn merge(base: &mut Value, patch: Value) {
    match (base, patch) {
        (Value::Object(base), Value::Object(patch)) => {
            for (key, value) in patch {
                merge(base.entry(key).or_insert(Value::Null), value);
            }
        }
        (base, patch) => *base = patch,
    }
}

/// Old content, one blank line, then the addition; the result ends with one newline.
fn join_append(old: &str, addition: &str) -> String {
    let base = old.trim_end();
    let added = addition.trim_matches(['\r', '\n']);
    if base.is_empty() && added.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(base.len() + added.len() + 3);
    if !base.is_empty() {
        out.push_str(base);
        out.push_str(if added.is_empty() { "\n" } else { "\n\n" });
    }
    out.push_str(added);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

async fn rename(session: &Session, from: &str, to: &str) -> Result<Output, ApiError> {
    let (entry, updated) = session.move_entry(from, to).await?;
    Ok(Output::text(format!(
        "Moved {from} to {}; links were updated in {updated} note(s).",
        entry.path
    )))
}

fn tags(session: &Session, tag: Option<String>) -> Output {
    match tag {
        None => {
            let tags = session.tags();
            let lines: Vec<String> = tags
                .as_array()
                .into_iter()
                .flatten()
                .map(|entry| {
                    format!(
                        "#{} ({})",
                        entry["tag"].as_str().unwrap_or(""),
                        entry["count"]
                    )
                })
                .collect();
            let text = if lines.is_empty() {
                "No tags in this workspace.".to_string()
            } else {
                lines.join("\n")
            };
            Output::with(text, json!({"tags": tags}))
        }
        Some(name) => {
            let notes = session.tag_notes(&name);
            let lines: Vec<String> = notes
                .as_array()
                .into_iter()
                .flatten()
                .map(|note| {
                    format!(
                        "{} - {}",
                        note["path"].as_str().unwrap_or(""),
                        flat(note["title"].as_str().unwrap_or(""))
                    )
                })
                .collect();
            let text = if lines.is_empty() {
                format!("No notes have the tag #{name}.")
            } else {
                lines.join("\n")
            };
            Output::with(text, json!({"notes": notes}))
        }
    }
}

async fn similar(session: &Session, path: &str, limit: usize) -> Result<Output, ApiError> {
    let hits = session.similar(path, limit).await?;
    let text = if hits.is_empty() {
        format!(
            "No notes are similar to {path}. The knowledge engine may be unable to compare notes right now."
        )
    } else {
        hit_blocks(&hits)
    };
    Ok(Output::with(text, json!({"hits": to_json(&hits)})))
}

/// One block per hit: where it is, its title, the heading it sits under and a snippet.
fn hit_blocks(hits: &[Hit]) -> String {
    hits.iter()
        .enumerate()
        .map(|(index, hit)| {
            let mut lines = vec![
                format!("{}. {}", index + 1, hit.path),
                format!("   Title: {}", flat(&hit.title)),
            ];
            if hit.kind != Kind::Note {
                lines.push(format!("   Kind: {}", kind_name(hit.kind)));
            }
            if !hit.heading.trim().is_empty() {
                lines.push(format!("   Heading: {}", flat(&hit.heading)));
            }
            if !hit.snippet.trim().is_empty() {
                lines.push(format!("   Snippet: {}", flat(&hit.snippet)));
            }
            lines.join("\n")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Cuts a result that would overflow the limit, saying so and how to get more.
fn fit(text: String, hint: &str) -> String {
    if text.chars().count() <= MAX_RESULT_CHARS {
        return text;
    }
    let (kept, _) = prefix(&text, MAX_RESULT_CHARS - NOTICE_ROOM);
    format!(
        "{kept}\n\n[Cut: the result is longer than {MAX_RESULT_CHARS} characters, so only its start is shown. {hint}]"
    )
}

/// The first `max` characters of `text`, and whether that cut anything off.
fn prefix(text: &str, max: usize) -> (&str, bool) {
    match text.char_indices().nth(max) {
        Some((end, _)) => (&text[..end], true),
        None => (text, false),
    }
}

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn tags_line(tags: &[String]) -> String {
    if tags.is_empty() {
        "none".to_string()
    } else {
        tags.iter()
            .map(|tag| format!("#{tag}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Folder => "folder",
        Kind::Note => "note",
        Kind::Image => "image",
        Kind::Pdf => "pdf",
        Kind::Document => "document",
        Kind::Audio => "audio",
        Kind::Video => "video",
        Kind::Other => "other",
    }
}

fn to_json<T: Serialize + ?Sized>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(access: Access, local: bool) -> Who {
        Who {
            caller: Caller::token(access, "t1", "test"),
            local,
            origin: "https://notes.example".to_owned(),
        }
    }

    fn answer(message: Value) -> Option<Value> {
        answer_to(who(Access::Admin, true), message)
    }

    fn answer_to(who: Who, message: Value) -> Option<Value> {
        match route(message, who.caller.access, &[]) {
            Routed::Answer(answer) => answer,
            Routed::Invoke { .. } => panic!("expected an answer without a tool call"),
        }
    }

    fn init_message(version: &str) -> Value {
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": version}})
    }

    fn error_of(reply: Option<Value>) -> (Value, i64) {
        let reply = reply.expect("an error reply");
        (
            reply["id"].clone(),
            reply["error"]["code"].as_i64().unwrap_or(0),
        )
    }

    fn call(name: &str, arguments: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": name, "arguments": arguments}})
    }

    /// Asked for "folder 05", a model listed `05`, was told there is no such folder and
    /// reported the documents in it as missing. It is now told the folder's whole name.
    #[test]
    fn a_folder_asked_for_by_the_start_of_its_name_is_named_in_full() {
        let entries = [
            json!({"path": "04. Business Process", "kind": "folder"}),
            json!({"path": "05. Custom Requirement", "kind": "folder"}),
            json!({"path": "05. Custom Requirement/03. Functional Specification (FS)", "kind": "folder"}),
            json!({"path": "05. Notes.md", "kind": "note"}),
        ];
        assert_eq!(
            no_folder(&entries, "05"),
            "no folder 05. A folder is asked for by its whole name. These start that way: 05. Custom Requirement"
        );
        assert_eq!(
            no_folder(&entries, "05. custom requirement/03"),
            "no folder 05. custom requirement/03. A folder is asked for by its whole name. These start that way: \
05. Custom Requirement/03. Functional Specification (FS)"
        );
        assert_eq!(no_folder(&entries, "Arsip"), "no folder Arsip");
    }

    #[test]
    fn initialize_agrees_on_a_version_it_speaks() {
        for version in ["2025-06-18", "2025-03-26", "2024-11-05"] {
            let reply = answer(init_message(version)).expect("a reply");
            assert_eq!(reply["result"]["protocolVersion"], version);
        }
    }

    #[test]
    fn initialize_offers_the_latest_version_for_an_unknown_one() {
        let reply = answer(init_message("1999-01-01")).expect("a reply");
        assert_eq!(reply["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(
            reply["result"]["capabilities"]["tools"]["listChanged"],
            false
        );
        assert_eq!(reply["result"]["serverInfo"]["name"], "otake");
        assert!(reply["result"]["instructions"].is_string());
    }

    #[test]
    fn ping_gets_an_empty_result() {
        let reply =
            answer(json!({"jsonrpc": "2.0", "id": "p", "method": "ping"})).expect("a reply");
        assert_eq!(reply["id"], "p");
        assert_eq!(reply["result"], json!({}));
    }

    #[test]
    fn every_tool_has_a_strict_schema_and_its_hints() {
        let reply =
            answer(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).expect("a reply");
        let tools = reply["result"]["tools"].as_array().expect("a tools array");
        assert_eq!(tools.len(), 27);
        for tool in tools {
            assert!(tool["name"].as_str().is_some_and(|name| !name.is_empty()));
            assert!(tool["title"].is_string());
            assert!(tool["description"].is_string());
            assert_eq!(tool["inputSchema"]["type"], "object");
            assert_eq!(tool["inputSchema"]["additionalProperties"], false);
            for hint in ["readOnlyHint", "destructiveHint", "idempotentHint"] {
                assert!(
                    tool["annotations"][hint].is_boolean(),
                    "{hint} of {}",
                    tool["name"]
                );
            }
            // Only what a plugin reaches is outside the workspace, and no plugin is here.
            assert_eq!(
                tool["annotations"]["openWorldHint"], false,
                "{}",
                tool["name"]
            );
        }
        let list_workspaces = tools
            .iter()
            .find(|tool| tool["name"] == "list_workspaces")
            .expect("list_workspaces");
        assert!(list_workspaces["inputSchema"]["properties"]
            .get("workspace")
            .is_none());
    }

    #[test]
    fn unknown_method_is_method_not_found_with_its_id() {
        let reply = answer(json!({"jsonrpc": "2.0", "id": 7, "method": "resources/list"}));
        assert_eq!(error_of(reply), (json!(7), -32601));
    }

    #[test]
    fn malformed_messages_are_invalid_requests() {
        assert_eq!(error_of(answer(json!([]))), (Value::Null, -32600));
        assert_eq!(error_of(answer(json!("ping"))), (Value::Null, -32600));
        assert_eq!(
            error_of(answer(json!({"id": 1, "method": "ping"}))),
            (json!(1), -32600)
        );
        assert_eq!(
            error_of(answer(
                json!({"jsonrpc": "2.0", "id": {}, "method": "ping"})
            )),
            (Value::Null, -32600)
        );
        assert_eq!(
            error_of(answer(json!({"jsonrpc": "2.0", "id": 5}))),
            (json!(5), -32600)
        );
    }

    #[test]
    fn notifications_and_client_responses_get_no_answer() {
        assert!(answer(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
        assert!(answer(json!({"jsonrpc": "2.0", "method": "notifications/unknown"})).is_none());
        assert!(answer(json!({"jsonrpc": "2.0", "method": "ping"})).is_none());
        assert!(answer(json!({"jsonrpc": "2.0", "id": 3, "result": {}})).is_none());
    }

    #[test]
    fn bad_tool_calls_are_invalid_params() {
        let bad = [
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {}}),
            call("no_such_tool", json!({})),
            call("search", json!({"query": "a", "extra": true})),
            call("search", json!({})),
            call("search", json!({"query": "a", "limit": 51})),
            call("search", json!({"query": "a", "mode": "magic"})),
            call("read", json!({})),
            call("read", json!({"path": 3})),
            call("list_workspaces", json!({"workspace": "Notes"})),
            call("export_note", json!({"path": "a.md"})),
            call("export_note", json!({"path": "a.md", "format": "odt"})),
            call(
                "create_document",
                json!({"path": "a.pdf", "format": "xlsx", "markdown": "x"}),
            ),
            call(
                "create_spreadsheet",
                json!({"path": "a.xlsx", "sheets": "Budget"}),
            ),
            call("create_spreadsheet", json!({"path": "a.xlsx"})),
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "ping", "arguments": 3}}),
        ];
        for message in bad {
            let (_, code) = error_of(answer(message.clone()));
            assert_eq!(code, -32602, "{message}");
        }
    }

    #[test]
    fn valid_tool_call_is_parsed_and_an_empty_workspace_means_the_default() {
        match route(
            call(
                "search",
                json!({"workspace": "  ", "query": "plan", "mode": "fts", "limit": 5}),
            ),
            Access::Admin,
            &[],
        ) {
            Routed::Invoke { id, invocation } => {
                assert_eq!(id, json!(9));
                assert!(invocation.workspace.is_none());
                assert!(matches!(
                    invocation.call,
                    Call::Session(Action::Search {
                        mode: SearchMode::Fts,
                        limit: 5,
                        ..
                    })
                ));
            }
            Routed::Answer(_) => panic!("expected a tool call"),
        }
    }

    /// The tools of plugins are tools of this server: listed under their own names with the
    /// workspace as one more argument, hidden from a reader when they write, and called
    /// with everything but the workspace handed on.
    #[test]
    fn the_tools_of_plugins_are_listed_and_called_under_their_own_names() {
        let offered = |name: &str, changes: bool, sync: bool| Offered {
            name: format!("sample_{name}"),
            plugin: "Sample".to_owned(),
            tool: otake_plugin::protocol::Tool {
                name: name.to_owned(),
                description: "Does one thing.".to_owned(),
                schema: json!({"type": "object", "properties": {"n": {"type": "integer"}}}),
                changes,
            },
            sync,
            owned: false,
        };
        let plugins = [
            offered("count", false, false),
            offered("note", true, false),
            offered("sync", false, true),
            // A plugin cannot take the place of a tool of Otake.
            Offered {
                name: "search".to_owned(),
                ..offered("search", false, false)
            },
        ];
        let listed = |access| {
            let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
            match route(list, access, &plugins) {
                Routed::Answer(Some(reply)) => reply["result"]["tools"]
                    .as_array()
                    .expect("the tools")
                    .clone(),
                _ => panic!("expected a list"),
            }
        };
        let names = |tools: &[Value]| -> Vec<String> {
            tools
                .iter()
                .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
                .filter(|name| name.starts_with("sample_"))
                .collect()
        };
        assert_eq!(names(&listed(Access::Read)), ["sample_count"]);
        let writer = listed(Access::Write);
        assert_eq!(
            names(&writer),
            ["sample_count", "sample_note", "sample_sync"]
        );
        assert_eq!(
            writer
                .iter()
                .filter(|tool| tool["name"] == "search")
                .count(),
            1
        );
        let count = writer
            .iter()
            .find(|tool| tool["name"] == "sample_count")
            .expect("the count");
        assert!(count["inputSchema"]["properties"]["workspace"].is_object());
        assert!(count["inputSchema"]["properties"]["n"].is_object());
        assert_eq!(count["annotations"]["openWorldHint"], true);
        assert_eq!(count["annotations"]["readOnlyHint"], true);

        let asked = call("sample_count", json!({"workspace": "Notes", "n": 2}));
        match route(asked, Access::Read, &plugins) {
            Routed::Invoke { invocation, .. } => {
                assert_eq!(invocation.workspace.as_deref(), Some("Notes"));
                match invocation.call {
                    Call::Session(Action::PluginCall { tool, arguments }) => {
                        assert_eq!(tool, "sample_count");
                        assert_eq!(arguments, json!({"n": 2}));
                    }
                    _ => panic!("expected a call of the plugin's tool"),
                }
            }
            Routed::Answer(_) => panic!("expected a tool call"),
        }
        // A sync writes: a connection that only reads is told so.
        match route(call("sample_sync", json!({})), Access::Read, &plugins) {
            Routed::Answer(Some(reply)) => {
                assert_eq!(reply["result"]["isError"], true, "{reply}");
            }
            _ => panic!("expected a refusal"),
        }
    }

    #[test]
    fn paths_stay_inside_the_workspace() {
        assert!(checked("/etc/passwd").is_err());
        assert!(checked("notes/../../outside.md").is_err());
        assert_eq!(checked("notes//a.md").expect("a valid path"), "notes/a.md");
    }

    #[test]
    fn appended_text_is_separated_by_one_blank_line() {
        assert_eq!(join_append("# A\n\n\n", "\n\nB"), "# A\n\nB\n");
        assert_eq!(join_append("", "B"), "B\n");
        assert_eq!(join_append("A", ""), "A\n");
        assert_eq!(join_append("", ""), "");
    }

    #[tokio::test]
    async fn export_and_document_tools_write_files_and_refuse_to_replace_them() {
        let root = tempfile::tempdir().expect("a folder");
        let (state, id, _) = crate::state::testing::served(root.path()).await;
        let session = state.session(&id).await.expect("the session");
        session
            .create_note("Plan.md", "# Plan\n\n| A | B |\n|---|---|\n| x | 2 |\n")
            .await
            .expect("a note");
        let workspace = root.path().join("Notes");

        let exported = handle(
            &state,
            &who(Access::Admin, true),
            call("export_note", json!({"path": "Plan.md", "format": "xlsx"})),
        )
        .await
        .expect("a reply");
        assert_eq!(exported["result"]["isError"], false, "{exported}");
        assert_eq!(exported["result"]["structuredContent"]["path"], "Plan.xlsx");
        assert!(workspace.join("Plan.xlsx").is_file());

        let pdf = handle(
            &state,
            &who(Access::Admin, true),
            call(
                "export_note",
                json!({"path": "Plan.md", "format": "pdf", "destination": "Exports/Plan"}),
            ),
        )
        .await
        .expect("a reply");
        assert_eq!(
            pdf["result"]["structuredContent"]["path"], "Exports/Plan.pdf",
            "{pdf}"
        );

        let refused = handle(
            &state,
            &who(Access::Admin, true),
            call(
                "export_note",
                json!({"path": "Plan.md", "format": "pdf", "destination": "Exports/Plan.pdf"}),
            ),
        )
        .await
        .expect("a reply");
        assert_eq!(refused["result"]["isError"], true);
        assert!(refused["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .contains("overwrite"));

        let document = handle(
            &state,
            &who(Access::Admin, true),
            call("create_document", json!({"path": "Reports/Plan.docx", "format": "docx", "markdown": "# Plan\n\nHello.\n"})),
        )
        .await
        .expect("a reply");
        assert_eq!(document["result"]["isError"], false, "{document}");
        assert!(workspace.join("Reports/Plan.docx").is_file());

        let sheet = handle(
            &state,
            &who(Access::Admin, true),
            call(
                "create_spreadsheet",
                json!({"path": "Budget.xlsx", "sheets": [{"name": "Items", "rows": [["Item"], [1], ["=SUM(A2:A2)"]]}]}),
            ),
        )
        .await
        .expect("a reply");
        assert_eq!(sheet["result"]["isError"], false, "{sheet}");
        assert!(workspace.join("Budget.xlsx").is_file());
    }

    #[test]
    fn a_caller_sees_and_uses_only_what_its_access_allows() {
        let names = |who: Who| -> Vec<String> {
            let reply = answer_to(
                who,
                json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            )
            .expect("a reply");
            reply["result"]["tools"]
                .as_array()
                .expect("tools")
                .iter()
                .map(|tool| tool["name"].as_str().unwrap_or_default().to_owned())
                .collect()
        };
        let reader = names(who(Access::Read, false));
        assert!(reader.contains(&"search".to_owned()) && reader.contains(&"read".to_owned()));
        for hidden in [
            "write_note",
            "edit_note",
            "delete",
            "upload_file",
            "get_settings",
        ] {
            assert!(!reader.contains(&hidden.to_owned()), "{hidden}");
        }
        let writer = names(who(Access::Write, false));
        assert!(writer.contains(&"edit_note".to_owned()));
        assert!(writer.contains(&"create_workspace".to_owned()));
        assert!(!writer.contains(&"update_settings".to_owned()));
        assert_eq!(names(who(Access::Admin, true)).len(), 27);

        // Calling what is hidden is refused in words the model can act on.
        let refused = answer_to(
            who(Access::Read, false),
            call("write_note", json!({"path": "A.md", "content": "x"})),
        )
        .expect("a reply");
        assert_eq!(refused["result"]["isError"], true);
        assert!(refused["result"]["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("read-only")));
        let settings =
            answer_to(who(Access::Write, false), call("get_settings", json!({}))).expect("a reply");
        assert_eq!(settings["result"]["isError"], true);
        assert!(settings["result"]["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("admin")));
    }

    fn edit(old: &str, new: &str, all: bool) -> Edit {
        Edit {
            old: old.into(),
            new: new.into(),
            all,
        }
    }

    #[test]
    fn edits_apply_in_order_and_all_or_nothing() {
        let note = "# Plan\n\n- [ ] ship\n- [ ] ship\nOwner: A\n";
        assert_eq!(
            apply_edits(note, &[edit("Owner: A", "Owner: B", false)]),
            Ok(("# Plan\n\n- [ ] ship\n- [ ] ship\nOwner: B\n".to_owned(), 1))
        );
        // The second edit sees what the first one wrote.
        assert_eq!(
            apply_edits("a b", &[edit("a", "c", false), edit("c b", "done", false)]),
            Ok(("done".to_owned(), 2))
        );
        assert_eq!(
            apply_edits(note, &[edit("- [ ] ship", "- [x] ship", true)]),
            Ok(("# Plan\n\n- [x] ship\n- [x] ship\nOwner: A\n".to_owned(), 2))
        );
        let twice = apply_edits(note, &[edit("- [ ] ship", "- [x] ship", false)]).unwrap_err();
        assert!(twice.contains("occurs 2 times"), "{twice}");
        let missing = apply_edits(
            note,
            &[
                edit("Owner: A", "Owner: B", false),
                edit("nope", "x", false),
            ],
        )
        .unwrap_err();
        assert!(missing.starts_with("edit 2"), "{missing}");
    }

    #[test]
    fn bad_edit_lists_are_invalid_params() {
        for arguments in [
            json!({"path": "A.md"}),
            json!({"path": "A.md", "edits": []}),
            json!({"path": "A.md", "edits": [{"old_text": "a"}]}),
            json!({"path": "A.md", "edits": [{"old_text": "", "new_text": "b"}]}),
            json!({"path": "A.md", "edits": [{"old_text": "a", "new_text": "a"}]}),
            json!({"path": "A.md", "edits": [{"old_text": "a", "new_text": "b", "all": true}]}),
        ] {
            let reply = answer(call("edit_note", arguments.clone()));
            assert_eq!(error_of(reply).1, -32602, "{arguments}");
        }
        let both = answer(call(
            "upload_file",
            json!({"path": "a.png", "content_base64": "eA==", "source_path": "/tmp/a.png"}),
        ));
        assert_eq!(error_of(both).1, -32602);
        let neither = answer(call("upload_file", json!({"path": "a.png"})));
        assert_eq!(error_of(neither).1, -32602);
    }

    #[test]
    fn a_settings_patch_changes_only_what_it_names() {
        let mut settings =
            json!({"media": {"audio": "reference", "video": "reference"}, "llm": {"model": "m"}});
        merge(
            &mut settings,
            json!({"media": {"audio": "advanced"}, "extra": 1}),
        );
        assert_eq!(
            settings,
            json!({"media": {"audio": "advanced", "video": "reference"}, "llm": {"model": "m"}, "extra": 1})
        );
    }

    #[test]
    fn the_bridge_picks_the_workspace_the_server_would() {
        let list = [
            json!({"id": "a1", "name": "Notes"}),
            json!({"id": "b2", "name": "Work"}),
        ];
        assert_eq!(pick_workspace(&list, Some("b2")), Ok("b2".to_owned()));
        assert_eq!(pick_workspace(&list, Some("notes")), Ok("a1".to_owned()));
        assert!(pick_workspace(&list, None).is_err());
        assert!(pick_workspace(&list, Some("Other")).is_err());
        assert_eq!(pick_workspace(&list[..1], None), Ok("a1".to_owned()));
        assert!(pick_workspace(&[], None).is_err());
    }

    #[tokio::test]
    async fn agents_edit_upload_configure_and_create() {
        let root = tempfile::tempdir().expect("a folder");
        let (state, id, _) = crate::state::testing::served(root.path()).await;
        let session = state.session(&id).await.expect("the session");
        session
            .create_note("Plan.md", "# Plan\n\nOwner: A\n")
            .await
            .expect("a note");
        let workspace = root.path().join("Notes");
        let text_of = |reply: &Value| {
            reply["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        };

        let edited = handle(
            &state,
            &who(Access::Admin, true),
            call(
                "edit_note",
                json!({"path": "Plan.md", "edits": [{"old_text": "Owner: A", "new_text": "Owner: B"}]}),
            ),
        )
        .await
        .expect("a reply");
        assert_eq!(edited["result"]["isError"], false, "{edited}");
        assert_eq!(
            std::fs::read_to_string(workspace.join("Plan.md")).expect("the note"),
            "# Plan\n\nOwner: B\n"
        );
        let stale = handle(
            &state,
            &who(Access::Admin, true),
            call(
                "edit_note",
                json!({"path": "Plan.md", "edits": [{"old_text": "Owner: A", "new_text": "Owner: C"}]}),
            ),
        )
        .await
        .expect("a reply");
        assert_eq!(stale["result"]["isError"], true);
        assert!(text_of(&stale).contains("was not changed"), "{stale}");

        // "aGVsbG8=" is "hello"; the second upload of the name gets a number.
        let upload = |who: Who, arguments: Value| {
            let state = state.clone();
            async move {
                handle(&state, &who, call("upload_file", arguments))
                    .await
                    .expect("a reply")
            }
        };
        let stored = upload(
            who(Access::Write, false),
            json!({"path": "files/a.txt", "content_base64": "aGVs\nbG8="}),
        )
        .await;
        assert_eq!(stored["result"]["isError"], false, "{stored}");
        assert_eq!(stored["result"]["structuredContent"]["path"], "files/a.txt");
        assert_eq!(
            std::fs::read(workspace.join("files/a.txt")).expect("the file"),
            b"hello"
        );
        let again = upload(
            who(Access::Write, false),
            json!({"path": "files/a.txt", "content_base64": "aGVsbG8="}),
        )
        .await;
        assert_ne!(again["result"]["structuredContent"]["path"], "files/a.txt");
        let garbage = upload(
            who(Access::Write, false),
            json!({"path": "b.bin", "content_base64": "***"}),
        )
        .await;
        assert_eq!(garbage["result"]["isError"], true);

        // A file of the machine is read only by the process that runs on it.
        let source = root.path().join("outside.bin");
        std::fs::write(&source, b"12345").expect("a source");
        let from = json!({"path": "in/outside.bin", "source_path": source.to_string_lossy()});
        let refused = upload(who(Access::Write, false), from.clone()).await;
        assert_eq!(refused["result"]["isError"], true, "{refused}");
        assert!(!workspace.join("in/outside.bin").exists());
        let local = upload(who(Access::Admin, true), from).await;
        assert_eq!(local["result"]["isError"], false, "{local}");
        assert_eq!(
            std::fs::read(workspace.join("in/outside.bin")).expect("the copy"),
            b"12345"
        );
        let tmp = workspace.join(otake_core::workspace::DATA_DIR).join("tmp");
        assert_eq!(
            std::fs::read_dir(&tmp).map(Iterator::count).unwrap_or(0),
            0,
            "no upload is left half-way"
        );

        let patched = handle(
            &state,
            &who(Access::Admin, true),
            call(
                "update_settings",
                json!({"settings": {"media": {"audio": "advanced"}}}),
            ),
        )
        .await
        .expect("a reply");
        assert_eq!(patched["result"]["isError"], false, "{patched}");
        let view = &patched["result"]["structuredContent"];
        assert_eq!(view["media"]["audio"], "advanced");
        assert_eq!(view["media"]["video"], "reference");
        assert_eq!(session.settings_view()["media"]["audio"], "advanced");
        let unknown = handle(
            &state,
            &who(Access::Admin, true),
            call(
                "update_settings",
                json!({"settings": {"media": {"audio": "loud"}}}),
            ),
        )
        .await
        .expect("a reply");
        assert_eq!(unknown["result"]["isError"], true);

        let created = handle(
            &state,
            &who(Access::Write, false),
            call("create_workspace", json!({"name": "Second"})),
        )
        .await
        .expect("a reply");
        assert_eq!(created["result"]["isError"], false, "{created}");
        assert!(root.path().join("Second").is_dir());
        assert_eq!(state.workspaces().await.len(), 2);

        let not_media = handle(
            &state,
            &who(Access::Write, false),
            call("process_media", json!({"path": "Plan.md"})),
        )
        .await
        .expect("a reply");
        assert_eq!(not_media["result"]["isError"], true);
    }

    #[test]
    fn cuts_never_split_a_character() {
        assert_eq!(prefix("ééé", 2), ("éé", true));
        assert_eq!(prefix("ab", 5), ("ab", false));
    }

    #[test]
    fn long_minutes_are_read_in_their_short_form_first() {
        let talk = "Gudang menjelaskan cara kerja hari ini dengan rinci. ".repeat(30);
        let minutes = format!(
            "---\ntype: minutes\ndate: 2026-04-30\n---\n\n# Notulen gudang\n\n## 1. Pembahasan\n\n\
| No | Topik |\n|---|---|\n| 1 | Penerimaan |\n\n### 1.1 Penerimaan\n\n{talk}\n\n### 1.2 Retur\n\n{talk}\n\n\
## 2. Keputusan\n\n| D-01 | Penerimaan tidak boleh melebihi PO |\n\n## 3. Poin terbuka\n\n- Toleransi timbangan.\n"
        );
        let short = short_minutes(&minutes, 0, 1000).expect("minutes longer than a part");
        // Every part and the title of every topic are there, with what the meeting decided
        // and left open; what was said under a topic is not.
        for kept in [
            "| 1 | Penerimaan |",
            "### 1.1 Penerimaan",
            "### 1.2 Retur",
            "| D-01 | Penerimaan tidak boleh melebihi PO |",
            "- Toleransi timbangan.",
        ] {
            assert!(short.contains(kept), "{kept} is missing: {short}");
        }
        assert!(!short.contains("Gudang menjelaskan"), "{short}");
        // A topic is read in full from the character the notice gives.
        let at = minutes[..minutes.find("### 1.2 Retur").unwrap()]
            .chars()
            .count();
        assert!(short.ends_with(&format!("\"1.2 Retur\" {at}.]")), "{short}");
        assert!(excerpt(&minutes, at, 1000).starts_with("### 1.2 Retur\n\nGudang menjelaskan"));
        // Read on from a character, minutes come as any text does; so does a note that is
        // not minutes, and minutes that fit whole.
        assert_eq!(short_minutes(&minutes, at, 1000), None);
        assert_eq!(
            short_minutes(&minutes.replace("type: minutes", "type: note"), 0, 1000),
            None
        );
        assert_eq!(short_minutes(&minutes, 0, minutes.len()), None);
    }

    #[test]
    fn a_part_of_a_long_text_names_the_headings_that_follow() {
        let filler = "kalimat pengisi é. ".repeat(40);
        let text = format!(
            "# Notulen\n\n## 1. Peserta\n\n{filler}\n\n## 2. Pembahasan\n\n### 2.1 Gudang\n\n{filler}\n\n\
```\n## bukan judul\n```\n\n## 3. Keputusan\n\n{filler}\n"
        );
        let at = |title: &str| text[..text.find(title).unwrap()].chars().count();
        // The parts of the document that follow, not what stands under them, and no line
        // of a code block.
        let first = excerpt(&text, 0, 700);
        assert!(
            first.ends_with(&format!(
                " Headings in what follows, each with the character it starts at: \
\"2. Pembahasan\" {}; \"3. Keputusan\" {}.]",
                at("## 2. Pembahasan"),
                at("## 3. Keputusan")
            )),
            "{first}"
        );
        // The character given is where reading on starts at that heading.
        let decisions = excerpt(&text, at("## 3. Keputusan"), 700);
        assert!(decisions.starts_with("## 3. Keputusan\n"), "{decisions}");
        // A document without parts names what it has.
        let flat = format!("### Satu\n\n{filler}\n\n### Dua\n\n{filler}\n");
        let part = excerpt(&flat, 0, 300);
        assert!(part.contains("starts at: \"Dua\" "), "{part}");
    }

    #[test]
    fn a_long_text_is_read_in_parts_that_join_back_into_it() {
        let text: String = (1..=400)
            .map(|n| format!("| {n} | baris ke-{n} dengan é |\n"))
            .collect();
        let total = text.chars().count();
        assert_eq!(
            excerpt(&text, 0, total),
            text,
            "the whole text has no notice"
        );

        let (mut from, mut joined, mut parts) = (0, String::new(), 0);
        loop {
            let part = excerpt(&text, from, 1000);
            let (body, notice) = part
                .rsplit_once("\n\n[Part: characters ")
                .expect("a part says which characters it holds");
            assert!(body.ends_with('\n'), "a part ends on a line end: {body:?}");
            joined.push_str(body);
            parts += 1;
            let end: usize = notice
                .split(" to ")
                .nth(1)
                .and_then(|rest| rest.split(' ').next())
                .and_then(|end| end.parse().ok())
                .expect("where the part ends");
            assert!(
                notice.starts_with(&format!("{from} to {end} of {total}")),
                "{notice}"
            );
            if notice.contains("the end of the text") {
                break;
            }
            assert!(notice.contains(&format!("`from` {end} ")), "{notice}");
            from = end;
        }
        assert_eq!(joined, text);
        assert!(parts > 5, "{parts} parts");
        assert_eq!(
            excerpt(&text, total + 5, 1000),
            format!(
                "[Nothing from character {}: the text has {total} characters.]",
                total + 5
            )
        );
    }
}
