//! Settings: where the server keeps its files, as `StorageSection.svelte`:
//! the local folders or an S3-compatible bucket, its fields, saving and
//! testing them, and the CORS rule browsers need to upload to the bucket.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, Context, Div, Entity, FontWeight, Subscription, Window};

use crate::api::{CorsApplied, StorageKind, StorageSettings, StorageUpdate};
use crate::app::OtakeContext as _;
use crate::assets::IconName;
use crate::media::format::format_bytes;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{
    code_block, field, field_hint, notice, show_toast, spinner, stack, Button, Checkbox, Select,
    SelectOption, TextField, ToastKind, Tone,
};

use super::server::{self, ServerTarget};
use super::tokens::copy_text;

/// The body of the section, without its title.
pub struct StorageSection {
    target: Entity<ServerTarget>,
    /// The connection of the server the form is for.
    connection: Option<String>,
    /// Counts the server changes: an answer that comes for an earlier server is dropped.
    epoch: u64,
    /// The settings the server stores, once read or saved.
    saved: Option<StorageSettings>,
    load_error: String,
    kind: StorageKind,
    path_style: bool,
    endpoint: Entity<InputState>,
    region: Entity<InputState>,
    bucket: Entity<InputState>,
    prefix: Entity<InputState>,
    access_key: Entity<InputState>,
    /// Empty unless a key is typed: an empty field keeps the stored one.
    secret: Entity<InputState>,
    saving: bool,
    save_error: String,
    testing: bool,
    test_error: String,
    cors_busy: bool,
    cors_note: Option<(Tone, String)>,
    /// Changes and Enter in the text fields.
    _fields: Vec<Subscription>,
    _secret: [Subscription; 2],
    _observing: Subscription,
}

