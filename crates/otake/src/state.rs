//! What one running Otake holds: its mode, its instance configuration, the
//! registered workspaces with the open ones, and the app-level event channel.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use otake_core::adapter::{AdapterContext, AdapterFactory, BuiltinAdapter, KnowledgeAdapter};
use otake_core::app::{AppStore, RegisteredWorkspace};
use otake_core::history::{Actor, ActorKind};
use otake_core::remote::{RemoteWorkspace, Server};
use otake_core::session::{Host, Session};
use otake_core::settings::{AdapterKind, AdapterSettings, Fixed, FixedEndpoint};
use otake_core::workspace::Workspace;
use otake_core::Error;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::broadcast;

use crate::http::ApiError;
use crate::instance::{hash_secret, Access, Instance, ModelSection, UserEntry};
use crate::requirements::Installs;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const WELCOME: &str = "This folder is your workspace: every note is a Markdown file in it, and attachments sit next to them.\n\n\
- Link notes with `[[Note name]]`; a link to a note that does not exist yet creates it when clicked.\n\
- Embed files with `![[picture.png]]`, `![[recording.mp3]]`, `![[clip.mp4]]` or `![[paper.pdf]]`. \
Paste or drop a file into a note to add it.\n\
- Tag with `#tags`, find anything with the search tab, jump with the quick switcher (Ctrl/Cmd+O), \
run commands with the palette (Ctrl/Cmd+P).\n\
- The graph view shows how notes connect, and a `mermaid` code block draws a diagram.\n\
- Drop a meeting recording in: it is transcribed, and its menu writes the minutes.\n\n\
Settings decide which knowledge engine indexes the workspace and whether images, audio and video are only \
referenced or also transcribed and described.\n";

/// The adapters this build knows. A new knowledge engine is one more arm here.
struct Adapters;

#[async_trait]
impl AdapterFactory for Adapters {
    async fn create(
        &self,
        settings: &AdapterSettings,
        ctx: &AdapterContext,
    ) -> Arc<dyn KnowledgeAdapter> {
        match settings.kind {
            AdapterKind::Uteke => otake_uteke::create(&settings.uteke, ctx).await,
            AdapterKind::Builtin => Arc::new(BuiltinAdapter::new(&ctx.data_dir)),
        }
    }

