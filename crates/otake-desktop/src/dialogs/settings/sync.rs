//! Settings: the link of this workspace to a server. As `SyncSection.svelte`:
//! the state of a linked workspace, or the form that links an unlinked one.
//! Follows the link as the workspace reports it (`Changed::Remote`).

use chrono::{DateTime, Local};
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, App, AsyncApp, Context, Div, Entity, FontWeight, Hsla, Subscription, WeakEntity,
    Window,
};

use crate::api::{Api, Connection, RemoteStatus, RemoteWorkspace};
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui::{
    ask_confirm, close_modal, field_hint, notice, row, rows, setting, show_toast, stack, Button,
    ConfirmPrompt, Select, SelectOption, ToastKind, Tone,
};
use crate::workspace::{Changed, Workspace};

/// The body of the section, without its title: the settings dialog lays
/// it out among the others.
pub struct SyncSection {
    workspace: Entity<Workspace>,
    api: Api,
    workspace_id: String,
    admin: bool,
    connections: Vec<Connection>,
    /// The server picked in the link form, by id.
    link_connection: Option<String>,
    link_remotes: Vec<RemoteWorkspace>,
    /// The workspace on the server the link takes; `None` creates one with
    /// the workspace's name.
    link_target: Option<String>,
    link_busy: bool,
    link_error: String,
    _heard: Subscription,
}

