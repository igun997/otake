//! The HTTP API (see `docs/api.md`) and the routes that serve the web UI.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, FromRequestParts, Path, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::sse::{self, KeepAlive, Sse};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use futures_util::StreamExt;
use otake_core::adapter::SearchMode;
use otake_core::export::Format;
use otake_core::kind::Kind;
use otake_core::pages::Pages;
use otake_core::paths;
use otake_core::session::{Event, Session};
use otake_core::Error;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio_stream::wrappers::BroadcastStream;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::instance::{Access, Role};
use crate::state::{AppEvent, AppState, Caller, Mode, VERSION};

const COOKIE: &str = "otake_session";
const JSON_BODY_LIMIT: usize = 64 * 1024 * 1024;

#[derive(Debug)]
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

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn status(&self) -> StatusCode {
        self.status
    }

    fn unauthorized() -> ApiError {
        ApiError::unauthorized_with("a valid access token is required")
    }

    pub fn unauthorized_with(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::UNAUTHORIZED, "unauthorized", message)
    }

    pub fn forbidden(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::FORBIDDEN, "forbidden", message)
    }

    pub fn invalid(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::BAD_REQUEST, "invalid", message)
    }

    pub fn too_many(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::TOO_MANY_REQUESTS, "too_many", message)
    }

    pub fn too_large(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "too_large", message)
    }

    pub fn not_found(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    pub fn conflict(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::CONFLICT, "conflict", message)
    }

    pub fn unavailable(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "unavailable", message)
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

pub(crate) type Api<T = Json<Value>> = Result<T, ApiError>;
pub(crate) type App = State<Arc<AppState>>;

// ----- authentication ---------------------------------------------------

fn caller(headers: &HeaderMap, state: &AppState) -> Option<Caller> {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    if let Some((caller, _)) = bearer.and_then(|given| state.authenticate(given)) {
        return Some(caller);
    }
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().strip_prefix(COOKIE)?.strip_prefix('='))
        .find_map(|given| state.authenticate_cookie(given))
}

pub fn session_cookie(value: &str) -> HeaderValue {
    let cookie = format!("{COOKIE}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age=2592000");
    HeaderValue::from_str(&cookie).unwrap_or_else(|_| HeaderValue::from_static(""))
}

async fn require_auth(State(state): App, mut request: Request, next: Next) -> Response {
    let path = request.uri().path().to_owned();
    let Some(caller) = caller(request.headers(), &state) else {
        let mut response = ApiError::unauthorized().into_response();
        if path == "/mcp" {
            if let Some(challenge) = crate::oauth::challenge(&state, request.headers()) {
                response
                    .headers_mut()
                    .insert(header::WWW_AUTHENTICATE, challenge);
            }
        }
        return response;
    };
    if let Err(refused) = allowed(&caller, request.method(), &path) {
        return refused.into_response();
    }
    // What this request changes is this caller's doing, in the files' history.
    let actor = caller.actor.clone();
    request.extensions_mut().insert(caller);
    otake_core::history::acting(actor, next.run(request)).await
}

/// The workspace a path below `/api/w/{id}/` belongs to.
fn workspace_of(path: &str) -> Option<&str> {
    path.strip_prefix("/api/w/")?.split('/').next()
}

/// Whether a caller may make this request at all. What a handler needs on
/// top of that (an admin, a token of the server itself) it asks for itself.
fn allowed(caller: &Caller, method: &Method, path: &str) -> Result<(), ApiError> {
    let reads = reads_only(method, path);
    match workspace_of(path) {
        // A workspace that is not the caller's to see does not exist for them.
        Some(id) => match caller.in_workspace(id) {
            None => Err(Error::not_found("no such workspace").into()),
            Some(access) if access >= Access::Write || reads => Ok(()),
            Some(_) if caller.everywhere() => Err(ApiError::forbidden("this token is read-only")),
            Some(_) => Err(ApiError::forbidden(
                "you can read this workspace but not change it",
            )),
        },
        None if caller.everywhere() => {
            if caller.write() || reads {
                Ok(())
            } else {
                Err(ApiError::forbidden("this token is read-only"))
            }
        }
        None if for_members(method, path) => Ok(()),
        None => Err(ApiError::forbidden(
            "only an admin of this Otake can do this",
        )),
    }
}

/// What a read-only token may call: every read, and the few `POST`s that
/// change nothing in a workspace. `/mcp` decides tool by tool.
fn reads_only(method: &Method, path: &str) -> bool {
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return true;
    }
    *method == Method::POST
        && (matches!(path, "/mcp" | "/api/logout" | "/api/oauth/decision")
            || (path.starts_with("/api/w/") && path.ends_with("/resolve")))
}

/// What a member may call outside their workspaces: the app as they see it,
/// their own account and tokens, and what connects their own programs.
/// Everything else there concerns the whole server.
fn for_members(method: &Method, path: &str) -> bool {
    match *method {
        Method::GET | Method::HEAD => matches!(
            path,
            "/api/app"
                | "/api/account"
                | "/api/tokens"
                | "/api/events"
                | "/api/live"
                | "/api/mcp"
                | "/api/requirements"
                | "/api/oauth/request"
        ),
        Method::POST => matches!(
            path,
            "/mcp" | "/api/logout" | "/api/tokens" | "/api/oauth/decision"
        ),
        Method::PUT => matches!(path, "/api/account" | "/api/account/notify"),
        Method::DELETE => path.starts_with("/api/tokens/"),
        _ => false,
    }
}

/// Proof that the request carries an admin token.
pub(crate) struct Admin;

impl<S: Send + Sync> FromRequestParts<S> for Admin {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Admin, ApiError> {
        match parts.extensions.get::<Caller>() {
            Some(caller) if caller.admin() => Ok(Admin),
            _ => Err(ApiError::forbidden("this needs an admin token")),
        }
    }
}

/// Proof that the request carries a token of the server itself, not an
/// account: what concerns every workspace is not a member's to change.
struct Operator;

impl<S: Send + Sync> FromRequestParts<S> for Operator {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Operator, ApiError> {
        match parts.extensions.get::<Caller>() {
            Some(caller) if caller.everywhere() => Ok(Operator),
            _ => Err(ApiError::forbidden(
                "only an admin of this Otake can do this",
            )),
        }
    }
}

/// The session of the workspace a `/api/w/{id}/…` request names.
pub(crate) struct Ws(pub(crate) Arc<Session>);

impl FromRequestParts<Arc<AppState>> for Ws {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &Arc<AppState>) -> Result<Ws, ApiError> {
        // Routes below the workspace may name more parameters than its id.
        let Path(params) = Path::<BTreeMap<String, String>>::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::from(Error::not_found("no such workspace")))?;
        let id = params
            .get("id")
            .ok_or_else(|| ApiError::from(Error::not_found("no such workspace")))?;
        Ok(Ws(state.session(id).await?))
    }
}

fn desktop_only(state: &AppState) -> Result<(), ApiError> {
    match state.mode {
        Mode::Desktop => Ok(()),
        Mode::Server => Err(ApiError::forbidden(
            "a server does not offer this: its workspaces live in its root folder",
        )),
    }
}

async fn session_info(State(state): App, headers: HeaderMap) -> Json<Value> {
    let caller = caller(&headers, &state);
    let instance = state.instance();
    let user = caller
        .as_ref()
        .and_then(Caller::user)
        .and_then(|id| instance.user(id))
        .map(crate::members::me);
    Json(json!({
        "authenticated": caller.is_some(),
        "admin": caller.as_ref().is_some_and(Caller::admin),
        "write": caller.as_ref().is_some_and(Caller::write),
        "mode": state.mode,
        "version": VERSION,
        // People sign in with email here: the sign-in screen shows that first.
        "accounts": !instance.file().users.is_empty(),
        "user": user,
    }))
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
    let cookie = query
        .token
        .and_then(|token| state.authenticate(&token))
        .map(|(_, cookie)| cookie)
        .or_else(|| {
            query
                .launch
                .and_then(|code| state.redeem_launch_code(&code))
        });
    if let Some(cookie) = cookie {
        return (
            [(header::SET_COOKIE, session_cookie(&cookie))],
            Redirect::to("/"),
        )
            .into_response();
    }
    crate::assets::serve(&uri, crate::storage::upload_origin(&state).as_deref())
}

/// A one-time code for one more window of the running desktop app.
async fn launch(State(state): App, _: Admin) -> Api {
    desktop_only(&state)?;
    Ok(Json(json!({"code": state.issue_launch_code()})))
}

// ----- tokens -------------------------------------------------------------

fn token_json(token: &crate::instance::TokenEntry, instance: &crate::instance::Instance) -> Value {
    json!({
        "id": token.id,
        "name": token.name,
        "role": token.role,
        "created": token.created,
        "last_used": token.last_used,
        "oauth": token.oauth.is_some(),
        "owner": token.user.as_deref().and_then(|id| instance.user(id)).map(crate::members::me),
    })
}

/// An admin sees every token, a member their own.
async fn tokens_list(State(state): App, Extension(caller): Extension<Caller>) -> Api {
    let instance = state.instance();
    let mine = caller.user();
    if mine.is_none() && !caller.admin() {
        return Err(ApiError::forbidden("this needs an admin token"));
    }
    Ok(Json(
        instance
            .file()
            .tokens
            .iter()
            .filter(|token| mine.is_none() || token.user.as_deref() == mine)
            .map(|token| token_json(token, &instance))
            .collect(),
    ))
}

