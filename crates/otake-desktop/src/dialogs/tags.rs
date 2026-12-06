//! The tags of the workspace and the notes that carry them.

use gpui_kit::{App, Entity, Window};

use crate::workspace::Workspace;

pub fn open(_workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    super::not_available("Tags", window, cx);
}
