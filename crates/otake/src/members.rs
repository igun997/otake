//! Accounts on a server (`docs/api.md`, "Members"): signing in with email and
//! password, invitations into a workspace, password resets, a member's own
//! settings, the mail server an admin configures, and the summaries of
//! changes mailed to members.
//!
//! The app on someone's own machine has no accounts: nothing here applies to
//! it except signing in to a server.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use otake_core::Error;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::http::{origin, session_cookie, Admin, ApiError};
use crate::instance::{
    check_email, InviteEntry, MailSection, MailSecurity, MemberRole, Membership, UserEntry,
};
use crate::mail::{self, Mail};
use crate::state::{AppEvent, AppState, Caller, Mode};

type App = State<Arc<AppState>>;
type Api<T = Json<Value>> = Result<T, ApiError>;

const MIN_PASSWORD: usize = 10;
const MAX_PASSWORD: usize = 200;
/// Wrong passwords for one address before sign-in pauses for it.
const MAX_FAILURES: u32 = 8;
const FAILURE_WINDOW_MS: i64 = 15 * 60 * 1000;
/// One reset mail per address in this time.
const MAIL_GAP_MS: i64 = 60 * 1000;
/// Entries kept before the oldest knowledge is dropped: guessing at many
/// addresses must not grow this without bound.
const MAX_TRACKED: usize = 10_000;

// ----- throttling -----------------------------------------------------------

#[derive(Default)]
pub struct Throttle {
    /// Per address: failed sign-ins and when the first of them was.
    failures: Mutex<HashMap<String, (u32, i64)>>,
    /// Per address: when the last reset mail was asked for.
    mails: Mutex<HashMap<String, i64>>,
}

impl Throttle {
    fn blocked(&self, key: &str, now: i64) -> bool {
        let failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
        failures
            .get(key)
            .is_some_and(|(count, since)| *count >= MAX_FAILURES && now - since < FAILURE_WINDOW_MS)
    }

    fn failed(&self, key: &str, now: i64) {
        let mut failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
        if failures.len() >= MAX_TRACKED {
            failures.retain(|_, (_, since)| now - *since < FAILURE_WINDOW_MS);
        }
        if failures.len() >= MAX_TRACKED {
            failures.clear();
        }
        let entry = failures.entry(key.to_owned()).or_insert((0, now));
        if now - entry.1 >= FAILURE_WINDOW_MS {
            *entry = (0, now);
        }
        entry.0 += 1;
    }

    fn cleared(&self, key: &str) {
        self.failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
    }

    fn may_mail(&self, key: &str, now: i64) -> bool {
        let mut mails = self.mails.lock().unwrap_or_else(PoisonError::into_inner);
        if mails.len() >= MAX_TRACKED {
            mails.retain(|_, last| now - *last < MAIL_GAP_MS);
        }
        if mails.len() >= MAX_TRACKED {
            return false;
        }
        match mails.get(key) {
            Some(last) if now - last < MAIL_GAP_MS => false,
            _ => {
                mails.insert(key.to_owned(), now);
                true
            }
        }
    }
}

// ----- passwords ------------------------------------------------------------

fn check_password(password: &str) -> Result<(), ApiError> {
    let length = password.chars().count();
    if (MIN_PASSWORD..=MAX_PASSWORD).contains(&length) {
        Ok(())
    } else {
        Err(ApiError::invalid(format!(
            "a password is {MIN_PASSWORD} to {MAX_PASSWORD} characters"
        )))
    }
}

fn hash_now(password: &str) -> Result<String, Error> {
    // 24 bytes from the system's random source, by way of two UUIDs.
    let mut seed = [0u8; 32];
    for chunk in seed.chunks_mut(16) {
        chunk.copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    }
    let salt = SaltString::encode_b64(seed.get(..24).unwrap_or(&seed))
        .map_err(|e| Error::internal(format!("cannot salt the password: {e}")))?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|e| Error::internal(format!("cannot hash the password: {e}")))
}

/// Argon2id is slow on purpose: off the async threads.
async fn hash_password(password: String) -> Result<String, ApiError> {
    check_password(&password)?;
    tokio::task::spawn_blocking(move || hash_now(&password))
        .await
        .map_err(|e| Error::internal(e.to_string()))?
        .map_err(ApiError::from)
}

async fn password_matches(password: String, stored: String) -> bool {
    tokio::task::spawn_blocking(move || {
        PasswordHash::new(&stored).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(password.as_bytes(), &hash)
                .is_ok()
        })
    })
    .await
    .unwrap_or(false)
}

/// A hash no password matches, checked for unknown addresses so that an
/// answer takes as long whether or not the account exists.
fn nobody() -> String {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| hash_now(&uuid::Uuid::new_v4().to_string()).unwrap_or_default())
        .clone()
}

/// The account of `email` when `password` is its password.
async fn sign_in(state: &AppState, email: &str, password: String) -> Result<UserEntry, ApiError> {
    let key = email.trim().to_lowercase();
    let now = otake_core::now_ms();
    if state.throttle.blocked(&key, now) {
        return Err(ApiError::too_many(
            "too many wrong passwords for this address: wait 15 minutes, or reset the password",
        ));
    }
    let user = state.instance().user_by_email(&key).cloned();
    let stored = user
        .as_ref()
        .map_or_else(nobody, |user| user.password.clone());
    let matches = password_matches(password, stored).await;
    match user {
        Some(user) if matches => {
            state.throttle.cleared(&key);
            Ok(user)
        }
        _ => {
            state.throttle.failed(&key, now);
            Err(ApiError::unauthorized_with("wrong email or password"))
        }
    }
}

// ----- shapes ---------------------------------------------------------------

pub fn me(user: &UserEntry) -> Value {
    json!({"id": user.id, "name": user.name, "email": user.email})
}

fn member_json(user: &UserEntry, membership: &Membership) -> Value {
    json!({
        "id": user.id,
        "name": user.name,
        "email": user.email,
        "role": membership.role,
        "joined": membership.joined,
        "last_seen": user.last_seen,
    })
}

fn invite_json(invite: &InviteEntry) -> Value {
    json!({
        "id": invite.id,
        "email": invite.email,
        "role": invite.role,
        "created": invite.created,
        "expires": invite.expires,
        "mailed": invite.mailed,
    })
}

fn signed_in(state: &AppState, user: &UserEntry) -> Api<Response> {
    let cookie = state.member_cookie(user)?;
    Ok((
        StatusCode::NO_CONTENT,
        [(header::SET_COOKIE, session_cookie(&cookie))],
    )
        .into_response())
}

fn server_only(state: &AppState) -> Result<(), ApiError> {
    match state.mode {
        Mode::Server => Ok(()),
        Mode::Desktop => Err(Error::not_found(
            "the app on this machine has no members and sends no mail: this is for a server",
        )
        .into()),
    }
}

