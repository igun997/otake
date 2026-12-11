//! Upload sessions (`docs/api.md`, "Upload sessions"): one file on its way into a workspace.
//!
//! A caller who may write in a workspace asks for a session. With S3 storage the answer is a
//! presigned address for exactly that file, and the bytes go straight to the bucket. With local
//! storage, or when the caller asks for it, the bytes come to this server in parts of 8 MiB, into
//! the workspace's temporary folder. Finishing a session puts the file into the workspace under a
//! free name, as the caller who asked for it. Sessions live in memory for 30 minutes; a lapsed one
//! takes its part with it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, post, put};
use axum::{Extension, Json, Router};
use futures_util::StreamExt;
use otake_core::history::{acting, Actor};
use otake_core::session::Session;
use otake_core::workspace::Entry as Stored;
use otake_core::{now_ms, paths, Error};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncSeekExt, AsyncWriteExt, SeekFrom};

use crate::http::{origin, ApiError};
use crate::instance::StorageKind;
use crate::state::{same, AppState, Caller};
use crate::storage::{self, lock, Store, MAX_UPLOAD, TOO_LARGE, URL_SECONDS};

type App = State<Arc<AppState>>;
type Api<T = Json<Value>> = Result<T, ApiError>;

/// The size of one part a server session takes, in bytes.
pub const CHUNK: u64 = 8 * 1024 * 1024;
/// How long a session lasts: as long as its presigned address works.
const LIFETIME_MS: i64 = URL_SECONDS as i64 * 1000;
/// Sessions open at once on this server.
const MAX_OPEN: usize = 256;

/// What a session is, fixed when it starts.
struct Plan {
    id: String,
    workspace: String,
    /// The actor id of the caller who asked: only that caller may finish or give the session up.
    owner: String,
    /// Whose change the file is when it lands in the workspace.
    actor: Actor,
    /// The folder the file goes to, and its name. With direct storage the name is the one reserved in
    /// the bucket, so it is free here too.
    dir: String,
    name: String,
    size: u64,
    route: Route,
}

enum Route {
    /// The bytes go straight to the bucket, to `key`.
    Direct { key: String },
    /// The bytes come through this server, into `tmp` in the workspace's temporary folder.
    Server { ticket: String, tmp: PathBuf },
}

/// A session and how far it has got. `received` counts the bytes in place: a part counts once all of it is.
struct Upload {
    plan: Plan,
    received: tokio::sync::Mutex<u64>,
}

struct Lease {
    upload: Arc<Upload>,
    expires: i64,
}

/// The upload sessions of this server.
#[derive(Default)]
pub struct Uploads {
    sessions: Mutex<HashMap<String, Lease>>,
}

/// What a caller asks for.
pub struct Request {
    pub name: String,
    pub dir: Option<String>,
    pub size: u64,
    /// Straight to the bucket when the storage has one; `false` asks for the server's parts.
    pub direct: bool,
}

/// Where and how the bytes of a session are sent.
pub struct Offer {
    pub id: String,
    pub mode: &'static str,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub chunk: Option<u64>,
    pub expires: i64,
}

impl Offer {
    pub fn json(&self) -> Value {
        json!({
            "id": self.id,
            "mode": self.mode,
            "url": self.url,
            "method": "PUT",
            "headers": self.headers,
            "chunk": self.chunk,
            "expires": self.expires,
        })
    }
}

impl Uploads {
    /// Forget the sessions that have lapsed, and the parts they hold.
    pub fn sweep(&self, now: i64) {
        let lapsed: Vec<Arc<Upload>> = {
            let mut sessions = lock(&self.sessions);
            let ids: Vec<String> = sessions
                .iter()
                .filter(|(_, lease)| lease.expires <= now)
                .map(|(id, _)| id.clone())
                .collect();
            ids.iter()
                .filter_map(|id| sessions.remove(id))
                .map(|lease| lease.upload)
                .collect()
        };
        for upload in lapsed {
            if let Route::Server { tmp, .. } = &upload.plan.route {
                let _ = std::fs::remove_file(tmp);
            }
        }
    }

    /// Whether a file is on its way in: a restart would lose what was sent of it.
    pub fn busy(&self, now: i64) -> bool {
        lock(&self.sessions)
            .values()
            .any(|lease| lease.expires > now)
    }

    /// The keys the bucket holds for sessions of `workspace` that are still open: their objects
    /// belong to those sessions, not to the sync.
    pub fn pending_keys(&self, workspace: &str, now: i64) -> HashSet<String> {
        lock(&self.sessions)
            .values()
            .filter(|lease| lease.expires > now && lease.upload.plan.workspace == workspace)
            .filter_map(|lease| match &lease.upload.plan.route {
                Route::Direct { key } => Some(key.clone()),
                Route::Server { .. } => None,
            })
            .collect()
    }

    fn room(&self, now: i64) -> Result<(), ApiError> {
        let open = lock(&self.sessions)
            .values()
            .filter(|lease| lease.expires > now)
            .count();
        if open >= MAX_OPEN {
            return Err(ApiError::too_many(
                "too many uploads are open at once: finish or give up some first",
            ));
        }
        Ok(())
    }

    fn insert(&self, upload: Upload, now: i64) {
        lock(&self.sessions).insert(
            upload.plan.id.clone(),
            Lease {
                upload: Arc::new(upload),
                expires: now + LIFETIME_MS,
            },
        );
    }

