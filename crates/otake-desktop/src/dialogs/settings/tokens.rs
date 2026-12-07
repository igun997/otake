//! Settings: the access tokens of this Otake, as `TokensSection.svelte`:
//! the list with role and dates, the form that creates one, the one-time
//! display of a new token, and revoking with a confirmation.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, App, ClipboardItem, Context, Div, Entity, FontStyle, FontWeight, Hsla, SharedString,
    StyledText, TextRun, WeakEntity, Window,
};

use crate::api::{Api, Token, TokenRole};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::times::format_time;
use crate::ui::{
    ask_confirm, chip, field, icon, icon_button, notice, row, rows, show_toast, stack, Button,
    ConfirmPrompt, Select, SelectOption, TextField, ToastKind, Tone,
};
use crate::workspace::Workspace;

/// The body of the section, without its title: the settings dialog lays
/// it out among the others.
pub struct TokensSection {
    api: Api,
    admin: bool,
    tokens: Vec<Token>,
    load_error: String,
    name: Entity<InputState>,
    role: TokenRole,
    creating: bool,
    /// The secret of the token just created: shown once, until dismissed.
    created: Option<String>,
}

impl TokensSection {
    pub fn new(
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TokensSection {
        let api = workspace.read(cx).api().clone();
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("e.g. laptop"));
        let section = TokensSection {
            api,
            admin: false,
            tokens: Vec::new(),
            load_error: String::new(),
            name,
            role: TokenRole::Device,
            creating: false,
            created: None,
        };
        section.load_admin(cx);
        section
    }

    /// Tokens are listed for admins only; the server refuses the rest.
    fn load_admin(&self, cx: &mut Context<Self>) {
        let call = self.api.app();
        cx.spawn(
            async move |this: WeakEntity<Self>, cx: &mut gpui_kit::AsyncApp| {
                if let Ok(info) = call.await {
                    this.update(cx, |this, cx| {
                        this.admin = info.admin;
                        if this.admin {
                            this.load_tokens(cx);
                        }
                        cx.notify();
                    })
                    .ok();
                }
            },
        )
        .detach();
    }

