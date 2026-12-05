//! The HTTP API (see `docs/api.md`) and the routes that serve the web UI.

use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::sse::{self, KeepAlive, Sse};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures_util::{Stream, StreamExt};
use otake_core::adapter::SearchMode;
use otake_core::kind::Kind;
use otake_core::session::Event;
use otake_core::vault::Vault;
use otake_core::Error;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio_stream::wrappers::BroadcastStream;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::state::{AppState, VERSION};

const COOKIE: &str = "otake_session";
const JSON_BODY_LIMIT: usize = 64 * 1024 * 1024;
const WELCOME: &str = "# Welcome to Otake\n\n\
This folder is your vault: every note is a Markdown file in it, and attachments sit next to them.\n\n\
- Link notes with `[[Note name]]`; a link to a note that does not exist yet creates it when clicked.\n\
- Embed files with `![[picture.png]]`, `![[recording.mp3]]`, `![[clip.mp4]]` or `![[paper.pdf]]`. \
Paste or drop a file into a note to add it.\n\
- Tag with `#tags`, find anything with the search tab, jump with the quick switcher (Ctrl/Cmd+O), \
run commands with the palette (Ctrl/Cmd+P).\n\
- The graph view shows how notes connect.\n\n\
Settings decide which knowledge engine indexes the vault and whether images, audio and video are only \
referenced or also described by a multimodal model.\n";

pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> ApiError {
        ApiError {
            status,
            code,
            message: message.into(),
        }
    }

    pub fn no_vault() -> ApiError {
        ApiError::new(StatusCode::CONFLICT, "no_vault", "no vault is open")
    }

    fn locked() -> ApiError {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "locked",
            "this server is bound to one vault",
        )
    }

    fn unauthorized() -> ApiError {
        ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "a valid access token is required",
        )
    }

    fn invalid(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::BAD_REQUEST, "invalid", message)
    }
}

impl From<Error> for ApiError {
    fn from(error: Error) -> ApiError {
        let message = error.to_string();
        match error {
            Error::NotFound(_) => ApiError::new(StatusCode::NOT_FOUND, "not_found", message),
            Error::Invalid(_) => ApiError::invalid(message),
            Error::Conflict(_) => ApiError::new(StatusCode::CONFLICT, "conflict", message),
            Error::Unavailable(_) => {
                ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "unavailable", message)
            }
            Error::Io(e) if e.kind() == std::io::ErrorKind::NotFound => {
                ApiError::new(StatusCode::NOT_FOUND, "not_found", message)
            }
            Error::Internal(_) | Error::Io(_) => {
                tracing::error!("internal error: {message}");
                ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", message)
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({"error": self.code, "message": self.message})),
        )
            .into_response()
    }
}

type Api<T = Json<Value>> = Result<T, ApiError>;
type App = State<Arc<AppState>>;

// ----- authentication ---------------------------------------------------

/// The cookie proves knowledge of the token without containing it.
fn session_value(token: &str) -> String {
    otake_core::sha256_hex(format!("otake-session:{token}").as_bytes())
}

/// Comparison whose duration does not depend on where the inputs differ.
pub(crate) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

fn authorized(headers: &HeaderMap, token: &str) -> bool {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    if bearer.is_some_and(|given| same(given.trim(), token)) {
        return true;
    }
    let expected = session_value(token);
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().strip_prefix(COOKIE)?.strip_prefix('='))
        .any(|given| same(given, &expected))
}

fn session_cookie(token: &str) -> HeaderValue {
    let cookie = format!(
        "{COOKIE}={}; Path=/; HttpOnly; SameSite=Strict; Max-Age=2592000",
        session_value(token)
    );
    HeaderValue::from_str(&cookie).unwrap_or_else(|_| HeaderValue::from_static(""))
}

async fn require_auth(State(state): App, request: Request, next: Next) -> Response {
    if authorized(request.headers(), &state.token) {
        next.run(request).await
    } else {
        ApiError::unauthorized().into_response()
    }
}

async fn session_info(State(state): App, headers: HeaderMap) -> Json<Value> {
    Json(json!({"authenticated": authorized(&headers, &state.token), "version": VERSION}))
}

