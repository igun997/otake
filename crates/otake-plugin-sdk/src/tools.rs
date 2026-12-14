//! Tools: what a plugin lets the workspace's agent and MCP clients do. Declare them in
//! [`Plugin::describe`](crate::Plugin::describe), implement [`Tools`], and hand the calls to
//! [`dispatch`].
//!
//! A tool that changes something says so in its declaration (`changes: true`). The agent
//! never runs such a tool: it puts it into the plan, with the line [`Tools::preview`]
//! gives, and a person applies it.

use std::cell::RefCell;

use serde::Deserialize;
use serde_json::{json, Value};

pub use crate::protocol::Tool;
use crate::{Error, Result};

/// A file that came with the request an agent of the plugin works on.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Attached {
    /// Where it is in the workspace.
    pub path: String,
    /// The name the plugin reads it by during this call (`@...`), with
    /// [`host::files`](crate::host::files).
    pub file: String,
}

thread_local! {
    static ATTACHED: RefCell<Vec<Attached>> = const { RefCell::new(Vec::new()) };
}

/// The files that came with the request, while a tool is being called for an agent of the
/// plugin. Empty in every other call.
pub fn attached() -> Vec<Attached> {
    ATTACHED.with(|attached| attached.borrow().clone())
}

pub trait Tools {
    /// Runs the tool `name` and answers what it found or did, in words a model can read.
    fn call(&mut self, name: &str, args: &Value) -> Result<String>;

    /// What a call would do, in one line for a person: "Share Report.docx with ana@example.com".
    fn preview(&mut self, name: &str, args: &Value) -> Result<String> {
        let _ = args;
        Ok(name.replace('_', " "))
    }
}

/// Answers `tool.call` and `tool.preview` with `tools`; `None` for any other method.
pub fn dispatch<T: Tools>(tools: &mut T, method: &str, params: &Value) -> Option<Result<Value>> {
    if !matches!(method, "tool.call" | "tool.preview") {
        return None;
    }
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return Some(Err(Error::invalid("the call names no tool")));
    };
    let nothing = json!({});
    let args = params.get("args").unwrap_or(&nothing);
    let said = if method == "tool.call" {
        let lent = params
            .get("attached")
            .cloned()
            .and_then(|lent| serde_json::from_value(lent).ok())
            .unwrap_or_default();
        ATTACHED.with(|attached| *attached.borrow_mut() = lent);
        let said = tools.call(name, args);
        ATTACHED.with(|attached| attached.borrow_mut().clear());
        said
    } else {
        tools.preview(name, args)
    };
    Some(said.map(|text| json!({"text": text})))
}
