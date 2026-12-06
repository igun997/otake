//! Files handed to the programs of this computer: the system's viewer opens a
//! copy in a private folder of the temporary directory, and downloads are
//! saved where the user chooses, starting in the Downloads folder.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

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
