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

/// A stand-in for GitHub: the releases of `acme/sample-plugin` and their files.
#[derive(Default)]
pub struct Shelf {
    pub releases: Mutex<Vec<Value>>,
    files: Mutex<BTreeMap<String, Vec<u8>>>,
}

pub const REPOSITORY: &str = "acme/sample-plugin";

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
            assets.push(json!({"name": name, "browser_download_url": format!("{base}/{path}")}));
            self.files.lock().unwrap().insert(path, bytes.to_vec());
        }
        self.releases.lock().unwrap().insert(
            0,
            json!({"tag_name": tag, "html_url": format!("{base}/notes/{tag}"), "assets": assets}),
        );
    }
}

/// Starts the stand-in. Answers the shelf to publish on, and the address to name as
/// [`Source::at`](crate::Source::at).
pub async fn github() -> (Arc<Shelf>, String) {
    use axum::extract::{Path as Segments, State};
    let shelf = Arc::new(Shelf::default());
    let app = Router::new()
        .route(
            "/repos/{owner}/{name}/releases",
            get(
                |State(shelf): State<Arc<Shelf>>,
                 Segments((owner, name)): Segments<(String, String)>| async move {
                    if format!("{owner}/{name}") == REPOSITORY {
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
            "/index.json",
            get(|| async {
                axum::Json(json!({"plugins": [
                    {"id": "sample", "name": "Sample", "repository": REPOSITORY}
                ]}))
            }),
        )
        .fallback(
            |State(shelf): State<Arc<Shelf>>, uri: axum::http::Uri| async move {
                let path = uri.path().trim_start_matches('/').to_owned();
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
