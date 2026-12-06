//! Settings: connecting AI agents over MCP.

use gpui_kit::prelude::*;
use gpui_kit::{div, Context, Entity, Window};

use crate::workspace::Workspace;

/// The body of the section, without its title: the settings dialog lays
/// it out among the others.
pub struct McpSection {
    #[allow(dead_code)]
    workspace: Entity<Workspace>,
}

impl McpSection {
    pub fn new(
        workspace: Entity<Workspace>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> McpSection {
        McpSection { workspace }
    }
}

impl Render for McpSection {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child("Not available in this build yet.")
    }
}