#[derive(Deserialize)]
struct Login {
    token: String,
}

async fn login(State(state): App, Json(body): Json<Login>) -> Api<Response> {
    if !same(body.token.trim(), &state.token) {
        return Err(ApiError::unauthorized());
    }
    Ok((
        StatusCode::NO_CONTENT,
        [(header::SET_COOKIE, session_cookie(&state.token))],
    )
        .into_response())
}

async fn logout() -> Response {
    let expired =
        HeaderValue::from_static("otake_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0");
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, expired)]).into_response()
}

#[derive(Deserialize)]
struct LaunchQuery {
    token: Option<String>,
    launch: Option<String>,
}

/// Everything outside `/api`: the UI. `/?token=...` trades the token for the
/// session cookie; `/?launch=...` does the same for the one-time code of the
/// window Otake opened itself.
async fn ui(State(state): App, Query(query): Query<LaunchQuery>, uri: Uri) -> Response {
    let by_token = query.token.is_some_and(|t| same(&t, &state.token));
    let by_code = query
        .launch
        .is_some_and(|code| state.redeem_launch_code(&code));
    if by_token || by_code {
        return (
            [(header::SET_COOKIE, session_cookie(&state.token))],
            Redirect::to("/"),
        )
            .into_response();
    }
    crate::assets::serve(&uri)
}

// ----- app and vaults -----------------------------------------------------

async fn app_info(State(state): App) -> Json<Value> {
    let recent: Vec<Value> = state
        .store
        .recent()
        .into_iter()
        .map(|r| {
            let exists = Path::new(&r.path).is_dir();
            json!({"name": r.name, "path": r.path, "last_opened": r.last_opened, "exists": exists})
        })
        .collect();
    Json(json!({
        "version": VERSION,
        "vault": state.vault_info().await,
        "recent": recent,
        "vault_locked": state.vault_locked,
        "home": dirs::home_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into()),
    }))
}

fn unlocked(state: &AppState) -> Result<(), ApiError> {
    if state.vault_locked {
        Err(ApiError::locked())
    } else {
        Ok(())
    }
}

#[derive(Deserialize)]
struct FsQuery {
    path: Option<String>,
}

async fn fs_list(State(state): App, Query(query): Query<FsQuery>) -> Api {
    unlocked(&state)?;
    let start = match query.path.filter(|p| !p.trim().is_empty()) {
        Some(path) => PathBuf::from(path),
        None => dirs::home_dir().unwrap_or_else(|| PathBuf::from("/")),
    };
    let dir = start
        .canonicalize()
        .map_err(|_| Error::not_found(format!("folder not found: {}", start.display())))?;
    let mut dirs: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
        .map_err(Error::from)?
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| Some((entry.file_name().to_str()?.to_string(), entry.path())))
        .filter(|(name, _)| !name.starts_with('.'))
        .collect();
    dirs.sort_by_key(|(name, _)| name.to_lowercase());
    let dirs: Vec<Value> = dirs
        .into_iter()
        .map(|(name, path)| {
            json!({
                "name": name,
                "is_vault": path.join(otake_core::vault::DATA_DIR).is_dir(),
                "path": path.to_string_lossy(),
            })
        })
        .collect();
    Ok(Json(json!({
        "path": dir.to_string_lossy(),
        "parent": dir.parent().map(|p| p.to_string_lossy()),
        "dirs": dirs,
    })))
}

#[derive(Deserialize)]
struct VaultCreate {
    parent: String,
    name: String,
}

async fn vault_create(State(state): App, Json(body): Json<VaultCreate>) -> Api {
    unlocked(&state)?;
    let vault = Vault::create(Path::new(&body.parent), &body.name)?;
    vault.write_text("Welcome.md", WELCOME)?;
    Ok(Json(json!(state.open_vault(vault).await?)))
}

#[derive(Deserialize)]
struct VaultOpen {
    path: String,
}