    fn load_tokens(&self, cx: &mut Context<Self>) {
        let call = self.api.tokens();
        cx.spawn(
            async move |this: WeakEntity<Self>, cx: &mut gpui_kit::AsyncApp| {
                let answer = call.await;
                this.update(cx, |this, cx| {
                    match answer {
                        Ok(tokens) => {
                            this.tokens = tokens;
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

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() || self.creating {
            return;
        }
        self.creating = true;
        cx.notify();
        let call = self.api.create_token(&name, self.role);
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.creating = false;
                match answer {
                    Ok(token) => {
                        this.created = token.token;
                        this.name
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        this.load_tokens(cx);
                    }
                    Err(e) => show_toast(window, cx, ToastKind::Error, e.message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn revoke(&mut self, token: &Token, window: &mut Window, cx: &mut Context<Self>) {
        let answer = ask_confirm(
            window,
            cx,
            ConfirmPrompt::new(
                "Revoke token?",
                format!(
                    "\"{}\" stops working at once. Anything that uses it has to be given a new token.",
                    token.name
                ),
            )
            .ok("Revoke")
            .danger(),
        );
        let api = self.api.clone();
        let id = token.id.clone();
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let outcome = api.delete_token(&id).await;
            this.update_in(cx, |this, window, cx| match outcome {
                Ok(()) => this.load_tokens(cx),
                Err(e) => show_toast(window, cx, ToastKind::Error, e.message),
            })
            .ok();
        })
        .detach();
    }
}

impl Render for TokensSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let mut body = stack().child(hint_text_line(
            &[
                ("A token signs in to this server. ", Ink::Plain),
                ("Admin", Ink::Italic),
                (
                    " tokens also change settings and manage tokens; ",
                    Ink::Plain,
                ),
                ("device", Ink::Italic),
                (" tokens read and write workspaces only; ", Ink::Plain),
                ("read only", Ink::Italic),
                (" tokens cannot change anything.", Ink::Plain),
            ],
            cx,
        ));

        if let Some(secret) = self.created.clone() {
            body = body.child(secret_notice(secret, &this, cx));
        }

        if !self.load_error.is_empty() {
            body = body.child(notice(self.load_error.clone(), Tone::Danger, None, cx));
        } else {
            let items: Vec<Div> = if self.tokens.is_empty() {
                vec![row(cx).child(muted_text("No tokens yet.", cx))]
            } else {
                self.tokens
                    .iter()
                    .enumerate()
                    .map(|(i, token)| token_row(i, token, &this, cx))
                    .collect()
            };
            body = body.child(rows(cx).children(items));
        }

        let name_empty = self.name.read(cx).value().trim().is_empty();
        let create_this = this.clone();
        let role_options = [TokenRole::ReadOnly, TokenRole::Device, TokenRole::Admin]
            .into_iter()
            .map(|role| {
                let this = this.clone();
                SelectOption::new(role_option(role), self.role == role, move |_, cx| {
                    this.update(cx, |this, cx| {
                        this.role = role;
                        cx.notify();
                    })
                    .ok();
                })
            })
            .collect();

        body.child(
            stack()
                .child(field("New token name", TextField::new(&self.name), cx))
                .child(field(
                    "Role",
                    Select::new("token-role", role_option(self.role), role_options),
                    cx,
                ))
                .child(
                    div().flex().child(
                        Button::new("create-token")
                            .label("Create token")
                            .primary()
                            .disabled(self.creating || !self.admin || name_empty)
                            .busy(self.creating)
                            .on_click(move |window, cx| {
                                create_this
                                    .update(cx, |this, cx| this.create(window, cx))
                                    .ok();
                            }),
                    ),
                ),
        )
    }
}

/// The line that names the one-time secret: the warning colour, the secret
/// in a box with a copy button, and a button that dismisses it.
fn secret_notice(secret: String, this: &WeakEntity<TokensSection>, cx: &App) -> Div {
    let p = cx.palette();
    let dismiss = this.clone();
    let copy = secret.clone();
    div()
        .flex()
        .items_start()
        .gap(px(8.))
        .min_w_0()
        .px(px(12.))
        .py(px(10.))
        .rounded(theme::RADIUS)
        .bg(p.warn_soft)
        .text_color(p.text)
        .text_size(theme::TEXT_UI)
        .line_height(px(21.))
        .child(icon(IconName::TriangleAlert, px(14.), p.warn).mt(px(4.)))
        .child(
            stack()
                .flex_1()
                .min_w_0()
                .child(hint_text(
                    &[
                        ("Shown once.", Ink::Strong),
                        (
                            " Copy this token now. Otake keeps only a hash of it, and it cannot be shown again.",
                            Ink::Plain,
                        ),
                    ],
                    p.text,
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .min_w_0()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(theme::RADIUS_SM)
                                .bg(p.bg)
                                .font_family(theme::FONT_MONO)
                                .text_size(px(12.))
                                .child(secret),
                        )
                        .child(
                            Button::new("copy-token")
                                .label("Copy")
                                .icon(IconName::Copy)
                                .small()
                                .on_click(move |window, cx| {
                                    copy_text(copy.clone(), "Token copied.", window, cx);
                                }),
                        ),
                )
                .child(
                    div().flex().child(
                        Button::new("token-copied")
                            .label("I have copied it")
                            .ghost()
                            .small()
                            .on_click(move |_, cx| {
                                dismiss
                                    .update(cx, |this, cx| {
                                        this.created = None;
                                        cx.notify();
                                    })
                                    .ok();
                            }),
                    ),
                ),
        )
}

/// One token: its name with its role, the dates, and a revoke button.
fn token_row(i: usize, token: &Token, this: &WeakEntity<TokensSection>, cx: &App) -> Div {
    let muted = cx.palette().text_muted;
    let name = token.name.clone();
    let revoke_this = this.clone();
    let revoke_token = token.clone();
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
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .min_w_0()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(theme::TEXT_UI)
                                .font_weight(FontWeight::MEDIUM)
                                .child(name),
                        )
                        .child(chip(role_name(token.role), Tone::Neutral, cx))
                        .when(token.oauth, |row| {
                            row.child(chip("Connected app", Tone::Neutral, cx))
                        }),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(muted)
                        .child(token_meta(token.created, token.last_used)),
                ),
        )
        .child(
            icon_button(("revoke", i), IconName::Trash, "Revoke", px(28.), cx).on_click(
                move |_, window, cx| {
                    revoke_this
                        .update(cx, |this, cx| this.revoke(&revoke_token, window, cx))
                        .ok();
                },
            ),
        )
}

/// Copies `text` to the clipboard and says `done` in a toast.
pub fn copy_text(text: String, done: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    show_toast(window, cx, ToastKind::Ok, done);
}

/// The word that names a role in a chip.
pub fn role_name(role: TokenRole) -> &'static str {
    match role {
        TokenRole::Admin => "Admin",
        TokenRole::Device => "Device",
        TokenRole::ReadOnly => "Read only",
    }
}

/// The role's line in the role select.
pub fn role_option(role: TokenRole) -> &'static str {
    match role {
        TokenRole::Device => "Device: reads and writes workspaces",
        TokenRole::Admin => "Admin: everything",
        TokenRole::ReadOnly => "Read only: can read and search. Cannot change anything.",
    }
}

