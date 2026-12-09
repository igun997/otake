//! One workspace on screen: the sidebar, the tabs, the view of the active
//! tab, the details panel. The frame answers the window's actions and keeps
//! what the file tree needs of its own: the row the keys act on, a rename in
//! progress, the row a menu is for.

use std::collections::HashMap;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::Focusable as _;
use gpui_kit::{
    div, px, AnyElement, AnyView, App, Bounds, Context, Div, Entity, FocusHandle, KeyDownEvent,
    MouseDownEvent, Pixels, Point, ScrollStrategy, Size, Stateful, Subscription,
    UniformListScrollHandle, Window,
};

use crate::actions::*;
use crate::agent::Agent;
use crate::api::Kind;
use crate::app::{AppModel, Otake};
use crate::assets::IconName;
use crate::dialogs;
use crate::ops;
use crate::paths::{self, TreeRow};
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui::{self, show_toast, ToastKind};
use crate::views;
use crate::workspace::{Changed, Target, Workspace, HOME_KEY};

use super::dock::{Dock, Open};
use super::right::{self, Details};
use super::room::{Place, Room, RoomEvent};
use super::{sidebar, tabs};

/// A file or folder renamed in place: its path, and the field that holds its new name.
pub(super) struct Rename {
    pub(super) path: String,
    pub(super) state: Entity<InputState>,
    _submitted: Subscription,
    /// The field takes the focus when the list paints it, the frame it first appears in.
    pub(super) focus_pending: bool,
}

pub struct Frame {
    pub(super) app: Entity<AppModel>,
    pub(super) workspace: Entity<Workspace>,
    /// The agent of the workspace, and the room that shows its runs.
    pub(super) agent: Entity<Agent>,
    /// The dock at the foot of the page.
    dock: Entity<Dock>,
    /// The agent's sheet over the window: its conversation, and whether it is open.
    sheet: Entity<Room>,
    sheet_open: bool,
    /// The views of the open tabs, by tab key. The home screen is kept while no tab is open.
    views: HashMap<String, AnyView>,
    pub(super) tree_scroll: UniformListScrollHandle,
    /// Holds the keys while the file tree has them.
    pub(super) tree_focus: FocusHandle,
    /// The row the keys act on: the one the user chose or moved to last.
    pub(super) cursor: Option<String>,
    /// The file or folder renamed in place, for as long as the rename lasts.
    pub(super) rename: Option<Rename>,
    /// The row whose menu the menu key opens: the next draw of the tree opens it.
    pub(super) menu_open: Option<String>,
    /// Whether the pointer is over the sidebar: its head then shows the collapse and new note buttons.
    pub(super) sidebar_hovered: bool,
    /// Whether a dragged row is over the empty part of the tree, below its rows: that drop lands at the root.
    pub(super) drop_root: bool,
    /// The file the tree last scrolled to, so that it scrolls only when the active tab changes.
    followed: Option<String>,
    details: Entity<Details>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Frame {
    pub fn new(
        app: Entity<AppModel>,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Frame {
        let observing = cx.observe(&workspace, |_, _, cx| cx.notify());
        let failures = cx.subscribe_in(&workspace, window, |_, _, change: &Changed, window, cx| {
            if let Changed::Failed { message } = change {
                show_toast(window, cx, ToastKind::Error, message.clone());
            }
        });
        let agent = cx.new(|cx| Agent::new(workspace.clone(), cx));
        let dock = cx.new(|cx| Dock::new(agent.clone(), workspace.clone(), window, cx));
        let asked = cx.subscribe_in(&dock, window, |this: &mut Self, _, _: &Open, window, cx| {
            this.open_sheet(window, cx);
        });
        let sheet =
            cx.new(|cx| Room::new(agent.clone(), workspace.clone(), Place::Sheet, window, cx));
        let sheet_events = cx.subscribe_in(
            &sheet,
            window,
            |this: &mut Self, _, event: &RoomEvent, window, cx| match event {
                RoomEvent::Close => this.close_sheet(window, cx),
                RoomEvent::OpenPage => {
                    this.close_sheet(window, cx);
                    this.workspace
                        .update(cx, |workspace, cx| workspace.open_agent(cx));
                }
            },
        );
        let details = cx.new(|cx| Details::new(workspace.clone(), cx));
        let focus = cx.focus_handle();
        // Keys reach the frame from the start, before anything was clicked.
        window.focus(&focus, cx);
        Frame {
            app,
            workspace,
            agent,
            dock,
            sheet,
            sheet_open: false,
            views: HashMap::new(),
            tree_scroll: UniformListScrollHandle::new(),
            tree_focus: cx.focus_handle(),
            cursor: None,
            rename: None,
            menu_open: None,
            sidebar_hovered: false,
            drop_root: false,
            followed: None,
            details,
            focus,
            _subscriptions: vec![observing, failures, asked, sheet_events],
        }
    }

    /// The view of the active tab, or of the home screen when no tab is open. Views of closed
    /// tabs are let go.
    fn active_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyView> {
        let workspace = self.workspace.read(cx);
        let mut open: Vec<String> = workspace
            .tabs
            .iter()
            .map(|tab| tab.key().to_owned())
            .collect();
        let active = workspace.active().cloned();
        // With no tab open, the home screen is what shows.
        let target = active.unwrap_or(Target::Home);
        if target == Target::Home {
            open.push(HOME_KEY.to_owned());
        }
        self.views.retain(|key, _| open.contains(key));
        if let Some(view) = self.views.get(target.key()) {
            return Some(view.clone());
        }
        let view = views::build(&target, &self.workspace, &self.agent, window, cx);
        self.views.insert(target.key().to_owned(), view.clone());
        Some(view)
    }
    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let otake = cx.global_mut::<Otake>();
        otake.prefs.sidebar_open = !otake.prefs.sidebar_open;
        otake.prefs.save();
        cx.notify();
    }

    /// Opens the agent's sheet over the window, with the cursor in its composer.
    fn open_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sheet_open = true;
        self.dock
            .update(cx, |dock, cx| dock.set_sheet_open(true, cx));
        self.sheet.update(cx, |room, cx| room.reveal(window, cx));
        cx.notify();
    }

