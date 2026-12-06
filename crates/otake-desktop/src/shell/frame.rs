//! One workspace on screen: the sidebar, the tabs, the view of the active
//! tab, the details panel.

use std::collections::HashMap;

use gpui_kit::component::notification::Notification;
use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, AnyView, Context, Entity, FocusHandle, Subscription, UniformListScrollHandle, Window,
};

use crate::actions::*;
use crate::app::{AppModel, Otake};
use crate::dialogs;
use crate::theme::ActivePalette as _;
use crate::views;
use crate::workspace::{Changed, Workspace};

use super::right::Details;
use super::{sidebar, tabs};

pub struct Frame {
    pub(super) app: Entity<AppModel>,
    pub(super) workspace: Entity<Workspace>,
    /// The views of the open tabs, by tab key.
    views: HashMap<String, AnyView>,
    pub(super) tree_scroll: UniformListScrollHandle,
    details: Entity<Details>,
    focus: FocusHandle,
    _subscriptions: [Subscription; 2],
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
                window.push_notification(Notification::error(message.clone()), cx);
            }
        });
        let details = cx.new(|cx| Details::new(workspace.clone(), cx));
        let focus = cx.focus_handle();
        // Keys reach the frame from the start, before anything was clicked.
        window.focus(&focus, cx);
        Frame {
            app,
            workspace,
            views: HashMap::new(),
            tree_scroll: UniformListScrollHandle::new(),
            details,
            focus,
            _subscriptions: [observing, failures],
        }
    }

    /// The view of the active tab. Views of closed tabs are let go.
    fn active_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyView> {
        let workspace = self.workspace.read(cx);
        let open: Vec<String> = workspace
            .tabs
            .iter()
            .map(|tab| tab.key().to_owned())
            .collect();
        let active = workspace.active().cloned();
        self.views.retain(|key, _| open.contains(key));
        let target = active?;
        if let Some(view) = self.views.get(target.key()) {
            return Some(view.clone());
        }
        let view = views::build(&target, &self.workspace, window, cx);
        self.views.insert(target.key().to_owned(), view.clone());
        Some(view)
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let otake = cx.global_mut::<Otake>();
        otake.prefs.sidebar_open = !otake.prefs.sidebar_open;
        otake.prefs.save();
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
}

impl Render for Frame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.active_view(window, cx);
        let prefs = &cx.global::<Otake>().prefs;
        let (sidebar_open, details_open) = (prefs.sidebar_open, prefs.right_open);
        let palette = cx.palette().clone();
        let tab_count = self.workspace.read(cx).tabs.len();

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
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .when_some(view, |area, view| area.child(view)),
            );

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
            .when(details_open, |frame| frame.child(self.details.clone()))
    }
}
