//! The menu of a file or folder, shared by the rows of the file tree and
//! the More button of the top bar (`fileMenu.ts` of the web UI).

use gpui_kit::{App, Entity, SharedString, Window};

use crate::api::{Kind, ViewPlace};
use crate::ops;
use crate::paths;
use crate::plugins::{self, ViewPick};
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
    /// A file view of a plugin, about the file the menu is for.
    PluginView(ViewPick),
    Delete(String),
}

/// A row of the menu as laid out, before it is bound to a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Row {
    Item {
        label: SharedString,
        action: Action,
        disabled: bool,
        danger: bool,
    },
    Separator,
}

fn item(label: impl Into<SharedString>, action: Action) -> Row {
    Row::Item {
        label: label.into(),
        action,
        disabled: false,
        danger: false,
    }
}

/// The rows for the file or folder at `path`. `kind` is `None` when the path
/// is not in the workspace (the rows then act on its folder only). `views` are
/// the file views of the plugins that are on, about `path`.
fn layout(path: &str, kind: Option<Kind>, tables: u64, views: &[ViewPick]) -> Vec<Row> {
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
    if !views.is_empty() {
        rows.push(Row::Separator);
        for view in views {
            rows.push(item(view.title.clone(), Action::PluginView(view.clone())));
        }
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
            label: "Export tables as Excel (.xlsx)".into(),
            action: Action::Export(path.to_owned(), "xlsx"),
            disabled: tables == 0,
            danger: false,
        });
    }
    rows.push(Row::Separator);
    rows.push(Row::Item {
        label: "Delete…".into(),
        action: Action::Delete(path.to_owned()),
        disabled: false,
        danger: true,
    });
    rows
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
        Action::PluginView(pick) => plugins::open_file_view(workspace, pick, window, cx),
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
    let views: Vec<ViewPick> = match kind {
        Some(kind) if kind != Kind::Folder => workspace
            .read(cx)
            .plugins
            .iter()
            .filter(|plugin| plugin.enabled)
            .flat_map(|plugin| {
                plugin
                    .views
                    .iter()
                    .filter(|view| view.place == ViewPlace::File)
                    .map(|view| ViewPick {
                        plugin: plugin.id.clone(),
                        view: view.id.clone(),
                        title: view.title.clone(),
                        path: Some(path.to_owned()),
                    })
            })
            .collect(),
        _ => Vec::new(),
    };
    layout(path, kind, tables, &views)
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
        let rows = layout("Projects", Some(Kind::Folder), 0, &[]);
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
        let rows = layout("Projects/Plan.md", Some(Kind::Note), 0, &[]);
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
        let rows = layout("Plan.md", Some(Kind::Note), 2, &[]);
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
            let rows = layout("Calls/Standup.mp3", Some(kind), 0, &[]);
            assert!(labels(&rows).contains(&"Write meeting minutes".to_owned()));
            assert!(!labels(&rows).iter().any(|label| label.contains("Export")));
        }
    }

    #[test]
    fn an_image_offers_neither_minutes_nor_exports() {
        let rows = layout("Pics/shot.png", Some(Kind::Image), 0, &[]);
        assert!(!labels(&rows).iter().any(|label| label.contains("Export")));
        assert!(!labels(&rows).contains(&"Write meeting minutes".to_owned()));
    }

    #[test]
    fn a_path_outside_the_tree_acts_on_its_folder() {
        let rows = layout("Notes/Gone.md", None, 0, &[]);
        assert_eq!(
            rows[0],
            item("New note here", Action::NewNote("Notes".into()))
        );
        assert!(!labels(&rows).iter().any(|label| label.contains("Export")));
    }

    #[test]
    fn a_plugin_view_of_a_file_comes_before_the_exports() {
        let view = ViewPick {
            plugin: "invoices".into(),
            view: "lines".into(),
            title: "Invoice lines".into(),
            path: Some("Plan.md".into()),
        };
        let rows = layout("Plan.md", Some(Kind::Note), 0, std::slice::from_ref(&view));
        let at = rows
            .iter()
            .position(|row| *row == item("Invoice lines", Action::PluginView(view.clone())))
            .expect("the plugin's view is in the menu");
        assert_eq!(
            labels(&rows)[at + 1],
            "-",
            "the plugin's rows end before the next group"
        );
    }
}
