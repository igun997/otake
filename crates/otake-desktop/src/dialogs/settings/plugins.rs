//! Settings: the plugin marketplace of this Otake, as `PluginInstallSection.svelte` does it.
//! Browse shows what the marketplaces list, with the marketplaces themselves and a repository
//! to install by name under it; Installed shows each plugin with its version, its updates and
//! its settings. Every change goes through the server, which is why only an administrator sees
//! this section.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, App, Context, Div, Entity, FontWeight, Image, SharedString, WeakEntity, Window,
};

use super::plugin_listing::{self, Listing};
use crate::api::{
    Api, ApiError, Call, Installed, InstalledSetting, Listed, Marketplace, Offer, PluginsAnswer,
};
use crate::plugins::{agree, picture, plugin_icon, Agreement};
use crate::theme::{self, ActivePalette as _};
use crate::ui::{
    ask_confirm, chip, field, field_hint, notice, row, rows, setting, show_toast, stack, Button,
    ConfirmPrompt, Segmented, Switch, TextField, ToastKind, Tone,
};
use crate::views::home::heading;
use crate::workspace::Workspace;

/// The two parts of the section.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Browse,
    Installed,
}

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
    tab: Tab,
    /// Whether a person chose the tab: what is loaded later does not move them off it.
    chose: bool,
    /// The words the listed plugins are searched for.
    query: Entity<InputState>,
    /// The marketplace to add, and the token of one that is not public.
    market_repository: Entity<InputState>,
    market_token: Entity<InputState>,
    /// A call that is on its way: its button waits.
    busy: Option<&'static str>,
    /// The icons of the listed plugins, by marketplace and path. `None` until one came in,
    /// and for one that is no picture.
    icons: HashMap<(String, String), Option<Arc<Image>>>,
}