#[derive(Deserialize)]
struct TokenCreate {
    name: String,
    role: Role,
}

/// An admin makes tokens of the server itself; a member makes tokens that
/// act as that member.
async fn tokens_create(
    State(state): App,
    Extension(caller): Extension<Caller>,
    Json(body): Json<TokenCreate>,
) -> Api {
    let owner = caller.user();
    match owner {
        None if !caller.admin() => return Err(ApiError::forbidden("this needs an admin token")),
        Some(_) if body.role == Role::Admin => {
            return Err(ApiError::forbidden(
                "a member's token is a device or a read-only token",
            ))
        }
        _ => {}
    }
    let mut instance = state.instance();
    let (entry, secret) = instance.add_token_of(owner, &body.name, body.role, None)?;
    instance.save()?;
    let mut value = token_json(&entry, &instance);
    value["token"] = json!(secret);
    Ok(Json(value))
}

async fn tokens_delete(
    State(state): App,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Api<StatusCode> {
    let mine = caller.user();
    if mine.is_none() && !caller.admin() {
        return Err(ApiError::forbidden("this needs an admin token"));
    }
    let mut instance = state.instance();
    let visible = instance
        .file()
        .tokens
        .iter()
        .any(|token| token.id == id && (mine.is_none() || token.user.as_deref() == mine));
    if !visible {
        return Err(Error::not_found("no such token").into());
    }
    instance.revoke_token(&id)?;
    instance.save()?;
    Ok(StatusCode::NO_CONTENT)
}

// ----- app and workspaces -------------------------------------------------

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

async fn app_info(State(state): App, headers: HeaderMap) -> Json<Value> {
    let desktop = state.mode == Mode::Desktop;
    let caller = caller(&headers, &state);
    let workspaces = match &caller {
        Some(caller) => state.visible(caller).await,
        None => Vec::new(),
    };
    let user = caller
        .as_ref()
        .and_then(Caller::user)
        .and_then(|id| state.instance().user(id).map(crate::members::me));
    Json(json!({
        "version": VERSION,
        "mode": state.mode,
        "admin": caller.as_ref().is_some_and(Caller::admin),
        "write": caller.as_ref().is_some_and(Caller::write),
        "user": user,
        "workspaces": workspaces,
        "home": desktop.then(|| home().to_string_lossy().into_owned()),
        "root": state.root.as_ref().map(|root| root.to_string_lossy().into_owned()),
    }))
}

#[derive(Deserialize)]
struct FsQuery {
    path: Option<String>,
}

async fn fs_list(State(state): App, Query(query): Query<FsQuery>) -> Api {
    desktop_only(&state)?;
    let start = match query.path.filter(|p| !p.trim().is_empty()) {
        Some(path) => PathBuf::from(path),
        None => home(),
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
                "is_workspace": path.join(otake_core::workspace::DATA_DIR).is_dir(),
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
struct WorkspaceCreate {
    name: String,
    parent: Option<String>,
}

async fn workspace_create(
    State(state): App,
    _: Operator,
    Json(body): Json<WorkspaceCreate>,
) -> Api {
    let created = state
        .create_workspace(&body.name, body.parent.as_deref(), true)
        .await?;
    Ok(Json(json!(created)))
}

#[derive(Deserialize)]
struct WorkspaceOpen {
    path: String,
}

async fn workspace_open(State(state): App, Json(body): Json<WorkspaceOpen>) -> Api {
    desktop_only(&state)?;
    Ok(Json(json!(
        state.open_folder(FsPath::new(&body.path)).await?
    )))
}

async fn workspace_forget(State(state): App, _: Admin, Path(id): Path<String>) -> Api<StatusCode> {
    state.forget(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn workspace_close(
    State(state): App,
    _: Operator,
    Path(id): Path<String>,
) -> Api<StatusCode> {
    state.workspace_info(&id).await?;
    state.close(&id).await;
    Ok(StatusCode::NO_CONTENT)
}

// ----- requirements -------------------------------------------------------

async fn requirements_list(State(state): App) -> Json<Value> {
    Json(Value::Array(crate::requirements::list(&state).await))
}

async fn requirement_install(
    State(state): App,
    _: Admin,
    Path(id): Path<String>,
    body: Bytes,
) -> Api<StatusCode> {
    let model = optional_json(&body)?["model"].as_str().map(str::to_owned);
    crate::requirements::start(&state, &id, model).await?;
    Ok(StatusCode::ACCEPTED)
}

// ----- connections --------------------------------------------------------

async fn connections_list(State(state): App) -> Json<Value> {
    Json(Value::Array(state.connections()))
}

/// A server to connect to, and how to sign in there: an account's email and
/// password, or an access token.
#[derive(Deserialize)]
struct ConnectionCreate {
    url: String,
    token: Option<String>,
    email: Option<String>,
    password: Option<String>,
    name: Option<String>,
}

async fn connections_create(
    State(state): App,
    _: Admin,
    Json(body): Json<ConnectionCreate>,
) -> Api {
    let token =
        match (body.token, body.email, body.password) {
            (Some(token), _, _) if !token.trim().is_empty() => token,
            (_, Some(email), Some(password)) => {
                otake_core::remote::Server::sign_in(&body.url, &email, &password, &device_name())
                    .await
                    .map_err(|e| match e {
                        Error::Invalid(message) if message.contains("wrong email or password") => {
                            ApiError::unauthorized_with(message)
                        }
                        other => other.into(),
                    })?
            }
            _ => return Err(ApiError::invalid(
                "give the email and password of your account on that server, or an access token",
            )),
        };
    Ok(Json(
        state
            .add_connection(&body.url, &token, body.name.as_deref())
            .await?,
    ))
}

async fn connections_delete(
    State(state): App,
    _: Admin,
    Path(id): Path<String>,
) -> Api<StatusCode> {
    state.remove_connection(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ConnectionMove {
    url: String,
}

/// The server of a connection moved to another address.
async fn connections_move(
    State(state): App,
    _: Admin,
    Path(id): Path<String>,
    Json(body): Json<ConnectionMove>,
) -> Api {
    Ok(Json(state.move_connection(&id, &body.url).await?))
}

/// What this machine is called, for the token a server gives it.
fn device_name() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_else(|| "desktop".into())
}

async fn connection_workspaces(State(state): App, Path(id): Path<String>) -> Api {
    Ok(Json(json!(state.server(&id)?.workspaces().await?)))
}

/// What the admin of a server may do there from this Otake: read who is signed in, and manage
/// the server's members, mail and storage. Nothing else is passed on.
fn relayed(method: &Method, segments: &[&str]) -> bool {
    matches!(
        (method.as_str(), segments),
        ("GET", ["api", "app"])
            | ("GET" | "PUT", ["api", "mail" | "storage"])
            | ("POST", ["api", "mail", "test"])
            | ("POST", ["api", "storage", "test" | "cors"])
            | ("GET", ["api", "w", _, "members"])
            | ("POST", ["api", "w", _, "members", "invite"])
            | ("POST", ["api", "w", _, "members", "invite", _, "resend"])
            | ("DELETE", ["api", "w", _, "members", "invite", _])
            | ("PUT" | "DELETE", ["api", "w", _, "members", _])
            | ("POST", ["api", "w", _, "members", _, "reset"])
    )
}

/// Passes a call of this Otake's admin on to a server it is connected to, with the sign-in
/// kept for that server, and answers what the server answered. The token never leaves for
/// anywhere but its server.
async fn connection_relay(
    State(state): App,
    _: Admin,
    Path((id, path)): Path<(String, String)>,
    method: Method,
    body: Bytes,
) -> Result<Response, ApiError> {
    let segments: Vec<&str> = path.split('/').collect();
    if !relayed(&method, &segments) {
        return Err(Error::not_found("this is not something Otake asks a server").into());
    }
    let body = optional_json(&body)?;
    let server = state.server(&id)?;
    let (status, answer) = server
        .relay(
            method.as_str(),
            &segments,
            (!body.is_null()).then_some(&body),
        )
        .await?;
    // 401 here would read as "this Otake's own token is wrong".
    if status == 401 {
        return Err(Error::conflict(format!(
            "{} no longer takes the sign-in kept for it: remove the server and connect again",
            server.name
        ))
        .into());
    }
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    Ok(if answer.is_null() {
        status.into_response()
    } else {
        (status, Json(answer)).into_response()
    })
}

#[derive(Deserialize)]
struct CloneBody {
    workspace: String,
    parent: String,
}

async fn connection_clone(
    State(state): App,
    Path(id): Path<String>,
    Json(body): Json<CloneBody>,
) -> Api {
    desktop_only(&state)?;
    Ok(Json(json!(
        state
            .clone_workspace(&id, &body.workspace, &body.parent)
            .await?
    )))
}

// ----- settings, status ---------------------------------------------------

/// A JSON body that may be absent.
fn optional_json(body: &Bytes) -> Result<Value, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null);
    }
    serde_json::from_slice(body).map_err(|e| ApiError::invalid(format!("invalid JSON body: {e}")))
}

async fn settings_get(Ws(session): Ws) -> Json<Value> {
    Json(session.settings_view())
}

async fn settings_put(Ws(session): Ws, _: Admin, Json(body): Json<Value>) -> Api {
    Ok(Json(session.update_settings(body).await?))
}

async fn llm_test(Ws(session): Ws, _: Operator, body: Bytes) -> Api {
    let overrides = optional_json(&body)?;
    Ok(Json(session.llm_test(&overrides).await))
}

async fn status(State(state): App, Ws(session): Ws) -> Json<Value> {
    let mut value = session.status().await;
    value["storage"] = crate::storage::status(&state, &session);
    Json(value)
}

async fn reindex(Ws(session): Ws, body: Bytes) -> Api<StatusCode> {
    let full = optional_json(&body)?["full"].as_bool().unwrap_or(false);
    session.reindex(full).await?;
    Ok(StatusCode::ACCEPTED)
}

// ----- files --------------------------------------------------------------

#[derive(Deserialize)]
struct PathQuery {
    #[serde(default)]
    path: String,
}

async fn tree(Ws(session): Ws) -> Json<Value> {
    Json(session.tree())
}

async fn note_get(Ws(session): Ws, Query(query): Query<PathQuery>) -> Api {
    Ok(Json(json!(session.read_note(&query.path)?)))
}

#[derive(Deserialize)]
struct NoteWrite {
    content: String,
    base_mtime: Option<i64>,
}

async fn note_put(
    Ws(session): Ws,
    Query(query): Query<PathQuery>,
    Json(body): Json<NoteWrite>,
) -> Api {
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

async fn note_post(Ws(session): Ws, Json(body): Json<NoteCreate>) -> Api {
    Ok(Json(json!(
        session.create_note(&body.path, &body.content).await?
    )))
}

#[derive(Deserialize)]
struct PathBody {
    path: String,
}

async fn folder_post(Ws(session): Ws, Json(body): Json<PathBody>) -> Api {
    Ok(Json(json!(session.create_folder(&body.path).await?)))
}

#[derive(Deserialize)]
struct Move {
    from: String,
    to: String,
}

async fn move_post(Ws(session): Ws, Json(body): Json<Move>) -> Api {
    let (entry, updated) = session.move_entry(&body.from, &body.to).await?;
    Ok(Json(json!({"entry": entry, "updated_notes": updated})))
}

async fn entry_delete(Ws(session): Ws, Query(query): Query<PathQuery>) -> Api<StatusCode> {
    session.trash(&query.path).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Write a request body to a new temporary file of the workspace. Above `limit` bytes it is refused.
async fn receive(session: &Session, body: Body, limit: Option<u64>) -> Result<PathBuf, ApiError> {
    let tmp = session.workspace().temp_path()?;
    let written = async {
        let mut file = tokio::fs::File::create(&tmp).await.map_err(Error::from)?;
        let mut received = 0u64;
        let mut chunks = body.into_data_stream();
        while let Some(chunk) = chunks.next().await {
            let chunk = chunk.map_err(|e| Error::invalid(format!("upload interrupted: {e}")))?;
            received += chunk.len() as u64;
            if limit.is_some_and(|limit| received > limit) {
                return Err(ApiError::too_large(crate::storage::TOO_LARGE));
            }
            file.write_all(&chunk).await.map_err(Error::from)?;
        }
        file.flush().await.map_err(Error::from)?;
        Ok::<_, ApiError>(())
    }
    .await;
    match written {
        Ok(()) => Ok(tmp),
        Err(e) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            Err(e)
        }
    }
}

#[derive(Deserialize)]
struct UploadQuery {
    dir: Option<String>,
    name: String,
}

async fn upload(Ws(session): Ws, Query(query): Query<UploadQuery>, body: Body) -> Api {
    let tmp = receive(&session, body, Some(crate::storage::MAX_UPLOAD)).await?;
    let stored = session
        .import_file(&tmp, query.dir.as_deref(), &query.name)
        .await;
    if stored.is_err() {
        let _ = tokio::fs::remove_file(&tmp).await;
    }
    Ok(Json(json!(stored?)))
}

/// A file's bytes, with `Range` support so audio and video can seek.
async fn raw(Ws(session): Ws, Query(query): Query<PathQuery>, request: Request) -> Api<Response> {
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
        // A workspace file must never run script in the UI's origin (an SVG opened directly could).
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

#[derive(Deserialize)]
struct PagesQuery {
    path: String,
    /// The hash the asker has for the file: another file here is a 409.
    hash: Option<String>,
}

/// How long a request for pages waits for them before it answers that they are being made.
const PAGES_WAIT: Duration = Duration::from_secs(20);

/// `GET /api/w/{id}/pages?path=`: a Word or PowerPoint file as the PDF of its pages, with
/// `Range` support. 202 with what is going on while the pages are being made.
async fn pages(
    Ws(session): Ws,
    Query(query): Query<PagesQuery>,
    request: Request,
) -> Api<Response> {
    let file = match session
        .pages(&query.path, query.hash.as_deref(), PAGES_WAIT)
        .await?
    {
        Pages::Ready(file) => file,
        Pages::Pending(message) => {
            let body = Json(json!({"status": "pending", "message": message}));
            return Ok((StatusCode::ACCEPTED, body).into_response());
        }
    };
    let Ok(response) = ServeFile::new(file).oneshot(request).await;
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
    Ok(response)
}

async fn meta(Ws(session): Ws, Query(query): Query<PathQuery>) -> Api {
    Ok(Json(json!(session.meta(&query.path)?)))
}

#[derive(Deserialize)]
struct Resolve {
    #[serde(default)]
    from: String,
    links: Vec<String>,
}

async fn resolve(Ws(session): Ws, Json(body): Json<Resolve>) -> Json<Value> {
    Json(session.resolve(&body.from, &body.links))
}

async fn media_process(Ws(session): Ws, Json(body): Json<PathBody>) -> Api<StatusCode> {
    session.process_media(&body.path)?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct SpeakerNames {
    names: BTreeMap<String, String>,
}

async fn speakers_put(
    Ws(session): Ws,
    Query(query): Query<PathQuery>,
    Json(body): Json<SpeakerNames>,
) -> Api {
    Ok(Json(json!(
        session.set_speakers(&query.path, &body.names).await?
    )))
}

#[derive(Deserialize)]
struct Spelling {
    #[serde(default)]
    replace: Vec<otake_core::spelling::Correction>,
    #[serde(default)]
    dismiss: Vec<String>,
    #[serde(default)]
    remember: bool,
}

async fn spelling_post(
    Ws(session): Ws,
    Query(query): Query<PathQuery>,
    Json(body): Json<Spelling>,
) -> Api {
    Ok(Json(json!(
        session
            .correct_transcript(&query.path, body.replace, &body.dismiss, body.remember)
            .await?
    )))
}

#[derive(Deserialize)]
struct Terms {
    terms: Vec<otake_core::terms::Term>,
}

async fn terms_get(Ws(session): Ws) -> Json<Value> {
    Json(json!({ "terms": session.terms() }))
}

async fn terms_put(Ws(session): Ws, Json(body): Json<Terms>) -> Api {
    Ok(Json(json!({ "terms": session.set_terms(body.terms)? })))
}

async fn minutes_post(Ws(session): Ws, Json(body): Json<PathBody>) -> Api<StatusCode> {
    session.start_minutes(&body.path)?;
    Ok(StatusCode::ACCEPTED)
}

async fn daily(Ws(session): Ws) -> Api {
    let (path, created) = session.daily().await?;
    Ok(Json(json!({"path": path, "created": created})))
}

// ----- documents ----------------------------------------------------------

#[derive(Deserialize)]
struct ExportQuery {
    path: String,
    format: String,
}

/// `GET /api/w/{id}/export?path=&format=`: a note as a Word, PDF or Excel file (its
/// tables), sent as a download. Nothing is written to the workspace.
async fn export(Ws(session): Ws, Query(query): Query<ExportQuery>) -> Api<Response> {
    let format = Format::parse(&query.format)?;
    let bytes = session.export_note(&query.path, format).await?;
    let name = format!("{}.{}", paths::stem(&query.path), format.extension());
    Ok((
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static(format.content_type()),
            ),
            (header::CONTENT_DISPOSITION, content_disposition(&name)),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
        ],
        bytes,
    )
        .into_response())
}

/// `attachment` with the name twice: ASCII for old clients, UTF-8 for the rest.
fn content_disposition(name: &str) -> HeaderValue {
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii() && !c.is_control() && c != '"' && c != '\\' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    HeaderValue::from_str(&format!(
        "attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}"
    ))
    .unwrap_or_else(|_| HeaderValue::from_static("attachment"))
}

#[derive(Deserialize)]
struct DocumentCreate {
    path: String,
    format: String,
    /// Word and PDF: the document as Markdown.
    markdown: Option<String>,
    /// Excel: the sheets of the workbook, as described in `docs/api.md`.
    sheets: Option<Value>,
    #[serde(default)]
    overwrite: bool,
}

/// `POST /api/w/{id}/documents`: writes a Word, PDF or Excel file into the workspace.
async fn document_create(Ws(session): Ws, Json(body): Json<DocumentCreate>) -> Api {
    let format = Format::parse(&body.format)?;
    let entry = match (format, body.markdown, body.sheets) {
        (Format::Xlsx, None, Some(sheets)) => {
            session
                .create_spreadsheet(&body.path, &sheets, body.overwrite)
                .await?
        }
        (Format::Xlsx, _, _) => {
            return Err(ApiError::invalid(
                "an xlsx document takes `sheets` and no `markdown`",
            ))
        }
        (_, Some(markdown), None) => {
            session
                .create_document(&body.path, format, &markdown, body.overwrite)
                .await?
        }
        (_, _, _) => {
            return Err(ApiError::invalid(
                "a docx or pdf document takes `markdown` and no `sheets`",
            ))
        }
    };
    Ok(Json(json!(entry)))
}

// ----- knowledge ----------------------------------------------------------

#[derive(Deserialize)]
struct SearchQuery {
    #[serde(default)]
    q: String,
    mode: Option<SearchMode>,
    limit: Option<usize>,
}

async fn search(Ws(session): Ws, Query(query): Query<SearchQuery>) -> Api {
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

async fn similar(Ws(session): Ws, Query(query): Query<SimilarQuery>) -> Api {
    let hits = session
        .similar(&query.path, query.limit.unwrap_or(8))
        .await?;
    Ok(Json(json!({"hits": hits})))
}

async fn tags(Ws(session): Ws) -> Json<Value> {
    Json(session.tags())
}

#[derive(Deserialize)]
struct TagQuery {
    name: String,
}

async fn tag(Ws(session): Ws, Query(query): Query<TagQuery>) -> Json<Value> {
    Json(session.tag_notes(&query.name))
}

/// The link graph, with the agent's memories as a third list. A knowledge
/// engine that keeps none (or is not ready) shows none.
async fn graph(Ws(session): Ws) -> Json<Value> {
    let mut value = json!(session.graph());
    let memories: Vec<Value> = session
        .memories(200)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|memory| {
            json!({"id": memory.id, "fact": memory.fact, "sources": memory.sources, "related": memory.related})
        })
        .collect();
    value["memories"] = json!(memories);
    Json(value)
}

// ----- folders ------------------------------------------------------------

async fn folder_get(Ws(session): Ws, Query(query): Query<PathQuery>) -> Api {
    Ok(Json(json!(session.folder(&query.path)?)))
}

async fn folders_get(Ws(session): Ws) -> Json<Value> {
    Json(json!(session.top_folders()))
}

// ----- sync ---------------------------------------------------------------

async fn remote_get(Ws(session): Ws) -> Json<Value> {
    Json(session.remote_status())
}

#[derive(Deserialize)]
struct RemoteLinkBody {
    connection: String,
    workspace: Option<String>,
}

async fn remote_put(
    State(state): App,
    Ws(session): Ws,
    _: Admin,
    Json(body): Json<RemoteLinkBody>,
) -> Api {
    Ok(Json(
        state
            .link(&session, &body.connection, body.workspace.as_deref())
            .await?,
    ))
}

async fn remote_delete(State(state): App, Ws(session): Ws, _: Admin) -> Api<StatusCode> {
    session.unlink_remote().await?;
    state.notify(AppEvent::Workspaces);
    Ok(StatusCode::NO_CONTENT)
}

async fn remote_sync(Ws(session): Ws) -> Api<StatusCode> {
    session.sync_now()?;
    Ok(StatusCode::ACCEPTED)
}

async fn sync_manifest(Ws(session): Ws) -> Api {
    let files = session.sync_manifest().await?;
    Ok(Json(
        json!({"name": session.workspace().name(), "files": files}),
    ))
}

#[derive(Deserialize)]
struct SyncFileQuery {
    path: String,
    #[serde(default)]
    base: String,
    /// An upload session of this caller whose parts hold the content, instead of a body.
    upload: Option<String>,
}

async fn sync_file_put(
    State(state): App,
    Ws(session): Ws,
    Extension(caller): Extension<Caller>,
    Query(query): Query<SyncFileQuery>,
    body: Body,
) -> Api {
    let tmp = match &query.upload {
        Some(upload) => {
            crate::uploads::claim(&state, &session.id(), &caller.actor.id, upload).await?
        }
        None => receive(&session, body, None).await?,
    };
    let stored = session.sync_store(&query.path, &query.base, &tmp).await;
    if stored.is_err() {
        // Refused (the server holds something else there): the bytes are not kept.
        let _ = tokio::fs::remove_file(&tmp).await;
    }
    let stored = stored?;
    Ok(Json(json!({"hash": stored.hash, "mtime": stored.mtime})))
}

async fn sync_file_delete(Ws(session): Ws, Query(query): Query<SyncFileQuery>) -> Api<StatusCode> {
    session.sync_remove(&query.path, &query.base).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct HashQuery {
    hash: String,
}

async fn sync_derived(Ws(session): Ws, Query(query): Query<HashQuery>) -> Json<Value> {
    Json(session.sync_derived(&query.hash))
}

// ----- MCP ----------------------------------------------------------------

/// The address this server is reached at: the one its configuration names,
/// else the one the caller wrote.
pub fn origin(state: &AppState, headers: &HeaderMap) -> String {
    let fixed = state.instance().file().server.public_url.clone();
    let fixed = fixed.trim().trim_end_matches('/');
    if !fixed.is_empty() {
        return fixed.to_owned();
    }
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let scheme = text("x-forwarded-proto").unwrap_or("http");
    let host = text("x-forwarded-host")
        .or_else(|| text("host"))
        .unwrap_or("127.0.0.1:7878");
    format!("{scheme}://{host}")
}

async fn mcp_info(State(state): App, headers: HeaderMap) -> Json<Value> {
    let origin = origin(&state, &headers);
    let plugins = crate::plugins::tools::offered_anywhere(&state).await;
    let command = std::env::current_exe()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "otake".into());
    let (command, args) = match state.mode {
        // The process on the user's machine finds this app by itself.
        Mode::Desktop => (command, vec!["mcp".to_owned()]),
        Mode::Server => (
            "otake".to_owned(),
            ["mcp", "--url", &origin, "--token", "<token>"]
                .map(str::to_owned)
                .to_vec(),
        ),
    };
    Json(json!({
        "http_url": format!("{origin}/mcp"),
        // Apps that sign in by themselves need only the address above.
        "oauth": state.mode == Mode::Server,
        "stdio": {"command": command, "args": args},
        "tools": crate::mcp::tool_summaries(&plugins),
    }))
}

// ----- events -------------------------------------------------------------

fn sse_event(name: &'static str, data: Value) -> sse::Event {
    sse::Event::default().event(name).data(data.to_string())
}

fn to_sse(event: Event) -> sse::Event {
    match event {
        Event::Tree => sse_event("tree", json!({})),
        Event::File { path, mtime } => sse_event("file", json!({"path": path, "mtime": mtime})),
        Event::Meta { path } => sse_event("meta", json!({"path": path})),
        Event::Status => sse_event("status", json!({})),
        Event::Remote => sse_event("remote", json!({})),
        Event::Settings => sse_event("settings", json!({})),
        Event::Plugins => sse_event("plugins", json!({})),
        Event::Agent { run } => sse_event("agent", json!({"run": run})),
    }
}

async fn events(Ws(session): Ws) -> Response {
    let stream = BroadcastStream::new(session.subscribe()).flat_map(|item| {
        let out = match item {
            Ok(event) => vec![to_sse(event)],
            // The client fell behind and missed events: have it reload the lists.
            Err(_) => vec![
                sse_event("tree", json!({})),
                sse_event("status", json!({})),
                sse_event("remote", json!({})),
            ],
        };
        futures_util::stream::iter(out.into_iter().map(Ok::<_, Infallible>))
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

async fn app_events(State(state): App) -> Response {
    let stream = BroadcastStream::new(state.events.subscribe()).flat_map(|item| {
        let out = match item {
            Ok(AppEvent::Workspaces) => vec![sse_event("workspaces", json!({}))],
            Ok(AppEvent::Requirements) => vec![sse_event("requirements", json!({}))],
            Err(_) => vec![
                sse_event("workspaces", json!({})),
                sse_event("requirements", json!({})),
            ],
        };
        futures_util::stream::iter(out.into_iter().map(Ok::<_, Infallible>))
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

// ----- live (the UI's one connection) ---------------------------------------

/// How often the server pings a live connection, so that a vanished browser
/// is noticed and its subscription dropped.
const LIVE_PING: std::time::Duration = std::time::Duration::from_secs(30);

/// A request without `Origin` comes from a program; a browser's must name
/// this server as its `Host` header does. The session cookie is
/// `SameSite=Strict` already; this is the second lock on the same door.
fn same_origin(headers: &HeaderMap) -> bool {
    let text = |name: header::HeaderName| headers.get(name).and_then(|v| v.to_str().ok());
    let Some(origin) = text(header::ORIGIN) else {
        return true;
    };
    let Some(host) = text(header::HOST) else {
        return false;
    };
    ["http", "https"]
        .iter()
        .any(|scheme| origin.eq_ignore_ascii_case(&format!("{scheme}://{host}")))
}

/// `GET /api/live`: the app's events and those of one workspace over a single
/// WebSocket. A browser allows a page six HTTP connections to a server, and
/// every event stream holds one for good: with two streams per window, the
/// third window of the app could no longer load. WebSockets do not count.
///
/// The client sends `{"workspace": "<id>" | null}` to choose the workspace it
/// follows; the server sends `{"scope": "app" | "workspace", "event", "data"}`.
async fn live(State(state): App, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    if !same_origin(&headers) {
        return ApiError::forbidden("this connection is for the app's own pages").into_response();
    }
    upgrade.on_upgrade(move |socket| live_socket(state, headers, socket))
}

fn live_message(scope: &str, event: &str, data: Value) -> Message {
    Message::Text(
        json!({"scope": scope, "event": event, "data": data})
            .to_string()
            .into(),
    )
}

fn workspace_messages(event: Result<Event, impl Sized>) -> Vec<Message> {
    let named = |name: &str, data: Value| live_message("workspace", name, data);
    match event {
        Ok(Event::Tree) => vec![named("tree", json!({}))],
        Ok(Event::File { path, mtime }) => {
            vec![named("file", json!({"path": path, "mtime": mtime}))]
        }
        Ok(Event::Meta { path }) => vec![named("meta", json!({"path": path}))],
        Ok(Event::Status) => vec![named("status", json!({}))],
        Ok(Event::Remote) => vec![named("remote", json!({}))],
        Ok(Event::Settings) => vec![named("settings", json!({}))],
        Ok(Event::Plugins) => vec![named("plugins", json!({}))],
        Ok(Event::Agent { run }) => vec![named("agent", json!({"run": run}))],
        // The client fell behind and missed events: have it reload everything.
        Err(_) => vec![named("reload", json!({}))],
    }
}

async fn live_socket(state: Arc<AppState>, headers: HeaderMap, mut socket: WebSocket) {
    let mut app_events = BroadcastStream::new(state.events.subscribe());
    let mut workspace_events: Option<BroadcastStream<Event>> = None;
    // The workspace followed, to check again when memberships change.
    let mut following: Option<String> = None;
    // Who is on the line now: a member may have been removed since it opened.
    let may_follow =
        |id: &str| caller(&headers, &state).is_some_and(|caller| caller.in_workspace(id).is_some());
    let mut ping = tokio::time::interval(LIVE_PING);
    loop {
        let out: Vec<Message> = tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    let Ok(request) = serde_json::from_str::<Value>(&text) else {
                        continue;
                    };
                    workspace_events = None;
                    following = None;
                    match request["workspace"].as_str() {
                        Some(id) if !may_follow(id) => vec![live_message(
                            "workspace",
                            "unavailable",
                            json!({"id": id, "message": "no such workspace"}),
                        )],
                        Some(id) => match state.session(id).await {
                            Ok(session) => {
                                workspace_events = Some(BroadcastStream::new(session.subscribe()));
                                following = Some(id.to_owned());
                                vec![live_message("workspace", "following", json!({"id": id}))]
                            }
                            Err(e) => vec![live_message(
                                "workspace",
                                "unavailable",
                                json!({"id": id, "message": e.message()}),
                            )],
                        },
                        None => Vec::new(),
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                Some(Ok(_)) => continue,
            },
            event = app_events.next() => match event {
                Some(Ok(AppEvent::Workspaces)) => {
                    let mut out = vec![live_message("app", "workspaces", json!({}))];
                    if following.as_deref().is_some_and(|id| !may_follow(id)) {
                        workspace_events = None;
                        following = None;
                        out.push(live_message("workspace", "closed", json!({})));
                    }
                    out
                }
                Some(Ok(AppEvent::Requirements)) => vec![live_message("app", "requirements", json!({}))],
                Some(Err(_)) => vec![
                    live_message("app", "workspaces", json!({})),
                    live_message("app", "requirements", json!({})),
                ],
                None => return,
            },
            event = async {
                match workspace_events.as_mut() {
                    Some(events) => events.next().await,
                    None => std::future::pending().await,
                }
            } => match event {
                Some(event) => workspace_messages(event),
                // The workspace was closed.
                None => {
                    workspace_events = None;
                    following = None;
                    vec![live_message("workspace", "closed", json!({}))]
                }
            },
            _ = ping.tick() => vec![Message::Ping(Vec::new().into())],
        };
        for message in out {
            if socket.send(message).await.is_err() {
                return;
            }
        }
    }
}

// ----- history ------------------------------------------------------------

#[derive(Deserialize)]
struct HistoryQuery {
    path: String,
    limit: Option<usize>,
}

async fn history_list(Ws(session): Ws, Query(query): Query<HistoryQuery>) -> Api {
    Ok(Json(json!(
        session.history(&query.path, query.limit.unwrap_or(50))?
    )))
}

async fn history_revision(State(state): App, Path((id, rev)): Path<(String, String)>) -> Api {
    let session = state.session(&id).await?;
    Ok(Json(json!(session.revision(&rev)?)))
}

async fn history_restore(State(state): App, Path((id, rev)): Path<(String, String)>) -> Api {
    let session = state.session(&id).await?;
    let (path, mtime) = session.restore(&rev).await?;
    Ok(Json(json!({"path": path, "mtime": mtime})))
}

#[derive(Deserialize)]
struct ActivityQuery {
    #[serde(default)]
    since: i64,
    limit: Option<usize>,
}

async fn activity_get(Ws(session): Ws, Query(query): Query<ActivityQuery>) -> Json<Value> {
    Json(json!(
        session.activity(query.since, query.limit.unwrap_or(100))
    ))
}

pub fn router(state: Arc<AppState>) -> Router {
    // Keeps plugins up to date and their linked folders in step, for as long as this state
    // lives.
    crate::plugins::start(&state);
    // Starts the runs the schedules of the workspaces ask for.
    crate::agent::start(&state);
    let workspace = Router::new()
        .route("/close", post(workspace_close))
        .route("/settings", get(settings_get).put(settings_put))
        .route("/llm/test", post(llm_test))
        .route("/status", get(status))
        .route("/reindex", post(reindex))
        .route("/tree", get(tree))
        .route("/note", get(note_get).put(note_put).post(note_post))
        .route("/folder", post(folder_post))
        .route("/move", post(move_post))
        .route("/entry", delete(entry_delete))
        .route("/upload", post(upload).layer(DefaultBodyLimit::disable()))
        .route("/raw", get(raw))
        .route("/pages", get(pages))
        .route("/meta", get(meta))
        .route("/resolve", post(resolve))
        .route("/media/process", post(media_process))
        .route("/speakers", put(speakers_put))
        .route("/spelling", post(spelling_post))
        .route("/terms", get(terms_get).put(terms_put))
        .route("/minutes", post(minutes_post))
        .route("/daily", post(daily))
        .route("/search", get(search))
        .route("/similar", get(similar))
        .route("/tags", get(tags))
        .route("/tag", get(tag))
        .route("/graph", get(graph))
        .route("/events", get(events))
        .route(
            "/remote",
            get(remote_get).put(remote_put).delete(remote_delete),
        )
        .route("/remote/sync", post(remote_sync))
        .route("/sync/manifest", get(sync_manifest))
        .route(
            "/sync/file",
            put(sync_file_put)
                .delete(sync_file_delete)
                .layer(DefaultBodyLimit::disable()),
        )
        .route("/sync/derived", get(sync_derived))
        .route("/export", get(export))
        .route("/documents", post(document_create))
        .route("/history", get(history_list))
        .route("/history/{rev}", get(history_revision))
        .route("/history/{rev}/restore", post(history_restore))
        .route("/activity", get(activity_get))
        .route("/folder", get(folder_get))
        .route("/folders", get(folders_get))
        .merge(crate::agent::routes())
        .merge(crate::members::workspace_routes())
        .merge(crate::storage::workspace_routes())
        .merge(crate::plugins::workspace_routes())
        .merge(crate::vault::workspace_routes())
        .merge(crate::uploads::workspace_routes());

    let protected = Router::new()
        .route("/api/logout", post(logout))
        .route("/api/launch", post(launch))
        .route("/api/app", get(app_info))
        .route("/api/fs", get(fs_list))
        .route("/api/events", get(app_events))
        .route("/api/live", get(live))
        .route("/api/tokens", get(tokens_list).post(tokens_create))
        .route("/api/tokens/{id}", delete(tokens_delete))
        .route("/api/workspaces", post(workspace_create))
        .route("/api/workspaces/open", post(workspace_open))
        .route("/api/workspaces/{id}", delete(workspace_forget))
        .route("/api/requirements", get(requirements_list))
        .route("/api/requirements/{id}/install", post(requirement_install))
        .route(
            "/api/connections",
            get(connections_list).post(connections_create),
        )
        .route(
            "/api/connections/{id}",
            put(connections_move).delete(connections_delete),
        )
        .route(
            "/api/connections/{id}/workspaces",
            get(connection_workspaces),
        )
        .route("/api/connections/{id}/clone", post(connection_clone))
        .route(
            "/api/connections/{id}/server/{*path}",
            axum::routing::any(connection_relay),
        )
        .route("/api/mcp", get(mcp_info))
        .route("/api/oauth/request", get(crate::oauth::request))
        .route("/api/oauth/decision", post(crate::oauth::decision))
        .merge(crate::members::routes())
        .merge(crate::storage::routes())
        .merge(crate::plugins::routes())
        .merge(crate::browser::routes())
        .route(
            "/mcp",
            post(crate::mcp::http)
                .get(crate::mcp::method_not_allowed)
                .delete(crate::mcp::method_not_allowed),
        )
        .nest("/api/w/{id}", workspace)
        .merge(crate::update::routes())
        .route_layer(middleware::from_fn_with_state(state.clone(), require_auth));

    Router::new()
        .route("/api/session", get(session_info))
        .merge(crate::members::public_routes())
        .merge(crate::uploads::public_routes())
        .merge(crate::oauth::public_routes())
        .merge(crate::plugins::public_routes())
        .merge(protected)
        .fallback(ui)
        .layer(DefaultBodyLimit::max(JSON_BODY_LIMIT))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::testing::empty_instance;
    use otake_core::app::AppStore;

    fn state(runtime_token: Option<&str>) -> (AppState, String) {
        let mut instance = empty_instance();
        let (_, device) = instance
            .add_token("laptop", Role::Device, None)
            .expect("a device token");
        let store = AppStore::at(&std::env::temp_dir().join("otake-no-such-dir/app.json"));
        (
            AppState::new(
                Mode::Server,
                None,
                runtime_token.map(str::to_owned),
                instance,
                store,
            ),
            device,
        )
    }

    fn bearer(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        headers
    }

    fn cookie(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        let cookie = format!("theme=dark; {COOKIE}={value}");
        headers.insert(header::COOKIE, HeaderValue::from_str(&cookie).unwrap());
        headers
    }

    /// The app on someone's machine, connected to a server that listens for real: what the
    /// native Members, Email and Storage screens go through.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_admin_of_a_server_manages_it_through_a_connection_and_nothing_else_passes() {
        use crate::uploads::testing::{call, As};
        use std::sync::Mutex;

        let server_root = tempfile::tempdir().expect("a folder");
        let (server, workspace, device) = crate::state::testing::served(server_root.path()).await;
        let admin = {
            let mut instance = server.instance();
            let (_, admin) = instance
                .add_token("admin", Role::Admin, None)
                .expect("an admin token");
            admin
        };
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = seen.clone();
        let app = router(server.clone()).layer(middleware::from_fn(
            move |request: Request, next: Next| {
                let log = log.clone();
                async move {
                    log.lock().expect("the log").push(format!(
                        "{} {}",
                        request.method(),
                        request.uri().path()
                    ));
                    next.run(request).await
                }
            },
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let url = format!("http://{}", listener.local_addr().expect("an address"));
        let serving = tokio::spawn(async move { axum::serve(listener, app).await });

        let home = tempfile::tempdir().expect("a folder");
        let instance = crate::instance::Instance::load(&home.path().join("instance.toml"))
            .expect("an instance");
        let local = "the-desktop-token-0123";
        let desktop = Arc::new(AppState::new(
            Mode::Desktop,
            None,
            Some(local.into()),
            instance,
            AppStore::at(&home.path().join("app.json")),
        ));
        let as_admin = desktop
            .add_connection(&url, &admin, Some("As admin"))
            .await
            .expect("a connection");
        let as_device = desktop
            .add_connection(&url, &device, Some("As a device"))
            .await
            .expect("a connection");
        let ui = router(desktop.clone());
        let me = As::Token(local.into());
        let through = |connection: &Value, path: &str| {
            format!(
                "/api/connections/{}/server/{path}",
                connection["id"].as_str().expect("an id")
            )
        };

        // Who the connection is on the server.
        let app = call(&ui, &me, Method::GET, &through(&as_admin, "api/app"), None).await;
        assert_eq!(app.status, StatusCode::OK);
        assert_eq!(app.body["admin"], true);
        assert_eq!(app.body["mode"], "server");

        // The server's mail settings are changed from here, and its members read.
        let mail = call(
            &ui,
            &me,
            Method::PUT,
            &through(&as_admin, "api/mail"),
            Some(json!({"host": "smtp.example", "port": 587, "security": "starttls",
                "username": "", "from": "otake@example.com", "from_name": "Otake", "public_url": ""})),
        )
        .await;
        assert_eq!(mail.status, StatusCode::OK, "{}", mail.body);
        assert_eq!(server.instance().file().mail.host, "smtp.example");
        let members = call(
            &ui,
            &me,
            Method::GET,
            &through(&as_admin, &format!("api/w/{workspace}/members")),
            None,
        )
        .await;
        assert_eq!(members.status, StatusCode::OK, "{}", members.body);
        assert_eq!(members.body["mail"], true);

        // What the server refuses a device token stays refused, in the server's words.
        let refused = call(
            &ui,
            &me,
            Method::GET,
            &through(&as_device, "api/mail"),
            None,
        )
        .await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);

        // Anything else is not passed on at all.
        seen.lock().expect("the log").clear();
        for (method, path) in [
            (Method::GET, "api/tokens".to_owned()),
            (Method::POST, "api/tokens".to_owned()),
            (Method::DELETE, format!("api/workspaces/{workspace}")),
            (Method::GET, format!("api/w/{workspace}/tree")),
            (Method::DELETE, "api/mail".to_owned()),
            (
                Method::GET,
                format!("api/w/{workspace}/members/../../../tokens"),
            ),
        ] {
            let answer = call(&ui, &me, method.clone(), &through(&as_admin, &path), None).await;
            assert_eq!(answer.status, StatusCode::NOT_FOUND, "{method} {path}");
        }
        assert!(
            seen.lock().expect("the log").is_empty(),
            "the server was asked: {:?}",
            seen.lock().expect("the log")
        );

        // Only this Otake's admin may speak for it on a server.
        let nobody = call(
            &ui,
            &As::Nobody,
            Method::GET,
            &through(&as_admin, "api/app"),
            None,
        )
        .await;
        assert_eq!(nobody.status, StatusCode::UNAUTHORIZED);

        // A sign-in the server no longer takes is said as that, not as this Otake's own 401.
        {
            let mut instance = server.instance();
            // A server keeps one admin token at least.
            instance
                .add_token("spare", Role::Admin, None)
                .expect("an admin token");
            instance
                .revoke_token("admin")
                .expect("the token is revoked");
        }
        let stale = call(&ui, &me, Method::GET, &through(&as_admin, "api/app"), None).await;
        assert_eq!(stale.status, StatusCode::CONFLICT, "{}", stale.body);

        desktop.close_all().await;
        server.close_all().await;
        serving.abort();
    }

    #[test]
    fn a_token_decides_who_calls_and_the_cookie_stands_for_it() {
        let (state, device) = state(Some("the-runtime-admin-token"));
        assert!(caller(&HeaderMap::new(), &state).is_none());
        assert!(caller(&bearer("the-runtime-admin-tokeN"), &state).is_none());
        assert!(caller(&bearer("the-runtime-admin-token"), &state).is_some_and(|c| c.admin()));
        assert!(caller(&bearer(&device), &state).is_some_and(|c| !c.admin()));

        // The cookie holds a digest, never the token itself.
        assert!(caller(&cookie(&device), &state).is_none());
        let (_, value) = state.authenticate(&device).unwrap();
        assert!(!value.contains(&device));
        assert!(caller(&cookie(&value), &state).is_some_and(|c| !c.admin()));
        let (_, admin_value) = state.authenticate("the-runtime-admin-token").unwrap();
        assert!(caller(&cookie(&admin_value), &state).is_some_and(|c| c.admin()));
    }

    #[test]
    fn a_revoked_token_and_its_cookie_stop_working() {
        let (state, device) = state(None);
        let (_, value) = state.authenticate(&device).unwrap();
        state.instance().revoke_token("laptop").unwrap();
        assert!(state.authenticate(&device).is_none());
        assert!(caller(&cookie(&value), &state).is_none());
    }

    async fn send(
        app: &axum::Router,
        method: axum::http::Method,
        uri: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> Response {
        let mut builder = axum::http::Request::builder().method(method).uri(uri);
        if let Some(token) = token {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let request = match body {
            Some(json) => builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json.to_string()))
                .expect("a request"),
            None => builder.body(Body::empty()).expect("a request"),
        };
        app.clone().oneshot(request).await.expect("a response")
    }

    async fn json_of(response: Response) -> Value {
        serde_json::from_slice(&bytes_of(response).await).unwrap_or(Value::Null)
    }

    async fn form(app: &axum::Router, uri: &str, pairs: &[(&str, &str)]) -> Response {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(pairs)
            .finish();
        let request = axum::http::Request::builder()
            .method(Method::POST)
            .uri(uri)
            .header(header::HOST, "notes.example")
            .header("x-forwarded-proto", "https")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(body))
            .expect("a request");
        app.clone().oneshot(request).await.expect("a response")
    }

    /// A server that is reached at another address from one day to the next (a new domain):
    /// the connection follows it and the linked workspace goes on syncing. An address where
    /// the linked workspace is not is another server, and is refused.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_connection_follows_its_server_to_a_new_address() {
        use crate::uploads::testing::{call, As};

        async fn wait_for(what: &str, done: impl Fn() -> bool) {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while !done() && std::time::Instant::now() < deadline {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            assert!(done(), "{what}");
        }

        let server_root = tempfile::tempdir().expect("a folder");
        let (server, remote, token) = crate::state::testing::served(server_root.path()).await;
        // The same server, answering at two addresses.
        let mut urls = Vec::new();
        let mut serving = Vec::new();
        for _ in 0..2 {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("a port");
            urls.push(format!(
                "http://{}",
                listener.local_addr().expect("an address")
            ));
            let app = router(server.clone());
            serving.push(tokio::spawn(
                async move { axum::serve(listener, app).await },
            ));
        }

        let home = tempfile::tempdir().expect("a folder");
        let instance = crate::instance::Instance::load(&home.path().join("instance.toml"))
            .expect("an instance");
        let local = "the-desktop-token-0123";
        let desktop = Arc::new(AppState::new(
            Mode::Desktop,
            None,
            Some(local.into()),
            instance,
            AppStore::at(&home.path().join("app.json")),
        ));
        let mine = desktop
            .create_workspace("Mine", Some(&home.path().to_string_lossy()), false)
            .await
            .expect("a workspace");
        let session = desktop.session(&mine.id).await.expect("the session");
        let connection = desktop
            .add_connection(&urls[0], &token, None)
            .await
            .expect("a connection");
        let id = connection["id"].as_str().expect("an id").to_owned();
        desktop
            .link(&session, &id, Some(&remote))
            .await
            .expect("linked");

        std::fs::write(home.path().join("Mine/First.md"), "# First\n").expect("a note");
        session.rescan(Vec::new()).await.expect("a scan");
        let first = server_root.path().join("Notes/First.md");
        wait_for("the first note reaches the server", || first.is_file()).await;

        let ui = router(desktop.clone());
        let me = As::Token(local.into());
        let path = format!("/api/connections/{id}");
        let moved = call(
            &ui,
            &me,
            Method::PUT,
            &path,
            Some(json!({"url": format!("{}/", urls[1])})),
        )
        .await;
        assert_eq!(moved.status, StatusCode::OK, "{}", moved.body);
        assert_eq!(moved.body["url"], urls[1]);
        assert_eq!(session.remote_status()["connection"]["url"], urls[1]);

        // The link goes on over the new address, with the base it had.
        std::fs::write(home.path().join("Mine/Second.md"), "# Second\n").expect("a note");
        session.rescan(Vec::new()).await.expect("a scan");
        let second = server_root.path().join("Notes/Second.md");
        wait_for("the second note reaches the server", || second.is_file()).await;
        let base = || -> Value {
            std::fs::read(home.path().join("Mine/.otake/sync.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default()
        };
        wait_for("the base is written for the new address", || {
            base()["server"] == urls[1]
        })
        .await;
        assert!(base()["files"]["First.md"].is_string(), "{}", base());
        assert_eq!(session.remote_status()["conflicts"], json!([]));

        // The server forgets the workspace: an address without it is not this link's server.
        server.forget(&remote).await.expect("forgotten");
        let refused = call(&ui, &me, Method::PUT, &path, Some(json!({"url": urls[0]}))).await;
        assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.body);
        assert_eq!(desktop.connections()[0]["url"], urls[1]);

        for task in serving {
            task.abort();
        }
    }

    #[tokio::test]
    async fn a_read_only_token_reads_and_changes_nothing() {
        let root = tempfile::tempdir().expect("a folder");
        let (state, id, _) = crate::state::testing::served(root.path()).await;
        let (_, reader) = state
            .instance()
            .add_token("viewer", Role::ReadOnly, None)
            .expect("a token");
        let session = state.session(&id).await.expect("the session");
        session
            .create_note("Plan.md", "# Plan\n")
            .await
            .expect("a note");
        let app = router(state.clone());
        let on = |path: &str| format!("/api/w/{id}{path}");

        for read in ["/tree", "/note?path=Plan.md", "/tags", "/settings"] {
            let response = send(&app, Method::GET, &on(read), Some(&reader), None).await;
            assert_eq!(response.status(), StatusCode::OK, "{read}");
        }
        let resolved = send(
            &app,
            Method::POST,
            &on("/resolve"),
            Some(&reader),
            Some(json!({"from": "Plan.md", "links": ["Plan"]})),
        )
        .await;
        assert_eq!(resolved.status(), StatusCode::OK);
        let info =
            json_of(send(&app, Method::GET, "/api/session", Some(&reader), None).await).await;
        assert_eq!(
            (&info["write"], &info["admin"]),
            (&json!(false), &json!(false))
        );

        let writes = [
            (
                Method::PUT,
                on("/note"),
                json!({"path": "Plan.md", "content": "gone"}),
            ),
            (
                Method::POST,
                on("/note"),
                json!({"path": "New.md", "content": "x"}),
            ),
            (Method::DELETE, on("/entry?path=Plan.md"), Value::Null),
            (
                Method::POST,
                on("/move"),
                json!({"from": "Plan.md", "to": "P.md"}),
            ),
            (Method::POST, on("/media/process"), json!({"path": "a.mp3"})),
            (Method::POST, on("/upload?name=a.txt"), Value::Null),
            (
                Method::POST,
                "/api/workspaces".to_owned(),
                json!({"name": "Mine"}),
            ),
        ];
        for (method, uri, body) in writes {
            let response = send(&app, method.clone(), &uri, Some(&reader), Some(body)).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{method} {uri}");
        }
        assert_eq!(
            std::fs::read_to_string(root.path().join("Notes/Plan.md")).expect("the note"),
            "# Plan\n"
        );
        assert!(!root.path().join("Mine").exists());

        // Over MCP it reads, and a tool that writes is refused.
        let mcp = |name: &str, arguments: Value| {
            send(
                &app,
                Method::POST,
                "/mcp",
                Some(&reader),
                Some(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": {"name": name, "arguments": arguments}})),
            )
        };
        let read = json_of(mcp("read", json!({"path": "Plan.md"})).await).await;
        assert_eq!(read["result"]["isError"], false, "{read}");
        let write =
            json_of(mcp("append_note", json!({"path": "Plan.md", "content": "x"})).await).await;
        assert_eq!(write["result"]["isError"], true, "{write}");
    }

    #[tokio::test]
    async fn an_app_signs_in_with_oauth_and_is_disconnected_by_revoking() {
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        use base64::Engine as _;
        use sha2::{Digest, Sha256};

        let root = tempfile::tempdir().expect("a folder");
        let (state, _, device) = crate::state::testing::served(root.path()).await;
        let app = router(state.clone());
        let call = |method: Method, uri: &str, token: Option<&str>, body: Option<Value>| {
            let mut builder = axum::http::Request::builder()
                .method(method)
                .uri(uri)
                .header(header::HOST, "notes.example")
                .header("x-forwarded-proto", "https");
            if let Some(token) = token {
                builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
            }
            let request = match body {
                Some(json) => builder
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(json.to_string())),
                None => builder.body(Body::empty()),
            }
            .expect("a request");
            let app = app.clone();
            async move { app.oneshot(request).await.expect("a response") }
        };
        let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});

        // 1. The app is refused and told where to learn how to sign in.
        let refused = call(Method::POST, "/mcp", None, Some(list.clone())).await;
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
        let challenge = refused.headers()[header::WWW_AUTHENTICATE]
            .to_str()
            .expect("text")
            .to_owned();
        assert!(
            challenge.contains(
                "resource_metadata=\"https://notes.example/.well-known/oauth-protected-resource\""
            ),
            "{challenge}"
        );
        let resource = json_of(
            call(
                Method::GET,
                "/.well-known/oauth-protected-resource",
                None,
                None,
            )
            .await,
        )
        .await;
        assert_eq!(resource["resource"], "https://notes.example/mcp");
        assert_eq!(
            resource["authorization_servers"],
            json!(["https://notes.example"])
        );
        let server = json_of(
            call(
                Method::GET,
                "/.well-known/oauth-authorization-server",
                None,
                None,
            )
            .await,
        )
        .await;
        assert_eq!(server["issuer"], "https://notes.example");
        assert_eq!(server["code_challenge_methods_supported"], json!(["S256"]));

        // 2. It registers itself.
        let registered = call(
            Method::POST,
            "/oauth/register",
            None,
            Some(json!({"client_name": "Claude", "redirect_uris": ["https://claude.ai/api/mcp/auth_callback"]})),
        )
        .await;
        assert_eq!(registered.status(), StatusCode::CREATED);
        let client_id = json_of(registered).await["client_id"]
            .as_str()
            .expect("an id")
            .to_owned();
        let unsafe_return = call(
            Method::POST,
            "/oauth/register",
            None,
            Some(json!({"client_name": "X", "redirect_uris": ["http://evil.example/cb"]})),
        )
        .await;
        assert_eq!(unsafe_return.status(), StatusCode::BAD_REQUEST);

        // 3. The signed-in person sees who asks, and allows reading only.
        let verifier = "a-verifier-of-at-least-forty-three-characters-000";
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let query = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs([
                ("response_type", "code"),
                ("client_id", client_id.as_str()),
                ("redirect_uri", "https://claude.ai/api/mcp/auth_callback"),
                ("code_challenge", challenge.as_str()),
                ("code_challenge_method", "S256"),
                ("state", "s-1"),
                ("resource", "https://notes.example/mcp"),
            ])
            .finish();
        let anonymous = call(
            Method::GET,
            &format!("/api/oauth/request?{query}"),
            None,
            None,
        )
        .await;
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
        let shown = json_of(
            call(
                Method::GET,
                &format!("/api/oauth/request?{query}"),
                Some(&device),
                None,
            )
            .await,
        )
        .await;
        assert_eq!(shown["client_name"], "Claude");
        assert_eq!(shown["redirect_host"], "claude.ai");
        assert_eq!(
            (&shown["requested"], &shown["max"]),
            (&json!("write"), &json!("write"))
        );
        let elsewhere = query.replace("claude.ai", "evil.example");
        let wrong = call(
            Method::GET,
            &format!("/api/oauth/request?{elsewhere}"),
            Some(&device),
            None,
        )
        .await;
        assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
        let too_much = call(
            Method::POST,
            "/api/oauth/decision",
            Some(&device),
            Some(json!({"query": query, "approve": true, "access": "admin"})),
        )
        .await;
        assert_eq!(too_much.status(), StatusCode::FORBIDDEN);
        let allowed = json_of(
            call(
                Method::POST,
                "/api/oauth/decision",
                Some(&device),
                Some(json!({"query": query, "approve": true, "access": "read"})),
            )
            .await,
        )
        .await;
        let back =
            url::Url::parse(allowed["redirect"].as_str().expect("a redirect")).expect("a URL");
        assert_eq!(back.host_str(), Some("claude.ai"));
        let answer: std::collections::HashMap<_, _> = back.query_pairs().into_owned().collect();
        assert_eq!(answer["state"], "s-1");
        assert_eq!(answer["iss"], "https://notes.example");
        let code = answer["code"].clone();

        // 4. The code needs its verifier, and works once.
        let trade = |verifier: &'static str| {
            let (app, code, client_id) = (app.clone(), code.clone(), client_id.clone());
            async move {
                form(
                    &app,
                    "/oauth/token",
                    &[
                        ("grant_type", "authorization_code"),
                        ("code", &code),
                        ("client_id", &client_id),
                        ("redirect_uri", "https://claude.ai/api/mcp/auth_callback"),
                        ("code_verifier", verifier),
                    ],
                )
                .await
            }
        };
        let tokens = trade(verifier).await;
        assert_eq!(tokens.status(), StatusCode::OK);
        assert_eq!(tokens.headers()[header::CACHE_CONTROL], "no-store");
        let tokens = json_of(tokens).await;
        assert_eq!(tokens["scope"], "read");
        assert_eq!(tokens["expires_in"], 3600);
        let access = tokens["access_token"].as_str().expect("a token").to_owned();
        let refresh = tokens["refresh_token"]
            .as_str()
            .expect("a token")
            .to_owned();
        assert_eq!(
            trade(verifier).await.status(),
            StatusCode::BAD_REQUEST,
            "a code works once"
        );

        // 5. The token reads over MCP and does not write.
        let tools =
            json_of(call(Method::POST, "/mcp", Some(&access), Some(list.clone())).await).await;
        let names: Vec<&str> = tools["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert!(
            names.contains(&"search") && !names.contains(&"write_note"),
            "{names:?}"
        );

        // 6. Renewing replaces both tokens.
        let renew = |refresh: String| {
            let (app, client_id) = (app.clone(), client_id.clone());
            async move {
                form(
                    &app,
                    "/oauth/token",
                    &[
                        ("grant_type", "refresh_token"),
                        ("refresh_token", &refresh),
                        ("client_id", &client_id),
                    ],
                )
                .await
            }
        };
        let renewed = json_of(renew(refresh.clone()).await).await;
        let fresh = renewed["access_token"]
            .as_str()
            .expect("a token")
            .to_owned();
        assert_eq!(
            call(Method::POST, "/mcp", Some(&access), Some(list.clone()))
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            call(Method::POST, "/mcp", Some(&fresh), Some(list.clone()))
                .await
                .status(),
            StatusCode::OK
        );
        assert_eq!(renew(refresh).await.status(), StatusCode::BAD_REQUEST);

        // 7. It shows among the tokens, and revoking it disconnects the app.
        let connection = state
            .instance()
            .file()
            .tokens
            .iter()
            .find(|token| token.oauth.is_some())
            .map(|token| (token.name.clone(), token.role))
            .expect("the connection");
        assert_eq!(connection, ("Claude".to_owned(), Role::ReadOnly));
        state.instance().revoke_token("Claude").expect("revoked");
        assert_eq!(
            call(Method::POST, "/mcp", Some(&fresh), Some(list))
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );

        // A wrong verifier burns the code and gives nothing.
        let second = json_of(
            call(
                Method::POST,
                "/api/oauth/decision",
                Some(&device),
                Some(json!({"query": query, "approve": true, "access": "read"})),
            )
            .await,
        )
        .await;
        let back =
            url::Url::parse(second["redirect"].as_str().expect("a redirect")).expect("a URL");
        let stolen = back
            .query_pairs()
            .find(|(key, _)| key == "code")
            .expect("a code")
            .1
            .into_owned();
        let theft = form(
            &app,
            "/oauth/token",
            &[
                ("grant_type", "authorization_code"),
                ("code", &stolen),
                ("client_id", &client_id),
                (
                    "code_verifier",
                    "not-the-verifier-not-the-verifier-not-the-verifier",
                ),
            ],
        )
        .await;
        assert_eq!(theft.status(), StatusCode::BAD_REQUEST);
        let denied = json_of(
            call(
                Method::POST,
                "/api/oauth/decision",
                Some(&device),
                Some(json!({"query": query, "approve": false})),
            )
            .await,
        )
        .await;
        assert!(denied["redirect"]
            .as_str()
            .is_some_and(|url| url.contains("error=access_denied")));
    }

    #[tokio::test]
    async fn the_app_on_a_desktop_offers_no_oauth() {
        let (mut state, _) = state(Some("the-runtime-admin-token"));
        state.mode = Mode::Desktop;
        let app = router(Arc::new(state));
        for uri in [
            "/.well-known/oauth-protected-resource",
            "/.well-known/oauth-protected-resource/mcp",
            "/.well-known/oauth-authorization-server",
            "/.well-known/openid-configuration",
        ] {
            let response = send(&app, Method::GET, uri, None, None).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
        }
        let register = send(
            &app,
            Method::POST,
            "/oauth/register",
            None,
            Some(json!({"redirect_uris": ["https://claude.ai/cb"]})),
        )
        .await;
        assert_eq!(register.status(), StatusCode::NOT_FOUND);
        let refused = send(&app, Method::POST, "/mcp", None, Some(json!({}))).await;
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
        assert!(refused.headers().get(header::WWW_AUTHENTICATE).is_none());
    }

    async fn bytes_of(response: Response) -> Vec<u8> {
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("a body")
            .to_vec()
    }

    #[tokio::test]
    async fn exports_download_and_documents_are_written_into_the_workspace() {
        use axum::http::Method;
        let root = tempfile::tempdir().expect("a folder");
        let (state, id, device) = crate::state::testing::served(root.path()).await;
        let session = state.session(&id).await.expect("the session");
        session
            .create_note("Processes/Plan.md", "# Plan\n\nText **here**.\n")
            .await
            .expect("a note");
        let app = router(state.clone());
        let export = format!("/api/w/{id}/export?path=Processes%2FPlan.md&format=pdf");

        let anonymous = send(&app, Method::GET, &export, None, None).await;
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);

        let download = send(&app, Method::GET, &export, Some(&device), None).await;
        assert_eq!(download.status(), StatusCode::OK);
        assert_eq!(download.headers()[header::CONTENT_TYPE], "application/pdf");
        let disposition = download.headers()[header::CONTENT_DISPOSITION]
            .to_str()
            .expect("text")
            .to_string();
        assert!(
            disposition.contains("filename=\"Plan.pdf\""),
            "{disposition}"
        );
        assert!(bytes_of(download).await.starts_with(b"%PDF"));
        assert!(
            !root.path().join("Notes/Processes/Plan.pdf").exists(),
            "an export writes nothing"
        );

        let no_tables = send(
            &app,
            Method::GET,
            &format!("/api/w/{id}/export?path=Processes%2FPlan.md&format=xlsx"),
            Some(&device),
            None,
        )
        .await;
        assert_eq!(no_tables.status(), StatusCode::BAD_REQUEST);

        let documents = format!("/api/w/{id}/documents");
        let create = |body: Value| send(&app, Method::POST, &documents, Some(&device), Some(body));
        let made =
            create(json!({"path": "Reports/Plan", "format": "docx", "markdown": "# Report\n"}))
                .await;
        assert_eq!(made.status(), StatusCode::OK);
        assert!(root.path().join("Notes/Reports/Plan.docx").is_file());
        let again =
            create(json!({"path": "Reports/Plan.docx", "format": "docx", "markdown": "x"})).await;
        assert_eq!(again.status(), StatusCode::CONFLICT);
        let replaced = create(json!({
            "path": "Reports/Plan.docx", "format": "docx", "markdown": "x", "overwrite": true
        }))
        .await;
        assert_eq!(replaced.status(), StatusCode::OK);

        let outside =
            create(json!({"path": "../Plan.pdf", "format": "pdf", "markdown": "x"})).await;
        assert_eq!(outside.status(), StatusCode::BAD_REQUEST);
        let wrong_ext =
            create(json!({"path": "Reports/Plan.pdf", "format": "docx", "markdown": "x"})).await;
        assert_eq!(wrong_ext.status(), StatusCode::BAD_REQUEST);
        let no_markdown = create(json!({"path": "Reports/Other.pdf", "format": "pdf"})).await;
        assert_eq!(no_markdown.status(), StatusCode::BAD_REQUEST);

        let sheet = create(json!({
            "path": "Finance/Budget.xlsx",
            "format": "xlsx",
            "sheets": [{"name": "Budget", "rows": [["Item", "Amount"], ["Rent", 1200], ["Total", "=SUM(B2:B2)"]]}],
        }))
        .await;
        assert_eq!(sheet.status(), StatusCode::OK);
        assert!(root.path().join("Notes/Finance/Budget.xlsx").is_file());
        let mixed = create(
            json!({"path": "Finance/B.xlsx", "format": "xlsx", "sheets": [], "markdown": "x"}),
        )
        .await;
        assert_eq!(mixed.status(), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn launch_code_signs_in_once() {
        let (state, _) = state(Some("the-runtime-admin-token"));
        // Nothing issued: nothing is accepted, the empty string included.
        assert!(state.redeem_launch_code("").is_none());
        let code = state.issue_launch_code();
        assert!(state.redeem_launch_code("wrong").is_none());
        let value = state
            .redeem_launch_code(&code)
            .expect("the code works once");
        assert!(caller(&cookie(&value), &state).is_some_and(|c| c.admin()));
        assert!(state.redeem_launch_code(&code).is_none());
    }
}
