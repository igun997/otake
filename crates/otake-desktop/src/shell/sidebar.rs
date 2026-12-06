//! The left sidebar: the workspace, the places to go, the files, the state
//! of the engine. Measures follow `LeftSidebar.svelte`, `FilesPanel.svelte`
//! and `SidebarFooter.svelte` of the web UI.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, uniform_list, ClickEvent, Context, Div, FontWeight, Hsla, SharedString, Stateful,
    Window,
};

use crate::actions::*;
use crate::api::Kind;
use crate::assets::IconName;
use crate::paths::{self, TreeRow};
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui;
use crate::workspace::Workspace;

use super::Frame;

/// A sidebar row inside the 8 px gutter: 30 px high, 6 px corners.
fn row(id: impl Into<gpui_kit::ElementId>, palette: &Palette) -> Stateful<Div> {
    let (hover, pressed) = (palette.bg_hover, palette.bg_active);
    div()
        .id(id)
        .h(theme::ROW_H)
        .w_full()
        .flex()
        .items_center()
        .rounded(theme::RADIUS)
        .text_size(theme::TEXT_UI)
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.text_sidebar)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
}

/// The 22 px box an icon of a navigation row sits in.
fn icon_box(icon: IconName, palette: &Palette) -> Div {
    div()
        .size(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(ui::icon(icon, px(16.), palette.icon))
}

fn nav(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    palette: &Palette,
    action: impl Fn(&mut Window, &mut gpui_kit::App) + 'static,
) -> Stateful<Div> {
    row(id, palette)
        .gap_2()
        .pl(px(4.))
        .pr(px(6.))
        .child(icon_box(icon, palette))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .on_click(move |_: &ClickEvent, window, cx| action(window, cx))
}

fn dispatch(
    action: impl gpui_kit::Action + Clone,
) -> impl Fn(&mut Window, &mut gpui_kit::App) + 'static {
    move |window, cx| window.dispatch_action(Box::new(action.clone()), cx)
}

/// The square with the workspace's initial.
fn tile(name: &str, palette: &Palette) -> Div {
    let initial: String = name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".into());
    div()
        .size(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS)
        .bg(palette.text)
        .text_color(palette.bg)
        .text_size(theme::TEXT_SMALL)
        .font_weight(FontWeight::SEMIBOLD)
        .child(initial)
}

fn head(name: &str, palette: &Palette, cx: &mut Context<Frame>) -> impl IntoElement {
    let hover = palette.bg_hover;
    div()
        .group("sidebar-head")
        .h(theme::TOPBAR_H)
        .flex_none()
        .px_2()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(
            div()
                .id("switch-workspace")
                .flex_1()
                .min_w_0()
                .h(px(32.))
                .px(px(6.))
                .flex()
                .items_center()
                .gap_2()
                .rounded(theme::RADIUS)
                .text_size(theme::TEXT_UI)
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.text)
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(|_, window, cx| window.dispatch_action(Box::new(SwitchWorkspace), cx))
                .child(tile(name, palette))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(name.to_owned())),
                )
                .child(ui::icon(IconName::ChevronDown, px(14.), palette.icon)),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(2.))
                .invisible()
                .group_hover("sidebar-head", |style| style.visible())
                .child(
                    ui::icon_button(
                        "hide-sidebar",
                        IconName::PanelLeft,
                        "Hide sidebar",
                        px(24.),
                        cx,
                    )
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleSidebar), cx)),
                )
                .child(
                    ui::icon_button("new-note", IconName::SquarePen, "New note", px(24.), cx)
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(NewNote), cx)),
                ),
        )
}

