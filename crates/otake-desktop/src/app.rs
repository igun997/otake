//! The app as its windows know it: the Otake behind the API, the list of
//! workspaces, and the one on screen.

use std::collections::HashMap;

use gpui_kit::{
    App, AppContext as _, AsyncApp, Context, Entity, Global, SharedString, Task, WeakEntity,
};

use crate::api::{Api, AppInfo, Live, WorkspaceInfo};
use crate::prefs::Prefs;
use crate::workspace::Workspace;

/// What every view can reach: the API and what is remembered between runs.
pub struct Otake {
    pub api: Api,
    pub prefs: Prefs,
}

impl Global for Otake {}

/// Shorthands for the things of [`Otake`].
pub trait OtakeContext {
    fn api(&self) -> Api;
}

impl OtakeContext for App {
    fn api(&self) -> Api {
        self.global::<Otake>().api.clone()
    }
}

pub struct AppModel {
    /// `None` until the app answered for the first time.
    pub info: Option<AppInfo>,
    /// Why the app could not be reached, when it could not.
    pub error: Option<SharedString>,
    /// The workspace on screen.
    pub current: Option<Entity<Workspace>>,
    /// Every workspace this window has shown: switching back keeps its tabs.
    shown: HashMap<String, Entity<Workspace>>,
    /// The user asked for the list of workspaces: nothing is opened by itself
    /// until they pick one.
    pub list_shown: bool,
    _changes: Task<()>,
}

impl AppModel {
    pub fn new(cx: &mut Context<Self>) -> AppModel {
        let mut changes = cx.api().changes(None);
        let listening = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            while let Some(change) = changes.recv().await {
                let heard = this.update(cx, |this, cx| {
                    if matches!(change, Live::Workspaces | Live::Reconnected) {
                        this.reload(cx);
                    }
                });
                if heard.is_err() {
                    break;
                }
            }
        });
        let mut model = AppModel {
            info: None,
            error: None,
            current: None,
            shown: HashMap::new(),
            list_shown: false,
            _changes: listening,
        };
        model.reload(cx);
        model
    }

    pub fn workspaces(&self) -> &[WorkspaceInfo] {
        self.info.as_ref().map_or(&[], |info| &info.workspaces)
    }

    /// Ask the app again which workspaces there are.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let call = cx.api().app();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(info) => {
                        this.error = None;
                        this.info = Some(info);
                        this.follow_list(cx);
                    }
                    Err(e) => this.error = Some(e.message.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// After a new list: keep the workspace on screen if it still exists,
    /// else show the one of the last run, else the most recent one.
    fn follow_list(&mut self, cx: &mut Context<Self>) {
        let known: Vec<WorkspaceInfo> = self.workspaces().to_vec();
        self.shown.retain(|id, _| known.iter().any(|w| &w.id == id));
        if let Some(current) = &self.current {
            let id = current.read(cx).id().to_owned();
            match known.iter().find(|w| w.id == id && w.exists) {
                Some(info) => {
                    let info = info.clone();
                    current.update(cx, |workspace, cx| {
                        if workspace.info != info {
                            workspace.info = info;
                            cx.notify();
                        }
                    });
                    return;
                }
                None => self.current = None,
            }
        }
        if self.list_shown {
            return;
        }
        let remembered = cx.global::<Otake>().prefs.last_workspace.clone();
        let next = remembered
            .and_then(|id| known.iter().find(|w| w.id == id && w.exists))
            .or_else(|| known.iter().find(|w| w.exists));
        if let Some(info) = next.cloned() {
            self.show(info, cx);
        }
    }

    fn show(&mut self, info: WorkspaceInfo, cx: &mut Context<Self>) {
        let id = info.id.clone();
        let workspace = self
            .shown
            .entry(id.clone())
            .or_insert_with(|| cx.new(|cx| Workspace::new(info, cx)))
            .clone();
        self.current = Some(workspace);
        self.list_shown = false;
        let otake = cx.global_mut::<Otake>();
        otake.prefs.last_workspace = Some(id);
        otake.prefs.save();
        cx.notify();
    }

    /// Put another workspace on screen.
    pub fn switch_to(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(info) = self.workspaces().iter().find(|w| w.id == id).cloned() {
            self.show(info, cx);
        }
    }

    /// A workspace the app just created, opened or cloned: list it and
    /// show it.
    pub fn added(&mut self, info: WorkspaceInfo, cx: &mut Context<Self>) {
        if let Some(app) = &mut self.info {
            app.workspaces.retain(|w| w.id != info.id);
            app.workspaces.insert(0, info.clone());
        }
        self.show(info, cx);
        self.reload(cx);
    }

    /// The window no longer shows this workspace (it was closed or
    /// forgotten).
    pub fn dropped(&mut self, id: &str, cx: &mut Context<Self>) {
        self.shown.remove(id);
        if self
            .current
            .as_ref()
            .is_some_and(|current| current.read(cx).id() == id)
        {
            self.current = None;
        }
        self.reload(cx);
    }

    /// Show the list of workspaces instead of one: the user asked for it, or
    /// the one on screen cannot be shown (its folder is gone).
    pub fn show_picker(&mut self, cx: &mut Context<Self>) {
        self.current = None;
        self.list_shown = true;
        cx.notify();
    }
}
