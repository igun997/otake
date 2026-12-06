//! Search over the whole workspace (Ctrl+K).

use gpui_kit::{App, Entity, Window};

use crate::workspace::Workspace;

pub fn open(_workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    super::not_available("Search", window, cx);
}