fn tree_row(
    index: usize,
    item: &TreeRow,
    active: bool,
    palette: &Palette,
    cx: &mut Context<Frame>,
) -> impl IntoElement {
    let folder = item.kind == Kind::Folder;
    let path = item.path.clone();
    let chevron = if folder {
        div()
            .w(px(16.))
            .flex_none()
            .flex()
            .justify_center()
            .child(ui::icon(
                if item.expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                },
                px(14.),
                palette.icon,
            ))
    } else {
        div().w(px(16.)).flex_none()
    };
    row(("tree-row", index), palette)
        .gap(px(6.))
        .pl(px(4. + item.depth as f32 * 12.))
        .pr(px(4.))
        .when(active, |row| {
            row.bg(palette.bg_active).text_color(palette.text)
        })
        .child(chevron)
        .child(ui::icon(
            ui::kind_icon(item.kind, item.expanded),
            px(16.),
            palette.icon,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(SharedString::from(item.name.clone())),
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.workspace.update(cx, |workspace, cx| {
                if folder {
                    workspace.toggle_folder(&path, cx);
                } else {
                    workspace.open_path(&path, cx);
                }
            });
        }))
}

fn files(frame: &mut Frame, palette: &Palette, cx: &mut Context<Frame>) -> impl IntoElement {
    let workspace = frame.workspace.read(cx);
    let rows = Rc::new(workspace.tree_rows());
    let active: Option<String> = workspace
        .active()
        .and_then(|tab| tab.path())
        .map(str::to_owned);
    let empty = rows.is_empty();
    let palette_for_rows = palette.clone();

    div()
        .group("files")
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(
            div()
                .h(theme::ROW_H)
                .flex_none()
                .pl(px(18.))
                .pr_2()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(4.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(theme::TEXT_SMALL)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.text_faint)
                        .child("Files"),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .gap(px(2.))
                        .invisible()
                        .group_hover("files", |style| style.visible())
                        .child(
                            ui::icon_button(
                                "new-folder",
                                IconName::FolderPlus,
                                "New folder",
                                px(24.),
                                cx,
                            )
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(NewFolder), cx)
                            }),
                        )
                        .child(
                            ui::icon_button(
                                "collapse-all",
                                IconName::ChevronsDownUp,
                                "Collapse all folders",
                                px(24.),
                                cx,
                            )
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.workspace
                                        .update(cx, |workspace, cx| workspace.collapse_all(cx));
                                },
                            )),
                        ),
                ),
        )
        .when(empty, |files| {
            files.child(
                div()
                    .px(px(18.))
                    .py_2()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(palette.text_muted)
                    .child("No files yet."),
            )
        })
        .child(
            uniform_list(
                "tree",
                rows.len(),
                cx.processor(move |_: &mut Frame, range: Range<usize>, _, cx| {
                    range
                        .map(|index| {
                            let item = &rows[index];
                            let is_active = active.as_deref() == Some(item.path.as_str());
                            tree_row(index, item, is_active, &palette_for_rows, cx)
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&frame.tree_scroll)
            .flex_1()
            .min_h_0()
            .px_2()
            .pb(px(24.)),
        )
}

/// A dot in the color of a state.
fn dot(color: Hsla) -> Div {
    div().size(px(7.)).flex_none().rounded_full().bg(color)
}

fn status_line(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(22.))
        .w_full()
        .min_w_0()
        .px(px(6.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(theme::RADIUS_SM)
}

fn footer(workspace: &Workspace, palette: &Palette) -> impl IntoElement {
    let (hover, text) = (palette.bg_hover, palette.text);
    let adapter = workspace.status.as_ref().map(|status| &status.adapter);
    let engine = adapter.map_or(String::new(), |adapter| {
        if adapter.kind == "uteke" {
            format!("uteke {}", adapter.mode.as_deref().unwrap_or_default())
                .trim()
                .to_owned()
        } else {
            "Keyword search".to_owned()
        }
    });
    let state = adapter.map_or("starting", |adapter| adapter.state.as_str());
    let state_color = |state: &str| match state {
        "ready" => palette.ok,
        "starting" => palette.warn,
        _ => palette.danger,
    };
    let engine_label = if engine.is_empty() {
        "Loading status…".to_owned()
    } else {
        format!(
            "{engine} · {}",
            if matches!(state, "ready" | "starting") {
                state
            } else {
                "unavailable"
            }
        )
    };

    let sync = workspace
        .remote
        .as_ref()
        .filter(|remote| remote.linked)
        .map(|remote| {
            let label = match remote.state.as_str() {
                "error" => "Sync error".to_owned(),
                "offline" => "Offline".to_owned(),
                "syncing" if remote.pending > 0 => format!("Syncing · {} left", remote.pending),
                "syncing" => "Syncing".to_owned(),
                _ if remote.pending > 0 => format!("{} to sync", remote.pending),
                _ => "Synced".to_owned(),
            };
            let color = match remote.state.as_str() {
                "error" => palette.danger,
                "idle" if remote.pending == 0 => palette.ok,
                _ => palette.warn,
            };
            (label, color)
        });

    let index = workspace
        .status
        .as_ref()
        .map(|status| status.index)
        .filter(|index| index.total > 0 || index.running);
    let media = workspace
        .status
        .as_ref()
        .map(|status| &status.media)
        .filter(|media| media.queued > 0 || media.processing.is_some())
        .map(|media| {
            let progress = media.processing.as_deref().map(|path| {
                let percent = media.progress.map_or(String::new(), |p| format!(" {p}%"));
                format!(", {}{percent}", paths::basename(path))
            });
            format!(
                "Media: {} queued{}",
                media.queued,
                progress.unwrap_or_default()
            )
        });

    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(1.))
        .pt(px(6.))
        .px_2()
        .pb_2()
        .border_t_1()
        .border_color(palette.border)
        .text_size(theme::TEXT_SMALL)
        .text_color(palette.text_muted)
        .child(
            status_line("engine-status")
                .cursor_pointer()
                .hover(move |style| style.bg(hover).text_color(text))
                .on_click(|_, window, cx| window.dispatch_action(Box::new(OpenSettings), cx))
                .child(dot(state_color(state)))
                .child(div().min_w_0().truncate().child(engine_label)),
        )
        .when_some(sync, |footer, (label, color)| {
            footer.child(
                status_line("sync-status")
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover).text_color(text))
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(OpenSettings), cx))
                    .child(dot(color))
                    .child(div().min_w_0().truncate().child(label)),
            )
        })
        .when_some(index, |footer, index| {
            footer.child(
                status_line("index-status")
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(format!("Index {}/{}", index.indexed, index.total)),
                    )
                    .when(index.failed > 0, |line| {
                        line.child(
                            div()
                                .text_color(palette.warn)
                                .child(format!("· {} failed", index.failed)),
                        )
                    }),
            )
        })
        .when_some(media, |footer, media| {
            footer.child(status_line("media-status").child(div().min_w_0().truncate().child(media)))
        })
}

