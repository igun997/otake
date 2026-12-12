//! The left sidebar: the workspace, the places to go, the files, the state
//! of the engine. Measures follow `LeftSidebar.svelte`, `FilesPanel.svelte`
//! and `SidebarFooter.svelte` of the web UI.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, svg, uniform_list, ClickEvent, Context, Div, DragMoveEvent, Entity, ExternalPaths,
    FontWeight, Hsla, KeyDownEvent, Render, SharedString, Stateful, StyleRefinement, Window,
};

use crate::actions::*;
use crate::api::{Kind, ViewPlace};
use crate::assets;
use crate::assets::IconName;
use crate::paths::{self, TreeRow};
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui::{self, Menu, Opens};
use crate::workspace::{
    Target, Workspace, AGENT_KEY, GRAPH_KEY, HOME_KEY, SCHEDULES_KEY, TASKS_KEY,
};

use super::file_menu;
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
    glyph_box(ui::icon(icon, px(16.), palette.icon))
}

/// The Otake mark as the icon of a navigation row, in the same 22 px box.
fn mark_box(palette: &Palette) -> Div {
    glyph_box(
        gpui_kit::svg()
            .data(assets::MARK)
            .size(px(16.))
            .text_color(palette.icon),
    )
}

fn glyph_box(glyph: impl IntoElement) -> Div {
    div()
        .size(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(glyph)
}

/// A place of the sidebar. The open one is a raised row: surface-raised with the raised elevation.
fn nav(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    selected: bool,
    palette: &Palette,
    action: impl Fn(&mut Window, &mut gpui_kit::App) + 'static,
) -> Stateful<Div> {
    nav_row(
        id,
        icon_box(icon, palette),
        label,
        selected,
        palette,
        action,
    )
}

/// A row of the sidebar with the glyph given.
fn nav_row(
    id: impl Into<gpui_kit::ElementId>,
    glyph: Div,
    label: impl Into<SharedString>,
    selected: bool,
    palette: &Palette,
    action: impl Fn(&mut Window, &mut gpui_kit::App) + 'static,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    row(id, palette)
        .gap_2()
        .pl(px(4.))
        .pr(px(6.))
        .when(selected, |row| {
            row.bg(palette.bg_elev)
                .shadow(palette.shadow())
                .text_color(palette.text)
        })
        .child(glyph)
        .child(div().flex_1().min_w_0().truncate().child(label))
        .on_click(move |_: &ClickEvent, window, cx| action(window, cx))
}

fn dispatch(
    action: impl gpui_kit::Action + Clone,
) -> impl Fn(&mut Window, &mut gpui_kit::App) + 'static {
    move |window, cx| window.dispatch_action(Box::new(action.clone()), cx)
}

/// The Otake mark on the accent: the sign of the workspace head.
fn tile(palette: &Palette) -> Div {
    div()
        .size(px(22.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS)
        .bg(palette.accent)
        .child(
            svg()
                .data(assets::MARK)
                .size(px(14.))
                .text_color(palette.accent_contrast),
        )
}

/// A square button of the sidebar at the web's measures, without a tooltip. The kit's icon
/// button picks its glyph by its own size, so the glyph size comes from the caller.
fn small_glyph(
    id: impl Into<gpui_kit::ElementId>,
    icon: IconName,
    size: gpui_kit::Pixels,
    glyph: gpui_kit::Pixels,
    cx: &gpui_kit::App,
) -> Stateful<Div> {
    let palette = cx.palette();
    let (hover, pressed, color) = (palette.bg_hover, palette.bg_active, palette.icon);
    div()
        .id(id)
        .size(size)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .child(ui::icon(icon, glyph, color))
}

/// `small_glyph` with its name as a tooltip.
fn small_button(
    id: impl Into<gpui_kit::ElementId>,
    icon: IconName,
    name: &'static str,
    size: gpui_kit::Pixels,
    glyph: gpui_kit::Pixels,
    cx: &gpui_kit::App,
) -> Stateful<Div> {
    small_glyph(id, icon, size, glyph, cx).tooltip(move |window, cx| {
        gpui_kit::component::tooltip::Tooltip::new(SharedString::from(name)).build(window, cx)
    })
}

fn head(
    name: &str,
    hovered: bool,
    palette: &Palette,
    window: &mut Window,
    cx: &mut Context<Frame>,
) -> impl IntoElement {
    let hover = palette.bg_hover;
    let trigger_focus = ui::focus_handle_for("switch-workspace".into(), window, cx);
    div()
        .h(theme::TOPBAR_H)
        .flex_none()
        .px_2()
        .flex()
        .items_center()
        .gap(px(4.))
        // The switcher opens under the control's left edge: the anchor is laid over the
        // control's own box, not over its padding (an absolute child is placed at the content box).
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h(px(32.))
                .child(ui::track_anchor(crate::dialogs::workspaces::ANCHOR))
                .child(
                    div()
                        .id("switch-workspace")
                        .relative()
                        .track_focus(&trigger_focus)
                        .tab_stop(true)
                        .focus_visible(move |style| style.bg(hover))
                        .w_full()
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
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(SwitchWorkspace), cx)
                        })
                        .on_key_down(|event: &KeyDownEvent, window, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                cx.stop_propagation();
                                window.dispatch_action(Box::new(SwitchWorkspace), cx);
                            }
                        })
                        .child(tile(palette))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(SharedString::from(name.to_owned())),
                        )
                        .child(ui::icon(IconName::ChevronDown, px(12.), palette.icon)),
                ),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(2.))
                .when(hovered, |actions| {
                    actions
                        .child(
                            small_button(
                                "collapse-sidebar",
                                IconName::PanelLeft,
                                "Collapse sidebar",
                                px(28.),
                                px(16.),
                                cx,
                            )
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(ToggleSidebar), cx)
                            }),
                        )
                        .child(
                            small_button(
                                "new-note",
                                IconName::SquarePen,
                                "New note",
                                px(28.),
                                px(16.),
                                cx,
                            )
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(NewNote), cx)
                            }),
                        )
                }),
        )
}

