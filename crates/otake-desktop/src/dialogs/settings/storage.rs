//! Settings: where the server keeps its files.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Subscription, Window};

use crate::ui::stack;

use super::server::{self, ServerTarget};

/// The body of the section, without its title.
pub struct StorageSection {
    target: Entity<ServerTarget>,
    _observing: Subscription,
}

impl StorageSection {
    pub fn new(
        target: Entity<ServerTarget>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> StorageSection {
        let _observing = cx.observe(&target, |_, _, cx| cx.notify());
        StorageSection { target, _observing }
    }
}

impl Render for StorageSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        stack().child(server::header(&self.target, cx))
    }
}
