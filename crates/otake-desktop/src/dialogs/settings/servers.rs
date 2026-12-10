//! Settings: the servers this Otake knows, as `ServersSection.svelte`: the
//! list, the form that adds one, and removing one with a confirmation. A
//! server is signed in to with an email and password (the default), or with
//! an access token.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, App, AsyncApp, Context, Div, Entity, Stateful, Subscription, WeakEntity, Window,
};

use crate::api::{Api, Connection};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{
    ask_confirm, ask_text, field, field_hint, icon_button, notice, row, rows, stack, Button,
    ConfirmPrompt, TextField, TextPrompt, Tone,
};
use crate::workspace::Workspace;

/// How the form signs in to the new server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Via {
    Password,
    Token,
}

/// The body of the section, without its title: the settings dialog lays
/// it out among the others.
pub struct ServersSection {
    api: Api,
    admin: bool,
    connections: Vec<Connection>,
    connection_error: String,
    via: Via,
    url: Entity<InputState>,
    email: Entity<InputState>,
    password: Entity<InputState>,
    token: Entity<InputState>,
    name: Entity<InputState>,
    adding: bool,
    add_error: String,
    /// Enter in any field adds the server.
    _submits: Vec<Subscription>,
}

impl ServersSection {
    pub fn new(
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ServersSection {
        let api = workspace.read(cx).api().clone();
        let url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://otake.example")
                .submit_on_enter(true)
        });
        let email = cx.new(|cx| InputState::new(window, cx).submit_on_enter(true));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .submit_on_enter(true)
        });
        let token = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .submit_on_enter(true)
        });
        let name = cx.new(|cx| InputState::new(window, cx).submit_on_enter(true));
        let _submits = [&url, &email, &password, &token, &name]
            .into_iter()
            .map(|input| submit_on_enter(input, window, cx))
            .collect();
        let section = ServersSection {
            api,
            admin: false,
            connections: Vec::new(),
            connection_error: String::new(),
            via: Via::Password,
            url,
            email,
            password,
            token,
            name,
            adding: false,
            add_error: String::new(),
            _submits,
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

    /// The form has what its sign-in needs: an address, and an email and
    /// password, or a token.
    fn ready(&self, cx: &App) -> bool {
        if self.url.read(cx).value().trim().is_empty() {
            return false;
        }
        match self.via {
            Via::Password => {
                !self.email.read(cx).value().trim().is_empty()
                    && !self.password.read(cx).value().is_empty()
            }
            Via::Token => !self.token.read(cx).value().is_empty(),
        }
    }

    fn switch_to(&mut self, via: Via, cx: &mut Context<Self>) {
        self.via = via;
        cx.notify();
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.adding || !self.ready(cx) {
            return;
        }
        let url = self.url.read(cx).value().trim().to_owned();
        let name = self.name.read(cx).value().trim().to_owned();
        let name = (!name.is_empty()).then_some(name);
        let via = self.via;
        let call = match via {
            Via::Password => {
                let email = self.email.read(cx).value().trim().to_owned();
                let password = self.password.read(cx).value().to_string();
                self.api
                    .add_connection_with_password(&url, &email, &password, name.as_deref())
            }
            Via::Token => {
                let token = self.token.read(cx).value().to_string();
                self.api.add_connection(&url, &token, name.as_deref())
            }
        };
        self.adding = true;
        self.add_error.clear();
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.adding = false;
                // The password does not stay in the field after an attempt.
                this.password
                    .update(cx, |input, cx| input.set_value("", window, cx));
                match answer {
                    Ok(_) => {
                        for input in [&this.url, &this.email, &this.token, &this.name] {
                            input.update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        this.load_connections(cx);
                    }
                    Err(e) => {
                        this.add_error = if e.status == 401 && via == Via::Password {
                            "Wrong email or password for that server.".to_owned()
                        } else {
                            e.message
                        };
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A server that moved (a new domain) keeps its links: only its address changes.
    fn change_address(
        &mut self,
        connection: &Connection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = ask_text(
            window,
            cx,
            TextPrompt::new("Change address", "Server URL")
                .value(connection.url.clone())
                .ok("Change"),
        );
        let api = self.api.clone();
        let (id, current) = (connection.id.clone(), connection.url.clone());
        cx.spawn_in(window, async move |this, cx| {
            let Ok(url) = answer.await else {
                return;
            };
            if url.is_empty() || url == current {
                return;
            }
            let outcome = api.move_connection(&id, &url).await;
            this.update_in(cx, |this, _window, cx| {
                match outcome {
                    Ok(_) => {
                        this.connection_error.clear();
                        this.load_connections(cx);
                    }
                    Err(e) => this.connection_error = e.message,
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

/// Enter in `input` adds the server.
fn submit_on_enter(
    input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<ServersSection>,
) -> Subscription {
    cx.subscribe_in(
        input,
        window,
        |this: &mut ServersSection, _: &Entity<InputState>, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.add(window, cx);
            }
        },
    )
}

impl Render for ServersSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let mut body = stack().child(field_hint(
            "Other Otake servers this one can sync workspaces with. The sign-in is kept here and never shown again. When a server moves to another address, change the address here: linked workspaces go on syncing where they were.",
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

        body = body.child(field("Server URL", TextField::new(&self.url), cx));
        body = match self.via {
            Via::Password => body
                .child(field("Email", TextField::new(&self.email), cx))
                .child(field("Password", TextField::new(&self.password), cx))
                .child(field_hint("Admins sign in with a token.", cx))
                .child(link_button(
                    "use-token",
                    "Use an access token",
                    Via::Token,
                    &this,
                    cx,
                )),
            Via::Token => body
                .child(field("Access token", TextField::new(&self.token), cx))
                .child(link_button(
                    "use-password",
                    "Sign in with email and password",
                    Via::Password,
                    &this,
                    cx,
                )),
        };
        body = body.child(field("Name (optional)", TextField::new(&self.name), cx));
        if !self.add_error.is_empty() {
            body = body.child(notice(self.add_error.clone(), Tone::Danger, None, cx));
        }
        let disabled = self.adding || !self.ready(cx);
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

/// A text link that switches the sign-in of the form: underlined, as the
/// web's `.link-btn`.
fn link_button(
    id: &'static str,
    label: &'static str,
    via: Via,
    this: &WeakEntity<ServersSection>,
    cx: &App,
) -> Stateful<Div> {
    let palette = cx.palette().clone();
    let this = this.clone();
    div()
        .id(id)
        .self_start()
        .cursor_pointer()
        .text_size(px(13.))
        .text_color(palette.text)
        .underline()
        .text_decoration_color(palette.link_underline)
        .child(label)
        .on_click(move |_, _, cx| {
            this.update(cx, |this, cx| this.switch_to(via, cx)).ok();
        })
}

/// One server: its name over its URL, and for admins the buttons that change its address and
/// remove it.
fn server_row(
    i: usize,
    connection: &Connection,
    admin: bool,
    this: &WeakEntity<ServersSection>,
    cx: &App,
) -> Div {
    let muted = cx.palette().text_muted;
    let move_this = this.clone();
    let move_connection = connection.clone();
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
                icon_button(
                    ("move-server", i),
                    IconName::PenLine,
                    "Change address",
                    px(28.),
                    cx,
                )
                .on_click(move |_, window, cx| {
                    move_this
                        .update(cx, |this, cx| {
                            this.change_address(&move_connection, window, cx)
                        })
                        .ok();
                }),
            )
            .child(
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
