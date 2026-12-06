//! Toasts: a short message at the bottom of the window that leaves by itself.
//! From `web/src/lib/ui/Toasts.svelte` and `stores/toasts.svelte.ts`: a dark
//! line with a dot in the kind's color and a close button. Errors stay for 7
//! seconds, the rest for 3.5.

use gpui_kit::{App, SharedString, Window};

use super::overlay;

/// What a toast says about its message: a plain note, a success, or a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Ok,
    Error,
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
        overlays.push_toast(kind, message, cx);
    });
}
