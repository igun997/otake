//! Plugins (`docs/api.md`, "Plugins"): what is installed in this Otake, and what each
//! workspace switched on.
//!
//! A plugin is installed once, by an admin, from the releases of its repository
//! (`otake_plugin::Store`), chosen from a marketplace or named by its repository. A workspace
//! then switches it on and hands it folders; from then on an instance of it runs for that
//! workspace when something calls it, with the workspace behind [`host::WorkspaceHost`] as the
//! only thing it can reach.
//!
//! A marketplace is a repository that lists plugins. Every installation has Otake's own; an
//! admin adds others, with a GitHub token for one that is not public. The token stays in
//! `instance.toml`: no answer of the API carries it, and the pictures of a marketplace reach
//! a browser through this server.

pub(crate) mod agents;
mod auth;
mod check;
mod connector;
mod host;
mod readers;
pub(crate) mod tools;
mod views;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse as _, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use otake_core::session::Session;
use otake_core::{now_ms, paths, Error};
use otake_plugin::protocol::Describe;
use otake_plugin::{
    Approval, Catalog, HostCalls, Installed, Instance, Limits, Manifest, Marketplace, Source,
    Store, OFFICIAL,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::http::{origin, Admin, Api, ApiError, App, Ws};
use crate::state::AppState;
use crate::storage::lock;

/// How often the worker looks whether a plugin is due for its daily look for an update.
const TICK: Duration = Duration::from_secs(15 * 60);
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// What the installation keeps about a plugin in `instance.toml`: the settings its admin
/// filled in, secrets among them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginSection {
    pub settings: BTreeMap<String, String>,
}

/// What a workspace keeps about a plugin, in `.otake/plugins/<id>/plugin.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Local {
    pub enabled: bool,
    /// The folders of the workspace handed to the plugin; `""` is all of it.
    pub folders: Vec<String>,
    /// The folders joined to folders of the plugin's outside store (`connector.rs`).
    pub links: Vec<connector::Link>,
}

impl Local {
    fn dir(session: &Session, plugin: &str) -> PathBuf {
        session.workspace().data_dir().join("plugins").join(plugin)
    }

    pub fn load(session: &Session, plugin: &str) -> Local {
        std::fs::read(Local::dir(session, plugin).join("plugin.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, session: &Session, plugin: &str) -> Result<(), Error> {
        let dir = Local::dir(session, plugin);
        std::fs::create_dir_all(&dir)?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| Error::internal(e.to_string()))?;
        let staged = dir.join("plugin.json.tmp");
        std::fs::write(&staged, bytes)?;
        Ok(std::fs::rename(staged, dir.join("plugin.json"))?)
    }
}

/// A plugin running for one workspace.
pub struct Live {
    pub manifest: Manifest,
    instance: Instance,
    host: Arc<host::WorkspaceHost>,
    described: tokio::sync::OnceCell<Describe>,
}

impl Live {
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, Error> {
        self.instance.call(method, params).await
    }

    /// What the plugin offers, asked once per instance.
    pub async fn describe(&self) -> Result<&Describe, Error> {
        self.described
            .get_or_try_init(|| self.instance.describe())
            .await
    }

    /// Whose doing the plugin's changes are, in the history of the files it touches.
    pub fn actor(&self) -> otake_core::history::Actor {
        self.host.actor()
    }

    /// Hands the plugin one file by a name of its own, for as long as the answer is kept: a
    /// transfer the sync engine checks itself, outside the folders the plugin was handed.
    pub fn lend(&self, file: PathBuf) -> host::Lent {
        host::Lent::new(self.host.clone(), file)
    }
}

/// The plugins of this installation and their running instances.
pub struct Plugins {
    root: PathBuf,
    /// Where releases come from, when not GitHub: tests name a server of their own.
    source: Mutex<Option<Source>>,
    /// The marketplaces the admin added, as `instance.toml` has them.
    marketplaces: Mutex<Vec<Marketplace>>,
    store: OnceLock<Result<Arc<Store>, String>>,
    /// By workspace and plugin.
    live: Mutex<HashMap<(String, String), Arc<Live>>>,
    /// The sign-ins the browser has not come back from yet.
    signins: auth::Pending,
    /// Tests put a sign-in service of their own in place of a plugin's.
    provider: Mutex<Option<String>>,
    /// What is installed, as it was when last read, and when that was.
    catalog: Mutex<Option<(std::time::Instant, Vec<Installed>)>>,
    /// The sync of each link (`connector.rs`).
    pub(crate) links: connector::Links,
    /// The workspaces whose files a plugin is reading right now (`readers.rs`).
    reading: Mutex<std::collections::HashSet<String>>,
}

impl Plugins {
    /// Plugins kept in `root`. Nothing is read or started before something asks.
    pub fn new(root: PathBuf) -> Plugins {
        Plugins {
            root,
            source: Mutex::default(),
            marketplaces: Mutex::default(),
            store: OnceLock::new(),
            live: Mutex::default(),
            signins: auth::Pending::default(),
            provider: Mutex::default(),
            catalog: Mutex::default(),
            links: connector::Links::default(),
            reading: Mutex::default(),
        }
    }

    /// Takes releases from `source` instead of GitHub. Only before the first use.
    #[cfg(test)]
    pub fn use_source(&self, source: Source) {
        *lock(&self.source) = Some(source);
    }

    /// The marketplaces beside Otake's own, as the installation's configuration names them.
    pub fn set_marketplaces(&self, entries: &[crate::instance::MarketplaceEntry]) {
        let added: Vec<Marketplace> = entries
            .iter()
            .map(|entry| Marketplace {
                id: entry.id.clone(),
                repository: entry.repository.clone(),
                token: Some(entry.token.clone()).filter(|token| !token.is_empty()),
            })
            .collect();
        *lock(&self.marketplaces) = added.clone();
        if let Some(Ok(store)) = self.store.get() {
            store.set_marketplaces(added);
        }
    }

    /// What is installed, as of a few seconds ago at most: for what asks often. An
    /// installation without plugins starts nothing to answer this.
    pub fn installed(&self) -> Vec<Installed> {
        const FRESH: Duration = Duration::from_secs(5);
        if let Some((read, known)) = lock(&self.catalog).as_ref() {
            if read.elapsed() < FRESH {
                return known.clone();
            }
        }
        if !self.root.is_dir() {
            return Vec::new();
        }
        let listed = self
            .store()
            .and_then(|store| store.list())
            .unwrap_or_default();
        *lock(&self.catalog) = Some((std::time::Instant::now(), listed.clone()));
        listed
    }

    /// Reaches every plugin's sign-in service at `base` instead. Only in tests.
    #[cfg(test)]
    pub fn use_provider(&self, base: &str) {
        *lock(&self.provider) = Some(base.to_owned());
    }

    fn settings_of(state: &AppState, plugin: &str) -> BTreeMap<String, String> {
        state
            .instance()
            .file()
            .plugins
            .get(plugin)
            .map(|section| section.settings.clone())
            .unwrap_or_default()
    }

    /// The sign-in service every plugin is sent to instead of its own, when there is one:
    /// tests, and the author of a plugin who stands a service of their own in its place.
    fn provider(&self) -> Option<String> {
        lock(&self.provider).clone().or_else(|| {
            std::env::var("OTAKE_PLUGIN_PROVIDER")
                .ok()
                .map(|base| base.trim().trim_end_matches('/').to_owned())
                .filter(|base| !base.is_empty())
        })
    }

    /// The OAuth client of a plugin in the workspace that keeps its sign-in in `dir`: there
    /// is one when its manifest has a sign-in and the admin filled in the client id and
    /// secret, or Otake registered a client at the provider.
    fn client(
        &self,
        state: &AppState,
        manifest: &Manifest,
        dir: &std::path::Path,
    ) -> Option<auth::Client> {
        let oauth = manifest.auth.oauth.as_ref()?;
        auth::Client::of(
            Some(oauth),
            &Plugins::settings_of(state, &manifest.id),
            oauth
                .register
                .is_some()
                .then(|| auth::Registered::load(dir))
                .flatten(),
            self.provider(),
        )
    }

