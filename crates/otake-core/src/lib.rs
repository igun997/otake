//! Otake core.
//!
//! The workspace (a folder of Markdown notes and attachments) is the source of
//! truth. Everything that makes it a knowledge base (indexing, search by
//! meaning, similarity) is delegated to a [`adapter::KnowledgeAdapter`]; this
//! crate only keeps what a UI needs instantly and offline: the file tree and
//! the link graph.

pub mod adapter;
pub mod app;
pub mod briefing;
pub mod callvideo;
pub mod diagram;
pub mod diarize;
pub mod error;
pub mod export;
pub mod folder;
pub mod gather;
pub mod history;
pub mod index;
pub mod kind;
mod linking;
pub mod llm;
pub mod markdown;
pub mod media;
pub mod minutes;
pub mod office;
pub mod pages;
pub mod paths;
pub mod recordings;
pub mod remote;
pub mod search;
pub mod session;
pub mod settings;
pub mod sites;
pub mod soffice;
pub mod spelling;
mod sync;
pub mod terms;
pub mod whisper;
pub mod workspace;
pub mod writing;

pub use error::{Error, Result};
#[doc(hidden)]
pub use sync::retry_media_after;

/// Unix time in milliseconds.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    hex(&sha2::Sha256::digest(bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}
