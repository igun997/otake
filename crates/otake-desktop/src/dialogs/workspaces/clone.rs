//! The dialog that clones a workspace from a server: the server, the workspace
//! on it, and the folder to make it in. From `web/src/lib/dialogs/CloneDialog.svelte`.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::FontWeight;
use gpui_kit::{
    div, px, App, AsyncApp, Context, Entity, SharedString, Subscription, WeakEntity, Window,
};

use super::{act, busy_hint, choice};
use crate::api::{Connection, RemoteWorkspace};
use crate::app::{AppModel, OtakeContext as _};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{
    self, dialog_actions, field, field_hint, notice, Button, Modal, ModalSize, Select,
    SelectOption, TextField, Tone,
};

/// Opens the dialog empty: the servers are read, nothing is picked, and the
/// folder to make the workspace in starts at the home folder.
pub(super) fn open(app: &Entity<AppModel>, window: &mut Window, cx: &mut App) {
    let home = app
        .read(cx)
        .info
        .as_ref()
        .and_then(|i| i.home.clone())
        .unwrap_or_default();
    let form = cx.new(|cx| CloneForm::new(app.clone(), home, window, cx));
    reopen(&form, window, cx);
}

fn reopen(form: &Entity<CloneForm>, window: &mut Window, cx: &mut App) {
    ui::open_modal(
        window,
        cx,
        Modal::new("Clone from a server")
            .size(ModalSize::Medium)
            .body(form.clone()),
    );
}

/// Opens the folder browser for the folder to make the workspace in; the
/// picked folder goes into the form, then the form is shown again.
fn browse(form: Entity<CloneForm>, window: &mut Window, cx: &mut App) {
    let start = form.read(cx).parent.read(cx).value().trim().to_owned();
    let start = (!start.is_empty()).then_some(start);
    let back = form.clone();
    super::browse_folder(
        window,
        cx,
        "Choose the parent folder",
        "Select this folder",
        start,
        move |picked, window, cx| {
            if let Some(path) = picked {
                back.update(cx, |form, cx| form.set_parent(path, window, cx));
            }
            reopen(&back, window, cx);
        },
    );
}

