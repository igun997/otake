//! The dialogs of the app. Each opens over the window on request and
//! closes itself.

pub mod palette;
pub mod quick;
pub mod search;
pub mod settings;
pub mod tags;
pub mod workspaces;

use gpui_kit::component::notification::Notification;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Window};

/// Tell the user that something was asked for that this build cannot do.
pub(crate) fn not_available(what: &str, window: &mut Window, cx: &mut App) {
    window.push_notification(
        Notification::info(format!("{what} is not available in this build yet.")),
        cx,
    );
}
