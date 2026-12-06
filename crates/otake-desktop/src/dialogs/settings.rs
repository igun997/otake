//! The settings of the workspace and of this app.

use gpui_kit::{App, Entity, Window};

use crate::workspace::Workspace;

pub fn open(_workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    super::not_available("Settings", window, cx);
}
