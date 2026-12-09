//! Updates: the latest release of Otake on GitHub, how this program can replace
//! itself with it, and the replacement. The server API, `otake update` and the
//! native app all go through this module.
//!
//! Authenticity rests on HTTPS to GitHub and on the checksums in the release's
//! `SHA256SUMS`. There is no signing key.
//!
//! `OTAKE_UPDATE_URL` replaces the GitHub API base and the download host. It is
//! for testing only: a server with the same paths as GitHub's releases.

use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::Query;
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use otake_core::Error;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;

use crate::http::ApiError;
use crate::instance::UpdateSection;
use crate::state::{AppState, Caller, Mode};

const REPO: &str = "igun997/otake";
const GITHUB_API: &str = "https://api.github.com";
const GITHUB: &str = "https://github.com";
const SUMS: &str = "SHA256SUMS";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// How often a server that updates itself looks at the clock.
const AUTO_TICK: Duration = Duration::from_secs(5 * 60);
/// How long a restart waits for files that are on their way in.
const AUTO_WAIT: Duration = Duration::from_secs(60 * 60);
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;

/// How this installation gets a newer version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Install {
    /// This program replaces itself: an AppImage, or a program of the tarball in a writable folder.
    #[serde(rename = "self")]
    SelfReplace,
    /// It runs in the container image, which is updated by pulling a new image.
    Image,
    /// Anything else: a build from source, another platform, a read-only folder.
    Manual,
}

/// What the updater is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Idle,
    Checking,
    Downloading,
    /// A new version is installed; it runs after a restart.
    Ready,
    Failed,
}

/// What this program knows about updates. It is the answer of `GET /api/update`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    pub current: String,
    pub latest: Option<String>,
    pub available: bool,
    /// Unix milliseconds of the last answer from GitHub.
    pub checked: Option<i64>,
    pub notes_url: Option<String>,
    pub install: Install,
    pub state: State,
    /// While downloading: the percentage, when the size is known.
    pub progress: Option<u8>,
    /// Why the last check or install failed.
    pub message: Option<String>,
}

/// Unix milliseconds now.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Whether a check is due: none was ever made, or the last one is a day old.
pub fn check_due(last: Option<i64>, now: i64) -> bool {
    last.is_none_or(|at| now - at >= DAY_MS)
}

/// Whether a release asked for at `attempted` may not be asked for again yet:
/// GitHub is asked once an hour at most, unless a refresh is asked for.
fn asked_recently(attempted: Option<i64>, now: i64) -> bool {
    attempted.is_some_and(|at| now - at < HOUR_MS)
}

/// How this process can replace itself, decided once.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Plan {
    /// The AppImage this process runs from (`APPIMAGE`): replaced as a whole.
    AppImage(PathBuf),
    /// A program of the tarball, replaced by the same program of the new release.
    Binary { path: PathBuf, name: String },
    /// The container image: a new image replaces it.
    Image,
    /// Cannot replace itself; the reason in plain words.
    Manual(String),
}

impl Plan {
    /// The plan for a process: `supported` says the platform has release
    /// builds, `image` that it runs in the container image, `appimage` is
    /// `APPIMAGE`, `exe` is the program's path, and `writable` says whether a
    /// folder takes new files (replacing a program needs one).
    fn decide(
        supported: bool,
        image: bool,
        appimage: Option<PathBuf>,
        exe: Option<PathBuf>,
        writable: impl Fn(&Path) -> bool,
    ) -> Plan {
        if image {
            return Plan::Image;
        }
        if !supported {
            return Plan::Manual("only the Linux x86_64 release replaces itself".into());
        }
        if let Some(path) = appimage {
            return if path.parent().is_some_and(&writable) {
                Plan::AppImage(path)
            } else {
                Plan::Manual(format!("the folder of {} is read-only", path.display()))
            };
        }
        let Some(exe) = exe else {
            return Plan::Manual("the path of the program is not known".into());
        };
        // `target/<profile>/otake` is what cargo builds: never replaced by a release.
        let built = exe
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .is_some_and(|name| name == "target");
        if built {
            return Plan::Manual("this is a build from source".into());
        }
        let name = exe
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        if name != "otake" && name != "otake-desktop" {
            return Plan::Manual(format!("{name} is not one of the Otake release programs"));
        }
        if exe.parent().is_some_and(&writable) {
            Plan::Binary { path: exe, name }
        } else {
            Plan::Manual("the folder of the program is read-only".into())
        }
    }

    fn install(&self) -> Install {
        match self {
            Plan::AppImage(_) | Plan::Binary { .. } => Install::SelfReplace,
            Plan::Image => Install::Image,
            Plan::Manual(_) => Install::Manual,
        }
    }

    /// The file that is replaced, for the two kinds that replace themselves.
    fn path(&self) -> Option<&Path> {
        match self {
            Plan::AppImage(path) | Plan::Binary { path, .. } => Some(path),
            Plan::Image | Plan::Manual(_) => None,
        }
    }

