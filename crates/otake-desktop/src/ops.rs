//! The operations of a workspace as the user asks for them: making, moving,
//! deleting and exporting files and folders. Each runs its prompt, its server
//! call and its toasts in the order of `actions.ts` of the web UI; the views
//! and menus only ask. The pure rules are at the end and tested there.

use std::collections::HashSet;
use std::path::PathBuf;

use gpui_kit::{
    App, AppContext as _, AsyncWindowContext, ClipboardItem, Context, Entity, SharedString,
    WeakEntity, Window,
};

use crate::api::{Entry, Kind};
use crate::app::Otake;
use crate::docs::{self, Doc};
use crate::paths;
use crate::ui::{ask_confirm, ask_text, show_toast, ConfirmPrompt, TextPrompt, ToastKind};
use crate::workspace::{Target, TreeRequest, Workspace};

/// The server names an upload by the file name it is given and keeps no
/// content type of its own, so every upload is sent as opaque bytes.
const UPLOAD_MIME: &str = "application/octet-stream";

/// The name a new file in `dir` gets: `base` + `ext`, then `base 1` + `ext`,
/// and so on, the first that no entry of that folder has (case-insensitive).
pub fn next_untitled(entries: &[Entry], dir: &str, base: &str, ext: &str) -> String {
    let taken: HashSet<String> = entries
        .iter()
        .filter(|entry| paths::dirname(&entry.path) == dir)
        .map(|entry| entry.name.to_lowercase())
        .collect();
    let mut candidate = format!("{base}{ext}");
    let mut n = 1;
    while taken.contains(&candidate.to_lowercase()) {
        candidate = format!("{base} {n}{ext}");
        n += 1;
    }
    candidate
}

/// Where `from` lands when it moves into `dir` with its name kept. `None` when
/// it is in `dir` already; an error when `dir` is `from` or below it.
pub fn move_target(from: &str, dir: &str) -> Result<Option<String>, &'static str> {
    if paths::dirname(from) == dir {
        Ok(None)
    } else if paths::is_within(dir, from) {
        Err("A folder cannot be moved into itself.")
    } else {
        Ok(Some(paths::join(dir, paths::basename(from))))
    }
}

/// The title and the text of the prompt that asks before a delete.
fn delete_prompt(name: &str, folder: bool) -> (&'static str, String) {
    if folder {
        (
            "Delete folder?",
            format!("\"{name}\" and everything in it will be moved to the workspace trash."),
        )
    } else {
        (
            "Delete file?",
            format!("\"{name}\" will be moved to the workspace trash."),
        )
    }
}

fn links_updated(count: u64) -> String {
    format!(
        "Updated links in {count} note{}.",
        if count == 1 { "" } else { "s" }
    )
}

/// Puts `text` on the clipboard and says `done` in a toast.
pub fn copy_text(text: String, done: &'static str, window: &Window, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    show_toast(window, cx, ToastKind::Ok, done);
}

pub fn copy_path(path: &str, window: &Window, cx: &mut App) {
    copy_text(path.to_owned(), "Path copied.", window, cx);
}

/// Says what went wrong, as an error toast over the window.
fn report(cx: &mut AsyncWindowContext, message: impl Into<SharedString>) {
    let message = message.into();
    let _ = cx.update(|window, cx| show_toast(window, cx, ToastKind::Error, message));
}

/// Writes the open edits of `docs` to disk, before a file they are in moves or goes.
async fn flush(docs: Vec<Entity<Doc>>, cx: &mut AsyncWindowContext) {
    let mut writes = Vec::new();
    for doc in docs {
        if let Some((text, call)) = doc.update(cx, |doc, _| doc.start_write(false)) {
            writes.push((doc, text, call));
        }
    }
    for (doc, text, call) in writes {
        let answer = call.await;
        doc.update(cx, |doc, cx| doc.finish_write(text, answer, cx));
    }
}

