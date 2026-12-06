//! Files handed to the programs of this computer: a copy in a temporary
//! folder that the system's opener shows, and downloads into the Downloads
//! folder, as a browser would save them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Open the bytes of a file named `name` in the system's viewer for it.
pub fn open_in_system_viewer(name: &str, bytes: &[u8]) -> io::Result<()> {
    let dir = std::env::temp_dir().join("otake");
    fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    fs::write(&path, bytes)?;
    let mut command = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        let mut command = Command::new("cmd");
        command.args(["/C", "start", ""]);
        command
    } else {
        Command::new("xdg-open")
    };
    command.arg(&path).status().map(|_| ())
}

/// Save the bytes of a file named `name` in the Downloads folder, under a
/// name that is not taken yet. Returns where it went.
pub fn download(name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let dir = dirs::download_dir()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "there is no Downloads folder"))?;
    let path = free_name(&dir, name);
    fs::write(&path, bytes)?;
    Ok(path)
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
