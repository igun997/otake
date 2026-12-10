//! Settings: the plugins installed on this Otake, as the installation part of
//! `SettingsDialog.svelte` does it. Each plugin with its version, its updates and its settings;
//! the reviewed plugins that are not installed yet, and a repository to install by name. Every
//! change goes through the server, which is why only an administrator sees this section.

use std::collections::{BTreeMap, HashMap};

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, Context, Div, Entity, FontWeight, SharedString, WeakEntity, Window};

use crate::api::{Api, ApiError, Call, Installed, InstalledSetting, Listed, Offer, PluginsAnswer};
use crate::plugins::{agree, Agreement};
use crate::theme::{self, ActivePalette as _};
use crate::ui::{
    ask_confirm, chip, field, field_hint, notice, row, rows, setting, show_toast, stack, Button,
    ConfirmPrompt, Switch, TextField, ToastKind, Tone,
};
use crate::views::home::heading;
use crate::workspace::Workspace;

/// One setting of an installed plugin, with the input it is typed in.
struct SettingField {
    setting: InstalledSetting,
    input: Entity<InputState>,
}

/// The body of the section, without its title: the settings dialog lays it out among the others.
pub struct PluginsSection {
    api: Api,
    /// `None` until the list came in.
    list: Option<PluginsAnswer>,
    load_error: Option<SharedString>,
    /// The forms of the installed plugins, by id. A form is made once, so what is typed in it
    /// stays until it is saved.
    forms: HashMap<String, Vec<SettingField>>,
    repository: Entity<InputState>,
}

