//! The graph of the workspace: notes and the links between them.

use gpui_kit::prelude::*;
use gpui_kit::{div, Context, Entity, Window};

use crate::shell::header::Header;
use crate::theme::ActivePalette as _;
use crate::workspace::Workspace;

pub struct GraphView {
    #[allow(dead_code)]
    workspace: Entity<Workspace>,
}

impl GraphView {
    pub fn new(
        workspace: Entity<Workspace>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> GraphView {
        GraphView { workspace }
    }
}

impl Render for GraphView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(Header::titled("Graph view"))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(cx.palette().text_muted)
                    .child("The graph cannot be shown in this build yet."),
            )
    }
}
