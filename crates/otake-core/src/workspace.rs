//! The workspace folder: the only place notes and attachments live.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;

use crate::kind::Kind;
use crate::{paths, Error, Result};

/// Otake's own folder inside a workspace (settings, index state, derived text, trash).
pub const DATA_DIR: &str = ".otake";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    /// Unix milliseconds.
    pub mtime: i64,
    /// The file's identity on disk (its inode): a moved file keeps it. 0 where the platform has none.
    #[serde(skip)]
    pub ino: u64,
}

#[derive(Debug, Clone)]
pub struct Workspace {
    root: PathBuf,
    name: String,
}

#[cfg(unix)]
fn inode(meta: &std::fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::ino(meta)
}

#[cfg(not(unix))]
fn inode(_: &std::fs::Metadata) -> u64 {
    0
}

fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

impl Workspace {
    /// Open an existing folder as a workspace, creating its data folder.
    pub fn open(path: &Path) -> Result<Workspace> {
        let root = path
            .canonicalize()
            .map_err(|_| Error::not_found(format!("folder not found: {}", path.display())))?;
        if !root.is_dir() {
            return Err(Error::invalid(format!("not a folder: {}", root.display())));
        }
        std::fs::create_dir_all(root.join(DATA_DIR))?;
        let name = root.file_name().map_or_else(
            || "Workspace".to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        Ok(Workspace { root, name })
    }

    /// Create `<parent>/<name>` (it may exist when empty) and open it.
    pub fn create(parent: &Path, name: &str) -> Result<Workspace> {
        let name = paths::valid_name(name)?;
        if !parent.is_dir() {
            return Err(Error::not_found(format!(
                "folder not found: {}",
                parent.display()
            )));
        }
        let root = parent.join(name);
        if root.exists() {
            let empty = root.is_dir() && std::fs::read_dir(&root)?.next().is_none();
            if !empty {
                return Err(Error::Conflict(format!(
                    "{} already exists and is not empty",
                    root.display()
                )));
            }
        } else {
            std::fs::create_dir(&root)?;
        }
        Workspace::open(&root)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn data_dir(&self) -> PathBuf {
        self.root.join(DATA_DIR)
    }

    /// Absolute path of a workspace-relative path. Refuses anything that would
    /// leave the workspace, including through a symlink.
    pub fn abs(&self, rel: &str) -> Result<PathBuf> {
        let rel = paths::normalize(rel)?;
        let abs = if rel.is_empty() {
            self.root.clone()
        } else {
            self.root.join(&rel)
        };
        let mut existing = abs.as_path();
        while !existing.exists() {
            existing = existing.parent().unwrap_or(&self.root);
        }
        if !existing.canonicalize()?.starts_with(&self.root) {
            return Err(Error::invalid("path leaves the workspace"));
        }
        Ok(abs)
    }

    fn entry(&self, rel: &str, meta: &std::fs::Metadata) -> Entry {
        let kind = if meta.is_dir() {
            Kind::Folder
        } else {
            Kind::of(rel)
        };
        Entry {
            path: rel.to_string(),
            name: paths::name(rel).to_string(),
            kind,
            size: if meta.is_dir() { 0 } else { meta.len() },
            mtime: mtime_ms(meta),
            ino: inode(meta),
        }
    }

    pub fn stat(&self, rel: &str) -> Result<Entry> {
        let rel = paths::normalize_entry(rel)?;
        let meta = std::fs::metadata(self.abs(&rel)?)
            .map_err(|_| Error::not_found(format!("not found: {rel}")))?;
        Ok(self.entry(&rel, &meta))
    }

    /// Every folder and file, sorted by path. Hidden entries and symlinks are
    /// not part of the workspace.
    pub fn scan(&self) -> Result<Vec<Entry>> {
        let mut entries = Vec::new();
        let walker = walkdir::WalkDir::new(&self.root)
            .min_depth(1)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.'));
        for item in walker {
            let Ok(item) = item else { continue };
            if item.path_is_symlink() {
                continue;
            }
            let Ok(rel) = item.path().strip_prefix(&self.root) else {
                continue;
            };
            let Some(rel) = rel.to_str() else { continue };
            let rel = rel.replace(std::path::MAIN_SEPARATOR, "/");
            let Ok(meta) = item.metadata() else { continue };
            entries.push(self.entry(&rel, &meta));
        }
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(entries)
    }

    pub fn read_text(&self, rel: &str) -> Result<String> {
        let abs = self.abs(rel)?;
        let bytes = std::fs::read(&abs).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Error::not_found(format!("not found: {rel}")),
            _ => Error::Io(e),
        })?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Write through a temporary file and a rename, so a crash never leaves
    /// half a note. Returns the new mtime.
    pub fn write_text(&self, rel: &str, content: &str) -> Result<i64> {
        self.write_bytes(rel, content.as_bytes())
    }

    /// Like [`Workspace::write_text`], for any file.
    pub fn write_bytes(&self, rel: &str, content: &[u8]) -> Result<i64> {
        let abs = self.abs(rel)?;
        let dir = abs.parent().unwrap_or(&self.root);
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!(".{}.otake-tmp", paths::name(rel)));
        std::fs::write(&tmp, content)?;
        std::fs::rename(&tmp, &abs)?;
        Ok(mtime_ms(&std::fs::metadata(&abs)?))
    }

