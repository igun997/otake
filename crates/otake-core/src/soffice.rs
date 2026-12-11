//! LibreOffice, which draws Word and PowerPoint files as the pages they print as.
//!
//! One that is already on the machine is used. Where there is none Otake brings its own:
//! the build The Document Foundation publishes for the platform, unpacked into Otake's data
//! folder with the rights of the user Otake runs as, and nothing put anywhere else.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use tokio::process::Command;

use crate::session::lock;
use crate::{media, whisper, Error, Result};

/// The LibreOffice Otake installs.
pub const PINNED_VERSION: &str = "26.2.7.3";
/// The mirrors near whoever asks. They hold a release for as long as it is current, under
/// its number without the build (`26.2.7`): the same files, with the same checksums.
const MIRRORS: &str = "https://download.documentfoundation.org/libreoffice/stable";
/// Where every release stays for good: one server, and slow from far away.
const ARCHIVE: &str = "https://downloadarchive.documentfoundation.org/libreoffice/old";
/// Names the LibreOffice to use, before any that is found.
const OVERRIDE: &str = "OTAKE_SOFFICE";
/// How long one file may take. A deck of a few hundred slides needs minutes.
const DEADLINE: Duration = Duration::from_secs(300);
const STARTS_WITHIN: Duration = Duration::from_secs(120);

/// One LibreOffice at a time: it is heavy, and two cannot share a profile.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static INSTALL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// What a running install is doing, for whoever asks meanwhile.
static PROGRESS: Mutex<Option<String>> = Mutex::new(None);
/// What the LibreOffice at a path said its version is, or why it does not start.
static STARTED: Mutex<Option<(PathBuf, std::result::Result<String, String>)>> = Mutex::new(None);
static NAMED: Mutex<Option<PathBuf>> = Mutex::new(None);

/// How a release comes packed.
enum Form {
    /// A `.tar.gz` of Debian packages. Their files are taken out as they are; nothing is
    /// installed into the system.
    Packages,
    /// A disk image that holds the application.
    DiskImage,
}

struct Package {
    file: String,
    sha256: &'static str,
    form: Form,
}

/// The release for this platform, with the checksum its makers published.
fn package() -> Option<Package> {
    let version = PINNED_VERSION;
    let (file, sha256, form) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => (
            format!("deb/x86_64/LibreOffice_{version}_Linux_x86-64_deb.tar.gz"),
            "8cd04a88396a9230264ff784ec89cc090cbfd0960c192483ba2b80fa53939416",
            Form::Packages,
        ),
        ("linux", "aarch64") => (
            format!("deb/aarch64/LibreOffice_{version}_Linux_aarch64_deb.tar.gz"),
            "d871da75fe387f9dab5acb7569d46d1098835c25b53695c89152f5194ad34411",
            Form::Packages,
        ),
        ("macos", "aarch64") => (
            format!("mac/aarch64/LibreOffice_{version}_MacOS_aarch64.dmg"),
            "58601808ae2b919c82dc7c4d6a26389de0e167f344ca48e5b6c9189218eb95ae",
            Form::DiskImage,
        ),
        ("macos", "x86_64") => (
            format!("mac/x86_64/LibreOffice_{version}_MacOS_x86-64.dmg"),
            "26a830205c617cc624b2a83783ef46434a4d6c337c3a873f79c43012171f83de",
            Form::DiskImage,
        ),
        _ => return None,
    };
    Some(Package { file, sha256, form })
}

/// Where a file of the pinned release is fetched from, in the order tried.
fn sources(file: &str) -> [String; 2] {
    // 26.2.7.3 is the build that was published as 26.2.7.
    let released = PINNED_VERSION
        .rsplit_once('.')
        .map_or(PINNED_VERSION, |(release, _)| release);
    [
        format!(
            "{MIRRORS}/{released}/{}",
            file.replace(PINNED_VERSION, released)
        ),
        format!("{ARCHIVE}/{PINNED_VERSION}/{file}"),
    ]
}

fn root() -> Result<PathBuf> {
    dirs::data_dir()
        .map(|dir| dir.join("otake").join("libreoffice"))
        .ok_or_else(|| Error::internal("no data directory for this user"))
}