    /// What to tell someone who asks to update a program that cannot do it.
    fn refusal(&self) -> String {
        match self {
            Plan::Image => format!(
                "This is the Otake container image, which does not replace itself. \
                 Pull the new image (docker pull ghcr.io/{REPO}:latest, or a version tag) \
                 and start a container from it."
            ),
            Plan::Manual(reason) => format!(
                "This copy of Otake cannot replace itself ({reason}). \
                 Get the new release from {GITHUB}/{REPO}/releases or build it from source."
            ),
            Plan::AppImage(_) | Plan::Binary { .. } => {
                "This copy of Otake can replace itself.".into()
            }
        }
    }
}

static PLAN: LazyLock<Plan> = LazyLock::new(|| {
    Plan::decide(
        cfg!(all(target_os = "linux", target_arch = "x86_64")),
        std::env::var("OTAKE_IMAGE").is_ok_and(|value| !value.is_empty() && value != "0"),
        std::env::var_os("APPIMAGE")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from),
        std::env::current_exe().ok(),
        folder_writable,
    )
});

fn plan() -> &'static Plan {
    &PLAN
}

/// Whether this process may create files in `folder`.
fn folder_writable(folder: &Path) -> bool {
    tempfile::Builder::new()
        .prefix(".otake-write-check")
        .tempfile_in(folder)
        .is_ok()
}

/// The release this process knows about and what it has done since.
#[derive(Debug, Default)]
struct Shared {
    release: Option<Release>,
    /// When GitHub was last asked, whether or not it answered.
    attempted: Option<i64>,
    /// When it last answered.
    checked: Option<i64>,
    checking: bool,
    installing: bool,
    progress: Option<u8>,
    /// A new version is installed here and runs after a restart.
    installed: bool,
    failure: Option<String>,
}

struct Updater {
    shared: Mutex<Shared>,
    status: watch::Sender<Status>,
    restart: watch::Sender<bool>,
    /// One request to GitHub at a time: a second caller waits and then uses its answer.
    turn: tokio::sync::Mutex<()>,
}

static UPDATER: LazyLock<Updater> = LazyLock::new(|| {
    let shared = Shared::default();
    Updater {
        status: watch::channel(status_of(&shared)).0,
        shared: Mutex::new(shared),
        restart: watch::channel(false).0,
        turn: tokio::sync::Mutex::new(()),
    }
});

fn lock() -> MutexGuard<'static, Shared> {
    UPDATER
        .shared
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Changes the shared state and tells the subscribers what it is now.
fn update<R>(change: impl FnOnce(&mut Shared) -> R) -> R {
    let mut shared = lock();
    let out = change(&mut shared);
    let status = status_of(&shared);
    drop(shared);
    UPDATER.status.send_replace(status);
    out
}

fn status_of(shared: &Shared) -> Status {
    let current = current();
    let latest = shared
        .release
        .as_ref()
        .map(|release| release.version.clone());
    let available = latest
        .as_ref()
        .is_some_and(|version| newer_than(version, &current));
    let state = if shared.installing {
        State::Downloading
    } else if shared.checking {
        State::Checking
    } else if shared.installed {
        State::Ready
    } else if shared.failure.is_some() {
        State::Failed
    } else {
        State::Idle
    };
    Status {
        current: current.to_string(),
        latest: latest.map(|version| version.to_string()),
        available,
        checked: shared.checked,
        notes_url: shared
            .release
            .as_ref()
            .and_then(|release| release.notes_url.clone()),
        install: plan().install(),
        state,
        progress: (state == State::Downloading)
            .then_some(shared.progress)
            .flatten(),
        message: (state == State::Failed)
            .then(|| shared.failure.clone())
            .flatten(),
    }
}

/// What this program knows now.
pub fn status() -> Status {
    status_of(&lock())
}

/// Every change of [`status`], as it happens.
pub fn subscribe() -> watch::Receiver<Status> {
    UPDATER.status.subscribe()
}

fn current() -> Version {
    Version::parse(VERSION).expect("the package version is a semantic version")
}

fn newer_than(candidate: &Version, current: &Version) -> bool {
    candidate > current
}

/// `v0.4.1` and `0.4.1` are both version 0.4.1.
fn parse_tag(tag: &str) -> Option<Version> {
    Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()
}

/// The GitHub API folder and the download host. `OTAKE_UPDATE_URL` replaces both.
fn override_base() -> Option<String> {
    std::env::var("OTAKE_UPDATE_URL")
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_owned())
        .filter(|value| !value.is_empty())
}

fn api_base() -> String {
    override_base().unwrap_or_else(|| GITHUB_API.to_owned())
}

fn download_base() -> String {
    override_base().unwrap_or_else(|| GITHUB.to_owned())
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!("otake/{VERSION} (+{GITHUB}/{REPO})"))
        .connect_timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| format!("cannot start the network: {e}"))
}

