//! Settings: the servers this Otake knows, as `ServersSection.svelte`: the
//! list, the form that adds one (its URL and token are checked by the server
//! when added), and removing one with a confirmation.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, AsyncApp, Context, Div, Entity, WeakEntity, Window};

use crate::api::{Api, Connection};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{
    ask_confirm, field, field_hint, icon_button, notice, row, rows, stack, Button, ConfirmPrompt,
    TextField, Tone,
};
use crate::workspace::Workspace;

/// The body of the section, without its title: the settings dialog lays
/// it out among the others.
pub struct ServersSection {
    api: Api,
    admin: bool,
    connections: Vec<Connection>,
    connection_error: String,
    url: Entity<InputState>,
    token: Entity<InputState>,
    name: Entity<InputState>,
    adding: bool,
    add_error: String,
}

impl ServersSection {
    pub fn new(
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ServersSection {
        let api = workspace.read(cx).api().clone();
        let url = cx.new(|cx| InputState::new(window, cx).placeholder("https://otake.example"));
        let token = cx.new(|cx| InputState::new(window, cx).masked(true));
        let name = cx.new(|cx| InputState::new(window, cx));
        let section = ServersSection {
            api,
            admin: false,
            connections: Vec::new(),
            connection_error: String::new(),
            url,
            token,
            name,
            adding: false,
            add_error: String::new(),
        };
        section.load_admin(cx);
        section.load_connections(cx);
        section
    }

    /// Adding and removing servers is for admins; the server refuses the rest.
    fn load_admin(&self, cx: &mut Context<Self>) {
        let call = self.api.app();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            if let Ok(info) = call.await {
                this.update(cx, |this, cx| {
                    this.admin = info.admin;
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    fn load_connections(&self, cx: &mut Context<Self>) {
        let call = self.api.connections();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(list) => {
                        this.connections = list;
                        this.connection_error.clear();
                    }
                    Err(e) => this.connection_error = e.message,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.url.read(cx).value().trim().to_owned();
        let token = self.token.read(cx).value().to_string();
        let name = self.name.read(cx).value().trim().to_owned();
        if self.adding || url.is_empty() || token.is_empty() {
            return;
        }
        self.adding = true;
        self.add_error.clear();
        cx.notify();
        let call =
            self.api
                .add_connection(&url, &token, (!name.is_empty()).then_some(name.as_str()));
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.adding = false;
                match answer {
                    Ok(_) => {
                        for input in [&this.url, &this.token, &this.name] {
                            input.update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        this.load_connections(cx);
                    }
                    Err(e) => this.add_error = e.message,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn remove(&mut self, connection: &Connection, window: &mut Window, cx: &mut Context<Self>) {
        let answer = ask_confirm(
            window,
            cx,
            ConfirmPrompt::new(
                "Remove server?",
                format!(
                    "\"{}\" is removed. Workspaces linked through it must be unlinked first.",
                    connection.name
                ),
            )
            .ok("Remove")
            .danger(),
        );
        let api = self.api.clone();
        let id = connection.id.clone();
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let outcome = api.remove_connection(&id).await;
            this.update_in(cx, |this, _window, cx| {
                match outcome {
                    Ok(()) => this.load_connections(cx),
                    Err(e) => this.connection_error = e.message,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for ServersSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let mut body = stack().child(field_hint(
            "Other Otake servers this one can sync workspaces with. The token is stored here and never shown again.",
            cx,
        ));

        if !self.connection_error.is_empty() {
            body = body.child(notice(
                self.connection_error.clone(),
                Tone::Danger,
                None,
                cx,
            ));
        }

        let items: Vec<Div> = if self.connections.is_empty() {
            vec![row(cx).child(
                div()
                    .text_size(theme::TEXT_UI)
                    .text_color(cx.palette().text_muted)
                    .child("No servers yet."),
            )]
        } else {
            self.connections
                .iter()
                .enumerate()
                .map(|(i, connection)| server_row(i, connection, self.admin, &this, cx))
                .collect()
        };
        body = body.child(rows(cx).children(items));

        if !self.admin {
            return body;
        }

        body = body
            .child(field("Server URL", TextField::new(&self.url), cx))
            .child(field("Access token", TextField::new(&self.token), cx))
            .child(field("Name (optional)", TextField::new(&self.name), cx));
        if !self.add_error.is_empty() {
            body = body.child(notice(self.add_error.clone(), Tone::Danger, None, cx));
        }
        let disabled = self.adding
            || self.url.read(cx).value().trim().is_empty()
            || self.token.read(cx).value().is_empty();
        body.child(
            div().flex().child(
                Button::new("add-server")
                    .label("Add server")
                    .disabled(disabled)
                    .busy(self.adding)
                    .on_click(move |window, cx| {
                        this.update(cx, |this, cx| this.add(window, cx)).ok();
                    }),
            ),
        )
    }
}

/// One server: its name over its URL, and a remove button for admins.
fn server_row(
    i: usize,
    connection: &Connection,
    admin: bool,
    this: &WeakEntity<ServersSection>,
    cx: &App,
) -> Div {
    let muted = cx.palette().text_muted;
    let remove_this = this.clone();
    let remove_connection = connection.clone();
    row(cx)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(theme::TEXT_UI)
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .child(connection.name.clone()),
                )
                .child(
                    div()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(muted)
                        .child(connection.url.clone()),
                ),
        )
        .when(admin, |line| {
            line.child(
                icon_button(("remove-server", i), IconName::Trash, "Remove", px(28.), cx).on_click(
                    move |_, window, cx| {
                        remove_this
                            .update(cx, |this, cx| this.remove(&remove_connection, window, cx))
                            .ok();
                    },
                ),
            )
        })
}
