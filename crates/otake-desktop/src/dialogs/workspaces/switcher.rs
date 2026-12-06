//! The switcher: every workspace of this Otake, and the rows that add one.
//! From `web/src/lib/dialogs/WorkspaceSwitcher.svelte`. The web shows it as a
//! popover under the workspace name; here it is the window's dialog, placed
//! near the top (the shared modal cannot anchor to the name).

use gpui_kit::prelude::*;
use gpui_kit::FontWeight;
use gpui_kit::{
    div, px, App, Context, Div, ElementId, Entity, Render, Stateful, Subscription, Window,
};

use super::names::{can_close, can_switch, chips, split_path, Chip};
use super::{choice, run, Run};
use crate::api::{Mode, WorkspaceInfo};
use crate::app::{AppModel, OtakeContext as _};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{self, chip, icon_button, Button, ConfirmPrompt, Modal, ModalSize, Tone};

/// The switcher is the dialog of the window. It is opened from an action, not
/// while a frame is drawn, so the dialog takes the focus itself, and Tab reaches
/// the rows. The list is read again on each opening, so a folder that went away
/// or came back shows as it is now, as the web's list does.
pub(super) fn open(app: &Entity<AppModel>, window: &mut Window, cx: &mut App) {
    app.update(cx, |model, cx| model.reload(cx));
    let body = cx.new(|cx| Switcher::new(app.clone(), cx));
    ui::open_modal(
        window,
        cx,
        Modal::new("Workspaces")
            .size(ModalSize::Small)
            .top()
            .bare()
            .closable(false)
            .body(body),
    );
}

struct Switcher {
    app: Entity<AppModel>,
    _watch: Subscription,
}

impl Switcher {
    fn new(app: Entity<AppModel>, cx: &mut Context<Self>) -> Self {
        let watch = cx.observe(&app, |_, _, cx| cx.notify());
        Self { app, _watch: watch }
    }
}

impl Render for Switcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette().clone();
        let model = self.app.read(cx);
        let current = model.current.as_ref().map(|w| w.read(cx).id().to_owned());
        let workspaces = model.workspaces().to_vec();
        let (admin, desktop) = model.info.as_ref().map_or((false, false), |info| {
            (info.admin, info.mode == Mode::Desktop)
        });
        let app = self.app.clone();

        let mut list = div().flex().flex_col().gap(px(1.));
        if workspaces.is_empty() {
            list = list.child(
                div()
                    .p(px(8.))
                    .text_size(theme::TEXT_SMALL)
                    .text_color(p.text_muted)
                    .child("No workspaces yet."),
            );
        }
        for (i, info) in workspaces.iter().enumerate() {
            let is_current = current.as_deref() == Some(info.id.as_str());
            list = list.child(workspace_row(&app, i, info, is_current, admin, window, cx));
        }

        let mut panel = div()
            .flex()
            .flex_col()
            .p(px(4.))
            .child(list)
            .child(div().my(px(4.)).mx(px(4.)).child(ui::hairline(cx)));
        panel = panel.child(action(
            "switcher-new",
            IconName::Plus,
            "New workspace",
            run({
                let app = app.clone();
                move |window, cx| super::open_new(&app, window, cx)
            }),
            window,
            cx,
        ));
        if desktop {
            panel = panel.child(action(
                "switcher-open-folder",
                IconName::FolderOpen,
                "Open folder…",
                run({
                    let app = app.clone();
                    move |window, cx| super::open_folder(&app, window, cx)
                }),
                window,
                cx,
            ));
            panel = panel.child(action(
                "switcher-clone",
                IconName::CloudDownload,
                "Clone from a server…",
                run({
                    let app = app.clone();
                    move |window, cx| super::open_clone(&app, window, cx)
                }),
                window,
                cx,
            ));
        }
        panel
    }
}