/// One release of Otake as GitHub lists it.
#[derive(Debug, Clone)]
struct Release {
    version: Version,
    tag: String,
    notes_url: Option<String>,
    /// Name and download address of each asset, as the release lists them.
    assets: Vec<(String, String)>,
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    html_url: Option<String>,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
}

fn release_from(api: ApiRelease) -> Result<Release, String> {
    let version = parse_tag(&api.tag_name).ok_or_else(|| {
        format!(
            "the latest release is tagged {}, which is not a version",
            api.tag_name
        )
    })?;
    Ok(Release {
        version,
        tag: api.tag_name,
        notes_url: api.html_url,
        assets: api
            .assets
            .into_iter()
            .map(|asset| (asset.name, asset.browser_download_url))
            .collect(),
    })
}

impl Release {
    /// The address of asset `name`, when the release lists it on its own download
    /// path under `base`. Any other address is refused: nothing is downloaded from it.
    fn asset_url(&self, base: &str, name: &str) -> Result<String, String> {
        let (_, listed) = self
            .assets
            .iter()
            .find(|(asset, _)| asset == name)
            .ok_or_else(|| format!("the release has no {name}"))?;
        let expected = format!("{base}/{REPO}/releases/download/{}/{name}", self.tag);
        if *listed != expected {
            return Err(format!(
                "{name} is not on the download path of its release; nothing was installed"
            ));
        }
        Ok(expected)
    }
}

/// The asset to download for `plan`, and the member of it that is the program.
fn asset_for(plan: &Plan, version: &Version) -> Result<(String, Option<String>), String> {
    match plan {
        Plan::AppImage(_) => Ok((format!("Otake-{version}-x86_64.AppImage"), None)),
        Plan::Binary { name, .. } => {
            let folder = format!("otake-{version}-x86_64-linux");
            Ok((format!("{folder}.tar.gz"), Some(format!("{folder}/{name}"))))
        }
        Plan::Image | Plan::Manual(_) => Err(plan.refusal()),
    }
}

/// Asks GitHub for the latest release, or uses the answer of the last hour.
/// Only one request runs at a time.
async fn latest(refresh: bool) -> Result<Release, String> {
    let _turn = UPDATER.turn.lock().await;
    let now = now_ms();
    let (cached, fresh) = {
        let shared = lock();
        (
            shared.release.clone(),
            !refresh && asked_recently(shared.attempted, now),
        )
    };
    if fresh {
        return cached.ok_or_else(|| {
            lock()
                .failure
                .clone()
                .unwrap_or_else(|| "GitHub has not answered yet. Try again later.".to_owned())
        });
    }
    update(|shared| {
        shared.checking = true;
        shared.attempted = Some(now);
    });
    let fetched = fetch_latest().await;
    update(|shared| {
        shared.checking = false;
        match &fetched {
            Ok(release) => {
                shared.release = Some(release.clone());
                shared.checked = Some(now_ms());
                shared.failure = None;
            }
            Err(message) => shared.failure = Some(message.clone()),
        }
    });
    fetched
}

async fn fetch_latest() -> Result<Release, String> {
    let url = format!("{}/repos/{REPO}/releases/latest", api_base());
    let response = github(&url).await?;
    let api: ApiRelease = response
        .json()
        .await
        .map_err(|e| format!("GitHub's answer is not a release: {e}"))?;
    release_from(api)
}

async fn github(url: &str) -> Result<reqwest::Response, String> {
    let response = client()?
        .get(url)
        .timeout(REQUEST_TIMEOUT)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|e| format!("Could not reach GitHub: {e}"))?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let limited = status == StatusCode::TOO_MANY_REQUESTS
        || (status == StatusCode::FORBIDDEN
            && response
                .headers()
                .get("x-ratelimit-remaining")
                .is_some_and(|value| value.as_bytes() == b"0"));
    Err(if limited {
        "GitHub is limiting requests for now. Try again later.".to_owned()
    } else if status == StatusCode::NOT_FOUND {
        "GitHub has no release of Otake yet.".to_owned()
    } else {
        format!("GitHub answered {status}.")
    })
}

async fn fetch(url: &str) -> Result<reqwest::Response, String> {
    let response = client()?
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Could not download Otake: {e}"))?;
    if response.status().is_success() {
        Ok(response)
    } else {
        Err(format!("The download answered {}.", response.status()))
    }
}

/// Looks for the latest release now (`refresh`) or as recently as an hour ago,
/// and says what this program knows afterwards.
pub async fn check(refresh: bool) -> Status {
    let _ = latest(refresh).await;
    status()
}

/// A download that is allowed to start: the release is newer, and nothing else
/// is installing. Dropping it ends the install.
pub struct Prepared {
    release: Release,
    _busy: Busy,
}

/// Marks an install as running; the mark goes when the value drops.
struct Busy;

