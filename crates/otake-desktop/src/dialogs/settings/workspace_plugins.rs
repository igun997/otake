//! Settings: the plugins of this workspace, as the workspace part of `SettingsDialog.svelte`
//! does it. Each installed plugin on or off, its sign-in, the folders it is linked to or handed,
//! and the views it puts in settings. Members read the list; an administrator changes it.

use std::collections::HashMap;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, App, AsyncApp, Context, Div, Entity, FontWeight, SharedString, Subscription,
    WeakEntity, Window,
};

use crate::api::{
    Api, ApiError, Call, FolderLink, LinkState, StoreFolder, ViewPlace, WorkspacePlugin,
};
use crate::dialogs::settings::tokens::copy_text;
use crate::plugins::{PluginView, Shape, ViewPick};
use crate::theme::{self, ActivePalette as _};
use crate::times::format_time;
use crate::ui::{
    ask_confirm, chip, code_block, field, field_hint, notice, row, rows, setting, show_toast,
    stack, Button, ConfirmPrompt, Select, SelectOption, Switch, TextField, ToastKind, Tone,
};
use crate::views::home::heading;
use crate::workspace::{Changed, Workspace};

/// The form that links a folder of the workspace to a folder of the plugin's store. It is
/// kept per plugin, so that what was typed in it stays while the page is open.
struct LinkForm {
    /// A workspace folder typed here, made when it is not there. Empty: the folder picked is used.
    typed: Entity<InputState>,
    /// A link or an id of a folder of the store, to find it without browsing.
    address: Entity<InputState>,
    /// Whether the form is open.
    open: bool,
    /// The store folders the browse went through, from the top.
    at: Vec<StoreFolder>,
    /// The folders of the store at the end of `at`, or at the top of the store.
    shown: Vec<StoreFolder>,
    /// The store folder the link takes.
    chosen: Option<StoreFolder>,
    /// A browse or a link is in flight.
    busy: bool,
    error: Option<SharedString>,
}

/// The body of the section, without its title: the settings dialog lays it out among the others.
pub struct WorkspacePluginsSection {
    workspace: Entity<Workspace>,
    api: Api,
    /// Whether the person is an administrator. Only an administrator changes the plugins.
    admin: bool,
    /// The folder each plugin's pickers have picked, by plugin id: "" is all of the workspace.
    picks: HashMap<String, String>,
    links: HashMap<String, LinkForm>,
    /// The views a plugin puts in settings, by plugin id and view id.
    views: HashMap<(String, String), Entity<PluginView>>,
    _heard: Subscription,
}