/// What links in mails start with, remembered for mails no request causes.
fn link_base(state: &AppState, headers: &HeaderMap) -> String {
    let base = origin(state, headers);
    *state
        .seen_origin
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(base.clone());
    base
}

/// Send `mail` when mail is set up. `Ok(false)`: it is not.
async fn deliver(state: &AppState, to: &str, mail: &Mail) -> Result<bool, Error> {
    let settings = state.instance().file().mail.clone();
    if !settings.configured() {
        return Ok(false);
    }
    mail::send(&settings, to, mail).await.map(|()| true)
}

// ----- signing in -----------------------------------------------------------

#[derive(Deserialize)]
pub struct Login {
    token: Option<String>,
    email: Option<String>,
    password: Option<String>,
    /// A program signing in for a member: it gets a token instead of a cookie.
    device: Option<String>,
}

/// `POST /api/login`: a token, or an email and its password.
pub async fn login(State(state): App, Json(body): Json<Login>) -> Api<Response> {
    if let Some(token) = body.token {
        let (_, cookie) = state
            .authenticate(&token)
            .ok_or_else(|| ApiError::unauthorized_with("a valid access token is required"))?;
        return Ok((
            StatusCode::NO_CONTENT,
            [(header::SET_COOKIE, session_cookie(&cookie))],
        )
            .into_response());
    }
    let (Some(email), Some(password)) = (body.email, body.password) else {
        return Err(ApiError::invalid(
            "give a token, or an email and its password",
        ));
    };
    let user = sign_in(&state, &email, password).await?;
    match body.device {
        None => signed_in(&state, &user),
        Some(device) => {
            let mut instance = state.instance();
            let (_, secret) = instance.device_token(&user.id, &device)?;
            instance.save()?;
            Ok(Json(json!({"token": secret, "user": me(&user)})).into_response())
        }
    }
}

#[derive(Deserialize)]
struct Forgot {
    email: String,
}

/// `POST /api/password/forgot`: always 204, whether or not the account exists.
async fn forgot(State(state): App, headers: HeaderMap, Json(body): Json<Forgot>) -> StatusCode {
    let key = body.email.trim().to_lowercase();
    let now = otake_core::now_ms();
    if !state.throttle.may_mail(&key, now) {
        return StatusCode::NO_CONTENT;
    }
    let base = origin(&state, &headers);
    let pending = {
        let mut instance = state.instance();
        let user = instance.user_by_email(&key).cloned();
        match user {
            Some(user) if instance.file().mail.configured() => {
                let code = instance.start_reset(&user.id, now);
                match instance.save() {
                    Ok(()) => Some((user.email, code)),
                    Err(e) => {
                        tracing::warn!("could not store the reset link: {e}");
                        None
                    }
                }
            }
            _ => None,
        }
    };
    // In the background: how long the mail server takes must not show
    // whether the address has an account.
    if let Some((email, code)) = pending {
        tokio::spawn(async move {
            let mail = mail::password_reset(&format!("{base}/reset/{code}"));
            if let Err(e) = deliver(&state, &email, &mail).await {
                tracing::warn!("the reset mail was not sent: {e}");
            }
        });
    }
    StatusCode::NO_CONTENT
}

async fn reset_get(State(state): App, Path(code): Path<String>) -> Api {
    let instance = state.instance();
    let user = instance
        .find_reset(&code, otake_core::now_ms())
        .ok_or_else(|| Error::not_found("this link is no longer valid"))?;
    Ok(Json(json!({"email": user.email})))
}

#[derive(Deserialize)]
struct NewPassword {
    password: String,
}

async fn reset_post(
    State(state): App,
    Path(code): Path<String>,
    Json(body): Json<NewPassword>,
) -> Api<StatusCode> {
    let now = otake_core::now_ms();
    if state.instance().find_reset(&code, now).is_none() {
        return Err(Error::not_found("this link is no longer valid").into());
    }
    let hash = hash_password(body.password).await?;
    let mut instance = state.instance();
    let user = instance.finish_reset(&code, hash, now)?;
    instance.save()?;
    state.throttle.cleared(&user.email);
    Ok(StatusCode::NO_CONTENT)
}

// ----- invitations (the page a mail links to) -------------------------------

async fn invite_get(State(state): App, Path(code): Path<String>) -> Api {
    let invite = state
        .instance()
        .find_invite(&code, otake_core::now_ms())
        .cloned()
        .ok_or_else(|| Error::not_found("this invitation is no longer valid"))?;
    let workspace = state.workspace_info(&invite.workspace).await?;
    Ok(Json(json!({
        "email": invite.email,
        "workspace": workspace.name,
        "workspace_id": workspace.id,
        "role": invite.role,
        "known": state.instance().user_by_email(&invite.email).is_some(),
    })))
}

#[derive(Deserialize)]
struct Join {
    name: Option<String>,
    password: Option<String>,
}

async fn invite_post(
    State(state): App,
    Path(code): Path<String>,
    Json(body): Json<Join>,
) -> Api<Response> {
    let now = otake_core::now_ms();
    let known = {
        let instance = state.instance();
        let invite = instance
            .find_invite(&code, now)
            .ok_or_else(|| Error::not_found("this invitation is no longer valid"))?;
        instance.user_by_email(&invite.email).is_some()
    };
    let account = if known {
        None
    } else {
        let name = body
            .name
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| ApiError::invalid("your name is needed"))?;
        let password = body
            .password
            .ok_or_else(|| ApiError::invalid("a password is needed"))?;
        Some((name, hash_password(password).await?))
    };
    let user = {
        let mut instance = state.instance();
        let user = instance.accept_invite(
            &code,
            account
                .as_ref()
                .map(|(name, hash)| (name.as_str(), hash.clone())),
            now,
        )?;
        instance.save()?;
        user
    };
    state.notify(AppEvent::Workspaces);
    signed_in(&state, &user)
}

// ----- a member's own settings ----------------------------------------------

fn member_of(state: &AppState, caller: &Caller) -> Result<UserEntry, ApiError> {
    caller
        .user()
        .and_then(|id| state.instance().user(id).cloned())
        .ok_or_else(|| Error::not_found("this is for a signed-in member").into())
}

async fn account_get(State(state): App, Extension(caller): Extension<Caller>) -> Api {
    let user = member_of(&state, &caller)?;
    let names: HashMap<String, String> = state
        .workspaces()
        .await
        .into_iter()
        .map(|workspace| (workspace.id, workspace.name))
        .collect();
    let workspaces: Vec<Value> = user
        .workspaces
        .iter()
        .filter_map(|m| {
            Some(json!({
                "id": m.workspace,
                "name": names.get(&m.workspace)?,
                "role": m.role,
                "notify": m.notify,
            }))
        })
        .collect();
    Ok(Json(json!({"user": me(&user), "workspaces": workspaces})))
}

