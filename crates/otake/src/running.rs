//! The Otake already running for this user. Two processes on the same
//! workspaces would run two engines and two watchers over the same files, so
//! a second start (another window, an agent's `otake mcp`) joins the first
//! through a small file that says where it listens.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const FILE_NAME: &str = "run.json";
const ANSWER_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Serialize, Deserialize)]
struct RunFile {
    pid: u32,
    url: String,
    token: String,
}

/// A running desktop Otake and the token of its run.
pub struct Running {
    pub url: String,
    pub token: String,
    http: reqwest::Client,
}

fn run_file(config: &Path) -> PathBuf {
    config.with_file_name(FILE_NAME)
}

/// The Otake that announced itself next to `config`, when it still answers.
pub async fn find(config: &Path) -> Option<Running> {
    let bytes = std::fs::read(run_file(config)).ok()?;
    let file: RunFile = serde_json::from_slice(&bytes).ok()?;
    let http = reqwest::Client::builder()
        .timeout(ANSWER_TIMEOUT)
        .build()
        .ok()?;
    let session: Value = http
        .get(format!("{}/api/session", file.url))
        .bearer_auth(&file.token)
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    // A stale file may name a port another program took since.
    (session["authenticated"] == true && session["mode"] == "desktop").then_some(Running {
        url: file.url,
        token: file.token,
        http,
    })
}

impl Running {
    async fn post(&self, path: &str, body: Value) -> Result<Value, String> {
        let response = self
            .http
            .post(format!("{}{path}", self.url))
            .bearer_auth(&self.token)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("the running Otake did not answer: {e}"))?;
        let status = response.status();
        let answer: Value = response.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            Ok(answer)
        } else {
            Err(answer["message"].as_str().map_or_else(
                || format!("the running Otake answered {status}"),
                str::to_owned,
            ))
        }
    }

    /// A code that signs one new window in.
    pub async fn launch_code(&self) -> Result<String, String> {
        let answer = self.post("/api/launch", json!({})).await?;
        answer["code"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "the running Otake gave no launch code".to_owned())
    }

    pub async fn open_folder(&self, folder: &Path) -> Result<(), String> {
        let folder = folder
            .canonicalize()
            .map_err(|e| format!("{}: {e}", folder.display()))?;
        self.post("/api/workspaces/open", json!({"path": folder}))
            .await
            .map(|_| ())
    }
}

/// The announcement of this process; dropping it takes the file away.
pub struct Announced {
    path: PathBuf,
}

/// Tell later starts where this Otake listens. The file holds the run's
/// token, so only its owner can read it.
pub fn announce(config: &Path, url: &str, token: &str) -> Option<Announced> {
    let path = run_file(config);
    let file = RunFile {
        pid: std::process::id(),
        url: url.to_owned(),
        token: token.to_owned(),
    };
    let written = (|| {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let _ = std::fs::remove_file(&path);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut out = options.open(&path)?;
        out.write_all(&serde_json::to_vec(&file).unwrap_or_default())
    })();
    match written {
        Ok(()) => Some(Announced { path }),
        Err(e) => {
            tracing::warn!("could not write {}: {e}", path.display());
            None
        }
    }
}

impl Drop for Announced {
    fn drop(&mut self) {
        // Another Otake may have announced itself since: leave its file.
        let ours = std::fs::read(&self.path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<RunFile>(&bytes).ok())
            .is_some_and(|file| file.pid == std::process::id());
        if ours {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}