impl PluginsSection {
    pub fn new(
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PluginsSection {
        let api = workspace.read(cx).api().clone();
        let repository = cx.new(|cx| InputState::new(window, cx).placeholder("owner/name"));
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search plugins"));
        let market_repository = cx.new(|cx| InputState::new(window, cx).placeholder("owner/name"));
        let market_token = cx.new(|cx| InputState::new(window, cx).masked(true));
        // The cards follow what is typed.
        cx.subscribe_in(
            &query,
            window,
            |_: &mut Self, _: &Entity<InputState>, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        )
        .detach();
        let section = PluginsSection {
            api,
            list: None,
            load_error: None,
            forms: HashMap::new(),
            repository,
            tab: Tab::Browse,
            chose: false,
            query,
            market_repository,
            market_token,
            busy: None,
            icons: HashMap::new(),
        };
        section.load(false, window, cx);
        section
    }

    /// Reads the installed plugins and the marketplaces again. `fresh` has the server read
    /// the marketplaces now.
    fn load(&self, fresh: bool, window: &mut Window, cx: &mut Context<Self>) {
        let call = self.api.plugins(fresh);
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                if fresh {
                    this.busy = None;
                }
                this.received(answer, window, cx)
            })
            .ok();
        })
        .detach();
    }

    /// Fetches the icons the marketplaces list that were not asked for yet.
    fn fetch_icons(&mut self, cx: &mut Context<Self>) {
        let Some(list) = &self.list else {
            return;
        };
        let wanted: Vec<(String, String)> = list
            .marketplaces
            .iter()
            .flat_map(|market| {
                market
                    .plugins
                    .iter()
                    .filter_map(|plugin| Some((market.id.clone(), plugin.icon.clone()?)))
            })
            .filter(|key| !self.icons.contains_key(key))
            .collect();
        for key in wanted {
            self.icons.insert(key.clone(), None);
            let call = self.api.marketplace_picture(&key.0, &key.1);
            cx.spawn(async move |this, cx| {
                let Ok(bytes) = call.await else {
                    return;
                };
                this.update(cx, |this, cx| {
                    this.icons.insert(key, picture(bytes));
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// The icon a marketplace lists for a plugin, once it came in.
    fn icon_of(&self, market: &str, plugin: &Listed) -> Option<Arc<Image>> {
        let path = plugin.icon.clone()?;
        self.icons.get(&(market.to_owned(), path))?.clone()
    }

    /// The listing of a repository, with the marketplace that lists it: the first one that
    /// does, which is Otake's own when it does.
    fn listing_of(&self, repository: &str) -> Option<(&Marketplace, &Listed)> {
        self.list.as_ref()?.marketplaces.iter().find_map(|market| {
            let plugin = market
                .plugins
                .iter()
                .find(|plugin| plugin.repository.eq_ignore_ascii_case(repository))?;
            Some((market, plugin))
        })
    }

    fn received(
        &mut self,
        answer: Result<PluginsAnswer, ApiError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match answer {
            Ok(list) => {
                let list = list.with_marketplaces();
                self.forms.retain(|id, _| {
                    list.installed
                        .iter()
                        .any(|plugin| &plugin.manifest.id == id)
                });
                // Someone with plugins comes here to look after them; someone without, to
                // find one.
                if self.list.is_none() && !self.chose && !list.installed.is_empty() {
                    self.tab = Tab::Installed;
                }
                self.list = Some(list);
                self.load_error = None;
                self.make_forms(window, cx);
                self.fetch_icons(cx);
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
                this.load(false, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Offers the newest release of `repository`, and installs it when the person agrees.
    /// `marketplace` is the one it was chosen from.
    fn install(
        &mut self,
        repository: String,
        marketplace: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let repository = repository.trim().to_owned();
        if repository.is_empty() || self.busy.is_some() {
            return;
        }
        self.busy = Some("offer");
        cx.notify();
        let call = self.api.plugin_offer(&repository, marketplace.as_deref());
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = None;
                cx.notify();
                match answer {
                    Ok(offer) => this.review(repository, offer, window, cx),
                    Err(e) => show_toast(window, cx, ToastKind::Error, e.message),
                }
            })
            .ok();
        })
        .detach();
    }

    /// The name of a marketplace that is not Otake's own.
    fn source_of(&self, marketplace: Option<&str>) -> Option<String> {
        let id = marketplace?;
        let market = self
            .list
            .as_ref()?
            .marketplaces
            .iter()
            .find(|market| market.id == id)?;
        (!market.official).then(|| market.name.clone())
    }

    /// Opens a listed plugin in full: its pictures, what it does and where it comes from.
    fn open_listing(
        &mut self,
        market: &Marketplace,
        plugin: &Listed,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let installed = self.is_installed(&plugin.repository);
        let weak = cx.weak_entity();
        let (repository, id) = (plugin.repository.clone(), market.id.clone());
        let install: plugin_listing::Install = Rc::new(move |window, cx| {
            weak.update(cx, |this, cx| {
                this.install(repository.clone(), Some(id.clone()), window, cx)
            })
            .ok();
        });
        plugin_listing::open(
            Listing {
                api: self.api.clone(),
                market: market.id.clone(),
                source: (!market.official).then(|| market.name.clone()),
                plugin: plugin.clone(),
                icon: self.icon_of(&market.id, plugin),
                installed,
                install,
            },
            window,
            cx,
        );
    }

    fn is_installed(&self, repository: &str) -> bool {
        self.list.as_ref().is_some_and(|list| {
            list.installed
                .iter()
                .any(|plugin| plugin.manifest.repository.eq_ignore_ascii_case(repository))
        })
    }

    /// Adds the marketplace typed in the form. The server reads its list first, with the
    /// token given, and says why when it cannot.
    fn add_marketplace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let repository = self.market_repository.read(cx).value().trim().to_owned();
        let token = self.market_token.read(cx).value().trim().to_owned();
        if repository.is_empty() || self.busy.is_some() {
            return;
        }
        self.busy = Some("market");
        cx.notify();
        let call = self
            .api
            .add_marketplace(&repository, Some(token.as_str()).filter(|t| !t.is_empty()));
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match answer {
                    Ok(added) => {
                        let plugins = match added.plugins.len() {
                            1 => "1 plugin".to_owned(),
                            n => format!("{n} plugins"),
                        };
                        show_toast(
                            window,
                            cx,
                            ToastKind::Ok,
                            format!("{} is added, with {plugins}.", added.name),
                        );
                        for input in [&this.market_repository, &this.market_token] {
                            input.update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        this.load(false, window, cx);
                    }
                    Err(e) => show_toast(window, cx, ToastKind::Error, e.message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn remove_marketplace(
        &mut self,
        id: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = ask_confirm(
            window,
            cx,
            ConfirmPrompt::new(
                format!("Remove {name}?"),
                "Its plugins are no longer offered here. The ones already installed stay installed.",
            )
            .ok("Remove")
            .danger(),
        );
        let api = self.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let outcome = api.remove_marketplace(&id).await;
            this.update_in(cx, |this, window, cx| match outcome {
                Ok(()) => this.load(false, window, cx),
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
            source: self.source_of(offer.marketplace.as_deref()),
            notes: offer.notes,
            verb: "Install",
        };
        let (api, weak) = (self.api.clone(), cx.weak_entity());
        let (approval, marketplace) = (offer.approval, offer.marketplace);
        agree(
            agreement,
            move |window, cx| {
                let call = api.install_plugin(&repository, &approval, marketplace.as_deref());
                weak.update(cx, |this, cx| {
                    this.tab = Tab::Installed;
                    this.act(
                        call,
                        Some("Plugin installed. Switch it on in a workspace under Plugins."),
                        window,
                        cx,
                    )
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
            source: self.source_of(plugin.record.marketplace.as_deref()),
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
                        this.load(false, window, cx);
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
        let icon = self
            .listing_of(&plugin.manifest.repository)
            .and_then(|(market, listed)| self.icon_of(&market.id, listed));
        let source = self.source_of(record.marketplace.as_deref());
        let mut column = stack()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(plugin_icon(icon.as_ref(), 40., cx))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(theme::TEXT_UI)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(plugin.manifest.name.clone()),
                            )
                            .child(chip(record.current.clone(), Tone::Neutral, cx))
                            .child(match (record.listed, source) {
                                (true, _) => chip("Reviewed", Tone::Ok, cx),
                                (false, Some(source)) => {
                                    chip(format!("From {source}"), Tone::Neutral, cx)
                                }
                                (false, None) => chip("Not reviewed", Tone::Warn, cx),
                            }),
                    ),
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

    /// A listed plugin as a card: its icon, who made it, one line on what it does, and the
    /// buttons that open it in full and install it.
    fn listing_card(
        &self,
        market: &Marketplace,
        plugin: &Listed,
        this: &WeakEntity<Self>,
        cx: &App,
    ) -> Div {
        let p = cx.palette();
        let by = if plugin.author.is_empty() {
            plugin.repository.clone()
        } else {
            format!("By {}", plugin.author)
        };
        let mut meta = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .flex_1()
            .min_w_0();
        if !market.official {
            meta = meta.child(chip(market.name.clone(), Tone::Neutral, cx));
        }
        if let Some(version) = &plugin.version {
            meta = meta.child(field_hint(format!("Version {version}"), cx));
        }

        let (details_this, details_market, details_plugin) =
            (this.clone(), market.clone(), plugin.clone());
        let mut foot = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .mt_auto()
            .child(meta)
            .child(
                Button::new(SharedString::from(format!(
                    "plugin-details-{}",
                    plugin.repository
                )))
                .label("Details")
                .ghost()
                .small()
                .on_click(move |window, cx| {
                    details_this
                        .update(cx, |this, cx| {
                            this.open_listing(&details_market, &details_plugin, window, cx)
                        })
                        .ok();
                }),
            );
        if self.is_installed(&plugin.repository) {
            foot = foot.child(chip("Installed", Tone::Ok, cx));
        } else {
            let (this, repository, id) =
                (this.clone(), plugin.repository.clone(), market.id.clone());
            foot = foot.child(
                Button::new(SharedString::from(format!(
                    "plugin-install-{}",
                    plugin.repository
                )))
                .label("Install")
                .small()
                .disabled(self.busy.is_some())
                .on_click(move |window, cx| {
                    this.update(cx, |this, cx| {
                        this.install(repository.clone(), Some(id.clone()), window, cx)
                    })
                    .ok();
                }),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .w(px(300.))
            .min_h(px(168.))
            .p(px(14.))
            .rounded(theme::RADIUS_LG)
            .border_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(plugin_icon(
                        self.icon_of(&market.id, plugin).as_ref(),
                        48.,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(theme::TEXT_UI)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text)
                                    .child(plugin.name.clone()),
                            )
                            .child(field_hint(by, cx)),
                    ),
            )
            .child(
                div()
                    .text_size(theme::TEXT_SMALL)
                    .line_height(px(19.))
                    .text_color(p.text_muted)
                    .line_clamp(3)
                    .child(plugin.description.clone()),
            )
            .child(foot)
    }

    /// One marketplace of this Otake, with Remove for the ones an admin added.
    fn marketplace_row(&self, market: &Marketplace, this: &WeakEntity<Self>, cx: &App) -> Div {
        let p = cx.palette();
        let plugins = match market.plugins.len() {
            1 => "1 plugin".to_owned(),
            n => format!("{n} plugins"),
        };
        let mut text = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child(market.name.clone()),
                    )
                    .child(match (market.official, market.private) {
                        (true, _) => chip("Otake's own", Tone::Ok, cx),
                        (false, true) => chip("Private", Tone::Neutral, cx),
                        (false, false) => chip("Public", Tone::Neutral, cx),
                    }),
            )
            .child(field_hint(
                if market.repository.is_empty() {
                    plugins
                } else {
                    format!("{} · {plugins}", market.repository)
                },
                cx,
            ));
        if let Some(error) = &market.error {
            text = text.child(
                div()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(p.warn)
                    .child(format!("It could not be read just now: {error}")),
            );
        }
        let mut line = row(cx).child(text);
        if !market.official {
            let (this, id, name) = (this.clone(), market.id.clone(), market.name.clone());
            line = line.child(
                Button::new(SharedString::from(format!("market-remove-{}", market.id)))
                    .label("Remove")
                    .small()
                    .on_click(move |window, cx| {
                        this.update(cx, |this, cx| {
                            this.remove_marketplace(id.clone(), name.clone(), window, cx)
                        })
                        .ok();
                    }),
            );
        }
        line
    }

    /// Browse: search, the listed plugins, the marketplaces, and a repository to install by
    /// name.
    fn browse(&self, list: &PluginsAnswer, this: &WeakEntity<Self>, cx: &App) -> Div {
        let p = cx.palette();
        let refresh_this = this.clone();
        let mut column = stack().child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(220.))
                        .child(TextField::new(&self.query)),
                )
                .child(
                    Button::new("plugins-refresh")
                        .label("Check for new plugins")
                        .busy(self.busy == Some("refresh"))
                        .disabled(self.busy.is_some())
                        .on_click(move |window, cx| {
                            refresh_this
                                .update(cx, |this, cx| {
                                    this.busy = Some("refresh");
                                    cx.notify();
                                    this.load(true, window, cx);
                                })
                                .ok();
                        }),
                ),
        );
        for market in &list.marketplaces {
            if let Some(error) = &market.error {
                column = column.child(notice(
                    format!(
                        "{} could not be read just now, so its list may be out of date. {error}",
                        market.name
                    ),
                    Tone::Warn,
                    None,
                    cx,
                ));
            }
        }

        // Every listed plugin once: the marketplace that comes first names it.
        let query = self.query.read(cx).value().to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut seen: Vec<String> = Vec::new();
        let mut cards = div().flex().flex_wrap().gap(px(12.));
        let (mut listed, mut found) = (0, 0);
        for market in &list.marketplaces {
            for plugin in &market.plugins {
                let key = plugin.repository.to_lowercase();
                if seen.contains(&key) {
                    continue;
                }
                seen.push(key);
                listed += 1;
                let text = format!(
                    "{} {} {} {}",
                    plugin.name,
                    plugin.description,
                    plugin.author,
                    plugin.categories.join(" ")
                )
                .to_lowercase();
                if !words.iter().all(|word| text.contains(word)) {
                    continue;
                }
                found += 1;
                cards = cards.child(self.listing_card(market, plugin, this, cx));
            }
        }
        column = match (listed, found) {
            (0, _) => column.child(field_hint("No plugins are listed yet.", cx)),
            (_, 0) => column.child(field_hint(
                format!("No plugin matches \"{}\".", query.trim()),
                cx,
            )),
            _ => column.child(cards),
        };

        let add_this = this.clone();
        column = column
            .child(
                div()
                    .mt(px(8.))
                    .pt(px(16.))
                    .border_t_1()
                    .border_color(p.border)
                    .child(heading("Marketplaces", p)),
            )
            .child(field_hint(
                "A marketplace is a list of plugins. Otake's own lists the plugins that were reviewed. You can add the list of your company as well, also a private one.",
                cx,
            ))
            .child(
                rows(cx).children(
                    list.marketplaces
                        .iter()
                        .map(|market| self.marketplace_row(market, this, cx)),
                ),
            )
            .child(field(
                "Add a marketplace: its repository on GitHub",
                TextField::new(&self.market_repository),
                cx,
            ))
            .child(field(
                "Access token, only for a private marketplace",
                TextField::new(&self.market_token),
                cx,
            ))
            .child(field_hint(
                "A GitHub token that can read the marketplace and the plugins it lists. It stays on the server and is not shown again.",
                cx,
            ))
            .child(
                div().flex().child(
                    Button::new("market-add")
                        .label("Add marketplace")
                        .busy(self.busy == Some("market"))
                        .disabled(self.busy.is_some())
                        .on_click(move |window, cx| {
                            add_this
                                .update(cx, |this, cx| this.add_marketplace(window, cx))
                                .ok();
                        }),
                ),
            );

        let install_this = this.clone();
        column
            .child(
                div()
                    .mt(px(8.))
                    .pt(px(16.))
                    .border_t_1()
                    .border_color(p.border)
                    .child(heading("Install a plugin that is not listed", p)),
            )
            .child(field_hint(
                "Nobody reviewed a plugin that no marketplace lists. You are shown what it asks for before it is installed.",
                cx,
            ))
            .child(field(
                "Its public repository on GitHub",
                TextField::new(&self.repository),
                cx,
            ))
            .child(
                div().flex().child(
                    Button::new("plugin-install-repository")
                        .label("Look up")
                        .disabled(self.busy.is_some())
                        .on_click(move |window, cx| {
                            install_this
                                .update(cx, |this, cx| {
                                    let repository = this.repository.read(cx).value().to_string();
                                    this.install(repository, None, window, cx)
                                })
                                .ok();
                        }),
                ),
            )
    }
}

impl Render for PluginsSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let installed = self.list.as_ref().map_or(0, |list| list.installed.len());
        let tab_this = this.clone();
        let mut column = stack()
            .child(field_hint(
                "Plugins add connections and tools to Otake, such as keeping a folder in step with a cloud drive. A plugin is installed here once, and then switched on in each workspace under Plugins.",
                cx,
            ))
            .child(
                div().flex().child(
                    Segmented::new(
                        "plugin-tab",
                        vec![
                            "Browse".into(),
                            match installed {
                                0 => "Installed".into(),
                                n => format!("Installed ({n})").into(),
                            },
                        ],
                        usize::from(self.tab == Tab::Installed),
                    )
                    .on_change(move |index, _, cx| {
                        tab_this
                            .update(cx, |this, cx| {
                                this.chose = true;
                                this.tab = if index == 0 {
                                    Tab::Browse
                                } else {
                                    Tab::Installed
                                };
                                cx.notify();
                            })
                            .ok();
                    }),
                ),
            );
        if let Some(error) = self.load_error.clone() {
            column = column.child(notice(error, Tone::Danger, None, cx));
        }
        let Some(list) = &self.list else {
            return column;
        };

        if self.tab == Tab::Browse {
            return column.child(self.browse(list, &this, cx));
        }
        if list.installed.is_empty() {
            let browse_this = this.clone();
            column = column
                .child(field_hint("No plugins are installed yet.", cx))
                .child(
                    div().flex().child(
                        Button::new("plugins-browse")
                            .label("Browse plugins")
                            .on_click(move |_, cx| {
                                browse_this
                                    .update(cx, |this, cx| {
                                        this.chose = true;
                                        this.tab = Tab::Browse;
                                        cx.notify();
                                    })
                                    .ok();
                            }),
                    ),
                );
        }
        for plugin in &list.installed {
            column = column.child(
                crate::views::home::card(cx.palette()).child(self.plugin_card(plugin, &this, cx)),
            );
        }
        column
    }
}