impl WorkspacePluginsSection {
    pub fn new(
        workspace: Entity<Workspace>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> WorkspacePluginsSection {
        let api = workspace.read(cx).api().clone();
        let heard = cx.subscribe(&workspace, |_: &mut Self, _, change: &Changed, cx| {
            if matches!(change, Changed::Plugins) {
                cx.notify();
            }
        });
        let section = WorkspacePluginsSection {
            workspace,
            api: api.clone(),
            admin: false,
            picks: HashMap::new(),
            links: HashMap::new(),
            views: HashMap::new(),
            _heard: heard,
        };
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            if let Ok(info) = api.app().await {
                this.update(cx, |this, cx| {
                    this.admin = info.admin;
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        section
    }

    /// Makes what the plugins on the page need: the link forms and the settings views. Both
    /// need a window, which only the page has.
    fn prepare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let plugins = self.workspace.read(cx).plugins.clone();
        for plugin in &plugins {
            if plugin.provides.connector && !self.links.contains_key(&plugin.id) {
                let typed = cx.new(|cx| InputState::new(window, cx).placeholder("Folder name"));
                let address =
                    cx.new(|cx| InputState::new(window, cx).placeholder("Paste the folder's link"));
                self.links.insert(
                    plugin.id.clone(),
                    LinkForm {
                        typed,
                        address,
                        open: false,
                        at: Vec::new(),
                        shown: Vec::new(),
                        chosen: None,
                        busy: false,
                        error: None,
                    },
                );
            }
            if !(plugin.enabled && self.admin) {
                continue;
            }
            for view in plugin
                .views
                .iter()
                .filter(|view| view.place == ViewPlace::Settings)
            {
                let key = (plugin.id.clone(), view.id.clone());
                if self.views.contains_key(&key) {
                    continue;
                }
                let pick = ViewPick {
                    plugin: plugin.id.clone(),
                    view: view.id.clone(),
                    title: view.title.clone(),
                    path: None,
                };
                let workspace = self.workspace.clone();
                let page = cx.new(|cx| PluginView::new(workspace, pick, Shape::Inline, window, cx));
                self.views.insert(key, page);
            }
        }
    }

    fn workspace_id(&self, cx: &App) -> String {
        self.workspace.read(cx).id().to_owned()
    }

    /// Says what a call did in a toast, and reads the plugins of the workspace again.
    fn finish<T>(
        &self,
        answer: Result<T, ApiError>,
        done: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (answer, done) {
            (Ok(_), Some(done)) => show_toast(window, cx, ToastKind::Ok, done),
            (Ok(_), None) => {}
            (Err(e), _) => show_toast(window, cx, ToastKind::Error, e.message),
        }
        self.workspace
            .update(cx, |workspace, cx| workspace.load_plugins(cx));
    }

    fn run<T: 'static>(
        &self,
        call: Call<T>,
        done: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| this.finish(answer, done, window, cx))
                .ok();
        })
        .detach();
    }

    fn set_enabled(&mut self, plugin: &str, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let call = self
            .api
            .set_workspace_plugin(&self.workspace_id(cx), plugin, Some(on), None);
        let plugin = plugin.to_owned();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                if !on {
                    this.views.retain(|(id, _), _| id != &plugin);
                }
                this.finish(answer, None, window, cx);
            })
            .ok();
        })
        .detach();
    }

    fn set_folders(
        &self,
        plugin: &str,
        folders: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let call = self.api.set_workspace_plugin(
            &self.workspace_id(cx),
            plugin,
            None,
            Some(folders.as_slice()),
        );
        self.run(call, None, window, cx);
    }

    fn sign_in(&self, plugin: &str, window: &mut Window, cx: &mut Context<Self>) {
        let call = self.api.plugin_signin(&self.workspace_id(cx), plugin);
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| match answer {
                // The provider sends the browser back to Otake, which says the sign-in is done;
                // the status event then reads the account again.
                Ok(sign_in) => {
                    cx.open_url(&sign_in.url);
                    this.workspace
                        .update(cx, |workspace, cx| workspace.load_plugins(cx));
                }
                Err(e) => show_toast(window, cx, ToastKind::Error, e.message),
            })
            .ok();
        })
        .detach();
    }

    fn sign_out(&self, plugin: &str, window: &mut Window, cx: &mut Context<Self>) {
        let answer = ask_confirm(
            window,
            cx,
            ConfirmPrompt::new(
                "Sign out?",
                "The sign-in is taken back at the provider. The files stay.",
            )
            .ok("Sign out")
            .danger(),
        );
        let call = self.api.plugin_signout(&self.workspace_id(cx), plugin);
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let outcome = call.await;
            this.update_in(cx, |this, window, cx| {
                this.finish(outcome, Some("Signed out."), window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn sync(&self, plugin: &str, window: &mut Window, cx: &mut Context<Self>) {
        let call = self.api.sync_plugin(&self.workspace_id(cx), plugin);
        self.run(call, Some("Sync started."), window, cx);
    }

    fn unlink(&self, plugin: &str, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        let answer = ask_confirm(
            window,
            cx,
            ConfirmPrompt::new(
                "Unlink folder?",
                "The files stay on both sides, but they stop syncing.",
            )
            .ok("Unlink")
            .danger(),
        );
        let call = self
            .api
            .unlink_plugin_folder(&self.workspace_id(cx), plugin, link);
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let outcome = call.await;
            this.update_in(cx, |this, window, cx| {
                this.finish(outcome, Some("Folder unlinked."), window, cx)
            })
            .ok();
        })
        .detach();
    }

    /// Reads one folder of the plugin's store below `parent`, or at the top of the store.
    fn browse(
        &mut self,
        plugin: &str,
        parent: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let call = self
            .api
            .plugin_browse(&self.workspace_id(cx), plugin, parent.as_deref());
        if let Some(form) = self.links.get_mut(plugin) {
            form.busy = true;
        }
        let plugin = plugin.to_owned();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if let Some(form) = this.links.get_mut(&plugin) {
                    form.busy = false;
                    match answer {
                        Ok(store) => {
                            form.shown = store.folders;
                            form.error = None;
                        }
                        Err(e) => form.error = Some(e.message.into()),
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn open_link(&mut self, plugin: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.links.get_mut(plugin) else {
            return;
        };
        form.open = true;
        form.at.clear();
        form.shown.clear();
        form.chosen = None;
        form.error = None;
        self.browse(plugin, None, window, cx);
    }

    fn close_link(&mut self, plugin: &str, cx: &mut Context<Self>) {
        if let Some(form) = self.links.get_mut(plugin) {
            form.open = false;
            form.at.clear();
            form.shown.clear();
            form.chosen = None;
            form.error = None;
        }
        cx.notify();
    }

    /// Goes into a folder of the store.
    fn enter(
        &mut self,
        plugin: &str,
        folder: StoreFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.links.get_mut(plugin) else {
            return;
        };
        let parent = folder.id.clone();
        form.at.push(folder);
        form.chosen = None;
        self.browse(plugin, Some(parent), window, cx);
    }

    /// Goes back to the folder above the one the browse is in.
    fn up(&mut self, plugin: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.links.get_mut(plugin) else {
            return;
        };
        form.at.pop();
        form.chosen = None;
        let parent = form.at.last().map(|folder| folder.id.clone());
        self.browse(plugin, parent, window, cx);
    }

    fn choose(&mut self, plugin: &str, folder: StoreFolder, cx: &mut Context<Self>) {
        if let Some(form) = self.links.get_mut(plugin) {
            form.chosen = Some(folder);
        }
        cx.notify();
    }

    /// Finds the folder of the store at the link or id typed, and chooses it.
    fn find(&mut self, plugin: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.links.get_mut(plugin) else {
            return;
        };
        let address = form.address.read(cx).value().trim().to_owned();
        if address.is_empty() || form.busy {
            return;
        }
        form.busy = true;
        form.error = None;
        let call = self
            .api
            .plugin_find(&self.workspace_id(cx), plugin, &address);
        let plugin = plugin.to_owned();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                let Some(form) = this.links.get_mut(&plugin) else {
                    return;
                };
                form.busy = false;
                match answer {
                    // A place that only holds folders is opened, not chosen.
                    Ok(folder) if folder.container => {
                        let parent = folder.id.clone();
                        form.at = vec![folder];
                        form.chosen = None;
                        this.browse(&plugin, Some(parent), window, cx);
                    }
                    Ok(folder) => {
                        form.chosen = Some(folder);
                        form.address
                            .update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    Err(e) => form.error = Some(e.message.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn pick(&mut self, plugin: &str, folder: String, cx: &mut Context<Self>) {
        self.picks.insert(plugin.to_owned(), folder);
        cx.notify();
    }

    /// Links the folder typed, or else the folder picked, to the chosen folder of the store.
    fn link(&mut self, plugin: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.links.get_mut(plugin) else {
            return;
        };
        let Some(remote) = form.chosen.clone() else {
            return;
        };
        let typed = form.typed.read(cx).value().trim().to_owned();
        let folder = if typed.is_empty() {
            self.picks.get(plugin).cloned().unwrap_or_default()
        } else {
            typed
        };
        form.busy = true;
        form.error = None;
        let call = self
            .api
            .link_plugin_folder(&self.workspace_id(cx), plugin, &folder, &remote);
        let plugin = plugin.to_owned();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                let Some(form) = this.links.get_mut(&plugin) else {
                    return;
                };
                form.busy = false;
                match answer {
                    Ok(_) => {
                        form.open = false;
                        form.at.clear();
                        form.shown.clear();
                        form.chosen = None;
                        form.typed
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        show_toast(window, cx, ToastKind::Ok, "Folder linked.");
                        this.workspace
                            .update(cx, |workspace, cx| workspace.load_plugins(cx));
                    }
                    Err(e) => {
                        form.error = Some(e.message.into());
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// The folders of the workspace the pickers offer; "" is all of it.
    fn folder_options(&self, cx: &App) -> Vec<(String, String)> {
        let workspace = self.workspace.read(cx);
        std::iter::once((String::new(), "All of the workspace".to_owned()))
            .chain(
                workspace
                    .entries
                    .iter()
                    .filter(|entry| entry.kind == crate::api::Kind::Folder)
                    .map(|entry| (entry.path.clone(), entry.path.clone())),
            )
            .collect()
    }

    /// A picker of the workspace's folders, which picks into `picks` for the plugin.
    fn folder_picker(&self, plugin_id: &str, this: &WeakEntity<Self>, cx: &App) -> Select {
        let options = self.folder_options(cx);
        let current = self.picks.get(plugin_id).cloned().unwrap_or_default();
        let shown = options
            .iter()
            .find(|(value, _)| value == &current)
            .map_or_else(|| current.clone(), |(_, label)| label.clone());
        let choices = options
            .into_iter()
            .map(|(value, label)| {
                let this = this.clone();
                let plugin_id = plugin_id.to_owned();
                let selected = value == current;
                SelectOption::new(label, selected, move |_, cx| {
                    let (this, plugin_id, value) = (this.clone(), plugin_id.clone(), value.clone());
                    this.update(cx, |this, cx| this.pick(&plugin_id, value, cx))
                        .ok();
                })
            })
            .collect();
        Select::new(
            SharedString::from(format!("plugin-folder-{plugin_id}")),
            shown,
            choices,
        )
    }

    /// The sign-in of a plugin that asks for one.
    fn auth_block(
        &self,
        plugin_id: &str,
        auth: &crate::api::PluginAuth,
        this: &WeakEntity<Self>,
        cx: &App,
    ) -> Div {
        let mut block = stack();
        if !auth.ready {
            let redirect = auth.redirect_uri.clone();
            block = block.child(field_hint(
                "Fill in the OAuth client id and client secret above, under Plugins, then sign in. Register this redirect address with the provider:",
                cx,
            ));
            let copy = Button::new(SharedString::from(format!(
                "plugin-copy-redirect-{plugin_id}"
            )))
            .label("Copy")
            .icon(crate::assets::IconName::Copy)
            .small()
            .on_click({
                let redirect = redirect.clone();
                move |window, cx| {
                    copy_text(redirect.clone(), "Redirect address copied.", window, cx);
                }
            });
            block = block.child(code_block(
                None,
                Some(copy.into_any_element()),
                redirect,
                cx,
            ));
        } else if let Some(account) = &auth.account {
            let who = if account.name.is_empty() {
                "Signed in".to_owned()
            } else {
                format!("Signed in as {}", account.name)
            };
            let mut line = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(who);
            if self.admin {
                let (id, this) = (plugin_id.to_owned(), this.clone());
                line = line.child(
                    Button::new(SharedString::from(format!("plugin-signout-{plugin_id}")))
                        .label("Sign out")
                        .danger()
                        .on_click(move |window, cx| {
                            this.update(cx, |this, cx| this.sign_out(&id, window, cx))
                                .ok();
                        }),
                );
            }
            block = block.child(line);
        } else if self.admin {
            let (id, this) = (plugin_id.to_owned(), this.clone());
            block = block.child(
                div().flex().child(
                    Button::new(SharedString::from(format!("plugin-signin-{plugin_id}")))
                        .label("Sign in")
                        .primary()
                        .on_click(move |window, cx| {
                            this.update(cx, |this, cx| this.sign_in(&id, window, cx))
                                .ok();
                        }),
                ),
            );
        } else {
            block = block.child(field_hint("Not signed in yet.", cx));
        }
        field("Sign-in", block, cx)
    }

    /// The links of a plugin that keeps folders in step: each one, and the form that adds one.
    fn links_block(&self, plugin: &WorkspacePlugin, this: &WeakEntity<Self>, cx: &App) -> Div {
        let p = cx.palette();
        let mut block = stack().child(heading("Linked folders", p));
        if plugin.links.is_empty() {
            block = block.child(field_hint("No folder is linked yet.", cx));
        } else {
            block = block.child(
                rows(cx).children(
                    plugin
                        .links
                        .iter()
                        .map(|link| self.link_row(&plugin.id, link, this, cx)),
                ),
            );
        }
        if self.admin {
            if let Some(form) = self.links.get(&plugin.id) {
                block = block.child(self.link_form(&plugin.id, form, this, cx));
            }
        }
        block
    }

    fn link_row(
        &self,
        plugin_id: &str,
        link: &FolderLink,
        this: &WeakEntity<Self>,
        cx: &App,
    ) -> Div {
        let p = cx.palette();
        let folder = if link.folder.is_empty() {
            "All of the workspace".to_owned()
        } else {
            link.folder.clone()
        };
        let mut actions = div().flex().flex_none().items_center().gap(px(8.));
        let (sync_plugin, sync_this) = (plugin_id.to_owned(), this.clone());
        actions = actions.child(
            Button::new(SharedString::from(format!("plugin-sync-{}", link.id)))
                .label("Sync now")
                .small()
                .disabled(link.state == LinkState::Syncing)
                .on_click(move |window, cx| {
                    sync_this
                        .update(cx, |this, cx| this.sync(&sync_plugin, window, cx))
                        .ok();
                }),
        );
        if self.admin {
            let (unlink_plugin, unlink_id, unlink_this) =
                (plugin_id.to_owned(), link.id.clone(), this.clone());
            actions = actions.child(
                Button::new(SharedString::from(format!("plugin-unlink-{}", link.id)))
                    .label("Unlink")
                    .small()
                    .danger()
                    .on_click(move |window, cx| {
                        unlink_this
                            .update(cx, |this, cx| {
                                this.unlink(&unlink_plugin, &unlink_id, window, cx)
                            })
                            .ok();
                    }),
            );
        }
        row(cx)
            .child(
                stack()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme::TEXT_UI)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child(format!("{folder} and {}", link.remote.name)),
                    )
                    .child(field_hint(link_state_text(link), cx)),
            )
            .child(actions)
    }

    /// The form that links a folder: the workspace folder, a store folder found by browsing,
    /// and Link. Opened by its button.
    fn link_form(
        &self,
        plugin_id: &str,
        form: &LinkForm,
        this: &WeakEntity<Self>,
        cx: &App,
    ) -> Div {
        let p = cx.palette();
        let open_id = plugin_id.to_owned();
        if !form.open {
            let open_this = this.clone();
            return div().flex().child(
                Button::new(SharedString::from(format!("plugin-link-open-{plugin_id}")))
                    .label("Link a folder")
                    .on_click(move |window, cx| {
                        open_this
                            .update(cx, |this, cx| this.open_link(&open_id, window, cx))
                            .ok();
                    }),
            );
        }

        let place = if form.at.is_empty() {
            "The top of the store".to_owned()
        } else {
            form.at
                .iter()
                .map(|folder| folder.name.clone())
                .collect::<Vec<_>>()
                .join(" / ")
        };
        let mut browse = stack().child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(p.text_muted)
                        .child(place),
                )
                .when(!form.at.is_empty(), |line| {
                    let (up_id, up_this) = (plugin_id.to_owned(), this.clone());
                    line.child(
                        Button::new(SharedString::from(format!("plugin-browse-up-{plugin_id}")))
                            .label("Up")
                            .small()
                            .disabled(form.busy)
                            .on_click(move |window, cx| {
                                up_this
                                    .update(cx, |this, cx| this.up(&up_id, window, cx))
                                    .ok();
                            }),
                    )
                }),
        );
        if form.shown.is_empty() {
            browse = browse.child(field_hint(
                if form.busy {
                    "Reading the store…"
                } else {
                    "No folders here."
                },
                cx,
            ));
        } else {
            browse = browse.child(rows(cx).children(form.shown.iter().enumerate().map(
                |(index, folder)| {
                    let chosen = form.chosen.as_ref() == Some(folder);
                    let (enter_id, enter_this) = (plugin_id.to_owned(), this.clone());
                    let (choose_id, choose_this) = (plugin_id.to_owned(), this.clone());
                    let (enter_folder, choose_folder) = (folder.clone(), folder.clone());
                    row(cx)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(p.text)
                                .child(folder.name.clone()),
                        )
                        .when(chosen, |line| line.child(chip("Chosen", Tone::Accent, cx)))
                        .child(
                            Button::new(SharedString::from(format!(
                                "plugin-browse-open-{plugin_id}-{index}"
                            )))
                            .label("Open")
                            .small()
                            .disabled(form.busy)
                            .on_click(move |window, cx| {
                                enter_this
                                    .update(cx, |this, cx| {
                                        this.enter(&enter_id, enter_folder.clone(), window, cx)
                                    })
                                    .ok();
                            }),
                        )
                        .when(!folder.container, |line| {
                            line.child(
                                Button::new(SharedString::from(format!(
                                    "plugin-browse-choose-{plugin_id}-{index}"
                                )))
                                .label("Choose")
                                .small()
                                .disabled(chosen)
                                .on_click(move |_, cx| {
                                    choose_this
                                        .update(cx, |this, cx| {
                                            this.choose(&choose_id, choose_folder.clone(), cx)
                                        })
                                        .ok();
                                }),
                            )
                        })
                },
            )));
        }
        // A folder found by its link is not in the list on screen: it is named here.
        if let Some(folder) = form
            .chosen
            .as_ref()
            .filter(|chosen| !form.shown.contains(chosen))
        {
            browse = browse.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(chip("Chosen", Tone::Accent, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(p.text)
                            .child(folder.name.clone()),
                    ),
            );
        }
        let (find_id, find_this) = (plugin_id.to_owned(), this.clone());
        let find = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(TextField::new(&form.address)),
            )
            .child(
                Button::new(SharedString::from(format!("plugin-find-{plugin_id}")))
                    .label("Find folder")
                    .disabled(form.busy)
                    .on_click(move |window, cx| {
                        find_this
                            .update(cx, |this, cx| this.find(&find_id, window, cx))
                            .ok();
                    }),
            );

        let picker = self.folder_picker(plugin_id, this, cx);
        let (link_id, link_this) = (plugin_id.to_owned(), this.clone());
        let (close_id, close_this) = (plugin_id.to_owned(), this.clone());
        let mut column = stack()
            .child(field("Folder of this workspace", picker, cx))
            .child(field("Or a new folder", TextField::new(&form.typed), cx))
            .child(field_hint(
                "A folder that is not there yet is made. Typed names win over the picked one.",
                cx,
            ))
            .child(field("Link or id of the folder of the store", find, cx))
            .child(field_hint(
                "Paste the folder's link from the store, also one that was shared with you. Or choose it below.",
                cx,
            ))
            .child(field("Folder of the store", browse, cx));
        if let Some(error) = form.error.clone() {
            column = column.child(notice(error, Tone::Danger, None, cx));
        }
        column.child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .child(
                    Button::new(SharedString::from(format!("plugin-link-{plugin_id}")))
                        .label("Link")
                        .primary()
                        .busy(form.busy)
                        .disabled(form.chosen.is_none() || form.busy)
                        .on_click(move |window, cx| {
                            link_this
                                .update(cx, |this, cx| this.link(&link_id, window, cx))
                                .ok();
                        }),
                )
                .child(
                    Button::new(SharedString::from(format!(
                        "plugin-link-cancel-{plugin_id}"
                    )))
                    .label("Cancel")
                    .on_click(move |_, cx| {
                        close_this
                            .update(cx, |this, cx| this.close_link(&close_id, cx))
                            .ok();
                    }),
                ),
        )
    }

    /// The folders a plugin is handed, when it reads files without a connector.
    fn folders_block(&self, plugin: &WorkspacePlugin, this: &WeakEntity<Self>, cx: &App) -> Div {
        let p = cx.palette();
        let label = |folder: &str| {
            if folder.is_empty() {
                "All of the workspace".to_owned()
            } else {
                folder.to_owned()
            }
        };
        let mut block = stack().child(heading("Folders", p)).child(field_hint(
            "The folders of this workspace the plugin may read and write.",
            cx,
        ));
        if plugin.folders.is_empty() {
            block = block.child(field_hint("No folder is handed to it yet.", cx));
        }
        block = block.child(rows(cx).children(plugin.folders.iter().enumerate().map(
            |(index, folder)| {
                let mut line = row(cx).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(p.text)
                        .child(label(folder)),
                );
                if self.admin {
                    let (id, folders, remove_this) = (
                        plugin.id.clone(),
                        plugin
                            .folders
                            .iter()
                            .filter(|kept| *kept != folder)
                            .cloned()
                            .collect::<Vec<_>>(),
                        this.clone(),
                    );
                    line = line.child(
                        Button::new(SharedString::from(format!(
                            "plugin-folder-remove-{}-{index}",
                            plugin.id
                        )))
                        .label("Remove")
                        .small()
                        .on_click(move |window, cx| {
                            remove_this
                                .update(cx, |this, cx| {
                                    this.set_folders(&id, folders.clone(), window, cx)
                                })
                                .ok();
                        }),
                    );
                }
                line
            },
        )));
        if self.admin {
            let picker = self.folder_picker(&plugin.id, this, cx);
            let (id, add_this) = (plugin.id.clone(), this.clone());
            let folders = plugin.folders.clone();
            let picked = self.picks.get(&plugin.id).cloned().unwrap_or_default();
            block = block.child(field("Add a folder", picker, cx)).child(
                div().flex().child(
                    Button::new(SharedString::from(format!(
                        "plugin-folder-add-{}",
                        plugin.id
                    )))
                    .label("Add folder")
                    .disabled(folders.contains(&picked))
                    .on_click(move |window, cx| {
                        let mut folders = folders.clone();
                        if !folders.contains(&picked) {
                            folders.push(picked.clone());
                        }
                        add_this
                            .update(cx, |this, cx| this.set_folders(&id, folders, window, cx))
                            .ok();
                    }),
                ),
            );
        }
        block
    }

    /// One installed plugin: on or off, its problem, and what it has when it is on.
    fn plugin_card(&self, plugin: &WorkspacePlugin, this: &WeakEntity<Self>, cx: &App) -> Div {
        let p = cx.palette();
        let id = plugin.id.clone();
        let (toggle_id, toggle_this) = (id.clone(), this.clone());
        let mut column = stack().child(setting(
            plugin.name.clone(),
            format!("Version {}. {}", plugin.version, plugin.description),
            Switch::new(
                SharedString::from(format!("plugin-on-{id}")),
                plugin.enabled,
            )
            .disabled(!self.admin)
            .on_change(move |on, window, cx| {
                toggle_this
                    .update(cx, |this, cx| this.set_enabled(&toggle_id, on, window, cx))
                    .ok();
            }),
            cx,
        ));
        if let Some(problem) = &plugin.problem {
            column = column.child(notice(problem.clone(), Tone::Danger, None, cx));
        }
        if !plugin.enabled {
            return column;
        }
        if let Some(auth) = &plugin.auth {
            column = column.child(self.auth_block(&id, auth, this, cx));
        }
        if plugin.provides.connector {
            column = column.child(self.links_block(plugin, this, cx));
        }
        // A link hands its folder over; these are the ones its tools and views get besides.
        if plugin.permissions.files {
            column = column.child(self.folders_block(plugin, this, cx));
        }
        for view in plugin
            .views
            .iter()
            .filter(|view| view.place == ViewPlace::Settings)
        {
            if let Some(page) = self.views.get(&(id.clone(), view.id.clone())) {
                column = column.child(heading(&view.title, p)).child(page.clone());
            }
        }
        column
    }
}

/// What a link's state says in words: "In step, last synced WHEN", "Syncing, N to go", the
/// message of a failure, or that the server this workspace is linked to runs it.
pub fn link_state_text(link: &FolderLink) -> String {
    match link.state {
        LinkState::Idle => match link.last_sync {
            Some(at) if at != 0 => format!("In step, last synced {}", format_time(at)),
            _ => "In step".to_owned(),
        },
        // Before the two sides are compared nothing is known of what is left.
        LinkState::Syncing if link.pending == 0 => "Comparing the two sides".to_owned(),
        LinkState::Syncing => format!("Syncing, {} to go", link.pending),
        LinkState::Failed => link
            .message
            .clone()
            .unwrap_or_else(|| "Sync failed".to_owned()),
        LinkState::Elsewhere => "Synced by the server this workspace is linked to".to_owned(),
    }
}

impl Render for WorkspacePluginsSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prepare(window, cx);
        let this = cx.weak_entity();
        let mut column = stack();
        if !self.admin {
            column = column.child(field_hint(
                "Only an administrator can change the plugins of this workspace.",
                cx,
            ));
        }
        let plugins = &self.workspace.read(cx).plugins;
        if plugins.is_empty() {
            column = column.child(field_hint(
                "No plugin is installed on this Otake. An administrator installs one under Plugins.",
                cx,
            ));
        }
        for plugin in plugins {
            column = column.child(
                crate::views::home::card(cx.palette()).child(self.plugin_card(plugin, &this, cx)),
            );
        }
        column
    }
}

#[cfg(test)]
mod tests {
    use super::link_state_text;
    use crate::api::{FolderLink, LinkState, StoreFolder};

    fn link(
        state: LinkState,
        pending: u64,
        message: Option<&str>,
        last_sync: Option<i64>,
    ) -> FolderLink {
        FolderLink {
            id: "l1".into(),
            folder: "Notes".into(),
            remote: StoreFolder {
                id: "r1".into(),
                name: "Shared".into(),
                container: false,
            },
            state,
            pending,
            message: message.map(str::to_owned),
            last_sync,
        }
    }

    #[test]
    fn a_link_says_in_words_what_it_is_doing() {
        assert_eq!(
            link_state_text(&link(LinkState::Idle, 0, None, None)),
            "In step"
        );
        assert_eq!(
            link_state_text(&link(LinkState::Syncing, 3, None, None)),
            "Syncing, 3 to go"
        );
        assert_eq!(
            link_state_text(&link(
                LinkState::Failed,
                0,
                Some("The store is full."),
                None
            )),
            "The store is full."
        );
        assert_eq!(
            link_state_text(&link(LinkState::Elsewhere, 0, None, None)),
            "Synced by the server this workspace is linked to"
        );
    }
}
