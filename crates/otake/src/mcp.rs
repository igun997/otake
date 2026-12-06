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
use axum::Json;
use otake_core::adapter::SearchMode;
use otake_core::export::Format;
use otake_core::kind::Kind;
use otake_core::session::{FileMeta, Hit, NoteDoc, Session};
use otake_core::{paths, Error};
use serde::Serialize;
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;

use crate::http::ApiError;
use crate::state::AppState;

const LATEST: &str = "2025-06-18";
const SUPPORTED: &[&str] = &[LATEST, "2025-03-26", "2024-11-05"];
const PROTOCOL_HEADER: &str = "mcp-protocol-version";
const INSTRUCTIONS: &str = "Otake is a knowledge base of Markdown notes and attachments in workspaces \
on this machine, with links, tags, search by meaning and meeting minutes made from recordings. \
Every tool except list_workspaces takes a `workspace` argument (an id or a name), which may be left \
out while exactly one workspace is registered.";

/// Longest tool result given to the model, in characters.
const MAX_RESULT_CHARS: usize = 60_000;
/// Room kept inside that limit for a notice that the result was cut.
const NOTICE_ROOM: usize = 400;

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

/// Name and description of every tool, for `GET /api/mcp`.
pub fn tool_summaries() -> Vec<Value> {
    tools()
        .iter()
        .map(|tool| json!({"name": tool.name, "description": tool.description}))
        .collect()
}

/// One JSON-RPC message in, its response out (`None` for notifications and for
/// responses, which this server never waits for).
pub async fn handle(state: &Arc<AppState>, message: Value) -> Option<Value> {
    match route(message) {
        Routed::Answer(answer) => answer,
        Routed::Invoke { id, invocation } => Some(result_response(
            id,
            tool_result(run(state, invocation).await),
        )),
    }
}