/// The name an uploaded file is stored under: the name it has on disk.
fn upload_name(file: &std::path::Path) -> String {
    file.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The folder a new note or folder goes into: the folder of the file on
/// screen, else the root (the web's `currentFolder`).
pub fn current_folder(workspace: &Workspace) -> String {
    match workspace.active() {
        Some(Target::File { path, .. }) => paths::dirname(path).to_owned(),
        _ => String::new(),
    }
}

impl Workspace {
    /// Opens a file of the workspace in a tab and reveals it in the tree, or
    /// says the file is gone.
    pub fn open_entry(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.entry(path).is_none() {
            show_toast(window, cx, ToastKind::Error, "That file no longer exists.");
            return;
        }
        self.reveal(path, cx);
        self.open_path(path, cx);
    }

    /// Makes an empty note at `path` and opens it in editing. With `rename`,
    /// its title is put in rename mode.
    pub fn create_note_at(
        &mut self,
        path: &str,
        rename: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let call = self.api.create_note(self.id(), path, Some(""));
        let path = path.to_owned();
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| match call.await {
                Ok(_) => {
                    let _ = this.update(cx, |workspace, cx| {
                        workspace.load_tree(cx);
                        workspace.reveal(&path, cx);
                        workspace.open_new_note(&path, rename, cx);
                    });
                }
                Err(error) => report(cx, error.message),
            },
        )
        .detach();
    }

    /// "New note" in `dir`: Untitled.md, Untitled 1.md, ... opened with the
    /// title in rename mode.
    pub fn create_note(&mut self, dir: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = next_untitled(&self.entries, dir, "Untitled", ".md");
        self.create_note_at(&paths::join(dir, &name), true, window, cx);
    }

    /// Asks for a name and makes a folder in `dir`; the folder is opened in the tree.
    pub fn create_folder(&mut self, dir: &str, window: &mut Window, cx: &mut Context<Self>) {
        let answer = ask_text(
            window,
            cx,
            TextPrompt::new("New folder", "Folder name").ok("Create"),
        );
        let api = self.api.clone();
        let id = self.id().to_owned();
        let dir = dir.to_owned();
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
                let Ok(name) = answer.await else { return };
                if let Some(problem) = docs::invalid_name(&name) {
                    report(cx, problem);
                    return;
                }
                let path = paths::join(&dir, &name);
                match api.create_folder(&id, &path).await {
                    Ok(_) => {
                        let _ = this.update(cx, |workspace, cx| {
                            workspace.load_tree(cx);
                            if !workspace.is_expanded(&path) {
                                workspace.toggle_folder(&path, cx);
                            }
                            workspace.reveal(&path, cx);
                        });
                    }
                    Err(error) => report(cx, error.message),
                }
            },
        )
        .detach();
    }

    /// Moves `from` into `dir`, keeping its name.
    pub fn move_into(
        &mut self,
        from: &str,
        dir: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match move_target(from, dir) {
            Ok(Some(to)) => self.move_to(from, &to, window, cx),
            Ok(None) => {}
            Err(message) => show_toast(window, cx, ToastKind::Error, message),
        }
    }

    /// Moves or renames a file or folder. Open edits go to disk first; then
    /// the tabs and the open notes follow it, and the server rewrites the
    /// links that point to it.
    pub fn move_to(&mut self, from: &str, to: &str, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        let id = self.id().to_owned();
        let open = self.docs.under(from);
        let (from, to) = (from.to_owned(), to.to_owned());
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
                flush(open, cx).await;
                match api.move_entry(&id, &from, &to).await {
                    Ok(result) => {
                        let _ = this.update_in(cx, |workspace, window, cx| {
                            workspace.moved(&from, &to, cx);
                            workspace.load_tree(cx);
                            if workspace.docs.pending_rename.as_deref() == Some(from.as_str()) {
                                workspace.docs.pending_rename = None;
                            }
                            if result.updated_notes > 0 {
                                show_toast(
                                    window,
                                    cx,
                                    ToastKind::Ok,
                                    links_updated(result.updated_notes),
                                );
                            }
                        });
                    }
                    Err(error) => report(cx, error.message),
                }
            },
        )
        .detach();
    }

    /// Asks, then moves a file or folder to the workspace trash. Its tabs close.
    pub fn delete_entry(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.entry(path) else {
            return;
        };
        let (title, message) = delete_prompt(&entry.name, entry.kind == Kind::Folder);
        let answer = ask_confirm(
            window,
            cx,
            ConfirmPrompt::new(title, message).ok("Delete").danger(),
        );
        let api = self.api.clone();
        let id = self.id().to_owned();
        let open = self.docs.under(path);
        let path = path.to_owned();
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
                if !answer.await.unwrap_or(false) {
                    return;
                }
                flush(open, cx).await;
                match api.delete_entry(&id, &path).await {
                    Ok(()) => {
                        let _ = this.update(cx, |workspace, cx| {
                            workspace.close_under(&path, cx);
                            workspace.load_tree(cx);
                        });
                    }
                    Err(error) => report(cx, error.message),
                }
            },
        )
        .detach();
    }

    /// Closes the tabs of the file or folder at `path` and below it.
    fn close_under(&mut self, path: &str, cx: &mut Context<Self>) {
        let keys: Vec<String> = self
            .tabs
            .iter()
            .filter_map(|tab| tab.path())
            .filter(|tab| paths::is_within(tab, path))
            .map(str::to_owned)
            .collect();
        for key in keys {
            self.close(&key, cx);
        }
    }

    /// Uploads files into `dir` (the attachments folder when `None`), then
    /// shows them in the tree.
    pub fn upload_files(
        &mut self,
        files: Vec<PathBuf>,
        dir: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let api = self.api.clone();
        let id = self.id().to_owned();
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
                let mut stored = false;
                for file in files {
                    let name = upload_name(&file);
                    let read = cx.update(|_, cx| {
                        let file = file.clone();
                        cx.background_spawn(async move { std::fs::read(file) })
                    });
                    let Ok(read) = read else { return };
                    let bytes = match read.await {
                        Ok(bytes) => bytes,
                        Err(error) => {
                            report(cx, error.to_string());
                            continue;
                        }
                    };
                    match api
                        .upload(&id, dir.as_deref(), &name, bytes, UPLOAD_MIME)
                        .await
                    {
                        Ok(_) => stored = true,
                        Err(error) => report(cx, error.message),
                    }
                }
                if stored {
                    let _ = this.update(cx, |workspace, cx| workspace.load_tree(cx));
                }
            },
        )
        .detach();
    }

    /// Opens today's daily note, making it when the day has none yet.
    pub fn open_daily(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let call = self.api.daily(self.id());
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| match call.await {
                Ok(daily) => {
                    let _ = this.update(cx, |workspace, cx| {
                        workspace.load_tree(cx);
                        if daily.created {
                            cx.global_mut::<Otake>().prefs.note_editing = true;
                            cx.global::<Otake>().prefs.save();
                            workspace.docs.editor_focus = Some(daily.path.clone());
                        }
                        workspace.reveal(&daily.path, cx);
                        workspace.open(
                            Target::File {
                                path: daily.path,
                                kind: Kind::Note,
                            },
                            cx,
                        );
                    });
                }
                Err(error) => report(cx, error.message),
            },
        )
        .detach();
    }

    /// Asks the server to write the meeting minutes of a recording.
    pub fn create_minutes(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let call = self.api.minutes(self.id(), path);
        cx.spawn_in(
            window,
            async move |_: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| match call.await {
                Ok(()) => {
                    let _ = cx.update(|window, cx| {
                        show_toast(window, cx, ToastKind::Ok, "Writing the meeting minutes…");
                    });
                }
                Err(error) => report(cx, error.message),
            },
        )
        .detach();
    }

    pub fn reindex(&mut self, full: bool, window: &mut Window, cx: &mut Context<Self>) {
        let call = self.api.reindex(self.id(), full);
        let message = if full {
            "Full re-index started."
        } else {
            "Re-index started."
        };
        cx.spawn_in(
            window,
            async move |_: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| match call.await {
                Ok(()) => {
                    let _ = cx.update(|window, cx| {
                        show_toast(window, cx, ToastKind::Ok, message);
                    });
                }
                Err(error) => report(cx, error.message),
            },
        )
        .detach();
    }

    /// Downloads a note as a Word, PDF or Excel file: the server builds it,
    /// the user picks where it goes.
    pub fn export_note(
        &mut self,
        path: &str,
        format: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let call = self.api.export_note(self.id(), path, format);
        let name = format!("{}.{format}", paths::strip_md(paths::basename(path)));
        cx.spawn_in(
            window,
            async move |_: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
                let bytes = match call.await {
                    Ok(bytes) => bytes,
                    Err(error) => return report(cx, error.message),
                };
                // Saved like a browser download: into the Downloads folder under a free name, no dialog.
                let path = match crate::media::external::download(&name, &bytes) {
                    Ok(path) => path,
                    Err(error) => return report(cx, error.to_string()),
                };
                let saved = path
                    .file_name()
                    .map(|file| file.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let _ = cx.update(|window, cx| {
                    show_toast(
                        window,
                        cx,
                        ToastKind::Ok,
                        format!("Saved {saved} to {}.", path.display()),
                    );
                });
            },
        )
        .detach();
    }

    /// Asks the file tree to show the row at `path` (its folders open) and,
    /// with `rename`, to rename it in place.
    pub fn request_tree(&mut self, path: &str, rename: bool, cx: &mut Context<Self>) {
        self.tree_request = Some(TreeRequest {
            path: path.to_owned(),
            rename,
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Kind;

    fn entry(path: &str) -> Entry {
        Entry {
            path: path.into(),
            name: paths::basename(path).into(),
            kind: Kind::Note,
            size: 0,
            mtime: 0,
            tables: 0,
        }
    }

    #[test]
    fn a_new_name_skips_the_names_taken_in_its_folder_only() {
        let entries = vec![
            entry("Untitled.md"),
            entry("Untitled 1.md"),
            entry("Projects/Untitled.md"),
        ];
        assert_eq!(
            next_untitled(&entries, "", "Untitled", ".md"),
            "Untitled 2.md"
        );
        assert_eq!(
            next_untitled(&entries, "Projects", "Untitled", ".md"),
            "Untitled 1.md"
        );
        assert_eq!(next_untitled(&[], "", "Untitled", ".md"), "Untitled.md");
    }

    #[test]
    fn a_taken_name_is_matched_without_regard_to_case() {
        let entries = vec![entry("UNTITLED.MD")];
        assert_eq!(
            next_untitled(&entries, "", "Untitled", ".md"),
            "Untitled 1.md"
        );
    }

    #[test]
    fn a_file_moves_into_a_folder_keeping_its_name() {
        assert_eq!(
            move_target("Inbox/Idea.md", "Projects"),
            Ok(Some("Projects/Idea.md".into()))
        );
        assert_eq!(
            move_target("Projects/Idea.md", ""),
            Ok(Some("Idea.md".into()))
        );
    }

    #[test]
    fn a_file_already_in_the_folder_does_not_move() {
        assert_eq!(move_target("Projects/Idea.md", "Projects"), Ok(None));
        assert_eq!(move_target("Idea.md", ""), Ok(None));
    }

    #[test]
    fn a_folder_cannot_move_into_itself_or_below_itself() {
        assert_eq!(
            move_target("Projects", "Projects"),
            Err("A folder cannot be moved into itself.")
        );
        assert_eq!(
            move_target("Projects", "Projects/Archive"),
            Err("A folder cannot be moved into itself.")
        );
        assert_eq!(
            move_target("Projects", "Projects2"),
            Ok(Some("Projects2/Projects".into()))
        );
    }

    #[test]
    fn a_delete_prompt_names_the_folder_contents_only_for_folders() {
        assert_eq!(
            delete_prompt("Plan.md", false),
            (
                "Delete file?",
                "\"Plan.md\" will be moved to the workspace trash.".into()
            )
        );
        assert_eq!(
            delete_prompt("Plans", true).1,
            "\"Plans\" and everything in it will be moved to the workspace trash."
        );
    }

    #[test]
    fn an_uploaded_file_keeps_the_name_it_has_on_disk() {
        assert_eq!(
            upload_name(std::path::Path::new("/home/me/Pics/shot 1.png")),
            "shot 1.png"
        );
        assert_eq!(upload_name(std::path::Path::new("/")), "");
    }

    #[test]
    fn the_link_count_is_pluralised() {
        assert_eq!(links_updated(1), "Updated links in 1 note.");
        assert_eq!(links_updated(3), "Updated links in 3 notes.");
    }
}
