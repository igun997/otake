//! Settings: the link of this workspace to a server.

use gpui_kit::prelude::*;
use gpui_kit::{div, Context, Entity, Window};

use crate::workspace::Workspace;

/// The body of the section, without its title: the settings dialog lays
/// it out among the others.
pub struct SyncSection {
    #[allow(dead_code)]
    workspace: Entity<Workspace>,
}

impl SyncSection {
    pub fn new(
        workspace: Entity<Workspace>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> SyncSection {
        SyncSection { workspace }
    }
}

impl Render for SyncSection {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child("Not available in this build yet.")
    }
}
