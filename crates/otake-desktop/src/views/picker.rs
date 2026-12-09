//! The list of workspaces: shown when there is no workspace to show, or when
//! the user asks for the list. Measures and strings follow
//! `web/src/lib/views/WorkspacePicker.svelte`.

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, svg, AnyElement, App, AsyncWindowContext, ClickEvent, Div, Entity, FontWeight,
    Stateful, Window,
};

use crate::api::{Mode, WorkspaceInfo};
use crate::app::{AppModel, OtakeContext};
use crate::assets::{self, IconName};
use crate::dialogs::workspaces;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{
    self, ask_confirm, icon_button, show_toast, ConfirmPrompt, Menu, MenuItem, ToastKind,
};

/// What a recent workspace says under its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    /// Its folder is gone: the row cannot be opened.
    Missing,
    /// It is linked to a server, which is named.
    Linked(String),
    Plain,
}

/// The note of a recent workspace. A missing folder comes before the link.
pub fn note(info: &WorkspaceInfo) -> Note {
    if !info.exists {
        Note::Missing
    } else if let Some(remote) = &info.remote {
        Note::Linked(remote.name.clone())
    } else {
        Note::Plain
    }
}

/// The picker: the app's mark and name, the recent workspaces, and the ways
/// to add one.
pub fn picker(app: &Entity<AppModel>, cx: &App) -> AnyElement {
    let model = app.read(cx);
    let info = model.info.as_ref();
    let version = info.map(|info| info.version.clone()).unwrap_or_default();
    let admin = info.is_some_and(|info| info.admin);
    let desktop = info.is_some_and(|info| info.mode == Mode::Desktop);
    let root = info.and_then(|info| info.root.clone());
    let list = model.workspaces().to_vec();

    let stack = div()
        .w(px(440.))
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(28.))
        .child(brand(&version, cx))
        .child(recent(app, &list, admin, cx))
        .child(actions(app, desktop, cx))
        .when_some(root.filter(|_| !desktop), |stack, root| {
            stack.child(
                div()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(cx.palette().text_muted)
                    .child(format!("New workspaces are folders under {root}.")),
            )
        });

    div()
        .id("picker")
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p(px(24.))
        .overflow_y_scrollbar()
        .child(stack)
        .into_any_element()
}

/// The mark, the name, what the app is for and its version.
fn brand(version: &str, cx: &App) -> Div {
    let palette = cx.palette();
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(6.))
        .child(
            svg()
                .data(assets::MARK)
                .size(px(40.))
                .text_color(palette.text),
        )
        .child(
            div()
                .mt(px(8.))
                .text_size(px(22.))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(px(28.6))
                .child("Otake"),
        )
        .child(
            div()
                .text_size(theme::TEXT_UI)
                .text_color(palette.text_muted)
                .child("Your notes, linked and searchable"),
        )
        .child(
            div()
                .text_size(theme::TEXT_SMALL)
                .text_color(palette.text_faint)
                .child(format!("Version {version}")),
        )
}

/// The recent workspaces, most recent first. Without any, a line says so.
fn recent(app: &Entity<AppModel>, list: &[WorkspaceInfo], admin: bool, cx: &App) -> Div {
    let palette = cx.palette();
    let body = if list.is_empty() {
        div()
            .px(px(10.))
            .py(px(2.))
            .text_size(theme::TEXT_UI)
            .text_color(palette.text_muted)
            .child("No workspaces yet.")
    } else {
        div().flex().flex_col().gap(px(2.)).children(
            list.iter()
                .enumerate()
                .map(|(index, info)| recent_row(app, index, info, admin, cx)),
        )
    };
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .mb(px(6.))
                .px(px(10.))
                .text_size(theme::TEXT_SMALL)
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.text_muted)
                .child("Workspaces"),
        )
        .child(body)
}