impl Busy {
    fn begin() -> Result<Busy, Error> {
        update(|shared| {
            if shared.installing {
                return Err(Error::Conflict("An update is already running.".into()));
            }
            shared.installing = true;
            shared.progress = None;
            shared.failure = None;
            Ok(Busy)
        })
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        update(|shared| {
            shared.installing = false;
            shared.progress = None;
        });
    }
}

/// Checks that this program can be replaced by a newer release and that no
/// install is running. The release comes from the last hour's answer when there
/// is one.
pub async fn prepare() -> Result<Prepared, Error> {
    let plan = plan();
    if plan.path().is_none() {
        return Err(Error::Conflict(plan.refusal()));
    }
    if lock().installed {
        return Err(Error::Conflict(
            "The new version is installed already: restart Otake to run it.".into(),
        ));
    }
    let release = latest(false).await.map_err(Error::Unavailable)?;
    if !newer_than(&release.version, &current()) {
        return Err(Error::Conflict(format!(
            "Otake {} is the latest version.",
            current()
        )));
    }
    let busy = Busy::begin()?;
    Ok(Prepared {
        release,
        _busy: busy,
    })
}

/// Downloads the release, checks it and replaces this program with it. The
/// result is the version installed; it runs after a restart.
pub async fn run(prepared: Prepared) -> Result<String, String> {
    let Prepared { release, _busy } = prepared;
    let plan = plan();
    let outcome = match (asset_for(plan, &release.version), plan.path()) {
        (Ok((asset, member)), Some(target)) => {
            stage_and_place(&release, &asset, member.as_deref(), target).await
        }
        (Err(message), _) => Err(message),
        (Ok(_), None) => Err(plan.refusal()),
    };
    let version = release.version.to_string();
    match outcome {
        Ok(()) => {
            update(|shared| {
                shared.installed = true;
                shared.failure = None;
            });
            Ok(version)
        }
        Err(message) => {
            update(|shared| shared.failure = Some(message.clone()));
            Err(message)
        }
    }
}

/// Prepares and runs an install in one step.
pub async fn install() -> Result<String, String> {
    let prepared = prepare().await.map_err(|e| e.to_string())?;
    run(prepared).await
}

async fn stage_and_place(
    release: &Release,
    asset: &str,
    member: Option<&str>,
    target: &Path,
) -> Result<(), String> {
    let base = download_base();
    let sums_url = release.asset_url(&base, SUMS)?;
    let sums = fetch(&sums_url)
        .await?
        .text()
        .await
        .map_err(|e| format!("could not read {SUMS}: {e}"))?;
    let expected = expected_sum(&sums, asset)
        .ok_or_else(|| format!("{SUMS} has no checksum for {asset}; nothing was installed"))?;
    let url = release.asset_url(&base, asset)?;
    let folder = target
        .parent()
        .ok_or_else(|| format!("{} has no folder", target.display()))?;
    // The download lands next to the program, so that the replacement is one rename.
    let staged = stage_in(folder)?;
    let mut file = tokio::fs::File::from_std(
        staged
            .reopen()
            .map_err(|e| format!("cannot write in {}: {e}", folder.display()))?,
    );
    download_into(&url, &mut file).await?;
    drop(file);
    place(staged, &expected, asset, member, target)
}

fn stage_in(folder: &Path) -> Result<NamedTempFile, String> {
    tempfile::Builder::new()
        .prefix(".otake-update")
        .tempfile_in(folder)
        .map_err(|e| {
            format!(
                "cannot write in {}: {e}; nothing was installed",
                folder.display()
            )
        })
}

async fn download_into(url: &str, file: &mut tokio::fs::File) -> Result<(), String> {
    let mut response = fetch(url).await?;
    let total = response.content_length().filter(|total| *total > 0);
    let mut done: u64 = 0;
    let mut shown = None;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("the download was interrupted: {e}; nothing was installed"))?
    {
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("cannot write the download: {e}"))?;
        done += chunk.len() as u64;
        if let Some(total) = total {
            let percent = u8::try_from((done * 100 / total).min(100)).unwrap_or(100);
            if shown != Some(percent) {
                shown = Some(percent);
                update(|shared| shared.progress = Some(percent));
            }
        }
    }
    if total.is_some_and(|total| total != done) {
        return Err("the download was cut short; nothing was installed".into());
    }
    file.flush()
        .await
        .map_err(|e| format!("cannot write the download: {e}"))
}

/// The checksum that `SHA256SUMS` lists for `name`, in lower case.
fn expected_sum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        // `sha256sum` writes `name`, or `*name` in binary mode.
        let file = parts.next()?.trim_start_matches('*');
        let well_formed = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
        (file == name && well_formed).then(|| hash.to_ascii_lowercase())
    })
}

