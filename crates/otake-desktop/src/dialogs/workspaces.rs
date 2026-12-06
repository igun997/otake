//! The list of workspaces, and making, opening and cloning one.

use gpui_kit::{App, Entity, Window};

use crate::app::AppModel;

pub fn open(_app: &Entity<AppModel>, window: &mut Window, cx: &mut App) {
    super::not_available("The list of workspaces", window, cx);
}
