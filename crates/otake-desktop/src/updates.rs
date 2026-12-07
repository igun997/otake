//! Updates of the native app: the daily check, the install it makes by itself
//! when it can, and what the window shows of it (the About section and the
//! toasts). The work is `otake::update`; this module only runs it and turns its
//! state into what the window says.
//!
//! `otake::update` makes HTTP requests and sleeps on Tokio, so every call goes
//! to the runtime of the app. GPUI's own executor only waits on the channels.

use std::time::Duration;

use gpui_kit::{App, AppContext, AsyncApp, Global};
use otake::update::{self, Install, State, Status};
use tokio::runtime::Handle;

use crate::app::Otake;
use crate::ui::{show_action_toast, show_toast, ToastAction, ToastKind};

/// Where "See release" goes when the release has no page of its own.
pub const RELEASES: &str = "https://github.com/igun997/otake/releases";

/// The first automatic check comes this long after the start.
const FIRST_CHECK: Duration = Duration::from_secs(60);
/// How often the app looks whether a check is due.
const POLL: Duration = Duration::from_secs(600);

/// What the window knows of updates. Setting it again tells the views that
/// show it.
#[derive(Clone)]
pub struct Updates {
    pub status: Status,
    runtime: Handle,
    /// The release a "ready" toast was shown for, so that it is shown once.
    announced_ready: Option<String>,
    /// The release an "available" toast was shown for.
    announced_available: Option<String>,
}

impl Global for Updates {}

/// Sets the state up and starts the checks. Call once, after the preferences
/// are loaded.
pub fn init(cx: &mut App, runtime: Handle) {
    cx.set_global(Updates {
        status: update::status(),
        runtime: runtime.clone(),
        announced_ready: None,
        announced_available: None,
    });

    let mut changes = update::subscribe();
    cx.spawn(async move |cx: &mut AsyncApp| {
        while changes.changed().await.is_ok() {
            let status = changes.borrow_and_update().clone();
            cx.update(|cx| apply(status, cx));
        }
    })
    .detach();

    // A restart asked for (by the window, or by the server API) quits the window;
    // `main` then starts the new program once the workspaces are closed.
    let restart = runtime.spawn(update::restart_requested());
    cx.spawn(async move |cx: &mut AsyncApp| {
        let _ = restart.await;
        cx.update(|cx| cx.quit());
    })
    .detach();

    cx.spawn(async move |cx: &mut AsyncApp| {
        cx.background_executor().timer(FIRST_CHECK).await;
        loop {
            cx.update(automatic);
            cx.background_executor().timer(POLL).await;
        }
    })
    .detach();
}

/// Turns the automatic check on or off, as the About section's switch does.
/// Turning it on checks at once when a check is due.
pub fn set_automatic(on: bool, cx: &mut App) {
    let otake = cx.global_mut::<Otake>();
    otake.prefs.update_automatically = on;
    otake.prefs.save();
    if on {
        automatic(cx);
    }
    // The views read the switch from the preferences: tell them.
    let next = cx.global::<Updates>().clone();
    cx.set_global(next);
}

/// "Check for updates": asks GitHub now.
pub fn check_now(cx: &mut App) {
    let runtime = cx.global::<Updates>().runtime.clone();
    runtime.spawn(update::check(true));
}

/// "Install update": downloads the newer release and installs it.
pub fn install_now(cx: &mut App) {
    let runtime = cx.global::<Updates>().runtime.clone();
    let install = runtime.spawn(update::install());
    cx.spawn(async move |cx: &mut AsyncApp| {
        if let Ok(Err(message)) = install.await {
            cx.update(|cx| toast(cx, ToastKind::Error, message, None));
        }
    })
    .detach();
}

/// "Restart to update": the window quits, and the program starts again as the
/// new version.
pub fn restart(cx: &mut App) {
    if let Err(error) = update::request_restart() {
        toast(cx, ToastKind::Error, error.to_string(), None);
    }
}

/// The daily check, when automatic updates are on and one is due.
fn automatic(cx: &mut App) {
    let prefs = &cx.global::<Otake>().prefs;
    if prefs.update_automatically && update::check_due(prefs.last_update_check, update::now_ms()) {
        round(cx);
    }
}

