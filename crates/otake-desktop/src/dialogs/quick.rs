//! The quick switcher: go to a file by name (Ctrl+O).

use gpui_kit::{App, Entity, Window};

use crate::workspace::Workspace;

pub fn open(_workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    super::not_available("The quick switcher", window, cx);
}
