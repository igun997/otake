//! Vault: the passwords and keys the agent of the workspace signs in with. A value is written
//! here and never shown again, to a person or to the agent: Otake types it into the sites it
//! is for. From `VaultSection.svelte` and `SecretDialog.svelte`.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, Context, Div, Entity, FontWeight, WeakEntity, Window};
use serde_json::{json, Map, Value};

use super::agent::sites_of;
use crate::api::{Api, Secret};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::times::{now_ms, relative_time};
use crate::ui::{
    ask_confirm, chip, field, field_hint, notice, row, rows, show_toast, stack, Button,
    ConfirmPrompt, Segmented, TextField, ToastKind, Tone,
};
use crate::workspace::Workspace;

/// The form of a secret: a new one, or one being changed.
struct Form {
    /// The secret being changed, with the fields it holds.
    id: Option<String>,
    had: Vec<String>,
    name: Entity<InputState>,
    /// 0: a user name and a password; 1: a key or token.
    shape: usize,
    username: Entity<InputState>,
    password: Entity<InputState>,
    value: Entity<InputState>,
    sites: Entity<InputState>,
    /// 0: ask first; 1: use it without asking.
    agents: usize,
    note: Entity<InputState>,
    error: Option<String>,
    saving: bool,
}

pub struct VaultSection {
    api: Api,
    workspace: String,
    /// `None` until the secrets come in.
    secrets: Option<Vec<Secret>>,
    load_error: String,
    form: Option<Form>,
}

/// What a secret holds, in words.
fn holds(secret: &Secret) -> &'static str {
    let has = |field: &str| secret.fields.iter().any(|known| known == field);
    match (has("username"), has("password"), has("value")) {
        (true, true, _) => "User name and password",
        (false, true, _) => "Password",
        (_, false, true) => "Key",
        (true, false, false) => "User name",
        (false, false, false) => "Empty",
    }
}

