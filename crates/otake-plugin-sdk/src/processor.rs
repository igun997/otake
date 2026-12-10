//! File processors: a plugin that reads the text of files Otake has no reader of its own for.
//! Name the extensions in the manifest (`provides.processors`) and in
//! [`Plugin::describe`](crate::Plugin::describe), implement [`Processor`], and hand the calls
//! to [`dispatch`]. The text is kept by the file's content, indexed and searchable like the
//! text of a PDF.

use serde::Deserialize;
use serde_json::{json, Value};

use crate::{host, Error, Result};

/// A file to read. It is handed over for this one call.
#[derive(Debug, Clone, Deserialize)]
pub struct File {
    /// What `host::files` knows it by.
    pub file: String,
    pub name: String,
    /// Lower case, without the dot.
    pub extension: String,
    pub size: u64,
}

impl File {
    /// The whole content, fetched in parts. A plugin holds what it reads: mind its memory.
    pub fn read(&self) -> Result<Vec<u8>> {
        const PART: u64 = 4 * 1024 * 1024;
        let mut content = Vec::with_capacity(self.size as usize);
        let mut at = 0;
        while at < self.size {
            let end = (at + PART).min(self.size);
            content.extend(host::files::read_range(&self.file, at, end)?);
            at = end;
        }
        Ok(content)
    }
}

pub trait Processor {
    /// The text of the file, as Markdown or plain text.
    fn text(&mut self, file: &File) -> Result<String>;
}

/// Answers `process.file` with `processor`; `None` for any other method.
pub fn dispatch<P: Processor>(
    processor: &mut P,
    method: &str,
    params: &Value,
) -> Option<Result<Value>> {
    if method != "process.file" {
        return None;
    }
    let read = serde_json::from_value::<File>(params.clone())
        .map_err(|e| Error::invalid(format!("the file of the call is not right: {e}")))
        .and_then(|file| processor.text(&file));
    Some(read.map(|text| json!({"text": text})))
}
