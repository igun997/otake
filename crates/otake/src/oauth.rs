//! OAuth 2.1 for MCP clients that reach a server over the network (`docs/api.md`,
//! "OAuth"). The server is its own authorization server: an app registers
//! itself, the browser shows the consent screen of the web UI to someone who
//! is signed in, and the app trades the code it gets for an access token and a
//! refresh token. A connection made this way is a token like the ones made by
//! hand (it shows in Settings, Tokens and is revoked there), with an expiry.
//!
//! The desktop app does not offer any of this: `otake mcp` on the same machine
//! needs no sign-in.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use axum::extract::{RawQuery, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Form, Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use url::Url;

use crate::http::{origin, ApiError};
use crate::instance::{Access, Issued, Role, ACCESS_LIFETIME_MS};
use crate::state::{same, AppState, Caller, Mode};

/// An authorization code is traded in within this time or not at all.
const CODE_LIFETIME_MS: i64 = 5 * 60 * 1000;
/// Codes waiting at once; more means someone is approving in a loop.
const MAX_PENDING: usize = 64;
const MAX_REDIRECTS: usize = 5;
const MAX_REDIRECT_LEN: usize = 300;
const MAX_CLIENT_NAME: usize = 60;
/// What the challenge of `/mcp` asks apps to request. `admin` is given only
/// when the person at the consent screen picks it.
const DEFAULT_SCOPE: &str = "read write";

type App = State<Arc<AppState>>;

// ----- what is kept between the consent and the token request -------------

struct Code {
    client_id: String,
    client_name: String,
    redirect_uri: String,
    challenge: String,
    access: Access,
    /// The member who allowed the app: the connection acts as them.
    user: Option<String>,
    expires: i64,
}

/// Authorization codes by their SHA-256, each good for one token request.
#[derive(Default)]
pub struct Pending {
    codes: Mutex<HashMap<String, Code>>,
}

impl Pending {
    fn put(&self, code: &str, entry: Code, now: i64) {
        let mut codes = self.codes.lock().unwrap_or_else(PoisonError::into_inner);
        codes.retain(|_, code| now < code.expires);
        if codes.len() >= MAX_PENDING {
            codes.clear();
        }
        codes.insert(otake_core::sha256_hex(code.as_bytes()), entry);
    }

    fn take(&self, code: &str, now: i64) -> Option<Code> {
        self.codes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&otake_core::sha256_hex(code.as_bytes()))
            .filter(|code| now < code.expires)
    }
}

// ----- clients ------------------------------------------------------------

/// What an app said about itself when it registered. Nothing is stored: the
/// client id is this record, signed, so only ids this server made are taken.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Client {
    #[serde(rename = "n")]
    name: String,
    #[serde(rename = "r")]
    redirect_uris: Vec<String>,
    #[serde(rename = "t")]
    issued: i64,
}