/// `POST /mcp`: Streamable HTTP with plain JSON answers.
pub async fn http(State(state): State<Arc<AppState>>, headers: HeaderMap, body: Bytes) -> Response {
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
                if let Some(answer) = handle(&state, item).await {
                    answers.push(answer);
                }
            }
            if answers.is_empty() {
                StatusCode::ACCEPTED.into_response()
            } else {
                Json(Value::Array(answers)).into_response()
            }
        }
        message => match handle(&state, message).await {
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
pub async fn serve_stdio(state: Arc<AppState>) -> Result<(), String> {
    run_stdio(move |message| {
        let state = state.clone();
        async move { handle(&state, message).await }
    })
    .await
}

/// `otake mcp --url … --token …`: the same stdio protocol, each message sent to `<url>/mcp`.
pub async fn bridge_stdio(url: &str, token: &str) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .build()
        .map_err(|error| format!("cannot start the HTTP client: {error}"))?;
    let bridge = Arc::new(Bridge {
        client,
        endpoint: format!("{}/mcp", url.trim_end_matches('/')),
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

// ----- protocol ---------------------------------------------------------

/// What a message needs: an answer that does not touch a workspace, or a tool
/// call whose arguments have already been checked.
enum Routed {
    Answer(Option<Value>),
    Invoke { id: Value, invocation: Invocation },
}

fn route(message: Value) -> Routed {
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
            json!({"tools": tool_catalogue()}),
        ))),
        "tools/call" => tool_call(reply_id, params),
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

fn tool_call(id: Value, params: &Map<String, Value>) -> Routed {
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
    match parse_call(name, args) {
        Ok(invocation) => Routed::Invoke { id, invocation },
        Err(message) => Routed::Answer(Some(error_response(id, INVALID_PARAMS, &message))),
    }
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
            description: "Read a note's Markdown, or the transcript, description or extracted text of an attachment (image, audio, video, PDF). A note's answer also lists its tags, outgoing links and backlinks.",
            input: schema(true, vec![("path", text(PATH))], &["path"]),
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
    ]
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

fn tool_catalogue() -> Value {
    Value::Array(tools().iter().map(ToolDef::to_json).collect())
}

impl ToolDef {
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
struct Invocation {
    workspace: Option<String>,
    call: Call,
}

enum Call {
    Workspaces,
    Session(Action),
}

impl Call {
    fn hint(&self) -> &'static str {
        match self {
            Call::Workspaces => "Narrow the request.",
            Call::Session(action) => action.hint(),
        }
    }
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
    Similar {
        path: String,
        limit: usize,
    },
    DailyNote,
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
}

impl Action {
    fn hint(&self) -> &'static str {
        match self {
            Action::Read { .. } => {
                "Search for the passage you need: each hit names its heading and a snippet."
            }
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
        "move" => in_workspace(Action::Move {
            from: required_text(args, "from")?,
            to: required_text(args, "to")?,
        }),
        "delete" => in_workspace(Action::Delete {
            path: required_text(args, "path")?,
        }),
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
    Ok(Invocation { workspace, call })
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
struct Output {
    text: String,
    structured: Option<Value>,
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

async fn run(state: &Arc<AppState>, invocation: Invocation) -> Result<Output, ApiError> {
    let hint = invocation.call.hint();
    let Invocation { workspace, call } = invocation;
    let mut output = match call {
        Call::Workspaces => list_workspaces(state).await,
        Call::Session(action) => {
            let session = state.resolve(workspace.as_deref()).await?;
            session_tool(&session, action).await?
        }
    };
    output.text = fit(output.text, hint);
    Ok(output)
}

async fn list_workspaces(state: &AppState) -> Output {
    let workspaces = state.workspaces().await;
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

async fn session_tool(session: &Session, action: Action) -> Result<Output, ApiError> {
    Ok(match action {
        Action::Search { query, mode, limit } => search(session, &query, mode, limit).await?,
        Action::Read { path } => read(session, &checked(&path)?)?,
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
    })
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

fn read(session: &Session, path: &str) -> Result<Output, ApiError> {
    if Kind::of(path) == Kind::Note {
        let doc = session.read_note(path)?;
        Ok(note_output(&doc))
    } else {
        attachment(&session.meta(path)?)
    }
}

fn note_output(doc: &NoteDoc) -> Output {
    let header = format!(
        "Path: {}\nKind: note\nTitle: {}\nTags: {}\n\n",
        doc.path,
        flat(&doc.meta.title),
        tags_line(&doc.meta.tags),
    );
    let trailer = trailer(&doc.meta);
    // The note is cut, never the links and backlinks after it.
    let room = MAX_RESULT_CHARS
        .saturating_sub(header.chars().count() + trailer.chars().count() + NOTICE_ROOM);
    let (body, cut) = prefix(&doc.content, room);
    let notice = if cut {
        format!(
            "\n\n[Cut: the note has {} characters; the first {room} are shown. Search for the passage you need: each hit names its heading and a snippet.]",
            doc.content.chars().count(),
        )
    } else {
        String::new()
    };
    Output::text(format!("{header}{body}{notice}{trailer}"))
}

fn attachment(meta: &FileMeta) -> Result<Output, ApiError> {
    if meta.kind == Kind::Folder {
        return Err(Error::invalid(format!(
            "{} is a folder: use list to see what it holds",
            meta.path
        ))
        .into());
    }
    let mut header = format!("Path: {}\nKind: {}\n", meta.path, kind_name(meta.kind));
    let body = match &meta.media {
        None => format!("{} has no text Otake can read.", meta.path),
        Some(media) => match (&media.text, &media.error) {
            (Some(text), _) => {
                if let Some(model) = &media.model {
                    header.push_str(&format!("Text from: {model}\n"));
                }
                text.clone()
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
    Ok(Output::text(format!("{header}\n{body}{}", trailer(meta))))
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
        return Err(Error::not_found(format!("no folder {folder}")).into());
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

    fn answer(message: Value) -> Option<Value> {
        match route(message) {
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
        assert_eq!(tools.len(), 15);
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
            assert_eq!(tool["annotations"]["openWorldHint"], false);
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
        match route(call(
            "search",
            json!({"workspace": "  ", "query": "plan", "mode": "fts", "limit": 5}),
        )) {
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
            call("export_note", json!({"path": "Plan.md", "format": "xlsx"})),
        )
        .await
        .expect("a reply");
        assert_eq!(exported["result"]["isError"], false, "{exported}");
        assert_eq!(exported["result"]["structuredContent"]["path"], "Plan.xlsx");
        assert!(workspace.join("Plan.xlsx").is_file());

        let pdf = handle(
            &state,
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
            call("create_document", json!({"path": "Reports/Plan.docx", "format": "docx", "markdown": "# Plan\n\nHello.\n"})),
        )
        .await
        .expect("a reply");
        assert_eq!(document["result"]["isError"], false, "{document}");
        assert!(workspace.join("Reports/Plan.docx").is_file());

        let sheet = handle(
            &state,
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
    fn cuts_never_split_a_character() {
        assert_eq!(prefix("ééé", 2), ("éé", true));
        assert_eq!(prefix("ab", 5), ("ab", false));
    }
}