/// One recent workspace: the row that opens it, and for admins a menu.
fn recent_row(
    app: &Entity<AppModel>,
    index: usize,
    info: &WorkspaceInfo,
    admin: bool,
    cx: &App,
) -> Div {
    let palette = cx.palette();
    let open = info.exists;
    let (line, color) = match note(info) {
        Note::Missing => (Some("Folder not found".to_owned()), palette.warn),
        Note::Linked(name) => (Some(format!("Linked to {name}")), palette.accent_strong),
        Note::Plain => (None, palette.text_muted),
    };

    let mut text = div()
        .id(("recent", index))
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(2.))
        .px(px(10.))
        .py(px(8.))
        .rounded(theme::RADIUS)
        .when(!open, |row| row.opacity(0.45))
        .child(
            div()
                .text_size(theme::TEXT_UI)
                .font_weight(FontWeight::MEDIUM)
                .child(info.name.clone()),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .truncate()
                .text_size(theme::TEXT_SMALL)
                .text_color(palette.text_muted)
                .child(info.path.clone()),
        )
        .when_some(line, |row, line| {
            row.child(
                div()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(color)
                    .child(line),
            )
        });
    if open {
        let hover = palette.bg_hover;
        let app = app.clone();
        let id = info.id.clone();
        text = text
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(move |_: &ClickEvent, _, cx| {
                app.update(cx, |model, cx| model.switch_to(&id, cx));
            });
    }

    let mut row = div().flex().items_center().gap(px(4.)).child(text);
    if admin {
        let more_app = app.clone();
        let more_info = info.clone();
        row = row.child(
            Menu::new(("recent-menu", index))
                .trigger(icon_button(
                    ("recent-more", index),
                    IconName::Ellipsis,
                    "More actions",
                    px(28.),
                    cx,
                ))
                .items(move |_, _| {
                    let app = more_app.clone();
                    let info = more_info.clone();
                    vec![MenuItem::new("Forget…", move |window, cx| {
                        forget(app.clone(), info.clone(), window, cx)
                    })
                    .danger()
                    .into()]
                }),
        );
    }
    row
}

/// The three ways to add a workspace; only the first one outside the desktop app.
fn actions(app: &Entity<AppModel>, desktop: bool, cx: &App) -> Div {
    let list = div().flex().flex_col().gap(px(2.)).child(action(
        "picker-new",
        IconName::Plus,
        "New workspace",
        app,
        workspaces::open_new,
        cx,
    ));
    if !desktop {
        return list;
    }
    list.child(action(
        "picker-open",
        IconName::FolderOpen,
        "Open folder as workspace",
        app,
        workspaces::open_folder,
        cx,
    ))
    .child(action(
        "picker-clone",
        IconName::Cloud,
        "Clone from a server",
        app,
        workspaces::open_clone,
        cx,
    ))
}

/// One row of the actions: an icon, then its label, 36 px high.
fn action(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    app: &Entity<AppModel>,
    run: fn(&Entity<AppModel>, &mut Window, &mut App),
    cx: &App,
) -> Stateful<Div> {
    let palette = cx.palette();
    let hover = palette.bg_hover;
    let app = app.clone();
    div()
        .id(id)
        .w_full()
        .h(px(36.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(theme::RADIUS)
        .text_size(theme::TEXT_UI)
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.text)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .child(ui::row_icon(icon, cx))
        .child(label)
        .on_click(move |_: &ClickEvent, window, cx| run(&app, window, cx))
}

/// Asks, then forgets the workspace: it leaves the list, its files stay where they are.
fn forget(app: Entity<AppModel>, info: WorkspaceInfo, window: &mut Window, cx: &mut App) {
    let answer = ask_confirm(
        window,
        cx,
        ConfirmPrompt::new(
            "Forget workspace?",
            format!(
                "\"{}\" is removed from this Otake. Its files stay where they are.",
                info.name
            ),
        )
        .ok("Forget")
        .danger(),
    );
    let api = cx.api();
    window
        .spawn(cx, async move |cx: &mut AsyncWindowContext| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let done = api.forget_workspace(&info.id).await;
            cx.update(|window, cx| match done {
                Ok(()) => app.update(cx, |model, cx| model.dropped(&info.id, cx)),
                Err(e) => show_toast(window, cx, ToastKind::Error, e.message),
            })
            .ok();
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::RemoteRef;

    fn info(exists: bool, remote: Option<&str>) -> WorkspaceInfo {
        WorkspaceInfo {
            id: "a".into(),
            name: "Notes".into(),
            path: "/notes".into(),
            open: false,
            exists,
            last_opened: 0,
            remote: remote.map(|name| RemoteRef {
                connection: "c".into(),
                name: name.into(),
            }),
            access: None,
        }
    }

    #[test]
    fn a_missing_folder_is_the_note_even_when_linked() {
        assert_eq!(note(&info(false, Some("Office"))), Note::Missing);
    }

    #[test]
    fn a_linked_workspace_names_its_server() {
        assert_eq!(
            note(&info(true, Some("Office"))),
            Note::Linked("Office".into())
        );
    }

    #[test]
    fn a_plain_workspace_has_no_note() {
        assert_eq!(note(&info(true, None)), Note::Plain);
    }
}