pub(super) fn render(
    frame: &mut Frame,
    _window: &mut Window,
    cx: &mut Context<Frame>,
) -> impl IntoElement {
    let palette = cx.palette().clone();
    let workspace_entity = frame.workspace.clone();
    let name = workspace_entity.read(cx).info.name.clone();
    let head = head(&name, &palette, cx);
    let files = files(frame, &palette, cx);
    let workspace = workspace_entity.read(cx);
    let graph = workspace_entity.clone();

    div()
        .w(theme::SIDEBAR_W)
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .bg(palette.bg_sidebar)
        .child(head)
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(1.))
                .px_2()
                .child(nav(
                    "nav-search",
                    IconName::Search,
                    "Search",
                    &palette,
                    dispatch(OpenSearch),
                ))
                .child(nav(
                    "nav-today",
                    IconName::CalendarDays,
                    "Today",
                    &palette,
                    dispatch(OpenToday),
                ))
                .child(nav(
                    "nav-graph",
                    IconName::Network,
                    "Graph view",
                    &palette,
                    move |_, cx| graph.update(cx, |workspace, cx| workspace.open_graph(cx)),
                ))
                .child(nav(
                    "nav-tags",
                    IconName::Tag,
                    "Tags",
                    &palette,
                    dispatch(OpenTags),
                )),
        )
        .child(files)
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .px_2()
                .mt(px(4.))
                .mb(px(4.))
                .child(nav(
                    "nav-settings",
                    IconName::Settings,
                    "Settings",
                    &palette,
                    dispatch(OpenSettings),
                )),
        )
        .child(footer(workspace, &palette))
}
