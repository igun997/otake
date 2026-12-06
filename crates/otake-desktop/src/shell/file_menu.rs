//! The menu of a file or folder, shared by the rows of the file tree and
//! the More button of the top bar (`fileMenu.ts` of the web UI).

use gpui_kit::{App, Entity, Window};

use crate::api::Kind;
use crate::ops;
use crate::paths;
use crate::ui::{MenuEntry, MenuItem};
use crate::workspace::Workspace;

/// What a row of the menu does, with what it does it to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    NewNote(String),
    NewFolder(String),
    Rename(String),
    CopyPath(String),
    Minutes(String),
    Export(String, &'static str),
    Delete(String),
}

/// A row of the menu as laid out, before it is bound to a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Row {
    Item {
        label: &'static str,
        action: Action,
        disabled: bool,
        danger: bool,
    },
    Separator,
}

fn item(label: &'static str, action: Action) -> Row {
    Row::Item {
        label,
        action,
        disabled: false,
        danger: false,
    }
}

/// The rows for the file or folder at `path`. `kind` is `None` when the path
/// is not in the workspace (the rows then act on its folder only).
fn layout(path: &str, kind: Option<Kind>, tables: u64) -> Vec<Row> {
    let dir = if kind == Some(Kind::Folder) {
        path.to_owned()
    } else {
        paths::dirname(path).to_owned()
    };
    let mut rows = vec![
        item("New note here", Action::NewNote(dir.clone())),
        item("New folder here", Action::NewFolder(dir)),
        Row::Separator,
        item("Rename…", Action::Rename(path.to_owned())),
        item("Copy path", Action::CopyPath(path.to_owned())),
    ];
    if matches!(kind, Some(Kind::Audio | Kind::Video)) {
        rows.push(item(
            "Write meeting minutes",
            Action::Minutes(path.to_owned()),
        ));
    }
    if kind == Some(Kind::Note) {
        rows.push(Row::Separator);
        rows.push(item(
            "Export as Word (.docx)",
            Action::Export(path.to_owned(), "docx"),
        ));
        rows.push(item(
            "Export as PDF",
            Action::Export(path.to_owned(), "pdf"),
        ));
        rows.push(Row::Item {
            label: "Export tables as Excel (.xlsx)",
            action: Action::Export(path.to_owned(), "xlsx"),
            disabled: tables == 0,
            danger: false,
        });
    }
    rows.push(Row::Separator);
    rows.push(Row::Item {
        label: "Delete…",
        action: Action::Delete(path.to_owned()),
        disabled: false,
        danger: true,
    });
    rows
}

/// The rows of the empty part of the tree: they make things at the root.
fn root_layout() -> Vec<Row> {
    vec![
        item("New note here", Action::NewNote(String::new())),
        item("New folder here", Action::NewFolder(String::new())),
    ]
}

fn bind(workspace: &Entity<Workspace>, row: Row) -> MenuEntry {
    match row {
        Row::Separator => MenuEntry::Separator,
        Row::Item {
            label,
            action,
            disabled,
            danger,
        } => {
            let workspace = workspace.clone();
            let mut row = MenuItem::new(label, move |window, cx| {
                run(&workspace, action.clone(), window, cx)
            })
            .disabled(disabled);
            if danger {
                row = row.danger();
            }
            row.into()
        }
    }
}

fn run(workspace: &Entity<Workspace>, action: Action, window: &mut Window, cx: &mut App) {
    match action {
        Action::NewNote(dir) => {
            workspace.update(cx, |workspace, cx| workspace.create_note(&dir, window, cx))
        }
        Action::NewFolder(dir) => workspace.update(cx, |workspace, cx| {
            workspace.create_folder(&dir, window, cx)
        }),
        Action::Rename(path) => {
            workspace.update(cx, |workspace, cx| workspace.request_tree(&path, true, cx))
        }
        Action::CopyPath(path) => ops::copy_path(&path, window, cx),
        Action::Minutes(path) => workspace.update(cx, |workspace, cx| {
            workspace.create_minutes(&path, window, cx)
        }),
        Action::Export(path, format) => workspace.update(cx, |workspace, cx| {
            workspace.export_note(&path, format, window, cx)
        }),
        Action::Delete(path) => workspace.update(cx, |workspace, cx| {
            workspace.delete_entry(&path, window, cx)
        }),
    }
}