    pub fn create_dir(&self, rel: &str) -> Result<()> {
        let abs = self.abs(&paths::normalize_entry(rel)?)?;
        if abs.is_file() {
            return Err(Error::Conflict(format!(
                "a file named {rel} already exists"
            )));
        }
        std::fs::create_dir_all(abs)?;
        Ok(())
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.abs(rel).is_ok_and(|p| p.exists())
    }

    pub fn rename(&self, from: &str, to: &str) -> Result<()> {
        let src = self.abs(from)?;
        let dst = self.abs(to)?;
        if !src.exists() {
            return Err(Error::not_found(format!("not found: {from}")));
        }
        if dst.exists() {
            return Err(Error::Conflict(format!("{to} already exists")));
        }
        if let Some(dir) = dst.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::rename(src, dst)?;
        Ok(())
    }

    /// Move an entry into the workspace's trash folder instead of deleting it.
    pub fn trash(&self, rel: &str) -> Result<()> {
        let src = self.abs(&paths::normalize_entry(rel)?)?;
        if !src.exists() {
            return Err(Error::not_found(format!("not found: {rel}")));
        }
        let trash = self.data_dir().join("trash");
        std::fs::create_dir_all(&trash)?;
        let dst = trash.join(format!("{}-{}", crate::now_ms(), paths::name(rel)));
        std::fs::rename(src, dst)?;
        Ok(())
    }

    /// `name` if free in `dir`, else `stem 1.ext`, `stem 2.ext`, ...
    pub fn unique_name(&self, dir: &str, name: &str) -> String {
        if !self.exists(&paths::join(dir, name)) {
            return name.to_string();
        }
        let stem = paths::stem(name);
        let ext = &name[stem.len()..];
        (1..)
            .map(|n| format!("{stem} {n}{ext}"))
            .find(|candidate| !self.exists(&paths::join(dir, candidate)))
            .unwrap_or_else(|| name.to_string())
    }

    /// A fresh path in the workspace's temporary folder, on the workspace's filesystem
    /// so a later rename into place is atomic.
    pub fn temp_path(&self) -> Result<PathBuf> {
        let dir = self.data_dir().join("tmp");
        std::fs::create_dir_all(&dir)?;
        Ok(dir.join(uuid::Uuid::new_v4().simple().to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::open(dir.path()).unwrap();
        (dir, workspace)
    }

    #[test]
    fn scan_skips_hidden_and_sorts() {
        let (_dir, workspace) = workspace();
        workspace.write_text("b/Note.md", "x").unwrap();
        workspace.write_text("a.md", "x").unwrap();
        std::fs::write(workspace.root().join(".secret"), "x").unwrap();
        let paths: Vec<_> = workspace
            .scan()
            .unwrap()
            .into_iter()
            .map(|e| e.path)
            .collect();
        assert_eq!(paths, ["a.md", "b", "b/Note.md"]);
    }

    #[test]
    fn abs_refuses_symlink_escape() {
        let (_dir, workspace) = workspace();
        let outside = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path(), workspace.root().join("link")).unwrap();
            assert!(workspace.abs("link/file.md").is_err());
        }
        assert!(workspace.abs("../x").is_err());
        assert!(workspace.abs("ok/new.md").is_ok());
    }

    #[test]
    fn unique_name_and_trash() {
        let (_dir, workspace) = workspace();
        workspace.write_text("pic.png", "1").unwrap();
        workspace.write_text("pic 1.png", "1").unwrap();
        assert_eq!(workspace.unique_name("", "pic.png"), "pic 2.png");
        workspace.trash("pic.png").unwrap();
        assert!(!workspace.exists("pic.png"));
        assert_eq!(
            std::fs::read_dir(workspace.data_dir().join("trash"))
                .unwrap()
                .count(),
            1
        );
    }
}