    fn store_id(&self, settings: &AdapterSettings, ctx: &AdapterContext) -> String {
        match settings.kind {
            AdapterKind::Uteke => otake_uteke::store_id(&settings.uteke, ctx),
            AdapterKind::Builtin => "builtin".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// The app on someone's own machine: loopback, a token per run.
    Desktop,
    /// `otake serve`: configured tokens, workspaces under one root.
    Server,
}

/// Where a caller's access holds.
#[derive(Debug, Clone)]
enum Scope {
    /// Every workspace: a token of the server itself.
    All,
    /// The workspaces of one member, each with what the member may do there.
    Member {
        user: String,
        workspaces: Arc<HashMap<String, Access>>,
    },
}

/// Who makes a request.
#[derive(Debug, Clone)]
pub struct Caller {
    /// The most the caller may do in any workspace.
    pub access: Access,
    scope: Scope,
    /// Whose doing a change is, in the history of the files it touches.
    pub actor: Actor,
}

impl Caller {
    /// The owner of this machine or server: everything, everywhere.
    pub fn owner(actor: Actor) -> Caller {
        Caller {
            access: Access::Admin,
            scope: Scope::All,
            actor,
        }
    }

    /// Whoever a schedule runs for, with what they might do when they made it. A schedule
    /// belongs to one workspace, and its runs reach no other.
    pub(crate) fn acting(access: Access, actor: Actor) -> Caller {
        Caller {
            access,
            scope: Scope::All,
            actor,
        }
    }

    pub(crate) fn token(access: Access, id: &str, name: &str) -> Caller {
        Caller {
            access,
            scope: Scope::All,
            actor: Actor {
                id: id.to_owned(),
                name: name.to_owned(),
                kind: ActorKind::Token,
            },
        }
    }

    /// A member, with at most `cap` in each of their workspaces.
    fn member(user: &UserEntry, cap: Access) -> Caller {
        let workspaces: HashMap<String, Access> = user
            .workspaces
            .iter()
            .map(|m| (m.workspace.clone(), m.role.access().min(cap)))
            .collect();
        Caller {
            access: workspaces.values().copied().max().unwrap_or(Access::Read),
            scope: Scope::Member {
                user: user.id.clone(),
                workspaces: Arc::new(workspaces),
            },
            actor: Actor {
                id: user.id.clone(),
                name: user.name.clone(),
                kind: ActorKind::Member,
            },
        }
    }

    /// May administer this Otake: settings, tokens, members, mail.
    pub fn admin(&self) -> bool {
        self.everywhere() && self.access == Access::Admin
    }

    /// May change something somewhere.
    pub fn write(&self) -> bool {
        self.access >= Access::Write
    }

    /// Holds a token of the server itself, not an account.
    pub fn everywhere(&self) -> bool {
        matches!(self.scope, Scope::All)
    }

    /// The account the caller is, if it is one.
    pub fn user(&self) -> Option<&str> {
        match &self.scope {
            Scope::All => None,
            Scope::Member { user, .. } => Some(user),
        }
    }

    /// What the caller may do in a workspace; `None`: it is not theirs to see.
    pub fn in_workspace(&self, id: &str) -> Option<Access> {
        match &self.scope {
            Scope::All => Some(self.access),
            Scope::Member { workspaces, .. } => workspaces.get(id).copied(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppEvent {
    /// The list of workspaces, or the state of one, changed.
    Workspaces,
    /// What is installed, or an install's progress, changed.
    Requirements,
}

#[derive(Debug, Clone, Serialize)]
pub struct RemoteRef {
    pub connection: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkspaceInfo {
    pub id: String,
    pub name: String,
    pub path: String,
    pub open: bool,
    pub exists: bool,
    pub last_opened: i64,
    pub remote: Option<RemoteRef>,
    /// What the caller this was made for may do in it.
    pub access: Access,
}

pub struct AppState {
    pub mode: Mode,
    /// Server mode: the folder workspaces are created in.
    pub root: Option<PathBuf>,
    pub store: AppStore,
    pub events: broadcast::Sender<AppEvent>,
    pub installs: Installs,
    instance: Arc<Mutex<Instance>>,
    /// An admin token that lives as long as this process: the desktop app's
    /// own, or the one given to `otake serve` on the command line.
    runtime_token: Option<String>,
    sessions: tokio::sync::Mutex<HashMap<String, Arc<Session>>>,
    /// The unused launch code of the desktop window, if one was issued.
    launch_code: Mutex<Option<String>>,
    /// Authorization codes OAuth apps have not traded in yet.
    pub oauth: crate::oauth::Pending,
    /// Failed sign-ins and mails asked for, to slow down guessing and flooding.
    pub throttle: crate::members::Throttle,
    /// The address this server was last reached at by its admin: what links
    /// in mails start with while the configuration names no public address.
    pub seen_origin: Mutex<Option<String>>,
    /// Upload sessions in progress (`uploads.rs`).
    pub uploads: crate::uploads::Uploads,
    /// The bucket sync of each open workspace (`storage.rs`).
    pub storage: crate::storage::Runtime,
    /// The runs of each workspace's agent (`agent/`).
    pub agents: crate::agent::Agents,
    /// What is installed, and the instances running for workspaces (`plugins/`).
    pub plugins: crate::plugins::Plugins,
    /// The secrets the agent of each workspace may use (`vault.rs`).
    pub vault: crate::vault::Vault,
    host: Host,
}

/// How a member's session cookie starts.
const MEMBER_COOKIE: &str = "u.";
const SESSION_LIFETIME_MS: i64 = 30 * 24 * 60 * 60 * 1000;

fn session_proof(key: &str, user: &str, expires: i64, password: &str) -> String {
    use base64::Engine as _;
    use hmac::Mac as _;
    // HMAC takes a key of any length; should that ever fail, nothing matches.
    let Ok(mut mac) = hmac::Hmac::<sha2::Sha256>::new_from_slice(key.as_bytes()) else {
        return uuid::Uuid::new_v4().simple().to_string();
    };
    mac.update(format!("otake-member:{user}:{expires}:{password}").as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
}

/// The name of the person at this machine, for the history of their notes.
fn local_name() -> String {
    ["USER", "LOGNAME", "USERNAME"]
        .iter()
        .find_map(|name| std::env::var(name).ok())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "You".into())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The cookie proves knowledge of a token without containing it, and stops
/// working when the token is revoked.
fn cookie_of(token_hash: &str) -> String {
    otake_core::sha256_hex(format!("otake-session:{token_hash}").as_bytes())
}

/// Comparison whose duration does not depend on where the inputs differ.
pub(crate) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

fn fixed_endpoint(section: &ModelSection) -> FixedEndpoint {
    FixedEndpoint::of(&section.base_url, &section.api_key, &section.model)
}

fn info(entry: &RegisteredWorkspace, session: Option<&Arc<Session>>) -> WorkspaceInfo {
    let remote = session
        .map(|session| session.remote_status())
        .filter(|status| status["linked"] == true)
        .map(|status| RemoteRef {
            connection: status["connection"]["id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            name: status["workspace"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        });
    WorkspaceInfo {
        id: entry.id.clone(),
        name: entry.name.clone(),
        path: entry.path.clone(),
        open: session.is_some(),
        exists: Path::new(&entry.path).is_dir(),
        last_opened: entry.last_opened,
        remote,
        access: Access::Admin,
    }
}

impl AppState {
    pub fn new(
        mode: Mode,
        root: Option<PathBuf>,
        runtime_token: Option<String>,
        instance: Instance,
        store: AppStore,
    ) -> AppState {
        // What the instance fixes for all workspaces; the environment wins.
        let file = instance.file();
        Fixed::set_instance(Fixed {
            llm: fixed_endpoint(&file.llm),
            stt: fixed_endpoint(&file.stt),
        });
        let defaults = file.defaults.clone();
        // Plugins live beside the instance file: one folder holds the whole installation.
        let plugins = crate::plugins::Plugins::new(
            instance
                .path()
                .parent()
                .map_or_else(|| PathBuf::from("plugins"), |dir| dir.join("plugins")),
        );
        plugins.set_marketplaces(&file.marketplaces);
        let vault = crate::vault::Vault::new(
            instance
                .path()
                .parent()
                .map_or_else(|| PathBuf::from("vault"), |dir| dir.join("vault")),
        );
        let instance = Arc::new(Mutex::new(instance));
        let servers = {
            let instance = instance.clone();
            Arc::new(move |id: &str| {
                lock(&instance).connection(id).map(|entry| Server {
                    url: entry.url.clone(),
                    token: entry.token.clone(),
                    name: entry.name.clone(),
                })
            })
        };
        AppState {
            mode,
            root,
            store,
            events: broadcast::channel(256).0,
            installs: Installs::default(),
            instance,
            runtime_token,
            sessions: tokio::sync::Mutex::new(HashMap::new()),
            launch_code: Mutex::new(None),
            oauth: crate::oauth::Pending::default(),
            throttle: crate::members::Throttle::default(),
            seen_origin: Mutex::new(None),
            uploads: crate::uploads::Uploads::default(),
            storage: crate::storage::Runtime::default(),
            agents: crate::agent::Agents::default(),
            vault,
            plugins,
            host: Host {
                factory: Arc::new(Adapters),
                defaults,
                servers,
            },
        }
    }

    pub fn instance(&self) -> MutexGuard<'_, Instance> {
        lock(&self.instance)
    }

    pub fn notify(&self, event: AppEvent) {
        // No listener (no UI connected) is fine.
        let _ = self.events.send(event);
    }

    // ----- who is calling ---------------------------------------------

    /// The caller a token secret stands for, and the cookie that stands for
    /// the same token.
    pub fn authenticate(&self, secret: &str) -> Option<(Caller, String)> {
        let secret = secret.trim();
        if secret.is_empty() {
            return None;
        }
        if self
            .runtime_token
            .as_deref()
            .is_some_and(|token| same(secret, token))
        {
            return Some((self.owner(), cookie_of(&hash_secret(secret))));
        }
        let mut instance = self.instance();
        let token = instance.verify(secret)?.clone();
        let caller = match &token.user {
            None => Caller::token(token.role.access(), &token.id, &token.name),
            // A member's token does what the member may, and no more than its role.
            Some(user) => Caller::member(instance.user(user)?, token.role.access()),
        };
        let now = otake_core::now_ms();
        let seen = token
            .user
            .as_deref()
            .is_some_and(|user| instance.mark_seen(user, now));
        if instance.mark_used(&token.id, now) || seen {
            if let Err(e) = instance.save() {
                tracing::warn!("could not record the token's use: {e}");
            }
        }
        Some((caller, cookie_of(&token.hash)))
    }

    /// The caller a session cookie stands for.
    pub fn authenticate_cookie(&self, value: &str) -> Option<Caller> {
        if self
            .runtime_token
            .as_deref()
            .is_some_and(|token| same(value, &cookie_of(&hash_secret(token))))
        {
            return Some(self.owner());
        }
        if value.starts_with(MEMBER_COOKIE) {
            return self.member_of_cookie(value);
        }
        let instance = self.instance();
        let now = otake_core::now_ms();
        let mut found = None;
        for token in &instance.file().tokens {
            if same(value, &cookie_of(&token.hash)) && found.is_none() {
                found = Some(token);
            }
        }
        let token = found.filter(|token| token.live(now))?;
        match &token.user {
            None => Some(Caller::token(token.role.access(), &token.id, &token.name)),
            Some(user) => Some(Caller::member(instance.user(user)?, token.role.access())),
        }
    }

    /// The caller behind the token this process runs with: on a desktop the
    /// person at the machine, on a server its operator.
    pub fn owner(&self) -> Caller {
        let actor = match self.mode {
            Mode::Desktop => Actor {
                id: "local".into(),
                name: local_name(),
                kind: ActorKind::Local,
            },
            Mode::Server => Actor {
                id: "admin".into(),
                name: "Admin".into(),
                kind: ActorKind::Token,
            },
        };
        Caller::owner(actor)
    }

    // ----- members' sessions ------------------------------------------

    /// The key that signs what this server hands out.
    pub fn signing_key(&self) -> Result<String, ApiError> {
        let mut instance = self.instance();
        let (key, made) = instance.oauth_key();
        if made {
            instance.save()?;
        }
        Ok(key)
    }

    /// The session cookie of a member: who, until when, and a signature over
    /// both and the password hash, so that a new password ends every session.
    pub fn member_cookie(&self, user: &UserEntry) -> Result<String, ApiError> {
        let expires = otake_core::now_ms() + SESSION_LIFETIME_MS;
        let key = self.signing_key()?;
        Ok(format!(
            "{MEMBER_COOKIE}{}.{expires}.{}",
            user.id,
            session_proof(&key, &user.id, expires, &user.password)
        ))
    }

    fn member_of_cookie(&self, value: &str) -> Option<Caller> {
        let mut parts = value.strip_prefix(MEMBER_COOKIE)?.splitn(3, '.');
        let (id, expires, proof) = (parts.next()?, parts.next()?, parts.next()?);
        let expires: i64 = expires.parse().ok()?;
        let now = otake_core::now_ms();
        if now >= expires {
            return None;
        }
        let key = self.signing_key().ok()?;
        let mut instance = self.instance();
        let user = instance.user(id)?.clone();
        if !same(proof, &session_proof(&key, id, expires, &user.password)) {
            return None;
        }
        if instance.mark_seen(id, now) {
            if let Err(e) = instance.save() {
                tracing::warn!("could not record the sign-in: {e}");
            }
        }
        Some(Caller::member(&user, Access::Admin))
    }

    /// A code that signs in the window Otake opens, once. The window's URL
    /// shows up in the process list, which other users of the machine can
    /// read: the token must not be in it, and this code is worthless as soon
    /// as the window has loaded.
    pub fn issue_launch_code(&self) -> String {
        let code = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        *lock(&self.launch_code) = Some(code.clone());
        code
    }

    /// The cookie for the unused launch code, which this call uses up.
    pub fn redeem_launch_code(&self, given: &str) -> Option<String> {
        let mut slot = lock(&self.launch_code);
        let valid = slot.as_deref().is_some_and(|code| same(given, code));
        if !valid {
            return None;
        }
        *slot = None;
        let token = self.runtime_token.as_deref()?;
        Some(cookie_of(&hash_secret(token)))
    }

    // ----- workspaces -------------------------------------------------

    /// Every registered workspace, most recently opened first.
    pub async fn workspaces(&self) -> Vec<WorkspaceInfo> {
        let sessions = self.sessions.lock().await;
        self.store
            .list()
            .iter()
            .map(|entry| info(entry, sessions.get(&entry.id)))
            .collect()
    }

    /// The workspaces a caller may see, each with what they may do in it.
    pub async fn visible(&self, caller: &Caller) -> Vec<WorkspaceInfo> {
        let mut all = self.workspaces().await;
        all.retain_mut(|workspace| match caller.in_workspace(&workspace.id) {
            Some(access) => {
                workspace.access = access;
                true
            }
            None => false,
        });
        all
    }

    pub async fn workspace_info(&self, id: &str) -> Result<WorkspaceInfo, ApiError> {
        let entry = self
            .store
            .get(id)
            .ok_or_else(|| ApiError::from(Error::not_found("no such workspace")))?;
        let sessions = self.sessions.lock().await;
        Ok(info(&entry, sessions.get(id)))
    }

    /// The open sessions, for work that concerns all of them.
    pub async fn open_sessions(&self) -> Vec<Arc<Session>> {
        self.sessions.lock().await.values().cloned().collect()
    }

    /// The session of a registered workspace, opened now when it is not open.
    pub async fn session(&self, id: &str) -> Result<Arc<Session>, ApiError> {
        let mut sessions = self.sessions.lock().await;
        if let Some(session) = sessions.get(id) {
            return Ok(session.clone());
        }
        let entry = self
            .store
            .get(id)
            .ok_or_else(|| Error::not_found("no such workspace"))?;
        let workspace = Workspace::open(Path::new(&entry.path)).map_err(|e| match e {
            Error::NotFound(_) | Error::Io(_) => Error::not_found(format!(
                "the folder of this workspace is gone: {}",
                entry.path
            )),
            other => other,
        })?;
        let session = Session::open(workspace, self.host.clone()).await?;
        let opened = session.id();
        if opened != id {
            // The folder is not the workspace that was registered (its
            // `.otake` was replaced): register what it is now.
            self.store.register(
                &opened,
                session.workspace().name(),
                session.workspace().root(),
            )?;
        }
        sessions.insert(opened.clone(), session.clone());
        drop(sessions);
        if let Err(e) = self.store.set_open(&opened, true) {
            tracing::warn!("could not record the open workspace: {e}");
        }
        self.notify(AppEvent::Workspaces);
        if opened != id {
            return Err(Error::not_found(
                "this workspace's folder was replaced; reload the list of workspaces",
            )
            .into());
        }
        Ok(session)
    }

    /// The workspace an agent names by id or by name; without a name, the
    /// only registered one.
    pub async fn resolve(
        &self,
        caller: &Caller,
        workspace: Option<&str>,
    ) -> Result<Arc<Session>, ApiError> {
        let mut registered = self.store.list();
        registered.retain(|w| caller.in_workspace(&w.id).is_some());
        let wanted = workspace.map(str::trim).filter(|name| !name.is_empty());
        let id =
            match wanted {
                Some(wanted) => {
                    let by_id = registered.iter().find(|w| w.id == wanted);
                    let mut by_name = registered
                        .iter()
                        .filter(|w| w.name.to_lowercase() == wanted.to_lowercase());
                    match (by_id, by_name.next(), by_name.next()) {
                        (Some(found), _, _) | (None, Some(found), None) => found.id.clone(),
                        (None, Some(_), Some(_)) => {
                            return Err(ApiError::invalid(format!(
                            "several workspaces are named {wanted}: use the id from list_workspaces"
                        )))
                        }
                        (None, None, _) => {
                            return Err(Error::not_found(format!(
                                "no workspace {wanted}: list_workspaces shows the ones there are"
                            ))
                            .into())
                        }
                    }
                }
                None => match registered.as_slice() {
                    [only] => only.id.clone(),
                    [] => {
                        return Err(Error::not_found(
                            "no workspace is registered: create or open one in Otake first",
                        )
                        .into())
                    }
                    _ => return Err(ApiError::invalid(
                        "several workspaces are registered: pass `workspace` (see list_workspaces)",
                    )),
                },
            };
        self.session(&id).await
    }

    /// Register the folder `workspace` and open it.
    async fn adopt(&self, workspace: Workspace) -> Result<WorkspaceInfo, ApiError> {
        let mut sessions = self.sessions.lock().await;
        let root = workspace.root().to_path_buf();
        if let Some(open) = sessions.values().find(|s| s.workspace().root() == root) {
            let entry = self
                .store
                .register(&open.id(), open.workspace().name(), &root)?;
            return Ok(info(&entry, Some(open)));
        }
        let session = Session::open(workspace, self.host.clone()).await?;
        let id = session.id();
        if let Some(other) = sessions.get(&id) {
            let original = other.workspace().root().display().to_string();
            session.close().await;
            return Err(ApiError::invalid(format!(
                "this folder is a copy of the workspace at {original} (it carries the same id). \
                 Remove its .otake folder to make it a workspace of its own."
            )));
        }
        let entry = self
            .store
            .register(&id, session.workspace().name(), &root)?;
        let workspace_info = info(&entry, Some(&session));
        sessions.insert(id, session);
        drop(sessions);
        self.notify(AppEvent::Workspaces);
        Ok(workspace_info)
    }

    /// Register and open an existing folder.
    pub async fn open_folder(&self, path: &Path) -> Result<WorkspaceInfo, ApiError> {
        self.adopt(Workspace::open(path)?).await
    }

    /// Where a new workspace named `name` goes: below the server's root, or
    /// below the folder the desktop user chose.
    fn parent_for(&self, parent: Option<&str>) -> Result<PathBuf, ApiError> {
        match (&self.root, parent) {
            (Some(root), _) => Ok(root.clone()),
            (None, Some(parent)) if !parent.trim().is_empty() => Ok(PathBuf::from(parent)),
            (None, _) => Err(ApiError::invalid(
                "`parent` (the folder to create the workspace in) is required",
            )),
        }
    }

    /// Create `<parent>/<name>`, register and open it.
    pub async fn create_workspace(
        &self,
        name: &str,
        parent: Option<&str>,
        welcome: bool,
    ) -> Result<WorkspaceInfo, ApiError> {
        let parent = self.parent_for(parent)?;
        std::fs::create_dir_all(&parent).map_err(Error::from)?;
        let workspace = Workspace::create(&parent, name)?;
        if welcome {
            workspace.write_text("Welcome.md", WELCOME)?;
        }
        self.adopt(workspace).await
    }

    /// Stop a workspace's engine and watcher; it stays registered.
    pub async fn close(&self, id: &str) {
        let closed = self.sessions.lock().await.remove(id);
        if let Some(session) = closed {
            session.close().await;
            if let Err(e) = self.store.set_open(id, false) {
                tracing::warn!("could not record the closed workspace: {e}");
            }
            self.notify(AppEvent::Workspaces);
        }
    }

    /// Close a workspace and forget it. Its files stay.
    pub async fn forget(&self, id: &str) -> Result<(), ApiError> {
        if self.store.get(id).is_none() {
            return Err(Error::not_found("no such workspace").into());
        }
        self.close(id).await;
        self.store.forget(id)?;
        {
            let mut instance = self.instance();
            instance.forget_workspace(id);
            instance.save()?;
        }
        self.notify(AppEvent::Workspaces);
        Ok(())
    }

    /// Open the registered workspaces whose folder exists: all of them on a
    /// server, which serves its workspaces from the start; on the desktop
    /// the ones that were open when the app last ran, so that linked
    /// workspaces keep syncing without being visited first.
    pub async fn open_registered(&self) {
        let all = self.mode == Mode::Server;
        for entry in self.store.list().into_iter().filter(|w| all || w.open) {
            if !Path::new(&entry.path).is_dir() {
                tracing::warn!(
                    "workspace {} is missing its folder {}",
                    entry.name,
                    entry.path
                );
                continue;
            }
            if let Err(e) = self.session(&entry.id).await {
                tracing::warn!("could not open workspace {}: {}", entry.name, e.message());
            }
        }
    }

    pub async fn close_all(&self) {
        let sessions: Vec<Arc<Session>> = self
            .sessions
            .lock()
            .await
            .drain()
            .map(|(_, session)| session)
            .collect();
        for session in sessions {
            session.close().await;
        }
    }

    // ----- connections to servers -------------------------------------

    pub fn connections(&self) -> Vec<Value> {
        self.instance()
            .file()
            .connections
            .iter()
            .map(|c| json!({"id": c.id, "name": c.name, "url": c.url}))
            .collect()
    }

    pub fn server(&self, connection: &str) -> Result<Server, ApiError> {
        (self.host.servers)(connection)
            .ok_or_else(|| Error::not_found("no such server connection").into())
    }

    /// Remember a server after it answered with this token.
    pub async fn add_connection(
        &self,
        url: &str,
        token: &str,
        name: Option<&str>,
    ) -> Result<Value, ApiError> {
        let url = crate::instance::normalize_url(url)?;
        let host = url
            .split_once("://")
            .map_or(url.as_str(), |(_, rest)| rest)
            .to_owned();
        let name = name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map_or(host, str::to_owned);
        let server = Server {
            url: url.clone(),
            token: token.trim().to_owned(),
            name: name.clone(),
        };
        server.workspaces().await.map_err(refused)?;
        let mut instance = self.instance();
        let entry = instance.add_connection(&name, &url, token)?;
        instance.save()?;
        Ok(json!({"id": entry.id, "name": entry.name, "url": entry.url}))
    }

    pub async fn remove_connection(&self, id: &str) -> Result<(), ApiError> {
        for session in self.open_sessions().await {
            if session.remote_status()["connection"]["id"] == id {
                return Err(Error::conflict(format!(
                    "the workspace {} is linked through this server: unlink it first",
                    session.workspace().name()
                ))
                .into());
            }
        }
        let mut instance = self.instance();
        instance.remove_connection(id)?;
        instance.save()?;
        Ok(())
    }

    /// Point a connection at the address its server moved to. The server there must take the
    /// connection's sign-in and have every open workspace that is linked through it; those
    /// go on syncing from where they were.
    pub async fn move_connection(&self, id: &str, url: &str) -> Result<Value, ApiError> {
        let moved = Server {
            url: crate::instance::normalize_url(url)?,
            ..self.server(id)?
        };
        let there = moved.workspaces().await.map_err(refused)?;
        let mut linked = Vec::new();
        for session in self.open_sessions().await {
            let status = session.remote_status();
            if status["connection"]["id"] != id {
                continue;
            }
            if !there.iter().any(|w| status["workspace"]["id"] == w.id) {
                return Err(Error::conflict(format!(
                    "the server at {} does not have the workspace {} is linked to: it is another server",
                    moved.url,
                    session.workspace().name()
                ))
                .into());
            }
            linked.push(session);
        }
        let entry = {
            let mut instance = self.instance();
            let entry = instance.move_connection(id, &moved.url)?;
            instance.save()?;
            entry
        };
        for session in linked {
            session.restart_remote().await;
        }
        Ok(json!({"id": entry.id, "name": entry.name, "url": entry.url}))
    }

    /// Link a workspace to one on a server; without `remote` a workspace of
    /// the same name is created there.
    pub async fn link(
        &self,
        session: &Arc<Session>,
        connection: &str,
        remote: Option<&str>,
    ) -> Result<Value, ApiError> {
        let server = self.server(connection)?;
        let target = match remote.map(str::trim).filter(|id| !id.is_empty()) {
            Some(id) => server
                .workspaces()
                .await?
                .into_iter()
                .find(|w| w.id == id)
                .ok_or_else(|| Error::not_found("the server has no such workspace"))?,
            None => server.create_workspace(session.workspace().name()).await?,
        };
        let status = session.link_remote(connection, &target).await?;
        self.notify(AppEvent::Workspaces);
        Ok(status)
    }

    /// Create a local workspace for one on a server and start fetching it.
    pub async fn clone_workspace(
        &self,
        connection: &str,
        remote: &str,
        parent: &str,
    ) -> Result<WorkspaceInfo, ApiError> {
        let server = self.server(connection)?;
        let target: RemoteWorkspace = server
            .workspaces()
            .await?
            .into_iter()
            .find(|w| w.id == remote)
            .ok_or_else(|| Error::not_found("the server has no such workspace"))?;
        let created = self
            .create_workspace(&target.name, Some(parent), false)
            .await?;
        let session = self.session(&created.id).await?;
        session.link_remote(connection, &target).await?;
        self.notify(AppEvent::Workspaces);
        self.workspace_info(&created.id).await
    }
}

/// What a server said to a sign-in it does not take, as this API reports it.
fn refused(e: Error) -> ApiError {
    match e {
        Error::Invalid(message) if message.contains("refused the token") => {
            ApiError::unauthorized_with(message)
        }
        other => other.into(),
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use otake_core::app::AppStore;

    /// A server rooted at `root` with one workspace, `Notes`, and a device token.
    /// Returns the state, the workspace's id and the device token.
    pub async fn served(root: &std::path::Path) -> (Arc<AppState>, String, String) {
        // A file of its own, so that what the server saves has somewhere to go.
        let mut instance =
            crate::instance::Instance::load(&root.join("instance.toml")).expect("an instance");
        let (_, device) = instance
            .add_token("laptop", crate::instance::Role::Device, None)
            .expect("a device token");
        let store = AppStore::at(&root.join("app.json"));
        let state = Arc::new(AppState::new(
            Mode::Server,
            Some(root.to_path_buf()),
            None,
            instance,
            store,
        ));
        let created = state
            .create_workspace("Notes", None, false)
            .await
            .expect("a workspace");
        (state, created.id, device)
    }
}
