//! Files handed to the programs of this computer: the system's viewer opens a
//! copy in a private folder of the temporary directory, and downloads are
//! saved where the user chooses, starting in the Downloads folder.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{fs, io};

use gpui_kit::prelude::*;
use gpui_kit::AsyncApp;

use crate::api::Api;
use crate::paths;

/// Copies the file at `path` of workspace `workspace` into the viewer folder
/// and opens the copy in the system's viewer. The copy is written as it
/// arrives, so a large file is not held in memory. Returns what went wrong,
/// for the person to read.
pub async fn open_copy(
    api: &Api,
    workspace: &str,
    path: &str,
    cx: &mut AsyncApp,
) -> Option<String> {
    let copy = match viewer_copy(paths::basename(path)) {
        Ok(copy) => copy,
        Err(e) => return Some(format!("The file could not be copied: {e}")),
    };
    if let Err(e) = api.save_raw(workspace, path, copy.clone()).await {
        return Some(e.message);
    }
    cx.background_spawn(async move { open_in_system_viewer(&copy) })
        .await
        .err()
        .map(|e| format!("The system viewer could not be started: {e}"))
}

/// Where a copy of a file named `name` goes to be opened in the system's
/// viewer. The folder is private to this user, so other users do not read it.
pub fn viewer_copy(name: &str) -> io::Result<PathBuf> {
    let dir = std::env::temp_dir().join("otake-viewer");
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&dir)?;
    Ok(dir.join(name))
}

/// Open the file at `path` in the system's viewer for it.
pub fn open_in_system_viewer(path: &Path) -> io::Result<()> {
    let mut command = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        let mut command = Command::new("cmd");
        command.args(["/C", "start", ""]);
        command
    } else {
        Command::new("xdg-open")
    };
    command.arg(path).status().map(|_| ())
}

/// The folder downloads start in: the Downloads folder, or the home folder
/// when the system has none.
pub fn downloads_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Save the bytes of a file named `name` in the Downloads folder, under a
/// name that is not taken yet. Returns where it went.
pub fn download(name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let path = free_path(name);
    fs::write(&path, bytes)?;
    Ok(path)
}

/// Where a file named `name` goes in the Downloads folder: its own name, or
/// the first `name (2)`, `name (3)`… that is not taken.
pub fn free_path(name: &str) -> PathBuf {
    free_name(&downloads_dir(), name)
}

/// `name`, or `name (2)`, `name (3)`… in `dir`, the first that is free.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    (2..)
        .map(|number| dir.join(format!("{stem} ({number}){extension}")))
        .find(|path| !path.exists())
        .unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_name_gets_a_number_before_the_extension() {
        let dir = std::env::temp_dir().join(format!("otake-free-name-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Notes.pdf"), b"").unwrap();
        fs::write(dir.join("Notes (2).pdf"), b"").unwrap();
        assert_eq!(free_name(&dir, "Notes.pdf"), dir.join("Notes (3).pdf"));
        assert_eq!(free_name(&dir, "Other.pdf"), dir.join("Other.pdf"));
        assert_eq!(free_name(&dir, "LICENSE"), dir.join("LICENSE"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
