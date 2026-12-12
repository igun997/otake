//! Otake: a knowledge base of plain Markdown files. This crate is the app
//! around `otake-core`: the workspaces of one machine, the HTTP API and the
//! web UI on it, access tokens, the MCP server, and the command line. The
//! `otake` program is this crate alone; the native desktop app hosts it and
//! talks to the same API.

mod agent;
mod assets;
mod browser;
pub mod cli;
mod http;
mod instance;
mod mail;
mod mcp;
mod members;
mod oauth;
mod plugins;
mod requirements;
mod running;
mod setup;
mod state;
mod storage;
pub mod update;
mod uploads;
mod vault;
mod window;
