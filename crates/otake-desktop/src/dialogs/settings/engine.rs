//! Knowledge engine: uteke managed by this app, uteke on a server of its
//! own, or the built-in keyword search. From `EngineForm.svelte`.

use gpui_kit::prelude::*;
use gpui_kit::{div, px, Context, Entity, Subscription, Window};

use super::draft::SettingsDraft;
use super::requirements::{self, Requirements};
use super::{description, text_input, valid_url};
use crate::theme::ActivePalette as _;
use crate::ui::{
    field_error, field_hint, notice, setting, setting_with, spinner, stack, Button, Select,
    SelectOption, TextField, Tone,
};
use gpui_kit::component::input::InputState;

pub struct EngineForm {
    draft: Entity<SettingsDraft>,
    requirements: Entity<Requirements>,
    editable: bool,
    binary: Entity<InputState>,
    url: Entity<InputState>,
    token: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl EngineForm {
    pub fn new(
        draft: Entity<SettingsDraft>,
        requirements: Entity<Requirements>,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EngineForm {
        let (binary_text, url_text, token_set) = {
            let value = draft.read(cx).value();
            (
                value.text("adapter.uteke.binary").to_owned(),
                value.text("adapter.uteke.url").to_owned(),
                value.flag("adapter.uteke.token_set"),
            )
        };
        let (binary, binary_sub) = text_input(
            binary_text,
            "Find it automatically",
            false,
            &draft,
            |draft, text| draft.set("adapter.uteke.binary", text),
            window,
            cx,
        );
        let (url, url_sub) = text_input(
            url_text,
            "http://127.0.0.1:8767",
            false,
            &draft,
            |draft, text| {
                draft.mark("engine.url", !valid_url(&text));
                draft.set("adapter.uteke.url", text);
            },
            window,
            cx,
        );
        let placeholder = if token_set {
            "Saved. Type to replace."
        } else {
            "Not set"
        };
        let (token, token_sub) = text_input(
            String::new(),
            placeholder,
            true,
            &draft,
            |draft, text| draft.token_input = Some(text),
            window,
            cx,
        );
        let observing = cx.observe(&requirements, |_, _, cx| cx.notify());
        EngineForm {
            draft,
            requirements,
            editable,
            binary,
            url,
            token,
            _subscriptions: vec![binary_sub, url_sub, token_sub, observing],
        }
    }
}

/// The choice of the select: `managed`, `external` or `builtin`.
fn choose(draft: &mut SettingsDraft, next: &str) {
    if next == "builtin" {
        draft.set("adapter.kind", "builtin");
    } else {
        draft.set("adapter.kind", "uteke");
        draft.set("adapter.uteke.mode", next);
    }
}

impl Render for EngineForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette().clone();
        let draft = self.draft.read(cx);
        let value = draft.value();
        let choice = if value.text("adapter.kind") == "builtin" {
            "builtin"
        } else if value.text("adapter.uteke.mode") == "external" {
            "external"
        } else {
            "managed"
        };
        let token_set = value.flag("adapter.uteke.token_set");
        let typed = draft.token_input.clone();
        let url_invalid = draft.is_invalid("engine.url");
        let editable = self.editable;

        let labels = [
            ("managed", "uteke (managed)"),
            ("external", "uteke (external server)"),
            ("builtin", "Built-in keyword search"),
        ];
        let current = labels
            .iter()
            .find(|(value, _)| *value == choice)
            .map_or("", |(_, label)| *label);
        let options = labels
            .iter()
            .map(|(next, label)| {
                let draft = self.draft.clone();
                let next: &'static str = next;
                SelectOption::new(*label, next == choice, move |_, cx| {
                    draft.update(cx, |draft, cx| {
                        choose(draft, next);
                        cx.notify();
                    });
                })
            })
            .collect();

        let mut stack = stack().child(setting(
            "Engine",
            "Search by meaning and similar notes need an engine. Keyword search works without one.",
            Select::new("engine-kind", current, options).disabled(!editable),
            cx,
        ));

        match choice {
            "managed" => {
                let card = match self.requirements.read(cx).get("uteke").cloned() {
                    Some(req) => requirements::card(&self.requirements, &req, editable, cx)
                        .into_any_element(),
                    None => div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(spinner(px(12.), p.text_muted))
                        .child(field_hint("Checking uteke…", cx))
                        .into_any_element(),
                };
                stack = stack.child(card).child(setting(
                    "uteke-serve path",
                    "Empty: find it automatically.",
                    div()
                        .w_full()
                        .child(TextField::new(&self.binary).disabled(!editable)),
                    cx,
                ));
            }
            "external" => {
                stack = stack.child(setting(
                    "Server URL",
                    "",
                    div()
                        .w_full()
                        .child(TextField::new(&self.url).disabled(!editable)),
                    cx,
                ));
                if url_invalid {
                    stack = stack.child(field_error(
                        "Enter a full address, starting with http:// or https://.",
                        cx,
                    ));
                }

                let removing = typed.as_deref() == Some("");
                let saved_and_kept = token_set && typed.is_none();
                let (text, color) = if removing {
                    ("The saved token will be removed.", p.danger)
                } else if saved_and_kept {
                    (
                        "A token is saved. Leave this empty to keep it.",
                        p.text_muted,
                    )
                } else {
                    ("Stored on this server and never shown again.", p.text_muted)
                };
                let mut text_block = div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .min_w_0()
                    .child(description(text, color));
                if saved_and_kept {
                    let draft = self.draft.clone();
                    let token = self.token.clone();
                    text_block = text_block.child(
                        div().child(
                            Button::new("engine-remove-token")
                                .label("Remove saved token")
                                .ghost()
                                .small()
                                .disabled(!editable)
                                .on_click(move |window, cx| {
                                    draft.update(cx, |draft, cx| {
                                        draft.token_input = Some(String::new());
                                        cx.notify();
                                    });
                                    token.update(cx, |state, cx| state.set_value("", window, cx));
                                }),
                        ),
                    );
                }
                stack = stack.child(setting_with(
                    "Access token",
                    text_block,
                    div()
                        .w_full()
                        .child(TextField::new(&self.token).disabled(!editable)),
                    cx,
                ));
            }
            _ => {
                stack = stack.child(notice(
                    "Keyword search over the text of your notes. Search by meaning and similar notes are off.",
                    Tone::Neutral,
                    None,
                    cx,
                ));
            }
        }
        stack
    }
}
