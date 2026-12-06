//! Workspace-relative paths: `/`-separated, no leading slash, no `.`/`..`, no
//! hidden components. `""` is the workspace root.

use crate::{Error, Result};

/// Validate and normalize a workspace-relative path coming from outside.
pub fn normalize(rel: &str) -> Result<String> {
    if rel.contains('\0') || rel.contains('\\') {
        return Err(Error::invalid("path contains an invalid character"));
    }
    let mut parts = Vec::new();
    for part in rel.split('/') {
        if part.is_empty() {
            continue;
        }
        if part == "." || part == ".." {
            return Err(Error::invalid("path must not contain '.' or '..'"));
        }
        if part.starts_with('.') {
            return Err(Error::invalid(
                "hidden files and folders are not part of the workspace",
            ));
        }
        parts.push(part);
    }
    Ok(parts.join("/"))
}

/// Like [`normalize`], but the root itself is refused.
pub fn normalize_entry(rel: &str) -> Result<String> {
    let path = normalize(rel)?;
    if path.is_empty() {
        return Err(Error::invalid("a path inside the workspace is required"));
    }
    Ok(path)
}

/// A single file or folder name typed by a user.
pub fn valid_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\', '\0']) {
        return Err(Error::invalid("invalid name"));
    }
    Ok(name)
}

pub fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn parent(path: &str) -> &str {
    path.rfind('/').map_or("", |i| &path[..i])
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// Lowercased extension without the dot, `""` when there is none.
pub fn ext(path: &str) -> String {
    let name = name(path);
    match name.rfind('.') {
        Some(i) if i > 0 => name[i + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// File name without its last extension.
pub fn stem(path: &str) -> &str {
    let name = name(path);
    match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    }
}

/// `path` without a trailing `.md`.
pub fn strip_md(path: &str) -> &str {
    path.strip_suffix(".md").unwrap_or(path)
}

/// Relative path from the folder `from_dir` to the file `to`, both workspace-relative.
pub fn relative(from_dir: &str, to: &str) -> String {
    let from: Vec<&str> = from_dir.split('/').filter(|p| !p.is_empty()).collect();
    let to_parts: Vec<&str> = to.split('/').collect();
    let common = from
        .iter()
        .zip(to_parts.iter())
        .take_while(|(a, b)| a == b)
        .count()
        .min(to_parts.len().saturating_sub(1));
    let mut out: Vec<&str> = vec![".."; from.len() - common];
    out.extend(&to_parts[common..]);
    out.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_refuses_escapes_and_hidden() {
        assert_eq!(normalize("a//b/").unwrap(), "a/b");
        assert_eq!(normalize("").unwrap(), "");
        assert!(normalize("../x").is_err());
        assert!(normalize("a/../x").is_err());
        assert!(normalize(".otake/config.toml").is_err());
        assert!(normalize("a\\b").is_err());
        assert!(normalize_entry("/").is_err());
    }

    #[test]
    fn relative_paths() {
        assert_eq!(relative("a/b", "a/c/n.md"), "../c/n.md");
        assert_eq!(relative("", "x/n.md"), "x/n.md");
        assert_eq!(relative("a", "a/n.md"), "n.md");
        assert_eq!(relative("a/b", "n.md"), "../../n.md");
    }

    #[test]
    fn name_parts() {
        assert_eq!(ext("a/B.PNG"), "png");
        assert_eq!(ext("a/noext"), "");
        assert_eq!(stem("a/b.tar.gz"), "b.tar");
        assert_eq!(parent("a/b/c.md"), "a/b");
        assert_eq!(parent("c.md"), "");
    }
}
