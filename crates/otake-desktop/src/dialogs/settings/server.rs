//! Which server the Members, Email and Storage sections act on. Those
//! settings belong to an Otake server, not to this app: the sections reach
//! one through a connection kept under Servers, and only the server's admin
//! may change them. One [`ServerTarget`] is shared by the three sections, so
//! the server chosen in one is the server of the others.

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, AsyncApp, Context, Div, Entity, EventEmitter, WeakEntity};

use crate::api::{Api, Connection, ServerInfo};
use crate::theme::{self, ActivePalette as _};
use crate::ui::{notice, setting, spinner, stack, Button, Select, SelectOption, Tone};
use crate::workspace::Workspace;

/// What a connection said about itself.
enum Asked {
    Asking,
    Told(ServerInfo),
    Failed(String),
}

/// A server the sections may manage: the connection is its admin's.
#[derive(Debug, Clone, PartialEq)]
pub struct Managed {
    pub connection: Connection,
    pub info: ServerInfo,
    /// The workspace on this server that the open workspace is linked to.
    pub linked: Option<String>,
}

/// The dialog is asked to show the Servers section.
pub struct ShowServers;

pub struct ServerTarget {
    api: Api,
    workspace_id: String,
    connections: Vec<Connection>,
    /// The list of connections answered.
    listed: bool,
    error: Option<String>,
    selected: Option<String>,
    asked: HashMap<String, Asked>,
    /// The connection the open workspace is linked through, and its workspace there.
    linked: Option<(String, String)>,
}

impl EventEmitter<ShowServers> for ServerTarget {}

impl ServerTarget {
    pub fn new(workspace: &Entity<Workspace>, cx: &mut Context<Self>) -> ServerTarget {
        let (api, workspace_id) = {
            let workspace = workspace.read(cx);
            (workspace.api().clone(), workspace.id().to_owned())
        };
        let target = ServerTarget {
            api,
            workspace_id,
            connections: Vec::new(),
            listed: false,
            error: None,
            selected: None,
            asked: HashMap::new(),
            linked: None,
        };
        target.load(cx);
        target
    }

