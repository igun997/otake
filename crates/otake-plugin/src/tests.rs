//! The host and the sandbox, run for real: small modules written by hand for the limits, and
//! the sample plugin, built with the SDK for WebAssembly, for everything a plugin does.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post, put};
use axum::Router;
use otake_core::{Error, Result};
use serde_json::{json, Value};

use crate::testing::{github, release_manifest, sample, sums_of, Shelf, REPOSITORY};
use crate::{FileInfo, Host, HostCalls, Instance, Limits, Manifest, Runtime};

const MANIFEST: &str = r#"
    id = "sample"
    name = "Sample"
    version = "0.1.0"
    repository = "igun997/otake"
    api = 1
    otake = ">=0.1.0"

    [permissions]
    network = ["api.example.com"]
    files = true

    [[settings]]
    key = "region"
    label = "Region"

    [[settings]]
    key = "api_key"
    label = "API key"
    secret = true
"#;

/// A workspace in a temporary folder that handed its `inbox` folder to the plugin.
struct Workspace {
    dir: tempfile::TempDir,
    state: Mutex<BTreeMap<String, Value>>,
    staged: AtomicU64,
    /// Where the workspace's chat endpoint answers, when a test sets one up.
    endpoint: Mutex<Option<String>>,
}

impl Workspace {
    fn new() -> Arc<Workspace> {
        let dir = tempfile::tempdir().expect("a temporary folder");
        std::fs::create_dir_all(dir.path().join("ws/inbox")).expect("the inbox");
        std::fs::create_dir_all(dir.path().join("ws/private")).expect("a folder not handed over");
        std::fs::write(dir.path().join("ws/private/diary.md"), "not yours").expect("a file");
        Arc::new(Workspace {
            dir,
            state: Mutex::default(),
            staged: AtomicU64::new(0),
            endpoint: Mutex::default(),
        })
    }

    fn file(&self, path: &str) -> PathBuf {
        self.dir.path().join("ws").join(path)
    }
}

#[async_trait]
impl Host for Workspace {
    fn granted(&self, path: &str) -> bool {
        path == "inbox" || path.starts_with("inbox/")
    }
    fn folders(&self) -> Vec<String> {
        vec!["inbox".to_owned()]
    }
    fn model(&self) -> Option<crate::ModelEndpoint> {
        let base_url = self.endpoint.lock().unwrap().clone()?;
        Some(crate::ModelEndpoint {
            base_url,
            api_key: "ws-key".to_owned(),
            model: "ws-model".to_owned(),
        })
    }
    fn setting(&self, key: &str) -> Option<String> {
        (key == "region").then(|| "eu".to_owned())
    }
    fn secret(&self, key: &str) -> Option<String> {
        (key == "api_key").then(|| "s3cret".to_owned())
    }
    async fn access_token(&self) -> Result<String> {
        Ok("token-1".to_owned())
    }
    async fn state_get(&self, key: &str) -> Result<Option<Value>> {
        Ok(self.state.lock().unwrap().get(key).cloned())
    }
    async fn state_set(&self, key: &str, value: Value) -> Result<()> {
        self.state.lock().unwrap().insert(key.to_owned(), value);
        Ok(())
    }
    async fn state_delete(&self, key: &str) -> Result<()> {
        self.state.lock().unwrap().remove(key);
        Ok(())
    }
    async fn list(&self, folder: &str) -> Result<Vec<FileInfo>> {
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(self.file(folder))? {
            let entry = entry?;
            let meta = entry.metadata()?;
            entries.push(FileInfo {
                path: otake_core::paths::join(folder, &entry.file_name().to_string_lossy()),
                folder: meta.is_dir(),
                size: meta.len(),
                modified: 1,
            });
        }
        Ok(entries)
    }
    async fn stat(&self, path: &str) -> Result<Option<FileInfo>> {
        Ok(std::fs::metadata(self.file(path))
            .ok()
            .map(|meta| FileInfo {
                path: path.to_owned(),
                folder: meta.is_dir(),
                size: meta.len(),
                modified: 1,
            }))
    }
    async fn read(&self, path: &str, max: usize) -> Result<Vec<u8>> {
        let bytes = std::fs::read(self.file(path)).map_err(|_| Error::not_found("no such file"))?;
        if bytes.len() > max {
            return Err(Error::invalid("the file is too large to read whole"));
        }
        Ok(bytes)
    }
    async fn write(&self, path: &str, bytes: Vec<u8>) -> Result<()> {
        Ok(std::fs::write(self.file(path), bytes)?)
    }
    async fn remove(&self, path: &str) -> Result<()> {
        Ok(std::fs::remove_file(self.file(path))?)
    }
    async fn source(&self, path: &str) -> Result<PathBuf> {
        Ok(self.file(path))
    }
    async fn staging(&self) -> Result<PathBuf> {
        let n = self.staged.fetch_add(1, Ordering::Relaxed);
        Ok(self.dir.path().join(format!("staged-{n}")))
    }
    async fn store(&self, path: &str, staged: &Path) -> Result<()> {
        Ok(std::fs::rename(staged, self.file(path))?)
    }
    fn transfer(&self, handle: &str) -> Option<PathBuf> {
        (handle == "slot").then(|| self.dir.path().join("slot"))
    }
}

fn limits() -> Limits {
    Limits {
        memory: 32 * 1024 * 1024,
        work: Duration::from_millis(400),
        body: 64 * 1024,
        value: 1024,
        request: Duration::from_secs(10),
    }
}

fn calls(workspace: &Arc<Workspace>) -> HostCalls {
    let manifest = Manifest::parse(MANIFEST).expect("the tests' manifest");
    HostCalls::for_tests(&manifest, workspace.clone(), limits()).expect("the host")
}

