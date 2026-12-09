//! Modals: the dialogs of the app. From `web/src/lib/ui/Modal.svelte`.
//!
//! A modal is a card over a dimmed backdrop. A dialog-style modal has a
//! title, a close button and a body; a finder (search, quick switcher,
//! command palette) is `bare`: its body draws its own layout, placed near the
//! top of the window. Escape and a click outside close it, the focus stays
//! inside it while it is open and returns to where it was when it closes.

use gpui_kit::prelude::*;
use gpui_kit::{div, px, AnyView, App, Div, FocusHandle, Pixels, SharedString, Size, Window};

use super::overlay::{self, Slot};

/// The width of a modal, as the web UI gives it. Each size is at most the
/// window's width less 32 px, except the settings modal, which keeps 96 px.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModalSize {
    /// 400 px: prompts.
    Small,
    /// 520 px: forms.
    #[default]
    Medium,
    /// 760 px: wide content.
    Large,
    /// 620 px: finders.
    Search,
    /// Up to 1150 by 715 px, with the window's room kept around it.
    Settings,
}

impl ModalSize {
    pub(crate) fn width(self, viewport: Size<Pixels>) -> Pixels {
        let room = viewport.width - px(32.);
        match self {
            ModalSize::Small => px(400.).min(room),
            ModalSize::Medium => px(520.).min(room),
            ModalSize::Large => px(760.).min(room),
            ModalSize::Search => px(620.).min(room),
            ModalSize::Settings if viewport.width <= px(720.) => viewport.width - px(24.),
            ModalSize::Settings => px(1150.).min(viewport.width - px(96.)),
        }
    }

    pub(crate) fn height(self, viewport: Size<Pixels>) -> Option<Pixels> {
        match self {
            ModalSize::Settings if viewport.width <= px(720.) => Some(viewport.height - px(24.)),
            ModalSize::Settings => Some(px(715.).min(viewport.height - px(96.))),
            _ => None,
        }
    }
}

/// A modal to show with [`open`]. The body is a view (an entity that renders)
/// created by the caller; it keeps its own state while the modal is open.
pub struct Modal {
    pub(crate) title: SharedString,
    pub(crate) size: ModalSize,
    pub(crate) top: bool,
    pub(crate) bare: bool,
    pub(crate) closable: bool,
    pub(crate) body: Option<AnyView>,
    pub(crate) focus: Option<FocusHandle>,
}

impl Modal {
    /// A dialog with a header that shows `title`, a close button, and no body yet.
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            size: ModalSize::Medium,
            top: false,
            bare: false,
            closable: true,
            body: None,
            focus: None,
        }
    }

    pub fn size(mut self, size: ModalSize) -> Self {
        self.size = size;
        self
    }

    /// Places the modal 12 % of the window's height from the top, as the
    /// finders are. The default is centered.
    pub fn top(mut self) -> Self {
        self.top = true;
        self
    }

    /// No header: the body draws its own layout. The title is still the
    /// modal's name for screen readers.
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    /// Shows the close button. A bare modal puts it in its top right corner.
    /// Finders are not closable by it: they close on Escape and on a click outside.
    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }

    pub fn body(mut self, view: impl Into<AnyView>) -> Self {
        self.body = Some(view.into());
        self
    }

    /// The handle that gets the focus when the modal opens: a dialog focuses
    /// its first field or its first button this way. Otherwise the modal
    /// itself takes the focus.
    pub fn focus(mut self, handle: FocusHandle) -> Self {
        self.focus = Some(handle);
        self
    }
}

/// Shows `modal` as the dialog of the window, replacing the one that is open.
pub fn open(window: &mut Window, cx: &mut App, modal: Modal) {
    let layer = overlay::layer(window, cx);
    layer.update(cx, |overlays, cx| {
        overlays.open(Slot::Dialog, modal, window, cx);
    });
}

/// Closes the dialog of the window, if one is open. The focus goes back to
/// where it was when the dialog opened.
pub fn close(window: &mut Window, cx: &mut App) {
    let layer = overlay::layer(window, cx);
    layer.update(cx, |overlays, cx| {
        overlays.close(Slot::Dialog, window, cx);
    });
}

/// Whether a dialog is on the window: a sheet under it does not close on a click that is in it.
pub(crate) fn dialog_open(window: &Window, cx: &App) -> bool {
    overlay::layer(window, cx).read(cx).dialog_open()
}

/// The row of buttons that ends a dialog: right aligned, the cancel first and
/// the primary action last, with 8 px between them.
pub fn dialog_actions() -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(8.))
}

/// A column of blocks with 12 px between them: the body of a small form.
pub fn stack() -> Div {
    div().flex().flex_col().gap(px(12.)).min_w_0()
}

#[cfg(test)]
mod tests {
    use super::ModalSize;
    use gpui_kit::{px, size};

    #[test]
    fn sizes_keep_32_px_from_the_window_edges() {
        let narrow = size(px(300.), px(400.));
        assert_eq!(ModalSize::Small.width(narrow), px(268.));
        assert_eq!(ModalSize::Medium.width(narrow), px(268.));
        let wide = size(px(1440.), px(900.));
        assert_eq!(ModalSize::Small.width(wide), px(400.));
        assert_eq!(ModalSize::Large.width(wide), px(760.));
        assert_eq!(ModalSize::Search.width(wide), px(620.));
        assert_eq!(ModalSize::Small.height(wide), None);
    }

    #[test]
    fn settings_keep_96_px_or_24_px_in_a_small_window() {
        let wide = size(px(1440.), px(900.));
        assert_eq!(ModalSize::Settings.width(wide), px(1150.));
        assert_eq!(ModalSize::Settings.height(wide), Some(px(715.)));
        let short = size(px(1000.), px(500.));
        assert_eq!(ModalSize::Settings.width(short), px(904.));
        assert_eq!(ModalSize::Settings.height(short), Some(px(404.)));
        let phone = size(px(700.), px(800.));
        assert_eq!(ModalSize::Settings.width(phone), px(676.));
        assert_eq!(ModalSize::Settings.height(phone), Some(px(776.)));
    }
}