fn version_dir() -> Result<PathBuf> {
    Ok(root()?.join(format!("v{PINNED_VERSION}")))
}

/// The LibreOffice Otake installed, when it did. Its folder appears whole or not at all.
fn own() -> Option<PathBuf> {
    let dir = version_dir().ok()?;
    if cfg!(target_os = "macos") {
        let binary = dir.join("LibreOffice.app/Contents/MacOS/soffice");
        return binary.is_file().then_some(binary);
    }
    // opt/libreoffice26.2/program/soffice: the folder carries the release line.
    std::fs::read_dir(dir.join("opt"))
        .ok()?
        .flatten()
        .map(|entry| entry.path().join("program").join("soffice"))
        .find(|binary| binary.is_file())
}

/// Names the LibreOffice to use in this process, or takes the name back. For tests, which
/// bring a stand-in.
#[doc(hidden)]
pub fn use_binary(named: Option<PathBuf>) {
    *lock(&NAMED) = named;
    *lock(&STARTED) = None;
}

/// The LibreOffice to use: the one named, one of the machine, or Otake's own.
pub fn binary() -> Option<PathBuf> {
    if let Some(named) = lock(&NAMED).clone() {
        return Some(named);
    }
    if let Some(named) = std::env::var_os(OVERRIDE).filter(|name| !name.is_empty()) {
        let named = PathBuf::from(named);
        return named.is_file().then_some(named);
    }
    whisper::on_path("soffice")
        .or_else(|| whisper::on_path("libreoffice"))
        .or_else(|| {
            // A service on macOS is started with a short PATH: look where the app lives.
            let app = PathBuf::from("/Applications/LibreOffice.app/Contents/MacOS/soffice");
            (cfg!(target_os = "macos") && app.is_file()).then_some(app)
        })
        .or_else(own)
}

/// What is known about LibreOffice here.
#[derive(Debug, Clone)]
pub struct Probe {
    /// Where it is, when there is one.
    pub binary: Option<String>,
    /// Its version, when it starts. `Err` says why it does not.
    pub starts: Option<std::result::Result<String, String>>,
    /// It is the copy Otake installed.
    pub own: bool,
    /// Otake can install its own copy here.
    pub installable: bool,
    /// What a running install is doing.
    pub installing: Option<String>,
}

pub async fn probe() -> Probe {
    let found = binary();
    let starts = match &found {
        Some(binary) => Some(version(binary).await),
        None => None,
    };
    let tools = if cfg!(target_os = "macos") {
        whisper::on_path("hdiutil").is_some() || Path::new("/usr/bin/hdiutil").is_file()
    } else {
        whisper::on_path("tar").is_some()
    };
    Probe {
        own: found.is_some() && found == own(),
        binary: found.map(|binary| binary.to_string_lossy().into_owned()),
        starts,
        installable: package().is_some() && tools && root().is_ok(),
        installing: lock(&PROGRESS).clone(),
    }
}

/// The version a LibreOffice says it is, which also shows that it starts: on a server
/// without a screen it may lack a library. Asked once per binary.
async fn version(binary: &Path) -> std::result::Result<String, String> {
    if let Some((asked, said)) = lock(&STARTED).as_ref() {
        if asked == binary {
            return said.clone();
        }
    }
    let run = Command::new(binary)
        .arg("--headless")
        .arg("--version")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let said = match tokio::time::timeout(STARTS_WITHIN, run).await {
        Err(_) => Err("it did not answer in two minutes".to_owned()),
        Ok(Err(e)) => Err(e.to_string()),
        Ok(Ok(output)) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            let line = whisper::last_line(&text);
            // "LibreOffice 26.2.7.3 5f0...": the name and the number are enough.
            Ok(line
                .split_whitespace()
                .take(2)
                .collect::<Vec<_>>()
                .join(" "))
        }
        Ok(Ok(output)) => Err(missing_library(&String::from_utf8_lossy(&output.stderr))),
    };
    *lock(&STARTED) = Some((binary.to_owned(), said.clone()));
    said
}

