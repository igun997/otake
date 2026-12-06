//! Settings: the servers this Otake knows.

use gpui_kit::prelude::*;
use gpui_kit::{div, Context, Entity, Window};

use crate::workspace::Workspace;

/// The body of the section, without its title: the settings dialog lays
/// it out among the others.
pub struct ServersSection {
    #[allow(dead_code)]
    workspace: Entity<Workspace>,
}

impl ServersSection {
    pub fn new(
        workspace: Entity<Workspace>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> ServersSection {
        ServersSection { workspace }
    }
}

impl Render for ServersSection {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child("Not available in this build yet.")
    }
}