fn signature(key: &str, payload: &str) -> Vec<u8> {
    // HMAC takes a key of any length, so this cannot fail.
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(key.as_bytes()) else {
        return Vec::new();
    };
    mac.update(payload.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

impl Client {
    fn id(&self, key: &str) -> String {
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(self).unwrap_or_default());
        let mac = URL_SAFE_NO_PAD.encode(signature(key, &payload));
        format!("{payload}.{mac}")
    }

    fn of(id: &str, key: &str) -> Option<Client> {
        let (payload, mac) = id.split_once('.')?;
        let expected = URL_SAFE_NO_PAD.encode(signature(key, payload));
        if !same(mac, &expected) {
            return None;
        }
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()
    }

    /// The registered return address `given` stands for. A program on the same
    /// machine listens on a port it picks at the moment, so for a loopback
    /// address the port is not compared (RFC 8252, 7.3).
    fn redirect(&self, given: Option<&str>) -> Option<String> {
        let Some(given) = given else {
            return match self.redirect_uris.as_slice() {
                [only] => Some(only.clone()),
                _ => None,
            };
        };
        if self.redirect_uris.iter().any(|known| known == given) {
            return Some(given.to_owned());
        }
        let wanted = Url::parse(given).ok().filter(is_loopback)?;
        self.redirect_uris
            .iter()
            .filter_map(|known| Url::parse(known).ok())
            .any(|known| {
                is_loopback(&known)
                    && known.host_str() == wanted.host_str()
                    && known.path() == wanted.path()
                    && known.query() == wanted.query()
            })
            .then(|| given.to_owned())
    }
}

fn is_loopback(url: &Url) -> bool {
    url.scheme() == "http"
        && matches!(
            url.host_str(),
            Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
        )
}

/// A return address an app may register: `https`, a program on the same
/// machine, or an app's own scheme (`cursor://…`). Never one a browser runs
/// or reads files with.
fn redirect_allowed(uri: &str) -> bool {
    if uri.len() > MAX_REDIRECT_LEN {
        return false;
    }
    let Ok(url) = Url::parse(uri) else {
        return false;
    };
    if url.fragment().is_some() {
        return false;
    }
    match url.scheme() {
        "https" => url.host_str().is_some(),
        "http" => is_loopback(&url),
        "javascript" | "data" | "vbscript" | "file" | "blob" | "about" | "ws" | "wss" | "ftp" => {
            false
        }
        _ => true,
    }
}

/// Who an address belongs to, for the consent screen.
fn host_of(uri: &str) -> String {
    match Url::parse(uri) {
        Ok(url) => match (url.host_str(), url.port()) {
            (Some(host), Some(port)) => format!("{host}:{port}"),
            (Some(host), None) => host.to_owned(),
            (None, _) => format!("{}:", url.scheme()),
        },
        Err(_) => uri.to_owned(),
    }
}

// ----- answers ------------------------------------------------------------

fn not_offered() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

fn metadata(body: Value) -> Response {
    (
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(body),
    )
        .into_response()
}

/// An OAuth error answer (RFC 6749, 5.2).
fn refused(status: StatusCode, error: &str, description: &str) -> Response {
    (
        status,
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(json!({"error": error, "error_description": description})),
    )
        .into_response()
}

fn scope_of(access: Access) -> &'static str {
    match access {
        Access::Read => "read",
        Access::Write => "read write",
        Access::Admin => "read write admin",
    }
}

/// `WWW-Authenticate` for a refused `/mcp` request: where an app learns how to
/// sign in. `None` in the desktop app, which offers no OAuth.
pub fn challenge(state: &AppState, headers: &HeaderMap) -> Option<HeaderValue> {
    if state.mode != Mode::Server {
        return None;
    }
    let error = if headers.contains_key(header::AUTHORIZATION) {
        "error=\"invalid_token\", "
    } else {
        ""
    };
    HeaderValue::from_str(&format!(
        "Bearer {error}resource_metadata=\"{}/.well-known/oauth-protected-resource\", scope=\"{DEFAULT_SCOPE}\"",
        origin(state, headers)
    ))
    .ok()
}

// ----- discovery ----------------------------------------------------------

async fn protected_resource(State(state): App, headers: HeaderMap) -> Response {
    if state.mode != Mode::Server {
        return not_offered();
    }
    let origin = origin(&state, &headers);
    metadata(json!({
        "resource": format!("{origin}/mcp"),
        "authorization_servers": [origin],
        "scopes_supported": ["read", "write"],
        "bearer_methods_supported": ["header"],
        "resource_name": "Otake",
    }))
}

async fn authorization_server(State(state): App, headers: HeaderMap) -> Response {
    if state.mode != Mode::Server {
        return not_offered();
    }
    let origin = origin(&state, &headers);
    metadata(json!({
        "issuer": origin,
        "authorization_endpoint": format!("{origin}/oauth/authorize"),
        "token_endpoint": format!("{origin}/oauth/token"),
        "registration_endpoint": format!("{origin}/oauth/register"),
        "scopes_supported": ["read", "write", "admin"],
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none"],
        "code_challenge_methods_supported": ["S256"],
        "authorization_response_iss_parameter_supported": true,
    }))
}

// ----- registration -------------------------------------------------------

