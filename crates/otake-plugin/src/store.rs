//! The plugins of an installation: installing one from the releases of its public repository,
//! updating it, and going back to the version before.
//!
//! A release is taken only when `SHA256SUMS` vouches for what was downloaded, its manifest is
//! sound and fits this Otake, and its module loads in the sandbox and describes itself. The
//! version that ran before stays on disk as the way back.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use futures_util::StreamExt as _;
use otake_core::{now_ms, Error, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::host::{FileInfo, Host, HostCalls, Limits};
use crate::manifest::{Approval, Kind, Manifest};
use crate::sandbox::{Instance, Runtime};

const MANIFEST: &str = "plugin.toml";
const MODULE: &str = "plugin.wasm";
const SUMS: &str = "SHA256SUMS";
const RECORD: &str = "installed.json";
/// The reviewed plugins, as shipped with this build. The copy in the repository is newer.
const SHIPPED_INDEX: &str = include_str!("../../../plugins/index.json");

const SMALL: usize = 256 * 1024;
const MAX_MODULE: usize = 64 * 1024 * 1024;
const MAX_PROGRAM: usize = 256 * 1024 * 1024;
/// How long the answer about what is listed and released is good for.
const FRESH_MS: i64 = 60 * 60 * 1000;

/// Where releases and the list of reviewed plugins come from. Tests name a server of their
/// own.
#[derive(Debug, Clone)]
pub struct Source {
    /// The API that lists releases.
    pub api: String,
    /// The host releases are downloaded from.
    pub download: String,
    /// The address of the list of reviewed plugins.
    pub index: String,
}

impl Default for Source {
    fn default() -> Source {
        Source {
            api: "https://api.github.com".to_owned(),
            download: "https://github.com".to_owned(),
            index: "https://raw.githubusercontent.com/igun997/otake/main/plugins/index.json"
                .to_owned(),
        }
    }
}

impl Source {
    /// Everything from one address, laid out as GitHub lays it out.
    pub fn at(base: &str) -> Source {
        let base = base.trim_end_matches('/');
        Source {
            api: base.to_owned(),
            download: base.to_owned(),
            index: format!("{base}/index.json"),
        }
    }
}

/// A plugin somebody reviewed: an entry of `plugins/index.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    pub id: String,
    pub name: String,
    pub repository: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Deserialize)]
struct Index {
    plugins: Vec<Listed>,
}

/// A newer release that fits, seen at the last check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Available {
    pub version: Version,
    /// Whether it asks for more than was approved: such an update waits for a person.
    pub asks_more: bool,
    pub approval: Approval,
    pub notes: Option<String>,
}

/// What an installation keeps about a plugin beside its releases: `installed.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub repository: String,
    pub current: Version,
    /// The version that ran before, still on disk.
    #[serde(default)]
    pub previous: Option<Version>,
    pub approved: Approval,
    /// Whether it is on the list of reviewed plugins.
    #[serde(default)]
    pub listed: bool,
    /// Whether it updates by itself.
    #[serde(default)]
    pub automatic: bool,
    pub installed: i64,
    pub updated: i64,
    #[serde(default)]
    pub checked: Option<i64>,
    #[serde(default)]
    pub available: Option<Available>,
    /// Why a newer release is not offered, or why the last update did not happen.
    #[serde(default)]
    pub note: Option<String>,
    /// A version a person went back from: not installed again by itself.
    #[serde(default)]
    pub left: Option<Version>,
}

/// An installed plugin.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Installed {
    pub manifest: Manifest,
    pub record: Record,
}

/// A release that can be installed, read so that a person sees what it asks before saying
/// yes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Offer {
    pub manifest: Manifest,
    pub approval: Approval,
    pub listed: bool,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct ApiRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
}

/// A release whose manifest was read, checked and found to fit.
struct Candidate {
    manifest: Manifest,
    manifest_text: Vec<u8>,
    sums: String,
    release: ApiRelease,
}