/// What LibreOffice wrote when it did not start, with what to do when it is a missing
/// library, as on a server set up without a desktop.
fn missing_library(stderr: &str) -> String {
    let line = whisper::last_line(stderr);
    if line.contains("error while loading shared libraries") {
        format!(
            "{line}. Install the libraries LibreOffice needs: `sudo apt install libxinerama1 libcairo2 libcups2 libdbus-1-3 libglib2.0-0 libnss3 libsm6 libxrender1 libfontconfig1` or `sudo dnf install libXinerama cairo cups-libs dbus-libs nss libSM libXrender fontconfig`"
        )
    } else {
        line.to_owned()
    }
}

/// Download Otake's own LibreOffice and unpack it. Safe to run again: an interrupted
/// download resumes, and a finished install is left alone.
pub async fn install(step: &(dyn Fn(&str) + Send + Sync)) -> Result<()> {
    let _turn = INSTALL.lock().await;
    if own().is_some() {
        return Ok(());
    }
    let outcome = install_now(&|text: &str| {
        *lock(&PROGRESS) = Some(text.to_owned());
        step(text);
    })
    .await;
    *lock(&PROGRESS) = None;
    *lock(&STARTED) = None;
    outcome
}

async fn install_now(step: &(dyn Fn(&str) + Send + Sync)) -> Result<()> {
    let package = package().ok_or_else(|| {
        Error::unavailable(
            "Otake has no LibreOffice for this platform. Install LibreOffice yourself and Otake uses it.",
        )
    })?;
    let root = root()?;
    tokio::fs::create_dir_all(&root).await?;
    let name = package.file.rsplit('/').next().unwrap_or("libreoffice");
    let archive = root.join(name);
    let http = whisper::http_client()?;
    // The mirrors first, the archive when they no longer hold this release or sent
    // something else. What one source left unfinished the next goes on with: the file is
    // the same, and its checksum decides.
    let mut failure = Error::unavailable("LibreOffice could not be downloaded");
    let mut fetched = false;
    for url in sources(&package.file) {
        if let Err(e) = whisper::download(&http, &url, &archive, "LibreOffice", step).await {
            tracing::debug!("LibreOffice did not come from {url}: {e}");
            failure = e;
            continue;
        }
        step("Checking the download");
        if media::file_hash(&archive).await? == package.sha256 {
            fetched = true;
            break;
        }
        let _ = tokio::fs::remove_file(&archive).await;
        failure = Error::unavailable(
            "The download of LibreOffice is not the file its makers published. Try again.",
        );
    }
    if !fetched {
        return Err(failure);
    }

    step("Unpacking LibreOffice");
    let staging = root.join(format!("v{PINNED_VERSION}.partial"));
    let _ = tokio::fs::remove_dir_all(&staging).await;
    tokio::fs::create_dir_all(&staging).await?;
    let unpacked = match package.form {
        Form::Packages => unpack_packages(&archive, &staging).await,
        Form::DiskImage => copy_application(&archive, &staging).await,
    };
    if let Err(e) = unpacked {
        let _ = tokio::fs::remove_dir_all(&staging).await;
        return Err(e);
    }
    let dir = version_dir()?;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    tokio::fs::rename(&staging, &dir).await?;
    let _ = tokio::fs::remove_file(&archive).await;

    step("Starting LibreOffice for the first time");
    let binary =
        own().ok_or_else(|| Error::internal("LibreOffice was unpacked without its program"))?;
    match version(&binary).await {
        Ok(_) => {
            step("LibreOffice is ready");
            Ok(())
        }
        Err(reason) => Err(Error::unavailable(format!(
            "LibreOffice is installed but does not start: {reason}"
        ))),
    }
}

/// Runs a tool to its end and answers its last words when it fails.
async fn run(command: &mut Command, what: &str) -> Result<()> {
    let output = command
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| Error::unavailable(format!("could not {what}: {e}")))?;
    if output.status.success() {
        return Ok(());
    }
    Err(Error::unavailable(format!(
        "could not {what}: {}",
        whisper::last_line(&String::from_utf8_lossy(&output.stderr))
    )))
}