fn sha256_file(path: &Path) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut file = File::open(path)?;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Checks the download against `expected` and puts the program in place of
/// `target`. A download that fails the check is dropped with nothing changed.
fn place(
    staged: NamedTempFile,
    expected: &str,
    asset: &str,
    member: Option<&str>,
    target: &Path,
) -> Result<(), String> {
    let actual =
        sha256_file(staged.path()).map_err(|e| format!("cannot read the download: {e}"))?;
    if actual != expected {
        return Err(format!(
            "the checksum of {asset} does not match {SUMS}; nothing was installed"
        ));
    }
    let program = match member {
        None => staged,
        Some(member) => {
            let folder = target.parent().unwrap_or(Path::new("."));
            extract_member(staged.path(), member, folder)?
        }
    };
    fs::set_permissions(program.path(), fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("cannot make the new program executable: {e}"))?;
    program.persist(target).map_err(|e| {
        format!(
            "could not replace {}: {}; nothing was installed",
            target.display(),
            e.error
        )
    })?;
    Ok(())
}

/// The file `member` of a gzipped tarball, written next to the program.
fn extract_member(archive: &Path, member: &str, folder: &Path) -> Result<NamedTempFile, String> {
    let file = File::open(archive).map_err(|e| format!("cannot read the download: {e}"))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    let entries = tar
        .entries()
        .map_err(|e| format!("the download is not a tarball: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("the download is damaged: {e}"))?;
        let path = entry
            .path()
            .map_err(|e| format!("the download is damaged: {e}"))?;
        if path.as_ref() != Path::new(member) {
            continue;
        }
        if !entry.header().entry_type().is_file() {
            return Err(format!("{member} in the download is not a file"));
        }
        let mut out = stage_in(folder)?;
        io::copy(&mut entry, out.as_file_mut())
            .map_err(|e| format!("cannot unpack {member}: {e}"))?;
        return Ok(out);
    }
    Err(format!(
        "the download has no {member}; nothing was installed"
    ))
}

/// Asks the process to restart into the program on disk once the server has
/// closed its workspaces. Only for a program that can replace itself.
pub fn request_restart() -> Result<(), Error> {
    let plan = plan();
    if plan.path().is_none() {
        return Err(Error::Conflict(plan.refusal()));
    }
    UPDATER.restart.send_replace(true);
    Ok(())
}

/// Resolves once a restart was asked for. The answer to the request gets a
/// moment to leave before the caller stops serving.
pub async fn restart_requested() {
    let mut asked = UPDATER.restart.subscribe();
    if asked.wait_for(|asked| *asked).await.is_err() {
        std::future::pending::<()>().await;
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
}

fn restart_pending() -> bool {
    *UPDATER.restart.borrow()
}

/// Starts the program on disk again with this run's arguments, when a restart
/// was asked for. The process is replaced, so the caller must have closed what
/// it holds. Returns only when the program cannot be started.
pub fn relaunch_if_requested() -> Result<(), String> {
    if !restart_pending() {
        return Ok(());
    }
    let plan = plan();
    let Some(program) = plan.path() else {
        return Err(plan.refusal());
    };
    // The new program sets up its own AppImage mount; the one of this process must not leak into it.
    let error = std::process::Command::new(program)
        .args(std::env::args_os().skip(1))
        .env_remove("APPDIR")
        .exec();
    Err(format!("could not start {}: {error}", program.display()))
}

/// `otake update`: looks for a newer release and installs it. With
/// `check_only` it only reports.
pub async fn command(check_only: bool) -> Result<(), String> {
    let status = check(true).await;
    if status.state == State::Failed {
        return Err(status.message.unwrap_or_else(|| "the check failed".into()));
    }
    let current = status.current.clone();
    let Some(latest) = status.latest.clone().filter(|_| status.available) else {
        println!("Otake {current} is up to date.");
        return Ok(());
    };
    let replaceable = status.install == Install::SelfReplace;
    if check_only {
        println!("Otake {latest} is available; you have {current}.");
        if replaceable {
            println!("`otake update` installs it.");
        } else {
            println!("{}", plan().refusal());
        }
        return Ok(());
    }
    if !replaceable {
        return Err(plan().refusal());
    }
    let prepared = prepare().await.map_err(|e| e.to_string())?;
    println!("Downloading Otake {latest}.");
    let mut watching = subscribe();
    let progress = tokio::spawn(async move {
        let mut shown = None;
        while watching.changed().await.is_ok() {
            let status = watching.borrow_and_update().clone();
            if let (State::Downloading, Some(percent)) = (status.state, status.progress) {
                if shown.is_none_or(|last: u8| percent / 10 > last / 10) {
                    shown = Some(percent);
                    eprintln!("{percent}%");
                }
            }
        }
    });
    let installed = run(prepared).await;
    progress.abort();
    let version = installed?;
    let path = plan()
        .path()
        .map_or_else(String::new, |path| path.display().to_string());
    println!(
        "Installed Otake {version} at {path}. This run is still {current}: start Otake again to run {version}."
    );
    Ok(())
}

// ----- the server API ----------------------------------------------------

/// The update routes of the server API. Admins only.
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/update", get(get_status).post(post_install))
        .route("/api/update/restart", post(post_restart))
        .route("/api/update/auto", put(put_auto))
}

fn admin(caller: Caller) -> Result<(), ApiError> {
    if caller.admin() {
        Ok(())
    } else {
        Err(ApiError::forbidden("this needs an admin token"))
    }
}

#[derive(Deserialize)]
struct Refresh {
    #[serde(default)]
    refresh: bool,
}

/// Whether this server updates itself, as the API says it. `zone` is the server's offset from
/// UTC (`+07:00`), which the hour is counted in.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Auto {
    pub enabled: bool,
    pub hour: u8,
    pub zone: String,
}

