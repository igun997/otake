//! Toasts: a short message at the bottom of the window. From
//! `web/src/lib/ui/Toasts.svelte` and `stores/toasts.svelte.ts`: a dark line
//! with a dot in the kind's color and a close button. Errors stay for 7
//! seconds, the rest for 3.5. A toast with an action stays until the action or
//! its close button is pressed.

use std::rc::Rc;

use gpui_kit::{App, SharedString, Window};

use super::overlay;

/// What a toast does when its button is pressed.
type Press = Rc<dyn Fn(&mut Window, &mut App)>;

/// What a toast says about its message: a plain note, a success, or a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Ok,
    Error,
}

/// The button of a toast: its label, and what happens when it is pressed. The
/// toast leaves when the button is pressed.
#[derive(Clone)]
pub struct ToastAction {
    pub label: SharedString,
    on_press: Press,
}

impl ToastAction {
    pub fn new(
        label: impl Into<SharedString>,
        on_press: impl Fn(&mut Window, &mut App) + 'static,
    ) -> ToastAction {
        ToastAction {
            label: label.into(),
            on_press: Rc::new(on_press),
        }
    }

    pub(crate) fn press(&self, window: &mut Window, cx: &mut App) {
        (self.on_press)(window, cx);
    }
}

/// Shows `message` as a toast of `kind`. Safe to call from any handler of the
/// window; the toast appears on the next frame.
pub fn show_toast(
    window: &Window,
    cx: &mut App,
    kind: ToastKind,
    message: impl Into<SharedString>,
) {
    let message = message.into();
    overlay::layer(window, cx).update(cx, |overlays, cx| {
        overlays.push_toast(kind, message, None, cx);
    });
}

/// Shows `message` as a toast with `action`. It stays until the action or its
/// close button is pressed.
pub fn show_action_toast(
    window: &Window,
    cx: &mut App,
    kind: ToastKind,
    message: impl Into<SharedString>,
    action: ToastAction,
) {
    let message = message.into();
    overlay::layer(window, cx).update(cx, |overlays, cx| {
        overlays.push_toast(kind, message, Some(action), cx);
    });
}