impl SyncSection {
    pub fn new(
        workspace: Entity<Workspace>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SyncSection {
        let (api, workspace_id) = {
            let ws = workspace.read(cx);
            (ws.api().clone(), ws.id().to_owned())
        };
        let heard = cx.subscribe(&workspace, |this: &mut Self, _, change: &Changed, cx| {
            if matches!(change, Changed::Remote) {
                this.remote_changed(cx);
            }
        });
        let section = SyncSection {
            workspace,
            api,
            workspace_id,
            admin: false,
            connections: Vec::new(),
            link_connection: None,
            link_remotes: Vec::new(),
            link_target: None,
            link_busy: false,
            link_error: String::new(),
            _heard: heard,
        };
        section.load_admin(cx);
        if !section.linked(cx) {
            section.load_connections(cx);
        }
        section
    }

    fn linked(&self, cx: &App) -> bool {
        self.workspace
            .read(cx)
            .remote
            .as_ref()
            .is_some_and(|remote| remote.linked)
    }

    fn remote_changed(&mut self, cx: &mut Context<Self>) {
        if !self.linked(cx) {
            self.load_connections(cx);
        }
        cx.notify();
    }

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
                    Ok(list) => this.connections = list,
                    Err(e) => this.link_error = e.message,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Picks the server of the link form and lists its workspaces.
    fn choose_connection(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.link_connection = id.clone();
        self.link_remotes.clear();
        self.link_target = None;
        self.link_error.clear();
        if let Some(id) = id {
            let call = self.api.remote_workspaces(&id);
            cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                let answer = call.await;
                this.update(cx, |this, cx| {
                    // A later pick of another server wins over this answer.
                    if this.link_connection.as_deref() == Some(id.as_str()) {
                        match answer {
                            Ok(list) => this.link_remotes = list,
                            Err(e) => this.link_error = e.message,
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    fn link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.link_connection.clone() else {
            return;
        };
        if self.link_busy || !self.admin {
            return;
        }
        self.link_busy = true;
        self.link_error.clear();
        cx.notify();
        let call =
            self.api
                .link_remote(&self.workspace_id, &connection, self.link_target.as_deref());
        let workspace = self.workspace.clone();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, _window, cx| {
                this.link_busy = false;
                match answer {
                    Ok(_) => workspace.update(cx, |ws, cx| ws.load_remote(cx)),
                    Err(e) => this.link_error = e.message,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn sync_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let call = self.api.sync_remote(&self.workspace_id);
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |_, window, cx| match answer {
                Ok(()) => show_toast(window, cx, ToastKind::Ok, "Sync started."),
                Err(e) => show_toast(window, cx, ToastKind::Error, e.message),
            })
            .ok();
        })
        .detach();
    }

    fn unlink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = ask_confirm(
            window,
            cx,
            ConfirmPrompt::new(
                "Unlink workspace?",
                "The files stay on both sides, but they stop syncing.",
            )
            .ok("Unlink")
            .danger(),
        );
        let api = self.api.clone();
        let id = self.workspace_id.clone();
        let workspace = self.workspace.clone();
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let outcome = api.unlink_remote(&id).await;
            this.update_in(cx, |_, window, cx| match outcome {
                Ok(()) => workspace.update(cx, |ws, cx| ws.load_remote(cx)),
                Err(e) => show_toast(window, cx, ToastKind::Error, e.message),
            })
            .ok();
        })
        .detach();
    }

    /// Opens a conflict copy in a tab; the settings close, as the web's do.
    fn open_conflict(&self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        close_modal(window, cx);
        self.workspace.update(cx, |ws, cx| ws.open_path(path, cx));
    }

    fn render_linked(&self, remote: &RemoteStatus, cx: &mut Context<Self>) -> Div {
        let this = cx.entity().downgrade();
        let p = cx.palette();
        let muted = p.text_muted;

        let server = remote.connection.as_ref().map(|connection| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .child(connection.name.clone())
                .child(div().text_color(muted).child(connection.url.clone()))
        });
        let workspace_name = remote
            .workspace
            .as_ref()
            .map(|ws| ws.name.clone())
            .unwrap_or_default();
        let state = div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(state_color(&remote.state, p))
                    .child(state_label(&remote.state)),
            )
            .child(remote.message.clone());

        let kv = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .min_w_0()
            .text_size(theme::TEXT_UI)
            .child(pair("Server", server.unwrap_or_else(|| div()), cx))
            .child(pair("Workspace on the server", workspace_name, cx))
            .child(pair("State", state, cx))
            .child(pair("Last sync", last_sync_label(remote.last_sync), cx))
            .child(pair("Pending", pending_label(remote.pending), cx));

        let mut body = stack().child(kv);

        if !remote.conflicts.is_empty() {
            let conflicts = remote.conflicts.iter().enumerate().map(|(i, path)| {
                let text = cx.palette().text;
                let this = this.clone();
                let target = path.clone();
                row(cx).child(
                    div()
                        .id(("conflict", i))
                        .min_w_0()
                        .cursor_pointer()
                        .text_color(text)
                        .underline()
                        .child(path.clone())
                        .on_click(move |_, window, cx| {
                            let target = target.clone();
                            this.update(cx, |this, cx| this.open_conflict(&target, window, cx))
                                .ok();
                        }),
                )
            });
            body = body.child(
                stack()
                    .child(field_hint(
                        "Conflict copies: the server's version, kept next to yours.",
                        cx,
                    ))
                    .child(rows(cx).children(conflicts)),
            );
        }

        let syncing = remote.state == "syncing";
        let sync_this = this.clone();
        let unlink_this = this;
        body.child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .mt(px(4.))
                .child(
                    Button::new("sync-now")
                        .label("Sync now")
                        .disabled(syncing)
                        .on_click(move |window, cx| {
                            sync_this
                                .update(cx, |this, cx| this.sync_now(window, cx))
                                .ok();
                        }),
                )
                .when(self.admin, |actions| {
                    actions.child(Button::new("unlink").label("Unlink").danger().on_click(
                        move |window, cx| {
                            unlink_this
                                .update(cx, |this, cx| this.unlink(window, cx))
                                .ok();
                        },
                    ))
                }),
        )
    }

    fn render_unlinked(&self, cx: &mut Context<Self>) -> Div {
        let this = cx.entity().downgrade();
        let mut body = stack().child(field_hint(
            "Keeps this workspace in step with a workspace on a server, both ways. Unlinking leaves the files where they are.",
            cx,
        ));
        if self.connections.is_empty() {
            return body.child(
                div()
                    .text_size(theme::TEXT_UI)
                    .text_color(cx.palette().text_muted)
                    .child("Add a server under Servers first."),
            );
        }

        let chosen = self
            .link_connection
            .as_ref()
            .and_then(|id| self.connections.iter().find(|c| &c.id == id));
        let server_label = chosen.map_or("Choose a server…", |c| c.name.as_str());
        let mut server_options = vec![{
            let this = this.clone();
            SelectOption::new("Choose a server…", chosen.is_none(), move |_, cx| {
                this.update(cx, |this, cx| this.choose_connection(None, cx))
                    .ok();
            })
        }];
        server_options.extend(self.connections.iter().map(|connection| {
            let this = this.clone();
            let id = connection.id.clone();
            SelectOption::new(
                connection.name.clone(),
                chosen.is_some_and(|c| c.id == connection.id),
                move |_, cx| {
                    let id = id.clone();
                    this.update(cx, |this, cx| this.choose_connection(Some(id), cx))
                        .ok();
                },
            )
        }));
        body = body.child(setting(
            "Server",
            "",
            Select::new("link-server", server_label, server_options),
            cx,
        ));

        if self.link_connection.is_some() {
            let target_label = self
                .link_target
                .as_ref()
                .and_then(|id| self.link_remotes.iter().find(|r| &r.id == id))
                .map_or("Create a workspace on the server with this name", |r| {
                    r.name.as_str()
                });
            let mut target_options = vec![{
                let this = this.clone();
                SelectOption::new(
                    "Create a workspace on the server with this name",
                    self.link_target.is_none(),
                    move |_, cx| {
                        this.update(cx, |this, cx| {
                            this.link_target = None;
                            cx.notify();
                        })
                        .ok();
                    },
                )
            }];
            target_options.extend(self.link_remotes.iter().map(|target| {
                let this = this.clone();
                let id = target.id.clone();
                SelectOption::new(
                    target.name.clone(),
                    self.link_target.as_deref() == Some(target.id.as_str()),
                    move |_, cx| {
                        let id = id.clone();
                        this.update(cx, |this, cx| {
                            this.link_target = Some(id);
                            cx.notify();
                        })
                        .ok();
                    },
                )
            }));
            body = body.child(setting(
                "Workspace on the server",
                "",
                Select::new("link-remote", target_label, target_options),
                cx,
            ));
        }

        if !self.link_error.is_empty() {
            body = body.child(notice(self.link_error.clone(), Tone::Danger, None, cx));
        }

        let link_this = this;
        let disabled = self.link_connection.is_none() || self.link_busy || !self.admin;
        body.child(
            div().flex().flex_wrap().gap(px(8.)).mt(px(4.)).child(
                Button::new("link-workspace")
                    .label("Link workspace")
                    .primary()
                    .disabled(disabled)
                    .busy(self.link_busy)
                    .on_click(move |window, cx| {
                        link_this.update(cx, |this, cx| this.link(window, cx)).ok();
                    }),
            ),
        )
    }
}