async fn vault_open(State(state): App, Json(body): Json<VaultOpen>) -> Api {
    unlocked(&state)?;
    Ok(Json(json!(state.open_path(Path::new(&body.path)).await?)))
}

async fn vault_close(State(state): App) -> Api<StatusCode> {
    unlocked(&state)?;
    state.close_vault().await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct PathQuery {
    #[serde(default)]
    path: String,
}

async fn recent_forget(State(state): App, Query(query): Query<PathQuery>) -> Api<StatusCode> {
    unlocked(&state)?;
    state.store.forget(&query.path)?;
    Ok(StatusCode::NO_CONTENT)
}

// ----- settings, status, adapter ------------------------------------------

/// A JSON body that may be absent.
fn optional_json(body: &Bytes) -> Result<Value, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null);
    }
    serde_json::from_slice(body).map_err(|e| ApiError::invalid(format!("invalid JSON body: {e}")))
}

async fn settings_get(State(state): App) -> Api {
    Ok(Json(state.session().await?.settings_view()))
}

async fn settings_put(State(state): App, Json(body): Json<Value>) -> Api {
    Ok(Json(state.session().await?.update_settings(body).await?))
}

async fn llm_test(State(state): App, body: Bytes) -> Api {
    let overrides = optional_json(&body)?;
    Ok(Json(state.session().await?.llm_test(&overrides).await))
}

async fn status(State(state): App) -> Api {
    Ok(Json(state.session().await?.status().await))
}

