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

    /// The folder a person named by its address: a link copied from the store's own app, or
    /// the store's id of it. Answer [`Error::not_found`] when there is no such folder for
    /// this account, [`Error::invalid`] when the address names something else. A plugin
    /// whose store has no addresses leaves this as it is.
    fn find(&mut self, address: &str) -> Result<RemoteFolder> {
        let _ = address;
        Err(Error::invalid(
            "this plugin does not find a folder by its address: choose it from the list",
        ))
    }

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

    /// Gives `entry` the path `to` of the link: another folder, another name, or both. The
    /// file stays the file it was, with its id and what the store hangs on it (its address,
    /// its history, who it is shared with). Answer what the store calls it afterwards; when
    /// the store holds another version by now, answer [`Error::conflict`] and change nothing.
    /// A plugin whose store cannot do this leaves it as it is: Otake then sends the file to
    /// its new path and removes the old one.
    fn rename(&mut self, link: &Link, entry: &Entry, to: &str) -> Result<Stored> {
        let _ = (link, entry, to);
        Err(Error::not_found("this plugin does not move files"))
    }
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
        "connector.find" => {
            let address: String = field(params, "address")?;
            Ok(json!({"folder": connector.find(address.trim())?}))
        }
        "connector.rename" => {
            let (link, entry): (Link, Entry) = (field(params, "link")?, field(params, "entry")?);
            let to: String = field(params, "to")?;
            Ok(json!(connector.rename(&link, &entry, &to)?))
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
    const METHODS: [&str; 7] = [
        "connector.browse",
        "connector.find",
        "connector.list",
        "connector.fetch",
        "connector.store",
        "connector.remove",
        "connector.rename",
    ];
    METHODS
        .contains(&method)
        .then(|| answer(connector, method, params))
}
