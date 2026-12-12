//! The program behind the agent's browser: finding it, downloading it, and starting one for
//! a run.
//!
//! Otake's own choice is Obscura, a headless browser written in Rust that needs no Chrome. It
//! is downloaded into Otake's data folder, as uteke is. An admin can name an installed Chrome
//! or Chromium instead, for a site Obscura does not show right. Both speak the Chrome
//! DevTools Protocol, so everything above this file is the same for the two.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use otake_core::{Error, Result};
use serde::{Deserialize, Serialize};

/// The Obscura release `install` downloads.
pub const PINNED_VERSION: &str = "0.2.9";
const RELEASES: &str = "https://github.com/h4ckf0r0day/obscura/releases/download";
const OBSCURA: &str = if cfg!(windows) {
    "obscura.exe"
} else {
    "obscura"
};
/// How long a browser may take to start answering.
const START_TIMEOUT: Duration = Duration::from_secs(30);

/// `[browser]` of the installation's configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserSection {
    /// `obscura` (also when empty) or `chrome`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub engine: String,
    /// The program to run instead of the one Otake finds.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// Lets pages of this machine and of the local network be opened: for a company's own
    /// systems. Off, the agent reaches public sites only.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub private_network: bool,
}

impl BrowserSection {
    pub fn chrome(&self) -> bool {
        self.engine.eq_ignore_ascii_case("chrome")
    }

    pub fn is_default(&self) -> bool {
        *self == BrowserSection::default()
    }
}

/// What was found of the browser.
#[derive(Debug, Clone, Serialize)]
pub struct Probe {
    /// `obscura` or `chrome`.
    pub engine: &'static str,
    pub path: Option<String>,
    pub version: Option<String>,
    /// Downloaded by Otake.
    pub own: bool,
    /// Otake can download it for this OS and CPU.
    pub installable: bool,
}

/// The release archive for this platform, when Obscura publishes one Otake can unpack.
fn release_asset() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "obscura-x86_64-linux.tar.gz",
        ("linux", "aarch64") => "obscura-aarch64-linux.tar.gz",
        ("macos", "aarch64") => "obscura-aarch64-macos.tar.gz",
        ("macos", "x86_64") => "obscura-x86_64-macos.tar.gz",
        _ => return None,
    })
}

/// Where Otake keeps the Obscura it downloaded.
fn install_dir() -> Option<PathBuf> {
    Some(
        dirs::data_dir()?
            .join("otake")
            .join("obscura")
            .join(format!("v{PINNED_VERSION}")),
    )
}

fn on_path(names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

/// An installed Chrome or Chromium, where they usually are.
fn find_chrome() -> Option<PathBuf> {
    let known: &[&str] = if cfg!(target_os = "macos") {
        &[
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ]
    } else if cfg!(windows) {
        &[
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        ]
    } else {
        &[]
    };
    known
        .iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
        .or_else(|| {
            on_path(&[
                "google-chrome",
                "google-chrome-stable",
                "chromium",
                "chromium-browser",
                "chrome",
            ])
        })
}

async fn version_of(binary: &Path) -> Option<String> {
    let run = tokio::process::Command::new(binary)
        .arg("--version")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(Duration::from_secs(10), run)
        .await
        .ok()?
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    // "obscura 0.2.9", "Google Chrome 143.0.7499.40": the first word that starts with a digit.
    text.split_whitespace()
        .find(|word| word.starts_with(|c: char| c.is_ascii_digit()))
        .map(str::to_owned)
}

/// Looks for the browser the configuration asks for.
pub async fn probe(config: &BrowserSection) -> Probe {
    let chrome = config.chrome();
    let own = install_dir().map(|dir| dir.join(OBSCURA));
    let configured = Some(config.path.trim())
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let path = match (configured, chrome) {
        (Some(path), _) => Some(path),
        (None, true) => find_chrome(),
        (None, false) => own
            .clone()
            .filter(|path| path.is_file())
            .or_else(|| on_path(&[OBSCURA])),
    }
    .filter(|path| path.is_file());
    let version = match &path {
        Some(path) => version_of(path).await,
        None => None,
    };
    Probe {
        engine: if chrome { "chrome" } else { "obscura" },
        own: path.is_some() && path == own,
        path: path.map(|path| path.to_string_lossy().into_owned()),
        version,
        installable: !chrome && release_asset().is_some() && install_dir().is_some(),
    }
}

async fn download(http: &reqwest::Client, url: &str) -> Result<Vec<u8>> {
    let failed = |e: reqwest::Error| Error::Unavailable(format!("download failed: {e}"));
    let response = http
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(failed)?;
    Ok(response.bytes().await.map_err(failed)?.to_vec())
}

/// Downloads the pinned Obscura release, checks it against the release's checksums, and
/// unpacks it into Otake's data folder.
pub async fn install() -> Result<()> {
    let asset = release_asset().ok_or_else(|| {
        Error::Invalid("Obscura publishes no release Otake can install on this platform".into())
    })?;
    let target =
        install_dir().ok_or_else(|| Error::Internal("no data directory for this user".into()))?;
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(900))
        .build()
        .map_err(|e| Error::Internal(e.to_string()))?;

    let base = format!("{RELEASES}/v{PINNED_VERSION}");
    let checksums = download(&http, &format!("{base}/SHA256SUMS")).await?;
    let checksums = String::from_utf8_lossy(&checksums).into_owned();
    let expected = checksums
        .lines()
        .find_map(|line| {
            let (hash, name) = line.split_once(char::is_whitespace)?;
            (name.trim().trim_start_matches('*') == asset).then(|| hash.trim().to_ascii_lowercase())
        })
        .ok_or_else(|| Error::Unavailable(format!("the release has no checksum for {asset}")))?;
    let archive = download(&http, &format!("{base}/{asset}")).await?;
    let actual = otake_core::sha256_hex(&archive);
    if actual != expected {
        return Err(Error::Unavailable(format!(
            "checksum mismatch for {asset}: expected {expected}, got {actual}"
        )));
    }

    tokio::task::spawn_blocking(move || -> Result<()> {
        let staging = target.with_file_name(format!("v{PINNED_VERSION}.partial"));
        if staging.exists() {
            std::fs::remove_dir_all(&staging)?;
        }
        std::fs::create_dir_all(&staging)?;
        tar::Archive::new(flate2::read::GzDecoder::new(archive.as_slice())).unpack(&staging)?;
        if !staging.join(OBSCURA).is_file() {
            return Err(Error::Internal(format!(
                "{asset} does not contain {OBSCURA}"
            )));
        }
        if target.exists() {
            std::fs::remove_dir_all(&target)?;
        }
        std::fs::rename(&staging, &target)?;
        Ok(())
    })
    .await
    .map_err(|e| Error::Internal(e.to_string()))?
}

