//! Otake's plugin host.
//!
//! A plugin is a public repository whose releases carry a manifest and a WebAssembly module.
//! This crate reads the manifest ([`Manifest`]), runs the module in a sandbox ([`Runtime`],
//! [`Instance`]) and carries out what the module asks of its host ([`HostCalls`], [`Host`]),
//! after checking it against what the plugin was allowed. The design is in
//! `docs/plans/2026-12-10-plugins-design.md`.

mod host;
mod manifest;
mod native;
pub mod protocol;
mod sandbox;
mod store;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
#[cfg(test)]
mod tests;

pub use host::{FileInfo, Host, HostCalls, Limits, ModelEndpoint, MEANT_FOR};
pub use manifest::{Approval, Auth, Kind, Manifest, OAuth, Permissions, Provides, Setting, API};
pub use sandbox::{Instance, Runtime};
pub use store::{
    clean_repository, prove, Available, Catalog, Installed, Listed, Marketplace, Offer, Picture,
    Record, Source, Store, OFFICIAL,
};
pub use wasmtime::Module;
