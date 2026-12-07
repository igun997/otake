//! About: the version and the state of updates, the workspace on screen, its
//! knowledge engine, and the two re-index actions. From the About section of
//! `SettingsDialog.svelte`.

use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, Div, Entity, SharedString};
use otake::update::{Install, State, Status};

use crate::app::{Otake, OtakeContext as _};
use crate::ui::{key_values, setting, show_toast, Button, Switch, ToastKind};
use crate::updates::{self, Updates};
use crate::workspace::Workspace;

pub fn render(workspace: &Entity<Workspace>, cx: &App) -> Div {
    let state = workspace.read(cx);
    let engine: SharedString = match &state.status {
        Some(status) => format!("{}: {}", status.adapter.state, status.adapter.message).into(),
        None => "Loading…".into(),
    };
    let status = &cx.global::<Updates>().status;
    let automatic = cx.global::<Otake>().prefs.update_automatically;
    let items = [
        ("Version", SharedString::from(updates::describe(status))),
        ("Workspace", SharedString::from(state.info.name.clone())),
        ("Path", SharedString::from(state.info.path.clone())),
        ("Knowledge engine", engine),
    ];
    let automatic_row = setting(
        "Update automatically",
        "Otake asks GitHub for the latest release once a day, and installs a newer one by itself when it can.",
        Switch::new("update-automatically", automatic)
            .on_change(|on, _, cx| updates::set_automatic(on, cx)),
        cx,
    );
    let actions = div()
        .flex()
        .flex_wrap()
        .gap(px(8.))
        .mt(px(4.))
        .child(reindex_button(
            "about-reindex",
            workspace,
            false,
            "Re-index workspace",
        ))
        .child(reindex_button(
            "about-reindex-full",
            workspace,
            true,
            "Full re-index",
        ));
    div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .min_w_0()
        .child(key_values(&items, cx))
        .child(update_actions(status))
        .child(automatic_row)
        .child(actions)
}

/// The buttons of the update: check now, and what the state offers next.
fn update_actions(status: &Status) -> Div {
    let busy = matches!(status.state, State::Checking | State::Downloading);
    let row = div().flex().flex_wrap().gap(px(8.)).mt(px(4.)).child(
        Button::new("about-check-updates")
            .label("Check for updates")
            .disabled(busy)
            .on_click(|_, cx| updates::check_now(cx)),
    );
    match status.state {
        State::Ready => row.child(
            Button::new("about-restart-update")
                .label("Restart to update")
                .primary()
                .on_click(|_, cx| updates::restart(cx)),
        ),
        State::Checking | State::Downloading => row,
        _ if status.available && status.install == Install::SelfReplace => row.child(
            Button::new("about-install-update")
                .label("Install update")
                .on_click(|_, cx| updates::install_now(cx)),
        ),
        _ if status.available => {
            let page = status
                .notes_url
                .clone()
                .unwrap_or_else(|| updates::RELEASES.to_owned());
            row.child(
                Button::new("about-see-release")
                    .label("See release")
                    .on_click(move |_, cx| cx.open_url(&page)),
            )
        }
        _ => row,
    }
}

fn reindex_button(
    id: &'static str,
    workspace: &Entity<Workspace>,
    full: bool,
    label: &'static str,
) -> Button {
    let workspace = workspace.clone();
    Button::new(id).label(label).on_click(move |window, cx| {
        let workspace_id = workspace.read(cx).id().to_owned();
        let call = cx.api().reindex(&workspace_id, full);
        window
            .spawn(cx, async move |cx| {
                let answer = call.await;
                cx.update(|window, cx| match answer {
                    Ok(()) => show_toast(
                        window,
                        cx,
                        ToastKind::Ok,
                        if full {
                            "Full re-index started."
                        } else {
                            "Re-index started."
                        },
                    ),
                    Err(e) => show_toast(window, cx, ToastKind::Error, e.message),
                })
                .ok();
            })
            .detach();
    })
}