/// What the rows of the file tree draw from, taken when the frame draws.
#[derive(Clone)]
struct TreeState {
    palette: Palette,
    workspace: Entity<Workspace>,
    active: Option<String>,
    cursor: Option<String>,
    focused: bool,
    renaming: Option<(String, Entity<InputState>)>,
    /// The row whose menu the keys opened: the row opens its menu in this frame.
    menu_open: Option<String>,
}

/// The path of a row that is dragged.
#[derive(Clone)]
pub(super) struct DragRow(pub(super) String);

/// The label that follows the pointer while a row is dragged.
struct DragPreview(SharedString);

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        div()
            .h(theme::ROW_H)
            .px(px(8.))
            .flex()
            .items_center()
            .rounded(theme::RADIUS)
            .bg(palette.bg_elev)
            .shadow(palette.shadow())
            .text_size(theme::TEXT_UI)
            .text_color(palette.text)
            .child(self.0.clone())
    }
}

/// The look of a folder row while something is dragged over it: the accent
/// tint and a border in the accent color.
fn drop_style<S: 'static>(
    palette: &Palette,
) -> impl Fn(StyleRefinement, &S, &mut Window, &mut gpui_kit::App) -> StyleRefinement + 'static {
    let (tint, edge) = (palette.accent_soft, palette.accent);
    move |style, _, _, _| style.bg(tint).border_1().border_color(edge)
}

/// The field a row is renamed in: a 24 px box with an accent border.
fn rename_field(
    input: Entity<InputState>,
    palette: &Palette,
    cx: &mut Context<Frame>,
) -> impl IntoElement {
    div()
        .id("rename-field")
        .flex_1()
        .min_w_0()
        .h(px(24.))
        .border_1()
        .border_color(palette.accent)
        .rounded(theme::RADIUS_SM)
        .bg(palette.bg_input)
        .text_color(palette.text)
        .on_click(|_: &ClickEvent, _, cx| cx.stop_propagation())
        .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                this.cancel_rename(window, cx);
                cx.stop_propagation();
            }
        }))
        // Key presses must reach the field's own text handling, which runs
        // after the listeners: nothing here may stop them.
        .child(Input::new(&input).appearance(false).flex_1().min_w_0())
}

/// A 20 px button on a row, shown while the row is hovered.
fn row_button(
    id: impl Into<gpui_kit::ElementId>,
    icon: IconName,
    name: &'static str,
    cx: &Context<Frame>,
) -> Stateful<Div> {
    small_button(id, icon, name, px(20.), px(14.), cx).on_click(|_, _, cx| cx.stop_propagation())
}

/// A row button without its tooltip, for a menu's trigger: the tooltip drops while the menu is open.
fn row_glyph(
    id: impl Into<gpui_kit::ElementId>,
    icon: IconName,
    cx: &gpui_kit::App,
) -> Stateful<Div> {
    small_glyph(id, icon, px(20.), px(14.), cx).on_click(|_, _, cx| cx.stop_propagation())
}