    /// Closes the sheet; the keys go back to the frame.
    fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sheet_open {
            return;
        }
        self.sheet_open = false;
        self.dock
            .update(cx, |dock, cx| dock.set_sheet_open(false, cx));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn toggle_details(&mut self, cx: &mut Context<Self>) {
        let otake = cx.global_mut::<Otake>();
        otake.prefs.right_open = !otake.prefs.right_open;
        otake.prefs.save();
        cx.notify();
    }

    fn cycle_tab(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.workspace.update(cx, |workspace, cx| {
            let count = workspace.tabs.len();
            let Some(at) = workspace
                .active_key()
                .and_then(|key| workspace.tabs.iter().position(|tab| tab.key() == key))
            else {
                return;
            };
            let next = if forward {
                (at + 1) % count
            } else {
                (at + count - 1) % count
            };
            let key = workspace.tabs[next].key().to_owned();
            workspace.activate(&key, cx);
        });
    }

    /// Shows the row the workspace asked for (see `Workspace::request_tree`):
    /// its folders open, and it is renamed in place when asked.
    fn take_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self
            .workspace
            .update(cx, |workspace, _| workspace.tree_request.take())
        else {
            return;
        };
        self.workspace
            .update(cx, |workspace, cx| workspace.reveal(&request.path, cx));
        self.cursor = Some(request.path.clone());
        self.scroll_to_row(&request.path, cx);
        if request.rename {
            self.start_rename(&request.path, window, cx);
        }
    }

    /// Follows a dragged row over the tree: the root takes the drop when the
    /// pointer is below the last row, where no row is.
    pub(super) fn drag_moved(
        &mut self,
        pointer: Point<Pixels>,
        bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let rows = self.workspace.read(cx).tree_rows().len();
        let scrolled = self.tree_scroll.0.borrow().base_handle.offset().y;
        let below = f32::from(pointer.y - bounds.origin.y - scrolled);
        let index = (below / f32::from(theme::ROW_H)).floor();
        let over_root = index < 0. || index >= rows as f32;
        if self.drop_root != over_root {
            self.drop_root = over_root;
            cx.notify();
        }
    }

    /// Scrolls the tree so that the row at `path` is in view.
    fn scroll_to_row(&self, path: &str, cx: &App) {
        let index = self
            .workspace
            .read(cx)
            .tree_rows()
            .iter()
            .position(|row| row.path == path);
        if let Some(index) = index {
            self.tree_scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }

    /// Scrolls the tree to the file of the active tab when the tab changes.
    fn follow_active(&mut self, cx: &mut Context<Self>) {
        let (active, row) = {
            let workspace = self.workspace.read(cx);
            let active = workspace.active().and_then(Target::path).map(str::to_owned);
            let row = active.as_deref().and_then(|path| {
                workspace
                    .tree_rows()
                    .iter()
                    .position(|row| row.path == path)
            });
            (active, row)
        };
        if active.is_none() {
            self.followed = None;
        } else if active != self.followed {
            if let Some(row) = row {
                self.tree_scroll
                    .scroll_to_item(row, ScrollStrategy::Nearest);
                self.followed = active;
            }
        }
    }

    /// Chooses a row of the tree: a folder opens or closes, a file opens in a tab.
    pub(super) fn activate_row(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = Some(path.to_owned());
        window.focus(&self.tree_focus, cx);
        let folder = self.workspace.read(cx).kind_of(path) == Some(Kind::Folder);
        self.workspace.update(cx, |workspace, cx| {
            if folder {
                workspace.open_folder(path, cx);
            } else {
                workspace.open_entry(path, window, cx);
            }
        });
        cx.notify();
    }

    /// Puts the name of a file or folder in rename mode, with the name selected.
    pub(super) fn start_rename(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = match self.workspace.read(cx).entry(path) {
            Some(entry) => paths::entry_name(&entry.name, entry.kind).to_owned(),
            None => return,
        };
        let state = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(name)
                .submit_on_enter(true)
        });
        let submitted = cx.subscribe_in(
            &state,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.finish_rename(true, window, cx),
                InputEvent::Blur => this.finish_rename(false, window, cx),
                _ => {}
            },
        );
        self.rename = Some(Rename {
            path: path.to_owned(),
            state,
            focus_pending: true,
            _submitted: submitted,
        });
        cx.notify();
    }

    /// Applies the name typed in the rename field. An empty or unchanged name does nothing.
    pub(super) fn finish_rename(
        &mut self,
        refocus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        let typed = rename.state.read(cx).value().to_string().trim().to_owned();
        let current = self
            .workspace
            .read(cx)
            .entry(&rename.path)
            .map(|entry| paths::entry_name(&entry.name, entry.kind).to_owned());
        if !typed.is_empty() && current.as_deref() != Some(typed.as_str()) {
            let path = rename.path.clone();
            let is_note = self.workspace.read(cx).kind_of(&path) == Some(Kind::Note);
            if let Ok(Some(to)) = crate::docs::renamed_path(&path, is_note, &typed) {
                self.cursor = Some(to);
            }
            self.workspace.update(cx, |workspace, cx| {
                workspace.rename_path(&path, &typed, window, cx)
            });
        }
        if refocus {
            window.focus(&self.tree_focus, cx);
        }
        cx.notify();
    }

    /// Leaves rename mode without applying the typed name.
    pub(super) fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rename = None;
        window.focus(&self.tree_focus, cx);
        cx.notify();
    }

    /// The keys of the file tree: arrows move the cursor, Right and Left open
    /// and fold a folder (Right on an open folder steps in, Left goes to the
    /// parent), Enter and Space choose, F2 renames, Delete deletes. The menu
    /// key is passed on, so that the tree's menu opens for the cursor's row.
    pub(super) fn tree_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A rename whose field no longer has the focus is stale: the keys go to the tree again.
        if let Some(rename) = &self.rename {
            if rename.state.read(cx).focus_handle(cx).is_focused(window) {
                return;
            }
            self.rename = None;
        }
        let key = event.keystroke.key.as_str();
        let rows: Vec<TreeRow> = self.workspace.read(cx).tree_rows();
        let at = self
            .cursor
            .as_ref()
            .and_then(|cursor| rows.iter().position(|row| &row.path == cursor))
            .unwrap_or(0);
        let Some(row) = rows.get(at) else {
            return;
        };
        if (key == "f10" && event.keystroke.modifiers.shift) || key == "menu" {
            self.menu_open = Some(row.path.clone());
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let folder = row.kind == Kind::Folder;
        let next: Option<String> = match key {
            "down" => rows.get(at + 1).map(|next| next.path.clone()),
            "up" => at
                .checked_sub(1)
                .and_then(|prev| rows.get(prev))
                .map(|prev| prev.path.clone()),
            "right" if folder && !row.expanded => {
                self.workspace
                    .update(cx, |workspace, cx| workspace.toggle_folder(&row.path, cx));
                None
            }
            "right" => rows
                .get(at + 1)
                .filter(|next| next.depth > row.depth)
                .map(|next| next.path.clone()),
            "left" if folder && row.expanded => {
                self.workspace
                    .update(cx, |workspace, cx| workspace.toggle_folder(&row.path, cx));
                None
            }
            "left" => {
                let parent = paths::dirname(&row.path);
                (!parent.is_empty()).then(|| parent.to_owned())
            }
            "enter" | "space" => {
                self.activate_row(&row.path, window, cx);
                None
            }
            "f2" => {
                self.start_rename(&row.path, window, cx);
                None
            }
            "delete" => {
                self.workspace.update(cx, |workspace, cx| {
                    workspace.delete_entry(&row.path, window, cx)
                });
                None
            }
            _ => return,
        };
        if let Some(path) = next {
            if let Some(index) = rows.iter().position(|row| row.path == path) {
                self.tree_scroll
                    .scroll_to_item(index, ScrollStrategy::Nearest);
            }
            self.cursor = Some(path);
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for Frame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.take_request(window, cx);
        self.follow_active(cx);
        // Keys must reach the frame when the view that had the focus is gone (a note deleted or closed).
        if window.focused(cx).is_none() {
            let focus = self.focus.clone();
            window.on_next_frame(move |window, cx| {
                if window.focused(cx).is_none() {
                    window.focus(&focus, cx);
                }
            });
        }
        let view = self.active_view(window, cx);
        let prefs = &cx.global::<Otake>().prefs;
        let (sidebar_open, details_open) = (prefs.sidebar_open, prefs.right_open);
        let (file_open, on_agent_page) = {
            let workspace = self.workspace.read(cx);
            (
                workspace.active().and_then(Target::path).is_some(),
                matches!(workspace.active(), Some(Target::Agent)),
            )
        };
        let palette = cx.palette().clone();
        let tab_count = self.workspace.read(cx).tabs.len();
        let narrow = right::over_page(window);

        let body = match view {
            Some(view) => div().flex_1().min_h_0().child(view).into_any_element(),
            None => div().flex_1().min_h_0().into_any_element(),
        };
        let center = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(palette.bg)
            // A lone tab needs no strip: its name is in the top bar.
            .when(tab_count > 1, |center| {
                center.child(tabs::render(self, window, cx))
            })
            .child(body)
            .when(!on_agent_page, |center| center.child(self.dock.clone()));

        div()
            .id("frame")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .on_action(cx.listener(|this, _: &OpenSearch, window, cx| {
                dialogs::search::open(&this.workspace, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenQuickSwitcher, window, cx| {
                dialogs::quick::open(&this.workspace, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenCommandPalette, window, cx| {
                dialogs::palette::open(&this.workspace, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenTags, window, cx| {
                dialogs::tags::open(&this.workspace, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                dialogs::settings::open(&this.workspace, None, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SwitchWorkspace, window, cx| {
                dialogs::workspaces::open(&this.app, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenFolder, window, cx| {
                dialogs::workspaces::open_folder(&this.app, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloneWorkspace, window, cx| {
                dialogs::workspaces::open_clone(&this.app, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewWorkspace, window, cx| {
                dialogs::workspaces::open_new(&this.app, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewNote, window, cx| {
                this.workspace.update(cx, |workspace, cx| {
                    let dir = ops::current_folder(workspace);
                    workspace.create_note(&dir, window, cx);
                });
            }))
            .on_action(cx.listener(|this, _: &NewFolder, window, cx| {
                this.workspace.update(cx, |workspace, cx| {
                    let dir = ops::current_folder(workspace);
                    workspace.create_folder(&dir, window, cx);
                });
            }))
            .on_action(cx.listener(|this, _: &OpenToday, window, cx| {
                this.workspace
                    .update(cx, |workspace, cx| workspace.open_daily(window, cx));
            }))
            .on_action(cx.listener(|this, _: &OpenHome, _, cx| {
                this.workspace
                    .update(cx, |workspace, cx| workspace.open_home(cx));
            }))
            .on_action(cx.listener(|this, _: &FocusDock, window, cx| {
                if this.sheet_open {
                    this.sheet
                        .update(cx, |room, cx| room.focus_composer(window, cx));
                } else {
                    let handle = this.dock.read(cx).focus_handle(cx);
                    window.focus(&handle, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Reindex, window, cx| {
                this.workspace
                    .update(cx, |workspace, cx| workspace.reindex(false, window, cx));
            }))
            .on_action(cx.listener(|this, _: &ReindexFull, window, cx| {
                this.workspace
                    .update(cx, |workspace, cx| workspace.reindex(true, window, cx));
            }))
            .on_action(cx.listener(|this, _: &OpenGraph, _, cx| {
                this.workspace
                    .update(cx, |workspace, cx| workspace.open_graph(cx));
            }))
            .on_action(cx.listener(|this, _: &CloseTab, _, cx| {
                this.workspace
                    .update(cx, |workspace, cx| workspace.close_active(cx));
            }))
            .on_action(cx.listener(|this, _: &NextTab, _, cx| this.cycle_tab(true, cx)))
            .on_action(cx.listener(|this, _: &PreviousTab, _, cx| this.cycle_tab(false, cx)))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &ToggleDetails, _, cx| this.toggle_details(cx)))
            .on_action(cx.listener(|_, _: &ToggleMode, _, cx| views::toggle_mode(cx)))
            .when(sidebar_open, |frame| {
                frame.child(sidebar::render(self, window, cx))
            })
            .child(center)
            .when(details_open && file_open, |frame| {
                frame.child(self.right_panel(narrow, window, &palette, cx))
            })
            .when(self.sheet_open, |frame| {
                frame.child(self.sheet_layer(window, cx))
            })
    }
}

impl Frame {
    /// The sheet: the agent over the window, most of it, with the dim behind. Escape and a click
    /// outside close it; a click in a dialog the sheet opened (the memories) does not.
    fn sheet_layer(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette().clone();
        let (width, height) = sheet_size(window.viewport_size());
        let card = div()
            .id("sheet")
            .occlude()
            .flex()
            .flex_col()
            .w(width)
            .h(height)
            .rounded(px(24.))
            .bg(palette.bg_modal)
            .shadow(palette.shadow_modal())
            .overflow_hidden()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close_sheet(window, cx);
                }
            }))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                if !ui::dialog_open(window, cx) {
                    this.close_sheet(window, cx);
                }
            }))
            .child(self.sheet.clone());
        div()
            .id("sheet-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(palette.bg_overlay)
            .child(card)
            .into_any_element()
    }

    /// The right panel: the details of the open file. Over a narrow window it lies over the
    /// page instead of taking a column of its own.
    fn right_panel(
        &self,
        narrow: bool,
        window: &Window,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        // The panel is a raised card on the page, with 8 px of page around it. Over a narrow
        // window it keeps 48 px of the page in view.
        let width = if narrow {
            window.viewport_size().width - px(48.)
        } else {
            theme::RIGHT_W
        };
        div()
            .id("right-panel")
            .w(width)
            .h_full()
            .flex_none()
            .p(px(8.))
            .when(narrow, |panel| {
                panel.absolute().top_0().right_0().bottom_0()
            })
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(theme::RADIUS_LG)
                    .bg(palette.bg_elev)
                    .shadow(palette.shadow())
                    .child(panel_head(cx))
                    .child(div().flex_1().min_h_0().child(self.details.clone())),
            )
    }
}

/// The sheet's size in a window: at most 980 px wide and 880 px high, with 24 px of the window
/// kept at each side and 32 px above and below.
fn sheet_size(viewport: Size<Pixels>) -> (Pixels, Pixels) {
    (
        px(980.).min(viewport.width - px(48.)),
        px(880.).min(viewport.height - px(64.)),
    )
}

/// The head of the details panel: its name and the button that closes it.
fn panel_head(cx: &App) -> Div {
    div()
        .flex_none()
        .h(theme::TOPBAR_H)
        .px(px(16.))
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(theme::TEXT_UI)
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(cx.palette().text)
                .child("Details"),
        )
        .child(
            ui::icon_button("close-details", IconName::X, "Close details", px(28.), cx)
                .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleDetails), cx)),
        )
}
