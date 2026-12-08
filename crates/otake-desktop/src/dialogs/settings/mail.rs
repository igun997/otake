//! Settings: the mail server the server sends invitations and summaries through.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Subscription, Window};

use crate::ui::stack;

use super::server::{self, ServerTarget};

/// The body of the section, without its title.
pub struct MailSection {
    target: Entity<ServerTarget>,
    _observing: Subscription,
}

impl MailSection {
    pub fn new(
        target: Entity<ServerTarget>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MailSection {
        let _observing = cx.observe(&target, |_, _, cx| cx.notify());
        MailSection { target, _observing }
    }
}

impl Render for MailSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        stack().child(server::header(&self.target, cx))
    }
}
