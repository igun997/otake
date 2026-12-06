//! Settings: connecting AI agents over MCP, as `McpSection.svelte`: what the
//! two ways in are, the snippets for each client (with copy buttons), and the
//! tools the server offers.

use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, AsyncApp, Context, Div, Entity, FontWeight, WeakEntity, Window};
use serde::Serialize;

use crate::api::{Api, McpInfo, StdioCommand};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{code_block, icon, notice, row, rows, spinner, stack, Button, Tone};
use crate::workspace::Workspace;

use super::tokens::{copy_text, hint_text, Ink};

/// The body of the section, without its title: the settings dialog lays
/// it out among the others.
pub struct McpSection {
    info: Option<McpInfo>,
    error: String,
    tools_open: bool,
}

impl McpSection {
    pub fn new(
        workspace: Entity<Workspace>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> McpSection {
        let api: Api = workspace.read(cx).api().clone();
        let call = api.mcp_info();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(info) => this.info = Some(info),
                    Err(e) => this.error = e.message,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        McpSection {
            info: None,
            error: String::new(),
            tools_open: false,
        }
    }

    fn tools(&self, info: &McpInfo, cx: &mut Context<Self>) -> Div {
        let open = self.tools_open;
        let this: WeakEntity<Self> = cx.entity().downgrade();
        let summary = div()
            .id("mcp-tools")
            .flex()
            .items_center()
            .gap(px(4.))
            .cursor_pointer()
            .text_size(theme::TEXT_UI)
            .font_weight(FontWeight::MEDIUM)
            .child(icon(
                if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                },
                px(14.),
                cx.palette().icon,
            ))
            .child(format!("Tools ({})", info.tools.len()))
            .on_click(move |_, _, cx| {
                this.update(cx, |this, cx| {
                    this.tools_open = !this.tools_open;
                    cx.notify();
                })
                .ok();
            });

        let mut block = div().flex().flex_col().child(summary);
        if open {
            let muted = cx.palette().text_muted;
            let items = info.tools.iter().map(|tool| {
                row(cx)
                    .flex_col()
                    .items_start()
                    .gap(px(2.))
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(12.))
                            .child(tool.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(theme::TEXT_SMALL)
                            .text_color(muted)
                            .child(tool.description.clone()),
                    )
            });
            block = block.child(div().mt(px(8.)).child(rows(cx).children(items)));
        }
        block
    }
}

impl Render for McpSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = stack().child(hint_text_line(
            &[(
                "Lets an agent such as Claude Code search and write in this Otake. The stdio command talks to the Otake on this computer; the HTTP address needs an access token.",
                Ink::Plain,
            )],
            cx,
        ));

        if !self.error.is_empty() {
            return body.child(notice(self.error.clone(), Tone::Danger, None, cx));
        }
        let Some(info) = self.info.as_ref() else {
            let muted = cx.palette().text_muted;
            return body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(theme::TEXT_SMALL)
                    .text_color(muted)
                    .child(spinner(px(12.), muted))
                    .child("Reading the MCP settings…"),
            );
        };

        body = body
            .child(snippet(
                "Local (stdio) configuration",
                "copy-stdio",
                stdio_config(&info.stdio),
                cx,
            ))
            .child(snippet(
                "Remote (HTTP) configuration",
                "copy-http",
                http_config(&info.http_url),
                cx,
            ))
            .child(snippet(
                "Claude Code command",
                "copy-claude",
                claude_command(&info.http_url),
                cx,
            ))
            .child(hint_text_line(
                &[
                    ("Replace ", Ink::Plain),
                    ("<token>", Ink::Code),
                    (" with an access token of this server.", Ink::Plain),
                ],
                cx,
            ));
        body.child(self.tools(info, cx))
    }
}

/// A snippet under its label, with a copy button that says it was copied.
fn snippet(label: &'static str, id: &'static str, text: String, cx: &App) -> Div {
    let done = format!("{label} copied.");
    let copied = text.clone();
    let action = Button::new(id)
        .label("Copy")
        .icon(IconName::Copy)
        .ghost()
        .small()
        .on_click(move |window, cx| copy_text(copied.clone(), done.clone(), window, cx));
    code_block(
        Some(label.into()),
        Some(action.into_any_element()),
        text,
        cx,
    )
}

/// The line under a field, with inline code: 12 px, muted.
fn hint_text_line(parts: &[(&str, Ink)], cx: &App) -> Div {
    div()
        .min_w_0()
        .text_size(theme::TEXT_SMALL)
        .line_height(px(18.))
        .child(hint_text(parts, cx.palette().text_muted, cx))
}

#[derive(Serialize)]
struct Servers<T> {
    #[serde(rename = "mcpServers")]
    mcp_servers: Named<T>,
}

#[derive(Serialize)]
struct Named<T> {
    otake: T,
}

#[derive(Serialize)]
struct Stdio<'a> {
    command: &'a str,
    args: &'a [String],
}

#[derive(Serialize)]
struct Http<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    url: &'a str,
    headers: Headers,
}

#[derive(Serialize)]
struct Headers {
    #[serde(rename = "Authorization")]
    authorization: &'static str,
}

/// The configuration of the local command, as the web writes it.
pub fn stdio_config(stdio: &StdioCommand) -> String {
    pretty(&Servers {
        mcp_servers: Named {
            otake: Stdio {
                command: &stdio.command,
                args: &stdio.args,
            },
        },
    })
}

/// The configuration of the HTTP address. The token stays a placeholder: the
/// user fills it in.
pub fn http_config(http_url: &str) -> String {
    pretty(&Servers {
        mcp_servers: Named {
            otake: Http {
                kind: "http",
                url: http_url,
                headers: Headers {
                    authorization: "Bearer <token>",
                },
            },
        },
    })
}

/// The Claude Code command that adds the HTTP address.
pub fn claude_command(http_url: &str) -> String {
    format!(
        "claude mcp add --transport http otake {http_url} --header \"Authorization: Bearer <token>\""
    )
}

/// JSON with two spaces to a level, as `JSON.stringify(value, null, 2)` writes it.
fn pretty<T: Serialize>(value: &T) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdio_snippet_is_the_web_json() {
        let stdio = StdioCommand {
            command: "/opt/otake".into(),
            args: vec!["mcp".into()],
        };
        assert_eq!(
            stdio_config(&stdio),
            "{\n  \"mcpServers\": {\n    \"otake\": {\n      \"command\": \"/opt/otake\",\n      \"args\": [\n        \"mcp\"\n      ]\n    }\n  }\n}"
        );
    }

    #[test]
    fn http_snippet_keeps_the_token_placeholder() {
        assert_eq!(
            http_config("https://otake.example/mcp"),
            "{\n  \"mcpServers\": {\n    \"otake\": {\n      \"type\": \"http\",\n      \"url\": \"https://otake.example/mcp\",\n      \"headers\": {\n        \"Authorization\": \"Bearer <token>\"\n      }\n    }\n  }\n}"
        );
    }

    #[test]
    fn claude_command_names_the_address_and_the_token() {
        assert_eq!(
            claude_command("http://127.0.0.1:7960/mcp"),
            "claude mcp add --transport http otake http://127.0.0.1:7960/mcp --header \"Authorization: Bearer <token>\""
        );
    }
}