/// One workspace of the list: a row to switch to it, with Close and Forget
/// behind it when the mouse is over the row.
fn workspace_row(
    app: &Entity<AppModel>,
    index: usize,
    info: &WorkspaceInfo,
    current: bool,
    admin: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let p = cx.palette().clone();
    let (dir, leaf) = split_path(&info.path);
    let (dir, leaf) = (dir.to_owned(), leaf.to_owned());

    let switch = can_switch(info, current).then(|| {
        let (app, id) = (app.clone(), info.id.clone());
        run(move |window, cx| {
            app.update(cx, |model, cx| model.switch_to(&id, cx));
            ui::close_modal(window, cx);
        })
    });
    let initial = info
        .name
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_default();
    let tile = div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(24.))
        .h(px(24.))
        .rounded(theme::RADIUS_SM)
        .bg(p.bg_tag)
        .text_size(theme::TEXT_SMALL)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text)
        .child(initial);

    let mut name_line = div().flex().items_center().gap(px(6.)).min_w_0().child(
        div()
            .min_w_0()
            .truncate()
            .text_size(theme::TEXT_UI)
            .font_weight(FontWeight::MEDIUM)
            .child(info.name.clone()),
    );
    for state in chips(info) {
        name_line = name_line.child(match state {
            Chip::Linked => chip(state.text(), Tone::Ok, cx),
            Chip::Missing => chip(state.text(), Tone::Warn, cx),
        });
    }
    let text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(name_line)
        .child(
            div()
                .flex()
                .min_w_0()
                .text_size(theme::TEXT_SMALL)
                .text_color(p.text_muted)
                .whitespace_nowrap()
                .child(div().flex_shrink(1.).min_w_0().truncate().child(dir))
                .child(div().flex_none().child(leaf)),
        );

    let mut pick = choice(("workspace", index), switch, window, cx)
        .flex_1()
        .min_w_0()
        .gap(px(10.))
        .py(px(6.))
        .child(tile)
        .child(text);
    if current {
        pick = pick.child(ui::icon(IconName::Check, px(16.), p.text));
    }

    let mut actions = div()
        .flex()
        .items_center()
        .gap(px(2.))
        .flex_none()
        .pr(px(4.))
        .opacity(0.)
        .group_hover("switcher-row", |style| style.opacity(1.));
    if can_close(info, current) {
        let (app, id) = (app.clone(), info.id.clone());
        actions = actions.child(
            Button::new(("workspace-close", index))
                .label("Close")
                .ghost()
                .small()
                .on_click(move |window, cx| close(app.clone(), id.clone(), window, cx)),
        );
    }
    if admin {
        let (app, info) = (app.clone(), info.clone());
        actions = actions.child(
            icon_button(
                ("workspace-forget", index),
                IconName::Trash,
                "Forget (the files stay)",
                px(28.),
                cx,
            )
            .on_click(move |_, window, cx| forget(app.clone(), info.clone(), window, cx)),
        );
    }

    let mut row = div()
        .id(("workspace-row", index))
        .group("switcher-row")
        .flex()
        .items_center()
        .rounded(theme::RADIUS)
        .hover(move |style| style.bg(p.bg_hover))
        .child(pick)
        .child(actions);
    if current {
        row = row.bg(p.bg_active);
    }
    row
}

/// One of the rows under the list: an icon and a label.
fn action(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    on_pick: Run,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let color = cx.palette().icon;
    choice(ElementId::from(id), Some(on_pick), window, cx)
        .h(px(28.))
        .whitespace_nowrap()
        .child(ui::icon(icon, px(16.), color))
        .child(label)
}

/// Stops the engine of a workspace. It stays listed and opens again on its
/// next request; the list is read again.
fn close(app: Entity<AppModel>, id: String, window: &mut Window, cx: &mut App) {
    let call = cx.api().close_workspace(&id);
    window
        .spawn(cx, async move |cx| match call.await {
            Ok(()) => {
                app.update(cx, |model, cx| model.reload(cx));
            }
            Err(e) => {
                cx.update(|window, cx| super::report(window, cx, &e)).ok();
            }
        })
        .detach();
}

/// Removes a workspace from this Otake after the user agrees. Its files stay
/// where they are.
fn forget(app: Entity<AppModel>, info: WorkspaceInfo, window: &mut Window, cx: &mut App) {
    let answer = ui::ask_confirm(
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
        .spawn(cx, async move |cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            match api.forget_workspace(&info.id).await {
                Ok(()) => {
                    app.update(cx, |model, cx| model.dropped(&info.id, cx));
                }
                Err(e) => {
                    cx.update(|window, cx| super::report(window, cx, &e)).ok();
                }
            }
        })
        .detach();
}