    /// The session a ticket names. Every session is compared, so the time taken does not show
    /// which one matched.
    fn by_ticket(&self, given: &str, now: i64) -> Option<Arc<Upload>> {
        lock(&self.sessions)
            .values()
            .fold(None, |found, lease| match &lease.upload.plan.route {
                Route::Server { ticket, .. } if same(ticket, given) && lease.expires > now => {
                    Some(Arc::clone(&lease.upload))
                }
                _ => found,
            })
    }

    /// The session `id` of `workspace`, when `owner` asked for it and it has not lapsed.
    fn find(&self, workspace: &str, owner: &str, id: &str, now: i64) -> Option<Arc<Upload>> {
        let sessions = lock(&self.sessions);
        let lease = sessions.get(id)?;
        let plan = &lease.upload.plan;
        (lease.expires > now && plan.workspace == workspace && plan.owner == owner)
            .then(|| Arc::clone(&lease.upload))
    }

    fn take(&self, id: &str) {
        lock(&self.sessions).remove(id);
    }

    /// Writes one part of a server session. The part goes at `offset`, which must be the number of
    /// bytes already in place; any other offset is answered with that number, with 409.
    pub async fn part(&self, ticket: &str, offset: u64, body: Body) -> Result<Response, ApiError> {
        self.sweep(now_ms());
        let upload = self
            .by_ticket(ticket, now_ms())
            .ok_or_else(no_such_upload)?;
        let Route::Server { tmp, .. } = &upload.plan.route else {
            return Err(no_such_upload());
        };
        let size = upload.plan.size;
        let mut received = upload.received.lock().await;
        if offset != *received {
            return Ok(conflict(*received));
        }
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .open(tmp)
            .await
            .map_err(|_| no_such_upload())?;
        let start = *received;
        match write_part(&mut file, body, start, size).await {
            Ok(count) => {
                *received = start + count;
                Ok(
                    Json(json!({"received": *received, "complete": *received == size}))
                        .into_response(),
                )
            }
            // What is not committed is not kept: the next part starts where this one did.
            Err(error) => {
                let _ = file.set_len(start).await;
                Err(error)
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn lapse_all(&self) {
        for lease in lock(&self.sessions).values_mut() {
            lease.expires = 0;
        }
    }
}

fn no_such_upload() -> ApiError {
    Error::not_found("this upload is no longer valid").into()
}

fn conflict(received: u64) -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({
            "error": "conflict",
            "message": format!("{received} bytes are in place: send the next part from offset {received}"),
            "received": received,
        })),
    )
        .into_response()
}

/// Writes the body of a part at `start`, after the bytes in place. Returns how many bytes it held.
async fn write_part(
    file: &mut tokio::fs::File,
    body: Body,
    start: u64,
    size: u64,
) -> Result<u64, ApiError> {
    file.set_len(start).await.map_err(Error::from)?;
    file.seek(SeekFrom::Start(start))
        .await
        .map_err(Error::from)?;
    let mut count = 0u64;
    let mut chunks = body.into_data_stream();
    while let Some(chunk) = chunks.next().await {
        let chunk =
            chunk.map_err(|e| ApiError::invalid(format!("the upload was interrupted: {e}")))?;
        if start + count + chunk.len() as u64 > size {
            return Err(ApiError::invalid(format!(
                "the file is {size} bytes: this part runs past its end"
            )));
        }
        file.write_all(&chunk).await.map_err(Error::from)?;
        count += chunk.len() as u64;
    }
    file.flush().await.map_err(Error::from)?;
    // A part is at most CHUNK long, unless it is the rest of the file.
    if count > CHUNK && start + count != size {
        return Err(ApiError::too_large(format!(
            "a part is at most {} MiB: only the last part of a file may be longer",
            CHUNK / (1024 * 1024)
        )));
    }
    Ok(count)
}

/// A new session for a file of a workspace. `origin` is the address this server is reached at,
/// which a server session's address starts with.
pub async fn start(
    state: &AppState,
    session: &Arc<Session>,
    actor: &Actor,
    request: Request,
    origin: &str,
) -> Result<Offer, ApiError> {
    let now = now_ms();
    state.uploads.sweep(now);
    if request.size > MAX_UPLOAD {
        return Err(ApiError::too_large(TOO_LARGE));
    }
    let name = paths::valid_name(&request.name)?.to_owned();
    let dir = match request.dir.as_deref() {
        Some(dir) => paths::normalize(dir)?,
        None => attachments_folder(session),
    };
    let settings = state.instance().file().storage.clone();
    let direct = request.direct && settings.kind == StorageKind::S3;
    state.uploads.room(now)?;
    let workspace = session.id();
    let (name, route, url, headers) = if direct {
        let store = Store::new(&settings)?;
        let (name, key) = reserve(session, &store, &workspace, &dir, &name).await?;
        let url = store.presign_put(&key, request.size);
        let headers = BTreeMap::from([("content-length".to_owned(), request.size.to_string())]);
        (name, Route::Direct { key }, url, headers)
    } else {
        let ticket = new_ticket();
        let tmp = session.workspace().temp_path()?;
        tokio::fs::File::create(&tmp).await.map_err(Error::from)?;
        let url = format!("{origin}/api/uploads/{ticket}");
        (name, Route::Server { ticket, tmp }, url, BTreeMap::new())
    };
    let id = uuid::Uuid::new_v4().simple().to_string();
    let offer = Offer {
        id: id.clone(),
        mode: if direct { "direct" } else { "server" },
        url,
        headers,
        chunk: (!direct).then_some(CHUNK),
        expires: now + LIFETIME_MS,
    };
    state.uploads.insert(
        Upload {
            plan: Plan {
                id,
                workspace,
                owner: actor.id.clone(),
                actor: actor.clone(),
                dir,
                name,
                size: request.size,
                route,
            },
            received: tokio::sync::Mutex::new(0),
        },
        now,
    );
    Ok(offer)
}

