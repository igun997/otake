//! Workspace paths as the API writes them: relative, `/` between the parts.

use std::cmp::Ordering;

use crate::api::{Entry, Kind};

pub fn basename(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

pub fn dirname(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

/// `folder/Name.md` without its `.md`.
pub fn strip_md(path: &str) -> &str {
    let cut = path.len().saturating_sub(3);
    match path.get(cut..) {
        Some(end) if end.eq_ignore_ascii_case(".md") => &path[..cut],
        _ => path,
    }
}

/// The title of the note at `path`: its file name without `.md`.
pub fn note_title(path: &str) -> &str {
    strip_md(basename(path))
}

/// The name shown for an entry: a note hides its `.md`, other files keep
/// their extension.
pub fn entry_name(name: &str, kind: Kind) -> &str {
    if kind == Kind::Note {
        strip_md(name)
    } else {
        name
    }
}

/// Whether `path` is `base` or lies below it.
pub fn is_within(path: &str, base: &str) -> bool {
    path == base
        || path
            .strip_prefix(base)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// `path` with the prefix `from` replaced by `to`, when it is `from` or
/// below it.
pub fn remap(path: &str, from: &str, to: &str) -> String {
    if is_within(path, from) {
        format!("{to}{}", &path[from.len()..])
    } else {
        path.to_owned()
    }
}

/// Natural, case-insensitive order: `file 2` before `file 10`.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut left, mut right) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (left.peek().copied(), right.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let number = |chars: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut digits = String::new();
                    while let Some(d) = chars.peek().filter(|c| c.is_ascii_digit()) {
                        digits.push(*d);
                        chars.next();
                    }
                    digits.trim_start_matches('0').to_owned()
                };
                let (n, m) = (number(&mut left), number(&mut right));
                let by_value = n.len().cmp(&m.len()).then_with(|| n.cmp(&m));
                if by_value != Ordering::Equal {
                    return by_value;
                }
            }
            (Some(x), Some(y)) => {
                let by_letter = x.to_lowercase().cmp(y.to_lowercase());
                if by_letter != Ordering::Equal {
                    return by_letter;
                }
                left.next();
                right.next();
            }
        }
    }
}

/// A visible row of the file tree.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeRow {
    pub path: String,
    pub name: String,
    pub kind: Kind,
    pub depth: usize,
    pub expanded: bool,
    pub has_children: bool,
}

/// The visible rows of the file tree: folders first, then natural order by
/// name; only expanded folders are walked.
pub fn tree_rows(entries: &[Entry], expanded: &dyn Fn(&str) -> bool) -> Vec<TreeRow> {
    let mut children: std::collections::HashMap<&str, Vec<&Entry>> = Default::default();
    for entry in entries {
        children
            .entry(dirname(&entry.path))
            .or_default()
            .push(entry);
    }
    for list in children.values_mut() {
        list.sort_by(|a, b| {
            (a.kind != Kind::Folder)
                .cmp(&(b.kind != Kind::Folder))
                .then_with(|| natural_cmp(&a.name, &b.name))
        });
    }
    let mut rows = Vec::new();
    let mut walk = vec![("", 0usize, 0usize)];
    // Depth first without recursion: (folder, depth, next child).
    while let Some((dir, depth, next)) = walk.pop() {
        let Some(entry) = children.get(dir).and_then(|list| list.get(next)) else {
            continue;
        };
        walk.push((dir, depth, next + 1));
        let open = entry.kind == Kind::Folder && expanded(&entry.path);
        rows.push(TreeRow {
            path: entry.path.clone(),
            name: entry_name(&entry.name, entry.kind).to_owned(),
            kind: entry.kind,
            depth,
            expanded: open,
            has_children: children.contains_key(entry.path.as_str()),
        });
        if open {
            walk.push((entry.path.as_str(), depth + 1, 0));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, kind: Kind) -> Entry {
        Entry {
            path: path.into(),
            name: basename(path).into(),
            kind,
            size: 0,
            mtime: 0,
            tables: 0,
        }
    }

    #[test]
    fn names_and_parents() {
        assert_eq!(basename("a/b/C.md"), "C.md");
        assert_eq!(dirname("a/b/C.md"), "a/b");
        assert_eq!(dirname("C.md"), "");
        assert_eq!(note_title("a/Plan.MD"), "Plan");
        assert_eq!(note_title("a/é.md"), "é");
        assert_eq!(strip_md("md"), "md");
        assert_eq!(entry_name("pic.png", Kind::Image), "pic.png");
        assert_eq!(join("", "a.md"), "a.md");
        assert_eq!(join("x", "a.md"), "x/a.md");
    }

    #[test]
    fn a_rename_is_followed_only_at_and_below_the_renamed_path() {
        assert!(is_within("Notes/a.md", "Notes"));
        assert!(is_within("Notes", "Notes"));
        assert!(!is_within("Notes2/a.md", "Notes"));
        assert_eq!(remap("Notes/a.md", "Notes", "Docs"), "Docs/a.md");
        assert_eq!(remap("Notes2/a.md", "Notes", "Docs"), "Notes2/a.md");
    }

    #[test]
    fn numbers_in_names_sort_by_value() {
        let mut names = vec!["file 10", "File 2", "file 1", "Zed", "alpha", "file 02b"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            vec!["alpha", "file 1", "File 2", "file 02b", "file 10", "Zed"]
        );
    }

    #[test]
    fn the_tree_lists_folders_first_and_walks_only_open_ones() {
        let entries = [
            entry("Welcome.md", Kind::Note),
            entry("Notes", Kind::Folder),
            entry("Notes/b.md", Kind::Note),
            entry("Notes/a 10.md", Kind::Note),
            entry("Notes/a 2.md", Kind::Note),
            entry("Notes/Deep", Kind::Folder),
            entry("Notes/Deep/x.png", Kind::Image),
            entry("Empty", Kind::Folder),
        ];
        let closed = tree_rows(&entries, &|_| false);
        let names: Vec<_> = closed.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, vec!["Empty", "Notes", "Welcome"]);
        assert!(!closed[0].has_children);
        assert!(closed[1].has_children);

        let open = tree_rows(&entries, &|path| path == "Notes");
        let shown: Vec<_> = open
            .iter()
            .map(|r| (r.name.as_str(), r.depth, r.expanded))
            .collect();
        assert_eq!(
            shown,
            vec![
                ("Empty", 0, false),
                ("Notes", 0, true),
                ("Deep", 1, false),
                ("a 2", 1, false),
                ("a 10", 1, false),
                ("b", 1, false),
                ("Welcome", 0, false),
            ]
        );
    }
}
