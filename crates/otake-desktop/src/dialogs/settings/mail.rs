//! Settings: the mail server the managed Otake sends invitations, password
//! resets and change summaries through, as `MailSection.svelte`: the fields,
//! the section's own save, the state line, and a test mail that goes through
//! the saved settings.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, Context, Div, Entity, Subscription, Window};

use super::server::{self, ServerTarget};
use super::valid_url;
use crate::api::{Api, MailSecurity, MailSettings, MailUpdate};
use crate::app::OtakeContext as _;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{
    field, field_error, field_hint, hairline, notice, show_toast, spinner, stack, Button, Checkbox,
    Select, SelectOption, TextField, ToastKind, Tone,
};

/// The security choices, in the order of the select, with their labels.
const SECURITY: [(MailSecurity, &str); 3] = [
    (MailSecurity::Starttls, "STARTTLS"),
    (MailSecurity::Tls, "TLS"),
    (MailSecurity::None, "None"),
];

/// What the section shows of the server's mail settings.
enum Load {
    /// No server is managed here: the section draws the header only.
    Idle,
    Waiting,
    Failed(String),
    /// The form, with the settings the server stores.
    Ready(MailSettings),
}

/// The body of the section, without its title: the settings dialog lays
/// it out among the others.
pub struct MailSection {
    api: Api,
    target: Entity<ServerTarget>,
    /// The connection of the server the form is for, when one is managed.
    connection: Option<String>,
    /// Counts the loads and the changes of server: an answer that comes for an
    /// earlier one is dropped.
    generation: u64,
    load: Load,
    host: Entity<InputState>,
    port: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    from: Entity<InputState>,
    from_name: Entity<InputState>,
    public_url: Entity<InputState>,
    test_to: Entity<InputState>,
    security: MailSecurity,
    remove_password: bool,
    saving: bool,
    save_error: String,
    testing: bool,
    test_error: String,
    _observing: Subscription,
    _inputs: Vec<Subscription>,
}

impl MailSection {
    pub fn new(
        target: Entity<ServerTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MailSection {
        let api = cx.api();
        let _observing = cx.observe_in(&target, window, |this, _, window, cx| {
            this.follow(window, cx)
        });
        let host = input("smtp.example.com", false, window, cx);
        let port = input("", false, window, cx);
        let username = input("", false, window, cx);
        let password = input("", true, window, cx);
        let from = input("", false, window, cx);
        let from_name = input("", false, window, cx);
        let public_url = input("https://otake.example", false, window, cx);
        let test_to = input("", false, window, cx);
        let mut _inputs: Vec<Subscription> = [
            &host,
            &port,
            &username,
            &password,
            &from,
            &from_name,
            &public_url,
        ]
        .into_iter()
        .map(|input| watch(input, window, cx, MailSection::save))
        .collect();
        _inputs.push(watch(&test_to, window, cx, MailSection::send_test));
        let mut section = MailSection {
            api,
            target,
            connection: None,
            generation: 0,
            load: Load::Idle,
            host,
            port,
            username,
            password,
            from,
            from_name,
            public_url,
            test_to,
            security: MailSecurity::Starttls,
            remove_password: false,
            saving: false,
            save_error: String::new(),
            testing: false,
            test_error: String::new(),
            _observing,
            _inputs,
        };
        section.follow(window, cx);
        section
    }

    /// Follows the managed server: loads its settings when it changes, and
    /// drops what was typed or answered for the one before.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let managed = self
            .target
            .read(cx)
            .managed()
            .map(|managed| managed.connection.id);
        if managed == self.connection {
            return;
        }
        self.generation += 1;
        self.saving = false;
        self.save_error.clear();
        self.testing = false;
        self.test_error.clear();
        set_text(&self.test_to, "", window, cx);
        match managed {
            Some(connection) => self.load(connection, window, cx),
            None => {
                self.connection = None;
                self.load = Load::Idle;
                cx.notify();
            }
        }
    }