impl StorageSection {
    pub fn new(
        target: Entity<ServerTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> StorageSection {
        let endpoint = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://<account id>.r2.cloudflarestorage.com")
                .submit_on_enter(true)
        });
        let region = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("auto")
                .submit_on_enter(true)
        });
        let bucket = cx.new(|cx| InputState::new(window, cx).submit_on_enter(true));
        let prefix = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Optional")
                .submit_on_enter(true)
        });
        let access_key = cx.new(|cx| InputState::new(window, cx).submit_on_enter(true));
        let mut fields = Vec::new();
        for input in [&endpoint, &region, &bucket, &prefix, &access_key] {
            fields.extend(watch(input, window, cx));
        }
        let secret = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .submit_on_enter(true)
        });
        let _secret = watch(&secret, window, cx);
        let _observing = cx.observe_in(&target, window, |this: &mut Self, _, window, cx| {
            this.follow(window, cx)
        });
        let mut section = StorageSection {
            target,
            connection: None,
            epoch: 0,
            saved: None,
            load_error: String::new(),
            kind: StorageKind::Local,
            path_style: true,
            endpoint,
            region,
            bucket,
            prefix,
            access_key,
            secret,
            saving: false,
            save_error: String::new(),
            testing: false,
            test_error: String::new(),
            cors_busy: false,
            cors_note: None,
            _fields: fields,
            _secret,
            _observing,
        };
        section.reset(window, cx);
        section.follow(window, cx);
        section
    }

    /// Loads the settings of the managed server when it changed. Unsaved edits
    /// of the earlier server go with it.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self
            .target
            .read(cx)
            .managed()
            .map(|managed| managed.connection.id);
        if current != self.connection {
            self.connection = current;
            self.epoch += 1;
            self.reset(window, cx);
            self.load(window, cx);
        }
        cx.notify();
    }

    /// The form holds the defaults of a new setup: the local folders, and R2's
    /// region and path-style addresses.
    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.saved = None;
        self.load_error.clear();
        self.saving = false;
        self.save_error.clear();
        self.testing = false;
        self.test_error.clear();
        self.cors_busy = false;
        self.cors_note = None;
        self.kind = StorageKind::Local;
        self.path_style = true;
        set_text(&self.endpoint, "", window, cx);
        set_text(&self.region, "auto", window, cx);
        set_text(&self.bucket, "", window, cx);
        set_text(&self.prefix, "", window, cx);
        set_text(&self.access_key, "", window, cx);
        self.set_secret(false, window, cx);
        cx.notify();
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.connection.clone() else {
            return;
        };
        self.load_error.clear();
        let call = cx.api().server_storage(&connection);
        let epoch = self.epoch;
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                if this.epoch != epoch {
                    return;
                }
                match answer {
                    Ok(settings) => this.show(settings, window, cx),
                    Err(e) => this.load_error = e.message,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Fills the form with what the server stores.
    fn show(&mut self, settings: StorageSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.kind = settings.kind;
        self.path_style = settings.path_style;
        set_text(&self.endpoint, &settings.endpoint, window, cx);
        set_text(&self.region, &settings.region, window, cx);
        set_text(&self.bucket, &settings.bucket, window, cx);
        set_text(&self.prefix, &settings.prefix, window, cx);
        set_text(&self.access_key, &settings.access_key, window, cx);
        self.set_secret(settings.secret_set, window, cx);
        self.saved = Some(settings);
    }

    /// An empty secret field: its placeholder says whether a key is saved.
    fn set_secret(&mut self, saved: bool, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = if saved {
            "Saved. Leave empty to keep it."
        } else {
            ""
        };
        let secret = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(placeholder)
                .submit_on_enter(true)
        });
        self._secret = watch(&secret, window, cx);
        self.secret = secret;
    }

    /// The fields as the form holds them, without the secret key.
    fn form(&self, cx: &App) -> StorageUpdate {
        let region = text(&self.region, cx);
        StorageUpdate {
            kind: self.kind,
            endpoint: text(&self.endpoint, cx),
            region: if region.is_empty() {
                "auto".to_owned()
            } else {
                region
            },
            bucket: text(&self.bucket, cx),
            prefix: text(&self.prefix, cx),
            path_style: self.path_style,
            access_key: text(&self.access_key, cx),
            secret_key: None,
        }
    }

    fn typed_secret(&self, cx: &App) -> String {
        self.secret.read(cx).value().to_string()
    }

    /// Whether the form differs from what the server stores. Nothing is
    /// unsaved before the stored settings are read.
    fn unsaved(&self, cx: &App) -> bool {
        self.saved.as_ref().is_some_and(|saved| {
            self.form(cx) != stored_as_update(saved) || !self.typed_secret(cx).is_empty()
        })
    }

    /// The form's values and secret, as the server takes them.
    fn update(&self, cx: &App) -> StorageUpdate {
        with_secret(self.form(cx), &self.typed_secret(cx))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.connection.clone() else {
            return;
        };
        if self.saving || !self.unsaved(cx) {
            return;
        }
        let update = self.update(cx);
        self.saving = true;
        self.save_error.clear();
        let call = cx.api().save_server_storage(&connection, &update);
        let epoch = self.epoch;
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                if this.epoch != epoch {
                    return;
                }
                this.saving = false;
                match answer {
                    Ok(settings) => {
                        this.show(settings, window, cx);
                        this.cors_note = None;
                        show_toast(window, cx, ToastKind::Ok, "Storage settings saved.");
                    }
                    // The server checked the bucket and stored nothing: the form keeps its values.
                    Err(e) => this.save_error = e.message,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.connection.clone() else {
            return;
        };
        if self.testing || self.saved.is_none() {
            return;
        }
        let update = self.update(cx);
        self.testing = true;
        self.test_error.clear();
        let call = cx.api().test_server_storage(&connection, &update);
        let epoch = self.epoch;
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                if this.epoch != epoch {
                    return;
                }
                this.testing = false;
                match answer {
                    Ok(()) => show_toast(
                        window,
                        cx,
                        ToastKind::Ok,
                        "Connection works. A test file was written, read back and deleted.",
                    ),
                    Err(e) => this.test_error = e.message,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Sets the CORS rule of the saved settings on the bucket.
    fn set_cors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.connection.clone() else {
            return;
        };
        if self.cors_busy {
            return;
        }
        self.cors_busy = true;
        self.cors_note = None;
        let call = cx.api().apply_server_cors(&connection);
        let epoch = self.epoch;
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, _window, cx| {
                if this.epoch != epoch {
                    return;
                }
                this.cors_busy = false;
                this.cors_note = Some(match answer {
                    Ok(CorsApplied { applied: true, .. }) => {
                        (Tone::Ok, "The CORS rule is set on the bucket.".to_owned())
                    }
                    Ok(CorsApplied { message, .. }) => (
                        Tone::Warn,
                        message.unwrap_or_else(|| {
                            "The bucket did not take the rule. Paste it into its CORS settings."
                                .to_owned()
                        }),
                    ),
                    Err(e) => (Tone::Danger, e.message),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

/// Changes of a field redraw the form, so Save knows what is unsaved; Enter
/// in the field saves.
fn watch(
    state: &Entity<InputState>,
    window: &Window,
    cx: &mut Context<StorageSection>,
) -> [Subscription; 2] {
    [
        cx.observe(state, |_, _, cx| cx.notify()),
        cx.subscribe_in(
            state,
            window,
            |this: &mut StorageSection, _: &Entity<InputState>, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save(window, cx);
                }
            },
        ),
    ]
}

fn set_text(input: &Entity<InputState>, value: &str, window: &mut Window, cx: &mut App) {
    input.update(cx, |state, cx| state.set_value(value, window, cx));
}

/// What a field holds, trimmed.
fn text(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_owned()
}

/// The form as the server stores it: its values, and no secret key.
fn stored_as_update(saved: &StorageSettings) -> StorageUpdate {
    StorageUpdate {
        kind: saved.kind,
        endpoint: saved.endpoint.clone(),
        region: saved.region.clone(),
        bucket: saved.bucket.clone(),
        prefix: saved.prefix.clone(),
        path_style: saved.path_style,
        access_key: saved.access_key.clone(),
        secret_key: None,
    }
}

/// Sends the typed secret key only. An empty field keeps the stored key, so
/// the key is sent as `None` and left out of the request.
fn with_secret(mut form: StorageUpdate, typed: &str) -> StorageUpdate {
    form.secret_key = (!typed.is_empty()).then(|| typed.to_owned());
    form
}

impl Render for StorageSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = stack().child(server::header(&self.target, cx));
        if self.target.read(cx).managed().is_none() {
            return body;
        }
        let this = cx.entity().downgrade();
        let muted = cx.palette().text_muted;

        if !self.load_error.is_empty() {
            let retry = this.clone();
            body =
                body.child(notice(self.load_error.clone(), Tone::Danger, None, cx))
                    .child(div().flex().child(
                        Button::new("storage-reload").label("Try again").on_click(
                            move |window, cx| {
                                retry.update(cx, |this, cx| this.load(window, cx)).ok();
                            },
                        ),
                    ));
        } else if self.saved.is_none() {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(spinner(px(12.), muted))
                    .child(
                        div()
                            .text_size(theme::TEXT_SMALL)
                            .text_color(muted)
                            .child("Loading…"),
                    ),
            );
        }

        let kinds = [
            (StorageKind::Local, "Local"),
            (StorageKind::S3, "S3 compatible"),
        ]
        .into_iter()
        .map(|(kind, label)| {
            let this = this.clone();
            SelectOption::new(label, self.kind == kind, move |_, cx| {
                this.update(cx, |this, cx| {
                    this.kind = kind;
                    cx.notify();
                })
                .ok();
            })
        })
        .collect::<Vec<_>>();
        let mut hint = kind_hint(self.kind).to_owned();
        if let Some(saved) = self.saved.as_ref().filter(|saved| saved.max_upload > 0) {
            hint.push_str(&format!(
                " A file may be up to {}.",
                format_bytes(saved.max_upload)
            ));
        }
        body = body
            .child(field(
                "Where the files are kept",
                Select::new("storage-kind", kind_label(self.kind), kinds),
                cx,
            ))
            .child(field_hint(hint, cx));

        if self.kind == StorageKind::S3 {
            let path_this = this.clone();
            body = body
                .child(field(
                    "Endpoint",
                    TextField::new(&self.endpoint),
                    cx,
                ))
                .child(field_hint(
                    "For Cloudflare R2, use https://<account id>.r2.cloudflarestorage.com with region auto and path-style addresses on. Any S3-compatible store works the same way.",
                    cx,
                ))
                .child(pair(
                    field("Region", TextField::new(&self.region), cx),
                    field("Bucket", TextField::new(&self.bucket), cx),
                ))
                .child(field("Prefix", TextField::new(&self.prefix), cx))
                .child(field_hint(
                    "Files go under this folder in the bucket, then the workspace id. Empty: the root of the bucket.",
                    cx,
                ))
                .child(pair(
                    field("Access key ID", TextField::new(&self.access_key), cx),
                    field("Secret access key", TextField::new(&self.secret), cx),
                ))
                .child(
                    Checkbox::new("storage-path-style", self.path_style)
                        .label("Path-style addresses")
                        .on_change(move |checked, _, cx| {
                            path_this
                                .update(cx, |this, cx| {
                                    this.path_style = checked;
                                    cx.notify();
                                })
                                .ok();
                        }),
                )
                .child(field_hint("Keep this on for Cloudflare R2 and MinIO.", cx));
        }

        if !self.save_error.is_empty() {
            body = body.child(notice(self.save_error.clone(), Tone::Danger, None, cx));
        }
        let save_this = this.clone();
        let saving = self.saving;
        body = body.child(
            div().flex().child(
                Button::new("storage-save")
                    .label("Save storage settings")
                    .primary()
                    .disabled(saving || !self.unsaved(cx))
                    .busy(saving)
                    .on_click(move |window, cx| {
                        save_this.update(cx, |this, cx| this.save(window, cx)).ok();
                    }),
            ),
        );

        if self.kind == StorageKind::S3 {
            let test_this = this.clone();
            let testing = self.testing;
            let mut block = divided(cx);
            if !self.test_error.is_empty() {
                block = block.child(notice(self.test_error.clone(), Tone::Danger, None, cx));
            }
            body = body.child(
                block.child(
                    div().flex().child(
                        Button::new("storage-test")
                            .label("Test connection")
                            .disabled(testing || self.saved.is_none())
                            .busy(testing)
                            .on_click(move |window, cx| {
                                test_this.update(cx, |this, cx| this.test(window, cx)).ok();
                            }),
                    ),
                ),
            );
        }

        // The rule the bucket needs is the saved one, and so is the bucket it is set on.
        if let Some(saved) = self
            .saved
            .as_ref()
            .filter(|saved| saved.kind == StorageKind::S3)
        {
            let mut block = divided(cx)
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Browser uploads"),
                )
                .child(field_hint(
                    "Uploads from the server's web page go straight to the bucket, which must accept them. Paste this rule into its CORS settings, or set it here. It uses the saved settings.",
                    cx,
                ));
            if !saved.cors_rule.is_empty() {
                let rule = saved.cors_rule.clone();
                let copy = Button::new("storage-copy-cors")
                    .label("Copy")
                    .icon(IconName::Copy)
                    .small()
                    .ghost()
                    .on_click({
                        let rule = rule.clone();
                        move |window, cx| {
                            copy_text(rule.clone(), "CORS rule copied.", window, cx);
                        }
                    })
                    .into_any_element();
                block = block.child(code_block(Some("CORS rule".into()), Some(copy), rule, cx));
            }
            if let Some((tone, message)) = &self.cors_note {
                block = block.child(notice(message.clone(), *tone, None, cx));
            }
            let set_this = this.clone();
            let cors_busy = self.cors_busy;
            block = block.child(
                div().flex().child(
                    Button::new("storage-cors")
                        .label("Set it on the bucket")
                        .disabled(cors_busy)
                        .busy(cors_busy)
                        .on_click(move |window, cx| {
                            set_this
                                .update(cx, |this, cx| this.set_cors(window, cx))
                                .ok();
                        }),
                ),
            );
            body = body.child(block);
        }

        body
    }
}

