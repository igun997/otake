//! The command palette (Ctrl+P).

use gpui_kit::{App, Entity, Window};

use crate::workspace::Workspace;

pub fn open(_workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    super::not_available("The command palette", window, cx);
}
