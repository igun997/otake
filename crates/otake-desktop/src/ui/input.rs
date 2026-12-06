//! Text fields: `.input` and textareas of the web UI. The editing (caret,
//! selection, undo, paste) is the kit's input state; the frame, the height and
//! the focus ring are ours.

use gpui_kit::component::input::{Input, InputState, Textarea as KitTextarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, Entity, Focusable as _, Window};

use super::button::focus_border;
use super::icon;
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _, Palette};

/// A single line of text, 32 px high unless `height` says otherwise. The state is created by the caller
/// (`cx.new(|cx| InputState::new(window, cx).placeholder(..))`) and kept for
/// as long as the field is shown.
#[derive(IntoElement)]
pub struct TextField {
    state: Entity<InputState>,
    icon: Option<IconName>,
    disabled: bool,
    height: gpui_kit::Pixels,
}

impl TextField {
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            state: state.clone(),
            icon: None,
            disabled: false,
            height: px(32.),
        }
    }

    /// A small icon before the text, as the search fields have.
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The field's height, for the small fields that are 28 px high.
    pub fn height(mut self, height: gpui_kit::Pixels) -> Self {
        self.height = height;
        self
    }
}

/// The frame of a text field: the border, the background and the focus ring.
/// The kit's input insets its text by 10 px itself, so the frame adds no
/// padding of its own; an icon is placed 10 px in.
fn frame(p: &Palette, focused: bool) -> gpui_kit::Div {
    let frame = div()
        .relative()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_w_0()
        .rounded(theme::RADIUS)
        .border_1()
        .border_color(p.border_strong)
        .bg(p.bg_input)
        .text_size(theme::TEXT_UI)
        .text_color(p.text);
    if focused {
        frame
            .border_color(focus_border(p))
            .child(super::focus_halo(theme::RADIUS, p))
    } else {
        frame
    }
}

impl RenderOnce for TextField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = cx.palette().clone();
        let focused = self.state.read(cx).focus_handle(cx).is_focused(window);
        // The field takes the width its parent gives it: a setting's control column is 260 px.
        let mut frame = frame(&p, focused).h(self.height).w_full();
        if self.disabled {
            frame = frame.opacity(0.5);
        }
        if let Some(name) = self.icon {
            frame = frame.pl(px(10.)).child(icon(name, px(16.), p.icon));
        }
        frame.child(
            Input::new(&self.state)
                .appearance(false)
                .disabled(self.disabled)
                .flex_1()
                .min_w_0(),
        )
    }
}

/// Several lines of text, at least 72 px high, grown by the caller's layout.
#[derive(IntoElement)]
pub struct Textarea {
    state: Entity<TextareaState>,
    disabled: bool,
}

impl Textarea {
    /// The state is a textarea state (`TextareaState::new(window, cx)`).
    pub fn new(state: &Entity<TextareaState>) -> Self {
        Self {
            state: state.clone(),
            disabled: false,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Textarea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = cx.palette().clone();
        let focused = self.state.read(cx).focus_handle(cx).is_focused(window);
        let mut frame = frame(&p, focused).items_start().min_h(px(72.)).py(px(6.));
        if self.disabled {
            frame = frame.opacity(0.5);
        }
        frame.child(
            KitTextarea::new(&self.state)
                .appearance(false)
                .disabled(self.disabled)
                .w_full()
                .min_w_0(),
        )
    }
}
