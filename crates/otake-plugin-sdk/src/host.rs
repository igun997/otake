//! What a plugin asks its host to do. Everything here is one call across the sandbox's wall;
//! the host checks it against what the plugin was allowed and then does it.
//!
//! Outside WebAssembly (in a plugin's own unit tests) there is no host: [`testing::with_host`]
//! puts a function in its place.

use std::collections::BTreeMap;

use base64::Engine as _;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{Error, Result};

/// One call to the host by name, for what this module has no function for yet.
pub fn call(method: &str, params: Value) -> Result<Value> {
    raw::call(method, params)
}

#[cfg(target_arch = "wasm32")]
mod raw {
    use super::*;
    use crate::protocol::{Answer, Call};

    #[link(wasm_import_module = "otake")]
    extern "C" {
        fn host_call(ptr: u32, len: u32) -> u64;
    }

    pub fn call(method: &str, params: Value) -> Result<Value> {
        let request = serde_json::to_vec(&Call {
            method: method.to_owned(),
            params,
        })
        .map_err(|e| Error::internal(e.to_string()))?;
        // SAFETY: the host reads `request` during the call and keeps nothing of it; what it
        // hands back is a buffer it got from this module's `otake_alloc`, ours from here on.
        let answer = unsafe {
            let packed = host_call(request.as_ptr() as usize as u32, request.len() as u32);
            crate::abi::take((packed >> 32) as u32, packed as u32)
        };
        serde_json::from_slice::<Answer>(&answer)
            .map_err(|e| Error::internal(format!("the host's answer cannot be read: {e}")))?
            .into_result()
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod raw {
    use super::*;

    pub fn call(method: &str, params: Value) -> Result<Value> {
        // A plugin that is a program of its own asks over its standard output.
        if crate::native::serving() {
            return crate::native::call_host(method, params);
        }
        testing::HOST.with(|host| match host.borrow_mut().as_mut() {
            Some(host) => host(method, params),
            None => Err(Error::internal(
                "there is no host outside WebAssembly: wrap the test in host::testing::with_host",
            )),
        })
    }
}

/// A stand-in for the host in a plugin's unit tests.
#[cfg(not(target_arch = "wasm32"))]
pub mod testing {
    use super::*;
    use std::cell::RefCell;

    type Host = Box<dyn FnMut(&str, Value) -> Result<Value>>;

    thread_local! {
        pub(super) static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    }

    /// Runs `test` with `host` answering every call the plugin makes on this thread.
    pub fn with_host<R>(
        host: impl FnMut(&str, Value) -> Result<Value> + 'static,
        test: impl FnOnce() -> R,
    ) -> R {
        HOST.with(|slot| *slot.borrow_mut() = Some(Box::new(host)));
        let result = test();
        HOST.with(|slot| *slot.borrow_mut() = None);
        result
    }
}

/// Writes a line into Otake's log, beside the plugin's id.
pub fn log(message: impl AsRef<str>) {
    let _ = call("log", json!({"message": message.as_ref()}));
}

/// Now, in milliseconds since 1970.
pub fn now() -> i64 {
    call("time.now", Value::Null)
        .ok()
        .and_then(|value| value.as_i64())
        .unwrap_or(0)
}

/// A setting the installation's admin filled in. Secrets are not read: write
/// `${secret.key}` into the address, a header or the text of a request and the host puts
/// the value there.
pub fn setting(key: &str) -> Result<Option<String>> {
    parse(call("settings.get", json!({"key": key}))?)
}

fn parse<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value)
        .map_err(|e| Error::internal(format!("the host's answer has another shape: {e}")))
}

/// The plugin's own store for the workspace: small values by key, kept across restarts.
pub mod state {
    use super::*;

    pub fn get<T: DeserializeOwned>(key: &str) -> Result<Option<T>> {
        parse(call("state.get", json!({"key": key}))?)
    }

    pub fn set(key: &str, value: &impl Serialize) -> Result<()> {
        let value = serde_json::to_value(value).map_err(|e| Error::invalid(e.to_string()))?;
        call("state.set", json!({"key": key, "value": value})).map(drop)
    }

    pub fn delete(key: &str) -> Result<()> {
        call("state.delete", json!({"key": key})).map(drop)
    }
}

/// Requests to the hosts the plugin was allowed.
pub mod http {
    use super::*;

    /// A request. `send` answers with the whole body (up to 8 MiB each way); `download` and
    /// `upload` stream a file of any size without it passing through the plugin.
    #[derive(Debug, Clone)]
    pub struct Request {
        method: String,
        url: String,
        headers: BTreeMap<String, String>,
        body: Option<Vec<u8>>,
        auth: bool,
    }