/// Takes the files out of every package of a release into `dest`.
async fn unpack_packages(archive: &Path, dest: &Path) -> Result<()> {
    let scratch = tempfile::Builder::new()
        .prefix("otake-office-")
        .tempdir_in(dest.parent().unwrap_or(Path::new(".")))?;
    run(
        Command::new("tar")
            .arg("-xzf")
            .arg(archive)
            .arg("-C")
            .arg(scratch.path()),
        "unpack LibreOffice",
    )
    .await?;
    let mut packages = Vec::new();
    for entry in walkdir::WalkDir::new(scratch.path()).max_depth(3) {
        let entry = entry.map_err(|e| Error::internal(e.to_string()))?;
        if entry.path().extension().is_some_and(|ext| ext == "deb") {
            packages.push(entry.into_path());
        }
    }
    if packages.is_empty() {
        return Err(Error::unavailable(
            "the LibreOffice download holds no packages",
        ));
    }
    packages.sort();
    for package in packages {
        let (from, into) = (package.clone(), scratch.path().to_owned());
        let files = tokio::task::spawn_blocking(move || files_of_package(&from, &into))
            .await
            .map_err(|e| Error::internal(e.to_string()))??;
        // tar tells by itself how the files are packed (xz, gzip or zstd).
        run(
            Command::new("tar")
                .arg("-xf")
                .arg(&files)
                .arg("-C")
                .arg(dest),
            "unpack a part of LibreOffice",
        )
        .await?;
        let _ = tokio::fs::remove_file(&files).await;
        let _ = tokio::fs::remove_file(&package).await;
    }
    Ok(())
}

/// Writes the files of a Debian package, still packed (its `data.tar` member), into
/// `scratch` and answers where. A package is an `ar` archive: an eight byte mark, then
/// members, each after a 60 byte header that holds its name and its size in decimal.
fn files_of_package(package: &Path, scratch: &Path) -> Result<PathBuf> {
    let broken = || Error::unavailable("a package of LibreOffice is not readable");
    let mut file = std::fs::File::open(package)?;
    let mut mark = [0u8; 8];
    file.read_exact(&mut mark)?;
    if &mark != b"!<arch>\n" {
        return Err(broken());
    }
    loop {
        let mut header = [0u8; 60];
        file.read_exact(&mut header).map_err(|_| broken())?;
        let name = String::from_utf8_lossy(&header[..16])
            .trim_end()
            .trim_end_matches('/')
            .to_owned();
        let size: u64 = String::from_utf8_lossy(&header[48..58])
            .trim()
            .parse()
            .map_err(|_| broken())?;
        if name.starts_with("data.tar") {
            let out = scratch.join(&name);
            let mut to = std::fs::File::create(&out)?;
            std::io::copy(&mut (&mut file).take(size), &mut to)?;
            return Ok(out);
        }
        // Members start on even offsets.
        file.seek(SeekFrom::Current((size + size % 2) as i64))?;
    }
}

/// Copies the application out of a disk image into `dest`.
async fn copy_application(image: &Path, dest: &Path) -> Result<()> {
    let mount = tempfile::Builder::new().prefix("otake-office-").tempdir()?;
    run(
        Command::new("/usr/bin/hdiutil")
            .arg("attach")
            .arg("-nobrowse")
            .arg("-readonly")
            .arg("-noautoopen")
            .arg("-mountpoint")
            .arg(mount.path())
            .arg(image),
        "open the LibreOffice disk image",
    )
    .await?;
    let copied = run(
        Command::new("/usr/bin/ditto")
            .arg(mount.path().join("LibreOffice.app"))
            .arg(dest.join("LibreOffice.app")),
        "copy LibreOffice",
    )
    .await;
    let _ = run(
        Command::new("/usr/bin/hdiutil")
            .arg("detach")
            .arg(mount.path())
            .arg("-force"),
        "close the LibreOffice disk image",
    )
    .await;
    copied
}

/// A path as the `file:` address LibreOffice takes for its profile.
fn file_url(path: &Path) -> String {
    let mut url = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'.' | b'_' | b'~' => {
                url.push(char::from(byte));
            }
            other => url.push_str(&format!("%{other:02X}")),
        }
    }
    url
}