/// `POST /oauth/register` (RFC 7591): an app names itself and where the
/// browser may return to. Anyone may call it; it stores nothing.
async fn register(State(state): App, Json(body): Json<Value>) -> Response {
    if state.mode != Mode::Server {
        return not_offered();
    }
    let invalid =
        |error: &str, description: &str| refused(StatusCode::BAD_REQUEST, error, description);
    let redirect_uris: Vec<String> = match body["redirect_uris"].as_array() {
        Some(uris) => uris
            .iter()
            .filter_map(|uri| uri.as_str().map(str::to_owned))
            .collect(),
        None => Vec::new(),
    };
    if redirect_uris.is_empty() || redirect_uris.len() > MAX_REDIRECTS {
        return invalid(
            "invalid_redirect_uri",
            "redirect_uris must name one to five addresses",
        );
    }
    if let Some(bad) = redirect_uris.iter().find(|uri| !redirect_allowed(uri)) {
        return invalid(
            "invalid_redirect_uri",
            &format!("{bad} is not https, a loopback http address or an app scheme"),
        );
    }
    if body["token_endpoint_auth_method"]
        .as_str()
        .is_some_and(|method| method != "none")
    {
        return invalid(
            "invalid_client_metadata",
            "only public clients are registered: token_endpoint_auth_method must be none",
        );
    }
    let name: String = body["client_name"]
        .as_str()
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_CLIENT_NAME)
        .collect();
    let now = otake_core::now_ms();
    let client = Client {
        name: if name.is_empty() {
            "An app".to_owned()
        } else {
            name
        },
        redirect_uris,
        issued: now / 1000,
    };
    let key = match state.signing_key() {
        Ok(key) => key,
        Err(error) => return error.into_response(),
    };
    (
        StatusCode::CREATED,
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(json!({
            "client_id": client.id(&key),
            "client_id_issued_at": client.issued,
            "client_name": client.name,
            "redirect_uris": client.redirect_uris,
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
        })),
    )
        .into_response()
}

// ----- the authorization request ------------------------------------------

/// A checked authorization request.
struct Asked {
    client_id: String,
    client: Client,
    redirect_uri: String,
    state: Option<String>,
    challenge: String,
    requested: Access,
}

