//! A window that shows every shared part of the UI in each of its states,
//! for looking at them while working on them: `OTAKE_GALLERY=1`.

use gpui_kit::prelude::*;
use gpui_kit::{div, Context, Window};

use crate::theme::{self, ActivePalette as _};

pub struct Gallery;

impl Gallery {
    pub fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Gallery {
        Gallery
    }
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        div()
            .size_full()
            .p_8()
            .bg(palette.bg)
            .text_color(palette.text)
            .font_family(theme::FONT_UI)
            .text_size(theme::TEXT_UI)
            .child("Nothing to show yet.")
    }
}