struct CloneForm {
    app: Entity<AppModel>,
    connections: Vec<Connection>,
    connection: Option<String>,
    remotes: Vec<RemoteWorkspace>,
    remote: Option<String>,
    loading_remotes: bool,
    busy: bool,
    error: Option<SharedString>,
    parent: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl CloneForm {
    fn new(
        app: Entity<AppModel>,
        home: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let parent = cx.new(|cx| InputState::new(window, cx).default_value(home));
        let subscriptions = vec![cx.observe(&parent, |_, _, cx| cx.notify())];
        let mut form = Self {
            app,
            connections: Vec::new(),
            connection: None,
            remotes: Vec::new(),
            remote: None,
            loading_remotes: false,
            busy: false,
            error: None,
            parent,
            _subscriptions: subscriptions,
        };
        form.read_servers(cx);
        form
    }

    fn read_servers(&mut self, cx: &mut Context<Self>) {
        let call = cx.api().connections();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(list) => this.connections = list,
                    Err(e) => this.error = Some(e.message.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_parent(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.parent
            .update(cx, |input, cx| input.set_value(path, window, cx));
    }

    /// Picks a server (none when `None`) and reads the workspaces it has.
    fn pick_connection(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.connection = id.clone();
        self.remotes.clear();
        self.remote = None;
        self.error = None;
        let Some(id) = id else {
            cx.notify();
            return;
        };
        self.loading_remotes = true;
        let call = cx.api().remote_workspaces(&id);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                // Only the server picked last may fill the list.
                if this.connection.as_deref() != Some(id.as_str()) {
                    return;
                }
                this.loading_remotes = false;
                match answer {
                    Ok(list) => this.remotes = list,
                    Err(e) => this.error = Some(e.message.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Clones the picked workspace into the folder typed. The dialog closes
    /// when the clone is listed and shown; a failure stays in the dialog.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(connection), Some(remote)) = (self.connection.clone(), self.remote.clone())
        else {
            return;
        };
        let parent = self.parent.read(cx).value().trim().to_owned();
        if self.busy || parent.is_empty() {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let call = cx.api().clone_workspace(&connection, &remote, &parent);
        let form = cx.entity();
        let app = self.app.clone();
        window
            .spawn(cx, async move |cx| match call.await {
                Ok(info) => {
                    app.update(cx, |model, cx| model.added(info, cx));
                    cx.update(ui::close_modal).ok();
                }
                Err(e) => {
                    form.update(cx, |form, cx| {
                        form.busy = false;
                        form.error = Some(e.message.into());
                        cx.notify();
                    });
                }
            })
            .detach();
    }
}

impl Render for CloneForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette().clone();
        let form = cx.entity();
        let weak = cx.weak_entity();
        let mut body = ui::stack();

        if let Some(error) = self.error.clone() {
            body = body.child(notice(
                error,
                Tone::Danger,
                Some(IconName::TriangleAlert),
                cx,
            ));
        }

        if self.connections.is_empty() {
            body = body.child(field_hint(
                "No server is connected yet. Add one under Settings → Servers, then come back here.",
                cx,
            ));
        } else {
            let picked = self
                .connection
                .as_deref()
                .and_then(|id| self.connections.iter().find(|c| c.id == id));
            let value = picked
                .map_or("Choose a server…", |c| c.name.as_str())
                .to_owned();
            let mut options = Vec::new();
            let none = weak.clone();
            options.push(SelectOption::new(
                "Choose a server…",
                self.connection.is_none(),
                move |_, cx| {
                    none.update(cx, |this, cx| this.pick_connection(None, cx))
                        .ok();
                },
            ));
            for connection in &self.connections {
                let id = connection.id.clone();
                let by = weak.clone();
                options.push(SelectOption::new(
                    connection.name.clone(),
                    picked.is_some_and(|c| c.id == connection.id),
                    move |_, cx| {
                        by.update(cx, |this, cx| this.pick_connection(Some(id.clone()), cx))
                            .ok();
                    },
                ));
            }
            body = body.child(field(
                "Server",
                Select::new("clone-server", value, options),
                cx,
            ));
        }

        if self.loading_remotes {
            body = body.child(busy_hint("Reading the server's workspaces…", cx));
        } else if self.connection.is_some() && self.remotes.is_empty() && self.error.is_none() {
            body = body.child(field_hint("The server has no workspaces.", cx));
        } else if !self.remotes.is_empty() {
            let mut list = div()
                .id("clone-remotes")
                .flex()
                .flex_col()
                .gap(px(2.))
                .max_h(px(220.))
                .overflow_y_scroll();
            for (i, remote) in self.remotes.iter().enumerate() {
                let selected = self.remote.as_deref() == Some(remote.id.as_str());
                let id = remote.id.clone();
                let by = act(weak.clone(), move |this, _, cx| {
                    this.remote = Some(id.clone());
                    cx.notify();
                });
                let mut item = choice(("remote", i), Some(by), window, cx)
                    .w_full()
                    .h(theme::ROW_H)
                    .child(remote.name.clone());
                if selected {
                    item = item.bg(p.bg_active).font_weight(FontWeight::MEDIUM);
                }
                list = list.child(item);
            }
            body = body.child(list);
        }

        let has_parent = !self.parent.read(cx).value().trim().is_empty();
        if self.remote.is_some() {
            let browse_from = form.clone();
            let picker = div()
                .flex()
                .gap(px(6.))
                .child(div().flex_1().min_w_0().child(TextField::new(&self.parent)))
                .child(
                    Button::new("clone-browse")
                        .label("Browse")
                        .on_click(move |window, cx| browse(browse_from.clone(), window, cx)),
                );
            body = body.child(
                field("Folder to create it in", picker, cx).child(field_hint(
                    "A folder named after the workspace is created here and filled from the server.",
                    cx,
                )),
            );
        }

        let can = self.remote.is_some() && has_parent;
        let cancel = Button::new("clone-cancel")
            .label("Cancel")
            .on_click(ui::close_modal);
        let clone = Button::new("clone-submit")
            .label("Clone")
            .primary()
            .busy(self.busy)
            .disabled(self.busy || !can)
            .on_click(move |window, cx| {
                form.update(cx, |this, cx| this.submit(window, cx));
            });
        body.child(dialog_actions().child(cancel).child(clone))
    }
}