    /// What is installed. The runtime that runs modules starts with the first call.
    pub fn store(&self) -> Result<Arc<Store>, Error> {
        self.store
            .get_or_init(|| {
                let source = lock(&self.source).clone().unwrap_or_else(|| {
                    std::env::var("OTAKE_PLUGINS_URL")
                        .ok()
                        .filter(|value| !value.trim().is_empty())
                        .map_or_else(Source::default, |base| Source::at(base.trim()))
                });
                let otake = env!("CARGO_PKG_VERSION")
                    .parse()
                    .map_err(|e| format!("this build has no version: {e}"))?;
                let runtime = otake_plugin::Runtime::new().map_err(|e| e.to_string())?;
                let store = Store::open(&self.root, otake, Arc::new(runtime), source)
                    .map_err(|e| e.to_string())?;
                store.set_marketplaces(lock(&self.marketplaces).clone());
                Ok(Arc::new(store))
            })
            .clone()
            .map_err(|e| Error::unavailable(format!("plugins cannot run here: {e}")))
    }

    /// The instance of `plugin` for the session's workspace, started when first asked for.
    pub fn live(
        &self,
        state: &AppState,
        session: &Arc<Session>,
        plugin: &str,
    ) -> Result<Arc<Live>, Error> {
        let key = (session.id(), plugin.to_owned());
        let store = self.store()?;
        let manifest = store.get(plugin)?.manifest;
        if let Some(live) = lock(&self.live).get(&key) {
            if live.manifest.version == manifest.version {
                return Ok(live.clone());
            }
        }
        let local = Local::load(session, plugin);
        if !local.enabled {
            return Err(Error::invalid(format!(
                "{} is not switched on in this workspace",
                manifest.name
            )));
        }
        let settings = Plugins::settings_of(state, plugin);
        let client = self.client(state, &manifest, &Local::dir(session, plugin));
        let host = Arc::new(host::WorkspaceHost::new(
            session.clone(),
            &manifest,
            local,
            settings,
            client,
        ));
        // Tests, and the author of a plugin who says so, talk to services on this machine
        // without TLS.
        let calls = if cfg!(test) || std::env::var_os("OTAKE_PLUGIN_LOOPBACK").is_some() {
            HostCalls::with_loopback(&manifest, host.clone(), Limits::default())?
        } else {
            HostCalls::new(&manifest, host.clone(), Limits::default())?
        };
        let live = Arc::new(Live {
            instance: store.instance(plugin, calls)?,
            host,
            manifest,
            described: tokio::sync::OnceCell::new(),
        });
        lock(&self.live).insert(key, live.clone());
        Ok(live)
    }