#[derive(Deserialize)]
struct PasswordChange {
    current: String,
    new: String,
}

#[derive(Deserialize)]
struct AccountChange {
    name: Option<String>,
    password: Option<PasswordChange>,
}

async fn account_put(
    State(state): App,
    Extension(caller): Extension<Caller>,
    Json(body): Json<AccountChange>,
) -> Api<Response> {
    let user = member_of(&state, &caller)?;
    let hash = match body.password {
        Some(change) => {
            if !password_matches(change.current, user.password.clone()).await {
                return Err(ApiError::forbidden("the current password is wrong"));
            }
            Some(hash_password(change.new).await?)
        }
        None => None,
    };
    let changed = {
        let mut instance = state.instance();
        let entry = instance
            .user_mut(&user.id)
            .ok_or_else(|| Error::not_found("this is for a signed-in member"))?;
        if let Some(name) = body.name.as_deref().map(str::trim) {
            if name.is_empty() || name.chars().count() > 40 {
                return Err(ApiError::invalid("a name is 1 to 40 characters"));
            }
            entry.name = name.to_owned();
        }
        if let Some(hash) = &hash {
            entry.password.clone_from(hash);
        }
        let changed = entry.clone();
        instance.save()?;
        changed
    };
    // A new password ends every session; this one goes on with a new cookie.
    let mut response = Json(me(&changed)).into_response();
    if hash.is_some() {
        let cookie = state.member_cookie(&changed)?;
        response
            .headers_mut()
            .insert(header::SET_COOKIE, session_cookie(&cookie));
    }
    Ok(response)
}

#[derive(Deserialize)]
struct Notify {
    workspace: String,
    notify: bool,
}

async fn account_notify(
    State(state): App,
    Extension(caller): Extension<Caller>,
    Json(body): Json<Notify>,
) -> Api<StatusCode> {
    let user = member_of(&state, &caller)?;
    let mut instance = state.instance();
    let membership = instance
        .user_mut(&user.id)
        .and_then(|user| {
            user.workspaces
                .iter_mut()
                .find(|m| m.workspace == body.workspace)
        })
        .ok_or_else(|| Error::not_found("no such workspace"))?;
    membership.notify = body.notify;
    // Turning it on starts from now, not from everything missed meanwhile.
    membership.notified = otake_core::now_ms();
    instance.save()?;
    Ok(StatusCode::NO_CONTENT)
}

// ----- the members of a workspace (admin) -----------------------------------

async fn members_list(State(state): App, _: Admin, Path(id): Path<String>) -> Api {
    server_only(&state)?;
    state.workspace_info(&id).await?;
    let instance = state.instance();
    let now = otake_core::now_ms();
    let members: Vec<Value> = instance
        .members_of(&id)
        .into_iter()
        .map(|(user, membership)| member_json(user, membership))
        .collect();
    let invites: Vec<Value> = instance
        .file()
        .invites
        .iter()
        .filter(|invite| invite.workspace == id && now < invite.expires)
        .map(invite_json)
        .collect();
    Ok(Json(json!({
        "members": members,
        "invites": invites,
        "mail": instance.file().mail.configured(),
    })))
}

/// What the admin gets back for a link that was made: the link itself, and
/// whether a mail carried it out.
async fn handed_over(state: &AppState, to: &str, mail: &Mail) -> (bool, Option<String>) {
    match deliver(state, to, mail).await {
        Ok(mailed) => (mailed, None),
        Err(e) => (false, Some(e.to_string())),
    }
}

async fn invited(
    state: &AppState,
    headers: &HeaderMap,
    workspace: &str,
    invite: InviteEntry,
    code: &str,
) -> Api {
    let link = format!("{}/invite/{code}", link_base(state, headers));
    let mail = mail::invitation(workspace, invite.role, &link);
    let (mailed, mail_error) = handed_over(state, &invite.email, &mail).await;
    let mut invite = invite;
    if mailed {
        let mut instance = state.instance();
        instance.mark_mailed(&invite.id);
        instance.save()?;
        invite.mailed = true;
    }
    Ok(Json(json!({
        "invite": invite_json(&invite),
        "link": link,
        "mailed": mailed,
        "mail_error": mail_error,
    })))
}

#[derive(Deserialize)]
struct InviteBody {
    email: String,
    role: MemberRole,
}

async fn invite_create(
    State(state): App,
    _: Admin,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<InviteBody>,
) -> Api {
    server_only(&state)?;
    let workspace = state.workspace_info(&id).await?;
    let (invite, code) = {
        let mut instance = state.instance();
        let made = instance.invite(&body.email, &id, body.role, otake_core::now_ms())?;
        instance.save()?;
        made
    };
    invited(&state, &headers, &workspace.name, invite, &code).await
}

async fn invite_resend(
    State(state): App,
    _: Admin,
    headers: HeaderMap,
    Path((id, invite)): Path<(String, String)>,
) -> Api {
    server_only(&state)?;
    let workspace = state.workspace_info(&id).await?;
    let (invite, code) = {
        let mut instance = state.instance();
        let renewed = instance.renew_invite(&id, &invite, otake_core::now_ms())?;
        instance.save()?;
        renewed
    };
    invited(&state, &headers, &workspace.name, invite, &code).await
}