    /// Read the connections again: one may have been added or removed under Servers.
    pub fn load(&self, cx: &mut Context<Self>) {
        let connections = self.api.connections();
        let remote = self.api.remote(&self.workspace_id);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let connections = connections.await;
            // A workspace that is not linked, or whose link cannot be read, has no default server.
            let linked = remote.await.ok().and_then(|status| {
                status
                    .linked
                    .then_some(())
                    .and(status.connection.zip(status.workspace))
                    .map(|(connection, workspace)| (connection.id, workspace.id))
            });
            this.update(cx, |this, cx| {
                this.listed = true;
                this.linked = linked;
                match connections {
                    Ok(list) => {
                        this.connections = list;
                        this.error = None;
                    }
                    Err(e) => this.error = Some(e.message),
                }
                let known = |id: &String| this.connections.iter().any(|c| &c.id == id);
                if !this.selected.as_ref().is_some_and(known) {
                    this.selected = this
                        .linked
                        .as_ref()
                        .map(|(connection, _)| connection.clone())
                        .filter(known)
                        .or_else(|| this.connections.first().map(|c| c.id.clone()));
                }
                this.asked
                    .retain(|id, _| this.connections.iter().any(|c| &c.id == id));
                this.ask(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Ask the selected connection who it is on its server, unless that is known.
    fn ask(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        if matches!(
            self.asked.get(&id),
            Some(Asked::Asking) | Some(Asked::Told(_))
        ) {
            return;
        }
        self.asked.insert(id.clone(), Asked::Asking);
        let call = self.api.server_info(&id);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                let told = match answer {
                    Ok(info) => Asked::Told(info),
                    Err(e) => Asked::Failed(e.message),
                };
                this.asked.insert(id, told);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn select(&mut self, id: String, cx: &mut Context<Self>) {
        self.selected = Some(id);
        self.ask(cx);
        cx.notify();
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = &self.selected {
            self.asked.remove(id);
        }
        self.ask(cx);
        cx.notify();
    }

    fn selected(&self) -> Option<&Connection> {
        let id = self.selected.as_ref()?;
        self.connections.iter().find(|c| &c.id == id)
    }

    /// The server the sections manage, when the selected connection is its admin's.
    /// `None` while it is unknown, and when the sections have nothing to act on:
    /// [`header`] says why.
    pub fn managed(&self) -> Option<Managed> {
        let connection = self.selected()?;
        let Some(Asked::Told(info)) = self.asked.get(&connection.id) else {
            return None;
        };
        info.admin.then(|| Managed {
            connection: connection.clone(),
            info: info.clone(),
            linked: self
                .linked
                .as_ref()
                .filter(|(id, _)| id == &connection.id)
                .map(|(_, workspace)| workspace.clone()),
        })
    }
}

/// The top of a server section: which server it acts on, with a choice when
/// there are several, and, when the section has nothing to act on, why.
/// A section shows the rest of itself only when [`ServerTarget::managed`]
/// answers a server.
pub fn header(target: &Entity<ServerTarget>, cx: &App) -> Div {
    let state = target.read(cx);
    let muted = cx.palette().text_muted;
    let waiting = |text: &'static str| {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(spinner(px(12.), muted))
            .child(
                div()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(muted)
                    .child(text),
            )
    };
    if !state.listed {
        return stack().child(waiting("Loading…"));
    }
    if let Some(error) = &state.error {
        return stack().child(notice(error.clone(), Tone::Danger, None, cx));
    }
    let Some(connection) = state.selected() else {
        let show = target.downgrade();
        return stack()
            .child(notice(
                "This belongs to an Otake server, where a team shares workspaces. Connect to one with its admin token, and it is managed from here.",
                Tone::Neutral,
                None,
                cx,
            ))
            .child(
                div().flex().child(
                    Button::new("server-connect")
                        .label("Connect to a server")
                        .on_click(move |_, cx| {
                            show.update(cx, |_, cx| cx.emit(ShowServers)).ok();
                        }),
                ),
            );
    };

    let mut body = stack();
    body = body.child(if state.connections.len() > 1 {
        let options = state
            .connections
            .iter()
            .map(|other| {
                let target = target.downgrade();
                let id = other.id.clone();
                SelectOption::new(
                    other.name.clone(),
                    other.id == connection.id,
                    move |_, cx| {
                        let id = id.clone();
                        target.update(cx, |target, cx| target.select(id, cx)).ok();
                    },
                )
            })
            .collect();
        setting(
            "Server",
            connection.url.clone(),
            Select::new("server-target", connection.name.clone(), options),
            cx,
        )
    } else {
        setting(
            "Server",
            connection.url.clone(),
            div()
                .text_size(theme::TEXT_UI)
                .text_color(cx.palette().text)
                .truncate()
                .child(connection.name.clone()),
            cx,
        )
    });

    match state.asked.get(&connection.id) {
        None | Some(Asked::Asking) => body.child(waiting("Asking the server…")),
        Some(Asked::Failed(message)) => {
            let retry = target.downgrade();
            body.child(notice(message.clone(), Tone::Danger, None, cx))
                .child(
                    div()
                        .flex()
                        .child(Button::new("server-retry").label("Try again").on_click(
                            move |_, cx| {
                                retry.update(cx, |target, cx| target.retry(cx)).ok();
                            },
                        )),
                )
        }
        Some(Asked::Told(info)) if !info.admin => {
            let who = match &info.user {
                Some(user) => format!(
                    "You are signed in to {} as {}.",
                    connection.name, user.email
                ),
                None => format!(
                    "The token kept for {} is not an admin token.",
                    connection.name
                ),
            };
            let show = target.downgrade();
            body.child(notice(
                format!("{who} Only the server's admin changes this: connect with an admin token."),
                Tone::Neutral,
                None,
                cx,
            ))
            .child(
                div().flex().child(
                    Button::new("server-connect")
                        .label("Open Servers")
                        .on_click(move |_, cx| {
                            show.update(cx, |_, cx| cx.emit(ShowServers)).ok();
                        }),
                ),
            )
        }
        Some(Asked::Told(_)) => body,
    }
}