/// `Created <time> · last used <time>`, or `never used` before the first use.
pub fn token_meta(created: i64, last_used: Option<i64>) -> String {
    let used = match last_used {
        Some(at) => format!("last used {}", format_time(at)),
        None => "never used".to_owned(),
    };
    format!("Created {} · {used}", format_time(created))
}

/// Which look a piece of a hint has.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    Plain,
    Strong,
    Italic,
    Code,
}

/// Text with inline emphasis, as a hint or a notice says it in the web UI
/// (`<strong>`, `<em>`, `<code>`), in one colour.
pub fn hint_text(parts: &[(&str, Ink)], color: Hsla, cx: &App) -> StyledText {
    let base = gpui_kit::font(theme::FONT_UI);
    let mut text = String::new();
    let mut runs = Vec::with_capacity(parts.len());
    for (piece, ink) in parts {
        text.push_str(piece);
        let (font, background) = match ink {
            Ink::Plain => (base.clone(), None),
            Ink::Strong => (
                gpui_kit::Font {
                    weight: FontWeight::SEMIBOLD,
                    ..base.clone()
                },
                None,
            ),
            Ink::Italic => (
                gpui_kit::Font {
                    style: FontStyle::Italic,
                    ..base.clone()
                },
                None,
            ),
            Ink::Code => (
                gpui_kit::font(theme::FONT_MONO),
                Some(cx.palette().bg_code_inline),
            ),
        };
        runs.push(TextRun {
            len: piece.len(),
            font,
            color,
            background_color: background,
            underline: None,
            strikethrough: None,
        });
    }
    StyledText::new(text).with_runs(runs)
}

/// The line under a field, with inline emphasis: 12 px, muted.
pub fn hint_text_line(parts: &[(&str, Ink)], cx: &App) -> Div {
    div()
        .min_w_0()
        .text_size(theme::TEXT_SMALL)
        .line_height(px(18.))
        .child(hint_text(parts, cx.palette().text_muted, cx))
}

fn muted_text(text: &str, cx: &App) -> Div {
    div()
        .text_size(theme::TEXT_UI)
        .text_color(cx.palette().text_muted)
        .child(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_that_was_never_used_says_so() {
        assert!(token_meta(1, None).ends_with("· never used"));
    }

    #[test]
    fn roles_have_the_words_of_the_web() {
        assert_eq!(role_name(TokenRole::Admin), "Admin");
        assert_eq!(role_name(TokenRole::Device), "Device");
        assert_eq!(role_name(TokenRole::ReadOnly), "Read only");
        assert_eq!(
            role_option(TokenRole::Device),
            "Device: reads and writes workspaces"
        );
        assert_eq!(role_option(TokenRole::Admin), "Admin: everything");
        assert_eq!(
            role_option(TokenRole::ReadOnly),
            "Read only: can read and search. Cannot change anything."
        );
    }
}