async fn invite_delete(
    State(state): App,
    _: Admin,
    Path((id, invite)): Path<(String, String)>,
) -> Api<StatusCode> {
    let mut instance = state.instance();
    instance.revoke_invite(&id, &invite)?;
    instance.save()?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct RoleBody {
    role: MemberRole,
}

async fn member_put(
    State(state): App,
    _: Admin,
    Path((id, user)): Path<(String, String)>,
    Json(body): Json<RoleBody>,
) -> Api {
    let member = {
        let mut instance = state.instance();
        instance.set_member_role(&id, &user, body.role)?;
        instance.save()?;
        instance
            .user(&user)
            .and_then(|user| Some(member_json(user, user.membership(&id)?)))
            .ok_or_else(|| Error::not_found("no such member"))?
    };
    state.notify(AppEvent::Workspaces);
    Ok(Json(member))
}

async fn member_delete(
    State(state): App,
    _: Admin,
    Path((id, user)): Path<(String, String)>,
) -> Api<StatusCode> {
    {
        let mut instance = state.instance();
        instance.remove_member(&id, &user)?;
        instance.save()?;
    }
    state.notify(AppEvent::Workspaces);
    Ok(StatusCode::NO_CONTENT)
}

async fn member_reset(
    State(state): App,
    _: Admin,
    headers: HeaderMap,
    Path((id, user)): Path<(String, String)>,
) -> Api {
    let (email, code) = {
        let mut instance = state.instance();
        let email = instance
            .user(&user)
            .filter(|user| user.membership(&id).is_some())
            .map(|user| user.email.clone())
            .ok_or_else(|| Error::not_found("no such member"))?;
        let code = instance.start_reset(&user, otake_core::now_ms());
        instance.save()?;
        (email, code)
    };
    let link = format!("{}/reset/{code}", link_base(&state, &headers));
    let (mailed, mail_error) = handed_over(&state, &email, &mail::password_reset(&link)).await;
    Ok(Json(
        json!({"link": link, "mailed": mailed, "mail_error": mail_error}),
    ))
}

// ----- the mail server (admin) ----------------------------------------------

fn mail_json(state: &AppState) -> Value {
    let instance = state.instance();
    let mail = &instance.file().mail;
    json!({
        "host": mail.host,
        "port": mail.port,
        "security": mail.security,
        "username": mail.username,
        "password_set": !mail.password.is_empty(),
        "from": mail.from,
        "from_name": mail.from_name,
        "public_url": instance.file().server.public_url,
        "configured": mail.configured(),
    })
}

async fn mail_get(State(state): App, _: Admin) -> Api {
    server_only(&state)?;
    Ok(Json(mail_json(&state)))
}

#[derive(Deserialize)]
struct MailBody {
    host: String,
    port: u16,
    security: MailSecurity,
    #[serde(default)]
    username: String,
    /// Absent or null keeps the stored password; empty clears it.
    password: Option<String>,
    #[serde(default)]
    from: String,
    #[serde(default)]
    from_name: String,
    #[serde(default)]
    public_url: String,
}

async fn mail_put(State(state): App, _: Admin, Json(body): Json<MailBody>) -> Api {
    server_only(&state)?;
    let host = body.host.trim().to_owned();
    let from = body.from.trim().to_owned();
    if !host.is_empty() {
        if host.contains(char::is_whitespace) || host.contains("://") {
            return Err(ApiError::invalid(
                "the SMTP host is a name such as smtp.example.com, without http:// and without a port",
            ));
        }
        if body.port == 0 {
            return Err(ApiError::invalid(
                "the SMTP port is a number from 1 to 65535",
            ));
        }
        check_email(&from).map_err(|_| {
            ApiError::invalid("the From address must be a mail address, such as otake@example.com")
        })?;
    }
    let public_url = match body.public_url.trim() {
        "" => String::new(),
        url => crate::instance::normalize_url(url)?,
    };
    {
        let mut instance = state.instance();
        let file = instance.file_mut();
        // A stored password belongs to the server and user it was entered for.
        let same_account = file.mail.host == host && file.mail.username == body.username.trim();
        let password = match body.password {
            Some(password) => password,
            None if same_account => file.mail.password.clone(),
            None => String::new(),
        };
        file.mail = MailSection {
            host,
            port: body.port,
            security: body.security,
            username: body.username.trim().to_owned(),
            password,
            from,
            from_name: body.from_name.trim().to_owned(),
        };
        file.server.public_url = public_url;
        instance.save()?;
    }
    Ok(Json(mail_json(&state)))
}

#[derive(Deserialize)]
struct TestBody {
    to: String,
}

async fn mail_test(State(state): App, _: Admin, Json(body): Json<TestBody>) -> Api<StatusCode> {
    server_only(&state)?;
    let to = check_email(&body.to)?;
    let settings = state.instance().file().mail.clone();
    mail::send(&settings, &to, &mail::test()).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ----- summaries of changes, by mail ----------------------------------------

/// A summary goes out once the first change it tells of is this old, so that
/// an afternoon of edits is one mail and not thirty.
const DIGEST_QUIET_MS: i64 = 10 * 60 * 1000;
/// What is older than this is not mailed any more (mail was off, or down).
const DIGEST_BACKLOG_MS: i64 = 24 * 60 * 60 * 1000;
const DIGEST_EVERY: std::time::Duration = std::time::Duration::from_secs(60);
/// Changes looked at for one summary.
const DIGEST_SCAN: usize = 500;

/// One change as a sentence: "Sari edited Plans/Launch.md".
fn sentence(revision: &otake_core::history::Revision) -> String {
    use otake_core::history::Action;
    let who = revision
        .by
        .as_ref()
        .map_or("Someone outside Otake", |by| by.name.as_str());
    match (&revision.action, &revision.from) {
        (Action::Moved, Some(from)) => format!("{who} moved {from} to {}", revision.path),
        (action, _) => {
            let did = match action {
                Action::Created => "created",
                Action::Edited => "edited",
                Action::Deleted => "deleted",
                Action::Moved => "moved",
                Action::Restored => "restored an earlier version of",
            };
            format!("{who} {did} {}", revision.path)
        }
    }
}

/// Mail every member who wants it what others changed in their workspaces
/// since their last summary. Returns how many mails went out.
pub async fn notify_once(state: &AppState, now: i64) -> usize {
    let (settings, base) = {
        let instance = state.instance();
        let fixed = instance
            .file()
            .server
            .public_url
            .trim()
            .trim_end_matches('/')
            .to_owned();
        let base = if fixed.is_empty() {
            state
                .seen_origin
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        } else {
            Some(fixed)
        };
        (instance.file().mail.clone(), base)
    };
    if !settings.configured() {
        return 0;
    }
    let mut sent = 0;
    for session in state.open_sessions().await {
        let id = session.id();
        let readers: Vec<(String, String, i64)> = state
            .instance()
            .members_of(&id)
            .into_iter()
            .filter(|(_, membership)| membership.notify)
            .map(|(user, membership)| {
                let since = membership.notified.max(now - DIGEST_BACKLOG_MS);
                (user.id.clone(), user.email.clone(), since)
            })
            .collect();
        let Some(earliest) = readers.iter().map(|(_, _, since)| *since).min() else {
            continue;
        };
        // Newest first.
        let activity = session.activity(earliest, DIGEST_SCAN);
        let link = base.as_ref().map(|base| format!("{base}/w/{id}"));
        for (user, email, since) in readers {
            let news: Vec<&otake_core::history::Revision> = activity
                .iter()
                .filter(|change| change.time > since)
                .filter(|change| change.by.as_ref().is_none_or(|by| by.id != user))
                .collect();
            let waited = news
                .last()
                .is_some_and(|first| now - first.time >= DIGEST_QUIET_MS);
            if !waited {
                continue;
            }
            let lines: Vec<String> = news.iter().map(|change| sentence(change)).collect();
            let mail = mail::digest(session.workspace().name(), &lines, link.as_deref());
            match mail::send(&settings, &email, &mail).await {
                Ok(()) => {
                    sent += 1;
                    let mut instance = state.instance();
                    if let Some(membership) = instance
                        .user_mut(&user)
                        .and_then(|user| user.workspaces.iter_mut().find(|m| m.workspace == id))
                    {
                        membership.notified = now;
                    }
                    if let Err(e) = instance.save() {
                        tracing::warn!("could not record the summary sent to {email}: {e}");
                    }
                }
                // Tried again on the next round.
                Err(e) => tracing::warn!("the summary for {email} was not sent: {e}"),
            }
        }
    }
    sent
}

/// Runs for as long as the server does.
pub async fn notifier(state: Arc<AppState>) {
    let mut round = tokio::time::interval(DIGEST_EVERY);
    round.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        round.tick().await;
        notify_once(&state, otake_core::now_ms()).await;
    }
}

// ----- routes ---------------------------------------------------------------

/// What works without being signed in.
pub fn public_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/login", post(login))
        .route("/api/password/forgot", post(forgot))
        .route(
            "/api/password/reset/{code}",
            get(reset_get).post(reset_post),
        )
        .route("/api/invite/{code}", get(invite_get).post(invite_post))
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/account", get(account_get).put(account_put))
        .route("/api/account/notify", put(account_notify))
        .route("/api/mail", get(mail_get).put(mail_put))
        .route("/api/mail/test", post(mail_test))
}

