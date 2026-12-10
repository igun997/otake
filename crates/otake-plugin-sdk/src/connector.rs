//! A connector: a plugin that keeps a folder of an outside store and a folder of a workspace
//! in step. The plugin says what the store holds and moves single files; Otake compares,
//! decides, keeps both versions of what changed on both sides, and never asks the plugin to
//! judge. Implement [`Connector`] and hand the calls to [`dispatch`].

use serde_json::{json, Value};

pub use crate::protocol::{Entry, Link, RemoteFolder, Stored, Upload};
use crate::{Error, Result};

pub trait Connector {
    /// The folders below `parent` (`None`: the top), for a person to choose one to link.
    fn browse(&mut self, parent: Option<&str>) -> Result<Vec<RemoteFolder>>;

    /// Every file below the link's folder, with a path relative to it. Keep a cursor in
    /// [`host::state`](crate::host::state) to ask the store for changes only.
    fn list(&mut self, link: &Link) -> Result<Vec<Entry>>;

    /// Fetches the content of `entry` into the file `to` with
    /// [`Request::download`](crate::host::http::Request::download).
    fn fetch(&mut self, link: &Link, entry: &Entry, to: &str) -> Result<()>;

    /// Sends the file `upload.from` with
    /// [`Request::upload`](crate::host::http::Request::upload). `upload.id` and `upload.base`
    /// name the file it replaces and the version it had; when the store holds another version
    /// by now, answer [`Error::conflict`] and change nothing.
    fn store(&mut self, link: &Link, upload: &Upload) -> Result<Stored>;

    /// Removes `entry` from the store, to its trash where it has one. When the store holds
    /// another version by now, answer [`Error::conflict`].
    fn remove(&mut self, link: &Link, entry: &Entry) -> Result<()>;
}

fn field<T: serde::de::DeserializeOwned>(params: &Value, name: &str) -> Result<T> {
    serde_json::from_value(params.get(name).cloned().unwrap_or(Value::Null))
        .map_err(|e| Error::invalid(format!("`{name}` of the call is not right: {e}")))
}

fn answer<C: Connector>(connector: &mut C, method: &str, params: &Value) -> Result<Value> {
    match method {
        "connector.browse" => {
            let parent: Option<String> = field(params, "parent")?;
            Ok(json!({"folders": connector.browse(parent.as_deref())?}))
        }
        "connector.list" => {
            let link: Link = field(params, "link")?;
            Ok(json!({"entries": connector.list(&link)?}))
        }
        "connector.fetch" => {
            let (link, entry): (Link, Entry) = (field(params, "link")?, field(params, "entry")?);
            let to: String = field(params, "to")?;
            connector.fetch(&link, &entry, &to)?;
            Ok(Value::Null)
        }
        "connector.store" => {
            let (link, upload): (Link, Upload) = (field(params, "link")?, field(params, "upload")?);
            Ok(json!(connector.store(&link, &upload)?))
        }
        _ => {
            let (link, entry): (Link, Entry) = (field(params, "link")?, field(params, "entry")?);
            connector.remove(&link, &entry)?;
            Ok(Value::Null)
        }
    }
}

/// Answers the `connector.*` calls with `connector`; `None` for any other method.
pub fn dispatch<C: Connector>(
    connector: &mut C,
    method: &str,
    params: &Value,
) -> Option<Result<Value>> {
    const METHODS: [&str; 5] = [
        "connector.browse",
        "connector.list",
        "connector.fetch",
        "connector.store",
        "connector.remove",
    ];
    METHODS
        .contains(&method)
        .then(|| answer(connector, method, params))
}
