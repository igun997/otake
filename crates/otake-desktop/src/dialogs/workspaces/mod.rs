//! The list of workspaces, and making, opening and cloning one.

use gpui_kit::{App, Entity, Window};

use crate::app::AppModel;

/// The switcher: every workspace of this Otake, and the ways to add one.
pub fn open(_app: &Entity<AppModel>, window: &mut Window, cx: &mut App) {
    super::not_available("The list of workspaces", window, cx);
}

/// The dialog that makes a new workspace.
pub fn open_new(_app: &Entity<AppModel>, window: &mut Window, cx: &mut App) {
    super::not_available("Making a workspace", window, cx);
}

/// The folder browser that opens a folder as a workspace.
pub fn open_folder(_app: &Entity<AppModel>, window: &mut Window, cx: &mut App) {
    super::not_available("Opening a folder", window, cx);
}

/// The dialog that clones a workspace from a server.
pub fn open_clone(_app: &Entity<AppModel>, window: &mut Window, cx: &mut App) {
    super::not_available("Cloning a workspace", window, cx);
}