/// Draws the Word or PowerPoint file at `source` as a PDF at `dest`.
pub async fn to_pdf(source: &Path, dest: &Path) -> Result<()> {
    let binary = binary().ok_or_else(|| Error::unavailable("LibreOffice is not installed"))?;
    let _turn = TURN.lock().await;
    let scratch = tempfile::Builder::new().prefix("otake-pages-").tempdir()?;
    // Under a name of its own: LibreOffice writes a lock file beside what it opens, and
    // names its output after it.
    let extension = source
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let input = scratch.path().join(format!("source.{extension}"));
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(source, &input).is_ok();
    #[cfg(not(unix))]
    let linked = false;
    if !linked {
        tokio::fs::copy(source, &input).await?;
    }
    // A profile of Otake's own: the person's LibreOffice may be open, and holds its own.
    let profile = root()?.join("profile");
    let work = Command::new(&binary)
        .arg("--headless")
        .arg("--norestore")
        .arg("--nolockcheck")
        .arg("--nodefault")
        .arg("--nologo")
        .arg(format!("-env:UserInstallation={}", file_url(&profile)))
        .arg("--convert-to")
        .arg("pdf")
        .arg("--outdir")
        .arg(scratch.path())
        .arg(&input)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(DEADLINE, work)
        .await
        .map_err(|_| Error::invalid("LibreOffice took too long to draw this file"))?
        .map_err(|e| Error::unavailable(format!("could not run LibreOffice: {e}")))?;
    let made = scratch.path().join("source.pdf");
    if !made.is_file() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("error while loading shared libraries") {
            return Err(Error::unavailable(format!(
                "LibreOffice does not start: {}",
                missing_library(&stderr)
            )));
        }
        return Err(Error::invalid(format!(
            "LibreOffice could not draw this file: {}",
            whisper::last_line(&stderr)
        )));
    }
    // The scratch folder may be on another disk than the workspace.
    if tokio::fs::rename(&made, dest).await.is_err() {
        tokio::fs::copy(&made, dest).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_is_asked_of_the_mirrors_before_the_archive() {
        let [mirror, archive] = sources("mac/aarch64/LibreOffice_26.2.7.3_MacOS_aarch64.dmg");
        assert_eq!(
            mirror,
            "https://download.documentfoundation.org/libreoffice/stable/26.2.7/mac/aarch64/LibreOffice_26.2.7_MacOS_aarch64.dmg"
        );
        assert_eq!(
            archive,
            "https://downloadarchive.documentfoundation.org/libreoffice/old/26.2.7.3/mac/aarch64/LibreOffice_26.2.7.3_MacOS_aarch64.dmg"
        );
    }

    #[test]
    fn a_profile_path_with_spaces_is_an_address() {
        assert_eq!(
            file_url(Path::new(
                "/Users/a b/Library/Application Support/otake/profile"
            )),
            "file:///Users/a%20b/Library/Application%20Support/otake/profile"
        );
    }

    #[test]
    fn the_files_of_a_package_are_found_among_its_members() {
        let dir = tempfile::tempdir().expect("a folder");
        let member = |name: &str, body: &[u8]| {
            let mut bytes = format!(
                "{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
                0,
                0,
                0,
                644,
                body.len()
            )
            .into_bytes();
            bytes.extend_from_slice(body);
            if body.len() % 2 == 1 {
                bytes.push(b'\n');
            }
            bytes
        };
        let mut package = b"!<arch>\n".to_vec();
        package.extend(member("debian-binary", b"2.0\n"));
        package.extend(member("control.tar.xz", b"odd"));
        package.extend(member("data.tar.xz", b"the files"));
        let path = dir.path().join("a.deb");
        std::fs::write(&path, package).expect("a package");
        let files = files_of_package(&path, dir.path()).expect("the files");
        assert_eq!(
            files.file_name().and_then(|name| name.to_str()),
            Some("data.tar.xz")
        );
        assert_eq!(std::fs::read(files).expect("read"), b"the files");

        std::fs::write(&path, b"not a package").expect("a file");
        assert!(files_of_package(&path, dir.path()).is_err());
    }
}
