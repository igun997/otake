//! The shared parts of the UI, drawn the way the web UI draws its own
//! (`web/src/lib/ui`, `web/src/styles/forms.css` and `global.css`). Every view
//! and dialog of the app is built from these, so they look and behave alike.
//! `local://gpui/ui.md` says which part is for which web class, with examples.
//!
//! Two kinds of part. Decoration is a function that takes `cx: &App` last
//! (`chip(text, tone, cx)`). Anything with state or events is a builder
//! (`Button::new(id).on_click(..)`, `Menu::new(id).items(..)`). Overlays
//! (modals, prompts, toasts) are shown from a window handle and live in the
//! window's overlay layer, which [`init`] registers.

pub mod agent;
mod button;
mod control;
mod feedback;
mod forms;
mod input;
mod menu;
mod modal;
mod overlay;
mod popover;
mod prompt;
mod select;
mod toast;

use gpui_kit::prelude::*;
use gpui_kit::{div, px, svg, App, Div, ElementId, FocusHandle, Hsla, Pixels, Svg, Window};

pub use button::{focus_border, icon_button, icon_glyph_button, Button};
pub use control::{Checkbox, Segmented, Switch};
pub use feedback::{chip, empty_note, hint_bar, notice, shortcut, spinner, Tone};
pub use forms::{
    code_block, field, field_error, field_hint, key_values, row, rows, section_title, setting,
    setting_with,
};
pub use input::TextField;
pub use menu::{Menu, MenuEntry, MenuItem, Opens};
pub(crate) use modal::dialog_open;
pub use modal::{
    close as close_modal, dialog_actions, open as open_modal, stack, Modal, ModalSize,
};
pub use popover::{
    anchor_bounds, close_popover, open_popover, popover_open, track_anchor, Popover,
};
pub use prompt::{ask_confirm, ask_text, close_prompt, open_prompt, ConfirmPrompt, TextPrompt};
pub use select::{Select, SelectOption};
pub use toast::{show_action_toast, show_toast, ToastAction, ToastKind};

use crate::assets::IconName;
use crate::theme::ActivePalette as _;

/// Registers the overlay layer of the windows. Call once, after
/// `gpui_kit::init` and before the first window opens.
pub fn init(cx: &mut App) {
    overlay::init(cx);
}

/// An icon in `color`, `size` pixels square.
pub fn icon(name: IconName, size: Pixels, color: Hsla) -> Svg {
    svg()
        .path(name.path())
        .size(size)
        .flex_shrink_0()
        .text_color(color)
}

/// The icon of a navigation row or a menu row: 16 px, gray.
pub fn row_icon(name: IconName, cx: &App) -> Svg {
    icon(name, px(16.), cx.palette().icon)
}

/// A one pixel line across.
pub fn hairline(cx: &App) -> Div {
    div().h(px(1.)).w_full().bg(cx.palette().border)
}

/// The icon that stands for a kind of file.
pub fn kind_icon(kind: crate::api::Kind, open: bool) -> IconName {
    use crate::api::Kind;
    match kind {
        Kind::Folder if open => IconName::FolderOpen,
        Kind::Folder => IconName::Folder,
        Kind::Note => IconName::FileText,
        Kind::Image => IconName::Image,
        Kind::Audio => IconName::AudioLines,
        Kind::Video => IconName::Film,
        Kind::Document => IconName::FileText,
        Kind::Pdf | Kind::Other => IconName::File,
    }
}

/// Whether a control draws its focus ring: it has the focus, and the last input was the
/// keyboard. The web's `:focus-visible` does the same, so a click leaves no ring behind.
pub(crate) fn focus_visible(handle: &FocusHandle, window: &Window) -> bool {
    handle.is_focused(window) && window.last_input_was_keyboard()
}

/// The focus handle of the element `id`, kept across frames. A part that
/// takes focus (a button, a switch) gets its handle this way, so that the
/// caller does not have to keep one.
pub(crate) fn focus_handle_for(id: ElementId, window: &mut Window, cx: &mut App) -> FocusHandle {
    window
        .use_keyed_state(id, cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone()
}

/// The focus ring of the web UI, drawn around a control: a 2 px line just outside its
/// border, at the accent's halo opacity. GPUI paints a box shadow over a transparent
/// box, so the ring is the border of an element laid over the control instead. The
/// control is `relative()` and takes the ring as a child while it has the focus. Every
/// control has a 1 px border, and the ring's inset of 3 px from the padding box puts its
/// outer edge 2 px out from the border box, as the web's `0 0 0 2px` shadow does.
pub(crate) fn focus_halo(radius: Pixels, palette: &crate::theme::Palette) -> Div {
    div()
        .absolute()
        .top(px(-3.))
        .left(px(-3.))
        .right(px(-3.))
        .bottom(px(-3.))
        .rounded(radius + px(2.))
        .border_2()
        .border_color(palette.text)
}
