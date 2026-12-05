//! Finding a usable `uteke-serve`, and downloading the pinned release when
//! there is none.

use std::path::{Path, PathBuf};
use std::time::Duration;

use otake_core::{Error, Result};
use serde::Serialize;

/// Oldest uteke whose document API has everything the adapter calls
/// (`/doc/similar` arrived in 0.24.0).
pub const MIN_VERSION: Version = Version(0, 24, 0);
/// The release `install` downloads.
pub const PINNED_VERSION: &str = "0.24.2";

const RELEASES: &str = "https://github.com/codecoradev/uteke/releases/download";
const SERVER: &str = if cfg!(windows) {
    "uteke-serve.exe"
} else {
    "uteke-serve"
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// The first `a.b.c` in `text` (`uteke-serve 0.24.2`, `0.24.2-rc1`).
    pub fn parse(text: &str) -> Option<Version> {
        text.split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .find_map(|token| {
                let mut parts = token.split('.').map(str::parse::<u32>);
                match (parts.next()?, parts.next()?, parts.next()?) {
                    (Ok(a), Ok(b), Ok(c)) => Some(Version(a, b, c)),
                    _ => None,
                }
            })
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct UtekeProbe {
    pub found: bool,
    pub path: Option<String>,
    pub version: Option<String>,
    /// Found and not older than `min_version`.
    pub ok: bool,
    pub min_version: String,
    /// `settings`, `otake` (downloaded by Otake) or `path`.
    pub source: Option<&'static str>,
    /// A release exists for this OS and CPU.
    pub installable: bool,
    pub pinned_version: &'static str,
}

/// The release archive for this platform, when uteke publishes one that
/// Otake can unpack.
fn release_asset() -> Option<String> {
    let triple = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        _ => return None,
    };
    Some(format!("uteke-{triple}-v{PINNED_VERSION}.tar.gz"))
}

/// Where Otake keeps the uteke it downloaded.
fn install_dir() -> Option<PathBuf> {
    Some(
        dirs::data_dir()?
            .join("otake")
            .join("uteke")
            .join(format!("v{PINNED_VERSION}")),
    )
}

fn on_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(SERVER))
        .find(|candidate| candidate.is_file())
}

async fn version_of(binary: &Path) -> Option<Version> {
    let run = tokio::process::Command::new(binary)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(Duration::from_secs(10), run)
        .await
        .ok()?
        .ok()?;
    // Older releases print it on stderr.
    Version::parse(&String::from_utf8_lossy(&output.stdout))
        .or_else(|| Version::parse(&String::from_utf8_lossy(&output.stderr)))
}

/// Look for `uteke-serve`: the configured path when one is set, else the
/// copy Otake downloaded, else the one on `PATH`. A usable one wins over an
/// outdated one.
pub async fn probe(configured: &str) -> UtekeProbe {
    let mut candidates: Vec<(PathBuf, &'static str)> = Vec::new();
    if configured.trim().is_empty() {
        if let Some(dir) = install_dir() {
            candidates.push((dir.join(SERVER), "otake"));
        }
        if let Some(path) = on_path() {
            candidates.push((path, "path"));
        }
    } else {
        candidates.push((PathBuf::from(configured.trim()), "settings"));
    }

    let mut best: Option<(PathBuf, &'static str, Option<Version>)> = None;
    for (path, source) in candidates {
        if !path.is_file() {
            continue;
        }
        let version = version_of(&path).await;
        let usable = version.is_some_and(|v| v >= MIN_VERSION);
        if usable || best.is_none() {
            best = Some((path, source, version));
        }
        if usable {
            break;
        }
    }

    let installable = release_asset().is_some() && install_dir().is_some();
    let (path, source, version) = match best {
        Some((path, source, version)) => (Some(path), Some(source), version),
        None => (None, None, None),
    };
    UtekeProbe {
        found: path.is_some(),
        ok: version.is_some_and(|v| v >= MIN_VERSION),
        path: path.map(|p| p.to_string_lossy().into_owned()),
        version: version.map(|v| v.to_string()),
        min_version: MIN_VERSION.to_string(),
        source,
        installable,
        pinned_version: PINNED_VERSION,
    }
}

async fn download(http: &reqwest::Client, url: &str) -> Result<Vec<u8>> {
    let response = http
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| Error::unavailable(format!("download failed: {e}")))?;
    let bytes = response
        .bytes()
        .await
        .map_err(|e| Error::unavailable(format!("download failed: {e}")))?;
    Ok(bytes.to_vec())
}

/// Download the pinned uteke release, verify it against the release's
/// checksum file, and unpack it into Otake's data directory.
pub async fn install() -> Result<UtekeProbe> {
    let asset = release_asset().ok_or_else(|| {
        Error::invalid("uteke publishes no release Otake can install on this platform")
    })?;
    let target = install_dir().ok_or_else(|| Error::internal("no data directory for this user"))?;
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| Error::internal(e.to_string()))?;

    let base = format!("{RELEASES}/v{PINNED_VERSION}");
    let checksums = download(&http, &format!("{base}/checksums-sha256.txt")).await?;
    let checksums = String::from_utf8_lossy(&checksums).into_owned();
    let expected = checksums
        .lines()
        .find_map(|line| {
            let (hash, name) = line.split_once(char::is_whitespace)?;
            (name.trim().trim_start_matches('*') == asset).then(|| hash.trim().to_ascii_lowercase())
        })
        .ok_or_else(|| Error::unavailable(format!("the release has no checksum for {asset}")))?;

    let archive = download(&http, &format!("{base}/{asset}")).await?;
    let actual = otake_core::sha256_hex(&archive);
    if actual != expected {
        return Err(Error::unavailable(format!(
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
        if !staging.join(SERVER).is_file() {
            return Err(Error::internal(format!(
                "{asset} does not contain {SERVER}"
            )));
        }
        if target.exists() {
            std::fs::remove_dir_all(&target)?;
        }
        std::fs::rename(&staging, &target)?;
        Ok(())
    })
    .await
    .map_err(|e| Error::internal(e.to_string()))??;

    Ok(probe("").await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parse_and_order() {
        assert_eq!(
            Version::parse("uteke-serve 0.24.2\n"),
            Some(Version(0, 24, 2))
        );
        assert_eq!(Version::parse("uteke 0.9.0"), Some(Version(0, 9, 0)));
        assert_eq!(Version::parse("v1.2.3-rc1"), Some(Version(1, 2, 3)));
        assert_eq!(Version::parse("no version"), None);
        assert!(Version(0, 9, 0) < MIN_VERSION && Version(0, 24, 2) >= MIN_VERSION);
    }
}