async fn uteke_probe(State(state): App) -> Api {
    let session = state.session().await?;
    let binary = session.settings_view()["adapter"]["uteke"]["binary"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    Ok(Json(json!(otake_uteke::install::probe(&binary).await)))
}

async fn uteke_install(State(state): App) -> Api {
    let session = state.session().await?;
    let probe = otake_uteke::install::install().await?;
    // The adapter that could not find uteke can start now.
    session.reload_adapter().await;
    Ok(Json(json!(probe)))
}

async fn reindex(State(state): App, body: Bytes) -> Api<StatusCode> {
    let full = optional_json(&body)?["full"].as_bool().unwrap_or(false);
    state.session().await?.reindex(full).await?;
    Ok(StatusCode::ACCEPTED)
}

// ----- files ----------------------------------------------------------------

async fn tree(State(state): App) -> Api {
    Ok(Json(state.session().await?.tree()))
}

async fn note_get(State(state): App, Query(query): Query<PathQuery>) -> Api {
    Ok(Json(json!(state
        .session()
        .await?
        .read_note(&query.path)?)))
}

#[derive(Deserialize)]
struct NoteWrite {
    content: String,
    base_mtime: Option<i64>,
}

async fn note_put(
    State(state): App,
    Query(query): Query<PathQuery>,
    Json(body): Json<NoteWrite>,
) -> Api {
    let session = state.session().await?;
    let (mtime, meta) = session
        .write_note(&query.path, &body.content, body.base_mtime)
        .await?;
    Ok(Json(json!({"mtime": mtime, "meta": meta})))
}

#[derive(Deserialize)]
struct NoteCreate {
    path: String,
    #[serde(default)]
    content: String,
}

async fn note_post(State(state): App, Json(body): Json<NoteCreate>) -> Api {
    Ok(Json(json!(
        state
            .session()
            .await?
            .create_note(&body.path, &body.content)
            .await?
    )))
}

#[derive(Deserialize)]
struct PathBody {
    path: String,
}

async fn folder_post(State(state): App, Json(body): Json<PathBody>) -> Api {
    Ok(Json(json!(
        state.session().await?.create_folder(&body.path).await?
    )))
}

#[derive(Deserialize)]
struct Move {
    from: String,
    to: String,
}

async fn move_post(State(state): App, Json(body): Json<Move>) -> Api {
    let (entry, updated) = state
        .session()
        .await?
        .move_entry(&body.from, &body.to)
        .await?;
    Ok(Json(json!({"entry": entry, "updated_notes": updated})))
}

async fn entry_delete(State(state): App, Query(query): Query<PathQuery>) -> Api<StatusCode> {
    state.session().await?.trash(&query.path).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct UploadQuery {
    dir: Option<String>,
    name: String,
}

async fn upload(State(state): App, Query(query): Query<UploadQuery>, body: Body) -> Api {
    let session = state.session().await?;
    let tmp = session.vault().temp_path()?;
    let stored = async {
        let mut file = tokio::fs::File::create(&tmp).await?;
        let mut chunks = body.into_data_stream();
        while let Some(chunk) = chunks.next().await {
            let chunk = chunk.map_err(|e| Error::invalid(format!("upload interrupted: {e}")))?;
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        drop(file);
        session
            .import_file(&tmp, query.dir.as_deref(), &query.name)
            .await
    }
    .await;
    if stored.is_err() {
        let _ = tokio::fs::remove_file(&tmp).await;
    }
    Ok(Json(json!(stored?)))
}

/// A file's bytes, with `Range` support so audio and video can seek.
async fn raw(State(state): App, Query(query): Query<PathQuery>, request: Request) -> Api<Response> {
    let session = state.session().await?;
    let abs = session.raw_path(&query.path)?;
    let kind = Kind::of(&query.path);
    // Serving a file cannot fail as a service: a missing file is a 404 response.
    let Ok(response) = ServeFile::new(abs).oneshot(request).await;
    let mut response = response.map(Body::new);
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-cache"),
    );
    match kind {
        // The browser's PDF viewer needs to run in the frame.
        Kind::Pdf => {}
        // A vault file must never run script in the UI's origin (an SVG opened directly could).
        Kind::Image | Kind::Audio | Kind::Video => {
            headers.insert(
                header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
            );
        }
        _ => {
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            );
            headers.insert(
                header::CONTENT_DISPOSITION,
                HeaderValue::from_static("attachment"),
            );
        }
    }
    Ok(response)
}

async fn meta(State(state): App, Query(query): Query<PathQuery>) -> Api {
    Ok(Json(json!(state.session().await?.meta(&query.path)?)))
}

#[derive(Deserialize)]
struct Resolve {
    #[serde(default)]
    from: String,
    links: Vec<String>,
}

async fn resolve(State(state): App, Json(body): Json<Resolve>) -> Api {
    Ok(Json(
        state.session().await?.resolve(&body.from, &body.links),
    ))
}

async fn media_process(State(state): App, Json(body): Json<PathBody>) -> Api<StatusCode> {
    state.session().await?.process_media(&body.path)?;
    Ok(StatusCode::ACCEPTED)
}

async fn daily(State(state): App) -> Api {
    let (path, created) = state.session().await?.daily().await?;
    Ok(Json(json!({"path": path, "created": created})))
}

// ----- knowledge ------------------------------------------------------------

#[derive(Deserialize)]
struct SearchQuery {
    #[serde(default)]
    q: String,
    mode: Option<SearchMode>,
    limit: Option<usize>,
}

async fn search(State(state): App, Query(query): Query<SearchQuery>) -> Api {
    let session = state.session().await?;
    let mode = query.mode.unwrap_or(SearchMode::Hybrid);
    Ok(Json(json!(
        session
            .search(&query.q, mode, query.limit.unwrap_or(20))
            .await?
    )))
}

#[derive(Deserialize)]
struct SimilarQuery {
    path: String,
    limit: Option<usize>,
}

async fn similar(State(state): App, Query(query): Query<SimilarQuery>) -> Api {
    let hits = state
        .session()
        .await?
        .similar(&query.path, query.limit.unwrap_or(8))
        .await?;
    Ok(Json(json!({"hits": hits})))
}

async fn tags(State(state): App) -> Api {
    Ok(Json(state.session().await?.tags()))
}

#[derive(Deserialize)]
struct TagQuery {
    name: String,
}

async fn tag(State(state): App, Query(query): Query<TagQuery>) -> Api {
    Ok(Json(state.session().await?.tag_notes(&query.name)))
}

async fn graph(State(state): App) -> Api {
    Ok(Json(json!(state.session().await?.graph())))
}

// ----- events ---------------------------------------------------------------

fn sse_event(name: &'static str, data: Value) -> sse::Event {
    sse::Event::default().event(name).data(data.to_string())
}

fn to_sse(event: Event) -> sse::Event {
    match event {
        Event::Tree => sse_event("tree", json!({})),
        Event::File { path, mtime } => sse_event("file", json!({"path": path, "mtime": mtime})),
        Event::Meta { path } => sse_event("meta", json!({"path": path})),
        Event::Status => sse_event("status", json!({})),
        Event::Vault => sse_event("vault", json!({})),
    }
}

async fn events(State(state): App) -> Sse<impl Stream<Item = Result<sse::Event, Infallible>>> {
    let stream = BroadcastStream::new(state.events.subscribe()).flat_map(|item| {
        let out = match item {
            Ok(event) => vec![to_sse(event)],
            // The client fell behind and missed events: have it reload the lists.
            Err(_) => vec![sse_event("tree", json!({})), sse_event("status", json!({}))],
        };
        futures_util::stream::iter(out.into_iter().map(Ok))
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

pub fn router(state: Arc<AppState>) -> Router {
    let protected = Router::new()
        .route("/api/logout", post(logout))
        .route("/api/app", get(app_info))
        .route("/api/fs", get(fs_list))
        .route("/api/vault/create", post(vault_create))
        .route("/api/vault/open", post(vault_open))
        .route("/api/vault/close", post(vault_close))
        .route("/api/recent", delete(recent_forget))
        .route("/api/settings", get(settings_get).put(settings_put))
        .route("/api/llm/test", post(llm_test))
        .route("/api/status", get(status))
        .route("/api/adapter/uteke/probe", get(uteke_probe))
        .route("/api/adapter/uteke/install", post(uteke_install))
        .route("/api/reindex", post(reindex))
        .route("/api/tree", get(tree))
        .route("/api/note", get(note_get).put(note_put).post(note_post))
        .route("/api/folder", post(folder_post))
        .route("/api/move", post(move_post))
        .route("/api/entry", delete(entry_delete))
        .route(
            "/api/upload",
            post(upload).layer(DefaultBodyLimit::disable()),
        )
        .route("/api/raw", get(raw))
        .route("/api/meta", get(meta))
        .route("/api/resolve", post(resolve))
        .route("/api/media/process", post(media_process))
        .route("/api/daily", post(daily))
        .route("/api/search", get(search))
        .route("/api/similar", get(similar))
        .route("/api/tags", get(tags))
        .route("/api/tag", get(tag))
        .route("/api/graph", get(graph))
        .route("/api/events", get(events))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_auth));

    Router::new()
        .route("/api/session", get(session_info))
        .route("/api/login", post(login))
        .merge(protected)
        .fallback(ui)
        .layer(DefaultBodyLimit::max(JSON_BODY_LIMIT))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_accepts_bearer_or_session_cookie_only() {
        let token = "s3cret";
        let mut headers = HeaderMap::new();
        assert!(!authorized(&headers, token));

        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer s3cret"),
        );
        assert!(authorized(&headers, token));
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer s3cres"),
        );
        assert!(!authorized(&headers, token));

        // The cookie holds a digest, never the token itself.
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("otake_session=s3cret"),
        );
        assert!(!authorized(&headers, token));
        let cookie = format!("theme=dark; {COOKIE}={}", session_value(token));
        headers.insert(header::COOKIE, HeaderValue::from_str(&cookie).unwrap());
        assert!(authorized(&headers, token));
        assert!(!session_cookie(token).to_str().unwrap().contains(token));
    }

    #[test]
    fn launch_code_signs_in_once() {
        let store = otake_core::app::AppStore::at(&std::env::temp_dir().join("otake-no-such-dir"));
        let state = AppState::new("s3cret".into(), false, store);
        // Nothing issued: nothing is accepted, the empty string included.
        assert!(!state.redeem_launch_code(""));
        let code = state.issue_launch_code();
        assert!(!state.redeem_launch_code("wrong"));
        assert!(state.redeem_launch_code(&code));
        assert!(!state.redeem_launch_code(&code));
    }
}