    /// Drops the running instances of `plugin` in every workspace (`None`) or in one: what
    /// they were started with changed.
    pub fn stop(&self, plugin: &str, workspace: Option<&str>) {
        lock(&self.live)
            .retain(|(ws, id), _| id != plugin || workspace.is_some_and(|only| only != ws));
    }
}

// ----- the installation (an admin) -----------------------------------------

/// A plugin as the API shows it: its manifest, what the installation keeps about it, and its
/// settings with the secrets left out.
fn installed_json(state: &AppState, plugin: &Installed) -> Value {
    let filled = state
        .instance()
        .file()
        .plugins
        .get(&plugin.manifest.id)
        .map(|section| section.settings.clone())
        .unwrap_or_default();
    let settings: Vec<Value> = plugin
        .manifest
        .settings
        .iter()
        .map(|setting| {
            let value = filled.get(&setting.key).filter(|value| !value.is_empty());
            json!({
                "key": setting.key,
                "label": setting.label,
                "hint": setting.hint,
                "secret": setting.secret,
                "set": value.is_some(),
                // A secret is written and never read back.
                "value": if setting.secret { None } else { value },
            })
        })
        .collect();
    json!({"manifest": plugin.manifest, "record": plugin.record, "settings": settings})
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ListQuery {
    /// Read the marketplaces again now, instead of what was read within the hour.
    fresh: bool,
}

/// `GET /api/plugins`: what is installed, and the marketplaces with what they list.
async fn list(State(state): App, _: Admin, Query(query): Query<ListQuery>) -> Api {
    let store = state.plugins.store()?;
    let installed: Vec<Value> = store
        .list()?
        .iter()
        .map(|plugin| installed_json(&state, plugin))
        .collect();
    let marketplaces = store.catalogs(query.fresh).await;
    // An app from before there were marketplaces reads the reviewed plugins from `listed`.
    let listed = marketplaces
        .iter()
        .find(|catalog| catalog.official)
        .map(|catalog| catalog.plugins.clone())
        .unwrap_or_default();
    Ok(Json(json!({
        "otake": env!("CARGO_PKG_VERSION"),
        "installed": installed,
        "marketplaces": marketplaces,
        "listed": listed,
    })))
}

#[derive(Deserialize)]
struct OfferQuery {
    repository: String,
    /// The marketplace it was chosen from.
    #[serde(default)]
    marketplace: Option<String>,
}

/// `GET /api/plugins/offer`: what installing a repository would install and ask for.
async fn offer(State(state): App, _: Admin, Query(query): Query<OfferQuery>) -> Api {
    let offer = state
        .plugins
        .store()?
        .offer(&query.repository, query.marketplace.as_deref())
        .await?;
    Ok(Json(json!(offer)))
}

#[derive(Deserialize)]
struct InstallBody {
    repository: String,
    /// What the admin saw in the offer and agreed to.
    approval: Approval,
    /// The marketplace it was chosen from.
    #[serde(default)]
    marketplace: Option<String>,
}

// ----- marketplaces (an admin) ----------------------------------------------

#[derive(Deserialize)]
struct MarketplaceBody {
    /// `owner/name`, or the address of the repository on GitHub.
    repository: String,
    /// For a repository that is not public.
    #[serde(default)]
    token: Option<String>,
}

fn token_given(token: Option<String>) -> Option<String> {
    token
        .map(|token| token.trim().to_owned())
        .filter(|token| !token.is_empty())
}

/// Writes the marketplaces of the configuration and makes them the ones in use.
fn keep_marketplaces(
    state: &AppState,
    change: impl FnOnce(&mut Vec<crate::instance::MarketplaceEntry>),
) -> Result<(), ApiError> {
    let mut instance = state.instance();
    change(&mut instance.file_mut().marketplaces);
    instance.save()?;
    state
        .plugins
        .set_marketplaces(&instance.file().marketplaces);
    Ok(())
}

/// `POST /api/marketplaces`: adds a repository that lists plugins. Its list is read first,
/// with the token given: one that cannot be read is not added.
async fn marketplace_add(
    State(state): App,
    _: Admin,
    Json(body): Json<MarketplaceBody>,
) -> Api<(StatusCode, Json<Catalog>)> {
    let store = state.plugins.store()?;
    let repository = otake_plugin::clean_repository(&body.repository).map_err(|_| {
        ApiError::invalid("a marketplace is named by its repository on GitHub, as `owner/name`")
    })?;
    let id = Marketplace::id_of(&repository);
    let taken = store
        .catalogs(false)
        .await
        .iter()
        .any(|known| known.id == id || known.repository.eq_ignore_ascii_case(&repository));
    if taken || id == OFFICIAL {
        return Err(ApiError::conflict(format!(
            "{repository} is a marketplace of this Otake already"
        )));
    }
    let marketplace = Marketplace {
        id: id.clone(),
        repository: repository.clone(),
        token: token_given(body.token),
    };
    let catalog = store.try_marketplace(&marketplace).await?;
    keep_marketplaces(&state, |all| {
        all.push(crate::instance::MarketplaceEntry {
            id,
            repository,
            token: marketplace.token.unwrap_or_default(),
        });
    })?;
    Ok((StatusCode::CREATED, Json(catalog)))
}

#[derive(Deserialize)]
struct TokenBody {
    /// The new token; `null` or `""` takes the token away.
    token: Option<String>,
}

/// `PUT /api/marketplaces/{id}`: another token for a marketplace. It is tried first.
async fn marketplace_token(
    State(state): App,
    _: Admin,
    Path(id): Path<String>,
    Json(body): Json<TokenBody>,
) -> Api<Json<Catalog>> {
    let store = state.plugins.store()?;
    let repository = state
        .instance()
        .file()
        .marketplaces
        .iter()
        .find(|entry| entry.id == id)
        .map(|entry| entry.repository.clone())
        .ok_or_else(|| ApiError::not_found("there is no such marketplace to change"))?;
    let marketplace = Marketplace {
        id: id.clone(),
        repository,
        token: token_given(body.token),
    };
    let catalog = store.try_marketplace(&marketplace).await?;
    keep_marketplaces(&state, |all| {
        if let Some(entry) = all.iter_mut().find(|entry| entry.id == id) {
            entry.token = marketplace.token.unwrap_or_default();
        }
    })?;
    Ok(Json(catalog))
}

/// `DELETE /api/marketplaces/{id}`: takes a marketplace away. What was installed from it
/// stays installed.
async fn marketplace_remove(
    State(state): App,
    _: Admin,
    Path(id): Path<String>,
) -> Api<StatusCode> {
    if id == OFFICIAL {
        return Err(ApiError::invalid("Otake's own marketplace stays"));
    }
    let known = state
        .instance()
        .file()
        .marketplaces
        .iter()
        .any(|entry| entry.id == id);
    if !known {
        return Err(ApiError::not_found("there is no such marketplace"));
    }
    keep_marketplaces(&state, |all| all.retain(|entry| entry.id != id))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct PictureQuery {
    path: String,
}

/// `GET /api/marketplaces/{id}/picture?path=`: an icon or a screenshot a marketplace lists.
/// Read by this server, so that the token of a marketplace never reaches a browser, and
/// given out only as the picture its bytes say it is.
async fn marketplace_picture(
    State(state): App,
    _: Admin,
    Path(id): Path<String>,
    Query(query): Query<PictureQuery>,
) -> Api<Response> {
    let picture = state.plugins.store()?.picture(&id, &query.path).await?;
    let headers = [
        (header::CONTENT_TYPE, picture.kind),
        (header::CACHE_CONTROL, "private, max-age=3600"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    Ok((headers, picture.bytes.to_vec()).into_response())
}

/// What is installed changed, or how `plugin` runs: its running instances are dropped, and
/// every open workspace hears that its list of plugins is another one.
async fn changed(state: &AppState, plugin: &str) {
    state.plugins.stop(plugin, None);
    for session in state.open_sessions().await {
        session.announce_plugins();
    }
}

async fn install(
    State(state): App,
    _: Admin,
    Json(body): Json<InstallBody>,
) -> Api<(StatusCode, Json<Value>)> {
    let store = state.plugins.store()?;
    let installed = store
        .install(
            &body.repository,
            &body.approval,
            body.marketplace.as_deref(),
        )
        .await?;
    changed(&state, &installed.manifest.id).await;
    Ok((
        StatusCode::CREATED,
        Json(installed_json(&state, &installed)),
    ))
}

async fn check(State(state): App, _: Admin, Path(id): Path<String>) -> Api {
    let checked = state.plugins.store()?.check(&id).await?;
    Ok(Json(installed_json(&state, &checked)))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct UpdateBody {
    /// A yes to an update that asks for more than was agreed to.
    approval: Option<Approval>,
}

async fn update(
    State(state): App,
    _: Admin,
    Path(id): Path<String>,
    body: Option<Json<UpdateBody>>,
) -> Api {
    let approval = body.and_then(|Json(body)| body.approval);
    let store = state.plugins.store()?;
    let before = store.get(&id)?.record.current;
    let updated = store.update(&id, approval.as_ref()).await?;
    if updated.record.current != before {
        changed(&state, &id).await;
    }
    Ok(Json(installed_json(&state, &updated)))
}

async fn back(State(state): App, _: Admin, Path(id): Path<String>) -> Api {
    let installed = state.plugins.store()?.back(&id).await?;
    changed(&state, &id).await;
    Ok(Json(installed_json(&state, &installed)))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SettingsBody {
    automatic: Option<bool>,
    /// By key; `null` or `""` clears one. Keys that are not named stay as they are.
    settings: Option<BTreeMap<String, Option<String>>>,
}

/// `PUT /api/plugins/{id}`: whether it updates by itself, and its settings.
async fn configure(
    State(state): App,
    _: Admin,
    Path(id): Path<String>,
    Json(body): Json<SettingsBody>,
) -> Api {
    let store = state.plugins.store()?;
    let mut installed = store.get(&id)?;
    if let Some(given) = body.settings {
        let declared: Vec<&str> = installed
            .manifest
            .settings
            .iter()
            .map(|setting| setting.key.as_str())
            .collect();
        if let Some(unknown) = given.keys().find(|key| !declared.contains(&key.as_str())) {
            return Err(ApiError::invalid(format!(
                "{} has no setting `{unknown}`",
                installed.manifest.name
            )));
        }
        {
            let mut instance = state.instance();
            let section = instance.file_mut().plugins.entry(id.clone()).or_default();
            for (key, value) in given {
                match value
                    .map(|value| value.trim().to_owned())
                    .filter(|v| !v.is_empty())
                {
                    Some(value) => section.settings.insert(key, value),
                    None => section.settings.remove(&key),
                };
            }
            instance.save()?;
        }
        // Running instances were started with the settings as they were.
        changed(&state, &id).await;
    }
    if let Some(automatic) = body.automatic {
        installed = store.set_automatic(&id, automatic).await?;
    }
    Ok(Json(installed_json(&state, &installed)))
}

async fn remove(State(state): App, _: Admin, Path(id): Path<String>) -> Api<StatusCode> {
    state.plugins.store()?.remove(&id).await?;
    changed(&state, &id).await;
    let mut instance = state.instance();
    if instance.file_mut().plugins.remove(&id).is_some() {
        instance.save()?;
    }
    Ok(StatusCode::NO_CONTENT)
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/plugins", get(list).post(install))
        .route("/api/plugins/offer", get(offer))
        .route("/api/plugins/{plugin}", put(configure).delete(remove))
        .route("/api/plugins/{plugin}/check", post(check))
        .route("/api/plugins/{plugin}/update", post(update))
        .route("/api/plugins/{plugin}/back", post(back))
        .route("/api/marketplaces", post(marketplace_add))
        .route(
            "/api/marketplaces/{id}",
            put(marketplace_token).delete(marketplace_remove),
        )
        .route("/api/marketplaces/{id}/picture", get(marketplace_picture))
}

// ----- a workspace ----------------------------------------------------------

/// A plugin as a workspace sees it. What it offers is asked of a running instance, so a
/// plugin that is switched off shows what its manifest announces and nothing more.
async fn workspace_json(
    state: &AppState,
    session: &Arc<Session>,
    plugin: &Installed,
    origin: &str,
) -> Value {
    let id = &plugin.manifest.id;
    let local = Local::load(session, id);
    let mut value = json!({
        "id": id,
        "name": plugin.manifest.name,
        "description": plugin.manifest.description,
        "version": plugin.manifest.version,
        "provides": plugin.manifest.provides,
        "permissions": plugin.manifest.permissions,
        "enabled": local.enabled,
        "folders": local.folders,
        "links": connector::links_json(state, session, id, &local),
        "tools": [],
        "views": [],
        "problem": null,
        "auth": null,
    });
    if let Some(oauth) = &plugin.manifest.auth.oauth {
        let account = auth::Account::load(&Local::dir(session, id));
        value["auth"] = json!({
            // Whether there is an OAuth client to sign in with: the admin filled one in, or
            // the provider registers one at the first sign-in.
            "ready": oauth.register.is_some()
                || state
                    .plugins
                    .client(state, &plugin.manifest, &Local::dir(session, id))
                    .is_some(),
            // What the OAuth client has to allow as a redirect address.
            "redirect_uri": format!("{origin}{}", auth::CALLBACK),
            "account": account.map(|account| json!({"name": account.name, "since": account.since})),
        });
    }
    if local.enabled {
        let described = match state.plugins.live(state, session, id) {
            Ok(live) => live.describe().await.cloned(),
            Err(e) => Err(e),
        };
        match described {
            Ok(described) => {
                value["tools"] = json!(described.tools);
                let views: Vec<_> = described
                    .views
                    .iter()
                    .filter(|view| views::placeable(view))
                    .collect();
                value["views"] = json!(views);
            }
            Err(e) => value["problem"] = json!(e.to_string()),
        }
    }
    value
}

async fn workspace_list(State(state): App, Ws(session): Ws, headers: HeaderMap) -> Api {
    let origin = origin(&state, &headers);
    let mut plugins = Vec::new();
    for plugin in state.plugins.store()?.list()? {
        plugins.push(workspace_json(&state, &session, &plugin, &origin).await);
    }
    Ok(Json(json!({"plugins": plugins})))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct LocalBody {
    enabled: Option<bool>,
    folders: Option<Vec<String>>,
}

/// `PUT /api/w/{id}/plugins/{plugin}`: switch a plugin on or off here, and say which folders
/// it gets.
async fn workspace_put(
    State(state): App,
    _: Admin,
    Ws(session): Ws,
    Path(params): Path<BTreeMap<String, String>>,
    headers: HeaderMap,
    Json(body): Json<LocalBody>,
) -> Api {
    let id = params.get("plugin").cloned().unwrap_or_default();
    let plugin = state.plugins.store()?.get(&id)?;
    let mut local = Local::load(&session, &id);
    if let Some(enabled) = body.enabled {
        local.enabled = enabled;
    }
    if let Some(folders) = body.folders {
        if !plugin.manifest.permissions.files && !folders.is_empty() {
            return Err(ApiError::invalid(format!(
                "{} does not ask for files",
                plugin.manifest.name
            )));
        }
        let mut cleaned = Vec::new();
        for folder in folders {
            let folder = paths::normalize(&folder)?;
            if !folder.is_empty() && !session.workspace().abs(&folder)?.is_dir() {
                return Err(ApiError::invalid(format!("there is no folder {folder}")));
            }
            if !cleaned.contains(&folder) {
                cleaned.push(folder);
            }
        }
        local.folders = cleaned;
    }
    local.save(&session, &id)?;
    state.plugins.stop(&id, Some(&session.id()));
    let origin = origin(&state, &headers);
    Ok(Json(
        workspace_json(&state, &session, &plugin, &origin).await,
    ))
}

/// `POST /api/w/{id}/plugins/{plugin}/signin`: starts a sign-in and answers the address the
/// browser goes to. The provider sends the browser back to this Otake, which finishes it.
async fn signin(
    State(state): App,
    _: Admin,
    Ws(session): Ws,
    Path(params): Path<BTreeMap<String, String>>,
    headers: HeaderMap,
) -> Api {
    let id = params.get("plugin").cloned().unwrap_or_default();
    let plugin = state.plugins.store()?.get(&id)?;
    let Some(oauth) = &plugin.manifest.auth.oauth else {
        return Err(ApiError::invalid(format!(
            "{} has no sign-in",
            plugin.manifest.name
        )));
    };
    let redirect = format!("{}{}", origin(&state, &headers), auth::CALLBACK);
    let dir = Local::dir(&session, &id);
    // A provider that registers clients itself: Otake registers one of its own before the
    // first sign-in, and again when its address is another one than it registered.
    let own = Plugins::settings_of(&state, &id)
        .get("client_id")
        .is_some_and(|client| !client.is_empty());
    if oauth.register.is_some()
        && !own
        && auth::Registered::load(&dir).is_none_or(|known| known.redirect != redirect)
    {
        auth::register(oauth, state.plugins.provider().as_deref(), &redirect, &dir).await?;
        // The running plugin was started without a client: the next call starts it with one.
        state.plugins.stop(&id, Some(&session.id()));
    }
    let Some(client) = state.plugins.client(&state, &plugin.manifest, &dir) else {
        return Err(Error::conflict(format!(
            "fill in the OAuth client id and secret of {} first",
            plugin.manifest.name
        ))
        .into());
    };
    let (nonce, verifier) = state.plugins.signins.start(&session.id(), &id, &redirect);
    let url = client.authorize_url(&redirect, &nonce, &verifier)?;
    Ok(Json(json!({"url": url, "redirect_uri": redirect})))
}

/// `DELETE /api/w/{id}/plugins/{plugin}/signin`: signs out. The sign-in is taken back at the
/// provider and forgotten here; the files stay.
async fn signout(
    State(state): App,
    _: Admin,
    Ws(session): Ws,
    Path(params): Path<BTreeMap<String, String>>,
) -> Api<StatusCode> {
    let id = params.get("plugin").cloned().unwrap_or_default();
    let plugin = state.plugins.store()?.get(&id)?;
    let dir = Local::dir(&session, &id);
    if let Some(account) = auth::Account::load(&dir) {
        if let Some(client) = state.plugins.client(&state, &plugin.manifest, &dir) {
            client.revoke(&account).await;
        }
        auth::Account::forget(&dir);
    }
    session.announce_plugins();
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Callback {
    code: String,
    state: String,
    error: String,
}

/// What the browser shows when it comes back from the provider.
fn page(title: &str, text: &str) -> Html<String> {
    let escape = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    Html(format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <meta name=\"color-scheme\" content=\"light dark\">\n<title>{title} - Otake</title>\n\
         <style>body{{font:16px/1.5 system-ui,sans-serif;max-width:32rem;margin:20vh auto;padding:0 1.5rem}}\
         h1{{font-size:1.25rem;font-weight:600}}</style>\n</head>\n<body>\n<main>\n\
         <h1>{title}</h1>\n<p>{text}</p>\n</main>\n</body>\n</html>\n",
        title = escape(title),
        text = escape(text),
    ))
}

/// `GET /api/plugins/oauth/callback`: where the provider sends the browser back to. It
/// carries no token of Otake: the `state` of a sign-in that was started here, used once, is
/// what lets it through.
async fn callback(State(state): App, Query(query): Query<Callback>) -> (StatusCode, Html<String>) {
    let failed = |text: String| (StatusCode::BAD_REQUEST, page("Not signed in", &text));
    let Some(started) = state.plugins.signins.finish(&query.state) else {
        return failed(
            "This sign-in was not started here, or it took too long. Start it again in Otake."
                .into(),
        );
    };
    if !query.error.is_empty() || query.code.is_empty() {
        let why = if query.error.is_empty() {
            "no code came back"
        } else {
            &query.error
        };
        return failed(format!(
            "The sign-in was not finished: {why}. Start it again in Otake."
        ));
    }
    let finished = async {
        let session = state
            .session(&started.workspace)
            .await
            .map_err(|e| Error::not_found(e.message().to_owned()))?;
        let plugin = state.plugins.store()?.get(&started.plugin)?;
        let client = state
            .plugins
            .client(
                &state,
                &plugin.manifest,
                &Local::dir(&session, &started.plugin),
            )
            .ok_or_else(|| {
                Error::conflict("the OAuth client of the plugin was removed meanwhile")
            })?;
        let mut account = client
            .redeem(&query.code, &started.redirect, &started.verifier)
            .await?;
        let dir = Local::dir(&session, &started.plugin);
        account.save(&dir)?;
        // The plugin knows what the account is called, once it can ask with the new sign-in.
        if let Ok(live) = state.plugins.live(&state, &session, &started.plugin) {
            if let Ok(named) = live.call("auth.account", Value::Null).await {
                if let Some(name) = named["name"].as_str() {
                    account.name = name.chars().take(120).collect();
                    account.save(&dir)?;
                }
            }
        }
        session.announce_plugins();
        Ok::<_, Error>((plugin.manifest.name, account.name))
    }
    .await;
    match finished {
        Ok((plugin, name)) if name.is_empty() => (
            StatusCode::OK,
            page(
                "Signed in",
                &format!("{plugin} is signed in. You can close this tab and go back to Otake."),
            ),
        ),
        Ok((plugin, name)) => (
            StatusCode::OK,
            page(
                "Signed in",
                &format!(
                    "{plugin} is signed in as {name}. You can close this tab and go back to Otake."
                ),
            ),
        ),
        Err(e) => failed(format!("The sign-in was not finished: {e}")),
    }
}

pub fn workspace_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/plugins", get(workspace_list))
        .route("/plugins/{plugin}", put(workspace_put))
        .route("/plugins/{plugin}/signin", post(signin).delete(signout))
        .route("/plugins/{plugin}/browse", get(connector::browse))
        .route("/plugins/{plugin}/find", get(connector::find))
        .route("/plugins/{plugin}/links", post(connector::link_create))
        .route(
            "/plugins/{plugin}/links/{link}",
            axum::routing::delete(connector::link_delete),
        )
        .route("/plugins/{plugin}/sync", post(connector::sync_now))
        .route("/plugins/{plugin}/views/{view}", get(views::render))
        .route(
            "/plugins/{plugin}/views/{view}/actions/{action}",
            post(views::act),
        )
}

/// What needs no token of Otake.
pub fn public_routes() -> Router<Arc<AppState>> {
    Router::new().route(auth::CALLBACK, get(callback))
}

// ----- what runs beside the requests ---------------------------------------

/// Starts the workers: updates of plugins, and the sync of linked folders. Tests run their
/// passes themselves, one at a time.
pub fn start(state: &Arc<AppState>) {
    if cfg!(test) {
        return;
    }
    tokio::spawn(worker(Arc::downgrade(state)));
    tokio::spawn(connector::worker(Arc::downgrade(state)));
    tokio::spawn(readers::worker(Arc::downgrade(state)));
}

/// Runs for as long as the state lives: once a day, looks for a newer release of every
/// plugin that updates by itself and installs it. One that asks for more waits for a person.
async fn worker(state: Weak<AppState>) {
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let Some(state) = state.upgrade() else { return };
        // Nothing installed, nothing to start the runtime for.
        if !state.plugins.root.is_dir() {
            continue;
        }
        let Ok(store) = state.plugins.store() else {
            continue;
        };
        for plugin in store.list().unwrap_or_default() {
            let due = plugin
                .record
                .checked
                .is_none_or(|checked| now_ms() - checked >= DAY_MS);
            if !due {
                continue;
            }
            let id = &plugin.manifest.id;
            let outcome = if plugin.record.automatic {
                store.update(id, None).await
            } else {
                store.check(id).await
            };
            match outcome {
                Ok(now) if now.record.current != plugin.record.current => {
                    tracing::info!(
                        "{} updated itself to {}",
                        now.manifest.name,
                        now.record.current
                    );
                    changed(&state, id).await;
                }
                Ok(_) | Err(Error::Conflict(_)) => {}
                Err(e) => tracing::debug!("looking for an update of {id}: {e}"),
            }
        }
    }
}
// ----- the command line -------------------------------------------------------

/// `otake plugin ...`
#[derive(clap::Subcommand)]
pub enum Command {
    /// Show the plugins installed in this Otake
    List,
    /// Install the newest release of a plugin: its id in a marketplace, or `owner/name` of its
    /// repository on GitHub
    Install {
        repository: String,
        /// Agree to what the plugin asks for without being asked
        #[arg(long)]
        yes: bool,
    },
    /// Show what the marketplaces list, or what of it matches some words
    Search { words: Vec<String> },
    /// The marketplaces plugins are chosen from
    Marketplace {
        #[command(subcommand)]
        action: MarketplaceAction,
    },
    /// Install the newer release of a plugin, if there is one
    Update {
        id: String,
        /// Agree to what the newer release asks for, should it ask for more
        #[arg(long)]
        yes: bool,
    },
    /// Go back to the version of a plugin that ran before
    Back { id: String },
    /// Remove a plugin from this Otake
    Remove { id: String },
    /// Check a plugin as installing checks it, and run its fixtures: for the authors of plugins
    Test {
        /// The folder with `plugin.toml` and `plugin.wasm`
        dir: PathBuf,
        /// A folder of fixtures (`*.json`): recorded answers, calls, and what has to come of them
        #[arg(long, value_name = "DIR")]
        fixtures: Option<PathBuf>,
    },
    /// Of the Otake versions given, print the lowest one a plugin says it runs on
    Lowest {
        /// The folder with `plugin.toml`
        dir: PathBuf,
        versions: Vec<String>,
    },
}

/// `otake plugin marketplace ...`
#[derive(clap::Subcommand)]
pub enum MarketplaceAction {
    /// Show the marketplaces of this Otake
    List,
    /// Add a repository on GitHub that lists plugins, as `owner/name`
    Add {
        repository: String,
        /// A GitHub token, for a repository that is not public and the plugins it lists
        #[arg(long, env = "OTAKE_MARKETPLACE_TOKEN", hide_env_values = true)]
        token: Option<String>,
    },
    /// Take a marketplace away; what was installed from it stays
    Remove { id: String },
}

/// What a plugin asks for, one line each, for a person to agree to.
fn asks(approval: &Approval) -> Vec<String> {
    let mut lines = Vec::new();
    if approval.runtime == otake_plugin::Kind::Native {
        lines
            .push("runs as a program of its own, outside the sandbox, with your rights".to_owned());
    }
    for host in &approval.network {
        lines.push(format!("reaches {host}"));
    }
    if approval.files {
        lines.push("reads and writes the folders a workspace hands to it".to_owned());
    }
    if approval.model {
        lines.push("asks the chat model of a workspace, with the workspace's key".to_owned());
    }
    for scope in &approval.scopes {
        lines.push(format!("signs in with {scope}"));
    }
    if lines.is_empty() {
        lines.push("nothing beyond its own store".to_owned());
    }
    lines
}

fn agreed(question: &str) -> bool {
    use std::io::Write as _;
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer).is_ok()
        && matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// Runs `otake plugin ...` for the installation whose configuration is `config`.
pub async fn command(config: &std::path::Path, command: Command) -> Result<(), String> {
    let root = config
        .parent()
        .map_or_else(|| PathBuf::from("plugins"), |dir| dir.join("plugins"));
    let store = || {
        let plugins = Plugins::new(root.clone());
        let instance = crate::instance::Instance::load(config).map_err(|e| e.to_string())?;
        plugins.set_marketplaces(&instance.file().marketplaces);
        plugins.store().map_err(|e| e.to_string())
    };
    match command {
        Command::Search { words } => {
            let words: Vec<String> = words.iter().map(|word| word.to_lowercase()).collect();
            let mut found = 0;
            for catalog in store()?.catalogs(true).await {
                if let Some(error) = &catalog.error {
                    eprintln!("{} could not be read now: {error}", catalog.name);
                }
                for listed in &catalog.plugins {
                    let text = format!(
                        "{} {} {} {} {}",
                        listed.id,
                        listed.name,
                        listed.description,
                        listed.author,
                        listed.categories.join(" ")
                    )
                    .to_lowercase();
                    if !words.iter().all(|word| text.contains(word)) {
                        continue;
                    }
                    found += 1;
                    let version = listed
                        .version
                        .as_ref()
                        .map(|version| format!(" {version}"))
                        .unwrap_or_default();
                    println!(
                        "{}{version} ({}, in {})",
                        listed.name, listed.id, catalog.name
                    );
                    if !listed.description.is_empty() {
                        println!("  {}", listed.description);
                    }
                }
            }
            if found == 0 {
                println!("No plugin in the marketplaces matches.");
            } else {
                println!("Install one with `otake plugin install <id>`.");
            }
            Ok(())
        }
        Command::Marketplace { action } => {
            let store = store()?;
            marketplace_command(config, &store, action).await
        }
        Command::Test { dir, fixtures } => check::test(&dir, fixtures.as_deref()).await,
        Command::Lowest { dir, versions } => {
            let text = std::fs::read_to_string(dir.join("plugin.toml"))
                .map_err(|e| format!("{}: {e}", dir.join("plugin.toml").display()))?;
            let manifest = Manifest::parse(&text).map_err(|e| e.to_string())?;
            // No Otake before 0.8.0 runs plugins, whatever a manifest says.
            let first = semver::Version::new(0, 8, 0);
            let lowest = versions
                .iter()
                .filter_map(|given| {
                    let version: semver::Version = given.trim_start_matches('v').parse().ok()?;
                    (version >= first && manifest.fits(&version)).then_some(version)
                })
                .min()
                .ok_or_else(|| {
                    format!("none of these is an Otake that {} runs on", manifest.name)
                })?;
            println!("{lowest}");
            Ok(())
        }
        Command::List => {
            let installed = store()?.list().map_err(|e| e.to_string())?;
            if installed.is_empty() {
                println!("No plugin is installed.");
            }
            for plugin in installed {
                let update = plugin
                    .record
                    .available
                    .as_ref()
                    .map(|available| format!(", {} is available", available.version))
                    .unwrap_or_default();
                println!(
                    "{} {} ({}, from {}{update})",
                    plugin.manifest.name,
                    plugin.record.current,
                    plugin.manifest.id,
                    plugin.record.repository
                );
            }
            Ok(())
        }
        Command::Install { repository, yes } => {
            let store = store()?;
            // An id names what a marketplace lists under it; Otake's own is asked first.
            let (repository, marketplace) = if repository.contains('/') {
                (repository, None)
            } else {
                let catalogs = store.catalogs(false).await;
                catalogs
                    .iter()
                    .find_map(|catalog| {
                        let listed = catalog.plugins.iter().find(|p| p.id == repository)?;
                        Some((listed.repository.clone(), Some(catalog.id.clone())))
                    })
                    .ok_or_else(|| {
                        format!(
                            "no marketplace lists a plugin `{repository}`: see `otake plugin search`, or name its repository as `owner/name`"
                        )
                    })?
            };
            let offer = store
                .offer(&repository, marketplace.as_deref())
                .await
                .map_err(|e| e.to_string())?;
            println!("{} {}", offer.manifest.name, offer.manifest.version);
            if !offer.manifest.description.is_empty() {
                println!("{}", offer.manifest.description);
            }
            match &offer.marketplace {
                Some(id) if id == OFFICIAL => {}
                Some(_) => println!("It comes from a marketplace your admin added."),
                None => println!("No marketplace lists this plugin: nobody reviewed it."),
            }
            println!("It asks for:");
            for line in asks(&offer.approval) {
                println!("  {line}");
            }
            if !yes && !agreed("Install it?") {
                return Err("nothing was installed".to_owned());
            }
            let installed = store
                .install(&repository, &offer.approval, offer.marketplace.as_deref())
                .await
                .map_err(|e| e.to_string())?;
            println!(
                "Installed {} {}. Switch it on in a workspace's settings, under Plugins.",
                installed.manifest.name, installed.record.current
            );
            Ok(())
        }
        Command::Update { id, yes } => {
            let store = store()?;
            let checked = store.check(&id).await.map_err(|e| e.to_string())?;
            let Some(available) = checked.record.available else {
                match checked.record.note {
                    Some(note) => println!(
                        "{} {} is the newest that runs here. {note}",
                        checked.manifest.name, checked.record.current
                    ),
                    None => println!(
                        "{} {} is the newest.",
                        checked.manifest.name, checked.record.current
                    ),
                }
                return Ok(());
            };
            let mut approval = None;
            if available.asks_more {
                println!("Version {} asks for:", available.version);
                for line in asks(&available.approval) {
                    println!("  {line}");
                }
                if !yes && !agreed("Update to it?") {
                    return Err("nothing was updated".to_owned());
                }
                approval = Some(available.approval);
            }
            let updated = store
                .update(&id, approval.as_ref())
                .await
                .map_err(|e| e.to_string())?;
            println!(
                "{} is at {} now.",
                updated.manifest.name, updated.record.current
            );
            Ok(())
        }
        Command::Back { id } => {
            let back = store()?.back(&id).await.map_err(|e| e.to_string())?;
            println!("{} is back at {}.", back.manifest.name, back.record.current);
            Ok(())
        }
        Command::Remove { id } => {
            store()?.remove(&id).await.map_err(|e| e.to_string())?;
            println!("Removed {id}.");
            Ok(())
        }
    }
}

fn count(plugins: usize) -> String {
    match plugins {
        1 => "1 plugin".to_owned(),
        n => format!("{n} plugins"),
    }
}

/// Runs `otake plugin marketplace ...`. What it changes is written to the configuration; a
/// running server takes it up when it next starts.
async fn marketplace_command(
    config: &std::path::Path,
    store: &Store,
    action: MarketplaceAction,
) -> Result<(), String> {
    let text = |e: Error| e.to_string();
    match action {
        MarketplaceAction::List => {
            for catalog in store.catalogs(true).await {
                let kind = match (catalog.official, catalog.private) {
                    (true, _) => "Otake's own",
                    (false, true) => "private",
                    (false, false) => "public",
                };
                println!(
                    "{} ({}, {}, {kind}): {}",
                    catalog.name,
                    catalog.id,
                    catalog.repository,
                    count(catalog.plugins.len())
                );
                if let Some(error) = catalog.error {
                    println!("  It could not be read now: {error}");
                }
            }
            Ok(())
        }
        MarketplaceAction::Add { repository, token } => {
            let repository = otake_plugin::clean_repository(&repository).map_err(|_| {
                "a marketplace is named by its repository on GitHub, as `owner/name`".to_owned()
            })?;
            let id = Marketplace::id_of(&repository);
            let mut instance = crate::instance::Instance::load(config).map_err(text)?;
            let taken =
                store.catalogs(false).await.iter().any(|known| {
                    known.id == id || known.repository.eq_ignore_ascii_case(&repository)
                });
            if taken {
                return Err(format!(
                    "{repository} is a marketplace of this Otake already"
                ));
            }
            let marketplace = Marketplace {
                id: id.clone(),
                repository: repository.clone(),
                token: token_given(token),
            };
            let catalog = store.try_marketplace(&marketplace).await.map_err(text)?;
            instance
                .file_mut()
                .marketplaces
                .push(crate::instance::MarketplaceEntry {
                    id,
                    repository,
                    token: marketplace.token.unwrap_or_default(),
                });
            instance.save().map_err(text)?;
            println!(
                "Added {} with {}. A running server shows it after a restart.",
                catalog.name,
                count(catalog.plugins.len())
            );
            Ok(())
        }
        MarketplaceAction::Remove { id } => {
            let mut instance = crate::instance::Instance::load(config).map_err(text)?;
            let before = instance.file().marketplaces.len();
            instance
                .file_mut()
                .marketplaces
                .retain(|entry| entry.id != id);
            if instance.file().marketplaces.len() == before {
                return Err(format!(
                    "there is no marketplace `{id}` to remove: see `otake plugin marketplace list`"
                ));
            }
            instance.save().map_err(text)?;
            println!("Removed {id}. What was installed from it stays installed.");
            Ok(())
        }
    }
}

/// For the tests of what builds on plugins.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use otake_plugin::testing::{github, release_manifest, sample, REPOSITORY};

    /// Installs the sample plugin and switches it on in `workspace`, with `folders` handed
    /// to it. `manifest` changes the manifest of its release.
    pub async fn with_sample(
        state: &Arc<AppState>,
        workspace: &str,
        folders: &[&str],
        manifest: impl Fn(String) -> String,
    ) {
        let (shelf, base) = github().await;
        let text = manifest(release_manifest("0.1.0").replace(">=0.8.0", ">=0.1.0"));
        shelf.publish(&base, "0.1.0", &text, sample(), None);
        state.plugins.use_source(Source::at(&base));
        let store = state.plugins.store().expect("the store");
        let offer = store.offer(REPOSITORY, None).await.expect("an offer");
        store
            .install(REPOSITORY, &offer.approval, None)
            .await
            .expect("installed");
        let session = state.session(workspace).await.expect("the workspace");
        let local = Local {
            enabled: true,
            folders: folders.iter().map(|folder| (*folder).to_owned()).collect(),
            links: Vec::new(),
        };
        local.save(&session, "sample").expect("switched on");
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{Method, StatusCode};
    use otake_plugin::testing::{github, release_manifest, sample, REPOSITORY};
    use serde_json::json;

    use crate::http::router;
    use crate::instance::Role;
    use crate::uploads::testing::{call, As};

    /// An admin adds a marketplace that is not public, sees its plugins and their pictures,
    /// installs one of them, and takes the marketplace away again. Its token is kept by the
    /// server and is in no answer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_admin_adds_a_private_marketplace_and_installs_from_it() {
        use tower::ServiceExt as _;

        let (shelf, base) = github().await;
        shelf.list(
            "acme/internal",
            &json!({"name": "Acme internal", "plugins": [{
                "id": "sample", "name": "Sample", "repository": REPOSITORY,
                "description": "Counts things.", "version": "0.1.0", "icon": "sample/icon.png",
            }]}),
        );
        shelf.put(
            "acme/internal",
            "sample/icon.png",
            otake_plugin::testing::PIXEL,
        );
        shelf.lock("acme/internal", "secret-token");
        shelf.lock(REPOSITORY, "secret-token");
        let manifest = release_manifest("0.1.0").replace(">=0.8.0", ">=0.1.0");
        shelf.publish(&base, "0.1.0", &manifest, sample(), None);

        let root = tempfile::tempdir().expect("a folder");
        let (state, _, device) = crate::state::testing::served(root.path()).await;
        state.plugins.use_source(super::Source::at(&base));
        let (_, admin) = state
            .instance()
            .add_token("admin", Role::Admin, None)
            .expect("an admin token");
        let token = admin.clone();
        let (admin, device) = (As::Token(admin), As::Token(device));
        let app = router(state.clone());
        let add = |body: serde_json::Value| {
            let (app, admin) = (app.clone(), &admin);
            async move { call(&app, admin, Method::POST, "/api/marketplaces", Some(body)).await }
        };

        let before = call(&app, &admin, Method::GET, "/api/plugins", None).await;
        assert_eq!(
            before.body["marketplaces"].as_array().map(Vec::len),
            Some(1)
        );
        assert_eq!(before.body["marketplaces"][0]["official"], true);

        // Only an admin adds one, and only one that can be read with what was given.
        let refused = call(
            &app,
            &device,
            Method::POST,
            "/api/marketplaces",
            Some(json!({"repository": "acme/internal", "token": "secret-token"})),
        )
        .await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN);
        let wrong = add(json!({"repository": "acme/internal", "token": "wrong"})).await;
        assert_eq!(wrong.status, StatusCode::BAD_REQUEST, "{}", wrong.body);
        let closed = add(json!({"repository": "acme/internal"})).await;
        assert_eq!(closed.status, StatusCode::NOT_FOUND, "{}", closed.body);
        assert!(state.instance().file().marketplaces.is_empty());

        let added = add(json!({
            "repository": "https://github.com/acme/internal",
            "token": " secret-token ",
        }))
        .await;
        assert_eq!(added.status, StatusCode::CREATED, "{}", added.body);
        assert_eq!(added.body["id"], "acme-internal");
        assert_eq!(added.body["name"], "Acme internal");
        assert_eq!(added.body["private"], true);
        assert_eq!(added.body["plugins"][0]["id"], "sample");
        let again = add(json!({"repository": "acme/internal", "token": "secret-token"})).await;
        assert_eq!(again.status, StatusCode::CONFLICT);
        // The server keeps the token; no answer shows it.
        assert_eq!(
            state.instance().file().marketplaces[0].token,
            "secret-token"
        );
        let listed = call(&app, &admin, Method::GET, "/api/plugins?fresh=true", None).await;
        assert_eq!(listed.body["marketplaces"][1]["id"], "acme-internal");
        for answer in [&added.body, &listed.body] {
            assert!(!answer.to_string().contains("secret-token"), "{answer}");
        }

        // A picture the marketplace lists comes through the server, as the picture it is.
        let picture = |path: &'static str| {
            let app = app.clone();
            let request = axum::http::Request::builder()
                .uri(format!(
                    "/api/marketplaces/acme-internal/picture?path={path}"
                ))
                .header("authorization", format!("Bearer {token}"))
                .body(axum::body::Body::empty())
                .expect("a request");
            async move { app.oneshot(request).await.expect("an answer") }
        };
        let icon = picture("sample/icon.png").await;
        assert_eq!(icon.status(), StatusCode::OK);
        assert_eq!(icon.headers()["content-type"], "image/png");
        assert_eq!(icon.headers()["x-content-type-options"], "nosniff");
        assert_eq!(picture("index.json").await.status(), StatusCode::NOT_FOUND);

        // Installed from that marketplace, with its token, and waiting to be asked to update.
        let offer = call(
            &app,
            &admin,
            Method::GET,
            &format!("/api/plugins/offer?repository={REPOSITORY}&marketplace=acme-internal"),
            None,
        )
        .await;
        assert_eq!(offer.status, StatusCode::OK, "{}", offer.body);
        assert_eq!(offer.body["marketplace"], "acme-internal");
        let installed = call(
            &app,
            &admin,
            Method::POST,
            "/api/plugins",
            Some(json!({
                "repository": REPOSITORY,
                "approval": offer.body["approval"],
                "marketplace": "acme-internal",
            })),
        )
        .await;
        assert_eq!(installed.status, StatusCode::CREATED, "{}", installed.body);
        assert_eq!(installed.body["record"]["marketplace"], "acme-internal");
        assert_eq!(installed.body["record"]["automatic"], false);

        // A token that does not work is not taken in place of the one that does.
        let swapped = call(
            &app,
            &admin,
            Method::PUT,
            "/api/marketplaces/acme-internal",
            Some(json!({"token": "wrong"})),
        )
        .await;
        assert_eq!(swapped.status, StatusCode::BAD_REQUEST, "{}", swapped.body);
        assert_eq!(
            state.instance().file().marketplaces[0].token,
            "secret-token"
        );

        // Otake's own stays; the added one goes, and what came from it stays installed.
        let own = call(
            &app,
            &admin,
            Method::DELETE,
            "/api/marketplaces/official",
            None,
        )
        .await;
        assert_eq!(own.status, StatusCode::BAD_REQUEST);
        let gone = call(
            &app,
            &admin,
            Method::DELETE,
            "/api/marketplaces/acme-internal",
            None,
        )
        .await;
        assert_eq!(gone.status, StatusCode::NO_CONTENT);
        let after = call(&app, &admin, Method::GET, "/api/plugins", None).await;
        assert_eq!(after.body["marketplaces"].as_array().map(Vec::len), Some(1));
        assert_eq!(after.body["installed"][0]["manifest"]["id"], "sample");
    }

    /// An admin installs a plugin after seeing what it asks for; a workspace switches it on
    /// and hands it a folder; its settings keep their secrets; removing it removes all of it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_admin_installs_a_plugin_and_a_workspace_switches_it_on() {
        let (shelf, base) = github().await;
        let manifest = release_manifest("0.1.0").replace(">=0.8.0", ">=0.1.0")
            + "
            [[settings]]
            key = \"region\"
            label = \"Region\"

            [[settings]]
            key = \"api_key\"
            label = \"API key\"
            secret = true
            ";
        shelf.publish(&base, "0.1.0", &manifest, sample(), None);

        let root = tempfile::tempdir().expect("a folder");
        let (state, workspace, device) = crate::state::testing::served(root.path()).await;
        state.plugins.use_source(super::Source::at(&base));
        let (_, admin) = state
            .instance()
            .add_token("admin", Role::Admin, None)
            .expect("an admin token");
        let (admin, device) = (As::Token(admin), As::Token(device));
        let app = router(state.clone());
        let plugins = format!("/api/w/{workspace}/plugins");

        // Installing is an admin's: a device token does not even see the list.
        let refused = call(&app, &device, Method::GET, "/api/plugins", None).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN);

        let offer = call(
            &app,
            &admin,
            Method::GET,
            &format!("/api/plugins/offer?repository={REPOSITORY}"),
            None,
        )
        .await;
        assert_eq!(offer.status, StatusCode::OK, "{}", offer.body);
        assert_eq!(
            offer.body["approval"]["network"],
            json!(["api.example.com"])
        );
        let installed = call(
            &app,
            &admin,
            Method::POST,
            "/api/plugins",
            Some(json!({"repository": REPOSITORY, "approval": offer.body["approval"]})),
        )
        .await;
        assert_eq!(installed.status, StatusCode::CREATED, "{}", installed.body);
        assert_eq!(installed.body["record"]["current"], "0.1.0");

        // A secret is written and not read back; the other setting is.
        let configured = call(
            &app,
            &admin,
            Method::PUT,
            "/api/plugins/sample",
            Some(json!({"settings": {"region": "eu", "api_key": "s3cret"}})),
        )
        .await;
        assert_eq!(configured.status, StatusCode::OK, "{}", configured.body);
        assert_eq!(
            configured.body["settings"],
            json!([
                {"key": "region", "label": "Region", "hint": null, "secret": false, "set": true, "value": "eu"},
                {"key": "api_key", "label": "API key", "hint": null, "secret": true, "set": true, "value": null},
            ])
        );
        let unknown = call(
            &app,
            &admin,
            Method::PUT,
            "/api/plugins/sample",
            Some(json!({"settings": {"other": "x"}})),
        )
        .await;
        assert_eq!(unknown.status, StatusCode::BAD_REQUEST);

        // In a workspace it is off until an admin switches it on; everyone there sees it.
        let listed = call(&app, &device, Method::GET, &plugins, None).await;
        assert_eq!(listed.body["plugins"][0]["enabled"], false);
        assert_eq!(listed.body["plugins"][0]["tools"], json!([]));
        let on = json!({"enabled": true, "folders": [""]});
        let refused = call(
            &app,
            &device,
            Method::PUT,
            &format!("{plugins}/sample"),
            Some(on.clone()),
        )
        .await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN);
        let nowhere = call(
            &app,
            &admin,
            Method::PUT,
            &format!("{plugins}/sample"),
            Some(json!({"enabled": true, "folders": ["No such folder"]})),
        )
        .await;
        assert_eq!(nowhere.status, StatusCode::BAD_REQUEST);
        let switched = call(
            &app,
            &admin,
            Method::PUT,
            &format!("{plugins}/sample"),
            Some(on),
        )
        .await;
        assert_eq!(switched.status, StatusCode::OK, "{}", switched.body);
        // Running now: what it offers is what the module itself says.
        assert_eq!(switched.body["problem"], json!(null));
        assert_eq!(switched.body["tools"][0]["name"], "count");

        let session = state.session(&workspace).await.expect("the workspace");
        let live = state
            .plugins
            .live(&state, &session, "sample")
            .expect("an instance");
        // It reaches the folder it was handed, through the workspace's own file layer.
        live.call(
            "host",
            json!({"method": "files.write", "params": {"path": "from-plugin.md", "text": "hello"}}),
        )
        .await
        .expect("written");
        assert_eq!(
            session
                .read_note("from-plugin.md")
                .expect("the note")
                .content,
            "hello"
        );
        // The secret goes into its requests and not into its hands.
        let secret = live
            .call(
                "host",
                json!({"method": "settings.get", "params": {"key": "api_key"}}),
            )
            .await;
        assert!(secret
            .expect_err("refused")
            .to_string()
            .contains("is a secret"));
        let region = live
            .call(
                "host",
                json!({"method": "settings.get", "params": {"key": "region"}}),
            )
            .await;
        assert_eq!(region.expect("a setting"), json!("eu"));

        let removed = call(&app, &admin, Method::DELETE, "/api/plugins/sample", None).await;
        assert_eq!(removed.status, StatusCode::NO_CONTENT);
        let after = call(&app, &admin, Method::GET, "/api/plugins", None).await;
        assert_eq!(after.body["installed"], json!([]));
        assert!(state.instance().file().plugins.is_empty());
        assert!(state.plugins.live(&state, &session, "sample").is_err());
    }