/// A browser started for one run. It stops when this is dropped.
pub struct Running {
    /// Kept for its drop, which stops the browser.
    _child: tokio::process::Child,
    /// Chrome's profile for this run: gone with it.
    _profile: Option<tempfile::TempDir>,
    /// Where it answers the DevTools Protocol.
    pub socket: String,
}

/// A port nothing listens on right now.
fn free_port() -> Result<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    Ok(listener.local_addr()?.port())
}

/// Starts the browser the configuration asks for and waits until it answers.
pub async fn start(config: &BrowserSection) -> Result<Running> {
    let found = probe(config).await;
    let Some(path) = found.path else {
        return Err(Error::Unavailable(if config.chrome() {
            "no Chrome or Chromium was found on this machine: install one, name its path in Settings, Requirements, or switch back to Obscura".into()
        } else {
            "the agent's browser is not installed: install it in Settings, Requirements".into()
        }));
    };
    let port = free_port()?;
    let mut command = tokio::process::Command::new(&path);
    let mut profile = None;
    if config.chrome() {
        let dir = tempfile::Builder::new().prefix("otake-chrome-").tempdir()?;
        command
            .arg("--headless=new")
            .arg(format!("--remote-debugging-port={port}"))
            .arg(format!("--user-data-dir={}", dir.path().display()))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-gpu",
                "--disable-extensions",
                "--disable-background-networking",
                "--window-size=1280,900",
                "about:blank",
            ]);
        profile = Some(dir);
    } else {
        command.args(["serve", "--host", "127.0.0.1", "--port", &port.to_string()]);
        if config.private_network {
            command.arg("--allow-private-network");
        }
    }
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| Error::Unavailable(format!("{path} did not start: {e}")))?;

    // Both say where their socket is at /json/version, once they are up.
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()
        .map_err(|e| Error::Internal(e.to_string()))?;
    let started = std::time::Instant::now();
    loop {
        let answer = http
            .get(format!("http://127.0.0.1:{port}/json/version"))
            .send()
            .await;
        if let Ok(response) = answer {
            if let Ok(version) = response.json::<serde_json::Value>().await {
                if let Some(socket) = version["webSocketDebuggerUrl"].as_str() {
                    return Ok(Running {
                        _child: child,
                        _profile: profile,
                        socket: socket.to_owned(),
                    });
                }
            }
        }
        if started.elapsed() > START_TIMEOUT {
            return Err(Error::Unavailable(format!(
                "{path} did not answer within {} seconds of starting",
                START_TIMEOUT.as_secs()
            )));
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}