/// What can be done with the file or folder at `path`.
pub fn entries(
    workspace: &Entity<Workspace>,
    path: &str,
    _window: &mut Window,
    cx: &mut App,
) -> Vec<MenuEntry> {
    let (kind, tables) = match workspace.read(cx).entry(path) {
        Some(entry) => (Some(entry.kind), entry.tables),
        None => (None, 0),
    };
    layout(path, kind, tables)
        .into_iter()
        .map(|row| bind(workspace, row))
        .collect()
}

/// What the empty part of the file tree offers: notes and folders at the root.
pub fn root_entries(workspace: &Entity<Workspace>) -> Vec<MenuEntry> {
    root_layout()
        .into_iter()
        .map(|row| bind(workspace, row))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The labels of the rows, with `-` for a separator and `!` in front of a disabled row.
    fn labels(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Separator => "-".to_owned(),
                Row::Item {
                    label, disabled, ..
                } => format!("{}{label}", if *disabled { "!" } else { "" }),
            })
            .collect()
    }

    #[test]
    fn a_folder_offers_notes_and_folders_inside_it() {
        let rows = layout("Projects", Some(Kind::Folder), 0);
        assert_eq!(
            labels(&rows),
            [
                "New note here",
                "New folder here",
                "-",
                "Rename…",
                "Copy path",
                "-",
                "Delete…",
            ]
        );
        assert_eq!(
            rows[0],
            item("New note here", Action::NewNote("Projects".into()))
        );
        assert!(matches!(rows.last(), Some(Row::Item { danger: true, .. })));
    }

    #[test]
    fn a_note_adds_its_exports_and_disables_excel_without_tables() {
        let rows = layout("Projects/Plan.md", Some(Kind::Note), 0);
        assert_eq!(
            labels(&rows),
            [
                "New note here",
                "New folder here",
                "-",
                "Rename…",
                "Copy path",
                "-",
                "Export as Word (.docx)",
                "Export as PDF",
                "!Export tables as Excel (.xlsx)",
                "-",
                "Delete…",
            ]
        );
        assert_eq!(
            rows[0],
            item("New note here", Action::NewNote("Projects".into()))
        );
    }

    #[test]
    fn a_note_with_tables_can_export_them_to_excel() {
        let rows = layout("Plan.md", Some(Kind::Note), 2);
        assert!(matches!(
            rows.iter()
                .find(|row| matches!(row, Row::Item { label, .. } if label.contains("Excel"))),
            Some(Row::Item {
                disabled: false,
                ..
            })
        ));
    }

    #[test]
    fn a_recording_offers_meeting_minutes_and_no_exports() {
        for kind in [Kind::Audio, Kind::Video] {
            let rows = layout("Calls/Standup.mp3", Some(kind), 0);
            assert!(labels(&rows).contains(&"Write meeting minutes".to_owned()));
            assert!(!labels(&rows).iter().any(|label| label.contains("Export")));
        }
    }

    #[test]
    fn an_image_offers_neither_minutes_nor_exports() {
        let rows = layout("Pics/shot.png", Some(Kind::Image), 0);
        assert!(!labels(&rows).iter().any(|label| label.contains("Export")));
        assert!(!labels(&rows).contains(&"Write meeting minutes".to_owned()));
    }

    #[test]
    fn a_path_outside_the_tree_acts_on_its_folder() {
        let rows = layout("Notes/Gone.md", None, 0);
        assert_eq!(
            rows[0],
            item("New note here", Action::NewNote("Notes".into()))
        );
        assert!(!labels(&rows).iter().any(|label| label.contains("Export")));
    }

    #[test]
    fn the_empty_tree_makes_things_at_the_root() {
        assert_eq!(
            root_layout(),
            vec![
                item("New note here", Action::NewNote(String::new())),
                item("New folder here", Action::NewFolder(String::new())),
            ]
        );
    }
}