    /// A stand-in for a sign-in service. Answers its address and what it was told.
    async fn provider() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use axum::extract::{Form, State};
        use axum::http::HeaderMap;
        use std::collections::HashMap;
        type Seen = std::sync::Arc<std::sync::Mutex<Vec<String>>>;
        type Fields = Form<HashMap<String, String>>;

        let seen = Seen::default();
        let app = axum::Router::new()
            .route(
                "/token",
                axum::routing::post(|State(seen): State<Seen>, Form(form): Fields| async move {
                    let field = |name: &str| form.get(name).map(String::as_str).unwrap_or_default();
                    let secret = field("client_id") == "cid" && field("client_secret") == "shh";
                    let tokens = match field("grant_type") {
                        "authorization_code" if secret && field("code") == "the-code" => {
                            seen.lock().unwrap().push(format!("verifier {}", field("code_verifier")));
                            // Runs out at once, so that the first use renews it.
                            json!({"access_token": "at-1", "refresh_token": "rt-1", "expires_in": 1})
                        }
                        "refresh_token" if secret && field("refresh_token") == "rt-1" => {
                            json!({"access_token": "at-2", "expires_in": 3600})
                        }
                        _ => {
                            return Err((
                                StatusCode::BAD_REQUEST,
                                axum::Json(json!({"error": "invalid_grant", "error_description": "not known here"})),
                            ))
                        }
                    };
                    Ok(axum::Json(tokens))
                }),
            )
            .route(
                "/revoke",
                axum::routing::post(|State(seen): State<Seen>, Form(form): Fields| async move {
                    seen.lock().unwrap().push(format!("revoked {}", form["token"]));
                }),
            )
            .route(
                "/me",
                axum::routing::get(|headers: HeaderMap| async move {
                    let sent = headers.get("authorization").and_then(|value| value.to_str().ok());
                    axum::Json(json!({"authorization": sent}))
                }),
            )
            .with_state(seen.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let address = listener.local_addr().expect("its address");
        tokio::spawn(async move { axum::serve(listener, app).await });
        (format!("http://{address}"), seen)
    }