/// The answer of the update routes: the status, and on a server that can replace itself
/// whether it does so on its own. `auto` is null everywhere else.
#[derive(Serialize)]
struct Answer {
    #[serde(flatten)]
    status: Status,
    auto: Option<Auto>,
}

/// Only a server that replaces its own program updates itself: the app on a desktop has its
/// own switch, and an image or a build from source is updated by hand.
fn automatic(state: &AppState) -> Option<Auto> {
    if state.mode != Mode::Server || plan().install() != Install::SelfReplace {
        return None;
    }
    let settings = state.instance().file().update;
    Some(Auto {
        enabled: settings.automatic,
        hour: settings.hour,
        zone: chrono::Local::now().format("%:z").to_string(),
    })
}

fn answer(state: &AppState, status: Status) -> Json<Answer> {
    Json(Answer {
        status,
        auto: automatic(state),
    })
}

async fn get_status(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<Refresh>,
) -> Result<Json<Answer>, ApiError> {
    admin(caller)?;
    Ok(answer(&state, check(query.refresh).await))
}

async fn post_install(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
) -> Result<(StatusCode, Json<Answer>), ApiError> {
    admin(caller)?;
    let prepared = prepare().await?;
    tokio::spawn(async move {
        if let Err(message) = run(prepared).await {
            tracing::warn!("the update failed: {message}");
        }
    });
    Ok((StatusCode::ACCEPTED, answer(&state, status())))
}

async fn post_restart(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
) -> Result<(StatusCode, Json<Answer>), ApiError> {
    admin(caller)?;
    request_restart()?;
    Ok((StatusCode::ACCEPTED, answer(&state, status())))
}

#[derive(Deserialize)]
struct AutoBody {
    enabled: bool,
    hour: u8,
}

/// `PUT /api/update/auto`: whether this server updates itself, and at which hour.
async fn put_auto(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    Json(body): Json<AutoBody>,
) -> Result<Json<Answer>, ApiError> {
    admin(caller)?;
    if automatic(&state).is_none() {
        return Err(Error::Conflict(match state.mode {
            Mode::Server => plan().refusal(),
            Mode::Desktop => "the app on your own machine has its own switch for this".into(),
        })
        .into());
    }
    if body.hour > 23 {
        return Err(ApiError::invalid("the hour is a number from 0 to 23"));
    }
    {
        let mut instance = state.instance();
        instance.file_mut().update = UpdateSection {
            automatic: body.enabled,
            hour: body.hour,
        };
        instance.save()?;
    }
    Ok(answer(&state, status()))
}

/// Whether the daily look is due: it is the chosen hour, and today had none yet.
fn auto_due(
    hour_now: u32,
    hour_set: u8,
    today: chrono::NaiveDate,
    done: Option<chrono::NaiveDate>,
) -> bool {
    hour_now == u32::from(hour_set) && done != Some(today)
}

/// One look of a server that updates itself. `Ok(true)`: a new version is in place and waits
/// for the restart. `Ok(false)`: this is the latest. An error is tried again at the next tick.
async fn auto_install() -> Result<bool, String> {
    if status().state == State::Ready {
        return Ok(true);
    }
    latest(true).await?;
    if !status().available {
        return Ok(false);
    }
    let version = install().await?;
    tracing::info!("Otake {version} is installed");
    Ok(true)
}