impl PluginsSection {
    pub fn new(
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PluginsSection {
        let api = workspace.read(cx).api().clone();
        let repository = cx.new(|cx| InputState::new(window, cx).placeholder("owner/name"));
        let section = PluginsSection {
            api,
            list: None,
            load_error: None,
            forms: HashMap::new(),
            repository,
        };
        section.load(window, cx);
        section
    }

    /// Reads the installed and the reviewed plugins again.
    fn load(&self, window: &mut Window, cx: &mut Context<Self>) {
        let call = self.api.plugins();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| this.received(answer, window, cx))
                .ok();
        })
        .detach();
    }

    fn received(
        &mut self,
        answer: Result<PluginsAnswer, ApiError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match answer {
            Ok(list) => {
                self.forms.retain(|id, _| {
                    list.installed
                        .iter()
                        .any(|plugin| &plugin.manifest.id == id)
                });
                self.list = Some(list);
                self.load_error = None;
                self.make_forms(window, cx);
            }
            Err(e) => self.load_error = Some(e.message.into()),
        }
        cx.notify();
    }

    /// Makes the form of each installed plugin that has none yet, with the values it has now.
    fn make_forms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = &self.list else {
            return;
        };
        for plugin in &list.installed {
            if self.forms.contains_key(&plugin.manifest.id) {
                continue;
            }
            let fields = plugin
                .settings
                .iter()
                .map(|setting| {
                    // A secret is never answered, so its field starts empty.
                    let text = if setting.secret {
                        String::new()
                    } else {
                        setting.value.clone().unwrap_or_default()
                    };
                    let masked = setting.secret;
                    let input = cx.new(|cx| {
                        InputState::new(window, cx)
                            .default_value(text)
                            .masked(masked)
                    });
                    SettingField {
                        setting: setting.clone(),
                        input,
                    }
                })
                .collect();
            self.forms.insert(plugin.manifest.id.clone(), fields);
        }
    }

    fn installed(&self, id: &str) -> Option<&Installed> {
        self.list
            .as_ref()?
            .installed
            .iter()
            .find(|plugin| plugin.manifest.id == id)
    }

    /// Runs a call of the server, says `done` in a toast when it worked, and reads the list again.
    fn act<T: 'static>(
        &mut self,
        call: Call<T>,
        done: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                match (answer, done) {
                    (Ok(_), Some(done)) => show_toast(window, cx, ToastKind::Ok, done),
                    (Ok(_), None) => {}
                    (Err(e), _) => show_toast(window, cx, ToastKind::Error, e.message),
                }
                this.load(window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Offers the newest release of `repository`, and installs it when the person agrees.
    fn install(&mut self, repository: String, window: &mut Window, cx: &mut Context<Self>) {
        let repository = repository.trim().to_owned();
        if repository.is_empty() {
            return;
        }
        let call = self.api.plugin_offer(&repository);
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| match answer {
                Ok(offer) => this.review(repository, offer, window, cx),
                Err(e) => show_toast(window, cx, ToastKind::Error, e.message),
            })
            .ok();
        })
        .detach();
    }

    /// Asks the person to agree to what the offer asks; a yes installs exactly what was shown.
    fn review(
        &mut self,
        repository: String,
        offer: Offer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let agreement = Agreement {
            name: offer.manifest.name,
            version: offer.manifest.version,
            description: offer.manifest.description,
            approval: offer.approval.clone(),
            listed: offer.listed,
            notes: offer.notes,
            verb: "Install",
        };
        let (api, weak) = (self.api.clone(), cx.weak_entity());
        let approval = offer.approval;
        agree(
            agreement,
            move |window, cx| {
                let call = api.install_plugin(&repository, &approval);
                weak.update(cx, |this, cx| {
                    this.act(call, Some("Plugin installed."), window, cx)
                })
                .ok();
            },
            window,
            cx,
        );
    }

    /// Installs the newer release a plugin offers. One that asks for more needs a yes first.
    fn update_plugin(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plugin) = self.installed(id) else {
            return;
        };
        let Some(available) = plugin.record.available.clone() else {
            return;
        };
        if !available.asks_more {
            let call = self.api.install_plugin_update(id, None);
            self.act(call, Some("Plugin updated."), window, cx);
            return;
        }
        let agreement = Agreement {
            name: plugin.manifest.name.clone(),
            version: available.version,
            description: plugin.manifest.description.clone(),
            approval: available.approval.clone(),
            listed: plugin.record.listed,
            notes: available.notes,
            verb: "Update",
        };
        let (api, weak) = (self.api.clone(), cx.weak_entity());
        let (id, approval) = (id.to_owned(), available.approval);
        agree(
            agreement,
            move |window, cx| {
                let call = api.install_plugin_update(&id, Some(&approval));
                weak.update(cx, |this, cx| {
                    this.act(call, Some("Plugin updated."), window, cx)
                })
                .ok();
            },
            window,
            cx,
        );
    }

    /// Saves the settings the person typed. A secret that is left empty is kept; a text
    /// setting that was changed to nothing is cleared.
    fn save_settings(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fields) = self.forms.get(id) else {
            return;
        };
        let mut changes = BTreeMap::new();
        for field in fields {
            let text = field.input.read(cx).value().to_string();
            let key = field.setting.key.clone();
            if field.setting.secret {
                if !text.is_empty() {
                    changes.insert(key, Some(text));
                }
            } else if text != field.setting.value.clone().unwrap_or_default() {
                changes.insert(key, Some(text));
            }
        }
        if changes.is_empty() {
            return;
        }
        self.forms.remove(id);
        let call = self.api.save_plugin(id, None, Some(&changes));
        self.act(call, Some("Settings saved."), window, cx);
    }

    /// Clears a secret setting, as the Clear button of it does.
    fn clear_secret(&mut self, id: &str, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.forms.remove(id);
        let changes = BTreeMap::from([(key.to_owned(), None)]);
        let call = self.api.save_plugin(id, None, Some(&changes));
        self.act(call, Some("Secret cleared."), window, cx);
    }

    fn set_automatic(&mut self, id: &str, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let call = self.api.save_plugin(id, Some(on), None);
        self.act(call, None, window, cx);
    }

    fn check(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let call = self.api.check_plugin(id);
        self.act(call, Some("Checked for updates."), window, cx);
    }

    fn back(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let call = self.api.back_plugin(id);
        self.act(call, Some("Went back to the version before."), window, cx);
    }

    fn remove(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let answer = ask_confirm(
            window,
            cx,
            ConfirmPrompt::new(
                "Remove plugin?",
                "Every version of it and its settings are removed. What workspaces kept about it stays in their folders.",
            )
            .ok("Remove")
            .danger(),
        );
        let api = self.api.clone();
        let id = id.to_owned();
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let outcome = api.remove_plugin(&id).await;
            this.update_in(cx, |this, window, cx| {
                this.forms.remove(&id);
                match outcome {
                    Ok(()) => {
                        show_toast(window, cx, ToastKind::Ok, "Plugin removed.");
                        this.load(window, cx);
                    }
                    Err(e) => show_toast(window, cx, ToastKind::Error, e.message),
                }
            })
            .ok();
        })
        .detach();
    }

    /// The card of an installed plugin: what it is, its updates, its settings and its actions.
    fn plugin_card(&self, plugin: &Installed, this: &WeakEntity<Self>, cx: &App) -> Div {
        let p = cx.palette();
        let id = plugin.manifest.id.clone();
        let record = &plugin.record;
        let mut column = stack()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(theme::TEXT_UI)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(plugin.manifest.name.clone()),
                    )
                    .child(chip(record.current.clone(), Tone::Neutral, cx))
                    .child(if record.listed {
                        chip("Reviewed", Tone::Accent, cx)
                    } else {
                        chip("Not reviewed", Tone::Warn, cx)
                    }),
            )
            .child(field_hint(plugin.manifest.description.clone(), cx))
            .child(
                div()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(12.))
                    .text_color(p.text_muted)
                    .child(plugin.manifest.repository.clone()),
            );

        if let Some(note) = &record.note {
            column = column.child(notice(note.clone(), Tone::Warn, None, cx));
        }

        if let Some(available) = &record.available {
            let (plugin_id, this) = (id.clone(), this.clone());
            column = column.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(p.text)
                            .child(format!("Version {} is available", available.version)),
                    )
                    .child(
                        Button::new(SharedString::from(format!("plugin-update-{id}")))
                            .label("Update")
                            .primary()
                            .on_click(move |window, cx| {
                                this.update(cx, |this, cx| {
                                    this.update_plugin(&plugin_id, window, cx)
                                })
                                .ok();
                            }),
                    ),
            );
        }

        let mut actions = div().flex().flex_wrap().gap(px(8.)).mt(px(4.));
        if let Some(previous) = &record.previous {
            let (plugin_id, this) = (id.clone(), this.clone());
            actions = actions.child(
                Button::new(SharedString::from(format!("plugin-back-{id}")))
                    .label(format!("Go back to version {previous}"))
                    .ghost()
                    .on_click(move |window, cx| {
                        this.update(cx, |this, cx| this.back(&plugin_id, window, cx))
                            .ok();
                    }),
            );
        }

        let (automatic_id, this_automatic) = (id.clone(), this.clone());
        column = column.child(setting(
            "Update by itself",
            "Otake looks for a newer release once a day, and installs one by itself when it asks for nothing new.",
            Switch::new(
                SharedString::from(format!("plugin-automatic-{id}")),
                record.automatic,
            )
            .on_change(move |on, window, cx| {
                this_automatic
                    .update(cx, |this, cx| {
                        this.set_automatic(&automatic_id, on, window, cx)
                    })
                    .ok();
            }),
            cx,
        ));

        if let Some(fields) = self.forms.get(&id) {
            for (index, field) in fields.iter().enumerate() {
                column = column.child(self.setting_field(&id, index, field, this, cx));
            }
            if !fields.is_empty() {
                let (plugin_id, this_save) = (id.clone(), this.clone());
                actions = actions.child(
                    Button::new(SharedString::from(format!("plugin-save-{id}")))
                        .label("Save settings")
                        .primary()
                        .on_click(move |window, cx| {
                            this_save
                                .update(cx, |this, cx| this.save_settings(&plugin_id, window, cx))
                                .ok();
                        }),
                );
            }
        }

        let (check_id, this_check) = (id.clone(), this.clone());
        let (remove_id, this_remove) = (id.clone(), this.clone());
        column.child(
            actions
                .child(
                    Button::new(SharedString::from(format!("plugin-check-{id}")))
                        .label("Check for updates")
                        .on_click(move |window, cx| {
                            this_check
                                .update(cx, |this, cx| this.check(&check_id, window, cx))
                                .ok();
                        }),
                )
                .child(
                    Button::new(SharedString::from(format!("plugin-remove-{id}")))
                        .label("Remove")
                        .danger()
                        .on_click(move |window, cx| {
                            this_remove
                                .update(cx, |this, cx| this.remove(&remove_id, window, cx))
                                .ok();
                        }),
                ),
        )
    }

    /// One setting: a text field, or for a secret a field that says whether one is set and
    /// clears it.
    fn setting_field(
        &self,
        plugin_id: &str,
        index: usize,
        field_of: &SettingField,
        this: &WeakEntity<Self>,
        cx: &App,
    ) -> Div {
        let setting = &field_of.setting;
        let hint = setting.hint.clone().unwrap_or_default();
        if !setting.secret {
            return stack()
                .child(field(
                    setting.label.clone(),
                    TextField::new(&field_of.input),
                    cx,
                ))
                .child(field_hint(hint, cx));
        }
        let mut control = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(TextField::new(&field_of.input).height(px(32.)))
            .child(chip(
                if setting.set { "Set" } else { "Not set" },
                Tone::Neutral,
                cx,
            ));
        if setting.set {
            let (plugin_id, key, this) = (plugin_id.to_owned(), setting.key.clone(), this.clone());
            control = control.child(
                Button::new(SharedString::from(format!(
                    "plugin-clear-{plugin_id}-{index}"
                )))
                .label("Clear")
                .small()
                .on_click(move |window, cx| {
                    this.update(cx, |this, cx| {
                        this.clear_secret(&plugin_id, &key, window, cx)
                    })
                    .ok();
                }),
            );
        }
        stack()
            .child(field(setting.label.clone(), control, cx))
            .child(field_hint(hint, cx))
    }

    /// A reviewed plugin that is not installed yet, with its Install button.
    fn listed_row(&self, plugin: &Listed, this: &WeakEntity<Self>, cx: &App) -> Div {
        let p = cx.palette();
        let repository = plugin.repository.clone();
        let this = this.clone();
        row(cx)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child(plugin.name.clone()),
                    )
                    .child(field_hint(plugin.description.clone(), cx)),
            )
            .child(
                Button::new(SharedString::from(format!(
                    "plugin-install-{}",
                    plugin.repository
                )))
                .label("Install")
                .on_click(move |window, cx| {
                    this.update(cx, |this, cx| this.install(repository.clone(), window, cx))
                        .ok();
                }),
            )
    }
}

