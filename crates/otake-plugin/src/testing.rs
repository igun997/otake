//! For tests, here and in the crates that build on this one: the sample plugin built for the
//! sandbox, and a stand-in for GitHub that holds its releases.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use serde_json::{json, Value};

/// The sample plugin, built for WebAssembly once per test run.
pub fn sample() -> &'static [u8] {
    static WASM: OnceLock<Vec<u8>> = OnceLock::new();
    WASM.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let target = root.join("target/plugins");
        let built = std::process::Command::new(env!("CARGO"))
            .current_dir(&root)
            .args(["build", "--release", "--locked", "-p", "otake-plugin-sample"])
            .args(["--target", "wasm32-unknown-unknown", "--target-dir"])
            .arg(&target)
            .status()
            .expect("cargo runs");
        assert!(
            built.success(),
            "the sample plugin did not build: is the target there? rustup target add wasm32-unknown-unknown"
        );
        std::fs::read(target.join("wasm32-unknown-unknown/release/otake_plugin_sample.wasm"))
            .expect("the built module")
    })
}

/// A stand-in for GitHub: the releases of `acme/sample-plugin` and their files, and the
/// files of marketplaces. A repository can be locked: it then shows itself only to requests
/// of the API that carry its token.
#[derive(Default)]
pub struct Shelf {
    pub releases: Mutex<Vec<Value>>,
    files: Mutex<BTreeMap<String, Vec<u8>>>,
    /// The files of a release by their number in the API.
    numbered: Mutex<Vec<Vec<u8>>>,
    /// The files of repositories, by `owner/name/path`.
    tree: Mutex<BTreeMap<String, Vec<u8>>>,
    /// The token of each locked repository.
    locked: Mutex<BTreeMap<String, String>>,
}

pub const REPOSITORY: &str = "acme/sample-plugin";
/// The marketplace [`Source::at`](crate::Source::at) names as Otake's own.
pub const MARKETPLACE: &str = "acme/marketplace";

/// A PNG picture of one pixel.
pub const PIXEL: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 208, 159, 213, 255, 31, 0,
    4, 172, 2, 88, 110, 19, 214, 0, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

/// The manifest of a release of the sample plugin.
pub fn release_manifest(version: &str) -> String {
    format!(
        r#"
        id = "sample"
        name = "Sample"
        version = "{version}"
        repository = "{REPOSITORY}"
        api = 1
        otake = ">=0.8.0"

        [permissions]
        network = ["api.example.com"]
        files = true

        [provides]
        tools = true
        processors = ["sample"]
        views = true
        agent = true
        "#
    )
}

/// A `SHA256SUMS` for these files.
pub fn sums_of(files: &[(&str, &[u8])]) -> String {
    files
        .iter()
        .map(|(name, bytes)| {
            let digest = <sha2::Sha256 as sha2::Digest>::digest(bytes);
            let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            format!("{hex}  {name}\n")
        })
        .collect()
}

impl Shelf {
    /// Publishes a release, newest first as GitHub lists them.
    pub fn publish(
        &self,
        base: &str,
        version: &str,
        manifest: &str,
        module: &[u8],
        sums: Option<String>,
    ) {
        let tag = format!("v{version}");
        let sums = sums.unwrap_or_else(|| {
            sums_of(&[
                ("plugin.toml", manifest.as_bytes()),
                ("plugin.wasm", module),
            ])
        });
        let mut assets = Vec::new();
        for (name, bytes) in [
            ("plugin.toml", manifest.as_bytes()),
            ("plugin.wasm", module),
            ("SHA256SUMS", sums.as_bytes()),
        ] {
            let path = format!("{REPOSITORY}/releases/download/{tag}/{name}");
            let number = {
                let mut numbered = self.numbered.lock().unwrap();
                numbered.push(bytes.to_vec());
                numbered.len() - 1
            };
            assets.push(json!({
                "name": name,
                "browser_download_url": format!("{base}/{path}"),
                "url": format!("{base}/repos/{REPOSITORY}/releases/assets/{number}"),
            }));
            self.files.lock().unwrap().insert(path, bytes.to_vec());
        }
        self.releases.lock().unwrap().insert(
            0,
            json!({"tag_name": tag, "html_url": format!("{base}/notes/{tag}"), "assets": assets}),
        );
    }

    /// Puts a file into a repository.
    pub fn put(&self, repository: &str, path: &str, bytes: &[u8]) {
        self.tree
            .lock()
            .unwrap()
            .insert(format!("{repository}/{path}"), bytes.to_vec());
    }

    /// Makes `repository` a marketplace that lists `index`.
    pub fn list(&self, repository: &str, index: &Value) {
        self.put(repository, "index.json", index.to_string().as_bytes());
    }

    /// Hides `repository` from everyone who does not send `token` to the API.
    pub fn lock(&self, repository: &str, token: &str) {
        self.locked
            .lock()
            .unwrap()
            .insert(repository.to_owned(), token.to_owned());
    }