/// 256 000 bytes that are not text.
fn blob() -> Vec<u8> {
    (0..256_000u32).map(|i| (i % 251) as u8).collect()
}

/// A service on this machine for the plugin to talk to. Answers its address.
async fn service() -> String {
    let app = Router::new()
        .route(
            "/hello",
            get(|headers: HeaderMap| async move {
                let header = |name: &str| {
                    headers
                        .get(name)
                        .and_then(|value| value.to_str().ok())
                        .unwrap_or_default()
                        .to_owned()
                };
                axum::Json(
                    json!({"key": header("x-key"), "authorization": header("authorization")}),
                )
            }),
        )
        .route(
            "/v1/images/generations",
            post(|headers: HeaderMap, axum::Json(asked): axum::Json<Value>| async move {
                let key = headers
                    .get("authorization")
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                axum::Json(json!({"authorization": key, "model": asked["model"], "prompt": asked["prompt"]}))
            }),
        )
        .route("/big", get(|| async { vec![b'a'; 300 * 1024] }))
        .route("/blob", get(|| async { blob() }))
        .route(
            "/missing",
            get(|| async { (StatusCode::NOT_FOUND, "no such thing") }),
        )
        .route(
            "/away",
            get(|| async {
                (
                    StatusCode::FOUND,
                    [("location", "https://elsewhere.example.org/x")],
                )
            }),
        )
        .route(
            "/put",
            put(|body: Bytes| async move {
                axum::Json(json!({"len": body.len(), "first": body.first(), "last": body.last()}))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a port");
    let address = listener.local_addr().expect("its address");
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{address}")
}

fn refusal(result: Result<Value>) -> String {
    match result {
        Err(Error::Invalid(message)) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn a_request_carries_the_sign_in_and_secrets_the_plugin_never_sees() {
    let workspace = Workspace::new();
    let host = calls(&workspace);
    let base = service().await;

    let answer = host
        .handle(
            "http.request",
            json!({
                "method": "GET",
                "url": format!("{base}/hello"),
                "headers": {"x-key": "key ${secret.api_key}"},
                "auth": true,
            }),
        )
        .await
        .expect("an answer");
    assert_eq!(answer["status"], 200);
    assert_eq!(answer["headers"]["content-type"], "application/json");
    let body: Value = serde_json::from_str(answer["body"].as_str().expect("text")).expect("json");
    assert_eq!(
        body,
        json!({"key": "key s3cret", "authorization": "Bearer token-1"})
    );

    // The secret is put into requests and is not handed out; the other setting is.
    let read = host.handle("settings.get", json!({"key": "api_key"})).await;
    assert!(refusal(read).contains("is a secret"));
    let region = host.handle("settings.get", json!({"key": "region"})).await;
    assert_eq!(region.expect("a setting"), json!("eu"));
    let unknown = host
        .handle(
            "http.request",
            json!({"method": "GET", "url": format!("{base}/hello?k=${{secret.other}}")}),
        )
        .await;
    assert!(refusal(unknown).contains("does not declare"));
}

#[tokio::test]
async fn requests_go_only_to_allowed_hosts_over_tls() {
    let workspace = Workspace::new();
    let host = calls(&workspace);
    let base = service().await;
    let get = |url: String| host.handle("http.request", json!({"method": "GET", "url": url}));

    assert!(refusal(get("https://example.org/".to_owned()).await)
        .contains("not allowed to reach example.org"));
    assert!(refusal(get("http://api.example.com/".to_owned()).await).contains("over https"));
    assert!(
        refusal(get("https://user:pw@api.example.com/".to_owned()).await).contains("user name")
    );
    assert!(refusal(get("file:///etc/passwd".to_owned()).await).contains("no host"));
    // A provider that sends the request on to a host the plugin may not reach.
    assert!(refusal(get(format!("{base}/away")).await).contains("elsewhere.example.org"));
    // More than the plugin may take in one answer.
    assert!(refusal(get(format!("{base}/big")).await).contains("http.download"));
}

#[tokio::test]
async fn a_download_streams_into_a_granted_folder_and_nowhere_else() {
    let workspace = Workspace::new();
    let host = calls(&workspace);
    let base = service().await;
    let download = |path: &str, to: &str| {
        host.handle(
            "http.download",
            json!({"request": {"method": "GET", "url": format!("{base}{path}")}, "to": to}),
        )
    };

    let done = download("/blob", "inbox/blob.bin")
        .await
        .expect("a download");
    assert_eq!(done["size"], 256_000);
    assert_eq!(
        std::fs::read(workspace.file("inbox/blob.bin")).expect("the file"),
        blob()
    );
    let digest = <sha2::Sha256 as sha2::Digest>::digest(blob());
    let expected: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(done["sha256"], expected);

    for outside in [
        "private/blob.bin",
        "../blob.bin",
        ".otake/config.toml",
        "/etc/passwd",
    ] {
        let refused = refusal(download("/blob", outside).await);
        assert!(
            refused.contains("outside the folders")
                || refused.contains("path")
                || refused.contains("hidden"),
            "{outside}: {refused}"
        );
    }
    assert!(!workspace.file("private/blob.bin").exists());

    // What the provider refuses is not written; its words come back instead.
    let missing = download("/missing", "inbox/missing.bin")
        .await
        .expect("an answer");
    assert_eq!(missing["status"], 404);
    assert_eq!(missing["body"], "no such thing");
    assert!(!workspace.file("inbox/missing.bin").exists());

    // A file the host named for one transfer.
    let handed = download("/blob", "@slot").await.expect("a download");
    assert_eq!(handed["size"], 256_000);
    assert_eq!(
        std::fs::read(workspace.dir.path().join("slot")).expect("the slot"),
        blob()
    );
    let unknown = download("/blob", "@other").await;
    assert!(matches!(unknown, Err(Error::NotFound(_))));
}

#[tokio::test]
async fn an_upload_sends_a_file_or_a_part_of_it() {
    let workspace = Workspace::new();
    let host = calls(&workspace);
    let base = service().await;
    std::fs::write(workspace.file("inbox/blob.bin"), blob()).expect("a file");
    let upload = |from: &str, range: Value| {
        host.handle(
            "http.upload",
            json!({
                "request": {"method": "PUT", "url": format!("{base}/put")},
                "from": from,
                "range": range,
            }),
        )
    };
    let seen = |answer: Value| -> Value {
        serde_json::from_str(answer["body"].as_str().expect("text")).expect("json")
    };

    let whole = upload("inbox/blob.bin", Value::Null)
        .await
        .expect("an upload");
    assert_eq!(
        seen(whole),
        json!({"len": 256_000, "first": 0, "last": (255_999 % 251)})
    );
    let part = upload("inbox/blob.bin", json!([1000, 1010]))
        .await
        .expect("a part");
    assert_eq!(
        seen(part),
        json!({"len": 10, "first": (1000 % 251), "last": (1009 % 251)})
    );

    assert!(refusal(upload("inbox/blob.bin", json!([10, 300_000])).await).contains("not inside"));
    assert!(refusal(upload("private/diary.md", Value::Null).await).contains("outside the folders"));
}

#[tokio::test]
async fn files_and_the_store_are_the_plugins_own_corner() {
    let workspace = Workspace::new();
    let host = calls(&workspace);

    host.handle(
        "files.write",
        json!({"path": "inbox/note.md", "text": "hello"}),
    )
    .await
    .expect("written");
    let read = host
        .handle("files.read", json!({"path": "inbox/note.md"}))
        .await;
    assert_eq!(read.expect("read"), json!({"text": "hello"}));
    let listed = host
        .handle("files.list", json!({"folder": "inbox"}))
        .await
        .expect("listed");
    assert_eq!(listed["entries"][0]["path"], "inbox/note.md");
    host.handle("files.remove", json!({"path": "inbox/note.md"}))
        .await
        .expect("removed");
    let gone = host
        .handle("files.stat", json!({"path": "inbox/note.md"}))
        .await;
    assert_eq!(gone.expect("an answer"), Value::Null);

    let diary = host
        .handle("files.read", json!({"path": "private/diary.md"}))
        .await;
    assert!(refusal(diary).contains("outside the folders"));
    let root = host.handle("files.list", json!({"folder": ""})).await;
    assert!(refusal(root).contains("outside the folders"));
    let large = host
        .handle(
            "files.write",
            json!({"path": "inbox/large.txt", "text": "a".repeat(100_000)}),
        )
        .await;
    assert!(refusal(large).contains("http.upload"));

    host.handle("state.set", json!({"key": "cursor", "value": {"page": 7}}))
        .await
        .expect("stored");
    let cursor = host.handle("state.get", json!({"key": "cursor"})).await;
    assert_eq!(cursor.expect("a value"), json!({"page": 7}));
    let heavy = host
        .handle(
            "state.set",
            json!({"key": "cursor", "value": "a".repeat(5000)}),
        )
        .await;
    assert!(refusal(heavy).contains("at most 1024 bytes"));
    host.handle("state.delete", json!({"key": "cursor"}))
        .await
        .expect("deleted");
    let nothing = host.handle("state.get", json!({"key": "cursor"})).await;
    assert_eq!(nothing.expect("an answer"), Value::Null);
}

// ---- the sandbox ----

/// A module that hands every call on to the host and answers what the host answers.
const RELAY: &str = r#"
(module
  (import "otake" "host_call" (func $host (param i32 i32) (result i64)))
  (memory (export "memory") 4)
  (global $next (mut i32) (i32.const 1024))
  (func (export "otake_alloc") (param $len i32) (result i32)
    (local $at i32)
    (local.set $at (global.get $next))
    (global.set $next (i32.add (global.get $next) (local.get $len)))
    (local.get $at))
  (func (export "otake_free") (param i32 i32))
  (func (export "otake_call") (param $ptr i32) (param $len i32) (result i64)
    (call $host (local.get $ptr) (local.get $len))))
"#;

/// A module that asks for 64 MiB more memory and answers whether it got them.
const GROW: &str = r#"
(module
  (memory (export "memory") 1)
  (data (i32.const 0) "{\"ok\":true}")
  (data (i32.const 16) "{\"ok\":false}")
  (func (export "otake_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "otake_free") (param i32 i32))
  (func (export "otake_call") (param i32 i32) (result i64)
    (if (result i64) (i32.eq (memory.grow (i32.const 1024)) (i32.const -1))
      (then (i64.or (i64.shl (i64.const 16) (i64.const 32)) (i64.const 12)))
      (else (i64.const 11)))))
"#;

/// A module that never answers.
const SPIN: &str = r#"
(module
  (memory (export "memory") 1)
  (func (export "otake_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "otake_free") (param i32 i32))
  (func (export "otake_call") (param i32 i32) (result i64)
    (loop $forever (br $forever))
    (i64.const 0)))
"#;

fn instance(runtime: &Runtime, wasm: &[u8], workspace: &Arc<Workspace>) -> Instance {
    let module = runtime.compile(wasm).expect("a plugin");
    Instance::new(runtime, module, calls(workspace))
}

fn wat(text: &str) -> Vec<u8> {
    wat::parse_str(text).expect("sound wat")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_module_reaches_its_host_and_nothing_else() {
    let runtime = Runtime::new().expect("the runtime");
    let workspace = Workspace::new();
    let relay = instance(&runtime, &wat(RELAY), &workspace);

    relay
        .call("state.set", json!({"key": "seen", "value": true}))
        .await
        .expect("stored through the host");
    assert_eq!(workspace.state.lock().unwrap()["seen"], json!(true));
    let now = relay.call("time.now", Value::Null).await.expect("the time");
    assert!(now.as_i64().expect("a number") > 1_700_000_000_000);
    // A call the host refuses is an answer like any other: the instance goes on.
    let unknown = relay.call("shell.run", json!({"command": "id"})).await;
    assert!(refusal(unknown).contains("no method `shell.run`"));
    assert!(relay.call("time.now", Value::Null).await.is_ok());

    // A module that wants more than the one call is not a plugin.
    let wasi = wat(r#"(module
        (import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32)))
        (memory (export "memory") 1))"#);
    let refused = runtime.compile(&wasi).expect_err("refused");
    assert!(refused
        .to_string()
        .contains("wasi_snapshot_preview1.fd_write"));
    let bare = wat(r#"(module (memory (export "memory") 1))"#);
    let refused = runtime.compile(&bare).expect_err("refused");
    assert!(refused.to_string().contains("otake_alloc"));
    assert!(runtime.compile(b"not a module").is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn memory_and_time_are_bounded() {
    let runtime = Runtime::new().expect("the runtime");
    let workspace = Workspace::new();

    // 64 MiB more than the 32 it may hold: refused, and the module lives to say so.
    let grow = instance(&runtime, &wat(GROW), &workspace);
    assert_eq!(
        grow.call("grow", Value::Null).await.expect("an answer"),
        json!(false)
    );

    let spin = instance(&runtime, &wat(SPIN), &workspace);
    let started = Instant::now();
    let stopped = spin.call("spin", Value::Null).await.expect_err("stopped");
    assert!(stopped.to_string().contains("worked too long"), "{stopped}");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_built_with_the_sdk_talks_to_the_host() {
    let runtime = Runtime::new().expect("the runtime");
    let workspace = Workspace::new();
    let base = service().await;
    let plugin = instance(&runtime, sample(), &workspace);

    let described = plugin.describe().await.expect("a description");
    assert_eq!(described.tools[0].name, "count");
    assert!(!described.tools[0].changes);

    let echoed = plugin
        .call("echo", json!({"text": "salam", "n": [1, 2, 3]}))
        .await;
    assert_eq!(
        echoed.expect("an echo"),
        json!({"text": "salam", "n": [1, 2, 3]})
    );
    // One instance answers call after call and keeps what it holds in between.
    assert_eq!(
        plugin.call("count", Value::Null).await.expect("a count"),
        json!(2)
    );

    let tour = json!({"url": format!("{base}/hello"), "path": "inbox/tour.bin", "folder": "inbox"});
    let first = plugin.call("tour", tour.clone()).await.expect("a tour");
    assert_eq!(first["visits"], 1);
    assert_eq!(first["clock"], true);
    assert_eq!(first["status"], 200);
    assert_eq!(first["file"], json!([255, 0, 127]));
    assert_eq!(first["listed"], 1);
    assert_eq!(
        std::fs::read(workspace.file("inbox/tour.bin")).expect("the file"),
        [0xff, 0x00, 0x7f]
    );
    assert_eq!(
        plugin.call("tour", tour).await.expect("a tour")["visits"],
        2
    );

    // The plugin's own failure, and the host's refusal handed on by the plugin.
    let failed = plugin.call("fail", Value::Null).await;
    assert!(matches!(failed, Err(Error::Conflict(message)) if message == "on purpose"));
    let diary = plugin
        .call(
            "host",
            json!({"method": "files.read", "params": {"path": "private/diary.md"}}),
        )
        .await;
    assert!(refusal(diary).contains("outside the folders"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_that_breaks_is_started_again_then_made_to_wait() {
    let runtime = Runtime::new().expect("the runtime");
    let workspace = Workspace::new();
    let plugin = instance(&runtime, sample(), &workspace);

    assert_eq!(
        plugin.call("count", Value::Null).await.expect("a count"),
        json!(1)
    );
    let panicked = plugin.call("panic", Value::Null).await.expect_err("broken");
    assert!(
        panicked
            .to_string()
            .contains("the plugin stopped in `panic`"),
        "{panicked}"
    );
    // A new instance: it counts from the start.
    assert_eq!(
        plugin.call("count", Value::Null).await.expect("a count"),
        json!(1)
    );

    // It may not take more memory than its bound, nor all the time there is.
    let hog = plugin.call("hog", Value::Null).await.expect_err("broken");
    assert!(hog.to_string().contains("ran out of the memory"), "{hog}");
    let spin = plugin
        .call("spin", Value::Null)
        .await
        .expect_err("stopped or made to wait");
    assert!(matches!(spin, Error::Unavailable(_)));
    // Twice in a row: now it waits before it is started again.
    let waiting = plugin
        .call("count", Value::Null)
        .await
        .expect_err("waiting");
    assert!(waiting.to_string().contains("times in a row"), "{waiting}");

    plugin.stop();
    assert_eq!(
        plugin.call("count", Value::Null).await.expect("a count"),
        json!(1)
    );
}

// ---- installing and updating ----

fn store_at(dir: &Path, base: &str) -> crate::Store {
    crate::Store::open(
        &dir.join("plugins"),
        "0.8.0".parse().expect("a version"),
        Arc::new(Runtime::new().expect("the runtime")),
        crate::Source::at(base),
    )
    .expect("the store")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_is_installed_from_its_releases_after_a_yes_to_what_it_asks() {
    let (shelf, base) = github().await;
    let dir = tempfile::tempdir().expect("a folder");
    let store = store_at(dir.path(), &base);
    shelf.publish(&base, "0.1.0", &release_manifest("0.1.0"), sample(), None);

    let offer = store
        .offer("https://github.com/acme/sample-plugin", None)
        .await
        .expect("an offer");
    assert_eq!(offer.manifest.version.to_string(), "0.1.0");
    assert_eq!(offer.approval.network, ["api.example.com"]);
    assert!(offer.approval.files && offer.listed);

    // A yes to something else than what the release asks installs nothing.
    let mut narrower = offer.approval.clone();
    narrower.files = false;
    let refused = store.install(REPOSITORY, &narrower, None).await;
    assert!(matches!(refused, Err(Error::Conflict(_))));
    assert!(store.list().expect("a list").is_empty());

    let installed = store
        .install(REPOSITORY, &offer.approval, None)
        .await
        .expect("installed");
    assert_eq!(installed.record.current.to_string(), "0.1.0");
    // A reviewed plugin keeps itself up to date.
    assert!(installed.record.listed && installed.record.automatic);
    assert_eq!(store.list().expect("a list").len(), 1);
    let again = store.install(REPOSITORY, &offer.approval, None).await;
    assert!(matches!(again, Err(Error::Conflict(_))));

    // What was installed runs.
    let (manifest, module) = store.module("sample").expect("its module");
    let workspace = Workspace::new();
    let calls = HostCalls::for_tests(&manifest, workspace, limits()).expect("the host");
    let plugin = Instance::new(store.runtime(), module, calls);
    assert_eq!(
        plugin.call("echo", json!("hi")).await.expect("an echo"),
        json!("hi")
    );

    store.remove("sample").await.expect("removed");
    assert!(store.list().expect("a list").is_empty());
    assert!(matches!(store.module("sample"), Err(Error::NotFound(_))));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_release_that_cannot_be_trusted_is_not_installed() {
    let dir = tempfile::tempdir().expect("a folder");
    let try_install = |change: fn(&Shelf, &str)| {
        let dir = dir.path().to_owned();
        async move {
            let (shelf, base) = github().await;
            change(&shelf, &base);
            let store = store_at(&dir, &base);
            let refused = match store.offer(REPOSITORY, None).await {
                Ok(offer) => store
                    .install(REPOSITORY, &offer.approval, None)
                    .await
                    .expect_err("refused")
                    .to_string(),
                Err(e) => e.to_string(),
            };
            assert!(
                store.list().expect("a list").is_empty(),
                "nothing is installed"
            );
            refused
        }
    };

    // The module is not the one the checksums vouch for.
    let swapped = try_install(|shelf, base| {
        let manifest = release_manifest("0.1.0");
        let sums = sums_of(&[
            ("plugin.toml", manifest.as_bytes()),
            ("plugin.wasm", b"another module"),
        ]);
        shelf.publish(base, "0.1.0", &manifest, sample(), Some(sums));
    })
    .await;
    assert!(swapped.contains("not what SHA256SUMS says"), "{swapped}");

    // Vouched for, but not a plugin.
    let garbage = try_install(|shelf, base| {
        shelf.publish(
            base,
            "0.1.0",
            &release_manifest("0.1.0"),
            b"not a module",
            None,
        );
    })
    .await;
    assert!(garbage.contains("not WebAssembly"), "{garbage}");

    // A manifest of another repository, and one of another version than its tag.
    let foreign = try_install(|shelf, base| {
        let manifest = release_manifest("0.1.0").replace(REPOSITORY, "someone/else");
        shelf.publish(base, "0.1.0", &manifest, sample(), None);
    })
    .await;
    assert!(
        foreign.contains("names the repository someone/else"),
        "{foreign}"
    );
    let mislabeled = try_install(|shelf, base| {
        shelf.publish(base, "0.2.0", &release_manifest("0.1.0"), sample(), None);
    })
    .await;
    assert!(mislabeled.contains("says version 0.1.0"), "{mislabeled}");

    // A file that is not on the release's own download path.
    let elsewhere = try_install(|shelf, base| {
        shelf.publish(base, "0.1.0", &release_manifest("0.1.0"), sample(), None);
        let mut releases = shelf.releases.lock().unwrap();
        releases[0]["assets"][1]["browser_download_url"] =
            json!("https://files.example.org/plugin.wasm");
    })
    .await;
    assert!(
        elsewhere.contains("not on the download path"),
        "{elsewhere}"
    );

    // Only for a newer Otake.
    let newer = try_install(|shelf, base| {
        let manifest = release_manifest("0.1.0").replace(">=0.8.0", ">=0.9.0");
        shelf.publish(base, "0.1.0", &manifest, sample(), None);
    })
    .await;
    assert!(
        newer.contains("needs Otake >=0.9.0; this is Otake 0.8.0"),
        "{newer}"
    );

    // A repository nobody can see.
    let (_, base) = github().await;
    let hidden = store_at(dir.path(), &base)
        .offer("acme/private", None)
        .await;
    assert!(
        matches!(hidden, Err(Error::NotFound(message)) if message.contains("no public repository"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn updates_keep_the_way_back_and_wait_when_they_ask_for_more() {
    let (shelf, base) = github().await;
    let dir = tempfile::tempdir().expect("a folder");
    let store = store_at(dir.path(), &base);
    let version_dir = |version: &str| dir.path().join("plugins/sample").join(version);
    shelf.publish(&base, "0.1.0", &release_manifest("0.1.0"), sample(), None);
    let offer = store.offer(REPOSITORY, None).await.expect("an offer");
    store
        .install(REPOSITORY, &offer.approval, None)
        .await
        .expect("installed");
    assert!(store
        .check("sample")
        .await
        .expect("checked")
        .record
        .available
        .is_none());

    // A newer release that asks for nothing new goes in on request.
    shelf.publish(&base, "0.2.0", &release_manifest("0.2.0"), sample(), None);
    let seen = store
        .check("sample")
        .await
        .expect("checked")
        .record
        .available
        .expect("an update");
    assert_eq!(seen.version.to_string(), "0.2.0");
    assert!(!seen.asks_more);
    let updated = store.update("sample", None).await.expect("updated").record;
    assert_eq!(updated.current.to_string(), "0.2.0");
    assert_eq!(updated.previous.expect("the way back").to_string(), "0.1.0");

    // One for a newer Otake is not offered, and the reason is kept.
    let future = release_manifest("0.3.0").replace(">=0.8.0", ">=0.9.0");
    shelf.publish(&base, "0.3.0", &future, sample(), None);
    let held = store.check("sample").await.expect("checked").record;
    assert!(held.available.is_none());
    assert!(held.note.expect("a reason").contains("needs Otake >=0.9.0"));

    // One that asks for another host waits for a yes.
    let wider = release_manifest("0.2.1").replace(
        r#"network = ["api.example.com"]"#,
        r#"network = ["api.example.com", "files.example.com"]"#,
    );
    shelf.publish(&base, "0.2.1", &wider, sample(), None);
    let waiting = store
        .check("sample")
        .await
        .expect("checked")
        .record
        .available
        .expect("an update");
    assert!(waiting.asks_more);
    let refused = store.update("sample", None).await;
    assert!(matches!(refused, Err(Error::Conflict(message)) if message.contains("asks for more")));
    assert_eq!(
        store
            .get("sample")
            .expect("installed")
            .record
            .current
            .to_string(),
        "0.2.0"
    );
    let updated = store
        .update("sample", Some(&waiting.approval))
        .await
        .expect("updated")
        .record;
    assert_eq!(updated.current.to_string(), "0.2.1");
    assert_eq!(updated.approved.network.len(), 2);
    // One version back is kept, not every version.
    assert!(version_dir("0.2.0").is_dir() && !version_dir("0.1.0").exists());

    // Back to the version before; the one left is not offered again.
    let back = store.back("sample").await.expect("went back");
    assert_eq!(back.record.current.to_string(), "0.2.0");
    assert_eq!(back.record.approved.network, ["api.example.com"]);
    assert!(store
        .check("sample")
        .await
        .expect("checked")
        .record
        .available
        .is_none());

    // A release whose module does not load leaves the running version alone.
    shelf.publish(
        &base,
        "0.2.2",
        &release_manifest("0.2.2"),
        b"not a module",
        None,
    );
    let failed = store
        .update("sample", None)
        .await
        .expect_err("not installed");
    assert!(failed.to_string().contains("not WebAssembly"), "{failed}");
    let kept = store.get("sample").expect("installed").record;
    assert_eq!(kept.current.to_string(), "0.2.0");
    assert!(kept
        .note
        .expect("what went wrong")
        .contains("Version 0.2.2 was not installed"));
    assert!(store.module("sample").is_ok());
}

/// A marketplace lists plugins with their texts and pictures. What its list says is not
/// trusted: an entry that names no plugin is left out, a text is cut, a path that is not a
/// picture of the repository is dropped, and only a picture the list names is fetched, and
/// only when its bytes are a picture.
#[tokio::test(flavor = "multi_thread")]
async fn a_marketplace_lists_plugins_with_their_pictures() {
    use crate::testing::{MARKETPLACE, PIXEL};
    let (shelf, base) = github().await;
    let dir = tempfile::tempdir().expect("a folder");
    let store = store_at(dir.path(), &base);
    shelf.list(
        MARKETPLACE,
        &json!({"name": "  Acme   plugins ", "description": "What Acme reviewed.", "plugins": [
            {
                "id": "sample", "name": "Sample", "repository": "https://github.com/acme/sample-plugin",
                "description": "Counts   things.\nQuickly.", "about": "It counts.\n\nReally.",
                "author": "Acme", "categories": ["Tools", ""], "version": "v0.1.0", "otake": ">=0.8.0",
                "icon": "plugins/sample/icon.png",
                "screenshots": ["plugins/sample/shots/one.png", "../secret.png", "plugins/sample/run.sh", "/etc/passwd.png"],
                "homepage": "javascript:alert(1)",
            },
            // The second entry of one id, one without a repository, and one with a bad id.
            {"id": "sample", "name": "Another", "repository": "acme/other"},
            {"id": "lost", "name": "Lost"},
            {"id": "Bad Id", "name": "Bad", "repository": "acme/bad"},
            {"id": "plain", "name": "Plain", "repository": "acme/plain", "version": "soon", "icon": "icon.svg"},
        ]}),
    );
    shelf.put(MARKETPLACE, "plugins/sample/icon.png", PIXEL);
    shelf.put(
        MARKETPLACE,
        "plugins/sample/shots/one.png",
        b"<html>not a picture</html>",
    );

    let catalogs = store.catalogs(false).await;
    assert_eq!(catalogs.len(), 1);
    let own = &catalogs[0];
    assert_eq!(
        (own.id.as_str(), own.name.as_str()),
        ("official", "Acme plugins")
    );
    assert!(own.official && !own.private && own.error.is_none());
    let ids: Vec<&str> = own.plugins.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["sample", "plain"]);
    let sample_listed = &own.plugins[0];
    assert_eq!(sample_listed.repository, REPOSITORY);
    assert_eq!(sample_listed.description, "Counts things. Quickly.");
    assert_eq!(sample_listed.about, "It counts.\n\nReally.");
    assert_eq!(sample_listed.categories, ["tools"]);
    assert_eq!(sample_listed.version.as_deref(), Some("0.1.0"));
    assert_eq!(
        sample_listed.icon.as_deref(),
        Some("plugins/sample/icon.png")
    );
    assert_eq!(sample_listed.screenshots, ["plugins/sample/shots/one.png"]);
    assert_eq!(sample_listed.homepage, None);
    let plain = &own.plugins[1];
    assert!(plain.version.is_none() && plain.icon.is_none());

    let icon = store
        .picture("official", "plugins/sample/icon.png")
        .await
        .expect("the icon");
    assert_eq!((icon.kind, &*icon.bytes), ("image/png", PIXEL));
    // Bytes that are no picture are not given out as one.
    let fake = store
        .picture("official", "plugins/sample/shots/one.png")
        .await;
    assert!(matches!(fake, Err(Error::Invalid(_))), "{fake:?}");
    // A file of the repository that the list does not name stays where it is.
    let unnamed = store.picture("official", "index.json").await;
    assert!(matches!(unnamed, Err(Error::NotFound(_))), "{unnamed:?}");
    let nowhere = store.picture("elsewhere", "plugins/sample/icon.png").await;
    assert!(matches!(nowhere, Err(Error::NotFound(_))), "{nowhere:?}");

    // A list that cannot be read now keeps what was read, and says why.
    shelf.put(MARKETPLACE, "index.json", b"not json");
    let stale = store.catalogs(true).await;
    assert_eq!(stale[0].plugins.len(), 2);
    assert!(stale[0]
        .error
        .as_deref()
        .is_some_and(|e| e.contains("not a list of plugins")));
}

/// A marketplace that is not public is read with its token, and so are the releases of the
/// plugins it lists. The token goes with nothing else: a repository the marketplace does not
/// name is asked for without it.
#[tokio::test(flavor = "multi_thread")]
async fn a_private_marketplace_installs_private_plugins_with_its_token() {
    use crate::testing::MARKETPLACE;
    use crate::Marketplace;
    let (shelf, base) = github().await;
    let dir = tempfile::tempdir().expect("a folder");
    let store = store_at(dir.path(), &base);
    // Otake's own lists nothing; the company's own lists the sample, and both are locked.
    shelf.list(MARKETPLACE, &json!({"plugins": []}));
    shelf.list(
        "acme/internal",
        &json!({"name": "Acme internal", "plugins": [
            {"id": "sample", "name": "Sample", "repository": REPOSITORY, "icon": "sample.png"}
        ]}),
    );
    shelf.put("acme/internal", "sample.png", crate::testing::PIXEL);
    shelf.lock("acme/internal", "secret-token");
    shelf.lock(REPOSITORY, "secret-token");
    shelf.publish(&base, "0.1.0", &release_manifest("0.1.0"), sample(), None);

    // Nobody sees the plugin without the marketplace.
    let hidden = store.offer(REPOSITORY, None).await;
    assert!(matches!(hidden, Err(Error::NotFound(_))), "{hidden:?}");

    let internal = |token: &str| Marketplace {
        id: Marketplace::id_of("acme/internal"),
        repository: "acme/internal".to_owned(),
        token: Some(token.to_owned()),
    };
    assert_eq!(internal("x").id, "acme-internal");
    // A wrong token, and none at all, are told apart before anything is kept.
    let wrong = store.try_marketplace(&internal("wrong")).await;
    assert!(
        matches!(&wrong, Err(Error::Invalid(message)) if message.contains("does not accept the token")),
        "{wrong:?}"
    );
    let open = Marketplace {
        token: None,
        ..internal("x")
    };
    let closed = store.try_marketplace(&open).await;
    assert!(matches!(closed, Err(Error::NotFound(_))), "{closed:?}");

    store.set_marketplaces(vec![internal("secret-token")]);
    let catalogs = store.catalogs(false).await;
    assert_eq!(catalogs.len(), 2);
    assert!(catalogs[1].private && !catalogs[1].official);
    assert_eq!(catalogs[1].name, "Acme internal");
    let icon = store
        .picture("acme-internal", "sample.png")
        .await
        .expect("its icon");
    assert_eq!(icon.kind, "image/png");

    let offer = store
        .offer(REPOSITORY, Some("acme-internal"))
        .await
        .expect("an offer");
    assert_eq!(offer.marketplace.as_deref(), Some("acme-internal"));
    assert!(!offer.listed);
    let installed = store
        .install(REPOSITORY, &offer.approval, Some("acme-internal"))
        .await
        .expect("installed");
    assert_eq!(
        installed.record.marketplace.as_deref(),
        Some("acme-internal")
    );
    // Only Otake's own marketplace makes a plugin update by itself.
    assert!(!installed.record.listed && !installed.record.automatic);
    assert!(store.module("sample").is_ok());

    // Updates are looked for with the same token.
    shelf.publish(&base, "0.2.0", &release_manifest("0.2.0"), sample(), None);
    let seen = store.check("sample").await.expect("checked").record;
    assert_eq!(
        seen.available.expect("an update").version.to_string(),
        "0.2.0"
    );
    let updated = store.update("sample", None).await.expect("updated").record;
    assert_eq!(updated.current.to_string(), "0.2.0");

    // The marketplace taken away, its token is gone with it: the plugin stays as it is.
    store.set_marketplaces(Vec::new());
    assert_eq!(store.catalogs(false).await.len(), 1);
    let lost = store.check("sample").await;
    assert!(matches!(lost, Err(Error::NotFound(_))), "{lost:?}");
    assert!(store.module("sample").is_ok());
}

/// A plugin whose manifest asks for it reaches the workspace's chat endpoint. The key is the
/// workspace's and is put in by the host; a request that names no model gets the workspace's.
#[tokio::test]
async fn a_plugin_asks_the_workspaces_model_without_holding_its_key() {
    let workspace = Workspace::new();
    let base = service().await;
    *workspace.endpoint.lock().unwrap() = Some(format!("{base}/v1/"));
    let asking = MANIFEST.replace("files = true", "files = true\n    model = true");
    let manifest = Manifest::parse(&asking).expect("a manifest that asks for the model");
    let host = HostCalls::for_tests(&manifest, workspace.clone(), limits()).expect("the host");

    let said = |answer: Value| -> Value {
        assert_eq!(answer["status"], 200, "{answer}");
        serde_json::from_str(answer["body"].as_str().expect("a body")).expect("JSON")
    };
    let answer = host
        .handle(
            "model.request",
            json!({"path": "/images/generations", "body": {"prompt": "a cat"}}),
        )
        .await
        .expect("an answer");
    assert_eq!(
        said(answer),
        json!({"authorization": "Bearer ws-key", "model": "ws-model", "prompt": "a cat"})
    );
    let own = host
        .handle(
            "model.request",
            json!({"path": "/images/generations", "body": {"prompt": "a cat", "model": "painter"}}),
        )
        .await
        .expect("an answer");
    assert_eq!(said(own)["model"], "painter");

    let elsewhere = host
        .handle(
            "model.request",
            json!({"path": "https://elsewhere.example.org/x", "body": {}}),
        )
        .await;
    assert!(refusal(elsewhere).contains("not a path below"));
    // A plugin that did not ask is not given it.
    let plain = calls(&workspace)
        .handle(
            "model.request",
            json!({"path": "/images/generations", "body": {"prompt": "a cat"}}),
        )
        .await;
    assert!(refusal(plain).contains("does not ask for the workspace's model"));
}

/// A program reads and writes with the tools of the system: it is told where a file it may
/// read is, and hands over a file it wrote, whatever its size. A module is told neither.
#[tokio::test]
async fn a_program_is_told_where_a_file_is_and_hands_one_over() {
    let workspace = Workspace::new();
    std::fs::write(workspace.file("inbox/clip.bin"), [7u8; 10]).expect("a file");
    std::fs::write(workspace.dir.path().join("slot"), b"lent").expect("a lent file");
    let native = MANIFEST.replace("api = 1", "api = 1\n    runtime = \"native\"");
    let manifest = Manifest::parse(&native).expect("a program's manifest");
    let program = HostCalls::for_tests(&manifest, workspace.clone(), limits()).expect("the host");

    let handed = program
        .handle("files.folders", json!({}))
        .await
        .expect("the folders it was handed");
    assert_eq!(handed["folders"], json!(["inbox"]));
    let located = program
        .handle("files.locate", json!({"path": "inbox/clip.bin"}))
        .await
        .expect("a place");
    assert_eq!(
        located["file"],
        json!(workspace.file("inbox/clip.bin").to_string_lossy())
    );
    let lent = program
        .handle("files.locate", json!({"path": "@slot"}))
        .await
        .expect("the place of a lent file");
    assert_eq!(
        lent["file"],
        json!(workspace.dir.path().join("slot").to_string_lossy())
    );
    let diary = program
        .handle("files.locate", json!({"path": "private/diary.md"}))
        .await;
    assert!(refusal(diary).contains("outside the folders"));

    // Larger than a file written whole may be.
    let made = workspace.dir.path().join("made.bin");
    std::fs::write(&made, vec![1u8; 200_000]).expect("what the program wrote");
    program
        .handle(
            "files.store",
            json!({"path": "inbox/out.bin", "from": made.to_string_lossy()}),
        )
        .await
        .expect("taken into the workspace");
    let stored = std::fs::metadata(workspace.file("inbox/out.bin")).expect("the stored file");
    assert_eq!(stored.len(), 200_000);
    assert!(made.exists(), "the program keeps its file");
    let relative = program
        .handle(
            "files.store",
            json!({"path": "inbox/x.bin", "from": "made.bin"}),
        )
        .await;
    assert!(refusal(relative).contains("full path"));
    let outside = program
        .handle(
            "files.store",
            json!({"path": "private/x.bin", "from": made.to_string_lossy()}),
        )
        .await;
    assert!(refusal(outside).contains("outside the folders"));

    let module = calls(&workspace);
    let refused = module
        .handle("files.locate", json!({"path": "inbox/clip.bin"}))
        .await;
    assert!(refusal(refused).contains("a program of its own"));
}

/// A plugin that is a program of its own speaks the same messages over its pipes: it is
/// called, calls its host, fails in its own words, and is started again when it stops.
#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_that_is_a_program_speaks_the_same_messages() {
    let workspace = Workspace::new();
    let plugin = Instance::native(crate::testing::sample_native(), calls(&workspace));

    assert_eq!(
        plugin.describe().await.expect("a description").tools[0].name,
        "count"
    );
    let echoed = plugin.call("echo", json!({"text": "salam"})).await;
    assert_eq!(echoed.expect("an echo"), json!({"text": "salam"}));
    assert_eq!(
        plugin.call("count", Value::Null).await.expect("a count"),
        json!(2)
    );

    // What it asks of its host is checked as a module's is.
    plugin
        .call(
            "host",
            json!({"method": "state.set", "params": {"key": "seen", "value": 7}}),
        )
        .await
        .expect("stored through the host");
    assert_eq!(workspace.state.lock().unwrap()["seen"], json!(7));
    let diary = plugin
        .call(
            "host",
            json!({"method": "files.read", "params": {"path": "private/diary.md"}}),
        )
        .await;
    assert!(refusal(diary).contains("outside the folders"));
    let failed = plugin.call("fail", Value::Null).await;
    assert!(matches!(failed, Err(Error::Conflict(message)) if message == "on purpose"));

    // A program that stops is started again; one that never answers is stopped.
    let panicked = plugin.call("panic", Value::Null).await.expect_err("broken");
    assert!(
        panicked
            .to_string()
            .contains("the plugin stopped in `panic`"),
        "{panicked}"
    );
    assert_eq!(
        plugin.call("count", Value::Null).await.expect("a count"),
        json!(1)
    );
    let spin = plugin.call("spin", Value::Null).await.expect_err("stopped");
    assert!(spin.to_string().contains("worked too long"), "{spin}");
}