/// The folder that something dropped on the row at `path` lands in: the row
/// itself when it is a folder, else the folder the row is in.
fn drop_folder(path: &str, kind: Kind) -> String {
    if kind == Kind::Folder {
        path.to_owned()
    } else {
        paths::dirname(path).to_owned()
    }
}

/// A row of the file tree: its indent, its chevron, its icon, its name or
/// its rename field, and the buttons that show when it is hovered.
fn tree_row(
    index: usize,
    item: &TreeRow,
    state: &TreeState,
    cx: &mut Context<Frame>,
) -> impl IntoElement {
    let palette = &state.palette;
    let folder = item.kind == Kind::Folder;
    let path = item.path.clone();
    let dir = drop_folder(&path, item.kind);
    let selected = state.active.as_deref() == Some(path.as_str());
    let cursor = state.focused && state.cursor.as_deref() == Some(path.as_str());
    let renaming = state
        .renaming
        .as_ref()
        .filter(|(renamed, _)| *renamed == path)
        .map(|(_, input)| input.clone());
    let hover = palette.bg_hover;

    // A folder's arrow opens or closes it; its name opens the folder's page.
    let chevron = if folder {
        let workspace = state.workspace.clone();
        let arrow_path = path.clone();
        div()
            .id(("tree-arrow", index))
            .w(px(16.))
            .h_full()
            .flex_none()
            .flex()
            .justify_center()
            .items_center()
            .cursor_pointer()
            .on_click(move |_: &ClickEvent, _, cx| {
                cx.stop_propagation();
                workspace.update(cx, |workspace, cx| workspace.toggle_folder(&arrow_path, cx));
            })
            .child(ui::icon(
                if item.expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                },
                px(12.),
                palette.icon,
            ))
            .into_any_element()
    } else {
        div().w(px(16.)).flex_none().into_any_element()
    };

    let mut row = div()
        .id(("tree-row", index))
        .group("tree-row")
        .h(theme::ROW_H)
        .w_full()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .pl(px(4. + item.depth as f32 * 12.))
        .pr(px(4.))
        .rounded(theme::RADIUS)
        .text_size(theme::TEXT_UI)
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.text_sidebar)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .when(selected, |row| {
            row.bg(palette.bg_active).text_color(palette.text)
        })
        .when(cursor, |row| row.border_2().border_color(palette.text))
        .on_click(cx.listener({
            let path = path.clone();
            move |this, _: &ClickEvent, window, cx| this.activate_row(&path, window, cx)
        }))
        .on_drop::<DragRow>({
            let workspace = state.workspace.clone();
            let dir = dir.clone();
            move |drag, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.move_into(&drag.0, &dir, window, cx)
                });
                cx.stop_propagation();
            }
        })
        .on_drop::<ExternalPaths>({
            let workspace = state.workspace.clone();
            let dir = dir.clone();
            move |files, window, cx| {
                let files = files.0.to_vec();
                workspace.update(cx, |workspace, cx| {
                    workspace.upload_files(files, Some(dir.clone()), window, cx)
                });
                cx.stop_propagation();
            }
        });
    if renaming.is_none() {
        row = row.on_drag(DragRow(path.clone()), |drag, _, _, cx| {
            cx.new(|_| DragPreview(drag.0.clone().into()))
        });
    }
    if folder {
        row = row
            .drag_over::<DragRow>(drop_style(palette))
            .drag_over::<ExternalPaths>(drop_style(palette));
    }

    row = row.child(chevron).child(ui::icon(
        ui::kind_icon(item.kind, item.expanded),
        px(16.),
        palette.icon,
    ));
    let row = match renaming {
        Some(input) => row.child(rename_field(input, palette, cx)),
        None => {
            let actions = div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(2.))
                .invisible()
                .group_hover("tree-row", |style| style.visible())
                .when(folder, |actions| {
                    let workspace = state.workspace.clone();
                    let dir = dir.clone();
                    actions.child(
                        row_button(("row-new-note", index), IconName::FilePlus, "New note", cx)
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                workspace.update(cx, |workspace, cx| {
                                    workspace.create_note(&dir, window, cx)
                                });
                            }),
                    )
                })
                .child({
                    let workspace = state.workspace.clone();
                    let path = path.clone();
                    Menu::new(("row-more", index))
                        .trigger_with(move |open, _, cx| {
                            row_glyph(("row-more-btn", index), IconName::Ellipsis, cx)
                                .when(!open, |button| {
                                    button.tooltip(|window, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(
                                            SharedString::from("More"),
                                        )
                                        .build(window, cx)
                                    })
                                })
                                .into_any_element()
                        })
                        .items(move |window, cx| file_menu::entries(&workspace, &path, window, cx))
                });
            row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(item.name.clone())),
            )
            .child(actions)
        }
    };
    let workspace = state.workspace.clone();
    let menu_path = path.clone();
    // A row's menu opens from its right click, or from the keys when the tree asks for it.
    Menu::new(SharedString::from(format!("tree-row-menu:{path}")))
        .pointer_only()
        .opens(Opens::AtPointer)
        .open_requested(state.menu_open.as_deref() == Some(path.as_str()))
        .w_full()
        .trigger(row)
        .items(move |window, cx| file_menu::entries(&workspace, &menu_path, window, cx))
}