    /// What a request for `repository` is answered with before its content: nothing when it
    /// may see it, as GitHub answers otherwise.
    fn refusal(&self, repository: &str, headers: &axum::http::HeaderMap) -> Option<StatusCode> {
        let locked = self.locked.lock().unwrap();
        let token = locked.get(repository)?;
        match headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
        {
            Some(sent) if sent == format!("Bearer {token}") => None,
            Some(_) => Some(StatusCode::UNAUTHORIZED),
            None => Some(StatusCode::NOT_FOUND),
        }
    }
}

/// Starts the stand-in. Answers the shelf to publish on, and the address to name as
/// [`Source::at`](crate::Source::at).
pub async fn github() -> (Arc<Shelf>, String) {
    use axum::extract::{Path as Segments, State};
    use axum::http::HeaderMap;
    let shelf = Arc::new(Shelf::default());
    // Otake's own marketplace lists the sample: it is a reviewed plugin.
    shelf.list(
        MARKETPLACE,
        &json!({"name": "Acme plugins", "plugins": [
            {"id": "sample", "name": "Sample", "repository": REPOSITORY}
        ]}),
    );
    let app = Router::new()
        .route(
            "/repos/{owner}/{name}/releases",
            get(
                |State(shelf): State<Arc<Shelf>>,
                 Segments((owner, name)): Segments<(String, String)>,
                 headers: HeaderMap| async move {
                    let repository = format!("{owner}/{name}");
                    if let Some(refused) = shelf.refusal(&repository, &headers) {
                        return Err(refused);
                    }
                    if repository == REPOSITORY {
                        Ok(axum::Json(Value::Array(
                            shelf.releases.lock().unwrap().clone(),
                        )))
                    } else {
                        Err(StatusCode::NOT_FOUND)
                    }
                },
            ),
        )
        .route(
            "/repos/{owner}/{name}/releases/assets/{number}",
            get(
                |State(shelf): State<Arc<Shelf>>,
                 Segments((owner, name, number)): Segments<(String, String, usize)>,
                 headers: HeaderMap| async move {
                    if let Some(refused) = shelf.refusal(&format!("{owner}/{name}"), &headers) {
                        return Err(refused);
                    }
                    let file = shelf.numbered.lock().unwrap().get(number).cloned();
                    file.ok_or(StatusCode::NOT_FOUND)
                },
            ),
        )
        // A file of a repository as the API gives it, to who may see the repository.
        .route(
            "/repos/{owner}/{name}/contents/{*path}",
            get(
                |State(shelf): State<Arc<Shelf>>,
                 Segments((owner, name, path)): Segments<(String, String, String)>,
                 headers: HeaderMap| async move {
                    let repository = format!("{owner}/{name}");
                    if let Some(refused) = shelf.refusal(&repository, &headers) {
                        return Err(refused);
                    }
                    let file = shelf.tree.lock().unwrap().get(&format!("{repository}/{path}")).cloned();
                    file.ok_or(StatusCode::NOT_FOUND)
                },
            ),
        )
        // A file of a public repository, from the host of such files.
        .route(
            "/raw/{owner}/{name}/HEAD/{*path}",
            get(
                |State(shelf): State<Arc<Shelf>>,
                 Segments((owner, name, path)): Segments<(String, String, String)>| async move {
                    let repository = format!("{owner}/{name}");
                    if shelf.locked.lock().unwrap().contains_key(&repository) {
                        return Err(StatusCode::NOT_FOUND);
                    }
                    let file = shelf.tree.lock().unwrap().get(&format!("{repository}/{path}")).cloned();
                    file.ok_or(StatusCode::NOT_FOUND)
                },
            ),
        )
        .fallback(
            |State(shelf): State<Arc<Shelf>>, uri: axum::http::Uri| async move {
                let path = uri.path().trim_start_matches('/').to_owned();
                // The download path of a release is open only for a public repository.
                if shelf.locked.lock().unwrap().keys().any(|repository| path.starts_with(&format!("{repository}/"))) {
                    return Err(StatusCode::NOT_FOUND);
                }
                shelf
                    .files
                    .lock()
                    .unwrap()
                    .get(&path)
                    .cloned()
                    .ok_or(StatusCode::NOT_FOUND)
            },
        )
        .with_state(shelf.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a port");
    let address = listener.local_addr().expect("its address");
    tokio::spawn(async move { axum::serve(listener, app).await });
    (shelf, format!("http://{address}"))
}

/// The sample plugin as a program of its own, built for this machine once per test run.
pub fn sample_native() -> &'static Path {
    static PROGRAM: OnceLock<std::path::PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let target = root.join("target/plugins");
        let built = std::process::Command::new(env!("CARGO"))
            .current_dir(&root)
            .args([
                "build",
                "--release",
                "--locked",
                "-p",
                "otake-plugin-sample",
            ])
            .args(["--bin", "otake-plugin-sample-native", "--target-dir"])
            .arg(&target)
            .status()
            .expect("cargo runs");
        assert!(
            built.success(),
            "the sample plugin did not build as a program"
        );
        target.join("release").join(format!(
            "otake-plugin-sample-native{}",
            std::env::consts::EXE_SUFFIX
        ))
    })
}
