//! Where a file's bytes come from for ffmpeg: the API's file route, read
//! over HTTP with the bearer token, so that seeking is an HTTP range request
//! and a remote server works the same as a local one.

use std::path::{Path, PathBuf};

/// A file of the API, as ffmpeg reads it.
#[derive(Clone)]
pub struct Source {
    url: String,
    token: String,
}

impl Source {
    pub fn new(url: String, token: String) -> Source {
        Source { url, token }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// The header ffmpeg sends with every request for the file.
    pub fn headers(&self) -> String {
        format!("Authorization: Bearer {}\r\n", self.token)
    }
}

/// ffmpeg and ffprobe, found on the PATH of this computer.
#[derive(Debug, Clone, PartialEq)]
pub struct Tools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

impl Tools {
    /// Both programs, or the name of the one that is missing.
    pub fn locate() -> Result<Tools, String> {
        let find = |name: &str| {
            find_on_path(name).ok_or_else(|| {
                format!("Playing audio and video needs {name} on this computer's PATH")
            })
        };
        Ok(Tools {
            ffmpeg: find("ffmpeg")?,
            ffprobe: find("ffprobe")?,
        })
    }
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|dir| candidates(&dir, name))
        .find(|candidate| candidate.is_file())
}

fn candidates(dir: &Path, name: &str) -> Vec<PathBuf> {
    let plain = dir.join(name);
    if cfg!(windows) {
        vec![plain.with_extension("exe"), plain]
    } else {
        vec![plain]
    }
}
