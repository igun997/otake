//! Where ffmpeg reads a file from: the relay of this process, which serves the
//! file of the API with the token. See `relay` for why the token stays here.

use std::path::PathBuf;
use std::sync::Arc;

use super::relay::{self, Lease};
use crate::api::Api;

/// A file ffmpeg reads. Clones share the lease, so the relay serves the file
/// until the last of them is dropped.
#[derive(Clone)]
pub struct Source {
    lease: Arc<Lease>,
}

impl Source {
    /// The file `path` of `workspace`, as the API serves it.
    pub fn open(api: &Api, workspace: &str, path: &str) -> Result<Source, String> {
        relay::lease(api, workspace, path).map(|lease| Source {
            lease: Arc::new(lease),
        })
    }

    pub fn url(&self) -> &str {
        self.lease.url()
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

fn candidates(dir: &std::path::Path, name: &str) -> Vec<PathBuf> {
    let plain = dir.join(name);
    if cfg!(windows) {
        vec![plain.with_extension("exe"), plain]
    } else {
        vec![plain]
    }
}
