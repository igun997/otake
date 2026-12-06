//! A `uteke-serve` child process that belongs to one workspace: its own store
//! (`<workspace>/.otake/uteke`), a loopback port and a token nobody else knows.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use otake_core::{Error, Result};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

const PID_FILE: &str = "otake-serve.pid";
const LOG_FILE: &str = "serve.log";

pub struct ManagedServer {
    pub url: String,
    pub token: String,
    child: Mutex<Option<Child>>,
    home: PathBuf,
}

fn free_port() -> Result<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    Ok(listener.local_addr()?.port())
}

/// uteke keeps its embedding model (about 200 MB) under `$UTEKE_HOME/models`.
/// Point every workspace's store at one shared folder so it is downloaded once.
#[cfg(unix)]
fn share_models(home: &Path) {
    let Some(shared) = dirs::data_dir().map(|d| d.join("otake").join("uteke-models")) else {
        return;
    };
    let link = home.join("models");
    if link.symlink_metadata().is_ok() || std::fs::create_dir_all(&shared).is_err() {
        return;
    }
    if let Err(e) = std::os::unix::fs::symlink(&shared, &link) {
        tracing::warn!("could not share the uteke model folder: {e}");
    }
}

#[cfg(not(unix))]
fn share_models(_home: &Path) {}

/// A server left behind by an Otake that was killed still holds the store's
/// lock. Its pid is on record: stop it if it is still a `uteke-serve`.
#[cfg(unix)]
async fn stop_stale(home: &Path) {
    let pid_file = home.join(PID_FILE);
    let Some(pid) = std::fs::read_to_string(&pid_file)
        .ok()
        .and_then(|t| t.trim().parse::<u32>().ok())
    else {
        return;
    };
    let _ = std::fs::remove_file(&pid_file);
    let pid = pid.to_string();
    let name = Command::new("ps")
        .args(["-p", &pid, "-o", "comm="])
        .output()
        .await;
    let is_server =
        name.is_ok_and(|out| String::from_utf8_lossy(&out.stdout).contains("uteke-serve"));
    if !is_server {
        return;
    }
    tracing::info!("stopping a leftover uteke-serve (pid {pid})");
    let _ = Command::new("kill").arg(&pid).status().await;
    for _ in 0..30 {
        let alive = Command::new("kill")
            .args(["-0", &pid])
            .stderr(Stdio::null())
            .status()
            .await;
        if !alive.is_ok_and(|s| s.success()) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

#[cfg(not(unix))]
async fn stop_stale(_home: &Path) {}

impl ManagedServer {
    /// Start `binary` on a free loopback port with `home` as its store.
    /// Returns as soon as the process runs; it may still be loading.
    pub async fn spawn(binary: &Path, home: &Path) -> Result<ManagedServer> {
        std::fs::create_dir_all(home)?;
        share_models(home);
        stop_stale(home).await;

        let port = free_port()?;
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let log = std::fs::File::create(home.join(LOG_FILE))?;
        let child = Command::new(binary)
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .env("UTEKE_HOME", home)
            // Through the environment, so the token is not visible in the process list.
            .env("UTEKE_AUTH_TOKEN", &token)
            .current_dir(home)
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                Error::unavailable(format!("could not start {}: {e}", binary.display()))
            })?;
        if let Some(pid) = child.id() {
            let _ = std::fs::write(home.join(PID_FILE), pid.to_string());
        }
        Ok(ManagedServer {
            url: format!("http://127.0.0.1:{port}"),
            token,
            child: Mutex::new(Some(child)),
            home: home.to_path_buf(),
        })
    }

    /// Why the server is gone, when it is.
    pub async fn exited(&self) -> Option<String> {
        let mut child = self.child.lock().await;
        let status = match child.as_mut() {
            None => return Some("uteke-serve was stopped".into()),
            Some(child) => child.try_wait().ok().flatten()?,
        };
        let log = self.home.join(LOG_FILE);
        let last = std::fs::read_to_string(&log)
            .ok()
            .and_then(|text| {
                text.lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .map(str::to_string)
            })
            .unwrap_or_default();
        Some(format!(
            "uteke-serve exited ({status}): {last} (log: {})",
            log.display()
        ))
    }

    pub async fn stop(&self) {
        if let Some(mut child) = self.child.lock().await.take() {
            let _ = child.kill().await;
        }
        let _ = std::fs::remove_file(self.home.join(PID_FILE));
    }
}
