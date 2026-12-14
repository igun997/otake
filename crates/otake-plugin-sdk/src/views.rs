//! Views: what a plugin shows in Otake. A view is data: a title, blocks, fields and actions.
//! Otake draws it, in the web app and in the native app, with the parts they have. There is
//! no HTML, CSS or script of a plugin.
//!
//! Declare the views in [`Plugin::describe`](crate::Plugin::describe) with the place each
//! shows in: `settings` (with the plugin's settings), `status` (a line where the state of
//! the workspace shows), `home` (a card on home), `file` (entries in a file's menu) or `page`
//! (a page of its own). Implement [`Views`] and hand the calls to [`dispatch`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub use crate::protocol::View;
use crate::{Error, Result};

/// One part of a view, as in the answers of Otake's agent.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Block {
    /// A paragraph of plain text.
    Text { text: String },
    /// One to four figures.
    Stats { items: Vec<Figure> },
    /// A title and at most eight rows of values.
    Bars { title: String, rows: Vec<Bar> },
    /// A title and a table of at most six columns and thirty rows.
    Table {
        title: String,
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    /// Files of the workspace, which a person can open.
    Sources { items: Vec<Source> },
    /// A video, a picture or a sound of the workspace, played where it stands.
    Media { path: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Figure {
    pub label: String,
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Bar {
    pub label: String,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Source {
    pub title: String,
    /// A path of the workspace.
    pub path: String,
}

/// Something a person fills in. `kind` is `text`, `secret`, `select`, `toggle` or `folder`
/// (a folder of the workspace).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Field {
    pub key: String,
    pub label: String,
    pub kind: String,
    /// What it holds now: text, or `true`/`false` for a toggle.
    pub value: Value,
    /// The choices of a `select`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<Choice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// One choice of a `select` field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

impl Field {
    pub fn new(kind: &str, key: &str, label: &str, value: impl Into<Value>) -> Field {
        Field {
            key: key.to_owned(),
            label: label.to_owned(),
            kind: kind.to_owned(),
            value: value.into(),
            options: Vec::new(),
            hint: None,
        }
    }
}

/// Something a person can have the plugin do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Action {
    pub id: String,
    pub label: String,
    /// Asked before it runs, when it changes something that is not undone by a click.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    /// The one action a view is mostly there for.
    pub primary: bool,
}

/// A view as it shows now.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Rendered {
    pub title: String,
    pub blocks: Vec<Block>,
    pub fields: Vec<Field>,
    pub actions: Vec<Action>,
    /// Asks Otake to read the view again after this many seconds (2 to 60) while it is on
    /// screen: for a view that shows work going on. From Otake 0.14.1 on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh: Option<u32>,
}

/// What a view is drawn or acted on with.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Context {
    /// The file of the workspace a `file` view is about.
    #[serde(default)]
    pub path: Option<String>,
    /// What the fields held when an action was taken, by key.
    #[serde(default)]
    pub values: BTreeMap<String, Value>,
}

impl Context {
    /// The text a field held, trimmed; empty when it held none.
    pub fn text(&self, key: &str) -> &str {
        self.values
            .get(key)
            .and_then(Value::as_str)
            .map_or("", str::trim)
    }

    pub fn flag(&self, key: &str) -> bool {
        self.values
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }
}

/// What came of an action: a line for the person, and the view as it shows afterwards.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Outcome {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<Rendered>,
}

pub trait Views {
    fn render(&mut self, view: &str, context: &Context) -> Result<Rendered>;

    fn action(&mut self, view: &str, action: &str, context: &Context) -> Result<Outcome> {
        let _ = context;
        Err(Error::not_found(format!("{view} has no action `{action}`")))
    }
}

/// Answers `view.render` and `view.action` with `views`; `None` for any other method.
pub fn dispatch<V: Views>(views: &mut V, method: &str, params: &Value) -> Option<Result<Value>> {
    if !matches!(method, "view.render" | "view.action") {
        return None;
    }
    let text = |name: &str| params.get(name).and_then(Value::as_str).unwrap_or_default();
    let context: Context = match serde_json::from_value(params.clone()) {
        Ok(context) => context,
        Err(e) => return Some(Err(Error::invalid(format!("the call is not right: {e}")))),
    };
    let answer = if method == "view.render" {
        views.render(text("view"), &context).map(|view| json!(view))
    } else {
        views
            .action(text("view"), text("action"), &context)
            .map(|outcome| json!(outcome))
    };
    Some(answer)
}