/// A name the workspace does not have and the bucket does not hold, and its key in the bucket.
async fn reserve(
    session: &Session,
    store: &Store,
    workspace: &str,
    dir: &str,
    name: &str,
) -> Result<(String, String), ApiError> {
    let stem = paths::stem(name);
    let ext = &name[stem.len()..];
    for n in 0..1000 {
        let candidate = if n == 0 {
            name.to_owned()
        } else {
            format!("{stem} {n}{ext}")
        };
        let rel = paths::join(dir, &candidate);
        if session.workspace().exists(&rel) {
            continue;
        }
        let key = store.key_of(&format!("{workspace}/{rel}"));
        if store.head(&key).await?.is_none() {
            return Ok((candidate, key));
        }
    }
    Err(Error::conflict("no free name is left for this file").into())
}

fn attachments_folder(session: &Session) -> String {
    session.settings_view()["attachments"]["folder"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// 256 random bits: the secret a server session's address carries.
fn new_ticket() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

/// Put a session's file into the workspace. With direct storage the object in the bucket is
/// fetched first and checked against what was announced.
pub async fn finish(
    state: &AppState,
    session: &Arc<Session>,
    owner: &str,
    id: &str,
) -> Result<Stored, ApiError> {
    let now = now_ms();
    state.uploads.sweep(now);
    let upload = state
        .uploads
        .find(&session.id(), owner, id, now)
        .ok_or_else(no_such_upload)?;
    // No pass of the sync runs while the file lands.
    let _landing = state.storage.hold(session).await;
    let stored = match &upload.plan.route {
        Route::Server { tmp, .. } => {
            let received = upload.received.lock().await;
            if *received != upload.plan.size {
                return Err(ApiError::invalid(format!(
                    "the file is incomplete: {} of {} bytes are in place",
                    *received, upload.plan.size
                )));
            }
            acting(
                upload.plan.actor.clone(),
                session.import_file(tmp, Some(upload.plan.dir.as_str()), &upload.plan.name),
            )
            .await?
        }
        Route::Direct { key } => land_from_bucket(state, session, &upload, key).await?,
    };
    state.uploads.take(id);
    state.storage.request(session);
    Ok(stored)
}

/// The file of a server session whose bytes are all in place, handed to a caller that puts it
/// into the workspace itself (the sync, which stores it at a path it names). The session ends;
/// the file is the caller's to move or remove.
pub async fn claim(
    state: &AppState,
    workspace: &str,
    owner: &str,
    id: &str,
) -> Result<PathBuf, ApiError> {
    let now = now_ms();
    state.uploads.sweep(now);
    let upload = state
        .uploads
        .find(workspace, owner, id, now)
        .ok_or_else(no_such_upload)?;
    let Route::Server { tmp, .. } = &upload.plan.route else {
        return Err(ApiError::invalid(
            "this upload went to the bucket: finish it with its complete route",
        ));
    };
    let received = upload.received.lock().await;
    if *received != upload.plan.size {
        return Err(ApiError::invalid(format!(
            "the file is incomplete: {} of {} bytes are in place",
            *received, upload.plan.size
        )));
    }
    state.uploads.take(id);
    Ok(tmp.clone())
}

async fn land_from_bucket(
    state: &AppState,
    session: &Arc<Session>,
    upload: &Upload,
    key: &str,
) -> Result<Stored, ApiError> {
    let settings = state.instance().file().storage.clone();
    let store = Store::new(&settings)?;
    let size = upload.plan.size;
    let stat = store.head(key).await?.ok_or_else(|| {
        ApiError::invalid("the file is not in the bucket yet: send the bytes to the address first")
    })?;
    if stat.size != size {
        return Err(ApiError::invalid(format!(
            "the file in the bucket is {} bytes, the upload announced {size}",
            stat.size
        )));
    }
    let tmp = session.workspace().temp_path()?;
    let fetched = store.get_to(key, &tmp).await?;
    if fetched.size != size {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(ApiError::invalid(format!(
            "the file in the bucket is {} bytes, the upload announced {size}",
            fetched.size
        )));
    }
    let stored = match acting(
        upload.plan.actor.clone(),
        session.import_file(&tmp, Some(upload.plan.dir.as_str()), &upload.plan.name),
    )
    .await
    {
        Ok(stored) => stored,
        Err(error) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(error.into());
        }
    };
    // The bytes are here under the name the bucket has them under: what they are is known, so the
    // sync need not fetch them again. Under another name the bucket's object is removed, and the
    // sync sends the file under its own.
    if store.key_of(&format!("{}/{}", session.id(), stored.path)) == key {
        storage::remember(session, &settings, &stored.path, &fetched)?;
    } else {
        store.delete(key).await?;
    }
    Ok(stored)
}

/// Give a session up: what was sent is removed.
pub async fn cancel(
    state: &AppState,
    session: &Arc<Session>,
    owner: &str,
    id: &str,
) -> Result<(), ApiError> {
    let now = now_ms();
    state.uploads.sweep(now);
    let upload = state
        .uploads
        .find(&session.id(), owner, id, now)
        .ok_or_else(no_such_upload)?;
    state.uploads.take(id);
    match &upload.plan.route {
        Route::Server { tmp, .. } => {
            let _ = tokio::fs::remove_file(tmp).await;
        }
        Route::Direct { key } => {
            let store = Store::new(&state.instance().file().storage.clone())?;
            store.delete(key).await?;
        }
    }
    Ok(())
}

// ----- routes -------------------------------------------------------------

#[derive(Deserialize)]
struct StartBody {
    name: String,
    dir: Option<String>,
    size: u64,
    #[serde(default = "yes")]
    direct: bool,
}

fn yes() -> bool {
    true
}

async fn start_route(
    State(state): App,
    Path(workspace): Path<String>,
    headers: HeaderMap,
    Extension(caller): Extension<Caller>,
    Json(body): Json<StartBody>,
) -> Api {
    let session = state.session(&workspace).await?;
    let base = origin(&state, &headers);
    let request = Request {
        name: body.name,
        dir: body.dir,
        size: body.size,
        direct: body.direct,
    };
    let offer = start(&state, &session, &caller.actor, request, &base).await?;
    Ok(Json(offer.json()))
}

async fn cancel_route(
    State(state): App,
    Path((workspace, upload)): Path<(String, String)>,
    Extension(caller): Extension<Caller>,
) -> Api<StatusCode> {
    let session = state.session(&workspace).await?;
    cancel(&state, &session, &caller.actor.id, &upload).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn finish_route(
    State(state): App,
    Path((workspace, upload)): Path<(String, String)>,
    Extension(caller): Extension<Caller>,
) -> Api {
    let session = state.session(&workspace).await?;
    let stored = finish(&state, &session, &caller.actor.id, &upload).await?;
    Ok(Json(json!(stored)))
}

#[derive(Deserialize)]
struct Offset {
    #[serde(default)]
    offset: u64,
}

/// A part of a server session. Public: the ticket in the address is the credential.
async fn part_route(
    State(state): App,
    Path(ticket): Path<String>,
    Query(query): Query<Offset>,
    body: Body,
) -> Result<Response, ApiError> {
    state.uploads.part(&ticket, query.offset, body).await
}

/// Below `/api`, for anyone who holds a ticket.
pub fn public_routes() -> Router<Arc<AppState>> {
    Router::new().route(
        "/api/uploads/{ticket}",
        put(part_route).layer(DefaultBodyLimit::disable()),
    )
}

/// Below `/api/w/{id}`.
pub fn workspace_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/uploads", post(start_route))
        .route("/uploads/{upload}", delete(cancel_route))
        .route("/uploads/{upload}/complete", post(finish_route))
}

#[cfg(test)]
pub(crate) mod testing {
    use axum::body::Body;
    use axum::http::{header, Method, Request, StatusCode};
    use axum::Router;
    use serde_json::Value;
    use tower::ServiceExt;

    /// How a test signs its request.
    pub enum As {
        Nobody,
        Token(String),
        Cookie(String),
    }

    pub struct Answer {
        pub status: StatusCode,
        pub cookie: Option<String>,
        pub body: Value,
    }

    fn signed(builder: axum::http::request::Builder, who: &As) -> axum::http::request::Builder {
        match who {
            As::Nobody => builder,
            As::Token(token) => builder.header(header::AUTHORIZATION, format!("Bearer {token}")),
            As::Cookie(cookie) => builder.header(header::COOKIE, format!("otake_session={cookie}")),
        }
    }

    async fn answer(app: &Router, request: Request<Body>) -> Answer {
        let response = app.clone().oneshot(request).await.expect("a response");
        let cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("otake_session="))
            .and_then(|value| value.split(';').next())
            .map(str::to_owned);
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("a body");
        Answer {
            status,
            cookie,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    /// A JSON request (or none) as `who`.
    pub async fn call(
        app: &Router,
        who: &As,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> Answer {
        let builder = signed(
            Request::builder()
                .method(method)
                .uri(uri)
                .header(header::HOST, "notes.example")
                .header("x-forwarded-proto", "https"),
            who,
        );
        let request = match body {
            Some(json) => builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json.to_string())),
            None => builder.body(Body::empty()),
        }
        .expect("a request");
        answer(app, request).await
    }

    /// Raw bytes to a `PUT` with no credential: what a part of a session is sent as.
    pub async fn bytes(app: &Router, uri: &str, data: Vec<u8>) -> Answer {
        let request = Request::builder()
            .method(Method::PUT)
            .uri(uri)
            .header(header::HOST, "notes.example")
            .header("x-forwarded-proto", "https")
            .body(Body::from(data))
            .expect("a request");
        answer(app, request).await
    }

    /// The ticket at the end of a session's address.
    pub fn ticket_of(offer: &Value) -> String {
        offer["url"]
            .as_str()
            .and_then(|url| url.rsplit('/').next())
            .unwrap_or_default()
            .to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{bytes, call, ticket_of, As};
    use super::*;
    use crate::instance::Role;
    use axum::http::Method;

    /// A server rooted at `root` with the workspace `Notes`, and an admin.
    async fn served_app(root: &std::path::Path) -> (Arc<AppState>, Router, As, String) {
        let (state, notes, _) = crate::state::testing::served(root).await;
        let (_, admin) = state
            .instance()
            .add_token("owner", Role::Admin, None)
            .expect("an admin token");
        let app = crate::http::router(state.clone());
        (state, app, As::Token(admin), notes)
    }

    /// Invite `email` into a workspace as `role`, and join as a new account.
    async fn member(app: &Router, admin: &As, workspace: &str, email: &str, role: &str) -> As {
        let invited = call(
            app,
            admin,
            Method::POST,
            &format!("/api/w/{workspace}/members/invite"),
            Some(json!({"email": email, "role": role})),
        )
        .await;
        assert_eq!(invited.status, StatusCode::OK, "{}", invited.body);
        let link = invited.body["link"].as_str().expect("a link");
        let code = link.rsplit('/').next().unwrap_or_default();
        let joined = call(
            app,
            &As::Nobody,
            Method::POST,
            &format!("/api/invite/{code}"),
            Some(json!({"name": "Sari", "password": "a long password"})),
        )
        .await;
        assert_eq!(joined.status, StatusCode::NO_CONTENT, "{}", joined.body);
        As::Cookie(joined.cookie.expect("a session"))
    }

    async fn offer(app: &Router, who: &As, workspace: &str, name: &str, size: u64) -> Value {
        let answer = call(
            app,
            who,
            Method::POST,
            &format!("/api/w/{workspace}/uploads"),
            Some(json!({"name": name, "dir": "", "size": size, "direct": false})),
        )
        .await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
        answer.body
    }

    /// What a server saw of one request: method, path, query and the length it announced.
    type Seen = Arc<Mutex<Vec<(String, String, String, Option<u64>)>>>;

    /// A server that listens for real and notes every request it gets, and the app on
    /// someone's machine with a workspace linked to the server's.
    struct Linked {
        server: Arc<AppState>,
        server_root: tempfile::TempDir,
        /// The id of the server's workspace.
        remote: String,
        seen: Seen,
        desktop: Arc<AppState>,
        home: tempfile::TempDir,
        /// The app's workspace, `Mine` in `home`.
        session: Arc<otake_core::session::Session>,
        serving: tokio::task::JoinHandle<std::io::Result<()>>,
    }

    impl Linked {
        async fn new() -> Linked {
            use crate::state::Mode;
            use otake_core::app::AppStore;

            let server_root = tempfile::tempdir().expect("a folder");
            let (server, remote, token) = crate::state::testing::served(server_root.path()).await;
            let seen: Seen = Arc::default();
            let log = seen.clone();
            let app = crate::http::router(server.clone()).layer(axum::middleware::from_fn(
                move |request: axum::extract::Request, next: axum::middleware::Next| {
                    let log = log.clone();
                    async move {
                        let length = request
                            .headers()
                            .get(axum::http::header::CONTENT_LENGTH)
                            .and_then(|value| value.to_str().ok())
                            .and_then(|value| value.parse().ok());
                        lock(&log).push((
                            request.method().to_string(),
                            request.uri().path().to_owned(),
                            request.uri().query().unwrap_or_default().to_owned(),
                            length,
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
            let desktop = Arc::new(AppState::new(
                Mode::Desktop,
                None,
                Some("the-desktop-token-0123".into()),
                instance,
                AppStore::at(&home.path().join("app.json")),
            ));
            let local = desktop
                .create_workspace("Mine", Some(&home.path().to_string_lossy()), false)
                .await
                .expect("a workspace");
            let session = desktop.session(&local.id).await.expect("the session");
            let connection = desktop
                .add_connection(&url, &token, None)
                .await
                .expect("a connection");
            desktop
                .link(
                    &session,
                    connection["id"].as_str().expect("an id"),
                    Some(&remote),
                )
                .await
                .expect("linked");
            Linked {
                server,
                server_root,
                remote,
                seen,
                desktop,
                home,
                session,
                serving,
            }
        }

        async fn close(self) {
            self.desktop.close_all().await;
            self.server.close_all().await;
            self.serving.abort();
        }
    }

    /// Waits until `ready` holds, for a minute and a half at most.
    async fn until(what: &str, ready: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
        while !ready() {
            assert!(
                std::time::Instant::now() < deadline,
                "never happened: {what}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }

    /// A linked app makes no text itself. A file the server makes no text of is no failure
    /// here, asking for its text asks the server, and what the server holds is what shows.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_linked_desktop_leaves_the_text_of_a_file_to_the_server() {
        otake_core::retry_media_after(std::time::Duration::from_millis(300));
        let linked = Linked::new().await;
        let session = &linked.session;
        // Files are looked at once the knowledge engine is ready: the built-in one always is.
        session
            .update_settings(json!({"adapter": {"kind": "builtin"}}))
            .await
            .expect("the built-in engine");
        std::fs::write(
            linked.home.path().join("Mine/talk.mp3"),
            b"not really a recording",
        )
        .expect("a file");
        session.rescan(Vec::new()).await.expect("a scan");
        let media = || session.meta("talk.mp3").ok().and_then(|meta| meta.media);

        // The server keeps recordings as they are. That is its answer, not a failure of
        // this side, and nothing was tried here: a try without a model would have failed.
        until("the server's answer", || {
            media().is_some_and(|media| media.status == "reference")
        })
        .await;
        assert_eq!(media().and_then(|media| media.error), None);

        // The server comes to hold a text of the recording.
        let there = linked
            .server
            .session(&linked.remote)
            .await
            .expect("the server's workspace");
        there
            .read_with("talk.mp3", |_| async {
                Ok("what was said, by the server".to_owned())
            })
            .await
            .expect("a text");

        // Asked for here, it is the server that is asked to make it.
        session.process_media("talk.mp3").expect("a request");
        let asked = format!("/api/w/{}/media/process", linked.remote);
        until("the request to the server", || {
            lock(&linked.seen)
                .iter()
                .any(|(method, path, _, _)| method == "POST" && *path == asked)
        })
        .await;
        // The server has no model either, so its text stays what it was: that is what
        // this side shows once the server is through.
        until("the server's text", || {
            media().is_some_and(|media| {
                media.status == "done"
                    && media
                        .text
                        .is_some_and(|text| text.contains("what was said, by the server"))
            })
        })
        .await;

        linked.close().await;
    }

    /// A Word file is drawn as its pages once per content, by the LibreOffice the server
    /// has. A linked app draws nothing itself: it takes the server's pages and keeps them.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_document_is_drawn_as_pages_by_the_server_and_a_linked_app_takes_them() {
        use otake_core::pages::Pages;
        use std::os::unix::fs::PermissionsExt;
        use std::time::Duration;

        // A stand-in for LibreOffice: it notes each run and writes a file that starts as a
        // PDF does and holds what it was given.
        let tools = tempfile::tempdir().expect("a folder");
        let office = tools.path().join("soffice");
        let runs = tools.path().join("runs");
        std::fs::write(
            &office,
            "#!/bin/sh\n\
             case \"$*\" in *--version*) echo 'LibreOffice 0.0 stand-in'; exit 0;; esac\n\
             out=; last=\n\
             while [ $# -gt 0 ]; do\n\
             \x20 case \"$1\" in --outdir) out=\"$2\";; esac\n\
             \x20 last=\"$1\"; shift\n\
             done\n\
             echo run >> \"$(dirname \"$0\")/runs\"\n\
             printf '%%PDF-1.4 pages of ' > \"$out/source.pdf\"\n\
             cat \"$last\" >> \"$out/source.pdf\"\n",
        )
        .expect("a script");
        std::fs::set_permissions(&office, std::fs::Permissions::from_mode(0o755))
            .expect("a program");
        otake_core::soffice::use_binary(Some(office));

        let linked = Linked::new().await;
        std::fs::write(linked.home.path().join("Mine/Plan.docx"), "a plan").expect("a file");
        std::fs::write(linked.home.path().join("Mine/Sheet.xlsx"), "cells").expect("a file");
        linked.session.rescan(Vec::new()).await.expect("a scan");
        let there = linked
            .server
            .session(&linked.remote)
            .await
            .expect("the server's workspace");
        until("the file on the server", || there.meta("Plan.docx").is_ok()).await;

        let wait = Duration::from_secs(60);
        let drawn = |pages| match pages {
            Pages::Ready(file) => std::fs::read_to_string(file).expect("the pages"),
            Pages::Pending(what) => panic!("still {what}"),
        };
        let on_server = drawn(there.pages("Plan.docx", None, wait).await.expect("pages"));
        assert_eq!(on_server, "%PDF-1.4 pages of a plan");
        // Asked again, they are there: nothing is drawn twice.
        drawn(there.pages("Plan.docx", None, wait).await.expect("pages"));
        assert_eq!(std::fs::read_to_string(&runs).expect("the runs"), "run\n");
        // A spreadsheet is read as its tables, and another file here is said to be another.
        assert!(there.pages("Sheet.xlsx", None, wait).await.is_err());
        assert!(there.pages("Plan.docx", Some("0000"), wait).await.is_err());

        // The linked app asks its server and draws nothing.
        let here = drawn(
            linked
                .session
                .pages("Plan.docx", None, wait)
                .await
                .expect("pages"),
        );
        assert_eq!(here, on_server);
        assert_eq!(std::fs::read_to_string(&runs).expect("the runs"), "run\n");
        let asked = format!("/api/w/{}/pages", linked.remote);
        assert!(
            lock(&linked.seen)
                .iter()
                .any(|(method, path, query, _)| method == "GET"
                    && *path == asked
                    && query.contains("hash=")),
            "the app asked the server for the pages"
        );

        otake_core::soffice::use_binary(None);
        linked.close().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_linked_desktop_sends_a_large_file_in_parts_and_a_small_one_whole() {
        let linked = Linked::new().await;
        let (home, server_root, seen, session) = (
            &linked.home,
            &linked.server_root,
            &linked.seen,
            &linked.session,
        );
        // 20 MiB and a bit: three parts. And a note, far below one part.
        let big: Vec<u8> = (0..20 * 1024 * 1024 + 4321u32)
            .map(|n| (n % 251) as u8)
            .collect();
        std::fs::write(home.path().join("Mine/talk.bin"), &big).expect("a file");
        std::fs::write(home.path().join("Mine/Note.md"), "# Note\n").expect("a note");
        session.rescan(Vec::new()).await.expect("a scan");

        let arrived = server_root.path().join("Notes/talk.bin");
        let note = server_root.path().join("Notes/Note.md");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let complete = || {
            std::fs::metadata(&arrived).is_ok_and(|meta| meta.len() == big.len() as u64)
                && note.is_file()
        };
        while !complete() && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        assert!(
            complete(),
            "the files did not reach the server: {:?}",
            lock(seen)
        );
        assert!(
            std::fs::read(&arrived).expect("the file") == big,
            "the bytes differ"
        );

        let seen = lock(seen).clone();
        let parts: Vec<_> = seen
            .iter()
            .filter(|(method, path, _, _)| method == "PUT" && path.starts_with("/api/uploads/"))
            .collect();
        assert_eq!(parts.len(), 3, "{parts:?}");
        assert!(
            parts
                .iter()
                .all(|(_, _, _, length)| length.is_some_and(|n| n <= CHUNK)),
            "no request is larger than a part: {parts:?}"
        );
        let stores: Vec<_> = seen
            .iter()
            .filter(|(method, path, _, _)| method == "PUT" && path.ends_with("/sync/file"))
            .collect();
        let whole = |name: &str| {
            stores
                .iter()
                .filter(|(_, _, query, _)| query.contains(name) && !query.contains("upload="))
                .count()
        };
        assert_eq!(
            whole("talk.bin"),
            0,
            "the large file never goes in one request: {stores:?}"
        );
        assert_eq!(whole("Note.md"), 1, "{stores:?}");
        assert!(
            stores
                .iter()
                .any(|(_, _, query, length)| query.contains("talk.bin")
                    && query.contains("upload=")
                    && length.is_none_or(|n| n == 0)),
            "{stores:?}"
        );
        // Nothing of the upload is left behind on the server.
        let tmp = server_root
            .path()
            .join("Notes")
            .join(otake_core::workspace::DATA_DIR)
            .join("tmp");
        assert_eq!(std::fs::read_dir(&tmp).map(Iterator::count).unwrap_or(0), 0);

        linked.close().await;
    }

    #[tokio::test]
    async fn a_file_without_a_folder_goes_to_the_attachments_folder() {
        let root = tempfile::tempdir().expect("a folder");
        let (_, app, admin, notes) = served_app(root.path()).await;
        let session = call(
            &app,
            &admin,
            Method::POST,
            &format!("/api/w/{notes}/uploads"),
            Some(json!({"name": "clip.txt", "size": 0, "direct": false})),
        )
        .await;
        assert_eq!(session.status, StatusCode::OK, "{}", session.body);
        let finished = call(
            &app,
            &admin,
            Method::POST,
            &format!(
                "/api/w/{notes}/uploads/{}/complete",
                session.body["id"].as_str().unwrap_or_default()
            ),
            None,
        )
        .await;
        assert_eq!(
            finished.body["path"], "attachments/clip.txt",
            "{}",
            finished.body
        );
        assert!(root.path().join("Notes/attachments/clip.txt").is_file());
    }

    #[tokio::test]
    async fn a_file_over_300_mb_is_refused_when_it_is_announced() {
        let root = tempfile::tempdir().expect("a folder");
        let (_, app, admin, notes) = served_app(root.path()).await;
        let uri = format!("/api/w/{notes}/uploads");
        let too_big = call(
            &app,
            &admin,
            Method::POST,
            &uri,
            Some(json!({"name": "talk.mp4", "size": MAX_UPLOAD + 1})),
        )
        .await;
        assert_eq!(too_big.status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(too_big.body["error"], "too_large");
        assert_eq!(too_big.body["message"], "a file may be up to 300 MB");
        let at_the_limit = call(
            &app,
            &admin,
            Method::POST,
            &uri,
            Some(json!({"name": "talk.mp4", "size": MAX_UPLOAD})),
        )
        .await;
        assert_eq!(at_the_limit.status, StatusCode::OK);
    }

    #[tokio::test]
    async fn parts_go_in_order_and_a_wrong_offset_is_answered_with_what_is_in_place() {
        let root = tempfile::tempdir().expect("a folder");
        let (_, app, admin, notes) = served_app(root.path()).await;
        let session = offer(&app, &admin, &notes, "talk.txt", 20).await;
        assert_eq!(session["mode"], "server");
        assert_eq!(session["chunk"], CHUNK);
        let upload = session["id"].as_str().expect("an id").to_owned();
        let ticket = ticket_of(&session);
        let url = format!("/api/uploads/{ticket}");

        let first = bytes(&app, &format!("{url}?offset=0"), b"0123456789".to_vec()).await;
        assert_eq!(first.status, StatusCode::OK);
        assert_eq!(first.body, json!({"received": 10, "complete": false}));
        // The same part again, and one further on: both are answered with what is in place.
        let again = bytes(&app, &format!("{url}?offset=0"), b"0123456789".to_vec()).await;
        assert_eq!(again.status, StatusCode::CONFLICT);
        assert_eq!(again.body["received"], 10);
        let ahead = bytes(&app, &format!("{url}?offset=15"), b"56789".to_vec()).await;
        assert_eq!(ahead.status, StatusCode::CONFLICT);
        assert_eq!(ahead.body["received"], 10);
        // A part that runs past the announced size is refused and keeps nothing.
        let past_end = bytes(&app, &format!("{url}?offset=10"), vec![b'x'; 12]).await;
        assert_eq!(past_end.status, StatusCode::BAD_REQUEST);
        let rest = bytes(&app, &format!("{url}?offset=10"), b"abcdefghij".to_vec()).await;
        assert_eq!(rest.body, json!({"received": 20, "complete": true}));

        let finished = call(
            &app,
            &admin,
            Method::POST,
            &format!("/api/w/{notes}/uploads/{upload}/complete"),
            None,
        )
        .await;
        assert_eq!(finished.status, StatusCode::OK, "{}", finished.body);
        assert_eq!(finished.body["path"], "talk.txt");
        assert_eq!(finished.body["size"], 20);
        let stored = std::fs::read(root.path().join("Notes/talk.txt")).expect("the file");
        assert_eq!(stored, b"0123456789abcdefghij");
        // Nothing is left of the session.
        let gone = bytes(&app, &format!("{url}?offset=20"), b"!".to_vec()).await;
        assert_eq!(gone.status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_part_bigger_than_8_mib_must_be_the_rest_of_the_file() {
        let root = tempfile::tempdir().expect("a folder");
        let (_, app, admin, notes) = served_app(root.path()).await;
        let size = CHUNK + 10;
        let session = offer(&app, &admin, &notes, "big.bin", size).await;
        let url = format!("/api/uploads/{}", ticket_of(&session));
        let too_long = bytes(
            &app,
            &format!("{url}?offset=0"),
            vec![7u8; CHUNK as usize + 1],
        )
        .await;
        assert_eq!(too_long.status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(too_long.body["error"], "too_large");
        // Nothing was kept, so the file goes on from zero in parts of at most 8 MiB.
        let part = bytes(&app, &format!("{url}?offset=0"), vec![7u8; CHUNK as usize]).await;
        assert_eq!(part.body["received"], CHUNK);
        let last = bytes(&app, &format!("{url}?offset={CHUNK}"), vec![7u8; 10]).await;
        assert_eq!(last.body, json!({"received": size, "complete": true}));
    }

    #[tokio::test]
    async fn a_ticket_is_a_secret_that_lapses_with_its_session_and_its_part() {
        let root = tempfile::tempdir().expect("a folder");
        let (state, app, admin, notes) = served_app(root.path()).await;
        let session = offer(&app, &admin, &notes, "note.txt", 4).await;
        let ticket = ticket_of(&session);
        // A ticket that differs in its last character is not that session.
        let mut wrong = ticket.clone();
        wrong.pop();
        wrong.push(if ticket.ends_with('a') { 'b' } else { 'a' });
        let refused = bytes(
            &app,
            &format!("/api/uploads/{wrong}?offset=0"),
            b"ab".to_vec(),
        )
        .await;
        assert_eq!(refused.status, StatusCode::NOT_FOUND);
        assert_eq!(refused.body["error"], "not_found");

        let part = bytes(
            &app,
            &format!("/api/uploads/{ticket}?offset=0"),
            b"ab".to_vec(),
        )
        .await;
        assert_eq!(part.body["received"], 2);
        let parts_dir = root.path().join("Notes/.otake/tmp");
        assert_eq!(
            std::fs::read_dir(&parts_dir).expect("the folder").count(),
            1
        );

        state.uploads.lapse_all();
        let late = bytes(
            &app,
            &format!("/api/uploads/{ticket}?offset=2"),
            b"cd".to_vec(),
        )
        .await;
        assert_eq!(late.status, StatusCode::NOT_FOUND);
        assert_eq!(
            std::fs::read_dir(&parts_dir).expect("the folder").count(),
            0
        );
        let finish = call(
            &app,
            &admin,
            Method::POST,
            &format!(
                "/api/w/{notes}/uploads/{}/complete",
                session["id"].as_str().unwrap_or_default()
            ),
            None,
        )
        .await;
        assert_eq!(finish.status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_member_uploads_only_where_they_may_write_and_a_session_stays_in_its_workspace() {
        let root = tempfile::tempdir().expect("a folder");
        let (state, app, admin, notes) = served_app(root.path()).await;
        let second = state
            .create_workspace("Second", None, false)
            .await
            .expect("a workspace")
            .id;
        let viewer = member(&app, &admin, &notes, "viewer@example.com", "viewer").await;
        let editor = member(&app, &admin, &second, "editor@example.com", "editor").await;

        let refused = call(
            &app,
            &viewer,
            Method::POST,
            &format!("/api/w/{notes}/uploads"),
            Some(json!({"name": "a.txt", "size": 1, "direct": false})),
        )
        .await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);

        let session = offer(&app, &editor, &second, "a.txt", 0).await;
        let upload = session["id"].as_str().expect("an id").to_owned();
        // A workspace the editor does not have is not there for them.
        let elsewhere = call(
            &app,
            &editor,
            Method::POST,
            &format!("/api/w/{notes}/uploads"),
            Some(json!({"name": "a.txt", "size": 1, "direct": false})),
        )
        .await;
        assert_eq!(elsewhere.status, StatusCode::NOT_FOUND);
        // A session of one workspace is not usable through another.
        let through_other = call(
            &app,
            &editor,
            Method::POST,
            &format!("/api/w/{notes}/uploads/{upload}/complete"),
            None,
        )
        .await;
        assert_eq!(through_other.status, StatusCode::NOT_FOUND);
        let given_up = call(
            &app,
            &editor,
            Method::DELETE,
            &format!("/api/w/{notes}/uploads/{upload}"),
            None,
        )
        .await;
        assert_eq!(given_up.status, StatusCode::NOT_FOUND);

        let stored = call(
            &app,
            &editor,
            Method::POST,
            &format!("/api/w/{second}/uploads/{upload}/complete"),
            None,
        )
        .await;
        assert_eq!(stored.status, StatusCode::OK, "{}", stored.body);
        assert_eq!(stored.body["path"], "a.txt");
        assert!(root.path().join("Second/a.txt").is_file());
        assert!(!root.path().join("Notes/a.txt").exists());
    }
}
