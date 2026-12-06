//! About: the version, the workspace on screen, its knowledge engine, and the
//! two re-index actions. From the About section of `SettingsDialog.svelte`.

use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, Div, Entity, SharedString};

use crate::app::OtakeContext as _;
use crate::ui::{key_values, show_toast, Button, ToastKind};
use crate::workspace::Workspace;

pub fn render(workspace: &Entity<Workspace>, version: &str, cx: &App) -> Div {
    let state = workspace.read(cx);
    let engine: SharedString = match &state.status {
        Some(status) => format!("{}: {}", status.adapter.state, status.adapter.message).into(),
        None => "Loading…".into(),
    };
    let items = [
        ("Version", SharedString::from(version.to_owned())),
        ("Workspace", SharedString::from(state.info.name.clone())),
        ("Path", SharedString::from(state.info.path.clone())),
        ("Knowledge engine", engine),
    ];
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
        .child(actions)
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