fn files(
    frame: &mut Frame,
    palette: &Palette,
    window: &Window,
    cx: &mut Context<Frame>,
) -> impl IntoElement {
    let workspace = frame.workspace.clone();
    let drop_root = frame.drop_root && cx.has_active_drag();
    let (rows, loaded, active) = {
        let workspace = workspace.read(cx);
        (
            Rc::new(workspace.tree_rows()),
            workspace.loaded,
            workspace
                .active()
                .and_then(|tab| tab.path())
                .map(str::to_owned),
        )
    };
    let cursor = frame
        .cursor
        .clone()
        .filter(|cursor| rows.iter().any(|row| &row.path == cursor))
        .or_else(|| rows.first().map(|row| row.path.clone()));
    let state = Rc::new(TreeState {
        palette: palette.clone(),
        workspace: workspace.clone(),
        active,
        cursor,
        focused: ui::focus_visible(&frame.tree_focus, window),
        renaming: frame
            .rename
            .as_ref()
            .map(|rename| (rename.path.clone(), rename.state.clone())),
        menu_open: frame.menu_open.take(),
    });
    let message = if loaded {
        "This workspace is empty. Create a note to start."
    } else {
        "Loading files…"
    };
    let empty = rows.is_empty();

    let list = {
        let rows = rows.clone();
        let state = state.clone();
        uniform_list(
            "tree",
            rows.len(),
            cx.processor(move |frame: &mut Frame, range: Range<usize>, window, cx| {
                // The field is focused and its name selected in the frame it is first drawn in:
                // a selection made before the field is drawn does not show.
                if let Some(rename) = frame.rename.as_mut().filter(|rename| rename.focus_pending) {
                    rename.focus_pending = false;
                    rename.state.update(cx, |state, cx| {
                        state.focus(window, cx);
                        state.select_all(window, cx);
                    });
                }
                range
                    .map(|index| tree_row(index, &rows[index], &state, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&frame.tree_scroll)
        .flex_1()
        .min_h_0()
    };

    // The empty part of the tree is a target too: a drop there lands at the root.
    let body = div()
        .id("tree")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .px_2()
        .pb(px(24.))
        .track_focus(&frame.tree_focus)
        .tab_stop(true)
        // A drag tints the tree only where it is over no row (the web's `.drop-root`), for a row or for
        // files from outside: `drag_moved` says where the pointer is, since a row's hover also covers the tree.
        .when(drop_root, |tree| tree.bg(palette.accent_soft))
        .on_drag_move(cx.listener(|this, event: &DragMoveEvent<DragRow>, _, cx| {
            this.drag_moved(event.event.position, event.bounds, cx)
        }))
        .on_drag_move(
            cx.listener(|this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                this.drag_moved(event.event.position, event.bounds, cx)
            }),
        )
        .capture_key_down(
            cx.listener(|this, event: &KeyDownEvent, window, cx| this.tree_key(event, window, cx)),
        )
        .on_drop::<DragRow>({
            let workspace = workspace.clone();
            cx.listener(move |this, drag: &DragRow, window, cx| {
                this.drop_root = false;
                workspace.update(cx, |workspace, cx| {
                    workspace.move_into(&drag.0, "", window, cx)
                });
            })
        })
        .on_drop::<ExternalPaths>({
            let workspace = workspace.clone();
            move |files, window, cx| {
                let files = files.0.to_vec();
                workspace.update(cx, |workspace, cx| {
                    workspace.upload_files(files, Some(String::new()), window, cx)
                });
            }
        })
        .child(list);

    let tree = body;

    let new_folder = workspace.clone();
    let collapse = workspace.clone();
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
                            small_button(
                                "new-folder",
                                IconName::FolderPlus,
                                "New folder",
                                px(28.),
                                px(14.),
                                cx,
                            )
                            .on_click(move |_, window, cx| {
                                new_folder.update(cx, |workspace, cx| {
                                    workspace.create_folder("", window, cx)
                                });
                            }),
                        )
                        .child(
                            small_button(
                                "collapse-all",
                                IconName::ChevronsDownUp,
                                "Collapse all",
                                px(28.),
                                px(14.),
                                cx,
                            )
                            .on_click(move |_, _, cx| {
                                collapse.update(cx, |workspace, cx| workspace.collapse_all(cx));
                            }),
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
                    .child(message),
            )
        })
        .child(tree)
}

