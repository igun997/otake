//! A file Otake has no view for.

use gpui_kit::prelude::*;
use gpui_kit::{div, Context, Entity, Window};

use crate::shell::header::Header;
use crate::theme::ActivePalette as _;
use crate::workspace::Workspace;

pub struct OtherView {
    #[allow(dead_code)]
    workspace: Entity<Workspace>,
    path: String,
}

impl OtherView {
    pub fn new(
        path: String,
        workspace: Entity<Workspace>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> OtherView {
        OtherView { workspace, path }
    }
}

impl Render for OtherView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(Header::for_path(
                &self.path,
                crate::paths::basename(&self.path).to_owned(),
            ))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(cx.palette().text_muted)
                    .child("Otake cannot show this kind of file."),
            )
    }
}
