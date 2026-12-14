//! The messages between Otake and a plugin. A call is `{"method", "params"}`; its answer is
//! `{"ok": value}` or `{"error": {"code", "message"}}`. The same messages go both ways: Otake
//! calls the plugin (`describe`, `tool.call`, ...) and the plugin calls its host
//! (`http.request`, `state.get`, ...).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One call, in either direction.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Call {
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

/// What went wrong. `code` is one of `invalid`, `not_found`, `conflict`, `unauthorized`,
/// `unavailable` and `internal`, the classes of Otake's HTTP API; `message` is for a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub code: String,
    pub message: String,
}

impl Failure {
    fn new(code: &str, message: impl Into<String>) -> Failure {
        Failure {
            code: code.to_owned(),
            message: message.into(),
        }
    }
    /// The call or its parameters are wrong.
    pub fn invalid(message: impl Into<String>) -> Failure {
        Failure::new("invalid", message)
    }
    pub fn not_found(message: impl Into<String>) -> Failure {
        Failure::new("not_found", message)
    }
    /// What the call wanted to change was changed by someone else meanwhile.
    pub fn conflict(message: impl Into<String>) -> Failure {
        Failure::new("conflict", message)
    }
    /// The outside service does not accept the sign-in any more.
    pub fn unauthorized(message: impl Into<String>) -> Failure {
        Failure::new("unauthorized", message)
    }
    /// The outside service cannot answer right now: worth trying again later.
    pub fn unavailable(message: impl Into<String>) -> Failure {
        Failure::new("unavailable", message)
    }
    pub fn internal(message: impl Into<String>) -> Failure {
        Failure::new("internal", message)
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Failure {}

/// The answer to a call.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Answer {
    Ok(Value),
    Error(Failure),
}

impl From<Result<Value, Failure>> for Answer {
    fn from(result: Result<Value, Failure>) -> Answer {
        match result {
            Ok(value) => Answer::Ok(value),
            Err(failure) => Answer::Error(failure),
        }
    }
}

impl Answer {
    pub fn into_result(self) -> Result<Value, Failure> {
        match self {
            Answer::Ok(value) => Ok(value),
            Answer::Error(failure) => Err(failure),
        }
    }
}

/// A tool the plugin offers to the agent and to MCP clients.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub description: String,
    /// The JSON Schema of its arguments.
    #[serde(default)]
    pub schema: Value,
    /// Whether it changes something: such a tool runs only when a person applies it.
    #[serde(default)]
    pub changes: bool,
}

/// A view the plugin can fill, and where it shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    pub id: String,
    pub title: String,
    /// `settings`, `status`, `home`, `file` or `page`.
    pub place: String,
}

/// An agent the plugin brings. Otake runs it with the workspace's chat model, under its own
/// name beside the workspace's agent: its own instructions, its own tools, its own thread.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    /// Lower-case letters, digits and `_`.
    pub id: String,
    /// What a person chooses it by: "Motion video".
    pub name: String,
    /// One line saying what it is for.
    #[serde(default)]
    pub description: String,
    /// What the model is told it is and how it works, after what Otake tells every run.
    pub instructions: String,
    /// The plugin's tools it works with, by their own names. A tool named here is this
    /// agent's alone: the workspace's agent and MCP clients are not given it.
    #[serde(default)]
    pub tools: Vec<String>,
    /// Requests a person can start from.
    #[serde(default)]
    pub suggestions: Vec<String>,
}

/// What a plugin says about itself when its instance starts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Describe {
    #[serde(default)]
    pub tools: Vec<Tool>,
    #[serde(default)]
    pub views: Vec<View>,
    /// The file extensions it reads.
    #[serde(default)]
    pub processors: Vec<String>,
    #[serde(default)]
    pub agents: Vec<Agent>,
}

/// A link between a folder of a workspace and a folder of the outside store, as the plugin
/// sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub id: String,
    /// The folder of the workspace it joins; `""` is all of it. A path of a link, with this
    /// before it, is a path of the workspace.
    #[serde(default)]
    pub folder: String,
    /// What the plugin answered for the chosen folder in `connector.browse`.
    pub remote: RemoteFolder,
}

/// A folder of the outside store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteFolder {
    pub id: String,
    pub name: String,
    /// A place that only holds folders and cannot be linked itself ("Shared with me"): a
    /// person opens it and chooses a folder inside.
    #[serde(default, skip_serializing_if = "is_false")]
    pub container: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl RemoteFolder {
    /// A folder a person can link.
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            container: false,
        }
    }

    /// A place to open and choose from, which is not linked itself.
    pub fn container(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            container: true,
            ..Self::new(id, name)
        }
    }
}

/// A file of the outside store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The store's own name for the file: it stays when the file is renamed.
    pub id: String,
    /// Relative to the linked folder, `/`-separated.
    pub path: String,
    /// Anything that changes whenever the content does: a revision, an ETag, a hash.
    pub version: String,
    /// The SHA-256 of the content in hex, when the store knows it: lets Otake see that a
    /// file changed on both sides to the same content.
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub size: u64,
    /// Milliseconds since 1970.
    #[serde(default)]
    pub modified: i64,
    /// Fetched and never sent back: an export of something the store keeps in its own form.
    #[serde(default)]
    pub read_only: bool,
}

/// A file to send to the outside store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Upload {
    /// Relative to the linked folder.
    pub path: String,
    /// The file to send, for `http.upload`.
    pub from: String,
    pub size: u64,
    /// The file it replaces in the store, if it replaces one, and the version that file had.
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub base: Option<String>,
}

/// What the store calls a file after it took it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stored {
    pub id: String,
    pub version: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn answers_have_the_shape_the_two_sides_agreed_on() {
        let ok = serde_json::to_value(Answer::Ok(json!({"n": 1}))).unwrap();
        assert_eq!(ok, json!({"ok": {"n": 1}}));
        let failed =
            serde_json::to_value(Answer::from(Err(Failure::not_found("no such file")))).unwrap();
        assert_eq!(
            failed,
            json!({"error": {"code": "not_found", "message": "no such file"}})
        );
        let back: Answer =
            serde_json::from_value(json!({"error": {"code": "conflict", "message": "changed"}}))
                .unwrap();
        assert_eq!(back.into_result(), Err(Failure::conflict("changed")));
    }
}
