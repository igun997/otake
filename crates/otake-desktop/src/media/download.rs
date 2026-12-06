//! Saving a file of the workspace to this computer. The save dialog asks where
//! to put it when the desktop has one; without a dialog the file goes into the
//! Downloads folder under a free name, and a toast says where it went.

use gpui_kit::{App, AsyncWindowContext, Entity, Task, Window};

use super::external;
use crate::paths;
use crate::ui::{show_toast, ToastKind};
use crate::workspace::Workspace;

/// Where the file was saved: `None` when the user cancelled the dialog,
/// otherwise the path or the reason it could not be written.
pub type Outcome = Option<Result<std::path::PathBuf, String>>;

/// Save the file at `path` of `workspace`. The task answers with the outcome
/// once the file is written; the toast is shown by the task itself.
pub fn save(
    workspace: &Entity<Workspace>,
    path: &str,
    window: &mut Window,
    cx: &mut App,
) -> Task<Outcome> {
    let name = paths::basename(path).to_owned();
    let (api, id) = {
        let workspace = workspace.read(cx);
        (workspace.api().clone(), workspace.id().to_owned())
    };
    let picked = cx.prompt_for_new_path(&external::downloads_dir(), Some(&name));
    let path = path.to_owned();
    window.spawn(cx, async move |cx: &mut AsyncWindowContext| {
        let destination = match picked.await {
            Ok(Ok(Some(chosen))) => chosen,
            Ok(Ok(None)) | Err(_) => return None,
            // No dialog answers on this computer: the file goes to Downloads.
            Ok(Err(_)) => external::free_path(&name),
        };
        let outcome = match api.save_raw(&id, &path, destination.clone()).await {
            Ok(_) => Ok(destination),
            Err(e) => Err(e.message),
        };
        let _ = cx.update(|window, cx| match &outcome {
            Ok(saved) => show_toast(
                window,
                cx,
                ToastKind::Ok,
                format!("Saved {} to {}.", name, saved.display()),
            ),
            Err(reason) => show_toast(window, cx, ToastKind::Error, reason.clone()),
        });
        Some(outcome)
    })
}