    /// The answer to a request.
    #[derive(Debug, Clone)]
    pub struct Response {
        pub status: u16,
        /// Names in lower case.
        pub headers: BTreeMap<String, String>,
        pub body: Vec<u8>,
    }

    /// The outcome of a download. When the provider did not answer with success nothing was
    /// written and `body` holds the start of what it said.
    #[derive(Debug, Clone)]
    pub struct Download {
        pub status: u16,
        pub headers: BTreeMap<String, String>,
        pub size: u64,
        /// The SHA-256 of what was written, in hex.
        pub sha256: Option<String>,
        pub body: Vec<u8>,
    }

    #[derive(Deserialize)]
    struct Wire {
        status: u16,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        #[serde(default)]
        body: Option<String>,
        #[serde(default)]
        body_base64: Option<String>,
        #[serde(default)]
        size: u64,
        #[serde(default)]
        sha256: Option<String>,
    }

    impl Wire {
        fn body(&mut self) -> Result<Vec<u8>> {
            match (self.body.take(), self.body_base64.take()) {
                (Some(text), _) => Ok(text.into_bytes()),
                (None, Some(encoded)) => base64::engine::general_purpose::STANDARD
                    .decode(encoded)
                    .map_err(|_| Error::internal("the host's answer does not decode")),
                (None, None) => Ok(Vec::new()),
            }
        }
    }

    impl Request {
        pub fn new(method: &str, url: impl Into<String>) -> Request {
            Request {
                method: method.to_owned(),
                url: url.into(),
                headers: BTreeMap::new(),
                body: None,
                auth: false,
            }
        }
        pub fn get(url: impl Into<String>) -> Request {
            Request::new("GET", url)
        }
        pub fn post(url: impl Into<String>) -> Request {
            Request::new("POST", url)
        }
        pub fn header(mut self, name: &str, value: impl Into<String>) -> Request {
            self.headers.insert(name.to_owned(), value.into());
            self
        }
        /// Adds the access token of the sign-in Otake runs for the plugin.
        pub fn auth(mut self) -> Request {
            self.auth = true;
            self
        }
        pub fn body(mut self, bytes: impl Into<Vec<u8>>) -> Request {
            self.body = Some(bytes.into());
            self
        }
        pub fn json(self, value: &impl Serialize) -> Result<Request> {
            let bytes = serde_json::to_vec(value).map_err(|e| Error::invalid(e.to_string()))?;
            Ok(self.header("content-type", "application/json").body(bytes))
        }

        fn wire(&self) -> Value {
            let mut request = json!({
                "method": self.method,
                "url": self.url,
                "headers": self.headers,
                "auth": self.auth,
            });
            match self.body.as_deref().map(std::str::from_utf8) {
                Some(Ok(text)) => request["body"] = json!(text),
                Some(Err(_)) => {
                    request["body_base64"] = json!(base64::engine::general_purpose::STANDARD
                        .encode(self.body.as_deref().unwrap_or_default()));
                }
                None => {}
            }
            request
        }

        pub fn send(&self) -> Result<Response> {
            let mut wire: Wire = parse(call("http.request", self.wire())?)?;
            Ok(Response {
                status: wire.status,
                body: wire.body()?,
                headers: wire.headers,
            })
        }

        /// Streams the answer's body into `to`: a path in a folder the workspace handed to
        /// the plugin, or a file the host named for this transfer (`@...`).
        pub fn download(&self, to: &str) -> Result<Download> {
            let mut wire: Wire = parse(call(
                "http.download",
                json!({"request": self.wire(), "to": to}),
            )?)?;
            Ok(Download {
                status: wire.status,
                body: wire.body()?,
                headers: wire.headers,
                size: wire.size,
                sha256: wire.sha256,
            })
        }

        /// Streams the file `from` as the request's body.
        pub fn upload(&self, from: &str) -> Result<Response> {
            self.upload_part(from, None)
        }

        /// Streams the bytes `start..end` of `from` as the request's body, for uploads in
        /// parts.
        pub fn upload_range(&self, from: &str, start: u64, end: u64) -> Result<Response> {
            self.upload_part(from, Some((start, end)))
        }

        fn upload_part(&self, from: &str, range: Option<(u64, u64)>) -> Result<Response> {
            let mut wire: Wire = parse(call(
                "http.upload",
                json!({"request": self.wire(), "from": from, "range": range}),
            )?)?;
            Ok(Response {
                status: wire.status,
                body: wire.body()?,
                headers: wire.headers,
            })
        }
    }

    /// `text` as a part of an address: everything but letters, digits and `-._~` escaped.
    pub fn encode(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for byte in text.bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
                out.push(byte as char);
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
        out
    }