    /// Otake runs the sign-in of a plugin: the admin brings the OAuth client, the browser
    /// goes to the provider and comes back with a code, and from then on the plugin's
    /// requests carry a token it never holds. Signing out takes it back.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn otake_signs_a_plugin_in_and_out() {
        use base64::Engine as _;
        use sha2::Digest as _;

        let (shelf, base) = github().await;
        let (service, seen) = provider().await;
        let manifest = release_manifest("0.1.0").replace(">=0.8.0", ">=0.1.0")
            + "
            [auth.oauth]
            authorize = \"https://auth.example.com/authorize\"
            token = \"https://api.example.com/token\"
            revoke = \"https://api.example.com/revoke\"
            scopes = [\"files.read\", \"files.write\"]
            params = { access_type = \"offline\" }

            [[settings]]
            key = \"client_id\"
            label = \"OAuth client id\"

            [[settings]]
            key = \"client_secret\"
            label = \"OAuth client secret\"
            secret = true
            ";
        shelf.publish(&base, "0.1.0", &manifest, sample(), None);

        let root = tempfile::tempdir().expect("a folder");
        let (state, workspace, _) = crate::state::testing::served(root.path()).await;
        state.plugins.use_source(super::Source::at(&base));
        state.plugins.use_provider(&service);
        let (_, admin) = state
            .instance()
            .add_token("admin", Role::Admin, None)
            .expect("an admin token");
        let admin = As::Token(admin);
        let app = router(state.clone());
        let plugin = format!("/api/w/{workspace}/plugins/sample");
        let put = |uri: String, body: serde_json::Value| {
            let (app, admin) = (&app, &admin);
            async move { call(app, admin, Method::PUT, &uri, Some(body)).await }
        };

        let offer = call(
            &app,
            &admin,
            Method::GET,
            &format!("/api/plugins/offer?repository={REPOSITORY}"),
            None,
        )
        .await;
        assert_eq!(
            offer.body["approval"]["scopes"],
            json!(["files.read", "files.write"])
        );
        let install = json!({"repository": REPOSITORY, "approval": offer.body["approval"]});
        let installed = call(&app, &admin, Method::POST, "/api/plugins", Some(install)).await;
        assert_eq!(installed.status, StatusCode::CREATED, "{}", installed.body);
        let on = put(plugin.clone(), json!({"enabled": true})).await;
        assert_eq!(on.body["auth"]["ready"], false);
        assert_eq!(on.body["auth"]["account"], json!(null));

        // No sign-in before the installation has its OAuth client.
        let early = call(
            &app,
            &admin,
            Method::POST,
            &format!("{plugin}/signin"),
            None,
        )
        .await;
        assert_eq!(early.status, StatusCode::CONFLICT);
        let client = json!({"settings": {"client_id": "cid", "client_secret": "shh"}});
        let configured = put("/api/plugins/sample".to_owned(), client).await;
        assert_eq!(configured.status, StatusCode::OK);

        let started = call(
            &app,
            &admin,
            Method::POST,
            &format!("{plugin}/signin"),
            None,
        )
        .await;
        assert_eq!(started.status, StatusCode::OK, "{}", started.body);
        let redirect = "https://notes.example/api/plugins/oauth/callback";
        assert_eq!(started.body["redirect_uri"], redirect);
        let url =
            url::Url::parse(started.body["url"].as_str().expect("an address")).expect("a URL");
        let sent: std::collections::HashMap<String, String> =
            url.query_pairs().into_owned().collect();
        assert_eq!(url.path(), "/authorize");
        assert_eq!(sent["client_id"], "cid");
        assert_eq!(sent["redirect_uri"], redirect);
        assert_eq!(sent["scope"], "files.read files.write");
        assert_eq!(sent["access_type"], "offline");
        assert_eq!(sent["code_challenge_method"], "S256");
        assert!(
            !url.as_str().contains("shh"),
            "the secret stays on the server"
        );

        // The browser comes back without any token of Otake: the state is what counts.
        let back = |state: &str| {
            let uri = format!("/api/plugins/oauth/callback?code=the-code&state={state}");
            let app = &app;
            async move { call(app, &As::Nobody, Method::GET, &uri, None).await.status }
        };
        assert_eq!(back("made-up").await, StatusCode::BAD_REQUEST);
        assert_eq!(back(&sent["state"]).await, StatusCode::OK);
        // A state works once.
        assert_eq!(back(&sent["state"]).await, StatusCode::BAD_REQUEST);
        let verifier = seen.lock().unwrap()[0]
            .trim_start_matches("verifier ")
            .to_owned();
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(sha2::Sha256::digest(verifier.as_bytes()));
        assert_eq!(sent["code_challenge"], challenge);

        let listed = call(
            &app,
            &admin,
            Method::GET,
            &format!("/api/w/{workspace}/plugins"),
            None,
        )
        .await;
        let auth = &listed.body["plugins"][0]["auth"];
        assert_eq!(auth["ready"], true);
        assert!(auth["account"]["since"].as_i64().is_some(), "{auth}");
        assert!(
            !listed.body.to_string().contains("rt-1"),
            "tokens are not answered"
        );

        // The plugin asks for a request with the sign-in; the token ran out and was renewed.
        let session = state.session(&workspace).await.expect("the workspace");
        let live = state
            .plugins
            .live(&state, &session, "sample")
            .expect("an instance");
        let me = json!({
            "method": "http.request",
            "params": {"method": "GET", "url": format!("{service}/me"), "auth": true},
        });
        let answer = live.call("host", me.clone()).await.expect("an answer");
        assert_eq!(answer["body"], r#"{"authorization":"Bearer at-2"}"#);

        let out = call(
            &app,
            &admin,
            Method::DELETE,
            &format!("{plugin}/signin"),
            None,
        )
        .await;
        assert_eq!(out.status, StatusCode::NO_CONTENT);
        assert_eq!(seen.lock().unwrap().last().expect("a call"), "revoked rt-1");
        let refused = live.call("host", me).await.expect_err("signed out");
        assert!(
            refused.to_string().contains("nobody is signed in"),
            "{refused}"
        );
    }
}
