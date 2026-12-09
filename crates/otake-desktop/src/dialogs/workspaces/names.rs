//! The pure parts of the workspace dialogs: what a workspace name may be, how
//! a path is cut into the folders above it, and what a row of the switcher
//! says about its workspace.

use crate::api::WorkspaceInfo;

/// Why `name` (already trimmed) cannot name a workspace folder, as the web's
/// `invalidName` says it. `None` when it can.
pub(super) fn name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("Name cannot be empty.");
    }
    if name == "." || name == ".." {
        return Some("That name is reserved.");
    }
    if name.contains(['/', '\\']) {
        return Some("Names cannot contain / or \\.");
    }
    None
}

/// The form of the new workspace dialog can be sent: a valid name, and on the
/// desktop a location to make the folder in.
pub(super) fn can_create(name: &str, location: &str, desktop: bool) -> bool {
    name_problem(name).is_none() && (!desktop || !location.is_empty())
}

/// The folder name and the path above it, so the name stays visible when the
/// path is cut short. The path above keeps its trailing separator.
pub(super) fn split_path(path: &str) -> (&str, &str) {
    let cut = path.rfind(['/', '\\']).map_or(0, |at| at + 1);
    let leaf = &path[cut..];
    if leaf.is_empty() {
        (path, path)
    } else {
        (&path[..cut], leaf)
    }
}

/// One folder of a breadcrumb: its name and the path that opens it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Crumb {
    pub(super) name: String,
    pub(super) path: String,
}

/// The breadcrumb of `path` from the root: each folder, with the path that
/// opens it. A path that starts at `/` gets the root first.
pub(super) fn crumbs_of(path: &str) -> Vec<Crumb> {
    let sep = if path.contains('\\') { '\\' } else { '/' };
    let rooted = path.starts_with('/');
    let mut crumbs = Vec::new();
    if rooted {
        crumbs.push(Crumb {
            name: "/".into(),
            path: "/".into(),
        });
    }
    let mut acc = String::new();
    for (i, part) in path
        .split(['/', '\\'])
        .filter(|p| !p.is_empty())
        .enumerate()
    {
        acc = if i == 0 {
            if rooted {
                format!("/{part}")
            } else {
                format!("{part}{sep}")
            }
        } else if acc.ends_with(sep) {
            format!("{acc}{part}")
        } else {
            format!("{acc}{sep}{part}")
        };
        crumbs.push(Crumb {
            name: part.to_owned(),
            path: acc.clone(),
        });
    }
    crumbs
}

/// What a row of the switcher says after the workspace's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Chip {
    /// The workspace is linked to a server.
    Linked,
    /// Its folder is gone from the disk.
    Missing,
}

impl Chip {
    pub(super) fn text(self) -> &'static str {
        match self {
            Chip::Linked => "Linked",
            Chip::Missing => "Missing",
        }
    }
}

/// The chips of a workspace, in the order the row shows them.
pub(super) fn chips(info: &WorkspaceInfo) -> Vec<Chip> {
    let mut chips = Vec::new();
    if info.remote.is_some() {
        chips.push(Chip::Linked);
    }
    if !info.exists {
        chips.push(Chip::Missing);
    }
    chips
}

/// A row can switch to its workspace: it is not the one on screen, and its
/// folder is there.
pub(super) fn can_switch(info: &WorkspaceInfo, current: bool) -> bool {
    !current && info.exists
}

/// A row offers Close: the workspace is running and it is not the one on
/// screen (the one on screen is kept open).
pub(super) fn can_close(info: &WorkspaceInfo, current: bool) -> bool {
    info.open && !current
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::RemoteRef;

    fn info(path: &str) -> WorkspaceInfo {
        WorkspaceInfo {
            id: "ws-1".into(),
            name: "Notes".into(),
            path: path.into(),
            open: true,
            exists: true,
            last_opened: 0,
            remote: None,
            access: None,
        }
    }

    #[test]
    fn names_follow_the_web_rule() {
        assert_eq!(name_problem(""), Some("Name cannot be empty."));
        assert_eq!(name_problem(".."), Some("That name is reserved."));
        assert_eq!(name_problem("a/b"), Some("Names cannot contain / or \\."));
        assert_eq!(name_problem("a\\b"), Some("Names cannot contain / or \\."));
        assert_eq!(name_problem("Product Notes"), None);
        assert_eq!(name_problem("..."), None);
    }

    #[test]
    fn creating_needs_a_name_and_on_the_desktop_a_location() {
        assert!(can_create("Notes", "/home/me", true));
        assert!(!can_create("Notes", "", true));
        assert!(can_create("Notes", "", false));
        assert!(!can_create("", "/home/me", true));
        assert!(!can_create("a/b", "/home/me", true));
    }

    #[test]
    fn a_path_splits_into_its_folder_and_the_rest() {
        assert_eq!(split_path("/home/me/ws/Notes"), ("/home/me/ws/", "Notes"));
        assert_eq!(split_path("Notes"), ("", "Notes"));
        assert_eq!(split_path("C:\\Users\\me"), ("C:\\Users\\", "me"));
        assert_eq!(split_path("/home/me/"), ("/home/me/", "/home/me/"));
    }

    #[test]
    fn a_breadcrumb_names_each_folder_with_the_path_that_opens_it() {
        let crumbs = crumbs_of("/home/nst/ws");
        let pairs: Vec<(&str, &str)> = crumbs
            .iter()
            .map(|c| (c.name.as_str(), c.path.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("/", "/"),
                ("home", "/home"),
                ("nst", "/home/nst"),
                ("ws", "/home/nst/ws"),
            ]
        );
        let windows = crumbs_of("C:\\Users\\me");
        let last = windows.last().expect("three folders");
        assert_eq!(last.path, "C:\\Users\\me");
        assert_eq!(windows[0].path, "C:\\");
        assert_eq!(
            crumbs_of("/"),
            vec![Crumb {
                name: "/".into(),
                path: "/".into()
            }]
        );
    }

    #[test]
    fn a_row_says_linked_and_missing_and_nothing_else() {
        let plain = info("/ws/Notes");
        assert!(chips(&plain).is_empty());

        let mut linked = info("/ws/Notes");
        linked.remote = Some(RemoteRef {
            connection: "c1".into(),
            name: "Team".into(),
        });
        assert_eq!(chips(&linked), vec![Chip::Linked]);

        let mut gone = info("/ws/Notes");
        gone.exists = false;
        gone.remote = linked.remote.clone();
        let texts: Vec<&str> = chips(&gone).into_iter().map(Chip::text).collect();
        assert_eq!(texts, vec!["Linked", "Missing"]);
    }

    #[test]
    fn the_current_workspace_is_not_switched_to_or_closed() {
        let open = info("/ws/Notes");
        assert!(can_switch(&open, false));
        assert!(!can_switch(&open, true));
        assert!(can_close(&open, false));
        assert!(!can_close(&open, true));

        let mut closed = info("/ws/Notes");
        closed.open = false;
        assert!(!can_close(&closed, false));

        let mut missing = info("/ws/Notes");
        missing.exists = false;
        assert!(!can_switch(&missing, false));
    }
}
