//! The switcher: every workspace of this Otake, and the rows that add one.
//! From `web/src/lib/dialogs/WorkspaceSwitcher.svelte`: a 300 px popover under
//! the workspace name in the sidebar, which dims nothing. Its first row has
//! the focus, the arrow keys move through the rows, Enter picks one, and
//! Escape or a click outside closes it.

use gpui_kit::prelude::*;
use gpui_kit::FontWeight;
use gpui_kit::{
    div, point, px, size, App, Bounds, Context, Div, ElementId, Entity, FocusHandle, KeyDownEvent,
    Render, Stateful, Subscription, Window,
};

use super::names::{can_close, can_switch, chips, split_path, Chip};
use super::{choice_on, run, Run};
use crate::api::{Mode, WorkspaceInfo};
use crate::app::{AppModel, OtakeContext as _};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{self, chip, icon_button, Button, ConfirmPrompt, Popover, Tone};

/// The sidebar control the switcher opens under. It records its bounds
/// while it is drawn (`ui::track_anchor`).
pub const ANCHOR: &str = "switch-workspace";

/// The switcher opens under its control, or at the top left corner when the
/// control is not drawn (the sidebar is hidden), as the web places it. A click
/// on it while the switcher is open closes the switcher.
pub(super) fn open(app: &Entity<AppModel>, window: &mut Window, cx: &mut App) {
    if ui::popover_open(window, cx) {
        ui::close_popover(window, cx);
        return;
    }
    app.update(cx, |model, cx| model.reload(cx));
    let body = cx.new(|cx| Switcher::new(app.clone(), cx));
    let first = body.read(cx).first_stop();
    let anchor = ui::anchor_bounds(ANCHOR, cx)
        .unwrap_or_else(|| Bounds::new(point(px(8.), px(44.)), size(px(0.), px(0.))));
    ui::open_popover(
        window,
        cx,
        Popover::new(anchor, px(300.)).body(body).focus(first),
    );
}

struct Switcher {
    app: Entity<AppModel>,
    /// The focus handles of the rows the arrow keys move through, in the order
    /// the last frame drew them. A handle stays with its position from frame
    /// to frame, so the first one can be given the focus before the first draw.
    stops: Vec<FocusHandle>,
    /// How many rows of `stops` the last frame drew.
    drawn: usize,
    _watch: Subscription,
}

impl Switcher {
    fn new(app: Entity<AppModel>, cx: &mut Context<Self>) -> Self {
        let watch = cx.observe(&app, |_, _, cx| cx.notify());
        Self {
            app,
            stops: vec![cx.focus_handle()],
            drawn: 0,
            _watch: watch,
        }
    }

    /// The row the focus goes to when the switcher opens.
    fn first_stop(&self) -> FocusHandle {
        self.stops[0].clone()
    }

    /// The handle of the next row to draw, in draw order.
    fn stop(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        let at = self.drawn;
        self.drawn += 1;
        if self.stops.len() <= at {
            let handle = cx.focus_handle();
            self.stops.push(handle);
        }
        self.stops[at].clone()
    }

    /// Up and down move the focus through the rows, wrapping at the ends.
    fn arrow(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let forward = match event.keystroke.key.as_str() {
            "down" => true,
            "up" => false,
            _ => return,
        };
        let count = self.drawn;
        if count == 0 {
            return;
        }
        cx.stop_propagation();
        let current = self.stops[..count]
            .iter()
            .position(|handle| handle.is_focused(window));
        let next = match (current, forward) {
            (Some(at), true) => (at + 1) % count,
            (Some(at), false) => (at + count - 1) % count,
            (None, true) => 0,
            (None, false) => count - 1,
        };
        window.focus(&self.stops[next], cx);
    }
}