impl Render for PluginsSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let mut column = stack().child(field_hint(
            "A plugin is installed once for this Otake, then switched on in each workspace.",
            cx,
        ));
        if let Some(error) = self.load_error.clone() {
            column = column.child(notice(error, Tone::Danger, None, cx));
        }
        let Some(list) = &self.list else {
            return column;
        };

        if list.installed.is_empty() {
            column = column.child(field_hint("No plugin is installed yet.", cx));
        }
        for plugin in &list.installed {
            column = column.child(
                crate::views::home::card(cx.palette()).child(self.plugin_card(plugin, &this, cx)),
            );
        }

        let available: Vec<&Listed> = list
            .listed
            .iter()
            .filter(|listed| {
                !list
                    .installed
                    .iter()
                    .any(|plugin| plugin.manifest.repository == listed.repository)
            })
            .collect();
        if !available.is_empty() {
            column = column.child(heading("Reviewed plugins", cx.palette()));
            column = column.child(
                rows(cx).children(
                    available
                        .into_iter()
                        .map(|plugin| self.listed_row(plugin, &this, cx)),
                ),
            );
        }

        let install_this = this.clone();
        column.child(heading("Another public repository", cx.palette())).child(field_hint(
            "Its owner and name, as on GitHub. Nobody reviewed a plugin that is not on the list above.",
            cx,
        ))
        .child(field(
            "Repository",
            TextField::new(&self.repository),
            cx,
        ))
        .child(
            div().flex().child(
                Button::new("plugin-install-repository")
                    .label("Install")
                    .primary()
                    .on_click(move |window, cx| {
                        install_this
                            .update(cx, |this, cx| {
                                let repository = this.repository.read(cx).value().to_string();
                                this.install(repository, window, cx)
                            })
                            .ok();
                    }),
            ),
        )
    }
}
