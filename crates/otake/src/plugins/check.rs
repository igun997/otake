//! `otake plugin test`: a plugin checked as an installation checks it before installing, and
//! then run against the fixtures its repository provides.
//!
//! A fixture is a JSON file: what the workspace holds, the answers the outside service gave
//! when they were recorded, the calls Otake makes, and what has to come of them. The plugin
//! runs in the real sandbox with the real host; only the network is replaced, so a test needs
//! no account and nothing leaves the machine.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use otake_core::{paths, Error, Result};
use otake_plugin::{
    FileInfo, Host, HostCalls, Instance, Kind, Limits, Manifest, Module, Runtime, MEANT_FOR,
};
use serde::Deserialize;
use serde_json::Value;

use crate::storage::lock;

/// One answer of the outside service, as it was recorded.
#[derive(Debug, Clone, Deserialize)]
struct Exchange {
    request: Asked,
    response: Answered,
}

#[derive(Debug, Clone, Deserialize)]
struct Asked {
    method: String,
    url: String,
    /// What the body has to be, when the fixture says: text, or JSON compared as JSON.
    #[serde(default)]
    body: Option<Value>,
    /// Headers the request has to carry, names in lower case.
    #[serde(default)]
    headers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
struct Answered {
    #[serde(default = "ok")]
    status: u16,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    /// Text as it is; anything else as JSON.
    #[serde(default)]
    body: Value,
    #[serde(default)]
    body_base64: Option<String>,
}

fn ok() -> u16 {
    200
}

/// A call Otake makes, and what has to come of it.
#[derive(Debug, Clone, Deserialize)]
struct Called {
    method: String,
    #[serde(default)]
    params: Value,
    /// What the answer has to hold: every key named here, with this value.
    #[serde(default)]
    answer: Option<Value>,
    /// The class of the failure the call has to end in: `invalid`, `not_found`, `conflict`,
    /// `unavailable` or `internal`.
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct After {
    /// Files of the workspace and their content.
    files: BTreeMap<String, String>,
    /// Files handed over for a transfer and their content.
    lent: BTreeMap<String, String>,
    /// What the plugin's store has to hold.
    state: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Fixture {
    name: String,
    settings: BTreeMap<String, String>,
    state: BTreeMap<String, Value>,
    /// Files of the workspace, all of which the plugin is handed.
    files: BTreeMap<String, String>,
    /// Files handed over for one transfer each, by the name after the `@`.
    lent: BTreeMap<String, String>,
    http: Vec<Exchange>,
    calls: Vec<Called>,
    after: After,
}

// ----- the recorded service ----------------------------------------------

#[derive(Default)]
struct Record {
    exchanges: Mutex<Vec<(Exchange, bool)>>,
    /// Requests nothing was recorded for.
    strangers: Mutex<Vec<String>>,
}

fn same_body(expected: &Value, sent: &[u8]) -> bool {
    match expected {
        Value::String(text) => text.as_bytes() == sent,
        other => serde_json::from_slice::<Value>(sent).is_ok_and(|sent| sent == *other),
    }
}

async fn replay(
    State(record): State<Arc<Record>>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let url = header(MEANT_FOR).unwrap_or_default().to_owned();
    let found = {
        let mut exchanges = lock(&record.exchanges);
        let position = exchanges.iter().position(|(exchange, used)| {
            let asked = &exchange.request;
            !used
                && asked.method == method.as_str()
                && asked.url == url
                && asked
                    .body
                    .as_ref()
                    .is_none_or(|expected| same_body(expected, &body))
                && asked
                    .headers
                    .iter()
                    .all(|(name, value)| header(name) == Some(value.as_str()))
        });
        position.map(|at| {
            exchanges[at].1 = true;
            exchanges[at].0.response.clone()
        })
    };
    let Some(answer) = found else {
        lock(&record.strangers).push(format!("{method} {url}"));
        return (
            StatusCode::NOT_IMPLEMENTED,
            "nothing was recorded for this request",
        )
            .into_response();
    };
    let (body, json) = match (&answer.body_base64, &answer.body) {
        (Some(encoded), _) => (
            base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .unwrap_or_default(),
            false,
        ),
        (None, Value::Null) => (Vec::new(), false),
        (None, Value::String(text)) => (text.clone().into_bytes(), false),
        (None, other) => (other.to_string().into_bytes(), true),
    };
    let mut response = Response::new(axum::body::Body::from(body));
    *response.status_mut() = StatusCode::from_u16(answer.status).unwrap_or(StatusCode::OK);
    if json {
        response.headers_mut().insert(
            axum::http::header::CONTENT_TYPE,
            axum::http::HeaderValue::from_static("application/json"),
        );
    }
    for (name, value) in &answer.headers {
        if let (Ok(name), Ok(value)) = (
            axum::http::HeaderName::from_bytes(name.as_bytes()),
            axum::http::HeaderValue::from_str(value),
        ) {
            response.headers_mut().insert(name, value);
        }
    }
    response
}

// ----- the workspace of a fixture -----------------------------------------

struct Bench {
    dir: tempfile::TempDir,
    settings: BTreeMap<String, String>,
    secrets: Vec<String>,
    state: Mutex<BTreeMap<String, Value>>,
    staged: AtomicU64,
}

impl Bench {
    fn file(&self, path: &str) -> PathBuf {
        self.dir.path().join("workspace").join(path)
    }

    fn lent(&self, handle: &str) -> PathBuf {
        self.dir.path().join("lent").join(handle)
    }

    fn info(path: &str, meta: &std::fs::Metadata) -> FileInfo {
        FileInfo {
            path: path.to_owned(),
            folder: meta.is_dir(),
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified: 0,
        }
    }
}

#[async_trait]
impl Host for Bench {
    fn granted(&self, _: &str) -> bool {
        true
    }
    fn setting(&self, key: &str) -> Option<String> {
        self.settings
            .get(key)
            .filter(|_| !self.secrets.iter().any(|secret| secret == key))
            .cloned()
    }
    fn secret(&self, key: &str) -> Option<String> {
        self.settings
            .get(key)
            .filter(|_| self.secrets.iter().any(|secret| secret == key))
            .cloned()
    }
    async fn access_token(&self) -> Result<String> {
        Ok("test-token".to_owned())
    }
    async fn state_get(&self, key: &str) -> Result<Option<Value>> {
        Ok(lock(&self.state).get(key).cloned())
    }
    async fn state_set(&self, key: &str, value: Value) -> Result<()> {
        lock(&self.state).insert(key.to_owned(), value);
        Ok(())
    }
    async fn state_delete(&self, key: &str) -> Result<()> {
        lock(&self.state).remove(key);
        Ok(())
    }
    async fn list(&self, folder: &str) -> Result<Vec<FileInfo>> {
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(self.file(folder))
            .map_err(|_| Error::not_found(format!("there is no folder {folder}")))?
        {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            entries.push(Bench::info(&paths::join(folder, &name), &entry.metadata()?));
        }
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(entries)
    }
    async fn stat(&self, path: &str) -> Result<Option<FileInfo>> {
        Ok(std::fs::metadata(self.file(path))
            .ok()
            .map(|meta| Bench::info(path, &meta)))
    }
    async fn read(&self, path: &str, max: usize) -> Result<Vec<u8>> {
        let bytes = std::fs::read(self.file(path))
            .map_err(|_| Error::not_found(format!("there is no file {path}")))?;
        if bytes.len() > max {
            return Err(Error::invalid(format!("{path} is too large to read whole")));
        }
        Ok(bytes)
    }
    async fn write(&self, path: &str, bytes: Vec<u8>) -> Result<()> {
        let file = self.file(path);
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        Ok(std::fs::write(file, bytes)?)
    }
    async fn remove(&self, path: &str) -> Result<()> {
        std::fs::remove_file(self.file(path))
            .map_err(|_| Error::not_found(format!("there is no file {path}")))
    }
    async fn source(&self, path: &str) -> Result<PathBuf> {
        Ok(self.file(path))
    }
    async fn staging(&self) -> Result<PathBuf> {
        let n = self.staged.fetch_add(1, Ordering::Relaxed);
        Ok(self.dir.path().join(format!("staged-{n}")))
    }
    async fn store(&self, path: &str, staged: &Path) -> Result<()> {
        let file = self.file(path);
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        Ok(std::fs::rename(staged, file)?)
    }
    fn transfer(&self, handle: &str) -> Option<PathBuf> {
        let plain = !handle.is_empty()
            && handle
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
        plain.then(|| self.lent(handle))
    }
}

// ----- comparing ------------------------------------------------------------

/// Where `actual` does not hold what `expected` names: `None` when it holds all of it. An
/// object has to hold every key named, a list has to be as long and hold each item in its
/// place, anything else has to be equal.
fn missing(expected: &Value, actual: &Value, at: &str) -> Option<String> {
    match (expected, actual) {
        (Value::Object(wanted), Value::Object(got)) => wanted.iter().find_map(|(key, value)| {
            let here = format!("{at}.{key}");
            match got.get(key) {
                Some(found) => missing(value, found, &here),
                None => Some(format!("{here} is not there")),
            }
        }),
        (Value::Array(wanted), Value::Array(got)) => {
            if wanted.len() != got.len() {
                return Some(format!(
                    "{at} has {} items, not {}",
                    got.len(),
                    wanted.len()
                ));
            }
            wanted
                .iter()
                .zip(got)
                .enumerate()
                .find_map(|(index, (value, found))| {
                    missing(value, found, &format!("{at}[{index}]"))
                })
        }
        _ if expected == actual => None,
        _ => Some(format!("{at} is {actual}, not {expected}")),
    }
}

fn class(error: &Error) -> String {
    otake_plugin::protocol::failure(error).code
}

// ----- running --------------------------------------------------------------

/// Runs one fixture. `Err` says what was not as the fixture says.
async fn run_fixture(
    runtime: &Runtime,
    manifest: &Manifest,
    module: &Module,
    fixture: Fixture,
) -> std::result::Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let bench = Arc::new(Bench {
        dir,
        settings: fixture.settings,
        secrets: manifest
            .settings
            .iter()
            .filter(|setting| setting.secret)
            .map(|setting| setting.key.clone())
            .collect(),
        state: Mutex::new(fixture.state),
        staged: AtomicU64::new(0),
    });
    let write = |file: PathBuf, content: &str| -> std::result::Result<(), String> {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        std::fs::write(file, content).map_err(|e| e.to_string())
    };
    std::fs::create_dir_all(bench.file("")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(bench.lent("")).map_err(|e| e.to_string())?;
    for (path, content) in &fixture.files {
        let path = paths::normalize_entry(path).map_err(|e| format!("files: {path}: {e}"))?;
        write(bench.file(&path), content)?;
    }
    for (handle, content) in &fixture.lent {
        if bench.transfer(handle).is_none() {
            return Err(format!("lent: `{handle}` is not a plain name"));
        }
        write(bench.lent(handle), content)?;
    }

    let record = Arc::new(Record {
        exchanges: Mutex::new(
            fixture
                .http
                .into_iter()
                .map(|exchange| (exchange, false))
                .collect(),
        ),
        strangers: Mutex::default(),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| e.to_string())?;
    let service = format!(
        "http://{}",
        listener.local_addr().map_err(|e| e.to_string())?
    );
    let app = axum::Router::new()
        .fallback(replay)
        .with_state(record.clone());
    let serving = tokio::spawn(async move { axum::serve(listener, app).await });

    let calls = HostCalls::rerouted(manifest, bench.clone(), Limits::default(), &service)
        .map_err(|e| e.to_string())?;
    let instance = Instance::new(runtime, module.clone(), calls);
    let mut wrong = Vec::new();
    for (index, call) in fixture.calls.iter().enumerate() {
        let here = format!("call {} ({})", index + 1, call.method);
        match (
            instance.call(&call.method, call.params.clone()).await,
            &call.error,
        ) {
            (Ok(answer), None) => {
                if let Some(expected) = &call.answer {
                    if let Some(difference) = missing(expected, &answer, "answer") {
                        wrong.push(format!("{here}: {difference}"));
                    }
                }
            }
            (Ok(answer), Some(expected)) => {
                wrong.push(format!(
                    "{here}: answered {answer}, where a failure `{expected}` was expected"
                ));
            }
            (Err(e), Some(expected)) if class(&e) == *expected => {}
            (Err(e), Some(expected)) => {
                wrong.push(format!(
                    "{here}: failed as `{}` ({e}), not as `{expected}`",
                    class(&e)
                ));
            }
            (Err(e), None) => wrong.push(format!("{here}: failed as `{}`: {e}", class(&e))),
        }
    }
    serving.abort();

    for stranger in lock(&record.strangers).iter() {
        wrong.push(format!(
            "asked for something that was not recorded: {stranger}"
        ));
    }
    for (exchange, used) in lock(&record.exchanges).iter() {
        if !used {
            wrong.push(format!(
                "recorded and never asked for: {} {}",
                exchange.request.method, exchange.request.url
            ));
        }
    }
    let holds = |what: &str, file: PathBuf, expected: &str| match std::fs::read(&file) {
        Ok(bytes) if bytes == expected.as_bytes() => None,
        Ok(bytes) => Some(format!(
            "{what} holds {:?}, not {expected:?}",
            String::from_utf8_lossy(&bytes)
        )),
        Err(_) => Some(format!("{what} is not there")),
    };
    for (path, expected) in &fixture.after.files {
        wrong.extend(holds(path, bench.file(path), expected));
    }
    for (handle, expected) in &fixture.after.lent {
        wrong.extend(holds(&format!("@{handle}"), bench.lent(handle), expected));
    }
    let state = Value::Object(lock(&bench.state).clone().into_iter().collect());
    let expected = Value::Object(fixture.after.state.into_iter().collect());
    wrong.extend(missing(&expected, &state, "state"));

    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n    "))
    }
}

/// The fixtures of a folder: its `.json` files, by name.
fn fixtures_in(folder: &Path) -> std::result::Result<Vec<(String, Fixture)>, String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .map_err(|e| format!("{}: {e}", folder.display()))?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|file| {
            let name = file
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let text = std::fs::read_to_string(&file).map_err(|e| format!("{name}: {e}"))?;
            let mut fixture: Fixture =
                serde_json::from_str(&text).map_err(|e| format!("{name}: {e}"))?;
            if fixture.name.is_empty() {
                fixture.name = name.trim_end_matches(".json").to_owned();
            }
            Ok((name, fixture))
        })
        .collect()
}

/// `otake plugin test <dir>`: checks the plugin in `dir` (`plugin.toml` and `plugin.wasm`) as
/// installing checks it, then runs the fixtures of `fixtures`. Prints what it finds; `Err`
/// when something is not right.
pub async fn test(dir: &Path, fixtures: Option<&Path>) -> std::result::Result<(), String> {
    let text = std::fs::read_to_string(dir.join("plugin.toml"))
        .map_err(|e| format!("{}: {e}", dir.join("plugin.toml").display()))?;
    let manifest = Manifest::parse(&text).map_err(|e| e.to_string())?;
    let otake: semver::Version = env!("CARGO_PKG_VERSION")
        .parse()
        .map_err(|e| format!("{e}"))?;
    println!("{} {} ({})", manifest.name, manifest.version, manifest.id);
    if !manifest.fits(&otake) {
        return Err(format!(
            "plugin.toml says it runs on Otake {}; this is Otake {otake}",
            manifest.otake
        ));
    }
    println!("ok  the manifest is sound and fits Otake {otake}");
    if manifest.runtime == Kind::Native {
        println!("    a program of its own is not run by this test: only its manifest was checked");
        return Ok(());
    }
    let wasm = std::fs::read(dir.join("plugin.wasm"))
        .map_err(|e| format!("{}: {e}", dir.join("plugin.wasm").display()))?;
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    let module = runtime.compile(&wasm).map_err(|e| e.to_string())?;
    let described = otake_plugin::prove(&runtime, &manifest, &module)
        .await
        .map_err(|e| e.to_string())?;
    println!(
        "ok  the module loads in the sandbox: {} tools, {} views, reads {}",
        described.tools.len(),
        described.views.len(),
        if described.processors.is_empty() {
            "no files".to_owned()
        } else {
            described.processors.join(", ")
        }
    );
    let Some(folder) = fixtures else {
        return Ok(());
    };
    let fixtures = fixtures_in(folder)?;
    let mut failed = 0;
    for (file, fixture) in fixtures {
        let name = fixture.name.clone();
        match run_fixture(&runtime, &manifest, &module, fixture).await {
            Ok(()) => println!("ok  {name}"),
            Err(why) => {
                failed += 1;
                println!("FAILED  {name} ({file})\n    {why}");
            }
        }
    }
    if failed > 0 {
        return Err(format!("{failed} of the fixtures failed"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_answer_has_to_hold_what_the_fixture_names_and_may_hold_more() {
        let actual = json!({"entries": [{"id": "1", "path": "a.md", "size": 3}], "more": false});
        assert_eq!(
            missing(&json!({"entries": [{"path": "a.md"}]}), &actual, "answer"),
            None
        );
        assert_eq!(
            missing(&json!({"entries": [{"path": "b.md"}]}), &actual, "answer").as_deref(),
            Some(r#"answer.entries[0].path is "a.md", not "b.md""#)
        );
        assert_eq!(
            missing(&json!({"entries": []}), &actual, "answer").as_deref(),
            Some("answer.entries has 1 items, not 0")
        );
        assert_eq!(
            missing(&json!({"cursor": "x"}), &actual, "answer").as_deref(),
            Some("answer.cursor is not there")
        );
    }

    /// The sample plugin against a recorded store: a list, a download into a file handed
    /// over, an upload, a request nothing was recorded for, and what has to be there after.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_plugin_is_run_against_what_was_recorded() {
        use otake_plugin::testing::{release_manifest, sample};

        let dir = tempfile::tempdir().expect("a folder");
        let manifest = release_manifest("0.1.0")
            .replace(">=0.8.0", ">=0.1.0")
            .replace("tools = true", "tools = true\nconnector = true");
        std::fs::write(dir.path().join("plugin.toml"), manifest).expect("a manifest");
        std::fs::write(dir.path().join("plugin.wasm"), sample()).expect("a module");
        let fixtures = dir.path().join("tests");
        std::fs::create_dir_all(&fixtures).expect("a folder");
        let link =
            json!({"id": "l1", "remote": {"id": "https://api.example.com", "name": "Bucket"}});
        let fixture = |calls: Value, after: Value| {
            json!({
                "lent": {"down": "", "up": "sent from here"},
                "http": [
                    {
                        "request": {"method": "GET", "url": "https://api.example.com/list"},
                        "response": {"body": {"entries": [{"id": "1", "path": "a.md", "version": "v1"}]}},
                    },
                    {
                        "request": {"method": "GET", "url": "https://api.example.com/file?path=a.md"},
                        "response": {"body": "the content"},
                    },
                    {
                        "request": {
                            "method": "PUT",
                            "url": "https://api.example.com/file?path=b.md&base=",
                            "body": "sent from here",
                        },
                        "response": {"body": {"id": "2", "version": "v2"}},
                    },
                ],
                "calls": calls,
                "after": after,
            })
        };
        let entry = json!({"id": "1", "path": "a.md", "version": "v1"});
        let good = fixture(
            json!([
                {"method": "connector.list", "params": {"link": link}, "answer": {"entries": [{"path": "a.md", "version": "v1"}]}},
                {"method": "connector.fetch", "params": {"link": link, "entry": entry, "to": "@down"}},
                {
                    "method": "connector.store",
                    "params": {"link": link, "upload": {"path": "b.md", "from": "@up", "size": 14}},
                    "answer": {"id": "2", "version": "v2"},
                },
                {"method": "tool.call", "params": {"name": "note", "args": {"path": "Notes/n.md", "text": "hi"}}},
            ]),
            json!({"lent": {"down": "the content"}, "files": {"Notes/n.md": "hi"}}),
        );
        std::fs::write(fixtures.join("store.json"), good.to_string()).expect("a fixture");
        test(dir.path(), Some(&fixtures))
            .await
            .expect("the fixture holds");

        // What does not hold is said: an answer that differs, a request that was not
        // recorded, a recorded answer nobody asked for.
        let off = fixture(
            json!([
                {"method": "connector.list", "params": {"link": link}, "answer": {"entries": [{"path": "other.md"}]}},
                {
                    "method": "connector.fetch",
                    "params": {"link": link, "entry": {"id": "9", "path": "z.md", "version": "v1"}, "to": "@down"},
                    "error": "unavailable",
                },
            ]),
            json!({}),
        );
        let fixture: Fixture = serde_json::from_value(off).expect("a fixture");
        let runtime = Runtime::new().expect("the runtime");
        let manifest = Manifest::parse(
            &std::fs::read_to_string(dir.path().join("plugin.toml")).expect("the manifest"),
        )
        .expect("sound");
        let module = runtime.compile(sample()).expect("a module");
        let why = run_fixture(&runtime, &manifest, &module, fixture)
            .await
            .expect_err("does not hold");
        assert!(
            why.contains(r#"answer.entries[0].path is "a.md", not "other.md""#),
            "{why}"
        );
        assert!(
            why.contains("not recorded: GET https://api.example.com/file?path=z.md"),
            "{why}"
        );
        assert!(
            why.contains("never asked for: PUT https://api.example.com/file?path=b.md&base="),
            "{why}"
        );
    }
}