/// The newest fitting release, or why there is none.
enum Found {
    Fits(Box<Candidate>),
    /// Nothing newer fits; the words say why the newest release does not, if one is newer.
    Nothing(Option<String>),
}

pub struct Store {
    root: PathBuf,
    source: Source,
    otake: Version,
    runtime: Arc<Runtime>,
    http: reqwest::Client,
    /// Compiled modules by plugin, with the version they are of.
    modules: Mutex<HashMap<String, (Version, wasmtime::Module)>>,
    index: Mutex<Option<(i64, Vec<Listed>)>>,
    /// Installs, updates and removals run one at a time.
    turn: tokio::sync::Mutex<()>,
}

impl Store {
    /// The plugins kept in `root`, for the Otake of version `otake`.
    pub fn open(
        root: &Path,
        otake: Version,
        runtime: Arc<Runtime>,
        source: Source,
    ) -> Result<Store> {
        std::fs::create_dir_all(root)?;
        let http = reqwest::Client::builder()
            .user_agent(format!("otake/{otake} (plugins)"))
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| Error::internal(format!("cannot start the network: {e}")))?;
        Ok(Store {
            root: root.to_owned(),
            source,
            otake,
            runtime,
            http,
            modules: Mutex::default(),
            index: Mutex::default(),
            turn: tokio::sync::Mutex::default(),
        })
    }

    pub fn runtime(&self) -> &Arc<Runtime> {
        &self.runtime
    }

    // ----- what is installed ------------------------------------------------

    pub fn list(&self) -> Result<Vec<Installed>> {
        let mut plugins = Vec::new();
        for entry in std::fs::read_dir(&self.root)? {
            let name = entry?.file_name();
            let Some(id) = name.to_str() else { continue };
            if self.root.join(id).join(RECORD).is_file() {
                match self.get(id) {
                    Ok(plugin) => plugins.push(plugin),
                    Err(e) => tracing::warn!("the plugin {id} cannot be read: {e}"),
                }
            }
        }
        plugins.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
        Ok(plugins)
    }

    pub fn get(&self, id: &str) -> Result<Installed> {
        let record = self.record(id)?;
        let manifest = self.manifest_of(id, &record.current)?;
        Ok(Installed { manifest, record })
    }

    fn folder(&self, id: &str) -> Result<PathBuf> {
        // An id is a folder name here: nothing that could step out of the root.
        let sound = !id.is_empty()
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !sound {
            return Err(Error::not_found(format!("no plugin `{id}` is installed")));
        }
        Ok(self.root.join(id))
    }

    fn record(&self, id: &str) -> Result<Record> {
        let text = std::fs::read(self.folder(id)?.join(RECORD))
            .map_err(|_| Error::not_found(format!("no plugin `{id}` is installed")))?;
        serde_json::from_slice(&text).map_err(|e| {
            Error::internal(format!("what is kept about the plugin {id} is broken: {e}"))
        })
    }

    fn save(&self, id: &str, record: &Record) -> Result<()> {
        let folder = self.folder(id)?;
        let text = serde_json::to_vec_pretty(record).map_err(|e| Error::internal(e.to_string()))?;
        let staged = folder.join(format!(".{RECORD}.new"));
        std::fs::write(&staged, text)?;
        Ok(std::fs::rename(staged, folder.join(RECORD))?)
    }

    fn manifest_of(&self, id: &str, version: &Version) -> Result<Manifest> {
        let path = self.folder(id)?.join(version.to_string()).join(MANIFEST);
        Manifest::parse(&std::fs::read_to_string(path)?)
    }

    /// The module of an installed plugin, compiled once per version.
    pub fn module(&self, id: &str) -> Result<(Manifest, wasmtime::Module)> {
        let installed = self.get(id)?;
        let version = installed.record.current;
        if installed.manifest.runtime != Kind::Wasm {
            return Err(Error::invalid(format!(
                "{} is a program of its own, not a module",
                installed.manifest.name
            )));
        }
        let mut modules = self.modules.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((compiled, module)) = modules.get(id) {
            if *compiled == version {
                return Ok((installed.manifest, module.clone()));
            }
        }
        let wasm = std::fs::read(self.folder(id)?.join(version.to_string()).join(MODULE))?;
        let module = self.runtime.compile(&wasm)?;
        modules.insert(id.to_owned(), (version, module.clone()));
        Ok((installed.manifest, module))
    }

    /// An instance of an installed plugin, not started yet: its module in the sandbox, or
    /// its program when it is one of its own.
    pub fn instance(&self, id: &str, calls: HostCalls) -> Result<Instance> {
        let installed = self.get(id)?;
        if installed.manifest.runtime == Kind::Wasm {
            let (_, module) = self.module(id)?;
            return Ok(Instance::new(&self.runtime, module, calls));
        }
        let program = self
            .folder(id)?
            .join(installed.record.current.to_string())
            .join(program_name()?);
        if !program.is_file() {
            return Err(Error::unavailable(format!(
                "{} has no program for this machine",
                installed.manifest.name
            )));
        }
        Ok(Instance::native(&program, calls))
    }

    // ----- the list of reviewed plugins -------------------------------------

    /// The reviewed plugins: the list in the repository, or the one this build shipped with
    /// when that cannot be reached.
    pub async fn listed(&self) -> Vec<Listed> {
        let cached = self
            .index
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some((at, plugins)) = &cached {
            if now_ms() - at < FRESH_MS {
                return plugins.clone();
            }
        }
        let fetched = async {
            let bytes = self.fetch(&self.source.index, SMALL).await?;
            serde_json::from_slice::<Index>(&bytes)
                .map_err(|e| Error::unavailable(format!("the list of plugins cannot be read: {e}")))
        }
        .await;
        let plugins = match fetched {
            Ok(index) => index.plugins,
            Err(e) => {
                tracing::debug!("using the shipped list of plugins: {e}");
                match cached {
                    Some((_, plugins)) => plugins,
                    None => serde_json::from_str::<Index>(SHIPPED_INDEX)
                        .map(|index| index.plugins)
                        .unwrap_or_default(),
                }
            }
        };
        *self.index.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((now_ms(), plugins.clone()));
        plugins
    }

    async fn is_listed(&self, repository: &str) -> bool {
        self.listed()
            .await
            .iter()
            .any(|listed| listed.repository.eq_ignore_ascii_case(repository))
    }

    // ----- install, update, the way back ------------------------------------

    /// What installing `repository` (`owner/name`) would install, and what it asks for.
    pub async fn offer(&self, repository: &str) -> Result<Offer> {
        let repository = clean_repository(repository)?;
        let candidate = match self.newest(&repository, None, None).await? {
            Found::Fits(candidate) => candidate,
            Found::Nothing(why) => {
                return Err(Error::invalid(why.unwrap_or_else(|| {
                    format!("{repository} has no release with a plugin in it")
                })))
            }
        };
        Ok(Offer {
            approval: candidate.manifest.approval(),
            listed: self.is_listed(&repository).await,
            notes: candidate.release.html_url.clone(),
            manifest: candidate.manifest,
        })
    }

    /// Installs the newest release of `repository` that fits. `approved` is what the person
    /// saw and agreed to; a release that asks for anything else is not installed.
    pub async fn install(&self, repository: &str, approved: &Approval) -> Result<Installed> {
        let repository = clean_repository(repository)?;
        let _turn = self.turn.lock().await;
        let candidate = match self.newest(&repository, None, None).await? {
            Found::Fits(candidate) => candidate,
            Found::Nothing(why) => {
                return Err(Error::invalid(why.unwrap_or_else(|| {
                    format!("{repository} has no release with a plugin in it")
                })))
            }
        };
        let manifest = candidate.manifest.clone();
        if manifest.approval() != *approved {
            return Err(Error::conflict(format!(
                "what {} asks for is not what was agreed to: look at it again",
                manifest.name
            )));
        }
        let folder = self.folder(&manifest.id)?;
        if folder.join(RECORD).is_file() {
            return Err(Error::conflict(format!(
                "{} is installed already; update it instead",
                manifest.name
            )));
        }
        std::fs::create_dir_all(&folder)?;
        self.place(&candidate).await?;
        let listed = self.is_listed(&repository).await;
        let now = now_ms();
        let record = Record {
            repository,
            current: manifest.version.clone(),
            previous: None,
            approved: approved.clone(),
            listed,
            // A reviewed plugin keeps itself up to date; another one waits to be asked.
            automatic: listed,
            installed: now,
            updated: now,
            checked: Some(now),
            available: None,
            note: None,
            left: None,
        };
        self.save(&manifest.id, &record)?;
        Ok(Installed { manifest, record })
    }

    /// Looks for a newer release that fits, and remembers what it found.
    pub async fn check(&self, id: &str) -> Result<Installed> {
        let _turn = self.turn.lock().await;
        self.look(id).await.map(|(installed, _)| installed)
    }

    async fn look(&self, id: &str) -> Result<(Installed, Option<Box<Candidate>>)> {
        let mut record = self.record(id)?;
        let found = self
            .newest(
                &record.repository,
                Some(&record.current),
                record.left.as_ref(),
            )
            .await?;
        record.checked = Some(now_ms());
        let candidate = match found {
            Found::Fits(candidate) => {
                record.available = Some(Available {
                    version: candidate.manifest.version.clone(),
                    asks_more: candidate.manifest.asks_more_than(&record.approved),
                    approval: candidate.manifest.approval(),
                    notes: candidate.release.html_url.clone(),
                });
                record.note = None;
                Some(candidate)
            }
            Found::Nothing(why) => {
                record.available = None;
                record.note = why;
                None
            }
        };
        self.save(id, &record)?;
        Ok((self.get(id)?, candidate))
    }

    /// Installs the newer release, if there is one. One that asks for more than was approved
    /// needs `approved` to be exactly what it asks.
    pub async fn update(&self, id: &str, approved: Option<&Approval>) -> Result<Installed> {
        let _turn = self.turn.lock().await;
        let (installed, candidate) = self.look(id).await?;
        let Some(candidate) = candidate else {
            return Ok(installed);
        };
        let mut record = installed.record;
        let wanted = candidate.manifest.approval();
        if candidate.manifest.asks_more_than(&record.approved) && approved != Some(&wanted) {
            return Err(Error::conflict(format!(
                "version {} of {} asks for more than was agreed to: it waits for a yes",
                candidate.manifest.version, candidate.manifest.name
            )));
        }
        if candidate.manifest.id != id {
            return Err(Error::invalid(format!(
                "the newer release calls itself `{}`, not `{id}`",
                candidate.manifest.id
            )));
        }
        if let Err(e) = self.place(&candidate).await {
            // The version that runs keeps running; what went wrong is kept for the person.
            record.note = Some(format!(
                "Version {} was not installed: {e}",
                candidate.manifest.version
            ));
            self.save(id, &record)?;
            return Err(e);
        }
        let before = std::mem::replace(&mut record.current, candidate.manifest.version.clone());
        let dropped = record.previous.replace(before);
        record.approved = wanted;
        record.updated = now_ms();
        record.available = None;
        record.note = None;
        record.left = None;
        self.save(id, &record)?;
        if let Some(old) = dropped.filter(|old| *old != record.current) {
            let _ = std::fs::remove_dir_all(self.folder(id)?.join(old.to_string()));
        }
        self.get(id)
    }

    /// Goes back to the version that ran before. The version left behind is not installed
    /// again by itself.
    pub async fn back(&self, id: &str) -> Result<Installed> {
        let _turn = self.turn.lock().await;
        let mut record = self.record(id)?;
        let Some(previous) = record.previous.take() else {
            return Err(Error::conflict(
                "there is no version before this one to go back to",
            ));
        };
        let before = self.manifest_of(id, &previous)?;
        let left = std::mem::replace(&mut record.current, previous);
        record.approved = before.approval();
        record.left = Some(left.clone());
        record.previous = Some(left);
        record.available = None;
        record.updated = now_ms();
        self.save(id, &record)?;
        self.get(id)
    }

    /// Whether the plugin updates by itself.
    pub async fn set_automatic(&self, id: &str, automatic: bool) -> Result<Installed> {
        let _turn = self.turn.lock().await;
        let mut record = self.record(id)?;
        record.automatic = automatic;
        self.save(id, &record)?;
        self.get(id)
    }

    /// Removes the plugin and every version of it from this installation.
    pub async fn remove(&self, id: &str) -> Result<()> {
        let _turn = self.turn.lock().await;
        self.record(id)?;
        self.modules
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
        Ok(std::fs::remove_dir_all(self.folder(id)?)?)
    }

    /// Downloads the program of a release, checks it, proves that it loads, and puts the
    /// release into its folder beside the others.
    async fn place(&self, candidate: &Candidate) -> Result<()> {
        let manifest = &candidate.manifest;
        let (asset, max) = match manifest.runtime {
            Kind::Wasm => (MODULE.to_owned(), MAX_MODULE),
            Kind::Native => (program_name()?, MAX_PROGRAM),
        };
        let program = self
            .asset(&manifest.repository, &candidate.release, &asset, max)
            .await?;
        vouched(&candidate.sums, &asset, &program)?;
        if manifest.runtime == Kind::Wasm {
            let module = self.runtime.compile(&program)?;
            prove(&self.runtime, manifest, &module).await?;
        }
        let folder = self.folder(&manifest.id)?;
        let staged = folder.join(format!(".staged-{}", manifest.version));
        let _ = std::fs::remove_dir_all(&staged);
        std::fs::create_dir_all(&staged)?;
        std::fs::write(staged.join(MANIFEST), &candidate.manifest_text)?;
        std::fs::write(staged.join(&asset), &program)?;
        #[cfg(unix)]
        if manifest.runtime == Kind::Native {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(staged.join(&asset), std::fs::Permissions::from_mode(0o755))?;
        }
        let place = folder.join(manifest.version.to_string());
        let _ = std::fs::remove_dir_all(&place);
        Ok(std::fs::rename(staged, place)?)
    }

    // ----- releases ---------------------------------------------------------

    /// The newest release of `repository` that fits this Otake, newer than `than` and not
    /// `left`.
    async fn newest(
        &self,
        repository: &str,
        than: Option<&Version>,
        left: Option<&Version>,
    ) -> Result<Found> {
        let url = format!(
            "{}/repos/{repository}/releases?per_page=20",
            self.source.api
        );
        let listing = self
            .fetch(&url, 4 * 1024 * 1024)
            .await
            .map_err(|e| match e {
                Error::NotFound(_) => Error::not_found(format!(
                    "there is no public repository {repository} on GitHub"
                )),
                other => other,
            })?;
        let releases: Vec<ApiRelease> = serde_json::from_slice(&listing).map_err(|e| {
            Error::unavailable(format!("GitHub's answer is not a list of releases: {e}"))
        })?;
        let mut versions: Vec<(Version, ApiRelease)> = releases
            .into_iter()
            .filter(|release| !release.draft && !release.prerelease)
            .filter_map(|release| Some((parse_tag(&release.tag_name)?, release)))
            .filter(|(version, _)| than.is_none_or(|than| version > than) && left != Some(version))
            .collect();
        versions.sort_by(|a, b| b.0.cmp(&a.0));
        let mut why = None;
        for (version, release) in versions {
            match self.read(repository, &version, release).await {
                Ok(candidate) => return Ok(Found::Fits(Box::new(candidate))),
                // The newest release says why nothing newer is offered.
                Err(e) => {
                    why.get_or_insert(format!("Version {version} is not offered: {e}"));
                }
            }
        }
        Ok(Found::Nothing(why))
    }

    /// Reads the manifest of a release and checks it: vouched for, sound, of this repository
    /// and version, and fitting this Otake.
    async fn read(
        &self,
        repository: &str,
        version: &Version,
        release: ApiRelease,
    ) -> Result<Candidate> {
        let sums = self.asset(repository, &release, SUMS, SMALL).await?;
        let sums = String::from_utf8(sums)
            .map_err(|_| Error::invalid("the release's SHA256SUMS is not text"))?;
        let manifest_text = self.asset(repository, &release, MANIFEST, SMALL).await?;
        vouched(&sums, MANIFEST, &manifest_text)?;
        let text = std::str::from_utf8(&manifest_text)
            .map_err(|_| Error::invalid("plugin.toml is not text"))?;
        let manifest = Manifest::parse(text)?;
        if manifest.version != *version {
            return Err(Error::invalid(format!(
                "its manifest says version {}, its tag {}",
                manifest.version, release.tag_name
            )));
        }
        if !manifest.repository.eq_ignore_ascii_case(repository) {
            return Err(Error::invalid(format!(
                "its manifest names the repository {}, not {repository}",
                manifest.repository
            )));
        }
        if !manifest.fits(&self.otake) {
            return Err(Error::invalid(format!(
                "it needs Otake {}; this is Otake {}",
                manifest.otake, self.otake
            )));
        }
        Ok(Candidate {
            manifest,
            manifest_text,
            sums,
            release,
        })
    }

    /// Downloads one file of a release, from the release's own download path and nowhere
    /// else.
    async fn asset(
        &self,
        repository: &str,
        release: &ApiRelease,
        name: &str,
        max: usize,
    ) -> Result<Vec<u8>> {
        let listed = release
            .assets
            .iter()
            .find(|asset| asset.name == name)
            .ok_or_else(|| Error::invalid(format!("the release has no {name}")))?;
        let expected = format!(
            "{}/{repository}/releases/download/{}/{name}",
            self.source.download, release.tag_name
        );
        if !listed.browser_download_url.eq_ignore_ascii_case(&expected) {
            return Err(Error::invalid(format!(
                "{name} is not on the download path of its release"
            )));
        }
        self.fetch(&expected, max).await
    }

    async fn fetch(&self, url: &str, max: usize) -> Result<Vec<u8>> {
        let response = self
            .http
            .get(url)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json, */*")
            .send()
            .await
            .map_err(|e| Error::unavailable(format!("could not reach GitHub: {e}")))?;
        let status = response.status();
        if !status.is_success() {
            let limited = status == reqwest::StatusCode::TOO_MANY_REQUESTS
                || (status == reqwest::StatusCode::FORBIDDEN
                    && response
                        .headers()
                        .get("x-ratelimit-remaining")
                        .is_some_and(|value| value.as_bytes() == b"0"));
            return Err(if limited {
                Error::unavailable("GitHub is limiting requests for now. Try again later.")
            } else if status == reqwest::StatusCode::NOT_FOUND {
                Error::not_found("GitHub has no such thing")
            } else {
                Error::unavailable(format!("GitHub answered {status}"))
            });
        }
        let mut body = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk =
                chunk.map_err(|e| Error::unavailable(format!("the download broke off: {e}")))?;
            if body.len() + chunk.len() > max {
                return Err(Error::invalid(format!(
                    "the download is larger than the {max} bytes it may have"
                )));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }
}

/// `owner/name`, also when a whole GitHub address was pasted.
fn clean_repository(given: &str) -> Result<String> {
    let trimmed = given
        .trim()
        .trim_start_matches("https://github.com/")
        .trim_start_matches("github.com/")
        .trim_end_matches('/')
        .trim_end_matches(".git");
    let sound = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    match trimmed.split_once('/') {
        Some((owner, name)) if sound(owner) && sound(name) => Ok(trimmed.to_owned()),
        _ => Err(Error::invalid(
            "a plugin is named by its repository on GitHub, as `owner/name`",
        )),
    }
}

/// `v0.4.1` and `0.4.1` are both version 0.4.1.
fn parse_tag(tag: &str) -> Option<Version> {
    Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()
}

/// The name of the program of a native plugin for this machine.
fn program_name() -> Result<String> {
    let os = match std::env::consts::OS {
        "linux" => "linux",
        "macos" => "macos",
        "windows" => "windows",
        other => {
            return Err(Error::invalid(format!(
                "plugins that are programs are not built for {other}"
            )))
        }
    };
    let suffix = if os == "windows" { ".exe" } else { "" };
    Ok(format!("plugin-{}-{os}{suffix}", std::env::consts::ARCH))
}

/// Whether `SHA256SUMS` lists exactly these bytes under `name`.
fn vouched(sums: &str, name: &str, bytes: &[u8]) -> Result<()> {
    let expected = sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        // `sha256sum` writes `name`, or `*name` in binary mode.
        let file = parts.next()?.trim_start_matches('*');
        let well_formed = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
        (file == name && well_formed).then(|| hash.to_ascii_lowercase())
    });
    let Some(expected) = expected else {
        return Err(Error::invalid(format!("SHA256SUMS does not list {name}")));
    };
    let actual = format!("{:x}", Sha256::digest(bytes));
    if actual != expected {
        return Err(Error::invalid(format!(
            "{name} is not what SHA256SUMS says it is; nothing was installed"
        )));
    }
    Ok(())
}

/// The host of a module that is only being proven: it is handed nothing.
struct Nobody;

#[async_trait]
impl Host for Nobody {
    fn granted(&self, _: &str) -> bool {
        false
    }
    fn setting(&self, _: &str) -> Option<String> {
        None
    }
    fn secret(&self, _: &str) -> Option<String> {
        None
    }
    async fn access_token(&self) -> Result<String> {
        Err(nothing())
    }
    async fn state_get(&self, _: &str) -> Result<Option<Value>> {
        Ok(None)
    }
    async fn state_set(&self, _: &str, _: Value) -> Result<()> {
        Err(nothing())
    }
    async fn state_delete(&self, _: &str) -> Result<()> {
        Err(nothing())
    }
    async fn list(&self, _: &str) -> Result<Vec<FileInfo>> {
        Err(nothing())
    }
    async fn stat(&self, _: &str) -> Result<Option<FileInfo>> {
        Err(nothing())
    }
    async fn read(&self, _: &str, _: usize) -> Result<Vec<u8>> {
        Err(nothing())
    }
    async fn write(&self, _: &str, _: Vec<u8>) -> Result<()> {
        Err(nothing())
    }
    async fn remove(&self, _: &str) -> Result<()> {
        Err(nothing())
    }
    async fn source(&self, _: &str) -> Result<PathBuf> {
        Err(nothing())
    }
    async fn staging(&self) -> Result<PathBuf> {
        Err(nothing())
    }
    async fn store(&self, _: &str, _: &Path) -> Result<()> {
        Err(nothing())
    }
}

fn nothing() -> Error {
    Error::unavailable("the plugin is not in a workspace yet")
}

/// Loads a module in the sandbox, handed nothing, and asks it to describe itself. What it
/// describes has to be what its manifest announces.
pub async fn prove(
    runtime: &Runtime,
    manifest: &Manifest,
    module: &wasmtime::Module,
) -> Result<crate::protocol::Describe> {
    let calls = HostCalls::new(manifest, Arc::new(Nobody), Limits::default())?;
    let instance = Instance::new(runtime, module.clone(), calls);
    let described = instance
        .describe()
        .await
        .map_err(|e| Error::invalid(format!("version {} does not start: {e}", manifest.version)))?;
    let unannounced = if !described.tools.is_empty() && !manifest.provides.tools {
        Some("tools")
    } else if !described.views.is_empty() && !manifest.provides.views {
        Some("views")
    } else if described
        .processors
        .iter()
        .any(|extension| !manifest.provides.processors.contains(extension))
    {
        Some("file processors")
    } else {
        None
    };
    match unannounced {
        Some(what) => Err(Error::invalid(format!(
            "version {} has {what} its manifest does not announce",
            manifest.version
        ))),
        None => Ok(described),
    }
}