/// On a server whose admin turned it on: once a day, at the chosen hour, look for a new
/// release, install it and restart into it. A restart waits while files are on their way in,
/// for an hour at most. Runs for as long as the server does.
pub async fn auto(state: Arc<AppState>) {
    use chrono::Timelike as _;
    let mut done = None;
    loop {
        tokio::time::sleep(AUTO_TICK).await;
        let Some(settings) = automatic(&state).filter(|auto| auto.enabled) else {
            continue;
        };
        let now = chrono::Local::now();
        if !auto_due(now.hour(), settings.hour, now.date_naive(), done) {
            continue;
        }
        match auto_install().await {
            Ok(false) => done = Some(now.date_naive()),
            Ok(true) => {
                let waited = tokio::time::Instant::now();
                while state.uploads.busy(now_ms()) && waited.elapsed() < AUTO_WAIT {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                }
                println!("Otake updates itself: restarting into the new version.");
                match request_restart() {
                    // The serve loop ends and starts the new program; nothing is left to do here.
                    Ok(()) => return,
                    Err(e) => {
                        tracing::warn!("the restart after the update failed: {e}");
                        done = Some(now.date_naive());
                    }
                }
            }
            Err(message) => tracing::warn!("the automatic update failed: {message}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn version(text: &str) -> Version {
        parse_tag(text).expect("a version")
    }

    #[test]
    fn a_server_looks_once_a_day_at_its_hour() {
        let day = |d| chrono::NaiveDate::from_ymd_opt(2026, 12, d).expect("a date");
        // Not before the hour, not after it.
        assert!(!auto_due(2, 3, day(8), None));
        assert!(!auto_due(4, 3, day(8), None));
        // At the hour, until the look of that day is done.
        assert!(auto_due(3, 3, day(8), None));
        assert!(!auto_due(3, 3, day(8), Some(day(8))));
        // And again the next day.
        assert!(auto_due(3, 3, day(9), Some(day(8))));
        assert!(auto_due(0, 0, day(9), Some(day(8))));
    }

    #[test]
    fn the_ways_to_install_are_named_as_the_front_ends_read_them() {
        let named = |install: Install| serde_json::to_value(install).expect("a value");
        assert_eq!(named(Install::SelfReplace), "self");
        assert_eq!(named(Install::Image), "image");
        assert_eq!(named(Install::Manual), "manual");
    }

    fn release(tag: &str, assets: &[(&str, &str)]) -> Release {
        Release {
            version: version(tag),
            tag: tag.to_owned(),
            notes_url: None,
            assets: assets
                .iter()
                .map(|(name, url)| ((*name).to_owned(), (*url).to_owned()))
                .collect(),
        }
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    #[test]
    fn only_a_newer_release_is_offered() {
        let current = version("0.4.0");
        assert!(newer_than(&version("v0.4.1"), &current));
        assert!(newer_than(&version("v0.5.0-rc.1"), &current));
        assert!(
            !newer_than(&version("v0.4.0"), &current),
            "the same version is not newer"
        );
        assert!(
            !newer_than(&version("v0.3.9"), &current),
            "a downgrade is refused"
        );
        assert!(
            !newer_than(&version("v0.4.0-rc.1"), &current),
            "a pre-release of the current version is older than it"
        );
        assert!(newer_than(&version("v0.4.1-rc.1"), &version("v0.4.0")));
        assert!(
            parse_tag("release-1").is_none(),
            "a tag that is not a version"
        );
    }

    #[test]
    fn a_checked_release_is_not_asked_for_again_within_an_hour() {
        let now = 10 * HOUR_MS;
        assert!(asked_recently(Some(now - HOUR_MS + 1), now));
        assert!(!asked_recently(Some(now - HOUR_MS), now));
        assert!(!asked_recently(None, now));
        assert!(check_due(None, now));
        assert!(!check_due(Some(now - DAY_MS + 1), now));
        assert!(check_due(Some(now - DAY_MS), now));
    }

    #[test]
    fn the_install_is_chosen_from_where_the_program_runs() {
        let yes = |_: &Path| true;
        let no = |_: &Path| false;
        let exe = |path: &str| Some(PathBuf::from(path));
        let appimage = Some(PathBuf::from("/home/u/.local/bin/otake"));

        assert_eq!(
            Plan::decide(
                true,
                true,
                appimage.clone(),
                exe("/usr/local/bin/otake"),
                yes
            ),
            Plan::Image,
            "the container image wins over everything"
        );
        assert_eq!(
            Plan::decide(
                true,
                false,
                appimage.clone(),
                exe("/tmp/mount/usr/bin/otake-desktop"),
                yes
            ),
            Plan::AppImage(PathBuf::from("/home/u/.local/bin/otake"))
        );
        assert!(matches!(
            Plan::decide(true, false, appimage, exe("/tmp/mount/usr/bin/otake"), no),
            Plan::Manual(_)
        ));
        assert_eq!(
            Plan::decide(true, false, None, exe("/home/u/.local/bin/otake"), yes),
            Plan::Binary {
                path: PathBuf::from("/home/u/.local/bin/otake"),
                name: "otake".into()
            }
        );
        assert!(matches!(
            Plan::decide(
                true,
                false,
                None,
                exe("/home/u/src/otake/target/release/otake"),
                yes
            ),
            Plan::Manual(_)
        ));
        assert!(matches!(
            Plan::decide(true, false, None, exe("/home/u/bin/foo"), yes),
            Plan::Manual(_)
        ));
        assert!(matches!(
            Plan::decide(false, false, None, exe("/home/u/.local/bin/otake"), yes),
            Plan::Manual(_)
        ));
        assert!(matches!(
            Plan::decide(true, false, None, exe("/opt/otake/otake"), no),
            Plan::Manual(_)
        ));
    }

    #[test]
    fn an_asset_outside_its_release_is_refused() {
        let base = "https://github.com";
        let good = format!("{base}/igun997/otake/releases/download/v0.4.1/SHA256SUMS");
        let listed = [("SHA256SUMS", good.as_str())];
        assert_eq!(
            release("v0.4.1", &listed).asset_url(base, "SHA256SUMS"),
            Ok(good.clone())
        );

        let elsewhere = release(
            "v0.4.1",
            &[("SHA256SUMS", "https://evil.example/SHA256SUMS")],
        );
        assert!(elsewhere.asset_url(base, "SHA256SUMS").is_err());

        let other_tag = release(
            "v0.4.1",
            &[(
                "SHA256SUMS",
                "https://github.com/igun997/otake/releases/download/v0.4.0/SHA256SUMS",
            )],
        );
        assert!(other_tag.asset_url(base, "SHA256SUMS").is_err());

        assert!(release("v0.4.1", &[])
            .asset_url(base, "SHA256SUMS")
            .is_err());
    }

    #[test]
    fn the_checksum_is_read_from_the_line_of_its_file() {
        let hash = "a".repeat(64);
        let sums = format!(
            "{hash}  Otake-0.4.1-x86_64.AppImage.zsync\n{} *Otake-0.4.1-x86_64.AppImage\n",
            "b".repeat(64)
        );
        assert_eq!(
            expected_sum(&sums, "Otake-0.4.1-x86_64.AppImage"),
            Some("b".repeat(64))
        );
        assert_eq!(expected_sum(&sums, "Otake-0.4.1.AppImage"), None);
        assert_eq!(
            expected_sum(
                "short  Otake-0.4.1-x86_64.AppImage",
                "Otake-0.4.1-x86_64.AppImage"
            ),
            None
        );
    }

    #[test]
    fn a_checksum_mismatch_leaves_the_program_untouched() {
        let folder = tempfile::tempdir().expect("a folder");
        let target = folder.path().join("otake");
        fs::write(&target, b"the installed program").expect("the program");

        let mut staged = stage_in(folder.path()).expect("a staged file");
        staged.write_all(b"the download").expect("the download");
        let expected = sha256_hex(b"what the release says it is");

        assert!(place(staged, &expected, "otake.AppImage", None, &target).is_err());
        assert_eq!(
            fs::read(&target).expect("the program"),
            b"the installed program"
        );
        assert_eq!(
            fs::read_dir(folder.path()).expect("the folder").count(),
            1,
            "no stray download is left next to the program"
        );
    }

    #[test]
    fn a_verified_program_replaces_the_target_and_is_executable() {
        let folder = tempfile::tempdir().expect("a folder");
        let target = folder.path().join("otake");
        fs::write(&target, b"old").expect("the program");

        let mut staged = stage_in(folder.path()).expect("a staged file");
        staged.write_all(b"new program").expect("the download");
        let expected = sha256_hex(b"new program");

        place(staged, &expected, "Otake.AppImage", None, &target).expect("the install");
        assert_eq!(fs::read(&target).expect("the program"), b"new program");
        let mode = fs::metadata(&target)
            .expect("the program")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    #[test]
    fn the_program_is_taken_out_of_the_tarball() {
        let folder = tempfile::tempdir().expect("a folder");
        let member = "otake-0.4.1-x86_64-linux/otake";

        let mut archive_bytes = Vec::new();
        {
            let encoder =
                flate2::write::GzEncoder::new(&mut archive_bytes, flate2::Compression::fast());
            let mut builder = tar::Builder::new(encoder);
            for (path, body) in [
                ("otake-0.4.1-x86_64-linux/README.md", &b"readme"[..]),
                (member, &b"the new program"[..]),
            ] {
                let mut header = tar::Header::new_gnu();
                header.set_size(body.len() as u64);
                header.set_mode(0o755);
                header.set_cksum();
                builder
                    .append_data(&mut header, path, body)
                    .expect("an entry");
            }
            builder
                .into_inner()
                .expect("the tarball")
                .finish()
                .expect("gzip");
        }
        let target = folder.path().join("otake");
        fs::write(&target, b"old").expect("the program");
        let mut staged = stage_in(folder.path()).expect("a staged file");
        staged.write_all(&archive_bytes).expect("the tarball");
        let expected = sha256_hex(&archive_bytes);

        place(
            staged,
            &expected,
            "otake-0.4.1-x86_64-linux.tar.gz",
            Some(member),
            &target,
        )
        .expect("the install");
        assert_eq!(fs::read(&target).expect("the program"), b"the new program");

        let mut staged = stage_in(folder.path()).expect("a staged file");
        staged.write_all(&archive_bytes).expect("the tarball");
        let missing = place(
            staged,
            &expected,
            "otake-0.4.1-x86_64-linux.tar.gz",
            Some("otake-0.4.1-x86_64-linux/otake-desktop"),
            &target,
        );
        assert!(
            missing.is_err(),
            "a member the archive does not have is refused"
        );
        assert_eq!(fs::read(&target).expect("the program"), b"the new program");
    }
}
