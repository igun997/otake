//! A plugin as a program of its own, for plugins that cannot be a WebAssembly module (they
//! need a library of the system, or a device). An admin has to trust such a plugin: it runs
//! outside the sandbox. It speaks the same messages, as JSON-RPC 2.0, one per line, over its
//! standard input and output:
//!
//! ```ignore
//! fn main() {
//!     otake_plugin_sdk::native::serve::<MyPlugin>();
//! }
//! ```

use std::io::{BufRead as _, Write as _};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde_json::{json, Value};

use crate::{Error, Plugin, Result};

/// Whether this process is a plugin serving Otake over its standard input and output.
static SERVING: AtomicBool = AtomicBool::new(false);
static NEXT: AtomicU64 = AtomicU64::new(0);

pub(crate) fn serving() -> bool {
    SERVING.load(Ordering::Relaxed)
}

fn write(message: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{message}");
    let _ = out.flush();
}

fn read() -> Option<Value> {
    let mut line = String::new();
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(read) if read > 0 => serde_json::from_str(&line).ok(),
        _ => None,
    }
}

fn failure(error: &Value) -> Error {
    Error {
        code: error["data"]["code"]
            .as_str()
            .unwrap_or("internal")
            .to_owned(),
        message: error["message"].as_str().unwrap_or_default().to_owned(),
    }
}

/// One call to the host: asked on standard output, answered on standard input.
pub(crate) fn call_host(method: &str, params: Value) -> Result<Value> {
    let id = format!("h{}", NEXT.fetch_add(1, Ordering::Relaxed));
    write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
    // The host answers this call before it says anything else.
    let Some(answer) = read() else {
        return Err(Error::internal("the host is gone"));
    };
    match answer.get("error") {
        Some(error) => Err(failure(error)),
        None => Ok(answer.get("result").cloned().unwrap_or(Value::Null)),
    }
}

/// A folder of the plugin's own on the machine, for what it keeps between calls (projects,
/// downloads, caches). It stays across updates and goes when the plugin is removed. It is one
/// folder for every workspace, and it may not be there yet. `None` when the program was not
/// started by Otake 0.14.0 or later.
pub fn data() -> Option<std::path::PathBuf> {
    std::env::var_os("OTAKE_PLUGIN_DATA").map(std::path::PathBuf::from)
}

/// Answers Otake's calls until Otake closes the pipe.
pub fn serve<P: Plugin>() {
    SERVING.store(true, Ordering::Relaxed);
    let mut plugin = P::default();
    while let Some(message) = read() {
        let method = message["method"].as_str().unwrap_or_default();
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let answered = if method == "describe" {
            plugin.describe().and_then(|described| {
                serde_json::to_value(described).map_err(|e| Error::internal(e.to_string()))
            })
        } else {
            plugin.call(method, params)
        };
        write(&match answered {
            Ok(result) => json!({"jsonrpc": "2.0", "id": message["id"], "result": result}),
            Err(e) => json!({
                "jsonrpc": "2.0",
                "id": message["id"],
                "error": {"code": -32000, "message": e.message, "data": {"code": e.code}},
            }),
        });
    }
}