/// Below `/api/w/{id}`.
pub fn workspace_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/members", get(members_list))
        .route("/members/invite", post(invite_create))
        .route(
            "/members/invite/{invite}",
            axum::routing::delete(invite_delete),
        )
        .route("/members/invite/{invite}/resend", post(invite_resend))
        .route("/members/{user}", put(member_put).delete(member_delete))
        .route("/members/{user}/reset", post(member_reset))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::Role;
    use axum::body::Body;
    use axum::http::{Method, Request};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tower::ServiceExt;

    /// How a test signs its requests.
    #[derive(Clone)]
    enum As {
        Nobody,
        Token(String),
        Cookie(String),
    }

    struct Answer {
        status: StatusCode,
        cookie: Option<String>,
        body: Value,
    }

    async fn call(
        app: &Router,
        who: &As,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> Answer {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "notes.example")
            .header("x-forwarded-proto", "https");
        builder = match who {
            As::Nobody => builder,
            As::Token(token) => builder.header(header::AUTHORIZATION, format!("Bearer {token}")),
            As::Cookie(cookie) => builder.header(header::COOKIE, format!("otake_session={cookie}")),
        };
        let request = match body {
            Some(json) => builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json.to_string())),
            None => builder.body(Body::empty()),
        }
        .expect("a request");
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

    /// The code at the end of a link the server made.
    fn code_of(link: &str) -> String {
        link.rsplit('/').next().unwrap_or_default().to_owned()
    }

    /// A server with the workspaces `Notes` and `Second`, and its admin.
    async fn team(root: &std::path::Path) -> (Arc<AppState>, Router, As, String, String) {
        let (state, notes, _) = crate::state::testing::served(root).await;
        let (_, admin) = state
            .instance()
            .add_token("owner", Role::Admin, None)
            .expect("an admin token");
        let second = state
            .create_workspace("Second", None, false)
            .await
            .expect("a workspace")
            .id;
        let app = crate::http::router(state.clone());
        (state, app, As::Token(admin), notes, second)
    }

    /// Invite `email` into a workspace and join as a new account.
    async fn join(app: &Router, admin: &As, workspace: &str, email: &str, role: &str) -> As {
        let invited = call(
            app,
            admin,
            Method::POST,
            &format!("/api/w/{workspace}/members/invite"),
            Some(json!({"email": email, "role": role})),
        )
        .await;
        assert_eq!(invited.status, StatusCode::OK, "{}", invited.body);
        let code = code_of(invited.body["link"].as_str().expect("a link"));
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

    #[tokio::test]
    async fn a_member_sees_and_changes_only_what_they_were_invited_to() {
        let root = tempfile::tempdir().expect("a folder");
        let (state, app, admin, notes, second) = team(root.path()).await;
        for id in [&notes, &second] {
            let session = state.session(id).await.expect("the session");
            session
                .create_note("Plan.md", "# Plan\n")
                .await
                .expect("a note");
        }
        let editor = join(&app, &admin, &notes, "sari@example.com", "editor").await;

        // The app lists one workspace, with what she may do in it.
        let info = call(&app, &editor, Method::GET, "/api/app", None)
            .await
            .body;
        let listed = info["workspaces"].as_array().expect("workspaces");
        assert_eq!(listed.len(), 1, "{info}");
        assert_eq!(
            (&listed[0]["id"], &listed[0]["access"]),
            (&json!(notes), &json!("write"))
        );
        assert_eq!(info["user"]["email"], "sari@example.com");
        assert_eq!(
            (&info["admin"], &info["write"]),
            (&json!(false), &json!(true))
        );

        let note = |id: &str| format!("/api/w/{id}/note?path=Plan.md");
        let write = |who: As, id: String| {
            let app = app.clone();
            async move {
                call(
                    &app,
                    &who,
                    Method::PUT,
                    &format!("/api/w/{id}/note?path=Plan.md"),
                    Some(json!({"content": "# Changed\n"})),
                )
                .await
                .status
            }
        };
        assert_eq!(write(editor.clone(), notes.clone()).await, StatusCode::OK);
        // The other workspace does not exist for her: not to read, not to write.
        assert_eq!(
            call(&app, &editor, Method::GET, &note(&second), None)
                .await
                .status,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            write(editor.clone(), second.clone()).await,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("Second/Plan.md")).expect("the note"),
            "# Plan\n"
        );

        // What belongs to the admin is refused.
        for (method, uri, body) in [
            (
                Method::POST,
                "/api/workspaces".to_owned(),
                json!({"name": "Mine"}),
            ),
            (Method::PUT, format!("/api/w/{notes}/settings"), json!({})),
            (Method::GET, format!("/api/w/{notes}/members"), Value::Null),
            (
                Method::POST,
                format!("/api/w/{notes}/members/invite"),
                json!({"email": "x@example.com", "role": "editor"}),
            ),
            (Method::POST, format!("/api/w/{notes}/close"), Value::Null),
            (Method::GET, "/api/mail".to_owned(), Value::Null),
            (Method::GET, "/api/connections".to_owned(), Value::Null),
            (Method::GET, "/api/update".to_owned(), Value::Null),
            (
                Method::DELETE,
                format!("/api/workspaces/{notes}"),
                Value::Null,
            ),
        ] {
            let answer = call(&app, &editor, method.clone(), &uri, Some(body)).await;
            assert_eq!(answer.status, StatusCode::FORBIDDEN, "{method} {uri}");
        }
        assert!(!root.path().join("Mine").exists());

        // Over MCP the same borders hold.
        let mcp = |who: As, name: &'static str, arguments: Value| {
            let app = app.clone();
            async move {
                call(
                    &app,
                    &who,
                    Method::POST,
                    "/mcp",
                    Some(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": {"name": name, "arguments": arguments}})),
                )
                .await
                .body
            }
        };
        let seen = mcp(editor.clone(), "list_workspaces", json!({})).await;
        assert_eq!(
            seen["result"]["structuredContent"]["workspaces"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );
        let other = mcp(
            editor.clone(),
            "read",
            json!({"workspace": "Second", "path": "Plan.md"}),
        )
        .await;
        assert_eq!(other["result"]["isError"], true, "{other}");
        let made = mcp(editor.clone(), "create_workspace", json!({"name": "Mine"})).await;
        assert_eq!(made["result"]["isError"], true, "{made}");

        // A viewer of the second workspace reads it and changes nothing.
        let viewer = join(&app, &admin, &second, "budi@example.com", "viewer").await;
        assert_eq!(
            call(&app, &viewer, Method::GET, &note(&second), None)
                .await
                .status,
            StatusCode::OK
        );
        assert_eq!(
            write(viewer.clone(), second.clone()).await,
            StatusCode::FORBIDDEN
        );
        let appended = mcp(
            viewer.clone(),
            "append_note",
            json!({"path": "Plan.md", "content": "x"}),
        )
        .await;
        assert_eq!(appended["result"]["isError"], true, "{appended}");

        // Her own token acts as her, and no further; an app she allows too.
        let made = call(
            &app,
            &editor,
            Method::POST,
            "/api/tokens",
            Some(json!({"name": "laptop", "role": "device"})),
        )
        .await;
        assert_eq!(made.status, StatusCode::OK, "{}", made.body);
        let personal = As::Token(made.body["token"].as_str().expect("a secret").to_owned());
        assert_eq!(write(personal.clone(), notes.clone()).await, StatusCode::OK);
        assert_eq!(
            write(personal.clone(), second.clone()).await,
            StatusCode::NOT_FOUND
        );
        let refused = call(
            &app,
            &editor,
            Method::POST,
            "/api/tokens",
            Some(json!({"name": "root", "role": "admin"})),
        )
        .await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN);
        let hers = call(&app, &editor, Method::GET, "/api/tokens", None)
            .await
            .body;
        assert_eq!(
            hers.as_array().map(Vec::len),
            Some(1),
            "only her own: {hers}"
        );
        let all = call(&app, &admin, Method::GET, "/api/tokens", None)
            .await
            .body;
        assert!(all.as_array().is_some_and(|tokens| tokens
            .iter()
            .any(|token| token["owner"]["email"] == "sari@example.com")));
        let sari = info["user"]["id"].as_str().expect("an id").to_owned();
        let granted = state.instance().add_grant(
            "App",
            "client",
            Role::Admin,
            Some(&sari),
            otake_core::now_ms(),
        );
        let app_token = As::Token(granted.access);
        assert_eq!(
            write(app_token.clone(), second.clone()).await,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(&app, &app_token, Method::GET, "/api/mail", None)
                .await
                .status,
            StatusCode::FORBIDDEN
        );

        // Taken out of her last workspace, the account and its tokens are gone.
        let id = info["user"]["id"].as_str().expect("an id");
        let removed = call(
            &app,
            &admin,
            Method::DELETE,
            &format!("/api/w/{notes}/members/{id}"),
            None,
        )
        .await;
        assert_eq!(removed.status, StatusCode::NO_CONTENT);
        assert_eq!(
            call(&app, &editor, Method::GET, "/api/app", None)
                .await
                .status,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            write(personal, notes.clone()).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(write(app_token, notes).await, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn signing_in_resetting_and_changing_a_password() {
        let root = tempfile::tempdir().expect("a folder");
        let (_state, app, admin, notes, second) = team(root.path()).await;
        let first = join(&app, &admin, &notes, "sari@example.com", "editor").await;
        let login = |password: &'static str, device: Option<&'static str>| {
            let app = app.clone();
            async move {
                let mut body = json!({"email": "Sari@Example.com", "password": password});
                if let Some(device) = device {
                    body["device"] = json!(device);
                }
                call(&app, &As::Nobody, Method::POST, "/api/login", Some(body)).await
            }
        };
        let session = call(&app, &As::Nobody, Method::GET, "/api/session", None)
            .await
            .body;
        assert_eq!(
            (&session["accounts"], &session["authenticated"]),
            (&json!(true), &json!(false))
        );
        assert_eq!(
            login("not her password", None).await.status,
            StatusCode::UNAUTHORIZED
        );
        let signed = login("a long password", None).await;
        assert_eq!(signed.status, StatusCode::NO_CONTENT);
        let cookie = As::Cookie(signed.cookie.expect("a session"));
        let seen = call(&app, &cookie, Method::GET, "/api/session", None)
            .await
            .body;
        assert_eq!(seen["user"]["name"], "Sari");

        // A program gets a token instead, which works like her.
        let device = login("a long password", Some("thinkpad")).await;
        assert_eq!(device.status, StatusCode::OK);
        let token = As::Token(device.body["token"].as_str().expect("a token").to_owned());
        assert_eq!(
            call(
                &app,
                &token,
                Method::GET,
                &format!("/api/w/{notes}/tree"),
                None
            )
            .await
            .status,
            StatusCode::OK
        );

        // A second invitation needs no new account; it is hers once she takes it.
        let invited = call(
            &app,
            &admin,
            Method::POST,
            &format!("/api/w/{second}/members/invite"),
            Some(json!({"email": "sari@example.com", "role": "viewer"})),
        )
        .await;
        let code = code_of(invited.body["link"].as_str().expect("a link"));
        let shown = call(
            &app,
            &As::Nobody,
            Method::GET,
            &format!("/api/invite/{code}"),
            None,
        )
        .await
        .body;
        assert_eq!(
            (&shown["known"], &shown["workspace"], &shown["role"]),
            (&json!(true), &json!("Second"), &json!("viewer"))
        );
        assert_eq!(
            call(
                &app,
                &cookie,
                Method::GET,
                &format!("/api/w/{second}/tree"),
                None
            )
            .await
            .status,
            StatusCode::NOT_FOUND
        );
        let taken = call(
            &app,
            &As::Nobody,
            Method::POST,
            &format!("/api/invite/{code}"),
            Some(json!({})),
        )
        .await;
        assert_eq!(taken.status, StatusCode::NO_CONTENT);
        assert_eq!(
            call(
                &app,
                &cookie,
                Method::GET,
                &format!("/api/w/{second}/tree"),
                None
            )
            .await
            .status,
            StatusCode::OK
        );
        let used = call(
            &app,
            &As::Nobody,
            Method::GET,
            &format!("/api/invite/{code}"),
            None,
        )
        .await;
        assert_eq!(
            used.status,
            StatusCode::NOT_FOUND,
            "an invitation works once"
        );
        let again = call(
            &app,
            &admin,
            Method::POST,
            &format!("/api/w/{second}/members/invite"),
            Some(json!({"email": "sari@example.com", "role": "viewer"})),
        )
        .await;
        assert_eq!(again.status, StatusCode::CONFLICT);

        // Her settings: the summaries of one workspace off, and a new password.
        let account = call(&app, &cookie, Method::GET, "/api/account", None)
            .await
            .body;
        assert_eq!(
            account["workspaces"].as_array().map(Vec::len),
            Some(2),
            "{account}"
        );
        let off = call(
            &app,
            &cookie,
            Method::PUT,
            "/api/account/notify",
            Some(json!({"workspace": notes, "notify": false})),
        )
        .await;
        assert_eq!(off.status, StatusCode::NO_CONTENT);
        let wrong = call(
            &app,
            &cookie,
            Method::PUT,
            "/api/account",
            Some(json!({"password": {"current": "nope nope nope", "new": "another long one"}})),
        )
        .await;
        assert_eq!(wrong.status, StatusCode::FORBIDDEN);
        let changed = call(&app, &cookie, Method::PUT, "/api/account", Some(json!({"name": "Sari W", "password": {"current": "a long password", "new": "another long one"}}))).await;
        assert_eq!(changed.status, StatusCode::OK, "{}", changed.body);
        // Every older session ends; the one that changed it goes on.
        assert_eq!(
            call(&app, &cookie, Method::GET, "/api/app", None)
                .await
                .status,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            call(&app, &first, Method::GET, "/api/app", None)
                .await
                .status,
            StatusCode::UNAUTHORIZED
        );
        let fresh = As::Cookie(changed.cookie.expect("a new session"));
        assert_eq!(
            call(&app, &fresh, Method::GET, "/api/app", None)
                .await
                .status,
            StatusCode::OK
        );
        assert_eq!(
            login("a long password", None).await.status,
            StatusCode::UNAUTHORIZED
        );

        // The admin hands her a reset link: it works once.
        let id = account["user"]["id"].as_str().expect("an id");
        let reset = call(
            &app,
            &admin,
            Method::POST,
            &format!("/api/w/{notes}/members/{id}/reset"),
            None,
        )
        .await;
        assert_eq!(reset.body["mailed"], false, "no mail server is set up");
        let code = code_of(reset.body["link"].as_str().expect("a link"));
        let whose = call(
            &app,
            &As::Nobody,
            Method::GET,
            &format!("/api/password/reset/{code}"),
            None,
        )
        .await
        .body;
        assert_eq!(whose["email"], "sari@example.com");
        let short = call(
            &app,
            &As::Nobody,
            Method::POST,
            &format!("/api/password/reset/{code}"),
            Some(json!({"password": "short"})),
        )
        .await;
        assert_eq!(short.status, StatusCode::BAD_REQUEST);
        let set = call(
            &app,
            &As::Nobody,
            Method::POST,
            &format!("/api/password/reset/{code}"),
            Some(json!({"password": "the third password"})),
        )
        .await;
        assert_eq!(set.status, StatusCode::NO_CONTENT);
        let twice = call(
            &app,
            &As::Nobody,
            Method::POST,
            &format!("/api/password/reset/{code}"),
            Some(json!({"password": "the fourth password"})),
        )
        .await;
        assert_eq!(twice.status, StatusCode::NOT_FOUND);
        assert_eq!(
            login("the third password", None).await.status,
            StatusCode::NO_CONTENT
        );

        // Guessing is slowed down, also for the right password.
        for _ in 0..MAX_FAILURES {
            login("guess guess guess", None).await;
        }
        assert_eq!(
            login("the third password", None).await.status,
            StatusCode::TOO_MANY_REQUESTS
        );
    }

    /// An SMTP server for one mail: says what it must, hands the mail over.
    async fn mailbox() -> (
        u16,
        tokio::sync::oneshot::Receiver<(String, String, String)>,
    ) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("a connection");
            let (read, mut write) = stream.into_split();
            let mut lines = BufReader::new(read).lines();
            let mut say =
                async |text: &str| write.write_all(text.as_bytes()).await.expect("a write");
            say("220 test ESMTP\r\n").await;
            let (mut from, mut to, mut auth) = (String::new(), String::new(), String::new());
            while let Ok(Some(line)) = lines.next_line().await {
                let upper = line.to_uppercase();
                if upper.starts_with("EHLO") {
                    say("250-test\r\n250 AUTH PLAIN\r\n").await;
                } else if upper.starts_with("AUTH PLAIN") {
                    auth = line[10..].trim().to_owned();
                    say("235 ok\r\n").await;
                } else if upper.starts_with("MAIL FROM:") {
                    from = line[10..].to_owned();
                    say("250 ok\r\n").await;
                } else if upper.starts_with("RCPT TO:") {
                    to = line[8..].to_owned();
                    say("250 ok\r\n").await;
                } else if upper == "DATA" {
                    say("354 go on\r\n").await;
                    let mut data = String::new();
                    while let Ok(Some(line)) = lines.next_line().await {
                        if line == "." {
                            break;
                        }
                        data.push_str(&line);
                        data.push_str("\r\n");
                    }
                    say("250 taken\r\n").await;
                    let _ = tx.send((format!("{from} -> {to} auth {auth}"), data.clone(), data));
                    break;
                } else {
                    say("250 ok\r\n").await;
                }
            }
            // Answer QUIT, then go.
            if let Ok(Some(_)) = lines.next_line().await {
                say("221 bye\r\n").await;
            }
        });
        (port, rx)
    }

    /// The text of a quoted-printable part, as written.
    fn unfolded(data: &str) -> String {
        data.replace("=\r\n", "").replace("=3D", "=")
    }

    #[tokio::test]
    async fn members_are_mailed_what_others_changed_once_it_has_settled() {
        let root = tempfile::tempdir().expect("a folder");
        let (state, app, admin, notes, _) = team(root.path()).await;
        let sari = join(&app, &admin, &notes, "sari@example.com", "editor").await;
        let _budi = join(&app, &admin, &notes, "budi@example.com", "viewer").await;
        let (port, received) = mailbox().await;
        let saved = call(&app, &admin, Method::PUT, "/api/mail", Some(json!({
            "host": "127.0.0.1", "port": port, "security": "none",
            "from": "otake@example.com", "from_name": "Otake", "public_url": "https://wiki.example.com",
        }))).await;
        assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);

        // Sari writes a note. Nothing is mailed while the change is fresh.
        let made = call(
            &app,
            &sari,
            Method::POST,
            &format!("/api/w/{notes}/note"),
            Some(json!({"path": "Launch.md", "content": "# Launch\n"})),
        )
        .await;
        assert_eq!(made.status, StatusCode::OK, "{}", made.body);
        let now = otake_core::now_ms();
        assert_eq!(notify_once(&state, now + 60_000).await, 0);

        // Once it has settled, Budi hears of it. Sari does not: it was her change.
        assert_eq!(notify_once(&state, now + DIGEST_QUIET_MS + 1000).await, 1);
        let (envelope, data, _) = received.await.expect("the mail");
        assert!(envelope.contains("-> <budi@example.com>"), "{envelope}");
        let text = unfolded(&data);
        assert!(text.contains("Subject: Changes in Notes"), "{text}");
        assert!(text.contains("Sari created Launch.md"), "{text}");
        assert!(text.contains("https://wiki.example.com/w/"), "{text}");
        // Told once.
        assert_eq!(notify_once(&state, now + 2 * DIGEST_QUIET_MS).await, 0);
    }

    #[tokio::test]
    async fn an_invitation_is_mailed_through_the_configured_server_and_its_link_works() {
        let root = tempfile::tempdir().expect("a folder");
        let (_state, app, admin, notes, _) = team(root.path()).await;
        let (port, received) = mailbox().await;

        let unset = call(
            &app,
            &admin,
            Method::POST,
            "/api/mail/test",
            Some(json!({"to": "a@example.com"})),
        )
        .await;
        assert_eq!(unset.status, StatusCode::BAD_REQUEST);
        let saved = call(
            &app,
            &admin,
            Method::PUT,
            "/api/mail",
            Some(json!({
                "host": "127.0.0.1", "port": port, "security": "none",
                "username": "mailer", "password": "smtp-secret",
                "from": "otake@example.com", "from_name": "Team Otake",
                "public_url": "https://wiki.example.com/",
            })),
        )
        .await;
        assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
        assert_eq!(
            (&saved.body["configured"], &saved.body["password_set"]),
            (&json!(true), &json!(true))
        );
        assert!(
            !saved.body.to_string().contains("smtp-secret"),
            "the password is never shown"
        );
        assert_eq!(saved.body["public_url"], "https://wiki.example.com");

        let invited = call(
            &app,
            &admin,
            Method::POST,
            &format!("/api/w/{notes}/members/invite"),
            Some(json!({"email": "sari@example.com", "role": "editor"})),
        )
        .await;
        assert_eq!(invited.status, StatusCode::OK, "{}", invited.body);
        assert_eq!(
            (&invited.body["mailed"], &invited.body["mail_error"]),
            (&json!(true), &Value::Null)
        );
        let link = invited.body["link"].as_str().expect("a link").to_owned();
        assert!(
            link.starts_with("https://wiki.example.com/invite/"),
            "{link}"
        );

        let (envelope, data, _) = received.await.expect("the mail");
        assert!(
            envelope.contains("<otake@example.com> -> <sari@example.com>"),
            "{envelope}"
        );
        assert!(
            !envelope.ends_with("auth "),
            "it signed in to the mail server: {envelope}"
        );
        assert!(
            data.contains("Subject: You are invited to Notes on Otake"),
            "{data}"
        );
        assert!(data.contains("Team Otake"), "{data}");
        assert!(
            unfolded(&data).contains(&link),
            "the mail carries the link: {data}"
        );

        // The link in the mail is the one that lets her in.
        let code = code_of(&link);
        let joined = call(
            &app,
            &As::Nobody,
            Method::POST,
            &format!("/api/invite/{code}"),
            Some(json!({"name": "Sari", "password": "a long password"})),
        )
        .await;
        assert_eq!(joined.status, StatusCode::NO_CONTENT);
        let members = call(
            &app,
            &admin,
            Method::GET,
            &format!("/api/w/{notes}/members"),
            None,
        )
        .await
        .body;
        assert_eq!(members["members"][0]["email"], "sari@example.com");
        assert_eq!(members["invites"].as_array().map(Vec::len), Some(0));
        assert_eq!(members["mail"], true);

        // A mail server that is gone is said so, and the link is still handed over.
        let late = call(
            &app,
            &admin,
            Method::POST,
            &format!("/api/w/{notes}/members/invite"),
            Some(json!({"email": "budi@example.com", "role": "viewer"})),
        )
        .await;
        assert_eq!(late.status, StatusCode::OK);
        assert_eq!(late.body["mailed"], false);
        assert!(late.body["mail_error"]
            .as_str()
            .is_some_and(|e| !e.is_empty()));
        assert!(late.body["link"]
            .as_str()
            .is_some_and(|l| l.contains("/invite/")));
    }

    #[test]
    fn sign_in_pauses_after_repeated_failures_and_resumes() {
        let throttle = Throttle::default();
        for _ in 0..MAX_FAILURES - 1 {
            throttle.failed("a@example.com", 0);
        }
        assert!(!throttle.blocked("a@example.com", 1));
        throttle.failed("a@example.com", 1);
        assert!(throttle.blocked("a@example.com", 2));
        assert!(
            !throttle.blocked("b@example.com", 2),
            "another address is not held up"
        );
        assert!(
            !throttle.blocked("a@example.com", FAILURE_WINDOW_MS),
            "the pause ends"
        );
        throttle.failed("a@example.com", 3);
        throttle.cleared("a@example.com");
        assert!(
            !throttle.blocked("a@example.com", 4),
            "a right password clears it"
        );
    }

    #[test]
    fn one_reset_mail_a_minute_per_address() {
        let throttle = Throttle::default();
        assert!(throttle.may_mail("a@example.com", 0));
        assert!(!throttle.may_mail("a@example.com", MAIL_GAP_MS - 1));
        assert!(throttle.may_mail("b@example.com", 1));
        assert!(throttle.may_mail("a@example.com", MAIL_GAP_MS));
    }

    #[tokio::test]
    async fn a_password_is_stored_as_a_hash_only_it_matches() {
        assert!(hash_password("short".into()).await.is_err());
        let hash = hash_password("correct horse battery".into())
            .await
            .expect("a hash");
        assert!(hash.starts_with("$argon2id$"));
        assert!(!hash.contains("correct horse"));
        assert!(password_matches("correct horse battery".into(), hash.clone()).await);
        assert!(!password_matches("correct horse batterx".into(), hash).await);
        assert!(!password_matches("anything".into(), nobody()).await);
        assert!(!password_matches("anything".into(), String::new()).await);
    }
}