/// A dot in the color of a state.
fn dot(color: Hsla) -> Div {
    div().size(px(7.)).flex_none().rounded_full().bg(color)
}

fn status_line(id: impl Into<gpui_kit::ElementId>) -> Stateful<Div> {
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

/// The status lines under the files. A line shows only when it has something
/// to say: a ready engine, a complete index and idle media say nothing. With no
/// line to show, the footer is not drawn.
fn footer(workspace: &Workspace, palette: &Palette) -> Option<Div> {
    let (hover, text) = (palette.bg_hover, palette.text);
    let adapter = workspace.status.as_ref().map(|status| &status.adapter);
    let state_color = |state: &str| match state {
        "ready" => palette.ok,
        "starting" => palette.warn,
        _ => palette.danger,
    };
    let engine = adapter
        .filter(|adapter| adapter.state != "ready")
        .map(|adapter| {
            let label = if adapter.state == "starting" {
                "Knowledge engine starting"
            } else {
                "Knowledge engine stopped"
            };
            (label, state_color(adapter.state.as_str()))
        });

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
        .filter(|index| index.running || index.failed > 0 || index.indexed < index.total);
    let media = workspace
        .status
        .as_ref()
        .map(|status| &status.media)
        .filter(|media| media.queued > 0 || media.processing.is_some())
        .map(|media| match media.processing.as_deref() {
            Some(path) => {
                let percent = media.progress.map_or(String::new(), |p| format!(" {p}%"));
                let stage = media
                    .stage
                    .and_then(|at| media.stages.get(at))
                    .map_or(String::new(), |stage| format!(" · {stage}"));
                format!("Working on {}{percent}{stage}", paths::basename(path))
            }
            None => format!("{} files waiting", media.queued),
        });

    if engine.is_none()
        && sync.is_none()
        && index.is_none()
        && media.is_none()
        && workspace.plugin_lines.is_empty()
    {
        return None;
    }
    Some(
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(1.))
            .pt(px(6.))
            .px(px(16.))
            .pb_2()
            .border_t_1()
            .border_color(palette.border)
            .text_size(theme::TEXT_SMALL)
            .text_color(palette.text_muted)
            .when_some(engine, |footer, (label, color)| {
                footer.child(
                    status_line("engine-status")
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover).text_color(text))
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(OpenSettings), cx)
                        })
                        .child(dot(color))
                        .child(div().min_w_0().truncate().child(label)),
                )
            })
            .when_some(sync, |footer, (label, color)| {
                footer.child(
                    status_line("sync-status")
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover).text_color(text))
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(OpenSettings), cx)
                        })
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
                                .child(format!("Indexed {} of {}", index.indexed, index.total)),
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
                footer.child(
                    status_line("media-status").child(div().min_w_0().truncate().child(media)),
                )
            })
            .children(
                workspace
                    .plugin_lines
                    .iter()
                    .enumerate()
                    .map(|(index, line)| {
                        status_line(SharedString::from(format!("plugin-status-{index}")))
                            .child(div().min_w_0().truncate().child(line.clone()))
                    }),
            ),
    )
}

/// The pages the plugins that are on put in the sidebar, below the places of the app.
fn plugin_pages(
    workspace: &Workspace,
    entity: &Entity<Workspace>,
    open: &str,
    palette: &Palette,
) -> Vec<Stateful<Div>> {
    let mut pages = Vec::new();
    for plugin in workspace.plugins.iter().filter(|plugin| plugin.enabled) {
        for view in plugin
            .views
            .iter()
            .filter(|view| view.place == ViewPlace::Page)
        {
            let target = Target::plugin(&plugin.id, &view.id, &view.title);
            let (plugin_id, view_id, title) =
                (plugin.id.clone(), view.id.clone(), view.title.clone());
            let entity = entity.clone();
            pages.push(nav_row(
                SharedString::from(format!("nav-plugin-{}-{}", plugin.id, view.id)),
                icon_box(IconName::Puzzle, palette),
                view.title.clone(),
                open == target.key(),
                palette,
                move |_, cx| {
                    entity.update(cx, |workspace, cx| {
                        workspace.open_plugin_page(&plugin_id, &view_id, &title, cx)
                    })
                },
            ));
        }
    }
    pages
}

