//! A plugin that is a program of its own, for plugins an admin trusted: the same messages as a
//! module in the sandbox, as JSON-RPC 2.0, one message per line, over the program's standard
//! input and output. It runs with the rights of whoever runs Otake: what it asks of the host
//! is checked as ever, what it does by itself is not.

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

use otake_core::{Error, Result};
use serde_json::{json, Value};
use tokio::runtime::Handle;

use crate::host::HostCalls;
use crate::protocol::{self, Failure};

/// Where a program finds the folder it may keep its own things in.
const DATA: &str = "OTAKE_PLUGIN_DATA";
/// The largest message either way, as for a module.
const MAX_LINE: usize = 24 * 1024 * 1024;

pub(crate) struct Process {
    child: Child,
    stdin: ChildStdin,
    /// What the program writes, line by line, read on a thread of its own.
    lines: Receiver<std::io::Result<String>>,
    next: u64,
    calls: Arc<HostCalls>,
    tokio: Handle,
    /// The longest the program may stay silent while it is asked something.
    work: Duration,
}

impl Process {
    pub(crate) fn start(program: &Path, calls: Arc<HostCalls>, tokio: Handle) -> Result<Process> {
        let mut command = Command::new(program);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            // What Otake was started with is not the plugin's to read.
            .env_clear();
        if let Some(path) = std::env::var_os("PATH") {
            command.env("PATH", path);
        }
        if let Some(folder) = program.parent() {
            command.current_dir(folder);
            // A folder of the plugin's own beside its versions: it stays across updates and
            // goes when the plugin is removed. The program makes it when it needs it.
            if let Some(home) = folder.parent() {
                command.env(DATA, home.join("data"));
            }
        }
        let mut child = command
            .spawn()
            .map_err(|e| Error::unavailable(format!("the plugin's program does not start: {e}")))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Err(Error::internal("the plugin's program has no pipes"));
        };
        let (sender, lines) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("otake-plugin-native".to_owned())
            .spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    if sender.send(line).is_err() {
                        break;
                    }
                }
            })?;
        let work = calls.limits().work;
        Ok(Process {
            child,
            stdin,
            lines,
            next: 0,
            calls,
            tokio,
            work,
        })
    }

    fn write(&mut self, message: &Value) -> Result<()> {
        let mut line = serde_json::to_vec(message).map_err(|e| Error::internal(e.to_string()))?;
        line.push(b'\n');
        self.stdin
            .write_all(&line)
            .and_then(|()| self.stdin.flush())
            .map_err(|e| Error::unavailable(format!("the plugin's program stopped: {e}")))
    }

    /// One call. The outer error means the program is broken and has to go; the inner one is
    /// the plugin's own answer.
    pub(crate) fn call(&mut self, method: &str, params: Value) -> Result<Result<Value>> {
        self.next += 1;
        let id = self.next;
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        loop {
            let line = match self.lines.recv_timeout(self.work) {
                Ok(Ok(line)) => line,
                Ok(Err(e)) => {
                    return Err(Error::unavailable(format!(
                        "the plugin's program cannot be read: {e}"
                    )))
                }
                Err(RecvTimeoutError::Timeout) => {
                    return Err(Error::unavailable(format!(
                        "the plugin worked too long in `{method}` without an answer and was stopped"
                    )))
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Error::unavailable(format!(
                        "the plugin stopped in `{method}`"
                    )))
                }
            };
            if line.len() > MAX_LINE {
                return Err(Error::internal(
                    "the plugin wrote a message that is too large",
                ));
            }
            let message: Value = serde_json::from_str(&line).map_err(|e| {
                Error::internal(format!(
                    "the plugin wrote something that is not a message: {e}"
                ))
            })?;
            // The program asks its host for something while it works on the call.
            if let Some(asked) = message.get("method").and_then(Value::as_str) {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                let calls = self.calls.clone();
                let answer = self.tokio.block_on(calls.handle(asked, params));
                let reply = match answer {
                    Ok(result) => json!({"jsonrpc": "2.0", "id": message["id"], "result": result}),
                    Err(e) => {
                        let failure = protocol::failure(&e);
                        json!({
                            "jsonrpc": "2.0",
                            "id": message["id"],
                            "error": {"code": -32000, "message": failure.message, "data": {"code": failure.code}},
                        })
                    }
                };
                self.write(&reply)?;
                continue;
            }
            if message["id"] != json!(id) {
                return Err(Error::internal(
                    "the plugin answered a call that was not made",
                ));
            }
            return Ok(match message.get("error") {
                Some(error) => Err(protocol::error(Failure {
                    code: error["data"]["code"]
                        .as_str()
                        .unwrap_or("internal")
                        .to_owned(),
                    message: error["message"].as_str().unwrap_or_default().to_owned(),
                })),
                None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
            });
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
