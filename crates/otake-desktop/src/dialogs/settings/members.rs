//! Settings: who may open a workspace of the server.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Subscription, Window};

use crate::ui::stack;

use super::server::{self, ServerTarget};

/// The body of the section, without its title.
pub struct MembersSection {
    target: Entity<ServerTarget>,
    _observing: Subscription,
}

impl MembersSection {
    pub fn new(
        target: Entity<ServerTarget>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MembersSection {
        let _observing = cx.observe(&target, |_, _, cx| cx.notify());
        MembersSection { target, _observing }
    }
}

impl Render for MembersSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        stack().child(server::header(&self.target, cx))
    }
}