    fn load(&mut self, connection: String, window: &mut Window, cx: &mut Context<Self>) {
        self.generation += 1;
        self.load = Load::Waiting;
        let generation = self.generation;
        let call = self.api.server_mail(&connection);
        self.connection = Some(connection);
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                match answer {
                    Ok(settings) => this.show(settings, window, cx),
                    Err(e) => this.load = Load::Failed(e.message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(connection) = self.connection.clone() {
            self.load(connection, window, cx);
        }
    }

    /// Fills the form with what the server stores. The password is never
    /// shown: the field is empty and says whether one is saved.
    fn show(&mut self, settings: MailSettings, window: &mut Window, cx: &mut Context<Self>) {
        set_text(&self.host, &settings.host, window, cx);
        set_text(&self.port, &settings.port.to_string(), window, cx);
        self.security = settings.security;
        set_text(&self.username, &settings.username, window, cx);
        set_text(&self.from, &settings.from, window, cx);
        set_text(&self.from_name, &settings.from_name, window, cx);
        set_text(&self.public_url, &settings.public_url, window, cx);
        set_text(&self.password, "", window, cx);
        let placeholder = if settings.password_set {
            "Saved. Leave empty to keep it."
        } else {
            ""
        };
        self.password.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
        self.remove_password = false;
        self.load = Load::Ready(settings);
    }

    /// The form as it is typed now.
    fn draft(&self, cx: &App) -> Draft {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        Draft {
            host: text(&self.host),
            port: text(&self.port),
            security: self.security,
            username: text(&self.username),
            password: text(&self.password),
            remove_password: self.remove_password,
            from: text(&self.from),
            from_name: text(&self.from_name),
            public_url: text(&self.public_url),
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Load::Ready(saved) = &self.load else {
            return;
        };
        let draft = self.draft(cx);
        let Some(update) = draft.update() else {
            return;
        };
        if !draft.changed(saved) {
            return;
        }
        let Some(connection) = self.connection.clone() else {
            return;
        };
        self.saving = true;
        self.save_error.clear();
        let call = self.api.save_server_mail(&connection, &update);
        let generation = self.generation;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                this.saving = false;
                match answer {
                    Ok(settings) => {
                        this.show(settings, window, cx);
                        show_toast(window, cx, ToastKind::Ok, "Mail settings saved.");
                    }
                    Err(e) => this.save_error = e.message,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Sends a test mail through the saved settings, so it is offered only
    /// when the form has no unsaved change.
    fn send_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.test_to.read(cx).value().trim().to_owned();
        if self.testing || to.is_empty() {
            return;
        }
        let Load::Ready(saved) = &self.load else {
            return;
        };
        if self.draft(cx).changed(saved) {
            return;
        }
        let Some(connection) = self.connection.clone() else {
            return;
        };
        self.testing = true;
        self.test_error.clear();
        let call = self.api.test_server_mail(&connection, &to);
        let generation = self.generation;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                this.testing = false;
                match answer {
                    Ok(()) => show_toast(
                        window,
                        cx,
                        ToastKind::Ok,
                        format!("Test mail sent to {to}."),
                    ),
                    // The server passes on the mail server's own answer.
                    Err(e) => this.test_error = e.message,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn form(&self, saved: &MailSettings, cx: &mut Context<Self>) -> Div {
        let draft = self.draft(cx);
        let changed = draft.changed(saved);
        let can_save = !self.saving && draft.update().is_some();
        let weak = cx.weak_entity();

        let state = if saved.configured {
            "Mail is set up."
        } else {
            "Without mail, invitations give you a link to pass on yourself."
        };
        let mut form = stack().child(field_hint(state, cx));

        let security_options: Vec<SelectOption> = SECURITY
            .iter()
            .map(|&(value, label)| {
                let this = weak.clone();
                SelectOption::new(label, self.security == value, move |_, cx| {
                    this.update(cx, |this, cx| {
                        this.security = value;
                        cx.notify();
                    })
                    .ok();
                })
            })
            .collect();
        let security_label = SECURITY
            .iter()
            .find(|(value, _)| *value == self.security)
            .map_or("", |(_, label)| *label);

        let mut port_column =
            div()
                .w(px(120.))
                .flex_none()
                .child(field("Port", TextField::new(&self.port), cx));
        if !draft.port_valid() {
            port_column =
                port_column.child(field_error("Enter a whole number from 1 to 65535.", cx));
        }
        form = form.child(
            div()
                .flex()
                .gap(px(12.))
                .child(div().flex_1().min_w_0().child(field(
                    "SMTP host",
                    TextField::new(&self.host),
                    cx,
                )))
                .child(port_column),
        );
        form = form
            .child(field(
                "Security",
                Select::new("mail-security", security_label, security_options),
                cx,
            ))
            .child(field("Username", TextField::new(&self.username), cx))
            .child(field(
                "Password",
                TextField::new(&self.password).disabled(self.remove_password),
                cx,
            ));
        if saved.password_set {
            let this = weak.clone();
            form = form.child(
                Checkbox::new("mail-remove-password", self.remove_password)
                    .label("Remove the saved password")
                    .on_change(move |checked, _, cx| {
                        this.update(cx, |this, cx| {
                            this.remove_password = checked;
                            cx.notify();
                        })
                        .ok();
                    }),
            );
        }
        form = form
            .child(field("From address", TextField::new(&self.from), cx))
            .child(field("From name", TextField::new(&self.from_name), cx))
            .child(field("Public address", TextField::new(&self.public_url), cx))
            .child(field_hint(
                "The address the links in mails use. Empty: the address of the request that caused the mail.",
                cx,
            ));
        if !draft.url_valid() {
            form = form.child(field_error(
                "Enter a full address, starting with http:// or https://.",
                cx,
            ));
        }
        if !self.save_error.is_empty() {
            form = form.child(notice(self.save_error.clone(), Tone::Danger, None, cx));
        }
        let save_weak = weak.clone();
        form = form.child(
            div().flex().child(
                Button::new("mail-save")
                    .label("Save mail settings")
                    .primary()
                    .busy(self.saving)
                    .disabled(!can_save)
                    .on_click(move |window, cx| {
                        save_weak.update(cx, |this, cx| this.save(window, cx)).ok();
                    }),
            ),
        );

        let to_empty = self.test_to.read(cx).value().trim().is_empty();
        let test_hint = if changed {
            "Save the changes first. The test uses the saved settings."
        } else {
            "The test uses the saved settings."
        };
        let mut test = stack()
            .child(hairline(cx))
            .child(field(
                "Send a test mail to",
                TextField::new(&self.test_to),
                cx,
            ))
            .child(field_hint(test_hint, cx));
        if !self.test_error.is_empty() {
            test = test.child(notice(self.test_error.clone(), Tone::Danger, None, cx));
        }
        test = test.child(
            div().flex().child(
                Button::new("mail-test")
                    .label("Send test mail")
                    .busy(self.testing)
                    .disabled(self.testing || changed || to_empty)
                    .on_click(move |window, cx| {
                        weak.update(cx, |this, cx| this.send_test(window, cx)).ok();
                    }),
            ),
        );

        form.child(test)
    }
}

impl Render for MailSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = stack().child(server::header(&self.target, cx));
        let content =
            match &self.load {
                Load::Idle => return body,
                Load::Waiting => waiting("Loading…", cx),
                Load::Failed(message) => {
                    let retry = cx.weak_entity();
                    stack()
                        .child(notice(message.clone(), Tone::Danger, None, cx))
                        .child(div().flex().child(
                            Button::new("mail-retry").label("Try again").on_click(
                                move |window, cx| {
                                    retry.update(cx, |this, cx| this.retry(window, cx)).ok();
                                },
                            ),
                        ))
                }
                Load::Ready(saved) => self.form(saved, cx),
            };
        body.child(content)
    }
}

/// The form as it is typed. Values are trimmed when they are sent, as the
/// web does.
#[derive(Clone, Debug, PartialEq)]
struct Draft {
    host: String,
    port: String,
    security: MailSecurity,
    username: String,
    password: String,
    remove_password: bool,
    from: String,
    from_name: String,
    public_url: String,
}

impl Draft {
    fn port_valid(&self) -> bool {
        parse_port(&self.port).is_some()
    }

    fn url_valid(&self) -> bool {
        valid_url(&self.public_url)
    }

    /// The request the form sends, or `None` while a value cannot be sent.
    fn update(&self) -> Option<MailUpdate> {
        let port = parse_port(&self.port)?;
        if !self.url_valid() {
            return None;
        }
        Some(MailUpdate {
            host: self.host.trim().to_owned(),
            port,
            security: self.security,
            username: self.username.trim().to_owned(),
            password: self.password_change(),
            from: self.from.trim().to_owned(),
            from_name: self.from_name.trim().to_owned(),
            public_url: self.public_url.trim().to_owned(),
        })
    }

    /// What the stored password becomes: kept while the field is empty,
    /// replaced by what is typed, and cleared when asked.
    fn password_change(&self) -> Option<String> {
        if self.remove_password {
            Some(String::new())
        } else if self.password.is_empty() {
            None
        } else {
            Some(self.password.clone())
        }
    }

    /// Whether saving would change the server. A form that cannot be sent
    /// counts as changed, so the test waits for it too.
    fn changed(&self, saved: &MailSettings) -> bool {
        let Some(mut update) = self.update() else {
            return true;
        };
        let password_changed = update.password.take().is_some();
        password_changed || update != MailUpdate::from(saved)
    }
}

impl From<&MailSettings> for MailUpdate {
    /// What the stored settings send when nothing is typed: no password.
    fn from(saved: &MailSettings) -> MailUpdate {
        MailUpdate {
            host: saved.host.clone(),
            port: saved.port,
            security: saved.security,
            username: saved.username.clone(),
            password: None,
            from: saved.from.clone(),
            from_name: saved.from_name.clone(),
            public_url: saved.public_url.clone(),
        }
    }
}

/// A port from 1 to 65535, or `None`.
fn parse_port(text: &str) -> Option<u16> {
    text.trim().parse::<u16>().ok().filter(|port| *port >= 1)
}

/// A single-line field. Enter in it runs the form's action, wired by [`watch`].
fn input(
    placeholder: &'static str,
    masked: bool,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .masked(masked)
            .submit_on_enter(true)
    })
}

/// Enter in `input` runs `on_enter`; typing re-renders the form, which shows
/// what can be saved and sent.
fn watch(
    input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<MailSection>,
    on_enter: fn(&mut MailSection, &mut Window, &mut Context<MailSection>),
) -> Subscription {
    cx.subscribe_in(
        input,
        window,
        move |this: &mut MailSection, _: &Entity<InputState>, event: &InputEvent, window, cx| {
            match event {
                InputEvent::PressEnter { .. } => on_enter(this, window, cx),
                InputEvent::Change => cx.notify(),
                InputEvent::Focus | InputEvent::Blur => {}
            }
        },
    )
}

fn set_text(input: &Entity<InputState>, text: &str, window: &mut Window, cx: &mut App) {
    input.update(cx, |input, cx| input.set_value(text, window, cx));
}

/// The line shown while the settings are loaded: a spinner and its text.
fn waiting(text: &'static str, cx: &App) -> Div {
    let muted = cx.palette().text_muted;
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Draft {
        Draft {
            host: "smtp.example.com".into(),
            port: "587".into(),
            security: MailSecurity::Starttls,
            username: "mailer".into(),
            password: String::new(),
            remove_password: false,
            from: "otake@example.com".into(),
            from_name: "Otake".into(),
            public_url: "https://otake.example".into(),
        }
    }

    fn stored() -> MailSettings {
        MailSettings {
            host: "smtp.example.com".into(),
            port: 587,
            security: MailSecurity::Starttls,
            username: "mailer".into(),
            password_set: true,
            from: "otake@example.com".into(),
            from_name: "Otake".into(),
            public_url: "https://otake.example".into(),
            configured: true,
        }
    }

    #[test]
    fn an_empty_password_field_keeps_the_saved_password() {
        let update = draft().update().expect("the form can be sent");
        assert_eq!(update.password, None);
    }

    #[test]
    fn a_typed_password_replaces_it_and_removal_clears_it() {
        let typed = Draft {
            password: "secret".into(),
            ..draft()
        };
        assert_eq!(
            typed.update().and_then(|update| update.password),
            Some("secret".to_owned())
        );
        let removed = Draft {
            password: "secret".into(),
            remove_password: true,
            ..draft()
        };
        assert_eq!(
            removed.update().and_then(|update| update.password),
            Some(String::new())
        );
    }

    #[test]
    fn a_port_that_is_not_a_number_from_1_to_65535_is_refused() {
        for port in ["", "abc", "0", "65536", "-1"] {
            let form = Draft {
                port: port.into(),
                ..draft()
            };
            assert!(form.update().is_none(), "port {port:?} was sent");
        }
        let spaced = Draft {
            port: " 465 ".into(),
            ..draft()
        };
        assert_eq!(spaced.update().map(|update| update.port), Some(465));
    }

    #[test]
    fn saving_is_offered_only_for_a_change() {
        assert!(!draft().changed(&stored()));
        let renamed = Draft {
            host: "smtp.other.example".into(),
            ..draft()
        };
        assert!(renamed.changed(&stored()));
        let typed = Draft {
            password: "secret".into(),
            ..draft()
        };
        assert!(typed.changed(&stored()));
    }
}
