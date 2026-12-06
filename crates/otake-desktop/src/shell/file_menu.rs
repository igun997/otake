//! The menu of a file or folder, shared by the rows of the file tree and
//! the More button of the top bar (`fileMenu.ts` of the web UI).

use gpui_kit::{App, Entity, Window};

use crate::ui::MenuEntry;
use crate::workspace::Workspace;

/// What can be done with the file or folder at `path`.
pub fn entries(
    _workspace: &Entity<Workspace>,
    _path: &str,
    _window: &mut Window,
    _cx: &mut App,
) -> Vec<MenuEntry> {
    Vec::new()
}