impl VaultSection {
    pub fn new(
        workspace: Entity<Workspace>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> VaultSection {
        let (api, id) = {
            let workspace = workspace.read(cx);
            (workspace.api().clone(), workspace.id().to_owned())
        };
        let section = VaultSection {
            api,
            workspace: id,
            secrets: None,
            load_error: String::new(),
            form: None,
        };
        section.load(cx);
        section
    }

    fn load(&self, cx: &mut Context<Self>) {
        let call = self.api.vault(&self.workspace);
        cx.spawn(
            async move |this: WeakEntity<Self>, cx: &mut gpui_kit::AsyncApp| {
                let answer = call.await;
                this.update(cx, |this, cx| {
                    match answer {
                        Ok(secrets) => {
                            this.secrets = Some(secrets);
                            this.load_error.clear();
                        }
                        Err(e) => this.load_error = e.message,
                    }
                    cx.notify();
                })
                .ok();
            },
        )
        .detach();
    }

    /// Opens the form: empty for a new secret, or with what can be shown of the one being
    /// changed. Its values are never shown: a field left empty keeps what it holds.
    fn edit(&mut self, secret: Option<&Secret>, window: &mut Window, cx: &mut Context<Self>) {
        let had: Vec<String> = secret
            .map(|secret| secret.fields.clone())
            .unwrap_or_default();
        let kept = |field: &str| {
            if had.iter().any(|known| known == field) {
                "Saved. Leave empty to keep it."
            } else {
                ""
            }
        };
        let mut input = |value: String, placeholder: &'static str, masked: bool| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value)
                    .placeholder(placeholder)
                    .masked(masked)
            })
        };
        let text = |pick: fn(&Secret) -> String| secret.map(pick).unwrap_or_default();
        let key_only = had.iter().any(|known| known == "value")
            && !had.iter().any(|known| known == "password");
        self.form = Some(Form {
            id: secret.map(|secret| secret.id.clone()),
            name: input(text(|secret| secret.name.clone()), "Sales dashboard", false),
            shape: usize::from(key_only),
            username: input(String::new(), kept("username"), false),
            password: input(String::new(), kept("password"), true),
            value: input(String::new(), kept("value"), true),
            sites: input(
                text(|secret| secret.sites.join(", ")),
                "app.example.com",
                false,
            ),
            agents: usize::from(secret.is_some_and(|secret| secret.agents == "free")),
            note: input(
                text(|secret| secret.note.clone()),
                "Whose account it is, when it expires",
                false,
            ),
            error: None,
            saving: false,
            had,
        });
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut() else {
            return;
        };
        if form.saving {
            return;
        }
        let read = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let had = |field: &str| form.had.iter().any(|known| known == field);
        let name = read(&form.name).trim().to_owned();
        let sites = sites_of(&read(&form.sites));
        // Only what was typed is sent; the fields of the other shape are emptied.
        let mut fields = Map::new();
        let typed: [(&str, String); 3] = [
            ("username", read(&form.username)),
            ("password", read(&form.password)),
            ("value", read(&form.value)),
        ];
        for (field, text) in typed {
            let of_shape = (field == "value") == (form.shape == 1);
            if of_shape && !text.is_empty() {
                fields.insert(field.to_owned(), Value::String(text));
            } else if !of_shape && had(field) {
                fields.insert(field.to_owned(), Value::String(String::new()));
            }
        }
        let missing = if name.is_empty() {
            Some("Give the secret a name.")
        } else if sites.is_empty() {
            Some("Name at least one site it is for.")
        } else if form.shape == 0 && !had("password") && !fields.contains_key("password") {
            Some("Write the password.")
        } else if form.shape == 1 && !had("value") && !fields.contains_key("value") {
            Some("Write the key or token.")
        } else {
            None
        };
        if let Some(why) = missing {
            form.error = Some(why.to_owned());
            cx.notify();
            return;
        }
        let draft = json!({
            "name": name,
            "note": read(&form.note).trim(),
            "sites": sites,
            "agents": if form.agents == 1 { "free" } else { "ask" },
            "fields": fields,
        });
        form.error = None;
        form.saving = true;
        let call = self
            .api
            .save_secret(&self.workspace, form.id.as_deref(), draft);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, _, cx| {
                match answer {
                    Ok(_) => {
                        this.form = None;
                        this.load(cx);
                    }
                    Err(e) => {
                        if let Some(form) = this.form.as_mut() {
                            form.saving = false;
                            form.error = Some(e.message);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn remove(&mut self, secret: &Secret, window: &mut Window, cx: &mut Context<Self>) {
        let answer = ask_confirm(
            window,
            cx,
            ConfirmPrompt::new(
                format!("Remove {}?", secret.name),
                "The agent can no longer sign in with it. Schedules that use it stop and wait for you.",
            )
            .ok("Remove")
            .danger(),
        );
        let (api, workspace, id) = (self.api.clone(), self.workspace.clone(), secret.id.clone());
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let outcome = api.delete_secret(&workspace, &id).await;
            this.update_in(cx, |this, window, cx| match outcome {
                Ok(()) => this.load(cx),
                Err(e) => show_toast(window, cx, ToastKind::Error, e.message),
            })
            .ok();
        })
        .detach();
    }

    fn form(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let this: WeakEntity<Self> = cx.entity().downgrade();
        let pick = |apply: fn(&mut Form, usize)| {
            let this = this.clone();
            move |index: usize, _: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| {
                    if let Some(form) = this.form.as_mut() {
                        apply(form, index);
                    }
                    cx.notify();
                })
                .ok();
            }
        };
        let mut body = stack()
            .child(field("Name", TextField::new(&form.name), cx))
            .child(field_hint(
                "How you and the agent call it: \"sign in with Sales dashboard\".",
                cx,
            ))
            .child(
                Segmented::new(
                    "secret-shape",
                    vec!["User name and password".into(), "Key or token".into()],
                    form.shape,
                )
                .on_change(pick(|form, index| form.shape = index)),
            );
        if form.shape == 0 {
            body = body
                .child(field("User name", TextField::new(&form.username), cx))
                .child(field("Password", TextField::new(&form.password), cx));
        } else {
            body = body.child(field("Key or token", TextField::new(&form.value), cx));
        }
        body = body
            .child(field("Sites it is for", TextField::new(&form.sites), cx))
            .child(field_hint(
                "Apart by commas. Otake types the secret only into pages of these sites, so a look-alike page cannot get it.",
                cx,
            ))
            .child(field(
                "When the agent wants to use it",
                Segmented::new(
                    "secret-agents",
                    vec!["Ask first".into(), "Use it without asking".into()],
                    form.agents,
                )
                .on_change(pick(|form, index| form.agents = index)),
                cx,
            ))
            .child(field_hint(
                if form.agents == 0 {
                    "The request stops and an admin says yes or no, each time."
                } else {
                    "For sign-ins the agent needs often. Anyone who may ask the agent can have it sign in."
                },
                cx,
            ))
            .child(field("Note (optional)", TextField::new(&form.note), cx));
        if let Some(error) = &form.error {
            body = body.child(notice(error.clone(), Tone::Danger, None, cx));
        }
        let (cancel, save) = (this.clone(), this.clone());
        body.child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(
                    Button::new("secret-cancel")
                        .label("Cancel")
                        .ghost()
                        .on_click(move |_, cx| {
                            cancel
                                .update(cx, |this, cx| {
                                    this.form = None;
                                    cx.notify();
                                })
                                .ok();
                        }),
                )
                .child(
                    Button::new("secret-save")
                        .label(if form.id.is_some() {
                            "Save changes"
                        } else {
                            "Add to the vault"
                        })
                        .primary()
                        .busy(form.saving)
                        .disabled(form.saving)
                        .on_click(move |window, cx| {
                            save.update(cx, |this, cx| this.save(window, cx)).ok();
                        }),
                ),
        )
    }
}