    impl Response {
        /// Whether the status is 2xx.
        pub fn ok(&self) -> bool {
            (200..300).contains(&self.status)
        }
        pub fn text(&self) -> String {
            String::from_utf8_lossy(&self.body).into_owned()
        }
        pub fn json<T: DeserializeOwned>(&self) -> Result<T> {
            serde_json::from_slice(&self.body).map_err(|e| {
                Error::unavailable(format!(
                    "the service's answer is not what was expected: {e}"
                ))
            })
        }
    }
}

/// The folders the workspace handed to the plugin.
/// The workspace's chat endpoint, for a plugin whose manifest asks for it
/// (`permissions.model = true`). Otake puts in the workspace's key; the plugin never holds it.
/// From Otake 0.14.1 on: an older Otake answers `not_found`.
pub mod model {
    use super::*;

    /// Posts `body` to `path` below the endpoint, such as `/images/generations`. A body that
    /// names no `model` gets the workspace's own.
    pub fn request(path: &str, body: &impl Serialize) -> Result<http::Response> {
        let body = serde_json::to_value(body).map_err(|e| Error::invalid(e.to_string()))?;
        let mut answer = call("model.request", json!({"path": path, "body": body}))?;
        let status = answer["status"].as_u64().unwrap_or(0) as u16;
        let body = match (answer["body"].take(), answer["body_base64"].take()) {
            (Value::String(text), _) => text.into_bytes(),
            (_, Value::String(encoded)) => base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|_| Error::internal("the host's answer does not decode"))?,
            _ => Vec::new(),
        };
        Ok(http::Response {
            status,
            headers: BTreeMap::new(),
            body,
        })
    }
}

pub mod files {
    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
    pub struct FileInfo {
        /// Workspace-relative, `/`-separated.
        pub path: String,
        pub folder: bool,
        pub size: u64,
        /// Milliseconds since 1970.
        pub modified: i64,
    }

    /// The folders the workspace handed to the plugin; "" is the whole workspace. Asked for
    /// from Otake 0.14.0 on.
    pub fn folders() -> Result<Vec<String>> {
        let mut answer = call("files.folders", json!({}))?;
        parse(answer["folders"].take())
    }

    /// What is directly in `folder`.
    pub fn list(folder: &str) -> Result<Vec<FileInfo>> {
        let mut answer = call("files.list", json!({"folder": folder}))?;
        parse(answer["entries"].take())
    }

    pub fn stat(path: &str) -> Result<Option<FileInfo>> {
        parse(call("files.stat", json!({"path": path}))?)
    }

    /// The whole of a file of up to 8 MiB.
    pub fn read(path: &str) -> Result<Vec<u8>> {
        decoded(call("files.read", json!({"path": path}))?)
    }

    /// The bytes `start..end` of a file the host handed over for one call (`@...`), at most
    /// 8 MiB at a time.
    pub fn read_range(path: &str, start: u64, end: u64) -> Result<Vec<u8>> {
        decoded(call(
            "files.read",
            json!({"path": path, "range": [start, end]}),
        )?)
    }

    fn decoded(answer: Value) -> Result<Vec<u8>> {
        match (answer["text"].as_str(), answer["base64"].as_str()) {
            (Some(text), _) => Ok(text.as_bytes().to_vec()),
            (None, Some(encoded)) => base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|_| Error::internal("the host's answer does not decode")),
            (None, None) => Ok(Vec::new()),
        }
    }

    pub fn write(path: &str, bytes: &[u8]) -> Result<()> {
        let params = match std::str::from_utf8(bytes) {
            Ok(text) => json!({"path": path, "text": text}),
            Err(_) => json!({
                "path": path,
                "base64": base64::engine::general_purpose::STANDARD.encode(bytes),
            }),
        };
        call("files.write", params).map(drop)
    }

    /// Moves a file to the workspace's trash.
    pub fn remove(path: &str) -> Result<()> {
        call("files.remove", json!({"path": path})).map(drop)
    }

    /// Where a file is on the machine: one in a folder the plugin was handed, or one the host
    /// handed over for this call (`@...`). Only for a plugin that is a program of its own,
    /// which reads files with the tools of the system.
    pub fn locate(path: &str) -> Result<String> {
        let mut answer = call("files.locate", json!({"path": path}))?;
        parse(answer["file"].take())
    }

    /// Takes the file `from` (a path on the machine, which the program wrote) into the
    /// workspace at `path`, whatever its size. `from` stays where it is. Only for a plugin
    /// that is a program of its own.
    pub fn store(path: &str, from: &str) -> Result<()> {
        call("files.store", json!({"path": path, "from": from})).map(drop)
    }
}