impl Render for SyncSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let remote = self.workspace.read(cx).remote.clone();
        match remote {
            Some(remote) if remote.linked => self.render_linked(&remote, cx),
            _ => self.render_unlinked(cx),
        }
    }
}

/// A key and its value in a column: the key muted, the value wrapping.
fn pair(label: &str, value: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .gap(px(24.))
        .min_w_0()
        .child(
            div()
                .w(px(170.))
                .flex_none()
                .text_color(cx.palette().text_muted)
                .child(label.to_owned()),
        )
        .child(div().flex_1().min_w_0().child(value))
}

/// The state as the web shows it: its word, with the first letter capitalised.
pub fn state_label(state: &str) -> String {
    let mut chars = state.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The colour of a state: idle is ok, syncing and offline are a warning,
/// an error is a danger; anything else reads as plain text.
pub fn state_color(state: &str, p: &Palette) -> Hsla {
    match state {
        "idle" => p.ok,
        "syncing" | "offline" => p.warn,
        "error" => p.danger,
        _ => p.text,
    }
}

/// `1 file` or `n files`.
pub fn pending_label(pending: u64) -> String {
    format!("{pending} {}", if pending == 1 { "file" } else { "files" })
}

/// The last sync, or `Not yet` when there has not been one.
pub fn last_sync_label(last_sync: Option<i64>) -> String {
    match last_sync {
        Some(ms) if ms != 0 => format_time(ms),
        _ => "Not yet".to_owned(),
    }
}

/// A time in milliseconds since the epoch, as `Dec 6, 2026, 7:29 AM` in local
/// time. Empty for no time (zero).
pub fn format_time(ms: i64) -> String {
    if ms == 0 {
        return String::new();
    }
    DateTime::from_timestamp_millis(ms)
        .map(|at| {
            at.with_timezone(&Local)
                .format("%b %-d, %Y, %-I:%M %p")
                .to_string()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_read_capitalised() {
        assert_eq!(state_label("idle"), "Idle");
        assert_eq!(state_label("syncing"), "Syncing");
        assert_eq!(state_label(""), "");
    }

    #[test]
    fn pending_counts_files_in_the_singular_for_one() {
        assert_eq!(pending_label(0), "0 files");
        assert_eq!(pending_label(1), "1 file");
        assert_eq!(pending_label(2), "2 files");
    }

    #[test]
    fn last_sync_is_not_yet_until_a_sync_happened() {
        assert_eq!(last_sync_label(None), "Not yet");
        assert_eq!(last_sync_label(Some(0)), "Not yet");
        assert_eq!(format_time(0), "");
    }

    #[test]
    fn each_state_has_its_colour() {
        let p = Palette::light();
        assert_eq!(state_color("idle", &p), p.ok);
        assert_eq!(state_color("syncing", &p), p.warn);
        assert_eq!(state_color("offline", &p), p.warn);
        assert_eq!(state_color("error", &p), p.danger);
        assert_eq!(state_color("unknown", &p), p.text);
    }
}