impl Render for Switcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette().clone();
        self.drawn = 0;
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
            let pick = can_switch(info, is_current).then(|| self.stop(cx));
            list = list.child(workspace_row(
                &app,
                Row {
                    index: i,
                    info,
                    current: is_current,
                    admin,
                    pick,
                },
                window,
                cx,
            ));
        }

        let new_focus = self.stop(cx);
        let mut panel = div()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(Self::arrow))
            .child(list)
            .child(div().my(px(4.)).mx(px(4.)).child(ui::hairline(cx)));
        panel = panel.child(action(
            "switcher-new",
            IconName::Plus,
            "New workspace",
            new_focus,
            run({
                let app = app.clone();
                move |window, cx| {
                    ui::close_popover(window, cx);
                    super::open_new(&app, window, cx);
                }
            }),
            cx,
        ));
        if desktop {
            let folder_focus = self.stop(cx);
            panel = panel.child(action(
                "switcher-open-folder",
                IconName::FolderOpen,
                "Open folder…",
                folder_focus,
                run({
                    let app = app.clone();
                    move |window, cx| {
                        ui::close_popover(window, cx);
                        super::open_folder(&app, window, cx);
                    }
                }),
                cx,
            ));
            let clone_focus = self.stop(cx);
            panel = panel.child(action(
                "switcher-clone",
                IconName::CloudDownload,
                "Clone from a server…",
                clone_focus,
                run({
                    let app = app.clone();
                    move |window, cx| {
                        ui::close_popover(window, cx);
                        super::open_clone(&app, window, cx);
                    }
                }),
                cx,
            ));
        }
        panel
    }
}

/// One workspace of the list, as the rows of the list are drawn.
struct Row<'a> {
    index: usize,
    info: &'a WorkspaceInfo,
    current: bool,
    admin: bool,
    /// The focus handle of the row's switch control, when the row can be switched to.
    pick: Option<FocusHandle>,
}

/// One workspace of the list: a row to switch to it, with Close and Forget
/// behind it while the mouse is over the row or the row has the focus.
fn workspace_row(
    app: &Entity<AppModel>,
    row: Row,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let Row {
        index,
        info,
        current,
        admin,
        pick,
    } = row;
    let p = cx.palette().clone();
    let (dir, leaf) = split_path(&info.path);
    let (dir, leaf) = (dir.to_owned(), leaf.to_owned());
    let row_focus = ui::focus_handle_for(("workspace-row-focus", index).into(), window, cx);

    let switch = pick.is_some().then(|| {
        let (app, id) = (app.clone(), info.id.clone());
        run(move |window, cx| {
            app.update(cx, |model, cx| model.switch_to(&id, cx));
            ui::close_popover(window, cx);
        })
    });
    let initial = info
        .name
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_default();
    // The tile is the web's workspace tile: 24 px on the tag color.
    let tile = div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.))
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

    let mut pick_el = choice_on(("workspace", index), pick, switch, cx)
        .flex_1()
        .min_w_0()
        .gap(px(10.))
        .py(px(6.))
        .child(tile)
        .child(text);
    if current {
        pick_el = pick_el.child(ui::icon(IconName::Check, px(16.), p.text));
    }

    // The row takes the focus as a whole, so the buttons behind it show while
    // one of them has the focus.
    let shown = row_focus.contains_focused(window, cx);
    let mut actions = div()
        .flex()
        .items_center()
        .gap(px(2.))
        .flex_none()
        .pr(px(4.))
        .opacity(if shown { 1. } else { 0. })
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
            .on_click(move |_, window, cx| {
                ui::close_popover(window, cx);
                forget(app.clone(), info.clone(), window, cx);
            }),
        );
    }

    let p_hover = p.bg_hover;
    let mut row = div()
        .id(("workspace-row", index))
        .group("switcher-row")
        .track_focus(&row_focus)
        .flex()
        .items_center()
        .rounded(theme::RADIUS)
        .child(pick_el)
        .child(actions);
    if current {
        row = row.bg(p.bg_active);
    } else {
        row = row.hover(move |style| style.bg(p_hover));
    }
    row
}

/// One of the rows under the list: an icon and a label.
fn action(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    focus: FocusHandle,
    on_pick: Run,
    cx: &App,
) -> Stateful<Div> {
    let color = cx.palette().icon;
    choice_on(ElementId::from(id), Some(focus), Some(on_pick), cx)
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
