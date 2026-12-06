//! The settings of the workspace and of this app.

pub mod mcp;
pub mod servers;
pub mod sync;
pub mod tokens;

use gpui_kit::{App, Entity, Window};

use crate::workspace::Workspace;

/// Open the settings, on the section with the id `section` (as in the web
/// UI: `sec-engine`, `sec-sync`, ...) when one is given.
pub fn open(
    _workspace: &Entity<Workspace>,
    _section: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) {
    super::not_available("Settings", window, cx);
}