impl Render for VaultSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let this: WeakEntity<Self> = cx.entity().downgrade();
        let mut body = stack().child(field_hint(
            "Passwords and keys the agent of this workspace signs in with. Each is kept sealed on this Otake and typed only into the sites you name. Nobody can read one back: not you, not the agent, not the chat model.",
            cx,
        ));
        if let Some(form) = &self.form {
            return body.child(self.form(form, cx));
        }
        if !self.load_error.is_empty() {
            return body.child(notice(self.load_error.clone(), Tone::Danger, None, cx));
        }
        let Some(secrets) = &self.secrets else {
            return body.child(field_hint("Loading…", cx));
        };
        if secrets.is_empty() {
            body = body.child(
                rows(cx).child(
                    row(cx).child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().text_color(palette.text).child("The vault is empty."))
                            .child(field_hint(
                                "Add the sign-in of a site, and the agent can work there for you.",
                                cx,
                            )),
                    ),
                ),
            );
        } else {
            let now = now_ms();
            let mut list = rows(cx);
            for (index, secret) in secrets.iter().enumerate() {
                let mut about = format!("{} for {}", holds(secret), secret.sites.join(", "));
                if let Some(used) = secret.used {
                    about.push_str(&format!(" · used {}", relative_time(used, now)));
                }
                let mut main = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(theme::TEXT_UI)
                            .text_color(palette.text)
                            .child(secret.name.clone()),
                    )
                    .child(field_hint(about, cx));
                if !secret.note.is_empty() {
                    main = main.child(field_hint(secret.note.clone(), cx));
                }
                let free = secret.agents == "free";
                let (change, remove) = (this.clone(), this.clone());
                let (changed, removed) = (secret.clone(), secret.clone());
                list = list.child(
                    row(cx)
                        .child(main)
                        .child(chip(
                            if free {
                                "Used without asking"
                            } else {
                                "Asks first"
                            },
                            if free { Tone::Accent } else { Tone::Neutral },
                            cx,
                        ))
                        .child(
                            Button::new(("secret-change", index))
                                .label("Change")
                                .small()
                                .on_click(move |window, cx| {
                                    change
                                        .update(cx, |this, cx| {
                                            this.edit(Some(&changed), window, cx);
                                        })
                                        .ok();
                                }),
                        )
                        .child(
                            Button::new(("secret-remove", index))
                                .label("Remove")
                                .ghost()
                                .danger()
                                .small()
                                .on_click(move |window, cx| {
                                    remove
                                        .update(cx, |this, cx| this.remove(&removed, window, cx))
                                        .ok();
                                }),
                        ),
                );
            }
            body = body.child(list);
        }
        body.child(
            div().flex().child(
                Button::new("secret-add")
                    .label("Add a secret")
                    .icon(IconName::Plus)
                    .on_click(move |window, cx| {
                        this.update(cx, |this, cx| this.edit(None, window, cx)).ok();
                    }),
            ),
        )
    }
}