/// One round: ask GitHub, and install the release when it is newer and this
/// program can replace itself with it.
fn round(cx: &mut App) {
    let otake = cx.global_mut::<Otake>();
    otake.prefs.last_update_check = Some(update::now_ms());
    otake.prefs.save();
    let runtime = cx.global::<Updates>().runtime.clone();
    cx.spawn(async move |_: &mut AsyncApp| {
        let Ok(status) = runtime.spawn(update::check(false)).await else {
            return;
        };
        if status.available
            && status.install == Install::SelfReplace
            && status.state != State::Ready
        {
            // A failure is in the status, which the About section shows.
            let _ = runtime.spawn(update::install()).await;
        }
    })
    .detach();
}

/// Shows what changed: a ready version, or one this program cannot install
/// itself. Each is announced once.
fn apply(status: Status, cx: &mut App) {
    let mut next = cx.global::<Updates>().clone();
    let mut announcement = None;
    if status.state == State::Ready && next.announced_ready != status.latest {
        next.announced_ready.clone_from(&status.latest);
        if let Some(version) = &status.latest {
            announcement = Some((
                ToastKind::Ok,
                format!("Otake {version} is ready."),
                ToastAction::new("Restart", |_, cx| restart(cx)),
            ));
        }
    } else if status.state == State::Idle
        && status.available
        && status.install != Install::SelfReplace
        && next.announced_available != status.latest
    {
        next.announced_available.clone_from(&status.latest);
        if let Some(version) = &status.latest {
            let page = status
                .notes_url
                .clone()
                .unwrap_or_else(|| RELEASES.to_owned());
            announcement = Some((
                ToastKind::Info,
                format!("Otake {version} is available."),
                ToastAction::new("See release", move |_, cx| cx.open_url(&page)),
            ));
        }
    }
    next.status = status;
    cx.set_global(next);
    if let Some((kind, message, action)) = announcement {
        toast(cx, kind, message, Some(action));
    }
}

/// Shows a toast in the window: with an action it stays until the action or
/// its close button is used.
fn toast(cx: &mut App, kind: ToastKind, message: String, action: Option<ToastAction>) {
    let Some(window) = cx.windows().into_iter().next() else {
        return;
    };
    let _ = cx.update_window(window, move |_, window, cx| match action {
        Some(action) => show_action_toast(window, cx, kind, message, action),
        None => show_toast(window, cx, kind, message),
    });
}

/// The state of an update as the About section words it.
pub fn describe(status: &Status) -> String {
    let state = match status.state {
        State::Checking => "Checking…".to_owned(),
        State::Downloading => match status.progress {
            Some(percent) => format!("Downloading {percent}%"),
            None => "Downloading…".to_owned(),
        },
        State::Ready => format!(
            "Otake {} is ready",
            status.latest.as_deref().unwrap_or_default()
        ),
        State::Failed => status
            .message
            .clone()
            .unwrap_or_else(|| "The check failed.".to_owned()),
        State::Idle if status.available => format!(
            "Otake {} is available.",
            status.latest.as_deref().unwrap_or_default()
        ),
        State::Idle if status.checked.is_some() => "Up to date".to_owned(),
        State::Idle => "Not checked yet".to_owned(),
    };
    format!("{} ({state})", status.current)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(state: State, available: bool) -> Status {
        Status {
            current: "0.4.0".into(),
            latest: Some("0.4.1".into()),
            available,
            checked: Some(1),
            notes_url: None,
            install: Install::SelfReplace,
            state,
            progress: None,
            message: None,
        }
    }

    #[test]
    fn the_version_line_says_what_is_going_on() {
        assert_eq!(describe(&status(State::Idle, false)), "0.4.0 (Up to date)");
        assert_eq!(
            describe(&status(State::Idle, true)),
            "0.4.0 (Otake 0.4.1 is available.)"
        );
        assert_eq!(
            describe(&status(State::Ready, true)),
            "0.4.0 (Otake 0.4.1 is ready)"
        );
        let mut downloading = status(State::Downloading, true);
        downloading.progress = Some(42);
        assert_eq!(describe(&downloading), "0.4.0 (Downloading 42%)");
    }
}