enum Wrong {
    /// The app or its return address is not known: tell the person, send the
    /// browser nowhere.
    Shown(&'static str),
    /// Anything else goes back to the app.
    Returned(String),
}

/// `uri` with the query parameters of an authorization answer added.
fn answer_url(uri: &str, issuer: &str, state: Option<&str>, pairs: &[(&str, &str)]) -> String {
    let Ok(mut url) = Url::parse(uri) else {
        return uri.to_owned();
    };
    {
        let mut query = url.query_pairs_mut();
        for (key, value) in pairs {
            query.append_pair(key, value);
        }
        if let Some(state) = state {
            query.append_pair("state", state);
        }
        query.append_pair("iss", issuer);
    }
    url.into()
}

fn asked(state: &AppState, issuer: &str, query: &str) -> Result<Asked, Wrong> {
    let params: HashMap<String, String> = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    let param = |name: &str| {
        params
            .get(name)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    };
    let key = state
        .signing_key()
        .map_err(|_| Wrong::Shown("This Otake cannot read its configuration."))?;
    let client_id = param("client_id").unwrap_or("");
    let client = Client::of(client_id, &key).ok_or(Wrong::Shown(
        "This app is not registered with this Otake. Start the connection again from the app.",
    ))?;
    let redirect_uri = client.redirect(param("redirect_uri")).ok_or(Wrong::Shown(
        "The address this app wants to return to is not one it registered. Nothing was allowed.",
    ))?;
    let back = |error: &str, description: &str| {
        Wrong::Returned(answer_url(
            &redirect_uri,
            issuer,
            param("state"),
            &[("error", error), ("error_description", description)],
        ))
    };
    if param("response_type") != Some("code") {
        return Err(back(
            "unsupported_response_type",
            "response_type must be code",
        ));
    }
    let challenge = match (param("code_challenge"), param("code_challenge_method")) {
        (Some(challenge), Some("S256")) => challenge.to_owned(),
        _ => return Err(back("invalid_request", "PKCE with S256 is required")),
    };
    if let Some(resource) = param("resource") {
        let here = Url::parse(issuer).map(|url| url.origin()).ok();
        let there = Url::parse(resource).map(|url| url.origin()).ok();
        if here.is_none() || here != there {
            return Err(back("invalid_target", "resource is not this server"));
        }
    }
    // Admin is never preselected by what an app asks for.
    let requested = match param("scope") {
        Some(scope) if !scope.split(' ').any(|s| s == "write" || s == "admin") => Access::Read,
        _ => Access::Write,
    };
    Ok(Asked {
        client_id: client_id.to_owned(),
        client,
        redirect_uri,
        state: param("state").map(str::to_owned),
        challenge,
        requested,
    })
}

fn server_only(state: &AppState) -> Result<(), ApiError> {
    match state.mode {
        Mode::Server => Ok(()),
        Mode::Desktop => Err(ApiError::invalid(
            "the app on this machine needs no OAuth: use `otake mcp`",
        )),
    }
}

/// `GET /api/oauth/request?<the authorization request>`: what the consent
/// screen shows.
pub async fn request(
    State(state): App,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Result<Json<Value>, ApiError> {
    server_only(&state)?;
    let issuer = origin(&state, &headers);
    match asked(&state, &issuer, query.as_deref().unwrap_or("")) {
        Ok(asked) => Ok(Json(json!({
            "client_name": asked.client.name,
            "redirect_uri": asked.redirect_uri,
            "redirect_host": host_of(&asked.redirect_uri),
            "loopback": Url::parse(&asked.redirect_uri).is_ok_and(|url| is_loopback(&url)),
            "requested": asked.requested.min(caller.access),
            "max": caller.access,
        }))),
        Err(Wrong::Returned(redirect)) => Ok(Json(json!({"redirect": redirect}))),
        Err(Wrong::Shown(message)) => Err(ApiError::invalid(message)),
    }
}

#[derive(Deserialize)]
pub struct Decision {
    query: String,
    approve: bool,
    #[serde(default)]
    access: Option<Access>,
}

/// `POST /api/oauth/decision`: the person allowed or denied the app. Answers
/// with the address the browser goes to next.
pub async fn decision(
    State(state): App,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Json(body): Json<Decision>,
) -> Result<Json<Value>, ApiError> {
    server_only(&state)?;
    let issuer = origin(&state, &headers);
    let asked = match asked(&state, &issuer, body.query.trim_start_matches('?')) {
        Ok(asked) => asked,
        Err(Wrong::Returned(redirect)) => return Ok(Json(json!({"redirect": redirect}))),
        Err(Wrong::Shown(message)) => return Err(ApiError::invalid(message)),
    };
    let state_param = asked.state.as_deref();
    if !body.approve {
        return Ok(Json(json!({"redirect": answer_url(
            &asked.redirect_uri,
            &issuer,
            state_param,
            &[("error", "access_denied")],
        )})));
    }
    let access = body.access.unwrap_or(asked.requested);
    if access > caller.access {
        return Err(ApiError::forbidden(
            "you cannot give an app more access than your own token has",
        ));
    }
    let code = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let now = otake_core::now_ms();
    state.oauth.put(
        &code,
        Code {
            client_id: asked.client_id,
            client_name: asked.client.name,
            redirect_uri: asked.redirect_uri.clone(),
            challenge: asked.challenge,
            access,
            user: caller.user().map(str::to_owned),
            expires: now + CODE_LIFETIME_MS,
        },
        now,
    );
    Ok(Json(json!({"redirect": answer_url(
        &asked.redirect_uri,
        &issuer,
        state_param,
        &[("code", &code)],
    )})))
}

// ----- tokens -------------------------------------------------------------

#[derive(Deserialize)]
struct TokenRequest {
    grant_type: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    code_verifier: String,
    #[serde(default)]
    redirect_uri: Option<String>,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    refresh_token: String,
}

fn issued(state: &AppState, issued: &Issued) -> Response {
    if let Err(error) = state.instance().save() {
        return ApiError::from(error).into_response();
    }
    metadata(json!({
        "access_token": issued.access,
        "token_type": "Bearer",
        "expires_in": ACCESS_LIFETIME_MS / 1000,
        "refresh_token": issued.refresh,
        "scope": scope_of(issued.entry.role.access()),
    }))
}

/// `POST /oauth/token`: a code, or a refresh token, for a new pair of tokens.
async fn token(State(state): App, Form(body): Form<TokenRequest>) -> Response {
    if state.mode != Mode::Server {
        return not_offered();
    }
    let invalid_grant =
        |description: &str| refused(StatusCode::BAD_REQUEST, "invalid_grant", description);
    let now = otake_core::now_ms();
    match body.grant_type.as_str() {
        "authorization_code" => {
            let Some(code) = state.oauth.take(&body.code, now) else {
                return invalid_grant("the code is unknown, used or expired");
            };
            if code.client_id != body.client_id {
                return invalid_grant("the code was given to another client");
            }
            if body
                .redirect_uri
                .as_deref()
                .is_some_and(|uri| uri != code.redirect_uri)
            {
                return invalid_grant("redirect_uri is not the one the code was sent to");
            }
            let proof = URL_SAFE_NO_PAD.encode(Sha256::digest(body.code_verifier.as_bytes()));
            if !same(&proof, &code.challenge) {
                return invalid_grant("code_verifier does not match the code_challenge");
            }
            let grant = state.instance().add_grant(
                &code.client_name,
                &code.client_id,
                Role::of(code.access),
                code.user.as_deref(),
                now,
            );
            issued(&state, &grant)
        }
        "refresh_token" => {
            let renewed = state
                .instance()
                .refresh_grant(&body.refresh_token, &body.client_id, now);
            match renewed {
                Some(grant) => issued(&state, &grant),
                None => invalid_grant("the refresh token is unknown, used or expired"),
            }
        }
        _ => refused(
            StatusCode::BAD_REQUEST,
            "unsupported_grant_type",
            "grant_type is authorization_code or refresh_token",
        ),
    }
}

/// The routes an app calls before it holds a token.
pub fn public_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/.well-known/oauth-protected-resource",
            get(protected_resource),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(protected_resource),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(authorization_server),
        )
        .route("/oauth/register", post(register))
        .route("/oauth/token", post(token))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> Client {
        Client {
            name: "Claude".into(),
            redirect_uris: vec![
                "https://claude.ai/api/mcp/auth_callback".into(),
                "http://localhost:3000/callback".into(),
            ],
            issued: 1,
        }
    }