pub(super) fn render(
    frame: &mut Frame,
    window: &mut Window,
    cx: &mut Context<Frame>,
) -> impl IntoElement {
    let palette = cx.palette().clone();
    let workspace_entity = frame.workspace.clone();
    let name = workspace_entity.read(cx).info.name.clone();
    let head = head(&name, frame.sidebar_hovered, &palette, window, cx);
    let files = files(frame, &palette, window, cx);
    let workspace = workspace_entity.read(cx);
    let open = workspace.active_key().unwrap_or_default().to_owned();
    let on = |key: &str| open == key;
    let (home, agent_page, graph, tasks, schedules) = (
        workspace_entity.clone(),
        workspace_entity.clone(),
        workspace_entity.clone(),
        workspace_entity.clone(),
        workspace_entity.clone(),
    );
    // How many tasks need a person: said at the end of the row.
    let needing = frame.agent.read(cx).needing();
    let mut tasks_row = nav(
        "nav-tasks",
        IconName::ListChecks,
        "Tasks",
        on(TASKS_KEY),
        &palette,
        move |_, cx| tasks.update(cx, |workspace, cx| workspace.open_tasks(cx)),
    );
    if needing > 0 {
        tasks_row = tasks_row.child(
            div()
                .min_w(px(18.))
                .h(px(18.))
                .px(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(theme::RADIUS_PILL)
                .bg(palette.warn_soft)
                .text_size(px(11.))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(palette.text)
                .child(SharedString::from(needing.to_string())),
        );
    }

    div()
        .id("sidebar")
        .w(theme::SIDEBAR_W)
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            this.sidebar_hovered = *hovered;
            cx.notify();
        }))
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
                .gap(px(2.))
                .px_2()
                .child(nav(
                    "nav-home",
                    IconName::House,
                    "Home",
                    open.is_empty() || on(HOME_KEY),
                    &palette,
                    move |_, cx| home.update(cx, |workspace, cx| workspace.open_home(cx)),
                ))
                .child(nav_row(
                    "nav-agent",
                    mark_box(&palette),
                    "Agent",
                    on(AGENT_KEY),
                    &palette,
                    move |_, cx| agent_page.update(cx, |workspace, cx| workspace.open_agent(cx)),
                ))
                .child(tasks_row)
                .child(nav(
                    "nav-schedules",
                    IconName::CalendarClock,
                    "Schedules",
                    on(SCHEDULES_KEY),
                    &palette,
                    move |_, cx| schedules.update(cx, |workspace, cx| workspace.open_schedules(cx)),
                ))
                .child(nav(
                    "nav-search",
                    IconName::Search,
                    "Search",
                    false,
                    &palette,
                    dispatch(OpenSearch),
                ))
                .child(nav(
                    "nav-today",
                    IconName::CalendarDays,
                    "Today",
                    false,
                    &palette,
                    dispatch(OpenToday),
                ))
                .child(nav(
                    "nav-graph",
                    IconName::Network,
                    "Graph view",
                    on(GRAPH_KEY),
                    &palette,
                    move |_, cx| graph.update(cx, |workspace, cx| workspace.open_graph(cx)),
                ))
                .child(nav(
                    "nav-tags",
                    IconName::Tag,
                    "Tags",
                    false,
                    &palette,
                    dispatch(OpenTags),
                ))
                .children(plugin_pages(workspace, &workspace_entity, &open, &palette)),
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
                    false,
                    &palette,
                    dispatch(OpenSettings),
                )),
        )
        .children(footer(workspace, &palette))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_on_a_folder_lands_in_it() {
        assert_eq!(
            drop_folder("Projects/Archive", Kind::Folder),
            "Projects/Archive"
        );
    }

    #[test]
    fn a_drop_on_a_file_lands_in_the_folder_it_is_in() {
        assert_eq!(drop_folder("Projects/Plan.md", Kind::Note), "Projects");
        assert_eq!(drop_folder("Plan.md", Kind::Note), "");
    }
}