/// A row of two fields side by side, stacked when the section is narrow.
fn pair(left: Div, right: Div) -> Div {
    div()
        .flex()
        .flex_wrap()
        .gap(px(12.))
        .min_w_0()
        .child(left.flex_1().min_w(px(200.)))
        .child(right.flex_1().min_w(px(200.)))
}

/// A group under the one above it, with a hairline between them.
fn divided(cx: &App) -> Div {
    stack()
        .pt(px(12.))
        .border_t_1()
        .border_color(cx.palette().border)
}

fn kind_label(kind: StorageKind) -> &'static str {
    match kind {
        StorageKind::Local => "Local",
        StorageKind::S3 => "S3 compatible",
    }
}

fn kind_hint(kind: StorageKind) -> &'static str {
    match kind {
        StorageKind::Local => "Files stay in the workspace folders on this server.",
        StorageKind::S3 => {
            "The bucket holds the same files as the workspace folders. Changes are synced both ways."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> StorageUpdate {
        StorageUpdate {
            kind: StorageKind::S3,
            endpoint: "https://account.r2.cloudflarestorage.com".to_owned(),
            region: "auto".to_owned(),
            bucket: "otake".to_owned(),
            prefix: String::new(),
            path_style: true,
            access_key: "key".to_owned(),
            secret_key: None,
        }
    }

    #[test]
    fn an_empty_secret_field_keeps_the_stored_key() {
        let json = serde_json::to_value(with_secret(form(), "")).unwrap();
        assert!(json.get("secret_key").is_none());
    }

    #[test]
    fn a_typed_secret_key_is_sent() {
        let json = serde_json::to_value(with_secret(form(), "s3-secret")).unwrap();
        assert_eq!(json["secret_key"], "s3-secret");
    }
}