    #[test]
    fn a_client_id_is_taken_only_as_this_server_signed_it() {
        let id = client().id("key-one");
        assert_eq!(Client::of(&id, "key-one"), Some(client()));
        assert_eq!(Client::of(&id, "key-two"), None);

        // The same signature over another app's record.
        let (_, mac) = id.split_once('.').unwrap();
        let mut other = client();
        other.redirect_uris = vec!["https://evil.example/cb".into()];
        let forged = format!(
            "{}.{mac}",
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(&other).unwrap())
        );
        assert_eq!(Client::of(&forged, "key-one"), None);
        assert_eq!(Client::of("not-an-id", "key-one"), None);
    }

    #[test]
    fn the_return_address_is_one_the_app_registered() {
        let client = client();
        assert_eq!(
            client.redirect(Some("https://claude.ai/api/mcp/auth_callback")),
            Some("https://claude.ai/api/mcp/auth_callback".into())
        );
        // A program on the same machine may listen on another port.
        assert_eq!(
            client.redirect(Some("http://localhost:51234/callback")),
            Some("http://localhost:51234/callback".into())
        );
        for refused in [
            "https://claude.ai/api/mcp/auth_callback/x",
            "https://claude.ai.evil.example/api/mcp/auth_callback",
            "http://localhost:3000/other",
            "http://127.0.0.1:3000/callback",
            "https://localhost:3000/callback",
        ] {
            assert_eq!(client.redirect(Some(refused)), None, "{refused}");
        }
        // Two addresses: the app must say which.
        assert_eq!(client.redirect(None), None);
    }

    #[test]
    fn only_safe_return_addresses_are_registered() {
        for allowed in [
            "https://claude.ai/api/mcp/auth_callback",
            "http://127.0.0.1:8123/cb",
            "http://localhost/cb",
            "cursor://anysphere.cursor-mcp/oauth/callback",
        ] {
            assert!(redirect_allowed(allowed), "{allowed}");
        }
        for refused in [
            "http://example.com/cb",
            "javascript:alert(1)",
            "data:text/html,x",
            "file:///etc/passwd",
            "https://example.com/cb#fragment",
            "not a url",
        ] {
            assert!(!redirect_allowed(refused), "{refused}");
        }
    }

    #[test]
    fn a_code_is_good_once_and_only_in_time() {
        let pending = Pending::default();
        let code = |expires| Code {
            client_id: "c".into(),
            client_name: "App".into(),
            redirect_uri: "https://app.example/cb".into(),
            challenge: "x".into(),
            access: Access::Read,
            user: None,
            expires,
        };
        pending.put("one", code(100), 0);
        assert!(pending.take("one", 50).is_some());
        assert!(pending.take("one", 50).is_none());
        pending.put("late", code(100), 0);
        assert!(pending.take("late", 100).is_none());
    }

    #[test]
    fn an_answer_keeps_the_query_the_app_registered() {
        let url = answer_url(
            "https://app.example/cb?tenant=1",
            "https://notes.example",
            Some("xyz"),
            &[("code", "abc")],
        );
        assert_eq!(
            url,
            "https://app.example/cb?tenant=1&code=abc&state=xyz&iss=https%3A%2F%2Fnotes.example"
        );
    }
}
